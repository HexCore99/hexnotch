use ::windows::Win32::Foundation::{
    ERROR_SUCCESS, GetLastError, LPARAM, LRESULT, POINT, SetLastError, WPARAM,
};
use ::windows::Win32::Graphics::Gdi::{
    COMPLEXREGION, ClientToScreen, CombineRgn, CreatePolygonRgn, CreateRectRgnIndirect,
    DeleteObject, GetMonitorInfoW, GetWindowRgnBox, HRGN, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, RGN_OR, SIMPLEREGION, ScreenToClient, SetWindowRgn, WINDING,
};
use ::windows::Win32::UI::HiDpi::GetDpiForWindow;
use ::windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetCursorPos,
    GetPropW, GetWindow, GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST, IsIconic, IsWindowVisible,
    RemovePropW, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow,
    SetPropW, SetWindowLongPtrW, SetWindowPos, ShowWindow, ShowWindowAsync,
    USER_DEFAULT_SCREEN_DPI, WS_CAPTION, WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
};
use ::windows::Win32::{
    Foundation::{E_FAIL, HANDLE, HWND, RECT},
    Graphics::Dwm::{
        DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_CLOAKED, DWMWA_COLOR_NONE,
        DWMWA_NCRENDERING_POLICY, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND, DWMWINDOWATTRIBUTE, DwmFlush, DwmGetWindowAttribute,
        DwmSetWindowAttribute,
    },
    Storage::EnhancedStorage::PKEY_AppUserModel_ID,
    System::Com::StructuredStorage::{PropVariantClear, PropVariantToString},
    UI::{
        Shell::{
            DefSubclassProc,
            PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            RemoveWindowSubclass, SetWindowSubclass,
        },
        WindowsAndMessaging::{HTCLIENT, WM_NCDESTROY, WM_NCHITTEST},
    },
};
use ::windows::core::{BOOL, Error, PCWSTR, w};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::display::Monitor;
use crate::notch_geometry::{Anchor, Edge};

unsafe extern "system" fn notch_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    laparam: LPARAM,
    subclass_id: usize,
    _data: usize,
) -> LRESULT {
    if message == ::windows::Win32::UI::WindowsAndMessaging::WM_POWERBROADCAST {
        unsafe { super::popups::power_change(wparam, laparam) };
    }
    if message == WM_NCHITTEST {
        return LRESULT(HTCLIENT as isize);
    } else if message == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(notch_window_proc), subclass_id);
        }
    }

    /*
     * DefSubclassProc -> Default Subclass Procedure
     * pass unhandled messages to the next handler. e.g(gpui)
     */
    unsafe { DefSubclassProc(hwnd, message, wparam, laparam) }
}

pub(super) fn window_hwnd(window: &gpui::Window) -> Result<HWND, Box<dyn std::error::Error>> {
    let handle = HasWindowHandle::window_handle(window)?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("Expected a Windows window".into());
    };
    Ok(HWND(handle.hwnd.get() as *mut std::ffi::c_void))
}

const CAPTURE_HIDDEN: PCWSTR = w!("HexNotch.HiddenForCapture");

fn capture_hidden(hwnd: HWND) -> bool {
    !unsafe { GetPropW(hwnd, CAPTURE_HIDDEN) }.is_invalid()
}

/// Owned on the window thread until the capture overlay closes or startup fails.
pub(crate) struct CaptureVisibility {
    hwnd: HWND,
    transitions_disabled: Option<BOOL>,
}

impl CaptureVisibility {
    pub(crate) fn hide(window: &gpui::Window) -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let hwnd = window_hwnd(window)?;
        if capture_hidden(hwnd) {
            return Ok(None);
        }
        unsafe {
            SetPropW(hwnd, CAPTURE_HIDDEN, Some(HANDLE(hwnd.0)))?;
            let mut previous = BOOL(0);
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&mut previous as *mut BOOL).cast(),
                size_of::<BOOL>() as u32,
            );
            let disabled = BOOL(1);
            let transitions_disabled = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&disabled as *const BOOL).cast(),
                size_of::<BOOL>() as u32,
            )
            .ok()
            .map(|()| previous);
            let visibility = Self {
                hwnd,
                transitions_disabled,
            };
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_HIDEWINDOW
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOACTIVATE
                    | SWP_NOZORDER
                    | SWP_NOOWNERZORDER,
            )?;
            // Flush the window thread's composition change before the capture worker starts.
            let _ = DwmFlush();
            Ok(Some(visibility))
        }
    }
}

impl Drop for CaptureVisibility {
    fn drop(&mut self) {
        unsafe {
            if RemovePropW(self.hwnd, CAPTURE_HIDDEN).is_ok() {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                if let Some(previous) = self.transitions_disabled {
                    let _ = DwmSetWindowAttribute(
                        self.hwnd,
                        DWMWA_TRANSITIONS_FORCEDISABLED,
                        (&previous as *const BOOL).cast(),
                        size_of::<BOOL>() as u32,
                    );
                }
            }
        }
    }
}

pub fn pin_notes_window(
    window: &gpui::Window,
    pinned: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use ::windows::Win32::UI::WindowsAndMessaging::HWND_NOTOPMOST;
    let hwnd = window_hwnd(window)?;
    // Borrow the live editor HWND. Only change its z-order.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST }),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )?;
    }
    Ok(())
}

/// Windows' hit test respects the actual window region and windows above it.
/// Unlike the backend's cached hover state, this also works when placement
/// changes underneath a stationary cursor.
pub fn cursor_on_window(window: &gpui::Window) -> bool {
    let Ok(hwnd) = window_hwnd(window) else {
        return false;
    };
    cursor_screen_position().is_some_and(|cursor| unsafe { WindowFromPoint(cursor) } == hwnd)
}

// A floating notch can be below the point where the pointer stops at the
// monitor edge. Limit the hover bridge to the resting notch's width,
// leaving the actual HWND region and click-through behavior unchanged.
pub fn cursor_in_notch_gap(window: &gpui::Window, width: f32, edge: Edge) -> bool {
    let Ok(hwnd) = window_hwnd(window) else {
        return false;
    };
    let Some(cursor) = cursor_screen_position() else {
        return false;
    };
    let mut outer = RECT::default();
    let mut visible = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut outer) }.is_err() {
        return false;
    }
    let kind = unsafe { GetWindowRgnBox(hwnd, &mut visible) };
    if kind != SIMPLEREGION && kind != COMPLEXREGION {
        return false;
    }
    visible.left += outer.left;
    visible.right += outer.left;
    visible.top += outer.top;
    visible.bottom += outer.top;
    let visible = edge_rect(edge, visible);
    let cursor = edge_point(edge, cursor);
    if cursor.y >= visible.top {
        return false;
    }

    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return false;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let scale = if dpi == 0 {
        window.scale_factor()
    } else {
        dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32
    };
    let width = (width * scale).round() as i32;
    // Verify that the adjacent visible notch belongs to this window. An
    // obscuring window must not activate the notch through the gap.
    top_gap_probe(cursor, edge_rect(edge, info.rcWork), visible, width)
        .map(|probe| screen_point(edge, probe))
        .is_some_and(|probe| unsafe { WindowFromPoint(probe) } == hwnd)
}

// Work in coordinates along the edge and inward. RECT ends are exclusive,
// whereas a reflected cursor still has to name the same device pixel.
fn edge_point(edge: Edge, p: POINT) -> POINT {
    let (x, y) = edge.axes((p.x, p.y));
    POINT {
        x,
        y: if matches!(edge, Edge::Bottom | Edge::Right) {
            !y
        } else {
            y
        },
    }
}

fn screen_point(edge: Edge, p: POINT) -> POINT {
    let y = if matches!(edge, Edge::Bottom | Edge::Right) {
        !p.y
    } else {
        p.y
    };
    let (x, y) = edge.axes((p.x, y));
    POINT { x, y }
}

fn edge_rect(edge: Edge, rect: RECT) -> RECT {
    let (left, top) = edge.axes((rect.left, rect.top));
    let (right, bottom) = edge.axes((rect.right, rect.bottom));
    let (top, bottom) = if matches!(edge, Edge::Bottom | Edge::Right) {
        (-bottom, -top)
    } else {
        (top, bottom)
    };
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn screen_rect(edge: Edge, rect: RECT) -> RECT {
    let (top, bottom) = if matches!(edge, Edge::Bottom | Edge::Right) {
        (-rect.bottom, -rect.top)
    } else {
        (rect.top, rect.bottom)
    };
    let (left, top) = edge.axes((rect.left, top));
    let (right, bottom) = edge.axes((rect.right, bottom));
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn notch_region(edge: Edge, local: RECT, radius: i32) -> HRGN {
    if radius <= 0 {
        return unsafe { CreateRectRgnIndirect(&screen_rect(edge, local)) };
    }
    // Trace the same outward-rounded pixel rows in one GDI call. Mirror the
    // first shoulder in reverse order so the outline winds around the body.
    let mut points = Vec::with_capacity(4 * (radius as usize + 1));
    let mut x = local.left - radius;
    points.push(POINT { x, y: local.top });
    for row in 1..=radius {
        let inward = ((radius * radius - (radius - row).pow(2)) as f32).sqrt() as i32;
        let next = local.left - radius + inward;
        if next != x {
            let y = local.top + row;
            points.push(POINT { x, y });
            points.push(POINT { x: next, y });
            x = next;
        }
    }
    if local.bottom > local.top + radius {
        points.push(POINT { x, y: local.bottom });
    }
    for i in (0..points.len()).rev() {
        let p = points[i];
        points.push(POINT {
            x: local.right + (local.left - p.x),
            y: p.y,
        });
    }
    for p in &mut points {
        if matches!(edge, Edge::Bottom | Edge::Right) {
            p.y = -p.y;
        }
        (p.x, p.y) = edge.axes((p.x, p.y));
    }
    unsafe { CreatePolygonRgn(&points, WINDING) }
}

#[test]
fn notch_region_matches_outward_rounded_shoulder_rows_on_every_edge() {
    use ::windows::Win32::Graphics::Gdi::EqualRgn;

    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        for radius in [0, 1, 8, 12, 15, 18, 24, 36] {
            for depth in [radius.max(1), 264] {
                let local = RECT {
                    left: -220,
                    top: -32,
                    right: 260,
                    bottom: -32 + depth,
                };
                let actual = notch_region(edge, local, radius);
                let expected = unsafe { CreateRectRgnIndirect(&screen_rect(edge, local)) };
                for y in 0..radius {
                    let dx = radius - ((y * (2 * radius - y)) as f32).sqrt() as i32;
                    let row = screen_rect(
                        edge,
                        RECT {
                            left: local.left - dx,
                            right: local.right + dx,
                            top: local.top + y,
                            bottom: local.top + y + 1,
                        },
                    );
                    unsafe {
                        let strip = CreateRectRgnIndirect(&row);
                        let _ = CombineRgn(Some(expected), Some(expected), Some(strip), RGN_OR);
                        let _ = DeleteObject(strip.into());
                    }
                }
                let equal = unsafe {
                    let equal = EqualRgn(actual, expected).as_bool();
                    let _ = DeleteObject(actual.into());
                    let _ = DeleteObject(expected.into());
                    equal
                };
                assert!(equal, "{edge:?} radius {radius} depth {depth}");
            }
        }
    }
}

fn top_gap_probe(cursor: POINT, monitor: RECT, visible: RECT, width: i32) -> Option<POINT> {
    let panel_width = visible.right - visible.left;
    let panel_height = visible.bottom - visible.top;
    if width <= 0 || panel_width <= 0 || panel_height <= 0 {
        return None;
    }
    let width = width.min(panel_width);
    let left = visible.left + (panel_width - width) / 2;
    if cursor.x < left
        || cursor.x >= left + width
        || cursor.x < monitor.left
        || cursor.x >= monitor.right
        || cursor.y < monitor.top
        || cursor.y >= visible.top
        || cursor.y >= monitor.bottom
    {
        return None;
    }
    Some(POINT {
        x: cursor.x,
        y: visible.top + (panel_height / 2).min((width / 16).max(1)),
    })
}

#[test]
fn shoulder_strips_and_gap_probes_follow_the_edge() {
    let area = RECT {
        left: -900,
        top: 0,
        right: 0,
        bottom: 752,
    };
    for (edge, cursor, expected) in [
        (
            Edge::Left,
            POINT { x: -900, y: 376 },
            POINT { x: -886, y: 376 },
        ),
        (
            Edge::Right,
            POINT { x: -1, y: 376 },
            POINT { x: -15, y: 376 },
        ),
        (
            Edge::Bottom,
            POINT { x: -450, y: 751 },
            POINT { x: -450, y: 737 },
        ),
    ] {
        let screen = edge_rect(edge, area);
        assert_eq!(screen_rect(edge, screen), area);
        let p = edge_point(edge, cursor);
        let strip = RECT {
            left: p.x - 32,
            right: p.x + 32,
            top: screen.top + 10,
            bottom: screen.top + 18,
        };
        let probe = top_gap_probe(p, screen, strip, 64).unwrap();
        assert_eq!(screen_point(edge, probe), expected);
        assert!(
            top_gap_probe(
                POINT {
                    y: screen.top - 1,
                    ..p
                },
                screen,
                strip,
                64
            )
            .is_none()
        );
    }
}

#[test]
fn hover_bridge_covers_only_the_aligned_monitor_gap() {
    let monitor = RECT {
        left: 0,
        top: -360,
        right: 1920,
        bottom: 720,
    };
    let strip = RECT {
        left: 928,
        top: -359,
        right: 992,
        bottom: -351,
    };
    assert!(top_gap_probe(POINT { x: 960, y: -360 }, monitor, strip, 64).is_some());
    assert!(top_gap_probe(POINT { x: 927, y: -360 }, monitor, strip, 64).is_none());
    assert!(top_gap_probe(POINT { x: 992, y: -360 }, monitor, strip, 64).is_none());
    assert!(top_gap_probe(POINT { x: 960, y: -361 }, monitor, strip, 64).is_none());
    assert!(top_gap_probe(POINT { x: 960, y: -359 }, monitor, strip, 64).is_none());

    let compact = RECT {
        left: 856,
        top: -359,
        right: 1064,
        bottom: -329,
    };
    assert!(top_gap_probe(POINT { x: 870, y: -360 }, monitor, compact, 208).is_some());
    assert!(top_gap_probe(POINT { x: 1050, y: -360 }, monitor, compact, 208).is_some());
    assert!(top_gap_probe(POINT { x: 855, y: -360 }, monitor, compact, 208).is_none());
    assert!(top_gap_probe(POINT { x: 1064, y: -360 }, monitor, compact, 208).is_none());

    let expanded = RECT {
        left: 650,
        top: -336,
        right: 1270,
        bottom: -43,
    };
    assert!(top_gap_probe(POINT { x: 960, y: -360 }, monitor, expanded, 64).is_some());
    assert!(top_gap_probe(POINT { x: 960, y: -340 }, monitor, expanded, 64).is_some());
    assert!(top_gap_probe(POINT { x: 800, y: -360 }, monitor, expanded, 64).is_none());
    assert!(top_gap_probe(POINT { x: 870, y: -360 }, monitor, expanded, 208).is_some());
    assert!(top_gap_probe(POINT { x: 1050, y: -360 }, monitor, expanded, 208).is_some());
    assert!(top_gap_probe(POINT { x: 855, y: -360 }, monitor, expanded, 208).is_none());
}

pub fn cursor_in_client_bounds(window: &gpui::Window, bounds: gpui::Bounds<gpui::Pixels>) -> bool {
    let Ok(hwnd) = window_hwnd(window) else {
        return false;
    };
    let Some(mut cursor) = cursor_screen_position() else {
        return false;
    };
    if !unsafe { ScreenToClient(hwnd, &mut cursor) }.as_bool() {
        return false;
    }
    let scale = window.scale_factor();
    bounds.contains(&gpui::point(
        gpui::px(cursor.x as f32 / scale),
        gpui::px(cursor.y as f32 / scale),
    ))
}

pub fn cursor_screen_position() -> Option<POINT> {
    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor) }.ok()?;
    Some(cursor)
}

pub(super) fn focus_app_window(app_id: &str) -> ::windows::core::Result<bool> {
    let mut search = (app_id, None::<HWND>);
    let _ = unsafe {
        EnumWindows(
            Some(find_matching_window),
            LPARAM(std::ptr::from_mut(&mut search) as isize),
        )
    };
    let Some(hwnd) = search.1 else {
        return Ok(false);
    };

    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd).as_bool() {
            return Ok(true);
        }
    }
    Err(Error::new(
        E_FAIL,
        "Windows could not focus the existing app window",
    ))
}

unsafe extern "system" fn find_matching_window(hwnd: HWND, data: LPARAM) -> BOOL {
    // EnumWindows calls this synchronously, while the search is on the stack.
    let (app_id, matched) = unsafe { &mut *(data.0 as *mut (&str, Option<HWND>)) };
    if unsafe { IsWindowVisible(hwnd) }.as_bool()
        && window_app_id(hwnd).is_some_and(|id| id.eq_ignore_ascii_case(app_id))
    {
        *matched = Some(hwnd);
        return false.into();
    }
    true.into()
}

pub(super) fn window_app_id(hwnd: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd) }.ok()?;
    let mut value = unsafe { store.GetValue(&PKEY_AppUserModel_ID) }.ok()?;
    let mut id = [0u16; 129];
    let result = unsafe { PropVariantToString(&value, &mut id) };
    let _ = unsafe { PropVariantClear(&mut value) };
    result.ok()?;
    let end = id.iter().position(|&unit| unit == 0)?;
    Some(String::from_utf16_lossy(&id[..end]))
}

fn overlaps(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn competing_topmost_window_can_be_reordered_without_activation() {
    use ::windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetForegroundWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    use ::windows::core::w;

    struct TestWindow(HWND);
    impl Drop for TestWindow {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
    let make_window = || {
        TestWindow(unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("HexNotch z-order test"),
                WS_POPUP,
                -30000,
                -30000,
                64,
                64,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        })
    };
    let show_topmost = |window: &TestWindow| unsafe {
        SetWindowPos(
            window.0,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        )
        .unwrap();
    };

    let foreground = unsafe { GetForegroundWindow() };
    let notch = make_window();
    let competitor = make_window();
    show_topmost(&notch);
    let mut rect = RECT::default();
    unsafe { GetWindowRect(notch.0, &mut rect).unwrap() };
    assert!(!needs_raise(notch.0, rect));

    let started = std::time::Instant::now();
    for _ in 0..1_000 {
        assert!(!needs_raise(notch.0, rect));
    }
    eprintln!("1,000 unobstructed z-order checks: {:?}", started.elapsed());

    show_topmost(&competitor);
    assert!(needs_raise(notch.0, rect));
    assert!(!needs_raise(
        notch.0,
        RECT {
            left: rect.left + 128,
            right: rect.right + 128,
            ..rect
        },
    ));
    show_topmost(&notch);
    assert!(!needs_raise(notch.0, rect));
    assert!(needs_raise(competitor.0, rect));
    unsafe {
        SetWindowPos(
            notch.0,
            Some(::windows::Win32::UI::WindowsAndMessaging::HWND_NOTOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
        .unwrap()
    };
    assert!(needs_raise(notch.0, rect));
    show_topmost(&notch);
    assert!(!needs_raise(notch.0, rect));
    assert_eq!(unsafe { GetForegroundWindow() }, foreground);
}

fn needs_raise(hwnd: HWND, visible: RECT) -> bool {
    if unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 == 0 {
        return true;
    }

    // Windows permits several topmost windows. Walk only the windows above
    // this one, and stop after a bounded number of handles in case one closes.
    let mut current = hwnd;
    for _ in 0..128 {
        let Ok(above) = (unsafe { GetWindow(current, GW_HWNDPREV) }) else {
            break;
        };
        if above == hwnd || above == current {
            break;
        }
        current = above;
        if !unsafe { IsWindowVisible(above) }.as_bool()
            || unsafe { IsIconic(above) }.as_bool()
            || unsafe { GetWindow(above, GW_OWNER) }.ok() == Some(hwnd)
        {
            continue;
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(above, &mut rect) }.is_err() || !overlaps(visible, rect) {
            continue;
        }
        let mut cloaked = 0u32;
        let _ = unsafe {
            DwmGetWindowAttribute(
                above,
                DWMWA_CLOAKED,
                std::ptr::from_mut(&mut cloaked).cast(),
                size_of_val(&cloaked) as u32,
            )
        };
        if cloaked == 0 {
            return true;
        }
    }
    false
}

pub fn place_notch(
    window: &gpui::Window,
    cx: &gpui::App,
    surface: gpui::Size<gpui::Pixels>,
    visible: gpui::Bounds<gpui::Pixels>,
    anchor: Anchor,
    shoulder: f32,
    monitor: &Monitor,
) -> Result<(), Box<dyn std::error::Error>> {
    let hwnd = window_hwnd(window)?;
    if unsafe { IsIconic(hwnd) }.as_bool() {
        cx.foreground_executor()
            .spawn(async move {
                if !capture_hidden(hwnd) {
                    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                }
            })
            .detach();
        return Ok(());
    }

    let mut outer = RECT::default();
    let mut inner = RECT::default();
    let mut client_origin = POINT::default();

    unsafe {
        GetWindowRect(hwnd, &mut outer)?;
        GetClientRect(hwnd, &mut inner)?;
        ClientToScreen(hwnd, &mut client_origin).ok()?;
    }

    let outer_width = outer.right - outer.left;
    let outer_height = outer.bottom - outer.top;
    let inner_width = inner.right - inner.left;
    let inner_height = inner.bottom - inner.top;

    let scale = monitor.scale;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let window_scale = if dpi == 0 {
        window.scale_factor()
    } else {
        dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32
    };
    let scale_ratio = scale / window_scale;
    let frame_width = ((outer_width - inner_width) as f32 * scale_ratio).round() as i32;
    let frame_height = ((outer_height - inner_height) as f32 * scale_ratio).round() as i32;

    let device_pixels = |pixels| f32::from(pixels) * scale;
    let new_width = device_pixels(surface.width).round() as i32 + frame_width;
    let new_height = device_pixels(surface.height).round() as i32 + frame_height;

    let edge = anchor.edge;
    let depth = match edge {
        Edge::Top => visible.origin.y + visible.size.height,
        Edge::Bottom => surface.height - visible.origin.y,
        Edge::Left => visible.origin.x + visible.size.width,
        Edge::Right => surface.width - visible.origin.x,
    };
    let origin = edge.origin(monitor.work_area, surface, depth, anchor.gap, anchor.center);
    // SetWindowPos moves the outer window. Offset it to place the visible client area.
    let inset_x = ((client_origin.x - outer.left) as f32 * scale_ratio).round() as i32;
    let inset_y = ((client_origin.y - outer.top) as f32 * scale_ratio).round() as i32;
    let x = device_pixels(origin.x).round() as i32 - inset_x;
    let y = device_pixels(origin.y).round() as i32 - inset_y;

    // Limit mouse input to the panel while GPUI draws into a steady client area.
    let client_rect = |bounds: gpui::Bounds<gpui::Pixels>| RECT {
        left: device_pixels(bounds.origin.x).floor() as i32 + inset_x,
        top: device_pixels(bounds.origin.y).floor() as i32 + inset_y,
        right: device_pixels(bounds.origin.x + bounds.size.width).ceil() as i32 + inset_x,
        bottom: device_pixels(bounds.origin.y + bounds.size.height).ceil() as i32 + inset_y,
    };
    let region = client_rect(visible);
    let guide = anchor.guide.map(client_rect);
    let mut current_region = RECT::default();
    let radius = device_pixels(gpui::px(shoulder)).ceil() as i32;
    let local = edge_rect(edge, region);
    let mut full = screen_rect(
        edge,
        RECT {
            left: local.left - radius,
            right: local.right + radius,
            ..local
        },
    );
    if let Some(guide) = guide {
        full = RECT {
            left: full.left.min(guide.left),
            top: full.top.min(guide.top),
            right: full.right.max(guide.right),
            bottom: full.bottom.max(guide.bottom),
        };
    }
    let kind = if radius > 0 {
        COMPLEXREGION
    } else {
        SIMPLEREGION
    };
    let current_kind = unsafe { GetWindowRgnBox(hwnd, &mut current_region) };
    // A guide may overlap the notch exactly, so either kind matches while it shows.
    let kind_matches = if guide.is_some() {
        current_kind == SIMPLEREGION || current_kind == COMPLEXREGION
    } else {
        current_kind == kind
    };
    let update_region = !kind_matches || current_region != full;

    // Windows can move or hide the HWND even when the saved position hasn't changed.
    let moved = outer.left != x || outer.top != y;
    let resized = outer_width != new_width || outer_height != new_height;
    let visible_now = unsafe { IsWindowVisible(hwnd) }.as_bool();
    let hidden_for_capture = !visible_now && capture_hidden(hwnd);
    let update_position = moved || resized || (!visible_now && !hidden_for_capture);
    // The HWND surface is wider than the notch. Only reclaim the topmost
    // position when another visible window covers the actual panel.
    let raise = !hidden_for_capture
        && needs_raise(
            hwnd,
            RECT {
                left: x + full.left,
                right: x + full.right,
                top: y + full.top,
                bottom: y + full.bottom,
            },
        );
    if !update_position && !update_region && !raise {
        return Ok(());
    }

    // Run after current gpui update has finished
    cx.foreground_executor()
        .spawn(async move {
            if update_position || raise {
                let hidden = capture_hidden(hwnd);
                let raise = raise && !hidden;
                let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
                if !raise {
                    flags |= SWP_NOZORDER;
                }
                if update_position && !hidden {
                    flags |= SWP_SHOWWINDOW;
                }
                if !moved {
                    flags |= SWP_NOMOVE;
                }
                if !resized {
                    flags |= SWP_NOSIZE;
                }
                if let Err(error) = unsafe {
                    SetWindowPos(
                        hwnd,
                        raise.then_some(HWND_TOPMOST),
                        x,
                        y,
                        new_width,
                        new_height,
                        flags,
                    )
                } {
                    crate::diagnostic_error!("Failed to position the notch: {error}");
                }
            }
            if update_region {
                let clip = notch_region(edge, local, radius);
                if !clip.is_invalid()
                    && let Some(guide) = guide
                {
                    let outline = unsafe { CreateRectRgnIndirect(&guide) };
                    if !outline.is_invalid() {
                        unsafe {
                            let _ = CombineRgn(Some(clip), Some(clip), Some(outline), RGN_OR);
                            let _ = DeleteObject(outline.into());
                        }
                    }
                }
                if clip.is_invalid() {
                    crate::diagnostic_error!("Failed to create the notch window region");
                } else if unsafe { SetWindowRgn(hwnd, Some(clip), true) } == 0 {
                    // Windows takes ownership only when SetWindowRgn succeeds.
                    let _ = unsafe { DeleteObject(clip.into()) };
                    crate::diagnostic_error!("Failed to update the notch window region");
                }
            }
        })
        .detach();
    Ok(())
}

pub fn remove_window_border(window: &gpui::Window) -> Result<(), Box<dyn std::error::Error>> {
    let hwnd = window_hwnd(window)?;
    apply_frame_preferences(|attribute, value| unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            std::ptr::from_ref(&value).cast(),
            size_of_val(&value) as u32,
        )
    });
    Ok(())
}

// Each preference is a DWORD-sized value. Windows 10 has no border color or
// corner preference. Keep the captionless popup and custom region regardless
// of which decorations DWM accepts, including when composition is unavailable.
fn apply_frame_preferences(
    mut set: impl FnMut(DWMWINDOWATTRIBUTE, u32) -> ::windows::core::Result<()>,
) {
    let _ = set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32);
    let _ = set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    let _ = set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
}

#[test]
fn unsupported_frame_preferences_do_not_interrupt_window_setup() {
    use ::windows::Win32::Foundation::E_INVALIDARG;

    for supported in 0..=3 {
        let mut calls = Vec::new();
        apply_frame_preferences(|attribute, value| {
            calls.push((attribute, value));
            if calls.len() <= supported {
                Ok(())
            } else {
                Err(Error::from_hresult(E_INVALIDARG))
            }
        });
        assert_eq!(
            calls,
            [
                (DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32),
                (DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE),
                (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32),
            ]
        );
    }
}

pub fn configure_window(window: &gpui::Window) -> Result<(), Box<dyn std::error::Error>> {
    remove_window_border(window)?;
    let hwnd = window_hwnd(window)?;

    unsafe {
        // GPUI omits WS_POPUP, which leaves Windows enforcing a minimum caption height.
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let popup_style = (style & !WS_CAPTION.0) | WS_POPUP.0;
        SetLastError(ERROR_SUCCESS);
        if SetWindowLongPtrW(hwnd, GWL_STYLE, popup_style as isize) == 0 {
            GetLastError().ok()?;
        }

        if !SetWindowSubclass(hwnd, Some(notch_window_proc), 1, 0).as_bool() {
            return Err("Failed to install notch window handler".into());
        }

        // Set the window to be topmost without activating it.
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )?;
    }

    Ok(())
}
