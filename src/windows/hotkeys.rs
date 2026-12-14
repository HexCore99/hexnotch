use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
            RegisterHotKey, UnregisterHotKey, VIRTUAL_KEY, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
            VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow, WM_HOTKEY,
            WM_NCDESTROY,
        },
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Expand,
    Shrink,
    Next,
    Previous,
    Search,
    Clipboard,
    Calendar,
    Music,
}
pub const ACTIONS: [Action; 8] = [
    Action::Expand,
    Action::Shrink,
    Action::Next,
    Action::Previous,
    Action::Search,
    Action::Clipboard,
    Action::Calendar,
    Action::Music,
];
pub type Bindings = [Option<Chord>; ACTIONS.len()];
const BASE: i32 = 0x5240;

const MODIFIERS: [(HOT_KEY_MODIFIERS, VIRTUAL_KEY, VIRTUAL_KEY); 4] = [
    (MOD_ALT, VK_LMENU, VK_RMENU),
    (MOD_CONTROL, VK_LCONTROL, VK_RCONTROL),
    (MOD_SHIFT, VK_LSHIFT, VK_RSHIFT),
    (MOD_WIN, VK_LWIN, VK_RWIN),
];
static MODIFIER_RELEASES: [AtomicU32; MODIFIERS.len()] =
    [const { AtomicU32::new(0) }; MODIFIERS.len()];

pub(super) fn note_modifier_release(key: u32) {
    for ((_, left, right), releases) in MODIFIERS.iter().zip(&MODIFIER_RELEASES) {
        if key == u32::from(left.0) || key == u32::from(right.0) {
            releases.fetch_add(1, Ordering::Relaxed);
            break;
        }
    }
}

#[derive(Clone, Copy)]
pub struct Press {
    pub action: Action,
    // Snapshot the required modifiers when WM_HOTKEY arrives, before dispatching it to the view.
    modifiers: [Option<u32>; MODIFIERS.len()],
}

impl Press {
    fn new(action: Action, modifiers: u32) -> Self {
        Self {
            action,
            modifiers: std::array::from_fn(|index| {
                let (flag, _, _) = MODIFIERS[index];
                (modifiers & flag.0 != 0).then(|| MODIFIER_RELEASES[index].load(Ordering::Relaxed))
            }),
        }
    }

    pub fn starts_new_chord_after(self, previous: Self) -> bool {
        self.action == previous.action
            && (self.modifiers.iter().all(Option::is_none) || self.modifiers != previous.modifiers)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chord {
    mods: u32,
    key: u32,
}

impl Chord {
    pub fn parse(k: &gpui::Keystroke) -> Option<Self> {
        let m = k.modifiers;
        let mut mods = 0;
        for (enabled, flag) in [
            (m.control, MOD_CONTROL),
            (m.alt, MOD_ALT),
            (m.shift, MOD_SHIFT),
            (m.platform, MOD_WIN),
        ] {
            if enabled {
                mods |= flag.0
            }
        }
        let key = match k.key.to_ascii_lowercase().as_str() {
            "left" => 37,
            "up" => 38,
            "right" => 39,
            "down" => 40,
            "space" => 32,
            "enter" => 13,
            c if c.len() == 1 && c.as_bytes()[0].is_ascii_alphanumeric() => {
                c.as_bytes()[0].to_ascii_uppercase() as u32
            }
            c => {
                111 + c
                    .strip_prefix('f')?
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=11).contains(n))?
            }
        };
        let chord = Self { mods, key };
        chord.label().map(|_| chord)
    }

    pub fn label(self) -> Option<String> {
        let mut parts = Vec::new();
        for (flag, name) in [
            (MOD_CONTROL, "Ctrl"),
            (MOD_ALT, "Alt"),
            (MOD_SHIFT, "Shift"),
            (MOD_WIN, "Win"),
        ] {
            if self.mods & flag.0 != 0 {
                parts.push(name.to_owned())
            }
        }
        if self.mods > 15 || (self.mods & !MOD_SHIFT.0 == 0 && !(112..=122).contains(&self.key)) {
            return None;
        }
        parts.push(match self.key {
            37 => "Left".into(),
            38 => "Up".into(),
            39 => "Right".into(),
            40 => "Down".into(),
            32 => "Space".into(),
            13 => "Enter".into(),
            48..=57 | 65..=90 => char::from_u32(self.key)?.to_string(),
            112..=122 => format!("F{}", self.key - 111),
            _ => return None,
        });
        Some(parts.join(" + "))
    }
}

pub struct Hotkeys {
    hwnd: Option<HWND>,
    active: Cell<Bindings>,
    previous: Cell<Option<(HWND, u32)>>,
}

impl Hotkeys {
    pub fn install(
        window: &gpui::Window,
        bindings: Bindings,
    ) -> (Rc<Self>, async_channel::Receiver<Press>) {
        let (send, receive) = async_channel::unbounded();
        let hwnd = super::window::window_hwnd(window).ok().filter(|hwnd| {
            let sender = Box::into_raw(Box::new(send));
            unsafe {
                if SetWindowSubclass(*hwnd, Some(callback), 1, sender as usize).as_bool() {
                    true
                } else {
                    drop(Box::from_raw(sender));
                    false
                }
            }
        });
        let hotkeys = Rc::new(Self {
            hwnd,
            active: Cell::default(),
            previous: Cell::default(),
        });
        for action in ACTIONS {
            if let Some(chord) = bindings[action as usize] {
                hotkeys.change(action, Some(chord));
            }
        }
        (hotkeys, receive)
    }

    pub fn remember_focus(&self) {
        unsafe {
            let hwnd = GetForegroundWindow();
            if Some(hwnd) != self.hwnd {
                let thread = GetWindowThreadProcessId(hwnd, None);
                self.previous.set((thread != 0).then_some((hwnd, thread)));
            }
        }
    }

    pub fn restore_focus(&self) {
        if let Some((previous, thread)) = self.previous.take() {
            unsafe {
                if Some(GetForegroundWindow()) == self.hwnd
                    && GetWindowThreadProcessId(previous, None) == thread
                {
                    let _ = SetForegroundWindow(previous);
                }
            }
        }
    }

    pub fn active(&self, action: Action) -> Option<Chord> {
        self.active.get()[action as usize]
    }

    pub fn pending(&self, bindings: Bindings) -> bool {
        ACTIONS
            .iter()
            .any(|&a| bindings[a as usize].is_some() && self.active(a).is_none())
    }

    pub fn retry(&self, bindings: Bindings) -> bool {
        let mut changed = false;
        for action in ACTIONS {
            if let Some(chord) = bindings[action as usize]
                && self.active(action).is_none()
            {
                changed |= self.change(action, Some(chord));
            }
        }
        changed
    }

    pub fn change(&self, action: Action, chord: Option<Chord>) -> bool {
        let Some(hwnd) = self.hwnd else { return false };
        let index = action as usize;
        let id = BASE + index as i32;
        let mut active = self.active.get();
        let old = active[index];
        if old == chord {
            return true;
        }
        let register = |c: Chord| {
            c.label().is_some()
                && unsafe {
                    RegisterHotKey(
                        Some(hwnd),
                        id,
                        HOT_KEY_MODIFIERS(c.mods) | MOD_NOREPEAT,
                        c.key,
                    )
                }
                .is_ok()
        };
        if old.is_some() && unsafe { UnregisterHotKey(Some(hwnd), id) }.is_err() {
            return false;
        }
        let ok = chord.is_none_or(register);
        active[index] = if ok {
            chord
        } else {
            old.filter(|c| register(*c))
        };
        self.active.set(active);
        ok
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    state: usize,
) -> LRESULT {
    let ptr = state as *mut async_channel::Sender<Press>;
    if msg == WM_HOTKEY
        && let Some(&action) = ACTIONS.get(w.0.wrapping_sub(BASE as usize))
    {
        let _ = unsafe { &*ptr }.try_send(Press::new(action, l.0 as u32 & 0xffff));
        return LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(callback), id);
            drop(Box::from_raw(ptr));
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_presses_share_a_chord_until_a_required_modifier_is_released() {
        for action in [Action::Next, Action::Previous] {
            let first = Press::new(action, MOD_ALT.0);
            let held = Press::new(action, MOD_ALT.0);
            assert!(!held.starts_new_chord_after(first));

            note_modifier_release(u32::from(VK_LSHIFT.0));
            assert!(!Press::new(action, MOD_ALT.0).starts_new_chord_after(first));

            note_modifier_release(u32::from(VK_LMENU.0));
            assert!(Press::new(action, MOD_ALT.0).starts_new_chord_after(first));
            assert!(Press::new(action, 0).starts_new_chord_after(Press::new(action, 0)));
        }
    }
    #[test]
    fn shortcuts_validate_and_round_trip() {
        assert!(Chord::parse(&gpui::Keystroke::parse("a").unwrap()).is_none());
        assert!(Chord::parse(&gpui::Keystroke::parse("shift-a").unwrap()).is_none());
        let chord = Chord::parse(&gpui::Keystroke::parse("ctrl-shift-right").unwrap()).unwrap();
        assert_eq!(chord.label().as_deref(), Some("Ctrl + Shift + Right"));
        let mut bindings: Bindings = Default::default();
        bindings[Action::Next as usize] = Some(chord);
        let json = serde_json::to_string(&bindings).unwrap();
        assert_eq!(serde_json::from_str::<Bindings>(&json).unwrap(), bindings);
    }
}
