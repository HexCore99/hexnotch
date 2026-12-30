use crate::appearance::Popups;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicU8, Ordering},
};
mod bluetooth;
pub(super) mod brightness;
mod ddc;
pub use brightness::Control as BrightnessControl;
use windows::{
    Devices::Enumeration::DeviceWatcher,
    Win32::{
        Foundation::{HANDLE, LPARAM, WPARAM},
        System::{
            Power::{
                HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
                UnregisterPowerSettingNotification,
            },
            SystemServices::GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS,
        },
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VK_CAPITAL},
            WindowsAndMessaging::{DEVICE_NOTIFY_WINDOW_HANDLE, PBT_POWERSETTINGCHANGE},
        },
    },
};

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Caps(bool),
    Mic(bool),
    Brightness(u8),
    MonitorBrightness(String, u8),
    Bluetooth(String),
}
impl Status {
    pub fn brightness(&self) -> Option<(&str, u8)> {
        match self {
            Self::Brightness(level) => Some(("Brightness", *level)),
            Self::MonitorBrightness(display, level) => Some((display, *level)),
            _ => None,
        }
    }
    pub fn enabled(&self, p: Popups) -> bool {
        match self {
            Self::Caps(_) => p.caps_lock,
            Self::Mic(_) => p.microphone,
            Self::Brightness(_) | Self::MonitorBrightness(..) => p.brightness,
            Self::Bluetooth(_) => p.bluetooth,
        }
    }
    pub fn label(&self) -> String {
        match self {
            Self::Caps(on) => format!("Caps Lock {}", if *on { "on" } else { "off" }),
            Self::Mic(muted) => format!("Microphone {}", if *muted { "muted" } else { "unmuted" }),
            Self::Brightness(level) => format!("Brightness   {level}%"),
            Self::MonitorBrightness(display, level) => format!("{display} brightness   {level}%"),
            Self::Bluetooth(name) => format!("Connected   ·   {name}"),
        }
    }
}

fn same_brightness_source(a: &Status, b: &Status) -> bool {
    match (a, b) {
        (Status::Brightness(_), Status::Brightness(_)) => true,
        (Status::MonitorBrightness(a, _), Status::MonitorBrightness(b, _)) => a == b,
        _ => false,
    }
}
static BRIGHTNESS: AtomicU8 = AtomicU8::new(255);
pub unsafe fn power_change(w: WPARAM, l: LPARAM) {
    if w.0 as u32 != PBT_POWERSETTINGCHANGE || l.0 == 0 {
        return;
    }
    // Windows owns this variable-length structure for the duration of WM_POWERBROADCAST.
    let info = unsafe { &*(l.0 as *const POWERBROADCAST_SETTING) };
    if info.PowerSetting == GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS && info.DataLength >= 4 {
        let value = unsafe { info.Data.as_ptr().cast::<u32>().read_unaligned() };
        BRIGHTNESS.store(value.min(100) as u8, Ordering::Relaxed);
    }
}

pub struct Watch {
    pub brightness_control: BrightnessControl,
    power: Option<HPOWERNOTIFY>,
    devices: Vec<DeviceWatcher>,
    connections: async_channel::Receiver<String>,
    caps: bool,
    brightness: u8,
    mic: Option<bool>,
    pending: VecDeque<Status>,
    brightness_events: async_channel::Receiver<Status>,
    _brightness_shutdown: crossbeam_channel::Sender<()>,
    brightness_enabled: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

fn caps_lock() -> bool {
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 }
}

impl Watch {
    pub fn new(window: &gpui::Window) -> Self {
        let power = super::window::window_hwnd(window)
            .ok()
            .and_then(|hwnd| unsafe {
                RegisterPowerSettingNotification(
                    HANDLE(hwnd.0),
                    &GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
                .ok()
            });
        let (tx, connections) = async_channel::bounded(16);
        let devices = bluetooth::start(tx);
        let (_brightness_shutdown, brightness_events, brightness_enabled, brightness_control) =
            brightness::start();
        Self {
            brightness_control,
            power,
            devices,
            connections,
            caps: caps_lock(),
            brightness: 255,
            mic: None,
            pending: VecDeque::new(),
            brightness_events,
            _brightness_shutdown,
            brightness_enabled,
        }
    }
    pub fn poll(
        &mut self,
        mic: Option<bool>,
        mut settings: Popups,
        ready: bool,
        current: Option<&Status>,
        panel_open: bool,
        allow_brightness_popup: bool,
    ) -> Option<Status> {
        self.brightness_enabled
            .store(settings.brightness || panel_open, Ordering::Relaxed);
        if !allow_brightness_popup {
            settings.brightness = false;
            self.pending.retain(|event| event.brightness().is_none());
        }
        while let Ok(event) = self.brightness_events.try_recv() {
            if let Status::Brightness(level) = &event {
                let changed = self.brightness != *level;
                self.brightness = *level;
                if !changed {
                    continue;
                }
            }
            if event.enabled(settings) {
                self.enqueue(event);
            }
        }
        self.collect_changes(
            mic,
            settings,
            BRIGHTNESS.load(Ordering::Relaxed),
            caps_lock(),
        );
        if ready {
            self.take(settings)
        } else {
            current.and_then(|current| {
                let index = self
                    .pending
                    .iter()
                    .position(|event| same_brightness_source(event, current))?;
                self.pending.remove(index)
            })
        }
    }
    fn enqueue(&mut self, event: Status) {
        // Keep the newest level/state while another popup is being shown.
        if let Some(old) = self.pending.iter_mut().find(|old| {
            same_brightness_source(&event, old)
                || match (&event, &**old) {
                    (Status::Brightness(_), Status::Brightness(_))
                    | (Status::Mic(_), Status::Mic(_))
                    | (Status::Caps(_), Status::Caps(_)) => true,
                    (Status::Bluetooth(a), Status::Bluetooth(b)) => a == b,
                    _ => false,
                }
        }) {
            *old = event;
        } else if self.pending.len() < 16 {
            self.pending.push_back(event);
        }
    }
    fn take(&mut self, settings: Popups) -> Option<Status> {
        while let Some(event) = self.pending.pop_front() {
            if event.enabled(settings) {
                return Some(event);
            }
        }
        None
    }
    #[cfg(test)]
    fn changes(
        &mut self,
        mic: Option<bool>,
        settings: Popups,
        level: u8,
        caps: bool,
    ) -> Option<Status> {
        self.collect_changes(mic, settings, level, caps);
        self.take(settings)
    }
    fn collect_changes(&mut self, mic: Option<bool>, settings: Popups, level: u8, caps: bool) {
        while let Ok(name) = self.connections.try_recv() {
            if settings.bluetooth {
                self.enqueue(Status::Bluetooth(name));
            }
        }
        if !settings.microphone {
            // Monitoring may have paused. The first reading after re-enabling
            // establishes a baseline instead of replaying an old mute change.
            self.mic = None;
        } else if let Some(muted) = mic
            && self.mic.replace(muted).is_some_and(|prev| prev != muted)
        {
            self.enqueue(Status::Mic(muted));
        }
        if level != self.brightness {
            if self.brightness != 255 && level <= 100 && settings.brightness {
                self.enqueue(Status::Brightness(level));
            }
            self.brightness = level;
        }
        if caps != self.caps {
            self.caps = caps;
            if settings.caps_lock {
                self.enqueue(Status::Caps(caps));
            }
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        for w in &self.devices {
            let _ = w.Stop();
        }
        if let Some(handle) = self.power {
            let _ = unsafe { UnregisterPowerSettingNotification(handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (async_channel::Sender<String>, Watch) {
        let (sender, connections) = async_channel::bounded(4);
        let watch = Watch {
            brightness_control: BrightnessControl::default(),
            power: None,
            devices: Vec::new(),
            connections,
            caps: false,
            brightness: 255,
            mic: None,
            pending: VecDeque::new(),
            brightness_events: async_channel::bounded(1).1,
            _brightness_shutdown: crossbeam_channel::bounded(0).0,
            brightness_enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        (sender, watch)
    }
    #[test]
    fn startup_and_disabled_events_are_silent() {
        let (sender, mut watch) = fixture();
        let on = Popups::default();
        let off = Popups {
            microphone: false,
            brightness: false,
            bluetooth: false,
            caps_lock: false,
            ..on
        };
        assert_eq!(watch.changes(Some(false), on, 60, false), None);
        sender.try_send("Headphones".into()).unwrap();
        assert_eq!(watch.changes(Some(true), off, 65, true), None);
        assert_eq!(watch.changes(Some(true), on, 65, true), None);
        assert_eq!(
            watch.changes(None, on, 65, false),
            Some(Status::Caps(false))
        );
        assert_eq!(
            watch.changes(Some(false), on, 65, false),
            Some(Status::Mic(false))
        );
        assert_eq!(
            watch.changes(None, on, 80, false),
            Some(Status::Brightness(80))
        );
        sender.try_send("Speaker".into()).unwrap();
        assert_eq!(
            watch.changes(None, on, 80, false),
            Some(Status::Bluetooth("Speaker".into()))
        );
    }
    #[test]
    fn resuming_microphone_monitoring_does_not_replay_an_old_change() {
        let (_, mut watch) = fixture();
        let on = Popups::default();
        let off = Popups {
            microphone: false,
            ..on
        };
        assert_eq!(watch.changes(Some(false), on, 60, false), None);
        assert_eq!(watch.changes(None, off, 60, false), None);
        assert_eq!(watch.changes(Some(true), on, 60, false), None);
        assert_eq!(
            watch.changes(Some(false), on, 60, false),
            Some(Status::Mic(false))
        );
    }

    #[test]
    fn simultaneous_events_are_retained_and_levels_coalesce() {
        let (sender, mut watch) = fixture();
        let settings = Popups::default();
        watch.collect_changes(Some(false), settings, 40, false);
        sender.try_send("Headset".into()).unwrap();
        watch.collect_changes(Some(true), settings, 50, true);
        watch.collect_changes(Some(true), settings, 65, true);
        assert_eq!(
            watch.take(settings),
            Some(Status::Bluetooth("Headset".into()))
        );
        assert_eq!(watch.take(settings), Some(Status::Mic(true)));
        assert_eq!(watch.take(settings), Some(Status::Brightness(65)));
        assert_eq!(watch.take(settings), Some(Status::Caps(true)));
        assert_eq!(watch.take(settings), None);
        watch.enqueue(Status::Bluetooth("Disabled".into()));
        assert_eq!(
            watch.take(Popups {
                bluetooth: false,
                ..settings
            }),
            None
        );
    }
    #[test]
    fn first_wmi_change_is_not_lost_without_a_startup_baseline() {
        let (_, mut watch) = fixture();
        let (sender, events) = async_channel::bounded(2);
        watch.brightness_events = events;
        sender.try_send(Status::Brightness(70)).unwrap();
        assert_eq!(
            watch.poll(None, Popups::default(), false, None, false, true),
            None
        );
        assert_eq!(watch.take(Popups::default()), Some(Status::Brightness(70)));
    }
    #[test]
    fn expanded_notch_discards_brightness_popups_without_stopping_monitor_reads() {
        let (_, mut watch) = fixture();
        let (sender, events) = async_channel::bounded(2);
        watch.brightness_events = events;
        watch.enqueue(Status::MonitorBrightness("Display 1".into(), 55));
        watch.enqueue(Status::Caps(true));
        sender.try_send(Status::Brightness(70)).unwrap();
        assert_eq!(
            watch.poll(None, Popups::default(), true, None, true, false),
            Some(Status::Caps(true))
        );
        assert!(watch.brightness_enabled.load(Ordering::Relaxed));
        assert_eq!(watch.take(Popups::default()), None);
    }
    #[test]
    fn equal_percentages_on_different_displays_are_not_duplicates() {
        let (_, mut watch) = fixture();
        let a = Status::MonitorBrightness("Display 1".into(), 55);
        let b = Status::MonitorBrightness("Display 2".into(), 55);
        watch.enqueue(a.clone());
        watch.enqueue(b.clone());
        assert_eq!(watch.take(Popups::default()), Some(a));
        assert_eq!(watch.take(Popups::default()), Some(b));
        let label = Status::MonitorBrightness("Display 2".into(), 72).label();
        assert!(label.contains("Display 2") && label.contains("72%"));
    }
    #[test]
    fn visible_display_percentage_updates_without_discarding_other_displays() {
        let (_, mut watch) = fixture();
        let current = Status::MonitorBrightness("Display 1".into(), 55);
        let a = Status::MonitorBrightness("Display 1".into(), 65);
        let b = Status::MonitorBrightness("Display 2".into(), 65);
        watch.enqueue(b.clone());
        watch.enqueue(a.clone());
        assert_eq!(
            watch.poll(None, Popups::default(), false, Some(&current), false, true),
            Some(a)
        );
        assert_eq!(watch.take(Popups::default()), Some(b));
    }
}
