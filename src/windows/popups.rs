use crate::appearance::Popups;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, Ordering},
};
use windows::{
    Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
        Enumeration::{DeviceInformation, DeviceWatcher},
    },
    Foundation::TypedEventHandler,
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
    Bluetooth(String),
}
impl Status {
    pub fn enabled(&self, p: Popups) -> bool {
        match self {
            Self::Caps(_) => p.caps_lock,
            Self::Mic(_) => p.microphone,
            Self::Brightness(_) => p.brightness,
            Self::Bluetooth(_) => p.bluetooth,
        }
    }
    pub fn label(&self) -> String {
        match self {
            Self::Caps(on) => format!("Caps Lock {}", if *on { "on" } else { "off" }),
            Self::Mic(muted) => format!("Microphone {}", if *muted { "muted" } else { "unmuted" }),
            Self::Brightness(level) => format!("Brightness   {level}%"),
            Self::Bluetooth(name) => format!("Connected   ·   {name}"),
        }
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
    power: Option<HPOWERNOTIFY>,
    devices: Vec<DeviceWatcher>,
    connections: async_channel::Receiver<String>,
    caps: bool,
    brightness: u8,
    mic: Option<bool>,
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
        let devices = [
            BluetoothDevice::GetDeviceSelectorFromConnectionStatus(
                BluetoothConnectionStatus::Connected,
            ),
            BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(
                BluetoothConnectionStatus::Connected,
            ),
        ]
        .into_iter()
        .flatten()
        .filter_map(|selector| {
            let watcher = DeviceInformation::CreateWatcherAqsFilter(&selector).ok()?;
            let ready = Arc::new(AtomicBool::new(false));
            let started = ready.clone();
            watcher
                .EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
                    started.store(true, Ordering::Release);
                    Ok(())
                }))
                .ok()?;
            let sender = tx.clone();
            watcher
                .Added(&TypedEventHandler::new(
                    move |_, device: windows::core::Ref<DeviceInformation>| {
                        // Ignore devices already present on startup.
                        if ready.load(Ordering::Acquire)
                            && let Some(name) = device.as_ref().and_then(|d| d.Name().ok())
                            && !name.is_empty()
                        {
                            let _ = sender.try_send(name.to_string());
                        }
                        Ok(())
                    },
                ))
                .ok()?;
            watcher.Start().ok()?;
            Some(watcher)
        })
        .collect();
        Self {
            power,
            devices,
            connections,
            caps: caps_lock(),
            brightness: 255,
            mic: None,
        }
    }
    pub fn poll(&mut self, mic: Option<bool>, settings: Popups) -> Option<Status> {
        self.changes(
            mic,
            settings,
            BRIGHTNESS.load(Ordering::Relaxed),
            caps_lock(),
        )
    }
    fn changes(
        &mut self,
        mic: Option<bool>,
        settings: Popups,
        level: u8,
        caps: bool,
    ) -> Option<Status> {
        let mut event = None;
        if let Ok(name) = self.connections.try_recv()
            && settings.bluetooth
        {
            event = Some(Status::Bluetooth(name));
        }
        if let Some(muted) = mic
            && self.mic.replace(muted).is_some_and(|prev| prev != muted)
            && settings.microphone
        {
            event = Some(Status::Mic(muted));
        }
        if level != self.brightness {
            if self.brightness != 255 && settings.brightness {
                event = Some(Status::Brightness(level));
            }
            self.brightness = level;
        }
        if caps != self.caps {
            self.caps = caps;
            if settings.caps_lock {
                event = Some(Status::Caps(caps));
            }
        }
        event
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
    #[test]
    fn startup_and_disabled_events_are_silent() {
        let (sender, connections) = async_channel::bounded(4);
        let mut watch = Watch {
            power: None,
            devices: Vec::new(),
            connections,
            caps: false,
            brightness: 255,
            mic: None,
        };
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
}
