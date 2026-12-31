use std::{
    cell::Cell,
    ffi::{OsString, c_void},
    mem::MaybeUninit,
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
        Diagnostics::Debug::ReadProcessMemory,
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT},
        Threading::GetCurrentProcess,
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
        },
        Shell::{DefSubclassProc, DragQueryFileW, HDROP, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
            WM_ACTIVATE, WM_CLIPBOARDUPDATE, WM_DESTROYCLIPBOARD, WM_MOUSEACTIVATE, WM_NCDESTROY,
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
    Gif(GifData),
    CachedPng(std::sync::Mutex<std::fs::File>),
}

pub enum GifData {
    Memory(Vec<u8>),
    Cached(std::sync::Mutex<std::fs::File>),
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

// Chromium's file paste reads CF_HDROP, which requires a readable file path.
// Only the selected attachment exists, for the lifetime of clipboard ownership.
pub struct GifTransfer {
    path: tempfile::TempPath,
    gif_bytes: Option<ClipboardMemory>,
}

impl GifTransfer {
    fn file_drop(&self) -> Result<ClipboardMemory> {
        ClipboardMemory::new(&dropfiles_bytes(&[self.path.to_path_buf()]))
    }

    pub fn for_destination(bytes: &[u8], whatsapp: bool) -> std::io::Result<Self> {
        if whatsapp {
            // Offer only the video file. An image format can take precedence
            // over CF_HDROP and put WhatsApp back on its still-image path.
            return Ok(Self {
                path: super::whatsapp::video(bytes).map_err(std::io::Error::other)?,
                gif_bytes: None,
            });
        }
        Self::prepare(bytes)
    }

    pub fn prepare(bytes: &[u8]) -> std::io::Result<Self> {
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_TEMPORARY;
        let mut file = tempfile::Builder::new()
            .prefix("HexNotch-")
            .suffix(".gif")
            .make(|path| {
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .attributes(FILE_ATTRIBUTE_TEMPORARY.0)
                    .open(path)
            })?;
        file.write_all(bytes)?;
        let media = ClipboardMemory::new(bytes).map_err(std::io::Error::other)?;
        Ok(Self {
            path: file.into_temp_path(),
            gif_bytes: Some(media),
        })
    }
}

#[derive(Clone, Copy)]
pub enum GifArea {
    Icon,
    Panel,
    Search,
}

type GifAreas = [Option<gpui::Bounds<gpui::ScaledPixels>>; 3];

fn gif_browse_hit(areas: GifAreas, point: gpui::Point<gpui::ScaledPixels>) -> bool {
    let hit = |area: GifArea| areas[area as usize].is_some_and(|bounds| bounds.contains(&point));
    hit(GifArea::Icon) || (hit(GifArea::Panel) && !hit(GifArea::Search))
}

pub struct Watch {
    hwnd: HWND,
    nearby_window: Cell<Option<PasteWindow>>,
    previous_focus: Cell<Option<HWND>>,
    gif_target: Cell<Option<PasteDestination>>,
    gif: Cell<Option<tempfile::TempPath>>,
    gif_areas: Cell<GifAreas>,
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
            previous_focus: Cell::new(None),
            gif_target: Cell::new(None),
            gif: Cell::new(None),
            gif_areas: Cell::default(),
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

    pub fn take_pending(&self) -> bool {
        self.pending.replace(false)
    }

    pub fn remember_foreground(&self) {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground != self.hwnd && !foreground.is_invalid() {
            let window = external_window(foreground);
            self.nearby_window.set(window);
            self.previous_focus
                .set(window.and_then(|w| focused_control(w.thread)));
            if self.gif_target.get().is_some() {
                self.gif_target.set(self.saved_destination());
            }
        }
    }

    pub fn restore(&self, payload: &Payload, expected: u32) -> Result<u32> {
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
            Payload::CachedPng(_) | Payload::Gif(_) => {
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
        self.publish(formats, expected)
    }

    fn publish(&self, formats: Vec<(u32, ClipboardMemory)>, expected: u32) -> Result<u32> {
        let marker = ClipboardMemory::new(&[1])?;
        let _open = Open::new(Some(self.hwnd))?;
        if expected != sequence() {
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_ABORT,
            ));
        }
        unsafe { EmptyClipboard()? };
        marker.publish(registered("WiNotchClipboardRestore"))?;
        for (format, memory) in formats {
            memory.publish(format)?;
        }
        // Windows finalizes sequence changes when the clipboard is closed.
        drop(_open);
        Ok(sequence())
    }

    pub fn clear_gif_areas(&self) {
        self.gif_areas.set(Default::default());
    }

    pub fn set_gif_area(&self, area: GifArea, bounds: gpui::Bounds<gpui::ScaledPixels>) {
        let mut areas = self.gif_areas.get();
        areas[area as usize] = Some(bounds);
        self.gif_areas.set(areas);
    }

    fn browsing_gifs(&self) -> bool {
        use windows::Win32::Graphics::Gdi::ScreenToClient;
        let Some(mut cursor) = super::window::cursor_screen_position() else {
            return false;
        };
        if !unsafe { ScreenToClient(self.hwnd, &mut cursor) }.as_bool() {
            return false;
        }
        gif_browse_hit(
            self.gif_areas.get(),
            gpui::point((cursor.x as f32).into(), (cursor.y as f32).into()),
        )
    }

    pub fn set_gif_open(&self, open: bool) {
        self.gif_target.set(None);
        if open {
            self.remember_foreground();
            self.gif_target.set(self.saved_destination());
        }
    }

    fn saved_destination(&self) -> Option<PasteDestination> {
        Some(PasteDestination {
            window: self.nearby_window.get()?,
            focus: self.previous_focus.get(),
        })
    }

    // Capture synchronously on click. Blurring the search field or yielding
    // to GPUI can dispatch WA_INACTIVE and erase the general clipboard target.
    pub fn paste_destination(&self) -> Option<PasteDestination> {
        let current = unsafe { GetForegroundWindow() };
        PasteDestination::resolve(
            current,
            self.hwnd,
            self.saved_destination().or(self.gif_target.get()),
            |hwnd| {
                let window = external_window(hwnd)?;
                Some(PasteDestination {
                    window,
                    focus: focused_control(window.thread),
                })
            },
        )
    }

    // Hand focus back while Windows still associates the user's click with
    // this window. Do not try to take focus again after a network request.
    pub async fn prepare_paste(
        &self,
        destination: Option<PasteDestination>,
        executor: &gpui::BackgroundExecutor,
    ) -> std::result::Result<PasteDestination, &'static str> {
        let current = unsafe { GetForegroundWindow() };
        let mut destination = destination.ok_or("Copied. No previous app.")?;
        let window = destination.window;
        if external_window(window.hwnd) != Some(window) {
            return Err("Copied. Previous app closed.");
        }
        // MA_NOACTIVATE can leave the foreground HWND null after the
        // mouse capture is released. Waiting alone won't reactivate the app.
        if needs_activation(current, self.hwnd) {
            unsafe {
                let _ = SetForegroundWindow(window.hwnd);
            }
        } else if current != window.hwnd {
            return Err("Copied. App changed.");
        }
        // Activation is asynchronous. A frame or another child can have
        // focus first, especially when switching back from picker search.
        for _ in 0..30 {
            executor.timer(std::time::Duration::from_millis(20)).await;
            if destination.ready(self)? {
                return Ok(destination);
            }
        }
        Err("Copied. Couldn’t restore focus.")
    }

    pub fn copy_gif(&self, transfer: GifTransfer, expected: u32) -> Result<u32> {
        let mut formats = vec![
            (CF_HDROP.0.into(), transfer.file_drop()?),
            (
                registered("Preferred DropEffect"),
                ClipboardMemory::new(&1u32.to_le_bytes())?,
            ),
        ];
        if let Some(bytes) = transfer.gif_bytes {
            formats.push((registered("image/gif"), bytes));
        }
        let restored = self.publish(formats, expected)?;
        self.gif.set(Some(transfer.path));
        if unsafe { GetClipboardOwner().ok() } != Some(self.hwnd) || !available(CF_HDROP.0.into()) {
            self.gif.take();
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_FAIL,
            ));
        }
        Ok(restored)
    }
}

// Only the notch or a missing foreground may be replaced. A different app
// taking focus while the item loads always cancels automatic paste.
fn needs_activation(current: HWND, notch: HWND) -> bool {
    current == notch || current.is_invalid()
}

fn send_paste() -> bool {
    unsafe {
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
        sent == inputs.len() as u32
    }
}

// Windows may restore focus to a frame or a different child briefly
// before the original editor receives focus. Never send keys in that gap.
fn editor_ready(expected: Option<HWND>, actual: Option<HWND>, modifiers: bool) -> bool {
    !modifiers && actual.is_some_and(|hwnd| expected.is_none_or(|editor| editor == hwnd))
}

fn modifiers_down() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
}

fn focused_control(thread: u32) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo};
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(thread, &mut info) }.ok()?;
    (!info.hwndFocus.is_invalid()).then_some(info.hwndFocus)
}

#[derive(Clone, Copy)]
pub struct PasteDestination {
    window: PasteWindow,
    focus: Option<HWND>,
}

impl PasteDestination {
    pub fn is_whatsapp(self) -> bool {
        super::whatsapp::is_whatsapp(self.window.process)
    }

    fn resolve(
        current: HWND,
        notch: HWND,
        saved: Option<Self>,
        live: impl FnOnce(HWND) -> Option<Self>,
    ) -> Option<Self> {
        if needs_activation(current, notch) {
            saved
        } else {
            live(current)
        }
    }

    // Wait for the actual editor, not just its top-level window. Once it is
    // ready, pin that exact control through the rest of the download.
    fn ready(&mut self, watch: &Watch) -> std::result::Result<bool, &'static str> {
        let current = unsafe { GetForegroundWindow() };
        if current == watch.hwnd || current.is_invalid() {
            return Ok(false);
        }
        if current != self.window.hwnd || external_window(current) != Some(self.window) {
            return Err("Copied. App changed.");
        }
        let actual = focused_control(self.window.thread);
        if !editor_ready(self.focus, actual, modifiers_down()) {
            return Ok(false);
        }
        self.focus = actual;
        Ok(true)
    }

    pub fn paste(self, watch: &Watch, restored: u32) -> std::result::Result<(), &'static str> {
        // Recheck immediately before sending the single Ctrl+V. The original
        // editor may have disappeared while a GIF or bitmap was loading.
        if unsafe { GetForegroundWindow() } != self.window.hwnd
            || external_window(self.window.hwnd) != Some(self.window)
        {
            return Err("Copied. App changed.");
        }
        if !editor_ready(
            self.focus,
            focused_control(self.window.thread),
            modifiers_down(),
        ) {
            return Err("Copied. Input focus changed.");
        }
        if sequence() != restored || unsafe { GetClipboardOwner().ok() } != Some(watch.hwnd) {
            return Err("Clipboard changed. Paste skipped.");
        }
        send_paste()
            .then_some(())
            .ok_or("Copied. Windows blocked paste.")
    }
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
        WM_DESTROYCLIPBOARD => {
            watch.gif.take();
        }
        WM_CLIPBOARDUPDATE if watch.enabled.get() => {
            watch.pending.set(true);
            let _ = watch.changed.try_send(());
        }
        WM_MOUSEACTIVATE => {
            watch.remember_foreground();
            // Keep the browser active from the first navigation click through
            // browsing and selection. Only the search field needs keyboard focus.
            if watch.nearby_window.get().is_some() && watch.browsing_gifs() {
                return LRESULT(windows::Win32::UI::WindowsAndMessaging::MA_NOACTIVATE as isize);
            }
        }
        WM_ACTIVATE => {
            if wparam.0 & 0xffff != 0 {
                let previous = HWND(lparam.0 as *mut _);
                // Windows may omit the previous HWND on cross-thread activation.
                // Keep the control sampled before the shortcut or mouse click.
                if !previous.is_invalid() {
                    let window = external_window(previous);
                    if watch.nearby_window.replace(window) != window {
                        watch.previous_focus.set(None);
                    }
                    if window.is_some() && watch.gif_target.get().is_some() {
                        watch.gif_target.set(watch.saved_destination());
                    }
                }
            } else {
                let next = HWND(lparam.0 as *mut _);
                if !next.is_invalid()
                    && watch
                        .gif_target
                        .get()
                        .is_some_and(|d| d.window.hwnd != next)
                {
                    watch.gif_target.set(None);
                }
                watch.nearby_window.set(None);
                watch.previous_focus.set(None);
            }
        }
        WM_NCDESTROY => unsafe {
            watch.gif.take();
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
    fn new(hwnd: Option<HWND>) -> Result<Self> {
        unsafe { OpenClipboard(hwnd)? };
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

// A clipboard owner can render a format on demand. Keep that wait and the
// subsequent copies off the event loop. The calling thread opens and closes it.
pub fn read_history() -> Result<Option<Payload>> {
    let _open = Open::new(None)?;
    Ok(read_open())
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
    let handle = HGLOBAL(unsafe { GetClipboardData(format) }.ok()?.0);
    copy_global_bytes(handle, max)
}

fn copy_global_bytes(handle: HGLOBAL, max: usize) -> Option<Vec<u8>> {
    let len = unsafe { GlobalSize(handle) };
    if len == 0 || len > max {
        return None;
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).ok()?;
    let source = unsafe { GlobalLock(handle) };
    if source.is_null() {
        return None;
    }
    let copied = read_clipboard_buffer(source, &mut bytes.spare_capacity_mut()[..len]);
    let _ = unsafe { GlobalUnlock(handle) };
    if !copied {
        return None;
    }
    // Windows filled exactly the reserved prefix.
    unsafe { bytes.set_len(len) };
    Some(bytes)
}

fn read_clipboard_buffer(source: *const c_void, output: &mut [MaybeUninit<u8>]) -> bool {
    let len = output.len();
    let destination = output.as_mut_ptr();
    // The CF_DIB address in the crash dump overlapped our destination.
    // Reject aliases and let Windows
    // probe the remaining foreign memory instead of creating a Rust slice.
    if source.addr().abs_diff(destination.addr()) < len {
        return false;
    }
    let mut read = 0;
    let copied = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            source,
            destination.cast(),
            len,
            Some(&mut read),
        )
        .is_ok()
    };
    copied && read == len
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

    fn animated_fixture() -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut enc = image::codecs::gif::GifEncoder::new(&mut bytes);
        for value in [12, 100] {
            let pixels = image::RgbaImage::from_pixel(4, 4, image::Rgba([value, 0, 0, 255]));
            enc.encode_frame(image::Frame::new(pixels)).unwrap();
        }
        drop(enc);
        bytes
    }

    #[test]
    fn clipboard_copy_rejects_reused_and_unreadable_addresses() {
        let mut output = [MaybeUninit::uninit(); 8];
        let address = output.as_ptr().cast::<c_void>();
        assert!(!read_clipboard_buffer(address, &mut output));
        assert!(!read_clipboard_buffer(
            std::ptr::without_provenance(1),
            &mut output,
        ));

        let original = b"CF_DIB test buffer";
        let memory = ClipboardMemory::new(original).unwrap();
        assert_eq!(copy_global_bytes(memory.0, 1024).unwrap(), original);
        assert!(copy_global_bytes(memory.0, 4).is_none());
    }

    #[test]
    fn gif_browsing_preserves_focus_except_for_search() {
        use gpui::{Bounds, point, px, size};
        let rect =
            |x, y, w, h| Some(Bounds::new(point(px(x), px(y)), size(px(w), px(h))).scale(1.5));
        let areas = [
            rect(420., 0., 28., 31.),
            rect(20., 32., 660., 300.),
            rect(20., 37., 470., 32.),
        ];
        let hit = |x, y| gif_browse_hit(areas, point(px(x), px(y)).scale(1.5));
        assert!(hit(435., 14.));
        assert!(!hit(395., 14.));
        assert!(!hit(340., 54.));
        assert!(hit(550., 54.));
        assert!(hit(340., 150.));
        assert!(!hit(340., 350.));
    }

    #[test]
    fn picker_click_recovers_live_editor_without_cached_window() {
        let mut handles = [0u8; 3];
        let [notch, app, editor] = handles
            .each_mut()
            .map(|p| HWND(std::ptr::from_mut(p).cast()));
        let live = |hwnd| {
            assert_eq!(hwnd, app);
            Some(PasteDestination {
                window: PasteWindow {
                    hwnd,
                    thread: 1,
                    process: 2,
                },
                focus: Some(editor),
            })
        };
        assert!(!needs_activation(app, notch));
        let target = PasteDestination::resolve(app, notch, None, live).unwrap();
        assert_eq!(target.focus, Some(editor));
        for current in [notch, HWND::default()] {
            assert!(needs_activation(current, notch));
            let saved =
                PasteDestination::resolve(current, notch, Some(target), |_| panic!()).unwrap();
            assert_eq!(saved.window.hwnd, app);
            assert_eq!(saved.focus, Some(editor));
        }
        // An ineligible foreground (e.g. the taskbar) must not fall back to a stale app.
        assert!(PasteDestination::resolve(app, notch, Some(target), |_| None).is_none());
    }

    #[test]
    fn paste_waits_for_the_original_editor_and_modifier_release() {
        let mut controls = [0u8; 2];
        let editor = Some(HWND(std::ptr::from_mut(&mut controls[0]).cast()));
        let other = Some(HWND(std::ptr::from_mut(&mut controls[1]).cast()));
        assert!(!editor_ready(editor, None, false));
        assert!(!editor_ready(editor, other, false));
        assert!(!editor_ready(editor, editor, true));
        assert!(editor_ready(editor, editor, false));
        assert!(!editor_ready(None, None, false));
        assert!(editor_ready(None, editor, false));
    }

    #[test]
    fn gif_transfer_exposes_original_animation_until_released() {
        let bytes = animated_fixture();
        let transfer = GifTransfer::prepare(&bytes).unwrap();
        let path = transfer.path.to_path_buf();
        assert_eq!(path.extension().unwrap(), "gif");
        // Exercise a file-paste consumer without changing the system clipboard.
        let memory = transfer.file_drop().unwrap();
        let files = HDROP(memory.0.0);
        let mut name = [0u16; 32768];
        let len = unsafe {
            assert_eq!(DragQueryFileW(files, u32::MAX, None), 1);
            DragQueryFileW(files, 0, Some(&mut name))
        };
        let received = PathBuf::from(OsString::from_wide(&name[..len as usize]));
        assert_eq!(received, path);
        let data = std::fs::read(&received).unwrap();
        assert_eq!(data, bytes);
        use image::AnimationDecoder;
        let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(data)).unwrap();
        assert_eq!(decoder.into_frames().collect_frames().unwrap().len(), 2);
        drop(transfer);
        assert!(!path.exists());
    }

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
