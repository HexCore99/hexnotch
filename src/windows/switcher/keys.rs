//! Alt+Tab input, adapted from PixelPerch (c) 2026 Rover1218, docs/PixelPerch-LICENSE.
//! Keep enumeration, drawing and focus changes off the keyboard hook's thread.
use async_channel::{Receiver, Sender};
use std::cell::RefCell;
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Start(i32),
    Step(i32),
    Close,
    Cancel,
    Accept,
}

#[derive(Default)]
struct State {
    open: bool,
    consumed: Vec<VIRTUAL_KEY>,
}

impl State {
    // Balance every intercepted key-down with its key-up. Alt itself always goes through.
    fn route(
        &mut self,
        key: VIRTUAL_KEY,
        up: bool,
        alt: bool,
        shift: bool,
        reserved: bool,
    ) -> (bool, Option<Command>) {
        let modifier = matches!(key, VK_MENU | VK_LMENU | VK_RMENU);
        if up {
            if let Some(index) = self.consumed.iter().position(|&k| k == key) {
                self.consumed.swap_remove(index);
                return (true, None);
            }
            return (
                false,
                (modifier && std::mem::take(&mut self.open)).then_some(Command::Accept),
            );
        }

        // A secure desktop transition may have swallowed the last Alt release.
        self.open &= alt || modifier;
        let by = if shift { -1 } else { 1 };
        let command = if !self.open {
            if key != VK_TAB || !alt || reserved {
                self.consumed.retain(|&k| k != key);
                return (false, None);
            }
            self.open = true;
            Some(Command::Start(by))
        } else {
            match key {
                VK_TAB => Some(Command::Step(by)),
                VK_LEFT | VK_UP => Some(Command::Step(-1)),
                VK_RIGHT | VK_DOWN => Some(Command::Step(1)),
                VK_DELETE if !self.consumed.contains(&key) => Some(Command::Close),
                VK_ESCAPE => {
                    self.open = false;
                    Some(Command::Cancel)
                }
                VK_MENU | VK_LMENU | VK_RMENU | VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL
                | VK_LCONTROL | VK_RCONTROL | VK_LWIN | VK_RWIN => return (false, None),
                _ => None,
            }
        };
        if !self.consumed.contains(&key) {
            self.consumed.push(key);
        }
        (true, command)
    }
}

thread_local! {
    static INPUT_STATE: RefCell<Option<(State, Sender<Command>)>> = const { RefCell::new(None) };
}

pub struct Hook {
    thread: u32,
    receive: Receiver<Command>,
}

impl Hook {
    pub fn install() -> Result<(Self, Receiver<Command>), String> {
        let (send, receive) = async_channel::unbounded();
        let (ready, started) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("alt-tab".into())
            .spawn(move || {
                let mut msg = MSG::default();
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    let hook = GetModuleHandleW(None).and_then(|module| {
                        SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), Some(module.into()), 0)
                    });
                    let hook = match hook {
                        Ok(hook) => hook,
                        Err(error) => {
                            let _ = ready.send(Err(error.to_string()));
                            return;
                        }
                    };
                    INPUT_STATE.set(Some((State::default(), send)));
                    if ready.send(Ok(GetCurrentThreadId())).is_ok() {
                        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
                    }
                    let _ = UnhookWindowsHookEx(hook);
                    INPUT_STATE.set(None);
                }
            })
            .map_err(|e| e.to_string())?;
        let thread = started.recv().map_err(|e| e.to_string())??;
        Ok((
            Self {
                thread,
                receive: receive.clone(),
            },
            receive,
        ))
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        // Stop intercepting immediately. Don't join here: Windows may be delivering
        // a key to another hook on the UI thread.
        self.receive.close();
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // WH_KEYBOARD_LL supplies this structure for the duration of the callback.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        if !k.flags.contains(LLKHF_INJECTED) {
            let key = VIRTUAL_KEY(k.vkCode as u16);
            let up = k.flags.contains(LLKHF_UP);
            let alt = k.flags.contains(LLKHF_ALTDOWN);
            let down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0.into()) < 0 };
            let tab = key == VK_TAB && alt && !up;
            let reserved = tab
                && (down(VK_CONTROL)
                    || down(VK_LWIN)
                    || down(VK_RWIN)
                    || super::shell_switcher(unsafe { GetForegroundWindow() }));
            let (eat, start) = INPUT_STATE.with_borrow_mut(|slot| {
                let Some((state, tx)) = slot else {
                    return (false, false);
                };
                if tx.is_closed() {
                    return (false, false);
                }
                let (eat, command) = state.route(key, up, alt, tab && down(VK_SHIFT), reserved);
                if let Some(command) = command
                    && tx.try_send(command).is_err()
                {
                    return (false, false);
                }
                (eat, matches!(command, Some(Command::Start(_))))
            });
            if start {
                mask_menu();
            }
            if eat {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

// The foreground app saw Alt but never saw Tab. An unassigned key prevents
// the Alt release from activating its menu bar.
fn mask_menu() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0xe8),
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    unsafe {
        SendInput(
            &[key(Default::default()), key(KEYEVENTF_KEYUP)],
            size_of::<INPUT>() as i32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_only_while_alt_is_held() {
        let mut s = State::default();
        assert_eq!(s.route(VK_TAB, false, false, false, false), (false, None));
        assert_eq!(s.route(VK_TAB, false, true, false, true), (false, None));
        assert_eq!(s.route(VK_LEFT, false, true, false, false), (false, None));
        assert_eq!(
            s.route(VK_TAB, false, true, true, false),
            (true, Some(Command::Start(-1)))
        );
        assert_eq!(s.route(VK_TAB, true, true, true, false), (true, None));
        assert_eq!(
            s.route(VK_RIGHT, false, true, false, false),
            (true, Some(Command::Step(1)))
        );
        assert_eq!(
            s.route(VK_LMENU, true, true, false, false),
            (false, Some(Command::Accept))
        );
        assert_eq!(s.route(VK_RIGHT, true, false, false, false), (true, None));
    }

    #[test]
    fn delete_does_not_repeat_and_escape_cancels() {
        let mut s = State::default();
        s.route(VK_TAB, false, true, false, false);
        assert_eq!(
            s.route(VK_DELETE, false, true, false, false),
            (true, Some(Command::Close))
        );
        assert_eq!(s.route(VK_DELETE, false, true, false, false), (true, None));
        assert_eq!(
            s.route(VK_ESCAPE, false, true, false, false),
            (true, Some(Command::Cancel))
        );
        assert_eq!(s.route(VK_ESCAPE, true, true, false, false), (true, None));
        assert_eq!(s.route(VK_LMENU, true, false, false, false), (false, None));
    }
}
