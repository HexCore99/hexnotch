use std::{
    cell::Cell,
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    rc::Rc,
};

use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM},
    System::{
        DataExchange::{
            AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
            GetClipboardOwner, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
            OpenClipboard, RegisterClipboardFormatW, RemoveClipboardFormatListener,
            SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT},
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
        },
        Shell::{DefSubclassProc, DragQueryFileW, HDROP, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
            WM_ACTIVATE, WM_CLIPBOARDUPDATE, WM_NCDESTROY,
        },
    },
};
use windows::core::{HSTRING, Result};

use super::window::window_hwnd;

const MAX_FORMAT_BYTES: usize = 32 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_PATHS: u32 = 1024;

pub enum Payload {
    Text(String),
    Files(Vec<PathBuf>),
    Image(Vec<ImageFormat>),
    CachedPng(std::sync::Mutex<std::fs::File>),
}

pub struct ImageFormat {
    pub kind: ImageKind,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    DibV5,
    Dib,
}

impl ImageKind {
    fn format(self) -> u32 {
        match self {
            Self::Png => registered("PNG"),
            Self::DibV5 => CF_DIBV5.0.into(),
            Self::Dib => CF_DIB.0.into(),
        }
    }
}

pub struct Watch {
    hwnd: HWND,
    nearby_window: Cell<Option<PasteWindow>>,
    enabled: Cell<bool>,
    pending: Cell<bool>,
    changed: async_channel::Sender<()>,
}

impl Watch {
    pub fn register(
        window: &gpui::Window,
        enabled: bool,
    ) -> std::result::Result<(Rc<Self>, async_channel::Receiver<()>), Box<dyn std::error::Error>>
    {
        let hwnd = window_hwnd(window)?;
        let (changed, receiver) = async_channel::bounded(1);
        let watch = Rc::new(Self {
            hwnd,
            nearby_window: Cell::new(None),
            enabled: Cell::new(enabled),
            pending: Cell::new(false),
            changed,
        });
        unsafe {
            if enabled {
                AddClipboardFormatListener(hwnd)?;
            }
            let state = Rc::into_raw(watch.clone());
            if !SetWindowSubclass(hwnd, Some(window_proc), 1, state as usize).as_bool() {
                drop(Rc::from_raw(state));
                let _ = RemoveClipboardFormatListener(hwnd);
                return Err("Failed to install clipboard window handler".into());
            }
        }
        Ok((watch, receiver))
    }

    pub fn set_enabled(&self, enabled: bool) -> bool {
        if self.enabled.get() != enabled {
            unsafe {
                if enabled {
                    if AddClipboardFormatListener(self.hwnd).is_err() {
                        return false;
                    }
                } else {
                    let _ = RemoveClipboardFormatListener(self.hwnd);
                }
            }
            self.enabled.set(enabled);
            self.pending.set(false);
            return true;
        }
        false
    }

    pub fn discard_pending(&self) {
        self.pending.set(false);
    }

    pub fn read(&self) -> Result<Option<Payload>> {
        if !self.pending.get() {
            return Ok(None);
        }
        let _open = Open::new(self.hwnd)?;
        self.pending.set(false);
        Ok(read_open())
    }

    pub fn remember_foreground(&self) {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground != self.hwnd {
            self.nearby_window.set(external_window(foreground));
        }
    }

    pub fn restore(&self, payload: &Payload) -> Result<()> {
        // Prepare all allocations before replacing the system clipboard.
        let mut formats = Vec::new();
        match payload {
            Payload::Text(text) => {
                let wide = text.encode_utf16().chain([0]).collect::<Vec<_>>();
                formats.push((
                    CF_UNICODETEXT.0.into(),
                    ClipboardMemory::new(&wide_bytes(wide))?,
                ));
            }
            Payload::Files(paths) => {
                formats.push((
                    CF_HDROP.0.into(),
                    ClipboardMemory::new(&dropfiles_bytes(paths))?,
                ));
                // Restoring a cut item should paste a copy, even on the same drive.
                formats.push((
                    registered("Preferred DropEffect"),
                    ClipboardMemory::new(&1u32.to_le_bytes())?,
                ));
            }
            // Cached images must be materialized off the UI thread first.
            Payload::CachedPng(_) => {
                return Err(windows::core::Error::from(
                    windows::Win32::Foundation::E_INVALIDARG,
                ));
            }
            Payload::Image(image) => {
                for format in image {
                    formats.push((format.kind.format(), ClipboardMemory::new(&format.bytes)?));
                }
            }
        }
        let marker = ClipboardMemory::new(&[1])?;
        let _open = Open::new(self.hwnd)?;
        unsafe { EmptyClipboard()? };
        marker.publish(registered("WiNotchClipboardRestore"))?;
        for (format, memory) in formats {
            memory.publish(format)?;
        }
        Ok(())
    }

    pub fn focus_paste_target(&self) -> Option<PasteTarget> {
        // Windows finalizes sequence changes when the clipboard is closed.
        let restored = sequence();
        if unsafe { GetClipboardOwner().ok() } != Some(self.hwnd) {
            return None;
        }
        let window = self.nearby_window.get()?;
        if external_window(window.hwnd) != Some(window) {
            return None;
        }
        unsafe {
            let foreground = GetForegroundWindow();
            if foreground == self.hwnd {
                if !SetForegroundWindow(window.hwnd).as_bool() {
                    return None;
                }
            } else if foreground != window.hwnd {
                return None;
            }
        }
        Some(PasteTarget { window, restored })
    }

    // Some applications receive their foreground-window change asynchronously.
    pub fn paste(&self, target: &PasteTarget) -> Option<bool> {
        if sequence() != target.restored
            || external_window(target.window.hwnd) != Some(target.window)
        {
            return Some(false);
        }
        unsafe {
            let foreground = GetForegroundWindow();
            if foreground == self.hwnd || foreground.is_invalid() {
                return None;
            }
            if foreground != target.window.hwnd {
                return Some(false);
            }
            if [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
                .iter()
                .any(|key| GetAsyncKeyState(i32::from(key.0)) < 0)
            {
                return Some(false);
            }
            let key = |vk, up| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: if up {
                            KEYEVENTF_KEYUP
                        } else {
                            Default::default()
                        },
                        ..Default::default()
                    },
                },
            };
            let inputs = [
                key(VK_CONTROL, false),
                key(VK_V, false),
                key(VK_V, true),
                key(VK_CONTROL, true),
            ];
            let input_size = std::mem::size_of::<INPUT>() as i32;
            let sent = SendInput(&inputs, input_size);
            if sent > 0 && sent < inputs.len() as u32 {
                let _ = SendInput(&inputs[2..], input_size);
            }
            Some(sent == inputs.len() as u32)
        }
    }
}

pub struct PasteTarget {
    window: PasteWindow,
    restored: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PasteWindow {
    hwnd: HWND,
    thread: u32,
    process: u32,
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    state: usize,
) -> LRESULT {
    let watch = unsafe { &*(state as *const Watch) };
    match message {
        WM_CLIPBOARDUPDATE if watch.enabled.get() => {
            watch.pending.set(true);
            let _ = watch.changed.try_send(());
        }
        WM_ACTIVATE if wparam.0 & 0xffff != 0 => {
            let previous = HWND(lparam.0 as *mut _);
            watch.nearby_window.set(external_window(previous));
        }
        WM_NCDESTROY => unsafe {
            watch.changed.close();
            let _ = RemoveClipboardFormatListener(hwnd);
            let _ = RemoveWindowSubclass(hwnd, Some(window_proc), id);
            drop(Rc::from_raw(state as *const Watch));
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn external_window(hwnd: HWND) -> Option<PasteWindow> {
    let mut pid = 0;
    let mut class = [0; 128];
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    (thread != 0
        && pid != std::process::id()
        && len > 0
        && !matches!(
            String::from_utf16_lossy(&class[..len as usize]).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ))
    .then_some(PasteWindow {
        hwnd,
        thread,
        process: pid,
    })
}

pub(crate) fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn registered(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}

struct Open;

impl Open {
    fn new(hwnd: HWND) -> Result<Self> {
        unsafe { OpenClipboard(Some(hwnd))? };
        Ok(Self)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn available(format: u32) -> bool {
    format != 0 && unsafe { IsClipboardFormatAvailable(format).is_ok() }
}

fn read_open() -> Option<Payload> {
    if [
        "ExcludeClipboardContentFromMonitorProcessing",
        "Clipboard Viewer Ignore",
        "WiNotchClipboardRestore",
    ]
    .into_iter()
    .any(|name| available(registered(name)))
        || bytes(registered("CanIncludeInClipboardHistory"), 32)
            .is_some_and(|value| value.starts_with(&0u32.to_le_bytes()))
    {
        return None;
    }

    if available(CF_HDROP.0.into()) {
        return read_paths().map(Payload::Files);
    }

    let formats: Vec<_> = [ImageKind::Png, ImageKind::DibV5, ImageKind::Dib]
        .into_iter()
        .filter_map(|kind| {
            let format = kind.format();
            available(format)
                .then(|| bytes(format, MAX_FORMAT_BYTES))
                .flatten()
                .map(|bytes| ImageFormat { kind, bytes })
        })
        .collect();
    if !formats.is_empty() {
        return Some(Payload::Image(formats));
    }

    let bytes = bytes(CF_UNICODETEXT.0.into(), MAX_TEXT_BYTES)?;
    let wide: Vec<_> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&wide);
    (!text.is_empty()).then_some(Payload::Text(text))
}

fn bytes(format: u32, max: usize) -> Option<Vec<u8>> {
    if !available(format) {
        return None;
    }
    unsafe {
        let handle = HGLOBAL(GetClipboardData(format).ok()?.0);
        let len = GlobalSize(handle);
        if len == 0 || len > max {
            return None;
        }
        let data = GlobalLock(handle);
        if data.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), len).to_vec();
        let _ = GlobalUnlock(handle);
        Some(bytes)
    }
}

fn read_paths() -> Option<Vec<PathBuf>> {
    unsafe {
        let drop = HDROP(GetClipboardData(CF_HDROP.0.into()).ok()?.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        if count == 0 || count > MAX_PATHS {
            return None;
        }
        (0..count)
            .map(|index| {
                let len = DragQueryFileW(drop, index, None);
                if len == 0 || len > 32767 {
                    return None;
                }
                let mut path = vec![0; len as usize + 1];
                if DragQueryFileW(drop, index, Some(&mut path)) != len {
                    return None;
                }
                Some(PathBuf::from(OsString::from_wide(&path[..len as usize])))
            })
            .collect()
    }
}

fn wide_bytes(units: impl IntoIterator<Item = u16>) -> Vec<u8> {
    units.into_iter().flat_map(u16::to_le_bytes).collect()
}

pub(super) fn dropfiles_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let mut data = vec![0; 20];
    data[0] = 20; // DROPFILES.pFiles points to the list after the header.
    data[16] = 1; // DROPFILES.fWide
    let paths = paths
        .iter()
        .flat_map(|path| path.as_os_str().encode_wide().chain([0]));
    data.extend(wide_bytes(paths.chain([0])));
    data
}

pub(super) struct ClipboardMemory(pub(super) HGLOBAL);

// SAFETY: This uniquely owns an unlocked, process-global allocation. It can
// be freed on another thread. Publication consumes the owner.
unsafe impl Send for ClipboardMemory {}

impl ClipboardMemory {
    pub(super) fn new(data: &[u8]) -> Result<Self> {
        unsafe {
            let memory = Self(GlobalAlloc(GMEM_MOVEABLE, data.len())?);
            let ptr = GlobalLock(memory.0);
            if ptr.is_null() {
                return Err(windows::core::Error::from_win32());
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
            let _ = GlobalUnlock(memory.0);
            Ok(memory)
        }
    }

    fn publish(self, format: u32) -> Result<()> {
        unsafe { SetClipboardData(format, Some(HANDLE(self.0.0)))? };
        // The clipboard now owns the allocation.
        std::mem::forget(self);
        Ok(())
    }
}

impl Drop for ClipboardMemory {
    fn drop(&mut self) {
        let _ = unsafe { GlobalFree(Some(self.0)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_wide_file_lists_with_double_terminator() {
        let data = dropfiles_bytes(&[PathBuf::from("C:\\café.txt"), PathBuf::from("C:\\dir")]);
        assert_eq!(&data[..4], &20u32.to_le_bytes());
        assert_eq!(&data[16..20], &1u32.to_le_bytes());
        assert_eq!(
            &data[20..],
            wide_bytes("C:\\café.txt\0C:\\dir\0\0".encode_utf16())
        );
        let memory = ClipboardMemory::new(&data).unwrap();
        let drop = HDROP(memory.0.0);
        let mut path = [0u16; 32];
        unsafe {
            assert_eq!(DragQueryFileW(drop, u32::MAX, None), 2);
            let length = DragQueryFileW(drop, 1, Some(&mut path));
            assert_eq!(
                String::from_utf16_lossy(&path[..length as usize]),
                "C:\\dir"
            );
        }
    }
}
