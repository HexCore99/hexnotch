//! The WMI event provider covers Windows slider/Fn-key changes that drivers do
//! not forward through WM_POWERBROADCAST. No hardware polling or shell process.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::System::{
        Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoSetProxyBlanket, CoUninitialize, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Variant::VARIANT,
        Wmi::{
            IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
            WBEM_FLAG_RETURN_IMMEDIATELY, WbemLocator,
        },
    },
    core::{BSTR, PCWSTR, Result},
};

#[derive(Clone, Default)]
pub struct Control {
    pub(super) reading: Arc<Mutex<HashMap<String, u8>>>,
    pub(super) external: Arc<Mutex<HashMap<String, u8>>>,
    internal_path: Arc<Mutex<Option<String>>>,
    has_internal: Arc<std::sync::atomic::AtomicBool>,
    internal: Arc<Mutex<Option<u8>>>,
    wake: Option<crossbeam_channel::Sender<()>>,
}
impl Control {
    pub fn current(
        &self,
        monitor: &crate::windows::display::Monitor,
        single: bool,
    ) -> Option<(String, u8)> {
        self.read_level(&monitor.label(), monitor.identity(), single)
    }
    fn read_level(&self, label: &str, identity: &str, single: bool) -> Option<(String, u8)> {
        let display = label.trim_end_matches(" (Primary)");
        let internal = single
            || self
                .internal_path
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|path| identity.to_ascii_lowercase().contains(path));
        if let Some(level) = self.reading.lock().unwrap().get(display).copied() {
            return Some((display.to_owned(), level));
        }
        let level = super::BRIGHTNESS.load(std::sync::atomic::Ordering::Relaxed);
        (internal && level <= 100 && self.has_internal.load(std::sync::atomic::Ordering::Relaxed))
            .then(|| ("Brightness".into(), level))
    }
    pub fn set(&self, display: &str, percent: u8) {
        if display == "Brightness" {
            *self.internal.lock().unwrap() = Some(percent.min(100));
        } else {
            self.external
                .lock()
                .unwrap()
                .insert(display.to_owned(), percent.min(100));
            if let Some(wake) = &self.wake {
                let _ = wake.try_send(());
            }
        }
    }
}

fn set_internal(service: &IWbemServices, percent: u8) -> Result<()> {
    use windows::{Win32::System::Wmi::WBEM_GENERIC_FLAG_TYPE, core::w};
    let instances = unsafe {
        service.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT * FROM WmiMonitorBrightnessMethods WHERE Active = TRUE"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
    }?;
    let mut objects = [None];
    let mut count = 0;
    unsafe { instances.Next(1000, &mut objects, &mut count) }.ok()?;
    let Some(object) = &objects[0] else {
        return Ok(());
    };
    let mut path = VARIANT::default();
    unsafe { object.Get(w!("__PATH"), 0, &mut path, None, None) }?;
    let mut signature = None;
    let mut output = None;
    unsafe { object.GetMethod(w!("WmiSetBrightness"), 0, &mut signature, &mut output) }?;
    if let Some(signature) = signature {
        let input = unsafe { signature.SpawnInstance(0) }?;
        unsafe {
            input.Put(w!("Timeout"), 0, &VARIANT::from(BSTR::from("0")), 0)?;
            input.Put(w!("Brightness"), 0, &VARIANT::from(percent), 0)?;
            service.ExecMethod(
                &BSTR::try_from(&path)?,
                &BSTR::from("WmiSetBrightness"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &input,
                None,
                None,
            )?;
        }
    }
    Ok(())
}

fn value(object: &IWbemClassObject, name: &str) -> Option<u8> {
    let name: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    let mut value = VARIANT::default();
    unsafe { object.Get(PCWSTR(name.as_ptr()), 0, &mut value, None, None) }.ok()?;
    let value = u32::try_from(&value).ok()?;
    (value <= 100).then_some(value as u8)
}

fn connect() -> Result<IWbemServices> {
    connect_namespace(r"ROOT\WMI")
}
pub(crate) fn connect_namespace(namespace: &str) -> Result<IWbemServices> {
    let locator: IWbemLocator =
        unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER) }?;
    let empty = BSTR::new();
    let service = unsafe {
        locator.ConnectServer(
            &BSTR::from(namespace),
            &empty,
            &empty,
            &empty,
            0,
            &empty,
            None,
        )
    }?;
    unsafe {
        CoSetProxyBlanket(
            &service,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }?;
    Ok(service)
}
fn run(
    stop: crossbeam_channel::Receiver<()>,
    sender: async_channel::Sender<super::Status>,
    control: &Control,
) -> Result<()> {
    let service = connect()?;
    let language = BSTR::from("WQL");
    let flags = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;
    // Establish a baseline without displaying a startup popup.
    if let Ok(initial) = unsafe {
        service.ExecQuery(
            &language,
            &BSTR::from("SELECT CurrentBrightness, InstanceName FROM WmiMonitorBrightness WHERE Active = TRUE"),
            flags,
            None,
        )
    } {
        let mut objects = [None];
        let mut count = 0;
        if unsafe { initial.Next(1000, &mut objects, &mut count) }.is_ok()
            && let Some(level) = objects[0]
                .as_ref()
                .and_then(|o| value(o, "CurrentBrightness"))
        {
            control
                .has_internal
                .store(true, std::sync::atomic::Ordering::Relaxed);
            // Match the WMI instance to its display interface, independent of primary status.
            let mut instance = VARIANT::default();
            if let Some(object) = &objects[0]
                && unsafe {
                    object.Get(
                        windows::core::w!("InstanceName"),
                        0,
                        &mut instance,
                        None,
                        None,
                    )
                }
                .is_ok()
                && let Ok(text) = BSTR::try_from(&instance)
            {
                let path = text.to_string().replace('\\', "#").to_ascii_lowercase();
                *control.internal_path.lock().unwrap() = Some(
                    path.rsplit_once('_')
                        .map_or(path.as_str(), |(p, _)| p)
                        .to_owned(),
                );
            }
            let _ = super::BRIGHTNESS.compare_exchange(
                255,
                level,
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
            );
        }
    }
    let events = unsafe {
        service.ExecNotificationQuery(
            &language,
            &BSTR::from("SELECT * FROM WmiMonitorBrightnessEvent WHERE Active = TRUE"),
            flags,
            None,
        )
    }?;
    while matches!(stop.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
        let requested = control.internal.lock().unwrap().take();
        if let Some(level) = requested
            && let Err(error) = set_internal(&service, level)
        {
            crate::diagnostic_error!("Could not set display brightness: {error}");
        }
        let mut objects = [None];
        let mut count = 0;
        // This waits on the event subscription; the timeout only permits shutdown.
        unsafe { events.Next(500, &mut objects, &mut count) }.ok()?;
        if let Some(level) = objects[0].as_ref().and_then(|o| value(o, "Brightness")) {
            control
                .has_internal
                .store(true, std::sync::atomic::Ordering::Relaxed);
            super::BRIGHTNESS.store(level, std::sync::atomic::Ordering::Relaxed);
            let _ = sender.try_send(super::Status::Brightness(level));
        }
    }
    Ok(())
}

pub(super) fn start() -> (
    crossbeam_channel::Sender<()>,
    async_channel::Receiver<super::Status>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    Control,
) {
    let (shutdown, stop) = crossbeam_channel::bounded(0);
    let (sender, events) = async_channel::bounded(16);
    let enabled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let external_enabled = enabled.clone();
    let external_events = sender.clone();
    let external_stop = stop.clone();
    let (wake, wake_rx) = crossbeam_channel::bounded(1);
    let control = Control {
        wake: Some(wake),
        ..Control::default()
    };
    let external_control = control.clone();
    let internal_control = control.clone();
    let _ = std::thread::Builder::new()
        .name("notch-monitor-brightness".into())
        .spawn(move || {
            super::ddc::run(
                external_stop,
                external_events,
                external_enabled,
                external_control,
                wake_rx,
            )
        });
    let _ = std::thread::Builder::new()
        .name("notch-brightness".into())
        .spawn(move || {
            if let Err(error) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
                crate::diagnostic_error!("Could not initialize brightness events: {error}");
                return;
            }
            if let Err(error) = run(stop, sender, &internal_control) {
                crate::diagnostic_error!("Windows brightness events unavailable: {error}");
            }
            unsafe { CoUninitialize() };
        });
    (shutdown, events, enabled, control)
}

#[cfg(test)]
mod tests {
    #[test]
    fn selected_display_uses_only_its_own_reading() {
        let control = super::Control::default();
        control
            .reading
            .lock()
            .unwrap()
            .insert("Display 1".into(), 70);
        assert_eq!(
            control.read_level("Display 2 (Primary)", "test", false),
            None
        );
        control
            .reading
            .lock()
            .unwrap()
            .insert("Display 2".into(), 78);
        assert_eq!(
            control.read_level("Display 2 (Primary)", "test", false),
            Some(("Display 2".into(), 78))
        );
    }
    #[test]
    fn drag_requests_keep_latest_value_for_each_display() {
        let control = super::Control::default();
        control.set("Display 1", 30);
        control.set("Display 2", 70);
        control.set("Display 1", 42);
        control.set("Brightness", 150);
        let pending = control.external.lock().unwrap();
        assert_eq!(pending.len(), 2);
        assert_eq!(pending["Display 1"], 42);
        assert_eq!(pending["Display 2"], 70);
        assert_eq!(*control.internal.lock().unwrap(), Some(100));
    }
    use super::{
        BSTR, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, VARIANT, connect, run, value,
    };
    #[test]
    #[ignore = "Reads the native WMI provider and constructs an in-memory brightness event"]
    fn native_brightness_event_decode_and_shutdown() {
        use windows::{Win32::System::Wmi::WBEM_GENERIC_FLAG_TYPE, core::w};
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .unwrap();
        {
            let service = connect().unwrap();
            let mut class = None;
            unsafe {
                service.GetObject(
                    &BSTR::from("WmiMonitorBrightnessEvent"),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    Some(&mut class),
                    None,
                )
            }
            .unwrap();
            let event = unsafe { class.unwrap().SpawnInstance(0) }.unwrap();
            unsafe { event.Put(w!("Brightness"), 0, &VARIANT::from(72_u8), 0) }.unwrap();
            assert_eq!(value(&event, "Brightness"), Some(72));
            unsafe { event.Put(w!("Brightness"), 0, &VARIANT::from(150_u8), 0) }.unwrap();
            assert_eq!(value(&event, "Brightness"), None);
            let (shutdown, stop) = crossbeam_channel::bounded(0);
            drop(shutdown);
            let (send, _) = async_channel::bounded(4);
            match run(stop, send, &super::Control::default()) {
                Ok(()) => eprintln!("Native WMI brightness subscription initialized and shut down"),
                Err(error) => {
                    eprintln!("This monitor/driver has no WMI brightness event provider: {error}")
                }
            }
        }
        unsafe { CoUninitialize() };
    }
}
