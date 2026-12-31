use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{
    DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuRadioItem, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon,
    DestroyMenu, HICON, HMENU, LR_DEFAULTCOLOR, MF_POPUP, MF_SEPARATOR, MF_STRING, PostMessageW,
    RegisterWindowMessageW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP,
};
use windows::core::{HSTRING, w};

use super::display::{FOLLOW_MOUSE, monitors, selected_monitor};
use super::window::{cursor_screen_position, window_hwnd};

const CALLBACK: u32 = WM_APP + 41;
const SETTINGS: usize = 1;
const QUIT: usize = 2;
const NORMAL: usize = 3;
const MINIMAL: usize = 4;
const SNIP: usize = 5;
const DISPLAY_FIRST: usize = 100;

pub enum Command {
    Snip,
    Settings,
    Quit,
    Display(Option<String>),
    Minimal(bool),
}

fn app_icon(png: &[u8]) -> windows::core::Result<HICON> {
    unsafe { CreateIconFromResourceEx(png, true, 0x30000, 0, 0, LR_DEFAULTCOLOR) }
}

fn set_window_icons(hwnd: HWND, icon: HICON) {
    use windows::Win32::UI::WindowsAndMessaging::{ICON_BIG, ICON_SMALL, SendMessageW, WM_SETICON};
    for size in [ICON_BIG, ICON_SMALL] {
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(size as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
        }
    }
}

#[test]
fn branding_pngs_are_valid_windows_icons() {
    for png in [
        include_bytes!("../../assets/icons/hexnotch-window.png").as_slice(),
        include_bytes!("../../assets/icons/hexnotch-tray.png").as_slice(),
    ] {
        let icon = app_icon(png).unwrap();
        unsafe { DestroyIcon(icon).unwrap() };
    }
}

pub struct SettingsIcon(HICON);

impl SettingsIcon {
    pub fn install(window: &gpui::Window) -> Result<Self, Box<dyn std::error::Error>> {
        let hwnd = window_hwnd(window)?;
        let icon = Self(app_icon(include_bytes!(
            "../../assets/icons/hexnotch-window.png"
        ))?);
        set_window_icons(hwnd, icon.0);
        Ok(icon)
    }
}

impl Drop for SettingsIcon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    taskbar_created: u32,
    commands: async_channel::Sender<Command>,
    menu_open: Cell<bool>,
    monitor: RefCell<Option<String>>,
    always_minimal: Cell<bool>,
}

impl Tray {
    pub fn register(
        window: &gpui::Window,
    ) -> Result<(Rc<Self>, async_channel::Receiver<Command>), Box<dyn std::error::Error>> {
        let hwnd = window_hwnd(window)?;
        let (commands, receiver) = async_channel::unbounded();
        unsafe {
            let icon = app_icon(include_bytes!("../../assets/icons/hexnotch-tray.png"))?;
            let tray = Rc::new(Self {
                hwnd,
                icon,
                commands,
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                menu_open: Cell::new(false),
                monitor: RefCell::new(None),
                always_minimal: Cell::new(false),
            });
            let state = Rc::into_raw(tray.clone());
            if !SetWindowSubclass(hwnd, Some(window_proc), 1, state as usize).as_bool() {
                drop(Rc::from_raw(state));
                return Err("Could not register the tray window handler".into());
            }
            set_window_icons(hwnd, icon);
            tray.add();
            Ok((tray, receiver))
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        }
    }

    fn add(&self) {
        let mut data = self.data();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = CALLBACK;
        data.hIcon = self.icon;
        for (slot, unit) in data.szTip.iter_mut().zip("HexNotch".encode_utf16()) {
            *slot = unit;
        }
        if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
            crate::diagnostic_error!("Could not add the HexNotch tray icon");
        }
    }

    pub fn remove(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
        }
    }

    pub fn set_monitor(&self, monitor: Option<String>) {
        *self.monitor.borrow_mut() = monitor;
    }

    pub fn set_always_minimal(&self, minimal: bool) {
        self.always_minimal.set(minimal);
    }

    fn show_menu(&self) {
        let Some(point) = cursor_screen_position() else {
            return;
        };
        if self.menu_open.get() {
            return;
        }
        // Keep an owned snapshot while TrackPopupMenu pumps nested messages.
        let selection = self.monitor.borrow().clone();
        let minimal = self.always_minimal.get();
        let displays = monitors();
        let selected = selected_monitor(&displays, selection.as_deref());
        let mut options = vec![
            ("Primary display".to_owned(), None, selection.is_none()),
            (
                "Follow pointer".to_owned(),
                Some(FOLLOW_MOUSE.to_owned()),
                selection.as_deref() == Some(FOLLOW_MOUSE),
            ),
        ];
        options.extend(displays.iter().map(|display| {
            (
                display.label(),
                Some(display.identity().to_owned()),
                selection.is_some()
                    && selection.as_deref() != Some(FOLLOW_MOUSE)
                    && selected == Some(display),
            )
        }));
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            self.menu_open.set(true);
            let _ = AppendMenuW(menu, MF_STRING, SNIP, w!("Capture screen &region"));
            let _ = AppendMenuW(menu, MF_STRING, SETTINGS, w!("&Settings"));
            if let Err(error) = append_mode_menu(menu, minimal) {
                crate::diagnostic_error!("Could not create the tray notch mode menu: {error}");
            }
            if let Ok(display_menu) = CreatePopupMenu() {
                let result = (|| -> windows::core::Result<()> {
                    for (index, (label, _, _)) in options.iter().enumerate() {
                        AppendMenuW(
                            display_menu,
                            MF_STRING,
                            DISPLAY_FIRST + index,
                            &HSTRING::from(label),
                        )?;
                    }
                    if let Some(index) = options.iter().position(|(_, _, checked)| *checked) {
                        CheckMenuRadioItem(
                            display_menu,
                            DISPLAY_FIRST as u32,
                            (DISPLAY_FIRST + options.len() - 1) as u32,
                            (DISPLAY_FIRST + index) as u32,
                            0,
                        )?;
                    }
                    AppendMenuW(menu, MF_POPUP, display_menu.0 as usize, w!("&Display"))
                })();
                if let Err(error) = result {
                    let _ = DestroyMenu(display_menu);
                    crate::diagnostic_error!("Could not create the tray display menu: {error}");
                }
                // On success, the parent menu owns and destroys the submenu.
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("&Quit"));
            let _ = SetForegroundWindow(self.hwnd);
            let selected = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                point.x,
                point.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            self.menu_open.set(false);
            let command = match selected.0 as usize {
                SNIP => Command::Snip,
                SETTINGS => Command::Settings,
                QUIT => Command::Quit,
                NORMAL => Command::Minimal(false),
                MINIMAL => Command::Minimal(true),
                id => match id
                    .checked_sub(DISPLAY_FIRST)
                    .and_then(|index| options.get(index))
                {
                    Some((_, monitor, _)) => Command::Display(monitor.clone()),
                    None => return,
                },
            };
            let _ = self.commands.try_send(command);
        }
    }
}

fn append_mode_menu(parent: HMENU, minimal: bool) -> windows::core::Result<()> {
    let menu = unsafe { CreatePopupMenu()? };
    let result = unsafe {
        (|| {
            AppendMenuW(menu, MF_STRING, NORMAL, w!("&Normal"))?;
            AppendMenuW(menu, MF_STRING, MINIMAL, w!("&Minimal"))?;
            CheckMenuRadioItem(
                menu,
                NORMAL as u32,
                MINIMAL as u32,
                if minimal { MINIMAL } else { NORMAL } as u32,
                0,
            )?;
            AppendMenuW(parent, MF_POPUP, menu.0 as usize, w!("&Notch mode"))
        })()
    };
    if result.is_err() {
        let _ = unsafe { DestroyMenu(menu) };
    }
    result
}

#[test]
fn tray_notch_mode_menu_checks_only_the_selected_mode() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuState, GetSubMenu, MF_BYCOMMAND, MF_CHECKED,
    };
    for minimal in [false, true] {
        unsafe {
            let parent = CreatePopupMenu().unwrap();
            append_mode_menu(parent, minimal).unwrap();
            let menu = GetSubMenu(parent, 0);
            assert_eq!(
                GetMenuState(menu, NORMAL as u32, MF_BYCOMMAND) & MF_CHECKED.0 != 0,
                !minimal
            );
            assert_eq!(
                GetMenuState(menu, MINIMAL as u32, MF_BYCOMMAND) & MF_CHECKED.0 != 0,
                minimal
            );
            DestroyMenu(parent).unwrap();
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.icon);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    state: usize,
) -> LRESULT {
    // TrackPopupMenu pumps messages, so keep the state alive through nested destruction.
    let ptr = state as *const Tray;
    let tray = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    match message {
        CALLBACK if wparam.0 == 1 => {
            if matches!(lparam.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) {
                tray.show_menu();
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(window_proc), id);
            tray.remove();
            tray.commands.close();
            drop(Rc::from_raw(ptr));
        },
        _ if message != 0 && message == tray.taskbar_created => tray.add(),
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}
