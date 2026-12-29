//! Elevated windows do not receive OLE DragEnter. Preview external held drags
//! at the native boundary; WM_DROPFILES remains the source of accepted paths.
use super::{DropEvent, DropState};
use ::windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            WindowsAndMessaging::{
                CallNextHookEx, HC_ACTION, HHOOK, KillTimer, MSLLHOOKSTRUCT, SetTimer,
                SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP,
                WM_MOUSEMOVE, WindowFromPoint,
            },
        },
    },
    core::Result,
};
use std::cell::RefCell;

pub(super) const RELEASE_TIMER: usize = 0x484e4452;

#[derive(Default)]
struct Gesture {
    external: bool,
    hovering: bool,
    releasing: bool,
}

enum Action {
    Enter,
    Leave,
    Release,
}

impl Gesture {
    fn pointer(&mut self, message: u32, inside: bool, held: bool, enabled: bool) -> Option<Action> {
        if message == WM_LBUTTONDOWN {
            self.external = enabled && !inside;
            self.releasing = false;
        }
        if !enabled || (self.external && !held && message != WM_LBUTTONDOWN) {
            self.external = false;
            if self.hovering && !self.releasing {
                // Give Explorer time to post WM_DROPFILES before restoring the
                // old panel, so its hit region stays stable through release.
                self.releasing = true;
                return Some(Action::Release);
            }
        }
        if self.releasing {
            return None;
        }
        let hovering = self.external && inside && enabled;
        if self.hovering == hovering {
            return None;
        }
        self.hovering = hovering;
        Some(if hovering {
            Action::Enter
        } else {
            Action::Leave
        })
    }

    fn finish(&mut self) -> bool {
        let hovered = self.hovering;
        *self = Self::default();
        hovered
    }
}

struct Tracker {
    hwnd: HWND,
    state: DropState,
    events: async_channel::Sender<DropEvent>,
    gesture: Gesture,
}

thread_local! {
    // One notch window per UI thread. No polling or redraws while idle.
    static TRACKER: RefCell<Option<Tracker>> = const { RefCell::new(None) };
}

pub(super) struct Hover(HWND, HHOOK);
impl Hover {
    pub fn install(
        hwnd: HWND,
        state: DropState,
        events: async_channel::Sender<DropEvent>,
    ) -> Result<Self> {
        let hook = unsafe {
            let module = GetModuleHandleW(None)?;
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(module.into()), 0)?
        };
        TRACKER.with_borrow_mut(|tracker| {
            *tracker = Some(Tracker {
                hwnd,
                state,
                events,
                gesture: Gesture::default(),
            })
        });
        Ok(Self(hwnd, hook))
    }

    pub fn dropped(&self) {
        unsafe {
            let _ = KillTimer(Some(self.0), RELEASE_TIMER);
        }
        TRACKER.with_borrow_mut(|tracker| {
            if let Some(tracker) = tracker.as_mut().filter(|t| t.hwnd == self.0) {
                tracker.gesture.finish();
            }
        });
    }

    pub fn released(&self) {
        unsafe {
            let _ = KillTimer(Some(self.0), RELEASE_TIMER);
        }
        TRACKER.with_borrow_mut(|tracker| {
            if let Some(tracker) = tracker.as_mut().filter(|t| t.hwnd == self.0)
                && tracker.gesture.finish()
            {
                let _ = tracker.events.try_send(DropEvent::Left);
            }
        });
    }
}

impl Drop for Hover {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.0), RELEASE_TIMER);
            let _ = UnhookWindowsHookEx(self.1);
        }
        TRACKER.with_borrow_mut(|tracker| {
            if tracker.as_ref().is_some_and(|t| t.hwnd == self.0) {
                *tracker = None;
            }
        });
    }
}

unsafe extern "system" fn mouse_hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    let message_id = message.0 as u32;
    if code == HC_ACTION as i32
        && matches!(message_id, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE)
    {
        TRACKER.with_borrow_mut(|slot| {
            let Some(tracker) = slot else {
                return;
            };
            if message_id == WM_LBUTTONDOWN {
                unsafe {
                    let _ = KillTimer(Some(tracker.hwnd), RELEASE_TIMER);
                }
            }
            if message_id == WM_MOUSEMOVE && !tracker.gesture.external && !tracker.gesture.hovering
            {
                return;
            }
            let at = unsafe { (*(data.0 as *const MSLLHOOKSTRUCT)).pt };
            if crate::windows::arrange::moving() {
                if tracker.gesture.finish() {
                    let _ = tracker.events.try_send(DropEvent::Left);
                }
                return;
            }
            let inside = unsafe { WindowFromPoint(at) } == tracker.hwnd;
            let held = message_id != WM_LBUTTONUP
                && (message_id == WM_LBUTTONDOWN
                    || unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0);
            match tracker
                .gesture
                .pointer(message_id, inside, held, tracker.state.accepts_files())
            {
                Some(Action::Enter) => {
                    let _ = tracker.events.try_send(DropEvent::Entered);
                }
                Some(Action::Leave) => {
                    let _ = tracker.events.try_send(DropEvent::Left);
                }
                Some(Action::Release)
                    if unsafe { SetTimer(Some(tracker.hwnd), RELEASE_TIMER, 75, None) } == 0 =>
                {
                    tracker.gesture.finish();
                    let _ = tracker.events.try_send(DropEvent::Left);
                }
                Some(Action::Release) | None => {}
            }
        });
    }
    // Observe only: never consume, redirect or synthesize the user's input.
    unsafe { CallNextHookEx(None, code, message, data) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_drag_enters_immediately_once_and_can_leave_and_reenter() {
        let mut gesture = Gesture::default();
        assert!(gesture.pointer(WM_LBUTTONDOWN, false, true, true).is_none());
        assert!(matches!(
            gesture.pointer(WM_MOUSEMOVE, true, true, true),
            Some(Action::Enter)
        ));
        assert!(gesture.pointer(WM_MOUSEMOVE, true, true, true).is_none());
        assert!(matches!(
            gesture.pointer(WM_MOUSEMOVE, false, true, true),
            Some(Action::Leave)
        ));
        assert!(matches!(
            gesture.pointer(WM_MOUSEMOVE, true, true, true),
            Some(Action::Enter)
        ));
    }

    #[test]
    fn normal_hover_internal_drags_and_disabled_shelf_do_not_enter() {
        let mut gesture = Gesture::default();
        assert!(gesture.pointer(WM_MOUSEMOVE, true, false, true).is_none());
        assert!(gesture.pointer(WM_LBUTTONDOWN, true, true, true).is_none());
        assert!(gesture.pointer(WM_MOUSEMOVE, false, true, true).is_none());
        assert!(gesture.pointer(WM_MOUSEMOVE, true, true, true).is_none());
        assert!(gesture.pointer(WM_LBUTTONUP, true, false, true).is_none());
        assert!(
            gesture
                .pointer(WM_LBUTTONDOWN, false, true, false)
                .is_none()
        );
        assert!(gesture.pointer(WM_MOUSEMOVE, true, true, false).is_none());
    }

    #[test]
    fn release_waits_for_file_message_and_finishes_only_once() {
        let mut gesture = Gesture::default();
        gesture.pointer(WM_LBUTTONDOWN, false, true, true);
        gesture.pointer(WM_MOUSEMOVE, true, true, true);
        assert!(matches!(
            gesture.pointer(WM_LBUTTONUP, true, false, true),
            Some(Action::Release)
        ));
        assert!(gesture.pointer(WM_MOUSEMOVE, true, false, true).is_none());
        assert!(gesture.finish());
        assert!(!gesture.finish());
        assert!(gesture.pointer(WM_MOUSEMOVE, true, false, true).is_none());
    }
}
