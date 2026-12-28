use std::cell::Cell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const MOVE_OVERLAY: u32 = WM_APP + 1;
pub(super) const POSITION_RANGE: u32 = 10_000;

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub rect: RECT,
    pub origin: POINT,
    pub travel: POINT,
    pub position: [u32; 2],
}

#[derive(Clone, Copy)]
struct State {
    hwnd: HWND,
    geometry: Option<Geometry>,
    grab: Option<POINT>,
    target: Option<POINT>,
    move_posted: bool,
    released: bool,
}

thread_local! {
    // The meter window and hook share the UI thread.
    static INPUT: Cell<Option<State>> = const { Cell::new(None) };
}

pub(super) struct Positioning(HWND, HHOOK);

impl Positioning {
    pub fn install(hwnd: HWND) -> Option<Self> {
        unsafe {
            let module = GetModuleHandleW(None).ok()?;
            if !SetWindowSubclass(hwnd, Some(window_proc), 1, 0).as_bool() {
                return None;
            }
            match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(module.into()), 0) {
                Ok(hook) => {
                    INPUT.set(Some(State {
                        hwnd,
                        geometry: None,
                        grab: None,
                        target: None,
                        move_posted: false,
                        released: false,
                    }));
                    Some(Self(hwnd, hook))
                }
                Err(err) => {
                    let _ = RemoveWindowSubclass(hwnd, Some(window_proc), 1);
                    crate::diagnostic_error!("Could not enable FPS meter dragging: {err}");
                    None
                }
            }
        }
    }

    pub fn update_geometry(&self, geometry: Geometry) {
        if let Some(mut state) = INPUT.get() {
            state.geometry = Some(geometry);
            INPUT.set(Some(state));
        }
    }

    pub fn moving(&self) -> bool {
        INPUT
            .get()
            .is_some_and(|state| state.grab.is_some() || state.released)
    }

    pub fn take_position(&self) -> Option<[u32; 2]> {
        let mut state = INPUT.get()?;
        if !state.released {
            return None;
        }
        state.released = false;
        let target = state.target.take();
        INPUT.set(Some(state));
        let geometry = state.geometry?;
        let target = target?;
        if state.move_posted {
            move_window(state.hwnd, target);
        }
        if target.x == geometry.rect.left && target.y == geometry.rect.top {
            return None;
        }
        let normalize = |value: i32, origin: i32, travel: i32, previous| {
            if travel == 0 {
                previous
            } else {
                ((i64::from(value - origin) * i64::from(POSITION_RANGE) + i64::from(travel) / 2)
                    / i64::from(travel)) as u32
            }
        };
        Some([
            normalize(
                target.x,
                geometry.origin.x,
                geometry.travel.x,
                geometry.position[0],
            ),
            normalize(
                target.y,
                geometry.origin.y,
                geometry.travel.y,
                geometry.position[1],
            ),
        ])
    }
}

impl Drop for Positioning {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.1);
            let _ = RemoveWindowSubclass(self.0, Some(window_proc), 1);
        }
        INPUT.set(None);
    }
}

unsafe extern "system" fn mouse_hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Some(mut state) = INPUT.get()
        && let Some(geometry) = state.geometry
    {
        let message = message.0 as u32;
        let point = || unsafe { (*(data.0 as *const MSLLHOOKSTRUCT)).pt };
        if let Some(grab) = state.grab {
            if matches!(message, WM_MOUSEMOVE | WM_LBUTTONUP) {
                let point = point();
                let target = POINT {
                    x: (point.x - grab.x)
                        .clamp(geometry.origin.x, geometry.origin.x + geometry.travel.x),
                    y: (point.y - grab.y)
                        .clamp(geometry.origin.y, geometry.origin.y + geometry.travel.y),
                };
                state.target = Some(target);
                if message == WM_LBUTTONUP {
                    state.grab = None;
                    state.released = true;
                }
                // Keep window work out of the hook and coalesce fast mouse moves.
                if !state.move_posted {
                    state.move_posted = unsafe {
                        PostMessageW(Some(state.hwnd), MOVE_OVERLAY, WPARAM(0), LPARAM(0)).is_ok()
                    };
                }
                INPUT.set(Some(state));
                // Windows must advance the cursor so relative movement can accumulate.
                if message == WM_LBUTTONUP {
                    return LRESULT(1);
                }
            }
        } else if message == WM_LBUTTONDOWN
            && unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } < 0
        {
            let point = point();
            let mut rect = geometry.rect;
            if let Some(target) = state.target {
                rect.right += target.x - rect.left;
                rect.bottom += target.y - rect.top;
                rect.left = target.x;
                rect.top = target.y;
            }
            if point.x >= rect.left
                && point.x < rect.right
                && point.y >= rect.top
                && point.y < rect.bottom
                && !covered_by_window(state.hwnd, point)
            {
                state.grab = Some(POINT {
                    x: point.x - rect.left,
                    y: point.y - rect.top,
                });
                state.released = false;
                INPUT.set(Some(state));
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

fn covered_by_window(overlay: HWND, point: POINT) -> bool {
    unsafe {
        // The meter is click-through, so the hit belongs to the window
        // underneath it unless another topmost window covers the meter.
        let hit = GetAncestor(WindowFromPoint(point), GA_ROOT);
        if hit.is_invalid() || hit == overlay {
            return false;
        }
        is_above(hit, overlay)
    }
}

pub(super) fn is_above(other: HWND, mut window: HWND) -> bool {
    // Bound the walk in case the window order changes underneath us.
    for _ in 0..128 {
        let Ok(above) = (unsafe { GetWindow(window, GW_HWNDPREV) }) else {
            break;
        };
        if above == other {
            return true;
        }
        window = above;
    }
    false
}

pub(super) fn move_window(hwnd: HWND, pos: POINT) -> bool {
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            pos.x,
            pos.y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        )
        .is_ok()
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == MOVE_OVERLAY
        && let Some(mut state) = INPUT.get()
    {
        state.move_posted = false;
        INPUT.set(Some(state));
        if let Some(pos) = state.target {
            move_window(hwnd, pos);
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}
