pub mod devices;
pub mod power;
use windows::{
    Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState},
    Win32::{
        Foundation::{LPARAM, WPARAM},
        System::{Power::*, Registry::*},
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

#[derive(Default, PartialEq, Clone, Debug)]
pub struct Snapshot {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub wifi_names: Vec<String>,
    pub bluetooth_names: Vec<String>,
    pub dark: Option<bool>,
    pub battery: Option<u8>,
    pub plugged: Option<bool>,
    pub power_mode: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Wifi,
    Bluetooth,
    Mute,
    Mic,
    Dark,
    Awake,
    Screen,
}

const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const APPS: PCWSTR = w!("AppsUseLightTheme");

fn dark_mode() -> Option<bool> {
    let mut value = 0u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            APPS,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut 4),
        )
    }
    .ok()
    .ok()?;
    Some(value == 0)
}
fn toggle_dark() -> Option<()> {
    let light = u32::from(dark_mode()?);
    unsafe {
        for name in [APPS, w!("SystemUsesLightTheme")] {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                name,
                REG_DWORD.0,
                Some((&raw const light).cast()),
                4,
            )
            .ok()
            .ok()?;
        }
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
    }
    Some(())
}

// Execution state belongs to the calling thread. Always use the GPUI thread.
pub fn awake(enabled: bool) -> bool {
    let flags = if enabled {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe { SetThreadExecutionState(flags).0 != 0 }
}

pub fn read() -> Snapshot {
    let mut state = Snapshot {
        dark: dark_mode(),
        power_mode: power::current_name().ok(),
        ..Default::default()
    };
    let mut power = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut power) }.is_ok() {
        state.plugged = (power.ACLineStatus <= 1).then_some(power.ACLineStatus == 1);
        if power.BatteryFlag & 128 == 0 && power.BatteryLifePercent <= 100 {
            state.battery = Some(power.BatteryLifePercent);
        }
    }
    if let Ok(radios) = Radio::GetRadiosAsync().and_then(|op| op.get()) {
        for radio in radios {
            let slot = match radio.Kind() {
                Ok(RadioKind::WiFi) => &mut state.wifi,
                Ok(RadioKind::Bluetooth) => &mut state.bluetooth,
                _ => continue,
            };
            if slot.is_none() {
                *slot = match radio.State() {
                    Ok(RadioState::On) => Some(true),
                    Ok(RadioState::Off) => Some(false),
                    _ => None,
                };
            }
        }
    }
    if state.wifi == Some(true) {
        state.wifi_names = devices::connected_wifi()
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        state.wifi_names.sort();
        state.wifi_names.dedup();
    }
    if state.bluetooth == Some(true) {
        state.bluetooth_names = devices::connected_bluetooth_names();
    }
    state
}

pub async fn toggle_radio(action: Action) -> Option<()> {
    let kind = if action == Action::Wifi {
        RadioKind::WiFi
    } else {
        RadioKind::Bluetooth
    };
    if Radio::RequestAccessAsync().ok()?.await.ok()? != RadioAccessStatus::Allowed {
        return None;
    }
    for radio in Radio::GetRadiosAsync().ok()?.await.ok()? {
        if radio.Kind().ok() != Some(kind) {
            continue;
        }
        let target = match radio.State().ok()? {
            RadioState::On => RadioState::Off,
            RadioState::Off => RadioState::On,
            _ => continue,
        };
        return (radio.SetStateAsync(target).ok()?.await.ok()? == RadioAccessStatus::Allowed)
            .then_some(());
    }
    None
}
pub fn perform(action: Action) -> Option<()> {
    match action {
        Action::Dark => toggle_dark(),
        Action::Mute => super::audio::change_output(super::audio::OutputChange::ToggleMute).ok(),
        Action::Mic => super::audio::microphone(true).map(|_| ()),
        Action::Screen => {
            std::thread::sleep(std::time::Duration::from_millis(250));
            unsafe {
                PostMessageW(
                    Some(HWND_BROADCAST),
                    WM_SYSCOMMAND,
                    WPARAM(SC_MONITORPOWER as usize),
                    LPARAM(2),
                )
            }
            .ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "Reads current Windows radio, power and theme settings"]
    fn read_panel_state() {
        let state = super::read();
        println!("{state:?}");
        assert!(state.battery.is_none_or(|level| level <= 100));
    }
}
