use std::ffi::c_void;
use windows::{
    Devices::{
        Bluetooth::*,
        Enumeration::{DeviceInformation, DeviceInformationKind, DeviceWatcher},
        WiFi::*,
    },
    Networking::Connectivity::NetworkAuthenticationType,
    Security::Credentials::PasswordCredential,
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::{HANDLE, PROPERTYKEY},
        Media::Audio::*,
        NetworkManagement::WiFi::{
            self as wlan, WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST,
        },
        System::Com::{StructuredStorage::PropVariantToStringAlloc, *},
    },
    core::{GUID, HRESULT, HSTRING, Result},
};

#[derive(Clone)]
pub enum Target {
    PowerScheme(GUID),
    Endpoint(String),
    Network(WiFiAdapter, WiFiAvailableNetwork, bool),
    SavedNetwork {
        adapter_id: GUID,
        profile: String,
        ssid: String,
    },
    Bluetooth,
    Pair(DeviceInformation),
    Display(String),
}
#[derive(Clone)]
pub struct Choice {
    pub name: String,
    pub status: String,
    pub selected: bool,
    pub target: Target,
}

// Match RustyFiles' IPolicyConfig layout and leave communications defaults alone.
#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows::core::IUnknown {
    fn get_mix_format(&self, id: *const u16, format: *mut *mut c_void) -> windows::core::HRESULT;
    fn get_device_format(
        &self,
        id: *const u16,
        default: i32,
        format: *mut *mut c_void,
    ) -> windows::core::HRESULT;
    fn reset_device_format(&self, id: *const u16) -> windows::core::HRESULT;
    fn set_device_format(
        &self,
        id: *const u16,
        endpoint: *mut c_void,
        mix: *mut c_void,
    ) -> windows::core::HRESULT;
    fn get_processing_period(
        &self,
        id: *const u16,
        default: i32,
        usual: *mut i64,
        least: *mut i64,
    ) -> windows::core::HRESULT;
    fn set_processing_period(&self, id: *const u16, period: *mut i64) -> windows::core::HRESULT;
    fn get_share_mode(&self, id: *const u16, mode: *mut c_void) -> windows::core::HRESULT;
    fn set_share_mode(&self, id: *const u16, mode: *mut c_void) -> windows::core::HRESULT;
    fn get_property_value(
        &self,
        id: *const u16,
        key: *const PROPERTYKEY,
        value: *mut c_void,
    ) -> windows::core::HRESULT;
    fn set_property_value(
        &self,
        id: *const u16,
        key: *const PROPERTYKEY,
        value: *mut c_void,
    ) -> windows::core::HRESULT;
    fn set_default_endpoint(&self, id: *const u16, role: i32) -> windows::core::HRESULT;
    fn set_endpoint_visibility(&self, id: *const u16, visible: i32) -> windows::core::HRESULT;
}

const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

fn com<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let result = work();
    unsafe { CoUninitialize() };
    result
}

pub fn switch(id: &str) -> Result<()> {
    com(|| unsafe {
        let policy: IPolicyConfig = CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        let id = HSTRING::from(id);
        for role in [eMultimedia, eConsole] {
            policy.set_default_endpoint(id.as_ptr(), role.0).ok()?;
        }
        Ok(())
    })
}

fn endpoint_id(endpoint: &IMMDevice) -> Result<String> {
    unsafe {
        let ptr = endpoint.GetId()?;
        let id = ptr.to_string();
        CoTaskMemFree(Some(ptr.0.cast()));
        Ok(id?)
    }
}

pub fn audio(input: bool) -> Result<Vec<Choice>> {
    com(|| unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let flow = if input { eCapture } else { eRender };
        let active = devices
            .GetDefaultAudioEndpoint(flow, eMultimedia)
            .ok()
            .and_then(|d| endpoint_id(&d).ok());
        let list = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut choices = Vec::new();
        for i in 0..list.GetCount()? {
            let Ok(device) = list.Item(i) else { continue };
            let Ok(id) = endpoint_id(&device) else {
                continue;
            };
            let name = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
                .and_then(|v| PropVariantToStringAlloc(&v))
                .ok()
                .and_then(|ptr| {
                    let name = ptr.to_string().ok();
                    CoTaskMemFree(Some(ptr.0.cast()));
                    name
                })
                .unwrap_or_else(|| format!("Device {}", i + 1));
            let selected = active.as_ref() == Some(&id);
            choices.push(Choice {
                name,
                status: if selected { "Default" } else { "Select" }.into(),
                selected,
                target: Target::Endpoint(id),
            });
        }
        Ok(choices)
    })
}

fn bluetooth_rows(connected_only: bool) -> Result<Vec<Choice>> {
    let connected = BluetoothConnectionStatus::Connected;
    let mut filters = vec![
        (
            BluetoothDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
            true,
        ),
        (
            BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
            true,
        ),
    ];
    if !connected_only {
        filters.extend([
            (
                BluetoothDevice::GetDeviceSelectorFromPairingState(true)?,
                false,
            ),
            (
                BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?,
                false,
            ),
        ]);
    }
    let mut rows = Vec::<Choice>::new();
    for (filter, selected) in filters {
        for device in DeviceInformation::FindAllAsyncAqsFilter(&filter)?.get()? {
            let name = device.Name()?.to_string();
            if !name.trim().is_empty() && !rows.iter().any(|r| r.name == name) {
                rows.push(Choice {
                    name,
                    selected,
                    status: if selected { "Connected" } else { "Paired" }.into(),
                    target: Target::Bluetooth,
                });
            }
        }
    }
    Ok(rows)
}

pub fn bluetooth() -> Result<Vec<Choice>> {
    bluetooth_rows(false)
}

pub fn connected_bluetooth_names() -> Vec<String> {
    let mut names: Vec<_> = bluetooth_rows(true)
        .unwrap_or_default()
        .into_iter()
        .map(|row| row.name)
        .collect();
    names.sort();
    names
}

// Run discovery separately so paired devices are immediately usable.
pub struct Discovery {
    watchers: Vec<DeviceWatcher>,
    pub found: async_channel::Receiver<Choice>,
}
impl Drop for Discovery {
    fn drop(&mut self) {
        for watcher in &self.watchers {
            let _ = watcher.Stop();
        }
    }
}
pub fn nearby() -> Result<Discovery> {
    use windows::Foundation::TypedEventHandler;
    let (sender, found) = async_channel::bounded(64);
    let mut discovery = Discovery {
        watchers: vec![],
        found,
    };
    for filter in [
        BluetoothDevice::GetDeviceSelectorFromPairingState(false)?,
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(false)?,
    ] {
        let props: windows_collections::IIterable<HSTRING> = Vec::new().into();
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &filter,
            &props,
            DeviceInformationKind::AssociationEndpoint,
        )?;
        let tx = sender.clone();
        watcher.Added(&TypedEventHandler::new(
            move |_, device: windows::core::Ref<DeviceInformation>| {
                if let Some(device) = device.as_ref()
                    && let Ok(name) = device.Name()
                    && !name.is_empty()
                    && device.Pairing().and_then(|p| p.CanPair()).unwrap_or(false)
                {
                    let _ = tx.try_send(Choice {
                        name: name.to_string(),
                        status: "Pair".into(),
                        selected: false,
                        target: Target::Pair(device.clone()),
                    });
                }
                Ok(())
            },
        ))?;
        watcher.Start()?;
        discovery.watchers.push(watcher);
    }
    Ok(discovery)
}

pub async fn pair(device: DeviceInformation) -> Result<bool> {
    use windows::Devices::Enumeration::DevicePairingResultStatus as Status;
    let result = device.Pairing()?.PairAsync()?.await?;
    Ok(matches!(
        result.Status()?,
        Status::Paired | Status::AlreadyPaired
    ))
}

// Query the association itself. Connection profiles can exist without an
// active association, and GetConnectedProfileAsync can omit an associated WLAN.
struct WlanHandle(HANDLE);

impl Drop for WlanHandle {
    fn drop(&mut self) {
        unsafe {
            wlan::WlanCloseHandle(self.0, None);
        }
    }
}

impl WlanHandle {
    fn open() -> Result<Self> {
        let mut handle = HANDLE::default();
        let mut version = 0;
        check_wlan(unsafe { wlan::WlanOpenHandle(2, None, &mut version, &mut handle) })?;
        Ok(Self(handle))
    }

    fn current_ssid(&self, id: &GUID) -> Option<String> {
        let mut data: *mut c_void = std::ptr::null_mut();
        let mut size = 0;
        let result = unsafe {
            wlan::WlanQueryInterface(
                self.0,
                id,
                wlan::wlan_intf_opcode_current_connection,
                None,
                &mut size,
                &mut data,
                None,
            )
        };
        if result != 0 || data.is_null() {
            return None;
        }
        unsafe {
            let name = if size as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
                let connection = &*data.cast::<WLAN_CONNECTION_ATTRIBUTES>();
                (connection.isState == wlan::wlan_interface_state_connected)
                    .then(|| ssid_name(&connection.wlanAssociationAttributes.dot11Ssid))
                    .filter(|name| !name.is_empty())
            } else {
                None
            };
            wlan::WlanFreeMemory(data);
            name
        }
    }

    fn saved_profiles(&self, id: &GUID) -> Result<Vec<SavedProfile>> {
        let mut list: *mut wlan::WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        check_wlan(unsafe { wlan::WlanGetAvailableNetworkList(self.0, id, 0, None, &mut list) })?;
        if list.is_null() {
            return Ok(Vec::new());
        }
        let profiles = unsafe {
            let entries = std::slice::from_raw_parts(
                (*list).Network.as_ptr(),
                (*list).dwNumberOfItems as usize,
            );
            let profiles = entries
                .iter()
                .filter(|entry| entry.dwFlags & wlan::WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0)
                .filter_map(|entry| {
                    let end = entry
                        .strProfileName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.strProfileName.len());
                    let profile = String::from_utf16_lossy(&entry.strProfileName[..end]);
                    if profile.is_empty() {
                        return None;
                    }
                    Some(SavedProfile {
                        ssid: ssid_name(&entry.dot11Ssid),
                        profile,
                        secure: entry.bSecurityEnabled.as_bool(),
                    })
                })
                .collect();
            wlan::WlanFreeMemory(list.cast());
            profiles
        };
        Ok(profiles)
    }
}

fn check_wlan(code: u32) -> Result<()> {
    HRESULT::from_win32(code).ok()
}

fn ssid_name(ssid: &wlan::DOT11_SSID) -> String {
    String::from_utf8_lossy(&ssid.ucSSID[..(ssid.uSSIDLength as usize).min(ssid.ucSSID.len())])
        .into_owned()
}

struct SavedProfile {
    ssid: String,
    profile: String,
    secure: bool,
}

pub fn connected_wifi() -> Vec<(GUID, String)> {
    let Ok(handle) = WlanHandle::open() else {
        return Vec::new();
    };
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    if unsafe { wlan::WlanEnumInterfaces(handle.0, None, &mut list) } != 0 || list.is_null() {
        return Vec::new();
    }
    let interfaces = unsafe {
        let entries = std::slice::from_raw_parts(
            (*list).InterfaceInfo.as_ptr(),
            (*list).dwNumberOfItems as usize,
        );
        let ids: Vec<_> = entries
            .iter()
            .filter(|entry| entry.isState == wlan::wlan_interface_state_connected)
            .map(|entry| entry.InterfaceGuid)
            .collect();
        wlan::WlanFreeMemory(list.cast());
        ids
    };
    interfaces
        .into_iter()
        .filter_map(|id| handle.current_ssid(&id).map(|name| (id, name)))
        .collect()
}

// Called on a background worker. WlanConnect starts the association
// asynchronously, so wait for the requested SSID before reporting success.
pub fn connect_saved(adapter_id: GUID, profile: &str, ssid: &str) -> Result<bool> {
    let wlan = WlanHandle::open()?;
    let profile: Vec<u16> = profile.encode_utf16().chain(Some(0)).collect();
    let params = wlan::WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan::wlan_connection_mode_profile,
        strProfile: windows::core::PCWSTR(profile.as_ptr()),
        dot11BssType: wlan::dot11_BSS_type_any,
        ..Default::default()
    };
    check_wlan(unsafe { wlan::WlanConnect(wlan.0, &adapter_id, &params, None) })?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        if wlan.current_ssid(&adapter_id).as_deref() == Some(ssid) {
            return Ok(true);
        }
        if std::time::Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

// Leaving a network must keep the Windows profile and saved credentials.
pub fn disconnect_wifi(adapter_id: GUID) -> Result<()> {
    let handle = WlanHandle::open()?;
    check_wlan(unsafe { wlan::WlanDisconnect(handle.0, &adapter_id, None) })
}

pub async fn networks() -> Result<Vec<Choice>> {
    if WiFiAdapter::RequestAccessAsync()?.await? != WiFiAccessStatus::Allowed {
        return Err(windows::Win32::Foundation::E_ACCESSDENIED.into());
    }
    let mut rows = Vec::new();
    for adapter in WiFiAdapter::FindAllAdaptersAsync()?.await? {
        adapter.ScanAsync()?.await?;
        let adapter_id = adapter.NetworkAdapter()?.NetworkAdapterId()?;
        let wlan = WlanHandle::open()?;
        let profiles = wlan.saved_profiles(&adapter_id)?;
        let active = wlan.current_ssid(&adapter_id);
        for net in adapter.NetworkReport()?.AvailableNetworks()? {
            let ssid = net.Ssid()?;
            if ssid.is_empty() {
                continue;
            }
            let secure = net.SecuritySettings()?.NetworkAuthenticationType()?
                != NetworkAuthenticationType::Open80211;
            let name = ssid.to_string();
            let profile = profiles
                .iter()
                .find(|profile| profile.ssid == name && profile.secure == secure);
            let selected = active.as_deref() == Some(name.as_str());
            let target = if let Some(profile) = profile {
                Target::SavedNetwork {
                    adapter_id,
                    profile: profile.profile.clone(),
                    ssid: name.clone(),
                }
            } else {
                Target::Network(adapter.clone(), net.clone(), secure)
            };
            let status = if selected {
                "Connected"
            } else if profile.is_some() {
                "Saved"
            } else if secure {
                "Secured"
            } else {
                "Open"
            };
            rows.push((
                net.SignalBars()?,
                Choice {
                    name,
                    selected,
                    status: status.into(),
                    target,
                },
            ));
        }
    }
    rows.sort_by_key(|(bars, r)| {
        std::cmp::Reverse((
            r.selected,
            matches!(r.target, Target::SavedNetwork { .. }),
            *bars,
        ))
    });
    let mut seen = std::collections::HashSet::new();
    Ok(rows
        .into_iter()
        .map(|(_, r)| r)
        .filter(|r| seen.insert(r.name.clone()))
        .collect())
}

pub async fn join(
    adapter: WiFiAdapter,
    network: WiFiAvailableNetwork,
    password: Option<String>,
) -> Result<WiFiConnectionStatus> {
    let mode = WiFiReconnectionKind::Automatic;
    let result = if let Some(password) = password {
        let credential = PasswordCredential::new()?;
        credential.SetPassword(&HSTRING::from(password))?;
        adapter
            .ConnectWithPasswordCredentialAsync(&network, mode, &credential)?
            .await?
    } else {
        adapter.ConnectAsync(&network, mode)?.await?
    };
    result.ConnectionStatus()
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "Enumerates active Windows audio endpoints and paired Bluetooth devices"]
    fn available_devices() {
        for input in [true, false] {
            let rows = super::audio(input).unwrap();
            println!(
                "input={input} endpoints={} defaults={}",
                rows.len(),
                rows.iter().filter(|r| r.selected).count()
            );
            assert!(rows.iter().all(|r| !r.name.is_empty()));
        }
        println!("Bluetooth count={}", super::bluetooth().unwrap().len());
    }
    #[test]
    #[ignore = "Checks for nearby Bluetooth devices without pairing"]
    fn nearby_devices() {
        let scan = super::nearby().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(4));
        let rows = &scan.found;
        println!("Nearby Bluetooth count={}", rows.len());
    }
    #[test]
    #[ignore = "Scans Wi-Fi networks with Windows location permission"]
    fn wifi_list() {
        let rows = futures_lite::future::block_on(super::networks()).unwrap();
        let current = super::connected_wifi();
        println!(
            "Wi-Fi count={}, active={:?}",
            rows.len(),
            current.iter().map(|(_, name)| name).collect::<Vec<_>>()
        );
        let selected: Vec<_> = rows
            .iter()
            .filter(|row| row.selected)
            .map(|row| &row.name)
            .collect();
        println!("Selected networks={selected:?}");
        assert!(current.iter().all(|(_, name)| selected.contains(&name)));
        let saved: Vec<_> = rows
            .iter()
            .filter(|row| matches!(row.target, super::Target::SavedNetwork { .. }))
            .map(|row| &row.name)
            .collect();
        println!("Saved networks in range={saved:?}");
        for row in &rows {
            if let super::Target::SavedNetwork {
                adapter_id,
                profile,
                ssid,
            } = &row.target
            {
                let wlan = super::WlanHandle::open().unwrap();
                let profiles = wlan.saved_profiles(adapter_id).unwrap();
                assert!(
                    profiles
                        .iter()
                        .any(|saved| saved.profile == *profile && saved.ssid == *ssid)
                );
            }
        }
    }
}
