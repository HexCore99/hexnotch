use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
            MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU,
            VK_RWIN, VK_SHIFT,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            CallNextHookEx, GetForegroundWindow, GetWindowThreadProcessId, HC_ACTION, HHOOK,
            KBDLLHOOKSTRUCT, SetForegroundWindow, SetWindowsHookExW, UnhookWindowsHookEx,
            WH_KEYBOARD_LL, WM_HOTKEY, WM_KEYDOWN, WM_NCDESTROY,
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
    Meter,
    MeterInclude,
    MeterExclude,
    Minimal,
    Gifs,
    Snip,
    SnipFullscreen,
}

pub enum Event {
    Shortcut(Action),
    Escape,
}

thread_local! {
    static ESCAPE: RefCell<Option<(bool, async_channel::Sender<Event>)>> = const { RefCell::new(None) };
}

struct EscapeWatch(HHOOK);

impl EscapeWatch {
    fn install(sender: async_channel::Sender<Event>) -> windows::core::Result<Self> {
        let module = unsafe { GetModuleHandleW(None) }?;
        let hook =
            unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_escape), Some(module.into()), 0) }?;
        ESCAPE.with_borrow_mut(|state| *state = Some((false, sender)));
        Ok(Self(hook))
    }
}

impl Drop for EscapeWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.0);
        }
        ESCAPE.with_borrow_mut(|state| *state = None);
    }
}

unsafe extern "system" fn on_escape(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && message.0 as u32 == WM_KEYDOWN {
        let key = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if key.vkCode == u32::from(VK_ESCAPE.0)
            && ![VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
                .iter()
                .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
        {
            ESCAPE.with_borrow_mut(|state| {
                if let Some((enabled, sender)) = state
                    && *enabled
                {
                    *enabled = false;
                    let _ = sender.try_send(Event::Escape);
                }
            });
        }
    }
    // Hovering does not activate the notch. Observe Escape without taking it
    // away from the focused application or installing a global Escape hotkey.
    unsafe { CallNextHookEx(None, code, message, data) }
}
pub const ACTIONS: [Action; 15] = [
    Action::Expand,
    Action::Shrink,
    Action::Next,
    Action::Previous,
    Action::Search,
    Action::Clipboard,
    Action::Calendar,
    Action::Music,
    Action::Meter,
    Action::MeterInclude,
    Action::MeterExclude,
    Action::Minimal,
    Action::Gifs,
    Action::Snip,
    Action::SnipFullscreen,
];
pub type Bindings = [Option<Chord>; ACTIONS.len()];
// Older settings contain fewer entries. New actions keep their defaults.
pub fn read_bindings<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Bindings, D::Error> {
    let saved = Vec::<Option<Chord>>::deserialize(d)?;
    let saved_len = saved.len();
    let mut bindings = default_bindings();
    for (slot, chord) in bindings.iter_mut().zip(saved) {
        *slot = chord;
    }
    for index in saved_len..bindings.len() {
        if bindings[..index].contains(&bindings[index]) {
            bindings[index] = None;
        }
    }
    Ok(bindings)
}

const BASE: i32 = 0x5240;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chord {
    mods: u32,
    key: u32,
}

pub fn default_bindings() -> Bindings {
    let alt = |key| {
        Some(Chord {
            mods: MOD_ALT.0,
            key,
        })
    };
    let ctrl_shift = |key: u8| {
        Some(Chord {
            mods: MOD_CONTROL.0 | MOD_SHIFT.0,
            key: key.into(),
        })
    };
    ACTIONS.map(|action| match action {
        Action::Next => alt(39),
        Action::Previous => alt(37),
        Action::Search => alt(32),
        Action::Clipboard => ctrl_shift(b'V'),
        Action::Gifs => ctrl_shift(b'G'),
        Action::Snip | Action::SnipFullscreen => Some(Chord {
            mods: MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0,
            key: if action == Action::Snip { b'S' } else { b'A' }.into(),
        }),
        Action::Music => ctrl_shift(b'M'),
        Action::Expand
        | Action::Shrink
        | Action::Calendar
        | Action::Meter
        | Action::MeterInclude
        | Action::MeterExclude
        | Action::Minimal => None,
    })
}

impl Chord {
    pub fn parse(k: &gpui::Keystroke) -> Option<Self> {
        let chord = Self::from_keystroke(k)?;
        chord.label().map(|_| chord)
    }

    fn from_keystroke(k: &gpui::Keystroke) -> Option<Self> {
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
            "tab" => 9,
            "escape" => 27,
            "backspace" => 8,
            "delete" => 46,
            "home" => 36,
            "end" => 35,
            "pageup" => 33,
            "pagedown" => 34,
            "insert" => 45,
            "," | "<" => 188,
            "." | ">" => 190,
            "-" | "_" => 189,
            "=" | "+" => 187,
            ";" | ":" => 186,
            "/" | "?" => 191,
            "'" | "\"" => 222,
            "[" | "{" => 219,
            "]" | "}" => 221,
            "\\" | "|" => 220,
            "`" | "~" => 192,
            "enter" => 13,
            c if c.len() == 1 && c.as_bytes()[0].is_ascii_alphanumeric() => {
                c.as_bytes()[0].to_ascii_uppercase() as u32
            }
            c => {
                111 + c
                    .strip_prefix('f')?
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=24).contains(n))?
            }
        };
        Some(Self { mods, key })
    }

    // Capture-local keys include plain letters, punctuation, navigation and
    // function keys. They never need RegisterHotKey or its modifier restrictions.
    pub fn capture_code(k: &gpui::Keystroke) -> Option<u32> {
        let binding = Self::from_keystroke(k)?;
        if binding.mods & MOD_WIN.0 != 0 {
            return None;
        }
        let mut code = binding.packed();
        if code == (MOD_SHIFT.0 << 8) | 187 {
            code = 187;
        }
        Some(code)
    }

    pub fn packed(self) -> u32 {
        self.key | self.mods << 8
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
    _escape_watch: Option<EscapeWatch>,
    hwnd: Option<HWND>,
    active: Cell<Bindings>,
    previous: Cell<Option<(HWND, u32)>>,
}

impl Hotkeys {
    pub fn install(
        window: &gpui::Window,
        bindings: Bindings,
    ) -> (Rc<Self>, async_channel::Receiver<Event>) {
        let (send, receive) = async_channel::unbounded();
        let escape_watch = EscapeWatch::install(send.clone())
            .inspect_err(|error| crate::diagnostic_error!("Could not watch Escape: {error}"))
            .ok();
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
            _escape_watch: escape_watch,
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

    /// Activate the notch without synthesizing a modifier key-up.
    /// Called from the UI executor outside a notch or window update.
    pub fn activate_without_input(&self) -> bool {
        self.hwnd.is_some_and(|hwnd| unsafe {
            GetForegroundWindow() == hwnd || SetForegroundWindow(hwnd).as_bool()
        })
    }

    pub fn alt_is_down() -> bool {
        unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) < 0 }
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

    pub fn set_escape_enabled(&self, enabled: bool) {
        ESCAPE.with_borrow_mut(|state| {
            if let Some((active, _)) = state {
                *active = enabled;
            }
        });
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
    let ptr = state as *mut async_channel::Sender<Event>;
    if msg == WM_HOTKEY
        && let Some(&action) = ACTIONS.get(w.0.wrapping_sub(BASE as usize))
    {
        let _ = unsafe { &*ptr }.try_send(Event::Shortcut(action));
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
    fn legacy_shortcuts_keep_existing_bindings() {
        let mut legacy = default_bindings();
        legacy[Action::Search as usize] = None;
        legacy[Action::MeterExclude as usize] =
            Chord::parse(&gpui::Keystroke::parse("ctrl-alt-g").unwrap());
        for count in [Action::Meter as usize, Action::Minimal as usize] {
            let json = serde_json::to_string(&legacy[..count]).unwrap();
            let mut deserializer = serde_json::Deserializer::from_str(&json);
            let loaded = read_bindings(&mut deserializer).unwrap();
            assert_eq!(&loaded[..count], &legacy[..count]);
            assert_eq!(loaded[Action::Minimal as usize], None);
        }
    }

    #[test]
    fn fullscreen_upgrade_preserves_the_existing_capture_and_avoids_conflicts() {
        let mut previous = default_bindings();
        let full = Action::SnipFullscreen as usize;
        let region = Action::Snip as usize;
        previous[region] = previous[full];
        let json = serde_json::to_string(&previous[..full]).unwrap();
        let migrated = read_bindings(&mut serde_json::Deserializer::from_str(&json)).unwrap();
        assert_eq!(migrated[region], previous[region]);
        assert!(migrated[full].is_none());
    }

    #[test]
    fn existing_shortcut_takes_priority_over_gif_default() {
        let mut legacy = default_bindings();
        legacy[Action::Clipboard as usize] = legacy[Action::Gifs as usize];
        let json = serde_json::to_string(&legacy[..Action::Gifs as usize]).unwrap();
        let loaded = read_bindings(&mut serde_json::Deserializer::from_str(&json)).unwrap();
        assert_eq!(loaded[Action::Gifs as usize], None);
        assert_eq!(
            loaded[Action::Clipboard as usize],
            legacy[Action::Clipboard as usize]
        );
    }

    #[test]
    fn capture_keys_use_the_native_virtual_key_and_modifier_bytes() {
        for (text, expected) in [
            ("h", b'H' as u32),
            ("ctrl-h", 0x248),
            ("ctrl-shift-s", 0x653),
            ("f7", 118),
            ("tab", 9),
            ("shift-right", 0x427),
            ("alt-backspace", 0x108),
            ("ctrl-,", 0x2bc),
            ("escape", 27),
        ] {
            let key = gpui::Keystroke::parse(text).unwrap();
            assert_eq!(Chord::capture_code(&key), Some(expected), "{text}");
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
        bindings[Action::Minimal as usize] =
            Chord::parse(&gpui::Keystroke::parse("ctrl-alt-m").unwrap());
        let json = serde_json::to_string(&bindings).unwrap();
        assert_eq!(serde_json::from_str::<Bindings>(&json).unwrap(), bindings);
    }
}
