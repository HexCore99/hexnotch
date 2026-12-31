//! DirectWrite grayscale text for a transparent, premultiplied-alpha overlay.
//! A grayscale mask avoids ClearType color fringes over arbitrary backgrounds.
use std::{cell::RefCell, collections::HashMap, ffi::c_void};
use windows::{
    Win32::{
        Foundation::{COLORREF, E_POINTER, RECT, SIZE},
        Graphics::{DirectWrite::*, Gdi::*},
    },
    core::{BOOL, HSTRING, IUnknown, Interface, Ref, Result, implement},
};

type LayoutCache = HashMap<(bool, String), IDWriteTextLayout>;
pub(in crate::windows) struct TextRaster {
    factory: IDWriteFactory3,
    label: IDWriteTextFormat,
    number: IDWriteTextFormat,
    params: IDWriteRenderingParams,
    layouts: RefCell<LayoutCache>,
    surface: RefCell<Option<Surface>>,
}
struct Surface {
    size: SIZE,
    target: IDWriteBitmapRenderTarget1,
    renderer: IDWriteTextRenderer,
}

impl TextRaster {
    pub fn new(dc: HDC, number: HFONT, size: f32, weight: u32) -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory3 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let interop = factory.GetGdiInterop()?;
            let old = SelectObject(dc, number.into());
            let face = interop.CreateFontFaceFromHdc(dc);
            SelectObject(dc, old);
            let face: IDWriteFontFace3 = face?.cast()?;
            // Build from the selected face so privately imported TTF/OTF fonts
            // participate in DirectWrite just like installed system fonts.
            let builder = factory.CreateFontSetBuilder()?;
            builder.AddFontFaceReference2(&face.GetFontFaceReference()?)?;
            let collection = factory.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)?;
            let family = HSTRING::from(super::fonts::localized(
                &collection.GetFontFamily(0)?.GetFamilyNames()?,
            )?);
            Self::from_family(factory, family, Some(collection), size, weight)
        }
    }

    /// System UI text uses the same rendering parameters and mask as the meter,
    /// with the system font collection available for fallback glyphs.
    pub fn system(size: f32, weight: u32) -> Result<Self> {
        let factory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        Self::from_family(factory, HSTRING::from("Segoe UI"), None, size, weight)
    }

    fn from_family(
        factory: IDWriteFactory3,
        family: HSTRING,
        collection: Option<IDWriteFontCollection1>,
        size: f32,
        weight: u32,
    ) -> Result<Self> {
        unsafe {
            let format = |em| -> Result<IDWriteTextFormat> {
                let format = factory.CreateTextFormat(
                    &family,
                    collection.as_deref(),
                    DWRITE_FONT_WEIGHT(weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    em,
                    windows::core::w!("en-us"),
                )?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(format)
            };
            let label = format(size * 0.75)?;
            let number = format(size)?;
            let base: IDWriteFactory = factory.cast()?;
            let defaults = base.CreateRenderingParams()?;
            // Request natural smoothing explicitly instead of allowing a font's
            // legacy GDI/GASP bitmap thresholds to turn antialiasing off.
            let params = base.CreateCustomRenderingParams(
                defaults.GetGamma(),
                defaults.GetEnhancedContrast(),
                0.,
                DWRITE_PIXEL_GEOMETRY_FLAT,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            )?;
            Ok(Self {
                factory,
                label,
                number,
                params,
                layouts: RefCell::new(HashMap::new()),
                surface: RefCell::new(None),
            })
        }
    }
    fn layout(&self, label: bool, text: &str) -> Result<IDWriteTextLayout> {
        let key = (label, text.to_owned());
        if let Some(layout) = self.layouts.borrow().get(&key) {
            return Ok(layout.clone());
        }
        let layout = unsafe {
            self.factory.CreateTextLayout(
                &text.encode_utf16().collect::<Vec<_>>(),
                if label { &self.label } else { &self.number },
                65536.,
                4096.,
            )?
        };
        let mut cache = self.layouts.borrow_mut();
        // Numeric readings change continuously; never retain an unbounded history.
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, layout.clone());
        Ok(layout)
    }
    pub fn metrics(&self, label: bool, text: &str) -> Result<(i32, i32)> {
        let layout = self.layout(label, text)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            layout.GetMetrics(&mut metrics)?;
        }
        Ok((
            metrics.widthIncludingTrailingWhitespace.ceil() as i32,
            metrics.height.ceil() as i32,
        ))
    }
    fn render_mask(
        &self,
        dc: Option<HDC>,
        size: SIZE,
        runs: &[(bool, &str, i32, i32)],
    ) -> Result<HDC> {
        unsafe {
            let mut surface = self.surface.borrow_mut();
            if surface.as_ref().is_none_or(|surface| surface.size != size) {
                let target: IDWriteBitmapRenderTarget1 = self
                    .factory
                    .GetGdiInterop()?
                    .CreateBitmapRenderTarget(dc, size.cx as u32, size.cy as u32)?
                    .cast()?;
                target.SetPixelsPerDip(1.)?;
                target.SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE)?;
                let renderer = MaskRenderer {
                    target: target.clone(),
                    params: self.params.clone(),
                }
                .into();
                *surface = Some(Surface {
                    size,
                    target,
                    renderer,
                });
            }
            let surface = surface.as_ref().unwrap();
            let memory = surface.target.GetMemoryDC();
            FillRect(
                memory,
                &RECT {
                    left: 0,
                    top: 0,
                    right: size.cx,
                    bottom: size.cy,
                },
                HBRUSH(GetStockObject(BLACK_BRUSH).0),
            );
            for &(label, text, x, y) in runs {
                if !text.is_empty() {
                    self.layout(label, text)?
                        .Draw(None, &surface.renderer, x as f32, y as f32)?;
                }
            }
            Ok(memory)
        }
    }

    pub fn paint(&self, dc: HDC, size: SIZE, runs: &[(bool, &str, i32, i32)]) -> Result<()> {
        let memory = self.render_mask(Some(dc), size, runs)?;
        unsafe { BitBlt(dc, 0, 0, size.cx, size.cy, Some(memory), 0, 0, SRCCOPY) }
    }

    /// Return premultiplied pixels for the snip compositor. The DirectWrite surface
    /// is thread-local and the caller owns the output for the duration of the draw.
    pub fn caption(&self, text: &str, color: u32, pixels: &mut Vec<u32>) -> Result<SIZE> {
        let (cx, cy) = self.metrics(false, text)?;
        let size = SIZE {
            cx: cx + 4,
            cy: cy + 2,
        };
        let dc = self.render_mask(None, size, &[(false, text, 2, 1)])?;
        unsafe {
            let bitmap = GetCurrentObject(dc, OBJ_BITMAP);
            let mut info = BITMAP::default();
            if GetObjectW(
                bitmap,
                size_of::<BITMAP>() as i32,
                Some((&raw mut info).cast()),
            ) == 0
                || info.bmBits.is_null()
                || info.bmBitsPixel != 32
                || info.bmWidthBytes != size.cx * 4
                || info.bmHeight.abs() != size.cy
            {
                return Err(windows::core::Error::from_hresult(E_POINTER));
            }
            GdiFlush().ok()?;
            let mask =
                std::slice::from_raw_parts(info.bmBits.cast::<u32>(), (size.cx * size.cy) as usize);
            pixels.clear();
            pixels.extend(mask.iter().map(|sample| {
                let a = (sample & 255) * (color >> 24) / 255;
                let channel = |shift: u32| (((color >> shift) & 255) * a + 127) / 255;
                (a << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
            }));
            Ok(size)
        }
    }
}

#[implement(IDWriteTextRenderer)]
struct MaskRenderer {
    target: IDWriteBitmapRenderTarget1,
    params: IDWriteRenderingParams,
}
impl IDWritePixelSnapping_Impl for MaskRenderer_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> {
        Ok(false.into())
    }
    fn GetCurrentTransform(&self, _: *const c_void, transform: *mut DWRITE_MATRIX) -> Result<()> {
        let transform = unsafe { transform.as_mut() }
            .ok_or_else(|| windows::core::Error::from_hresult(E_POINTER))?;
        *transform = DWRITE_MATRIX {
            m11: 1.,
            m22: 1.,
            ..Default::default()
        };
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> {
        Ok(1.)
    }
}
impl IDWriteTextRenderer_Impl for MaskRenderer_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const c_void,
        x: f32,
        y: f32,
        mode: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<'_, IUnknown>,
    ) -> Result<()> {
        if run.is_null() {
            return Err(windows::core::Error::from_hresult(E_POINTER));
        }
        unsafe {
            self.target
                .DrawGlyphRun(x, y, mode, run, &self.params, COLORREF(0xffffff), None)
        }
    }
    fn DrawUnderline(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Ref<'_, IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
    fn DrawStrikethrough(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_STRIKETHROUGH,
        _: Ref<'_, IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
    fn DrawInlineObject(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: Ref<'_, IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Ref<'_, IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Mask {
        dc: HDC,
        bitmap: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u32,
        size: SIZE,
    }
    impl Mask {
        fn new() -> Self {
            let size = SIZE { cx: 220, cy: 64 };
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size.cx,
                    biHeight: -size.cy,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            unsafe {
                let mut bits = std::ptr::null_mut();
                let bitmap =
                    CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
                let dc = CreateCompatibleDC(None);
                let old = SelectObject(dc, bitmap.into());
                Self {
                    dc,
                    bitmap,
                    old,
                    bits: bits.cast(),
                    size,
                }
            }
        }
        fn pixels(&self) -> &[u32] {
            unsafe { std::slice::from_raw_parts(self.bits, (self.size.cx * self.size.cy) as usize) }
        }
    }
    impl Drop for Mask {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.bitmap.into());
                let _ = DeleteDC(self.dc);
            }
        }
    }
    #[test]
    fn transparent_text_has_real_grayscale_edges_and_clears_previous_readings() {
        for family in ["Segoe UI", "JetBrainsMono Nerd Font Mono"] {
            let mask = Mask::new();
            let family = HSTRING::from(family);
            let font = unsafe {
                CreateFontW(
                    -14,
                    0,
                    0,
                    0,
                    500,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    0,
                    &family,
                )
            };
            let raster = TextRaster::new(mask.dc, font, 14., 500).unwrap();
            raster
                .paint(
                    mask.dc,
                    mask.size,
                    &[
                        (true, "FPS AVG 1% LOW", 4, 4),
                        (false, "16% — 66 °C 18.9G", 4, 28),
                    ],
                )
                .unwrap();
            unsafe {
                let _ = GdiFlush();
            }
            {
                let pixels = mask.pixels();
                assert!(
                    pixels
                        .iter()
                        .any(|&pixel| pixel & 255 > 0 && pixel & 255 < 255),
                    "missing antialias coverage"
                );
                assert!(
                    pixels
                        .iter()
                        .all(|&pixel| (pixel & 255) == ((pixel >> 8) & 255)
                            && (pixel & 255) == ((pixel >> 16) & 255)),
                    "ClearType color fringes in grayscale mask"
                );
                let shades: std::collections::HashSet<_> =
                    pixels.iter().map(|pixel| pixel & 255).collect();
                assert!(shades.len() > 4);
            }
            raster.paint(mask.dc, mask.size, &[]).unwrap();
            unsafe {
                let _ = GdiFlush();
            }
            assert!(
                mask.pixels().iter().all(|pixel| pixel & 0xffffff == 0),
                "stale glyph pixels"
            );
            for n in 0..500 {
                raster.metrics(false, &format!("{n}%")).unwrap();
            }
            assert!(raster.layouts.borrow().len() <= 256);
            drop(raster);
            unsafe {
                let _ = DeleteObject(font.into());
            }
        }
    }
}
