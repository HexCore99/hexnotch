use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use windows::{
    Devices::{
        Bluetooth::{BluetoothDevice, BluetoothLEDevice},
        Enumeration::{
            DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
        },
    },
    Foundation::{IPropertyValue, TypedEventHandler},
    core::{HSTRING, Interface},
};

const CONNECTED: &str = "System.Devices.Aep.IsConnected";
const NAME: &str = "System.ItemNameDisplay";

#[derive(Default)]
struct Device {
    name: String,
    connected: bool,
    announced: bool,
}
#[derive(Default)]
struct Connections {
    ready: bool,
    devices: HashMap<String, Device>,
}
impl Connections {
    fn update(
        &mut self,
        id: String,
        name: Option<String>,
        connected: Option<bool>,
    ) -> Option<String> {
        let device = self.devices.entry(id).or_default();
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            device.name = name;
        }
        if let Some(connected) = connected {
            device.connected = connected;
        }
        if !device.connected {
            device.announced = false;
        }
        if !self.ready {
            device.announced = device.connected;
        }
        if self.ready && device.connected && !device.announced && !device.name.is_empty() {
            device.announced = true;
            Some(device.name.clone())
        } else {
            None
        }
    }
}

fn watcher(
    selector: HSTRING,
    sender: async_channel::Sender<String>,
) -> windows::core::Result<DeviceWatcher> {
    let properties: windows_collections::IIterable<HSTRING> =
        vec![CONNECTED.into(), NAME.into()].into();
    let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &selector,
        &properties,
        DeviceInformationKind::AssociationEndpoint,
    )?;
    let state = Arc::new(Mutex::new(Connections::default()));
    let added = state.clone();
    let added_sender = sender.clone();
    watcher.Added(&TypedEventHandler::new(
        move |_, info: windows::core::Ref<DeviceInformation>| {
            if let Some(info) = info.as_ref() {
                let properties = info.Properties()?;
                let connected = properties
                    .Lookup(&HSTRING::from(CONNECTED))
                    .ok()
                    .and_then(|v| v.cast::<IPropertyValue>().ok())
                    .and_then(|v| v.GetBoolean().ok());
                if let Ok(mut state) = added.lock()
                    && let Some(name) = state.update(
                        info.Id()?.to_string(),
                        info.Name().ok().map(|n| n.to_string()),
                        connected,
                    )
                {
                    let _ = added_sender.try_send(name);
                }
            }
            Ok(())
        },
    ))?;
    let updated = state.clone();
    watcher.Updated(&TypedEventHandler::new(
        move |_, update: windows::core::Ref<DeviceInformationUpdate>| {
            if let Some(update) = update.as_ref() {
                let properties = update.Properties()?;
                let value = |key: &str| {
                    properties
                        .Lookup(&HSTRING::from(key))
                        .ok()
                        .and_then(|v| v.cast::<IPropertyValue>().ok())
                };
                let connected = value(CONNECTED).and_then(|v| v.GetBoolean().ok());
                let name = value(NAME)
                    .and_then(|v| v.GetString().ok())
                    .map(|n| n.to_string());
                if let Ok(mut state) = updated.lock()
                    && let Some(name) = state.update(update.Id()?.to_string(), name, connected)
                {
                    let _ = sender.try_send(name);
                }
            }
            Ok(())
        },
    ))?;
    let removed = state.clone();
    watcher.Removed(&TypedEventHandler::new(
        move |_, update: windows::core::Ref<DeviceInformationUpdate>| {
            if let Some(update) = update.as_ref()
                && let Ok(mut state) = removed.lock()
            {
                state.devices.remove(&update.Id()?.to_string());
            }
            Ok(())
        },
    ))?;
    watcher.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
        if let Ok(mut state) = state.lock() {
            state.ready = true;
        }
        Ok(())
    }))?;
    watcher.Start()?;
    Ok(watcher)
}

pub(super) fn start(sender: async_channel::Sender<String>) -> Vec<DeviceWatcher> {
    [
        BluetoothDevice::GetDeviceSelector(),
        BluetoothLEDevice::GetDeviceSelector(),
    ]
    .into_iter()
    .filter_map(
        |selector| match selector.and_then(|s| watcher(s, sender.clone())) {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                crate::diagnostic_error!("Could not watch Bluetooth connections: {error}");
                None
            }
        },
    )
    .collect()
}

#[cfg(test)]
mod tests {
    use super::Connections;
    #[test]
    fn initial_devices_are_silent_and_connection_updates_include_reconnects() {
        let mut state = Connections::default();
        assert_eq!(
            state.update("keyboard".into(), Some("AK820 MAX-2".into()), Some(true)),
            None
        );
        state.ready = true;
        assert_eq!(state.update("keyboard".into(), None, Some(true)), None);
        assert_eq!(state.update("keyboard".into(), None, Some(false)), None);
        assert_eq!(
            state.update("keyboard".into(), None, Some(true)),
            Some("AK820 MAX-2".into())
        );
        assert_eq!(
            state.update("headphones".into(), Some("Headphones".into()), Some(false)),
            None
        );
        assert_eq!(
            state.update("headphones".into(), None, Some(true)),
            Some("Headphones".into())
        );
        assert_eq!(
            state.update("mouse".into(), Some("Mouse".into()), Some(true)),
            Some("Mouse".into())
        );
        assert_eq!(state.update("late".into(), None, Some(true)), None);
        assert_eq!(
            state.update("late".into(), Some("Late name".into()), None),
            Some("Late name".into())
        );
    }

    #[test]
    #[ignore = "Enumerates real Bluetooth AEP properties without connecting or disconnecting devices"]
    fn installed_bluetooth_connection_properties() {
        use super::*;
        let initialized = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            )
        }
        .is_ok();
        for selector in [
            BluetoothDevice::GetDeviceSelector().unwrap(),
            BluetoothLEDevice::GetDeviceSelector().unwrap(),
        ] {
            let properties: windows_collections::IIterable<HSTRING> =
                vec![CONNECTED.into(), NAME.into()].into();
            let devices = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
                &selector,
                &properties,
                DeviceInformationKind::AssociationEndpoint,
            )
            .unwrap()
            .get()
            .unwrap();
            for device in devices {
                let connected = device
                    .Properties()
                    .unwrap()
                    .Lookup(&HSTRING::from(CONNECTED))
                    .unwrap()
                    .cast::<IPropertyValue>()
                    .unwrap()
                    .GetBoolean()
                    .unwrap();
                eprintln!("{}: connected={connected}", device.Name().unwrap());
            }
        }
        let (sender, receiver) = async_channel::bounded(16);
        let watchers = start(sender);
        assert_eq!(watchers.len(), 2);
        std::thread::sleep(std::time::Duration::from_secs(2));
        assert!(
            receiver.try_recv().is_err(),
            "Startup must not produce connection popups"
        );
        for watcher in watchers {
            watcher.Stop().unwrap();
        }
        if initialized {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}
