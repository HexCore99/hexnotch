//! Session objects stay on one MTA worker; GPUI receives owned snapshots only.
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::{CloseHandle, S_OK},
        Media::Audio::*,
        System::{
            Com::{StructuredStorage::PropVariantToStringAlloc, *},
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
    },
    core::{Interface, PWSTR, Result},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    device: String,
    instance: String,
    application: Arc<str>,
}

impl Key {
    pub fn row_id(&self) -> Arc<str> {
        self.application.clone()
    }

    fn group(&self) -> Self {
        Self {
            device: String::new(),
            instance: String::new(),
            application: self.application.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub key: Key,
    pub name: String,
    pub output: String,
    pub percent: u8,
    pub muted: bool,
    pub mixed_volume: bool,
    pub mixed_mute: bool,
}

#[derive(Clone, Copy)]
pub enum Change {
    Level(u8),
    Mute(bool),
}

#[derive(Default, PartialEq, Eq)]
pub struct Snapshot {
    pub apps: Vec<App>,
    pub error: Option<&'static str>,
}

pub struct Worker {
    pub commands: mpsc::Sender<(Key, Change)>,
    pub updates: async_channel::Receiver<Snapshot>,
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

// All returned Core Audio strings are allocated with CoTaskMemAlloc.
unsafe fn take_string(ptr: PWSTR) -> Result<String> {
    let value = unsafe { ptr.to_string() };
    unsafe { CoTaskMemFree(Some(ptr.0.cast())) };
    Ok(value?)
}

fn process_info(pid: u32) -> (String, String) {
    let path = (|| unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 32768];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        Some(String::from_utf16_lossy(&buffer[..len as usize]))
    })();
    match path {
        Some(path) => (
            Path::new(&path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("App {pid}")),
            path.to_lowercase(),
        ),
        None => (format!("App {pid}"), format!("pid:{pid}")),
    }
}

// Group by executable identity rather than the label, which different apps can share.
fn group_apps<'a>(sessions: impl IntoIterator<Item = &'a App>) -> Vec<App> {
    let mut groups: HashMap<Key, Vec<&App>> = HashMap::new();
    for app in sessions {
        groups.entry(app.key.group()).or_default().push(app);
    }
    let mut apps: Vec<_> = groups
        .into_iter()
        .map(|(key, rows)| {
            let first = rows[0];
            let mut outputs: Vec<_> = rows.iter().map(|a| (&a.key.device, &a.output)).collect();
            outputs.sort();
            outputs.dedup_by(|a, b| a.0 == b.0);
            let mixed_volume = rows.iter().any(|a| a.percent != first.percent);
            let mixed_mute = rows.iter().any(|a| a.muted != first.muted);
            let mut output = if outputs.len() == 1 {
                first.output.clone()
            } else {
                format!("{} outputs", outputs.len())
            };
            if rows.len() > 1 {
                output.push_str(&format!(" · {} sessions", rows.len()));
            }
            if mixed_volume || mixed_mute {
                output.push_str(" · Mixed levels");
            }
            App {
                key,
                name: first.name.clone(),
                output,
                percent: rows.iter().map(|a| a.percent).max().unwrap_or(0),
                muted: rows.iter().all(|a| a.muted),
                mixed_volume,
                mixed_mute,
            }
        })
        .collect();
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.key.application.cmp(&b.key.application))
    });
    apps
}

fn enumerate() -> Result<Vec<(App, ISimpleAudioVolume)>> {
    unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut apps = Vec::new();
        for i in 0..list.GetCount()? {
            let device = list.Item(i)?;
            let id = take_string(device.GetId()?)?;
            let output = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|s| s.GetValue(&PKEY_Device_FriendlyName))
                .and_then(|v| PropVariantToStringAlloc(&v))
                .and_then(|p| take_string(p))
                .unwrap_or_else(|_| format!("Output {}", i + 1));
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_INPROC_SERVER, None)
            else {
                continue;
            };
            let Ok(sessions) = manager.GetSessionEnumerator() else {
                continue;
            };
            for j in 0..sessions.GetCount()? {
                let row = (|| -> Result<_> {
                    let session: IAudioSessionControl2 = sessions.GetSession(j)?.cast()?;
                    if session.GetState()? == AudioSessionStateExpired {
                        return Ok(None);
                    }
                    let volume: ISimpleAudioVolume = session.cast()?;
                    let instance = take_string(session.GetSessionInstanceIdentifier()?)?;
                    let (fallback_name, mut application) =
                        process_info(session.GetProcessId().unwrap_or(0));
                    if application == "pid:0" {
                        application = format!("session:{instance}");
                    }
                    let name = if session.IsSystemSoundsSession() == S_OK {
                        application = "system-sounds".into();
                        "System sounds".into()
                    } else {
                        // Display names may be indirect resource strings; use the exe as fallback.
                        session
                            .GetDisplayName()
                            .and_then(|p| take_string(p))
                            .ok()
                            .filter(|n| !n.trim().is_empty() && !n.starts_with('@'))
                            .unwrap_or(fallback_name)
                    };
                    Ok(Some((
                        App {
                            key: Key {
                                device: id.clone(),
                                instance,
                                application: application.into(),
                            },
                            name,
                            output: output.clone(),
                            percent: (volume.GetMasterVolume()?.clamp(0., 1.) * 100.).round() as u8,
                            muted: volume.GetMute()?.as_bool(),
                            mixed_volume: false,
                            mixed_mute: false,
                        },
                        volume,
                    )))
                })();
                if let Ok(Some(row)) = row {
                    apps.push(row);
                }
            }
        }
        apps.sort_by(|a, b| {
            a.0.name
                .to_lowercase()
                .cmp(&b.0.name.to_lowercase())
                .then(a.0.output.cmp(&b.0.output))
                .then(a.0.key.instance.cmp(&b.0.key.instance))
        });
        Ok(apps)
    }
}

// Bound how long a drag can hold on to an old device/session list. Allow
// the optimistic slider value to settle before reading it back from Windows.
const REFRESH: Duration = Duration::from_secs(1);
pub const SETTLE: Duration = Duration::from_millis(300);

pub fn start() -> std::io::Result<Worker> {
    let (commands, receiver) = mpsc::channel::<(Key, Change)>();
    let (sender, updates) = async_channel::bounded(1);
    let stale = updates.clone();
    std::thread::Builder::new()
        .name("app-volume".into())
        .spawn(move || {
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.is_err() {
                let _ = sender.try_send(Snapshot {
                    apps: vec![],
                    error: Some("Could not access Windows audio."),
                });
                return;
            }
            let _apartment = Apartment;
            let mut error = None;
            let mut pending = HashMap::new();
            loop {
                let sessions = enumerate();
                let snapshot = Snapshot {
                    apps: sessions
                        .as_ref()
                        .map(|s| group_apps(s.iter().map(|(a, _)| a)))
                        .unwrap_or_default(),
                    error: if sessions.is_err() {
                        Some("Could not load audio apps. Check your output devices.")
                    } else {
                        error
                    },
                };
                // Keep the newest snapshot if the UI is temporarily busy.
                if sender.is_full() {
                    let _ = stale.try_recv();
                }
                if sender.try_send(snapshot).is_err() && sender.is_closed() {
                    break;
                }
                // Keep the COM interfaces on this worker. A drag may produce
                // many batches before the next useful UI snapshot.
                let refresh = Instant::now() + REFRESH;
                let mut deadline = refresh;
                while let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                    let first = match receiver.recv_timeout(wait) {
                        Ok(change) => change,
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    };
                    std::thread::sleep(Duration::from_millis(20));
                    for (key, change) in std::iter::once(first).chain(receiver.try_iter()) {
                        // Mute and level are independent even in the same batch.
                        pending.insert((key, matches!(change, Change::Mute(_))), change);
                    }
                    let Ok(sessions) = &sessions else {
                        pending.clear();
                        break;
                    };
                    error = None;
                    for ((key, _), change) in pending.drain() {
                        let mut matched = false;
                        let mut ok = true;
                        for (_, volume) in sessions
                            .iter()
                            .filter(|(app, _)| app.key.application == key.application)
                        {
                            matched = true;
                            ok &= unsafe {
                                match change {
                                    Change::Level(level) => volume.SetMasterVolume(
                                        f32::from(level.min(100)) / 100.,
                                        std::ptr::null(),
                                    ),
                                    Change::Mute(muted) => volume.SetMute(muted, std::ptr::null()),
                                }
                                .is_ok()
                            };
                        }
                        if !matched || !ok {
                            error = Some(
                                "Could not change app volume. The audio session may have closed.",
                            );
                        }
                    }
                    deadline = refresh.min(Instant::now() + SETTLE);
                }
            }
        })?;
    Ok(Worker { commands, updates })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_outputs_and_sessions_collapse_by_app_identity() {
        let row = |application: &str, device: &str, instance: &str, percent, muted| App {
            key: Key {
                application: application.into(),
                device: device.into(),
                instance: instance.into(),
            },
            name: "cod".into(),
            output: device.into(),
            percent,
            muted,
            mixed_volume: false,
            mixed_mute: false,
        };
        let rows = [
            row("c:/cod.exe", "FxSound", "a", 77, false),
            row("c:/cod.exe", "Realtek", "b", 77, true),
            row("c:/cod.exe", "3D SoundFx", "c", 100, false),
            row("c:/cod.exe", "FxSound", "d", 50, false),
            row("d:/cod.exe", "Realtek", "e", 25, true),
        ];
        let apps = group_apps(&rows);
        assert_eq!(
            apps.len(),
            2,
            "same labels must not merge unrelated executables"
        );
        let app = apps
            .iter()
            .find(|a| a.key.application.as_ref() == "c:/cod.exe")
            .unwrap();
        assert_eq!(app.output, "3 outputs · 4 sessions · Mixed levels");
        assert_eq!(app.percent, 100);
        assert!(Arc::ptr_eq(&app.key.row_id(), &rows[0].key.row_id()));
        assert!(!app.muted);
        assert!(app.mixed_volume && app.mixed_mute);
        assert_eq!(
            group_apps(rows.iter().rev()),
            apps,
            "enumeration order must not affect rows"
        );
    }

    #[test]
    #[ignore = "accesses live Windows audio sessions; writes their existing values back unchanged"]
    fn live_sessions_and_worker_shutdown() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let _apartment = Apartment;
        let sessions = enumerate().unwrap();
        eprintln!("Found {} audio sessions", sessions.len());
        for (app, volume) in &sessions {
            assert!(!app.name.is_empty() && !app.output.is_empty());
            unsafe {
                let level = volume.GetMasterVolume().unwrap();
                let muted = volume.GetMute().unwrap().as_bool();
                volume.SetMasterVolume(level, std::ptr::null()).unwrap();
                volume.SetMute(muted, std::ptr::null()).unwrap();
                assert!((volume.GetMasterVolume().unwrap() - level).abs() < 0.001);
                assert_eq!(volume.GetMute().unwrap().as_bool(), muted);
            }
        }
        let Worker { commands, updates } = start().unwrap();
        let snapshot = updates.recv_blocking().unwrap();
        assert!(snapshot.error.is_none(), "{:?}", snapshot.error);
        drop(commands);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !updates.is_closed() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(updates.is_closed(), "mixer worker did not shut down");
    }

    #[test]
    #[ignore = "creates a silent, isolated Windows audio session on the default output"]
    fn isolated_session_changes_through_worker() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let _apartment = Apartment;
        // No stream is started and no samples are rendered. Only this private session changes.
        let create_session = || unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).unwrap();
            let device = devices
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .unwrap();
            let client: IAudioClient = device.Activate(CLSCTX_INPROC_SERVER, None).unwrap();
            let format = client.GetMixFormat().unwrap();
            let guid = CoCreateGuid().unwrap();
            let result = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_NOPERSIST,
                1_000_000,
                0,
                format,
                Some(&guid),
            );
            CoTaskMemFree(Some(format.cast()));
            result.unwrap();
            let control: IAudioSessionControl = client.GetService().unwrap();
            let control: IAudioSessionControl2 = control.cast().unwrap();
            let instance = take_string(control.GetSessionInstanceIdentifier().unwrap()).unwrap();
            (client, instance)
        };
        let (client, instance) = create_session();
        let (second_client, _) = create_session();
        let key = enumerate()
            .unwrap()
            .iter()
            .find(|(a, _)| a.key.instance == instance)
            .unwrap()
            .0
            .key
            .group();
        let Worker { commands, updates } = start().unwrap();
        let snapshot = updates.recv_blocking().unwrap();
        let app = snapshot
            .apps
            .iter()
            .find(|a| a.key == key)
            .expect("isolated session missing");
        let key = app.key.clone();
        // Include rapid, coalesced writes; a mute operation must not erase the final level.
        for level in [10, 80, 37] {
            commands.send((key.clone(), Change::Level(level))).unwrap();
        }
        commands.send((key.clone(), Change::Mute(true))).unwrap();
        let snapshot = updates.recv_blocking().unwrap();
        let app = snapshot.apps.iter().find(|a| a.key == key).unwrap();
        assert_eq!(app.percent, 37);
        assert!(app.muted);
        for (_, volume) in enumerate()
            .unwrap()
            .iter()
            .filter(|(a, _)| a.key.group() == key)
        {
            unsafe {
                assert!((volume.GetMasterVolume().unwrap() - 0.37).abs() < 0.001);
                assert!(volume.GetMute().unwrap().as_bool());
            }
        }
        commands.send((key.clone(), Change::Mute(false))).unwrap();
        let snapshot = updates.recv_blocking().unwrap();
        let app = snapshot.apps.iter().find(|a| a.key == key).unwrap();
        assert!(!app.muted);
        assert_eq!(app.percent, 37);
        drop(commands);
        drop(client);
        drop(second_client);
    }
}
