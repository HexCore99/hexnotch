//! The WinEvent listener is installed on the GPUI message thread. Callbacks
//! post work to the controller. A mouse hook tracks the source of a held drag
//! for custom title bars. No polling or window enumeration while idle.
mod gesture;
mod snap;
use super::{
    display::{self, Monitor},
    meter::{GameRules, games},
    task_manager::sys,
    window,
};
use crate::tiling::{Key, Rect};
use ::windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{Dwm::*, Gdi::*},
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_SHIFT},
            Shell::{IVirtualDesktopManager, ShellExecuteW, VirtualDesktopManager},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HSTRING, PCWSTR, w},
};
pub use gesture::{drag_origin, release_point};
pub use snap::Snap;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug)]
pub enum Event {
    Begin(Key),
    End(Key),
    Changed,
    Cancel,
}
thread_local! {
    static SENDER: RefCell<Option<async_channel::Sender<Event>>> = const { RefCell::new(None) };
    static PANEL: Cell<isize> = const { Cell::new(0) };
    static MOVING: Cell<bool> = const { Cell::new(false) };
    static WHEEL: Cell<Option<i32>> = const { Cell::new(None) };
    static DIRTY: Cell<bool> = const { Cell::new(false) };
}
pub fn moving() -> bool {
    MOVING.get() || gesture::in_progress()
}
pub(super) fn is_panel(h: HWND) -> bool {
    PANEL.get() == h.0 as isize
}
pub fn clear_panel() {
    PANEL.set(0)
}
pub fn escape() {
    if moving() || PANEL.get() != 0 {
        send(Event::Cancel)
    }
}
fn send(event: Event) {
    SENDER.with_borrow(|s| {
        if let Some(s) = s {
            let _ = s.try_send(event);
        }
    });
}
unsafe extern "system" fn win_event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if hwnd.is_invalid() {
        return;
    }
    match event {
        EVENT_SYSTEM_MOVESIZESTART if held() => gesture::begin(key(hwnd)),
        EVENT_SYSTEM_MOVESIZEEND => send(Event::End(key(hwnd))),
        EVENT_SYSTEM_MOVESIZESTART => {}
        _ => {
            if object != 0 || child != 0 {
                return;
            }
            if event != EVENT_OBJECT_DESTROY && unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
                return;
            }
            if !DIRTY.replace(true) {
                send(Event::Changed)
            }
        }
    }
}
pub fn clear_changes() {
    DIRTY.set(false)
}
pub struct Watch(Vec<HWINEVENTHOOK>, Option<HHOOK>);
impl Watch {
    pub fn install(tx: async_channel::Sender<Event>, auto: bool) -> Option<Self> {
        let mut watch = Self(vec![], None);
        for (low, high) in [
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        ] {
            if !auto && low != EVENT_SYSTEM_MOVESIZESTART {
                continue;
            }
            let h = unsafe {
                SetWinEventHook(
                    low,
                    high,
                    None,
                    Some(win_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if h.is_invalid() {
                return None;
            }
            watch.0.push(h);
        }
        DIRTY.set(false);
        watch.1 = unsafe {
            GetModuleHandleW(None)
                .ok()
                .and_then(|m| SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), Some(m.into()), 0).ok())
        };
        SENDER.with_borrow_mut(|s| *s = Some(tx));
        Some(watch)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        SENDER.with_borrow_mut(|s| *s = None);
        if let Some(h) = self.1.take() {
            unsafe {
                let _ = UnhookWindowsHookEx(h);
            }
        }
        gesture::reset();
        for h in self.0.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

unsafe extern "system" fn mouse(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && matches!(msg.0 as u32, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE)
    {
        gesture::pointer(msg.0 as u32, unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) });
    }
    if code == HC_ACTION as i32
        && msg.0 as u32 == WM_MOUSEWHEEL
        && let Some(amount) = WHEEL.get()
        && held()
    {
        let delta = (unsafe { (*(data.0 as *const MSLLHOOKSTRUCT)).mouseData } >> 16) as i16;
        WHEEL.set(Some(amount.saturating_add(delta as i32)));
        return LRESULT(1);
    }
    unsafe { CallNextHookEx(None, code, msg, data) }
}
pub struct DragGuard;
impl DragGuard {
    pub fn start() -> Self {
        MOVING.set(true);
        Self
    }
    pub fn scroll(&mut self, enabled: bool) -> i32 {
        if !enabled {
            WHEEL.set(None);
            return 0;
        }
        let amount = WHEEL.get().unwrap_or(0);
        WHEEL.set(Some(amount % 120));
        (amount / 120).clamp(-20, 20)
    }
}
impl Drop for DragGuard {
    fn drop(&mut self) {
        self.scroll(false);
        MOVING.set(false)
    }
}

pub fn held() -> bool {
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 }
}
pub fn shift() -> bool {
    unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 }
}
pub fn cancelled() -> bool {
    unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0 }
}
pub fn cursor() -> Option<(i32, i32)> {
    window::cursor_screen_position().map(|p| (p.x, p.y))
}
pub fn foreground() -> Key {
    key(unsafe { GetForegroundWindow() })
}
fn key(hwnd: HWND) -> Key {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    Key {
        id: hwnd.0 as isize,
        pid,
    }
}
fn hwnd(k: Key) -> HWND {
    HWND(k.id as _)
}
pub fn alive(k: Key) -> bool {
    k.pid != 0 && key(hwnd(k)) == k
}
fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        r: r.right,
        b: r.bottom,
    }
}
pub fn bounds(k: Key) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd(k), &mut r) }.ok()?;
    Some(rect(r))
}
fn attribute<T: Default>(h: HWND, id: DWMWINDOWATTRIBUTE) -> Option<T> {
    let mut data = T::default();
    unsafe { DwmGetWindowAttribute(h, id, (&raw mut data).cast(), size_of::<T>() as u32) }.ok()?;
    Some(data)
}
fn frame(k: Key) -> Option<Rect> {
    attribute::<RECT>(hwnd(k), DWMWA_EXTENDED_FRAME_BOUNDS).map(rect)
}
pub fn visible_bounds(k: Key) -> Option<Rect> {
    frame(k).or_else(|| bounds(k))
}
pub fn minimized(k: Key) -> bool {
    unsafe { IsIconic(hwnd(k)).as_bool() }
}
pub fn maximized(k: Key) -> bool {
    unsafe { IsZoomed(hwnd(k)).as_bool() }
}
#[derive(Clone, Debug)]
pub struct Screen {
    pub monitor: Monitor,
    pub bounds: Rect,
    pub work: Rect,
}
impl Screen {
    pub fn name(&self) -> String {
        self.monitor.identity().to_owned()
    }
    pub fn scale(&self) -> f32 {
        self.monitor.scale
    }
}
pub fn screens() -> Vec<Screen> {
    display::monitors()
        .into_iter()
        .filter_map(|monitor| {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let h = HMONITOR(u64::from(monitor.display_id) as _);
            unsafe { GetMonitorInfoW(h, &mut info) }
                .as_bool()
                .then(|| Screen {
                    monitor,
                    bounds: rect(info.rcMonitor),
                    work: rect(info.rcWork),
                })
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct AppWindow {
    pub key: Key,
    pub title: String,
    pub path: PathBuf,
    pub screen: String,
    pub rect: Rect,
}
impl AppWindow {
    pub fn label(&self) -> String {
        self.path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}
fn eligible(h: HWND) -> bool {
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if !IsWindowVisible(h).as_bool()
            || h == GetShellWindow()
            || style & WS_CHILD.0 != 0
            || style & WS_THICKFRAME.0 == 0
            || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_DLGMODALFRAME.0) != 0
            || GetWindow(h, GW_OWNER).is_ok()
            || attribute::<u32>(h, DWMWA_CLOAKED).unwrap_or(0) != 0
        {
            return false;
        }
        let mut class = [0u16; 128];
        let n = GetClassNameW(h, &mut class) as usize;
        !matches!(
            String::from_utf16_lossy(&class[..n]).as_str(),
            "#32770"
                | "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
        )
    }
}
pub fn movable(k: Key) -> bool {
    alive(k) && k.pid != std::process::id() && eligible(hwnd(k))
}
unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> BOOL {
    if unsafe { IsWindowVisible(h) }.as_bool() {
        unsafe { (*(data.0 as *mut Vec<HWND>)).push(h) };
    }
    BOOL(1)
}
#[derive(Default)]
pub struct Catalog {
    detector: games::Detector,
}
impl Catalog {
    pub fn list(
        &mut self,
        screens: &[Screen],
        rules: &GameRules,
        include_minimized: bool,
    ) -> Vec<AppWindow> {
        let desktop: Option<IVirtualDesktopManager> =
            unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) }.ok();
        let mut handles = Vec::<HWND>::new();
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM((&raw mut handles) as isize));
        }
        handles
            .into_iter()
            .filter_map(|h| {
                let k = key(h);
                if !movable(k)
                    || (!include_minimized && minimized(k))
                    || (!maximized(k) && games::fullscreen(h))
                    || desktop.as_ref().is_some_and(|d| {
                        unsafe { d.IsWindowOnCurrentVirtualDesktop(h) }.is_ok_and(|v| !v.as_bool())
                    })
                {
                    return None;
                }
                let mut buf = [0u16; 512];
                let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
                let path = PathBuf::from(sys::exe_path(k.pid)?);
                if n == 0
                    || !matches!(
                        self.detector.classify_path(&path, rules),
                        games::Match::Unknown | games::Match::Candidate
                    )
                {
                    return None;
                }
                let title = String::from_utf16_lossy(&buf[..n]);
                let monitor = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
                let screen = screens
                    .iter()
                    .find(|s| s.monitor.display_id == gpui::DisplayId::new(monitor.0 as u64))?
                    .name();
                Some(AppWindow {
                    key: k,
                    path,
                    title,
                    screen,
                    rect: frame(k).or_else(|| bounds(k))?,
                })
            })
            .collect()
    }
}

pub fn restore_minimized(k: Key) -> bool {
    if !minimized(k) {
        return true;
    }
    if !movable(k) || unsafe { IsHungAppWindow(hwnd(k)).as_bool() } {
        return false;
    }
    unsafe {
        let _ = ShowWindow(hwnd(k), SW_SHOWNOACTIVATE);
    }
    !minimized(k)
}
/// Query the outer tracking size, then subtract the same invisible frame
/// used for placement. Never wait indefinitely for another process.
pub fn minimum_size(k: Key) -> (i32, i32) {
    if !alive(k) || minimized(k) {
        return (0, 0);
    }
    unsafe {
        let mut info = MINMAXINFO::default();
        info.ptMinTrackSize.x = GetSystemMetrics(SM_CXMINTRACK);
        info.ptMinTrackSize.y = GetSystemMetrics(SM_CYMINTRACK);
        info.ptMaxTrackSize.x = GetSystemMetrics(SM_CXMAXTRACK);
        info.ptMaxTrackSize.y = GetSystemMetrics(SM_CYMAXTRACK);
        let ok = SendMessageTimeoutW(
            hwnd(k),
            WM_GETMINMAXINFO,
            WPARAM(0),
            LPARAM((&raw mut info) as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            25,
            None,
        );
        if ok.0 == 0 {
            return (0, 0);
        }
        let size = info.ptMinTrackSize;
        let (dw, dh) = bounds(k).zip(frame(k)).map_or((0, 0), |(outer, visible)| {
            (
                (outer.width() - visible.width()).clamp(0, 64),
                (outer.height() - visible.height()).clamp(0, 64),
            )
        });
        (size.x.max(dw) - dw, size.y.max(dh) - dh)
    }
}
pub fn place(k: Key, target: Rect) -> bool {
    position(k, target, false)
}
pub fn resize_neighbor(k: Key, target: Rect) {
    position(k, target, true);
}
fn position(k: Key, target: Rect, live: bool) -> bool {
    if !movable(k) || minimized(k) {
        return false;
    }
    let h = hwnd(k);
    unsafe {
        if IsHungAppWindow(h).as_bool() {
            return false;
        }
        if maximized(k) {
            if live {
                return false;
            }
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let Some(outer) = bounds(k) else { return false };
        let visible = frame(k).unwrap_or(outer);
        if visible == target {
            return true;
        }
        let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER;
        if live {
            flags |= SWP_ASYNCWINDOWPOS;
        }
        if SetWindowPos(
            h,
            None,
            target.x + outer.x - visible.x,
            target.y + outer.y - visible.y,
            target.width() + outer.width() - visible.width(),
            target.height() + outer.height() - visible.height(),
            flags,
        )
        .is_err()
        {
            return false;
        }
        live || visible_bounds(k).is_some_and(|r| {
            (r.x - target.x).abs() <= 3
                && (r.y - target.y).abs() <= 3
                && (r.width() - target.width()).abs() <= 3
                && (r.height() - target.height()).abs() <= 3
        })
    }
}
pub fn activate(k: Key) -> bool {
    alive(k) && unsafe { SetForegroundWindow(hwnd(k)).as_bool() }
}
pub fn hide_popup(window: &gpui::Window) {
    if let Ok(h) = window::window_hwnd(window) {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}
pub fn popup(window: &gpui::Window, r: Rect, preview: bool) {
    let Ok(h) = window::window_hwnd(window) else {
        return;
    };
    PANEL.set(h.0 as isize);
    let _ = window::remove_window_border(window);
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        SetWindowLongPtrW(
            h,
            GWL_STYLE,
            ((style & !WS_CAPTION.0) | WS_POPUP.0) as isize,
        );
        let mut ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 | WS_EX_TOOLWINDOW.0;
        if preview {
            ex |= WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0
        } else {
            ex &= !(WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0)
        }
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex as isize);
        let _ = SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            r.x,
            r.y,
            r.width(),
            r.height(),
            SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
    }
}
pub fn multitasking() {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:multitasking"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
pub fn launch(path: &std::path::Path) -> bool {
    if !super::meter::is_executable(path) || !path.is_file() {
        return false;
    }
    if super::startup::is_administrator() {
        return super::startup::shell_execute(path, "").is_ok();
    }
    let target = HSTRING::from(path);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
        .0 as isize
            > 32
    }
}

pub struct Thumbnail(isize);
impl Thumbnail {
    pub fn new(w: &gpui::Window, k: Key, dest: Rect) -> Option<Self> {
        if !alive(k) {
            return None;
        }
        unsafe {
            let id = DwmRegisterThumbnail(window::window_hwnd(w).ok()?, hwnd(k)).ok()?;
            let thumb = Self(id);
            let size = DwmQueryThumbnailSourceSize(id).ok()?;
            let scale = (dest.width() as f32 / size.cx.max(1) as f32)
                .min(dest.height() as f32 / size.cy.max(1) as f32);
            let width = (size.cx as f32 * scale) as i32;
            let height = (size.cy as f32 * scale) as i32;
            let left = dest.x + (dest.width() - width) / 2;
            let top = dest.y + (dest.height() - height) / 2;
            DwmUpdateThumbnailProperties(
                id,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
                    rcDestination: RECT {
                        left,
                        top,
                        right: left + width,
                        bottom: top + height,
                    },
                    fVisible: BOOL(1),
                    ..Default::default()
                },
            )
            .ok()?;
            Some(thumb)
        }
    }
}
impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}
