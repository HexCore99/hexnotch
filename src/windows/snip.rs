use crate::appearance::{Background, Corners};
use crate::windows::meter::text::TextRaster;
use std::{
    ffi::{OsString, c_void},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
};
use windows::{
    Win32::Foundation::SIZE,
    core::{PCWSTR, Result},
};

mod pin_view;
mod toast;
pub use toast::handle_activation;
pub(super) use toast::{PREFIX as FOLDER_PROTOCOL, open_folder};

// Mirrors snip::Host. The entire native loop, including pins, runs on this thread.
#[repr(C)]
struct Host {
    renderer: *mut std::ffi::c_void,
    notify: unsafe extern "C" fn(PCWSTR, PCWSTR, PCWSTR),
    render: unsafe extern "C" fn(*mut std::ffi::c_void, PCWSTR, f32, u32, *mut SIZE) -> *mut u32,
    events: *const c_void,
    request: unsafe extern "C" fn(*const c_void, usize, PCWSTR) -> bool,
    shelf_enabled: bool,
    fullscreen: bool,
}

unsafe extern "C" {
    fn hexnotch_snip(surface: u32, ink: u32, accent: u32, rounded: i32, host: &Host);
    fn hexnotch_snip_preferences(fields: &mut Fields, write: i32) -> i32;
    fn hexnotch_snip_preview(pattern: PCWSTR, output: *mut u16, count: usize);
    fn hexnotch_snip_key_count() -> usize;
    fn hexnotch_snip_key(index: usize, code: u32, info: *mut KeyInfo);
    fn hexnotch_snip_tools(output: *mut Tool, capacity: usize) -> usize;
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

pub enum Request {
    Settings(ResumeCapture),
    Shelf(PathBuf),
    CaptureClosed,
}

// Dropping the guard on settings close (or a failed open) resumes the same crop.
pub struct ResumeCapture(usize);

impl Drop for ResumeCapture {
    fn drop(&mut self) {
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{PostMessageW, WM_APP},
        };
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.0 as *mut c_void)),
                WM_APP + 1,
                Default::default(),
                Default::default(),
            );
        }
    }
}

// The sender lives on the capture thread for the duration of hexnotch_snip.
// Paths must be owned before returning to the native window procedure.
unsafe extern "C" fn request(events: *const c_void, overlay: usize, file: PCWSTR) -> bool {
    std::panic::catch_unwind(|| {
        let event = if overlay == 0 && file.is_null() {
            Request::CaptureClosed
        } else if file.is_null() {
            Request::Settings(ResumeCapture(overlay))
        } else {
            Request::Shelf(PathBuf::from(OsString::from_wide(unsafe {
                file.as_wide()
            })))
        };
        unsafe { &*events.cast::<async_channel::Sender<Request>>() }
            .try_send(event)
            .is_ok()
    })
    .unwrap_or(false)
}

pub fn start(
    background: Background,
    corners: Corners,
    shelf_enabled: bool,
    fullscreen: bool,
    notch_hidden: bool,
) -> async_channel::Receiver<Request> {
    let (events, receiver) = async_channel::unbounded::<Request>();
    let (surface, ink, accent) = (background.color(), background.ink(), background.accent());
    let rounded = i32::from(corners == Corners::Rounded);
    // Native windows, their DirectWrite resources and their message loop belong to this worker.
    if let Err(error) = std::thread::Builder::new()
        .name("snip".into())
        .spawn(move || {
            if notch_hidden {
                // Present the desktop without the notch before GDI takes the frozen snapshot.
                let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
            }
            let mut captions = Captions::default();
            let host = Host {
                renderer: (&raw mut captions).cast(),
                notify: toast::publish,
                render: draw,
                events: (&raw const events).cast(),
                request,
                shelf_enabled,
                fullscreen,
            };
            unsafe { hexnotch_snip(surface, ink, accent, rounded, &host) }
        })
    {
        crate::diagnostic_error!("Could not start screen capture: {error}");
    }
    receiver
}

const KEY_CAPACITY: usize = 80;
#[repr(C)]
struct Fields {
    folder: [u16; 32768],
    pattern: [u16; 161],
    hidden: u32,
    direct: u32,
    keys: [u32; KEY_CAPACITY],
}

#[derive(Clone, PartialEq, Eq)]
pub struct Preferences {
    pub folder: PathBuf,
    pub pattern: String,
    pub hidden: u32,
    pub direct: bool,
    pub keys: [u32; KEY_CAPACITY],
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
            keys: [0; KEY_CAPACITY],
        };
        unsafe { hexnotch_snip_preferences(&mut fields, 0) };
        Self {
            folder: OsString::from_wide(trim_zero(&fields.folder)).into(),
            pattern: String::from_utf16_lossy(trim_zero(&fields.pattern)),
            hidden: fields.hidden,
            direct: fields.direct != 0,
            keys: fields.keys,
        }
    }

    pub fn save(&self) -> std::result::Result<(), &'static str> {
        use std::os::windows::ffi::OsStrExt;
        let mut fields = Fields {
            folder: [0; 32768],
            pattern: [0; 161],
            hidden: self.hidden,
            direct: self.direct.into(),
            keys: self.keys,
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
            _ => Err("Couldn’t save HexSnip preferences. Check your settings folder permissions."),
        }
    }
}

pub fn preview(pattern: &str) -> String {
    let mut result = [0; 256];
    let pattern = windows::core::HSTRING::from(pattern);
    unsafe { hexnotch_snip_preview(PCWSTR(pattern.as_ptr()), result.as_mut_ptr(), result.len()) };
    String::from_utf16_lossy(trim_zero(&result))
}

#[repr(C)]
struct KeyInfo {
    name: [u16; 64],
    group: [u16; 32],
    label: [u16; 64],
    default: u32,
    context: u32,
}

#[derive(Clone, Debug)]
pub struct Shortcut {
    pub title: String,
    pub group: String,
    pub label: String,
    pub default: u32,
    pub context: u32,
}

impl Preferences {
    pub fn shortcuts(&self) -> Vec<Shortcut> {
        let count = unsafe { hexnotch_snip_key_count() };
        assert!(count <= KEY_CAPACITY);
        (0..count)
            .map(|i| {
                let mut item = KeyInfo {
                    name: [0; 64],
                    group: [0; 32],
                    label: [0; 64],
                    default: 0,
                    context: 0,
                };
                unsafe { hexnotch_snip_key(i, self.keys[i], &mut item) };
                let text = |v: &[u16]| String::from_utf16_lossy(trim_zero(v));
                Shortcut {
                    title: text(&item.name),
                    group: text(&item.group),
                    label: text(&item.label),
                    default: item.default,
                    context: item.context,
                }
            })
            .collect()
    }
}

#[repr(C)]
pub struct Tool {
    name: [u16; 64],
    pub pixels: [u8; 40 * 40 * 4],
}

impl Tool {
    pub fn name(&self) -> String {
        String::from_utf16_lossy(trim_zero(&self.name))
    }
}

pub fn tools() -> Vec<Tool> {
    let mut tools = Vec::with_capacity(32);
    tools.resize_with(32, || Tool {
        name: [0; 64],
        pixels: [0; 40 * 40 * 4],
    });
    let count = unsafe { hexnotch_snip_tools(tools.as_mut_ptr(), tools.len()) };
    tools.truncate(count);
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_capture_actions_have_unique_defaults_within_their_keyboard_context() {
        let prefs = Preferences::load();
        let items = prefs.shortcuts();
        assert!(items.len() >= 55);
        for (index, item) in items.iter().enumerate() {
            assert!(!item.title.is_empty() && !item.group.is_empty());
            assert!(
                prefs.keys[index] == 0 || !item.label.is_empty(),
                "{}",
                item.title
            );
            if item.default != 0 {
                assert!(
                    items[..index]
                        .iter()
                        .all(|other| item.default != other.default
                            || item.context & other.context == 0),
                    "{}",
                    item.title
                );
            }
        }
    }

    #[test]
    fn toolbar_icons_and_shortcuts_follow_the_native_command_order() {
        let tools = tools();
        let names: Vec<_> = tools.iter().map(Tool::name).collect();
        assert_eq!(names.last().unwrap(), "Add to Shelf");
        assert!(
            tools
                .iter()
                .all(|tool| tool.pixels.as_chunks::<4>().0.iter().any(|px| px[3] != 0))
        );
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

    #[test]
    fn annotation_font_sizes_scale_ink_and_preserve_multiline_text() {
        let mut captions = Captions::default();
        let mut previous = (0, 0);
        for pixels in [12., 24., 48., 96.] {
            let size = captions
                .render("What's wrong?", pixels, 0xffef4761)
                .unwrap();
            assert!(size.cx > previous.0 && size.cy > previous.1);
            assert!(
                captions
                    .pixels
                    .iter()
                    .any(|&p| (1..255).contains(&(p >> 24)))
            );
            assert!(captions.pixels.iter().all(|&p| {
                let alpha = p >> 24;
                ((p >> 16) & 255) <= alpha && ((p >> 8) & 255) <= alpha && (p & 255) <= alpha
            }));
            previous = (size.cx, size.cy);
        }
        let single = captions.render("Smooth text", 24., 0xffef4761).unwrap();
        let multiline = captions
            .render("Smooth text\nSecond line", 24., 0xffef4761)
            .unwrap();
        assert!(multiline.cy >= single.cy * 2 - 2);
    }
}
