use super::{Background, LABELS, Monitor, Options};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, POINT, RECT, SIZE},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

pub(super) struct Overlay {
    hwnd: HWND,
    colors: (u32, u32),
    last: Option<(Options, Monitor, Vec<String>)>,
}
fn premultiply(rgb: u32, alpha: u32) -> u32 {
    let c = |shift: u32| ((rgb >> shift) & 255) * alpha / 255;
    alpha << 24 | c(16) << 16 | c(8) << 8 | c(0)
}
fn color(rgb: u32) -> COLORREF {
    COLORREF((rgb & 255) << 16 | rgb & 0xff00 | (rgb >> 16) & 255)
}
fn format_value(i: usize, v: Option<f64>) -> String {
    let Some(v) = v else { return "—".into() };
    match i {
        3 => format!("{v:.1}ms"),
        4 | 5 => format!("{v:.0}%"),
        6 | 7 => format!("{v:.1}G"),
        _ => format!("{v:.0}"),
    }
}
impl Overlay {
    pub fn new() -> Option<Self> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST,
                w!("STATIC"),
                w!("HexNotch FPS meter"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .ok()?;
        Some(Self {
            hwnd,
            last: None,
            colors: (0, 0),
        })
    }
    #[cfg(test)]
    pub(super) fn verify_position(&self, x: i32, y: i32) {
        let mut rect = RECT::default();
        unsafe {
            GetWindowRect(self.hwnd, &mut rect).unwrap();
            assert_eq!((rect.left, rect.top), (x, y));
            assert!(IsWindowVisible(self.hwnd).as_bool());
            assert_ne!(GetForegroundWindow(), self.hwnd);
            assert_ne!(
                WindowFromPoint(POINT {
                    x: x + 16,
                    y: y + 16
                }),
                self.hwnd
            );
        }
    }
    pub fn draw(&mut self, m: &Monitor, o: Options, values: &[Option<f64>; 12]) {
        let colors = (o.theme.map_or(0, Background::color), o.label_color());
        if colors != self.colors {
            self.last = None;
            self.colors = colors
        }
        let strings: Vec<_> = o.selected().map(|i| format_value(i, values[i])).collect();
        if self
            .last
            .as_ref()
            .is_some_and(|(prev, display, text)| *prev == o && display == m && strings == *text)
        {
            return;
        }
        let px = |v: f32| (v * m.scale).round() as i32;
        let width = f32::from(m.bounds.size.width);
        let grid = o.grid(((width - 12.) / 134.) as usize);
        let size = SIZE {
            cx: px(12. + grid.iter().map(Vec::len).max().unwrap_or(1) as f32 * 134.),
            cy: px(12. + grid.len() as f32 * 29.),
        };
        let pos = POINT {
            x: px(m.bounds.origin.x.into())
                + ((px(width) - size.cx).max(0) as f32 * o.x.min(100) as f32 / 100.).round() as i32,
            y: px(m.bounds.origin.y.into())
                + ((px(m.bounds.size.height.into()) - size.cy).max(0) as f32 * o.y.min(100) as f32
                    / 100.)
                    .round() as i32,
        };
        if let Some((prev, display, text)) = &self.last
            && *display == *m
            && *text == strings
            && (Options {
                x: o.x,
                y: o.y,
                ..*prev
            }) == o
        {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    pos.x,
                    pos.y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            self.last = Some((o, m.clone(), strings));
            return;
        }
        // Draw glyphs off-screen. For Transparent, the grayscale coverage
        // becomes the alpha mask, so antialiased edges have no color fringe.
        let transparent = o.theme.is_none();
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
            let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return;
            };
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                let _ = DeleteObject(bitmap.into());
                return;
            }
            let old = SelectObject(dc, bitmap.into());
            let key = if transparent { 0 } else { 0x010203 };
            let brush = GetStockObject(DC_BRUSH);
            let old_brush = SelectObject(dc, brush);
            let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
            SetDCBrushColor(dc, color(key));
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: size.cx,
                    bottom: size.cy,
                },
                HBRUSH(brush.0),
            );
            SetDCBrushColor(dc, color(colors.0));
            let _ = RoundRect(dc, 0, 0, size.cx + 1, size.cy + 1, px(21.), px(21.));
            SetBkMode(dc, TRANSPARENT);
            let font = |height| {
                CreateFontW(
                    -px(height),
                    0,
                    0,
                    0,
                    600,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    0,
                    w!("Segoe UI"),
                )
            };
            let label = font(12.);
            let number = font(16.);
            let old_font = SelectObject(dc, label.into());
            let mut data = strings.iter();
            for (row, indices) in grid.iter().enumerate() {
                let y = 6. + row as f32 * 29.;
                for (col, &i) in indices.iter().enumerate() {
                    let x = 6. + col as f32 * 134.;
                    SelectObject(dc, label.into());
                    SetTextColor(dc, color(if transparent { 0xffffff } else { colors.1 }));
                    let _ = TextOutW(
                        dc,
                        px(x + 6.),
                        px(y + 6.),
                        &LABELS[i].encode_utf16().collect::<Vec<_>>(),
                    );
                    SelectObject(dc, number.into());
                    SetTextColor(dc, color(o.ink()));
                    let _ = TextOutW(
                        dc,
                        px(x + 70.),
                        px(y + 4.),
                        &data.next().unwrap().encode_utf16().collect::<Vec<_>>(),
                    );
                }
            }
            let _ = GdiFlush();
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), (size.cx * size.cy) as usize);
            if transparent {
                let width = size.cx as usize;
                let cell = px(134.) as usize;
                let tones: Vec<_> = (0..width)
                    .map(|x| {
                        if (x.saturating_sub(px(6.) as usize)) % cell < px(66.) as usize {
                            colors.1
                        } else {
                            o.ink()
                        }
                    })
                    .collect();
                // Walk backwards so the previous scanline still holds the
                // original coverage for a one-pixel drop shadow.
                for i in (0..pixels.len()).rev() {
                    let a = pixels[i] & 255;
                    let shadow = if i >= width {
                        (pixels[i - width] & 255) * (255 - a) / 320
                    } else {
                        0
                    };
                    pixels[i] = premultiply(tones[i % width], a) + (shadow << 24);
                }
            } else {
                let glass = o.theme == Some(Background::Glass);
                for pixel in pixels {
                    *pixel = if *pixel == key {
                        0
                    } else if glass && *pixel == colors.0 {
                        premultiply(*pixel, 210)
                    } else {
                        *pixel | 0xff000000
                    };
                }
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let result = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&pos),
                Some(&size),
                Some(dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(dc, old_font);
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            SelectObject(dc, old);
            let _ = DeleteObject(label.into());
            let _ = DeleteObject(number.into());
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            if result.is_ok() {
                // Updating values must not reorder this window over the notch.
                if !IsWindowVisible(self.hwnd).as_bool() {
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
                    );
                }
                self.last = Some((o, m.clone(), strings));
            }
        }
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
