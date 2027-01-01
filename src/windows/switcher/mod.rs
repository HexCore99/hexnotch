//! Win32 tasks and live, compositor-owned previews for the Alt+Tab popup.
mod keys;
#[cfg(test)]
pub use keys::send_test_keys;
pub use keys::{Command, Hook, Session};

use super::{app_icons, display, screen_time, window};
use gpui::{Bounds, DisplayId, Pixels, Window};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{
            Dwm::*,
            Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow},
        },
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, w},
};

fn class(hwnd: HWND) -> String {
    let mut buf = [0; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len as usize])
}

#[cfg(test)]
pub fn native_switcher_active() -> bool {
    matches!(
        class(unsafe { GetForegroundWindow() }).as_str(),
        "MultitaskingViewFrame" | "XamlExplorerHostIslandWindow"
    )
}

fn eligible(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if style & WS_EX_APPWINDOW.0 == 0
            && (style & (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 != 0
                || GetWindow(hwnd, GW_OWNER).is_ok())
        {
            return false;
        }

        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        cloaked == 0
            && GetPropW(hwnd, w!("ITaskList_Deleted")).is_invalid()
            && !matches!(
                class(hwnd).as_str(),
                "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "Progman"
                    | "WorkerW"
                    | "Windows.UI.Core.CoreWindow"
                    | "MultitaskingViewFrame"
                    | "XamlExplorerHostIslandWindow"
            )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Target {
    handle: isize,
    pid: u32,
    thread: u32,
}

impl Target {
    #[cfg(test)]
    pub fn identity_fixture(id: isize) -> Self {
        Self {
            handle: id,
            pid: 1,
            thread: 1,
        }
    }

    #[cfg(test)]
    pub fn fixture(window: &Window) -> Self {
        Self::new(window::window_hwnd(window).unwrap())
    }

    fn new(hwnd: HWND) -> Self {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        Self {
            handle: hwnd.0 as isize,
            pid,
            thread,
        }
    }

    fn hwnd(self) -> HWND {
        HWND(self.handle as *mut _)
    }

    pub fn valid(self) -> bool {
        self.thread != 0 && Self::new(self.hwnd()) == self && eligible(self.hwnd())
    }

    pub fn title(self) -> String {
        let mut buf = [0; 512];
        let len = unsafe { GetWindowTextW(self.hwnd(), &mut buf) };
        if len == 0 {
            "Untitled window".into()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }

    // Shell calls may be slow. Only run this on a worker, never on the key path.
    pub fn icon(self) -> Option<image::RgbaImage> {
        let app = unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .ok()
                .and_then(|_| {
                    let id = window::window_app_id(self.hwnd());
                    CoUninitialize();
                    id
                })
        };
        app.and_then(|id| app_icons::read_shell_icon(&id))
            .or_else(|| app_icons::read_file_icon(&screen_time::process_path(self.pid)?))
    }

    pub fn close(self) -> bool {
        self.valid()
            && unsafe { PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() }
    }

    pub fn activate(self) {
        if !self.valid() {
            return;
        }
        let hwnd = self.hwnd();
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
            let popup = GetLastActivePopup(hwnd);
            let focus = if IsWindowVisible(popup).as_bool() {
                popup
            } else {
                hwnd
            };
            if !SetForegroundWindow(focus).as_bool() || IsIconic(hwnd).as_bool() {
                SwitchToThisWindow(hwnd, true);
            }
        }
    }

    pub fn destination(self, monitor: &display::Monitor) -> Option<Bounds<Pixels>> {
        let hwnd = self.hwnd();
        let mut rect = RECT::default();
        unsafe {
            if IsIconic(hwnd).as_bool() {
                return None;
            }
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut rect).cast(),
                size_of::<RECT>() as u32,
            )
            .ok()?;
        }
        let dip = |v: i32| gpui::px(v as f32 / monitor.scale);
        let origin = gpui::point(dip(rect.left), dip(rect.top)) - monitor.bounds.origin;
        let size = gpui::size(dip(rect.right - rect.left), dip(rect.bottom - rect.top));
        let local = Bounds::new(origin, size);
        let screen = Bounds::new(Default::default(), monitor.bounds.size);
        // Skip the flight for full-screen apps and other displays.
        let covers = local.left() <= screen.left()
            && local.top() <= screen.top()
            && local.right() >= screen.right()
            && local.bottom() >= screen.bottom();
        (screen.intersects(&local) && !covers).then_some(local)
    }
}

/// EnumWindows gives Z order, which can put topmost windows above the active app.
pub fn tasks() -> (Vec<Target>, bool) {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        if eligible(hwnd) {
            // The callback is synchronous, and the vector lives until enumeration returns.
            let list = unsafe { &mut *(data.0 as *mut Vec<Target>) };
            list.push(Target::new(hwnd));
        }
        true.into()
    }
    let mut list: Vec<Target> = Vec::new();
    let front = unsafe { GetForegroundWindow() };
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM((&raw mut list) as isize));
    }
    let root = unsafe { GetAncestor(front, GA_ROOTOWNER) };
    let active = list
        .iter()
        .position(|t| t.hwnd() == front)
        .or_else(|| list.iter().position(|t| t.hwnd() == root));
    if let Some(index) = active {
        list[..=index].rotate_right(1);
    }
    (list, active.is_some())
}

pub fn monitor() -> Option<display::Monitor> {
    let front = unsafe { GetForegroundWindow() };
    let id = if front.is_invalid() {
        display::cursor_monitor()?
    } else {
        DisplayId::new(unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) }.0 as u64)
    };
    let screens = display::monitors();
    screens
        .iter()
        .find(|m| m.display_id == id)
        .or(screens.first())
        .cloned()
}

// GPUI normally returns MA_ACTIVATE even for a WS_EX_NOACTIVATE popup.
unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
        WM_NCDESTROY => unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(popup_proc), id);
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wp, lp) }
}

pub fn configure(
    window: &Window,
    monitor: &display::Monitor,
) -> Result<(), Box<dyn std::error::Error>> {
    let hwnd = window::window_hwnd(window)?;
    window::remove_window_border(window)?;
    let physical = |v: Pixels| (f32::from(v) * monitor.scale).round() as i32;
    let b = monitor.bounds;
    unsafe {
        if !SetWindowSubclass(hwnd, Some(popup_proc), 1, 0).as_bool() {
            return Err("Could not install Alt+Tab window handler".into());
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            ((style & !WS_CAPTION.0) | WS_POPUP.0) as isize,
        );
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex | WS_EX_NOACTIVATE.0) as isize);
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            physical(b.origin.x),
            physical(b.origin.y),
            physical(b.size.width),
            physical(b.size.height),
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )?;
    }
    Ok(())
}

pub fn click_through(window: &Window) {
    if let Ok(hwnd) = window::window_hwnd(window) {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                (ex | (WS_EX_LAYERED | WS_EX_TRANSPARENT).0) as isize,
            );
            let _ = SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA);
        }
    }
}

pub struct Thumbnail {
    handle: isize,
    placed: Option<(RECT, u8)>,
}

fn placement(bounds: Bounds<Pixels>, scale: f32, opacity: f32) -> (RECT, u8) {
    let px = |v: Pixels| (f32::from(v) * scale).round() as i32;
    (
        RECT {
            left: px(bounds.left()),
            top: px(bounds.top()),
            right: px(bounds.right()),
            bottom: px(bounds.bottom()),
        },
        (255. * opacity) as u8,
    )
}

impl Thumbnail {
    pub fn register(window: &Window, target: Target) -> Option<(Self, f32)> {
        let dest = window::window_hwnd(window).ok()?;
        let thumb = Self {
            handle: unsafe { DwmRegisterThumbnail(dest, target.hwnd()) }.ok()?,
            placed: None,
        };
        let size = unsafe { DwmQueryThumbnailSourceSize(thumb.handle) }.ok()?;
        // Some minimized apps expose only a narrow title strip.
        (size.cx >= 170 && size.cy >= 85).then_some((thumb, size.cx as f32 / size.cy as f32))
    }

    pub fn place(&mut self, bounds: Bounds<Pixels>, scale: f32, opacity: f32) -> bool {
        // DWM keeps the preview live. Late spring frames and icon redraws
        // often produce exactly the same physical pixels and opacity.
        let next = placement(bounds, scale, opacity);
        if self.placed == Some(next) {
            return true;
        }
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY,
            fVisible: true.into(),
            opacity: next.1,
            rcDestination: next.0,
            ..Default::default()
        };
        let ok = unsafe { DwmUpdateThumbnailProperties(self.handle, &props).is_ok() };
        self.placed = ok.then_some(next);
        ok
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.handle);
        }
    }
}

#[cfg(test)]
pub fn click_backdrop(window: &Window) {
    let hwnd = window::window_hwnd(window).unwrap();
    unsafe {
        let result = SendMessageW(hwnd, WM_MOUSEACTIVATE, None, None);
        assert_eq!(result.0, MA_NOACTIVATE as isize);
        for msg in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0x00100010)).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn thumbnail_placement_matches_physical_pixels_and_opacity() {
        let bounds = |x| Bounds::new(point(px(x), px(8.)), size(px(160.), px(96.)));
        let first = placement(bounds(-4.), 1.25, 1.);
        assert_eq!(first.0.left, -5);
        assert_eq!(first.0.right, 195);
        assert_eq!(first.1, 255);
        assert_eq!(first, placement(bounds(-3.9), 1.25, 1.));
        assert_ne!(first, placement(bounds(-3.5), 1.25, 1.));
        assert_ne!(first, placement(bounds(-4.), 1.25, 0.99));
        assert_ne!(first, placement(bounds(-4.), 1.5, 1.));
    }
}
