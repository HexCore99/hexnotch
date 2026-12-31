use crate::appearance::{Background, Corners};
use crate::windows::meter::text::TextRaster;
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::Foundation::SIZE,
    core::{PCWSTR, Result},
};

mod toast;

// Mirrors snip::Host. The entire native loop, including pins, runs on this thread.
#[repr(C)]
struct Host {
    renderer: *mut std::ffi::c_void,
    notify: unsafe extern "C" fn(PCWSTR, PCWSTR),
    render: unsafe extern "C" fn(*mut std::ffi::c_void, PCWSTR, f32, u32, *mut SIZE) -> *mut u32,
}

unsafe extern "C" {
    fn hexnotch_snip(surface: u32, ink: u32, accent: u32, rounded: i32, host: &Host);
    fn hexnotch_snip_preferences(fields: &mut Fields, write: i32) -> i32;
    fn hexnotch_snip_preview(pattern: PCWSTR, output: *mut u16, count: usize);
    fn hexnotch_snip_tool(index: usize, output: *mut u16, count: usize) -> bool;
}

#[derive(Default)]
struct Captions {
    sizes: std::collections::HashMap<u32, TextRaster>,
    pixels: Vec<u32>,
}

impl Captions {
    fn render(&mut self, text: &str, em: f32, color: u32) -> Result<SIZE> {
        let key = em.to_bits();
        if let std::collections::hash_map::Entry::Vacant(slot) = self.sizes.entry(key) {
            slot.insert(TextRaster::system(em, 500)?);
        }
        let raster = &self.sizes[&key];
        if color == 0 {
            let (cx, cy) = raster.metrics(false, text)?;
            return Ok(SIZE {
                cx: cx + 4,
                cy: cy + 2,
            });
        }
        raster.caption(text, color, &mut self.pixels)
    }
}

// SAFETY: the worker supplies a live renderer, a terminated UTF-16 label and a
// writable SIZE. GDI+ consumes the mask synchronously before the next callback.
unsafe extern "C" fn draw(
    renderer: *mut std::ffi::c_void,
    text: PCWSTR,
    em: f32,
    color: u32,
    size: *mut SIZE,
) -> *mut u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        let renderer = &mut *renderer.cast::<Captions>();
        let text = String::from_utf16_lossy(text.as_wide());
        if let Ok(metrics) = renderer.render(&text, em, color) {
            *size = metrics;
            if color != 0 {
                return renderer.pixels.as_mut_ptr();
            }
        } else {
            *size = SIZE {
                cx: (text.len() as f32 * em).ceil() as i32,
                cy: em.ceil() as i32,
            };
        }
        std::ptr::null_mut()
    }))
    .unwrap_or_default()
}

pub fn start(background: Background, corners: Corners) {
    let (surface, ink, accent) = (background.color(), background.ink(), background.accent());
    let rounded = i32::from(corners == Corners::Rounded);
    // Native windows, their DirectWrite resources and their message loop belong to this worker.
    if let Err(error) = std::thread::Builder::new()
        .name("snip".into())
        .spawn(move || {
            let mut captions = Captions::default();
            let host = Host {
                renderer: (&raw mut captions).cast(),
                notify: toast::publish,
                render: draw,
            };
            unsafe { hexnotch_snip(surface, ink, accent, rounded, &host) }
        })
    {
        crate::diagnostic_error!("Could not start screen capture: {error}");
    }
}

#[repr(C)]
struct Fields {
    folder: [u16; 32768],
    pattern: [u16; 161],
    hidden: u32,
    direct: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Preferences {
    pub folder: PathBuf,
    pub pattern: String,
    pub hidden: u32,
    pub direct: bool,
}

fn trim_zero(buffer: &[u16]) -> &[u16] {
    &buffer[..buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len())]
}

impl Preferences {
    pub fn load() -> Self {
        let mut fields = Fields {
            folder: [0; 32768],
            pattern: [0; 161],
            hidden: 0,
            direct: 0,
        };
        unsafe { hexnotch_snip_preferences(&mut fields, 0) };
        Self {
            folder: OsString::from_wide(trim_zero(&fields.folder)).into(),
            pattern: String::from_utf16_lossy(trim_zero(&fields.pattern)),
            hidden: fields.hidden,
            direct: fields.direct != 0,
        }
    }

    pub fn save(&self) -> std::result::Result<(), &'static str> {
        use std::os::windows::ffi::OsStrExt;
        let mut fields = Fields {
            folder: [0; 32768],
            pattern: [0; 161],
            hidden: self.hidden,
            direct: self.direct.into(),
        };
        let folder = self.folder.as_os_str().encode_wide().collect::<Vec<_>>();
        let pattern = self.pattern.encode_utf16().collect::<Vec<_>>();
        if folder.len() >= fields.folder.len() || folder.contains(&0) {
            return Err("Choose a valid save folder.");
        }
        if pattern.len() >= fields.pattern.len() || pattern.contains(&0) {
            return Err("Use up to 160 characters for the file name.");
        }
        fields.folder[..folder.len()].copy_from_slice(&folder);
        fields.pattern[..pattern.len()].copy_from_slice(&pattern);
        match unsafe { hexnotch_snip_preferences(&mut fields, 1) } {
            0 => Ok(()),
            1 => Err("Choose an existing save folder."),
            2 => Err("Check the file name and the tokens in braces."),
            _ => Err("Couldn’t save snipping preferences. Check your settings folder permissions."),
        }
    }
}

pub fn preview(pattern: &str) -> String {
    let mut result = [0; 256];
    let pattern = windows::core::HSTRING::from(pattern);
    unsafe { hexnotch_snip_preview(PCWSTR(pattern.as_ptr()), result.as_mut_ptr(), result.len()) };
    String::from_utf16_lossy(trim_zero(&result))
}

pub fn tools() -> Vec<String> {
    (0..32)
        .map_while(|index| {
            let mut name = [0; 64];
            unsafe { hexnotch_snip_tool(index, name.as_mut_ptr(), name.len()) }
                .then(|| String::from_utf16_lossy(trim_zero(&name)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_picker_is_separate_from_customizable_edit_tools() {
        let names = tools();
        assert!(names.iter().any(|n| n == "Text"));
        assert!(names.iter().any(|n| n == "Save PNG"));
        assert!(
            names
                .iter()
                .all(|n| !n.contains("display") && !n.contains("settings"))
        );
        assert_eq!(preview("Test_{width}_{height}_{n}"), "Test_1920_1080_1.png");
        assert!(preview("invalid/{date}").is_empty());
    }

    #[test]
    fn overlay_caption_uses_antialiased_premultiplied_ink() {
        let mut captions = Captions::default();
        let size = captions
            .render("Drag to capture  ·  F2", 14., 0xff80ffff)
            .unwrap();
        assert!(size.cx > 80 && size.cy > 12);
        assert_eq!(captions.pixels.len(), (size.cx * size.cy) as usize);
        assert!(
            captions
                .pixels
                .iter()
                .any(|&p| (1..255).contains(&(p >> 24)))
        );
        assert!(captions.pixels.iter().all(|&p| (p >> 24) == (p & 255)));
    }
}
