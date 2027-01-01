//! Alt+Tab input, adapted from PixelPerch (c) 2026 Rover1218, docs/PixelPerch-LICENSE.
//! Keep enumeration, drawing and focus changes off the keyboard hook's thread.
use async_channel::{Receiver, Sender};
use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Start(i32),
    Step(i32),
    Vertical(i32),
    Close,
    Cancel,
    Accept,
    Text(char),
    Backspace,
    Number(usize),
}

/// Shared lifecycle, including mouse dismissal and search that outlives Alt.
#[derive(Clone, Default)]
pub struct Session(Arc<(AtomicBool, AtomicBool)>);
impl Session {
    pub fn active(&self) -> bool {
        self.0.0.load(Ordering::Relaxed)
    }
    pub fn pinned(&self) -> bool {
        self.0.1.load(Ordering::Relaxed)
    }
    pub fn start(&self) {
        self.0.1.store(false, Ordering::Relaxed);
        self.0.0.store(true, Ordering::Relaxed);
    }
    pub fn pin(&self) {
        self.0.1.store(true, Ordering::Relaxed);
    }
    pub fn end(&self) {
        self.0.0.store(false, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct State {
    open: bool,
    pinned: bool,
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
                (modifier && !self.pinned && std::mem::take(&mut self.open))
                    .then_some(Command::Accept),
            );
        }

        // A pinned search must yield when the user starts an OS/app shortcut.
        if self.open
            && (reserved
                || matches!(
                    key,
                    VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_LWIN | VK_RWIN
                ))
        {
            self.open = false;
            return (false, Some(Command::Cancel));
        }

        // A secure desktop transition may have swallowed the last Alt release.
        self.open &= alt || modifier || self.pinned;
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
                VK_LEFT => Some(Command::Step(-1)),
                VK_RIGHT => Some(Command::Step(1)),
                VK_UP => Some(Command::Vertical(-1)),
                VK_DOWN => Some(Command::Vertical(1)),
                VK_RETURN => {
                    self.open = false;
                    Some(Command::Accept)
                }
                VK_BACK => Some(Command::Backspace),
                VIRTUAL_KEY(0x31..=0x39) => Some(Command::Number((key.0 - 0x31) as usize)),
                VIRTUAL_KEY(0x61..=0x69) => Some(Command::Number((key.0 - 0x61) as usize)),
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
    static INPUT_STATE: RefCell<Option<(State, Sender<Command>, Session)>> = const { RefCell::new(None) };
}

pub struct Hook {
    thread: u32,
    receive: Receiver<Command>,
    session: Session,
}

impl Hook {
    pub fn install() -> Result<(Self, Receiver<Command>), String> {
        let (send, receive) = async_channel::unbounded();
        let (ready, started) = std::sync::mpsc::channel();
        let session = Session::default();
        let thread_session = session.clone();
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
                    INPUT_STATE.set(Some((State::default(), send, thread_session)));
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
                session,
            },
            receive,
        ))
    }

    pub fn session(&self) -> Session {
        self.session.clone()
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        // Stop intercepting immediately. Don't join here: Windows may be delivering
        // a key to another hook on the UI thread.
        self.receive.close();
        self.session.end();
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
                let Some((state, tx, session)) = slot else {
                    return (false, false);
                };
                if tx.is_closed() {
                    return (false, false);
                }
                state.open &= session.active();
                state.pinned = session.pinned();
                let was_open = state.open;
                let (eat, mut command) = state.route(key, up, alt, down(VK_SHIFT), reserved);
                if eat && !up && command.is_none() && was_open {
                    command = translated_char(k).map(Command::Text);
                }
                match command {
                    Some(Command::Start(_)) => session.start(),
                    Some(Command::Text(_) | Command::Backspace) => session.pin(),
                    Some(Command::Accept | Command::Cancel) => session.end(),
                    _ => {}
                }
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

// Translate with the foreground application's keyboard layout. Clearing Alt
// permits ordinary typing while holding it; flag 4 leaves dead-key state intact.
fn translated_char(key: &KBDLLHOOKSTRUCT) -> Option<char> {
    unsafe {
        let mut state = [0u8; 256];
        for (i, value) in state.iter_mut().enumerate() {
            if GetAsyncKeyState(i as i32) < 0 {
                *value = 0x80;
            }
        }
        state[VK_CAPITAL.0 as usize] |= (GetKeyState(VK_CAPITAL.0 as i32) & 1) as u8;
        for modifier in [
            VK_MENU,
            VK_LMENU,
            VK_RMENU,
            VK_CONTROL,
            VK_LCONTROL,
            VK_RCONTROL,
        ] {
            state[modifier.0 as usize] = 0;
        }
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let mut text = [0u16; 8];
        let n = ToUnicodeEx(
            key.vkCode,
            key.scanCode,
            &state,
            &mut text,
            4,
            Some(GetKeyboardLayout(thread)),
        );
        (n > 0)
            .then(|| String::from_utf16_lossy(&text[..n as usize]).chars().next())
            .flatten()
            .filter(|c| !c.is_control())
    }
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
    fn search_can_outlive_alt_and_enter_balances_its_key_up() {
        let mut s = State::default();
        s.route(VK_TAB, false, true, false, false);
        s.route(VK_TAB, true, true, false, false);
        s.pinned = true;
        assert_eq!(s.route(VK_LMENU, true, false, false, false), (false, None));
        assert!(s.open);
        assert_eq!(
            s.route(VK_BACK, false, false, false, false),
            (true, Some(Command::Backspace))
        );
        assert_eq!(
            s.route(VK_RETURN, false, false, false, false),
            (true, Some(Command::Accept))
        );
        assert_eq!(s.route(VK_RETURN, true, false, false, false), (true, None));
        assert!(!s.open);
    }

    #[test]
    fn number_shortcuts_and_vertical_navigation_are_distinct() {
        let mut s = State::default();
        s.route(VK_TAB, false, true, false, false);
        assert_eq!(
            s.route(VK_3, false, true, false, false),
            (true, Some(Command::Number(2)))
        );
        assert_eq!(s.route(VK_3, true, true, false, false), (true, None));
        assert_eq!(
            s.route(VK_UP, false, true, false, false),
            (true, Some(Command::Vertical(-1)))
        );
    }

    #[test]
    fn pinned_search_yields_to_windows_and_control_shortcuts() {
        for key in [VK_LWIN, VK_CONTROL, VK_TAB] {
            let mut s = State::default();
            s.route(VK_TAB, false, true, false, false);
            s.route(VK_TAB, true, true, false, false);
            s.pinned = true;
            assert_eq!(
                s.route(key, false, false, false, key == VK_TAB),
                (false, Some(Command::Cancel))
            );
            assert!(!s.open);
        }
    }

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
