use super::sys;
use crate::windows::{popups::brightness::connect_namespace, task_manager::calc};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use std::time::Duration;
use windows::Win32::Foundation::LUID;
use windows::{
    Win32::System::{
        Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
        Variant::VARIANT,
        Wmi::*,
    },
    core::{BSTR, w},
};

pub(super) struct Worker {
    pub mask: u16,
    pub rx: Receiver<[Option<f64>; 8]>,
    _stop: Sender<()>,
}
impl Worker {
    pub fn start(mask: u16) -> Self {
        let (tx, rx) = bounded(1);
        let (stop, exit) = bounded::<()>(0);
        std::thread::spawn(move || {
            let com =
                mask & 0xf00 != 0 && unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let mut hardware = None;
            let mut pdh = None;
            let mut nvml = None;
            let mut prev = sys::system_times();
            let nvidia = if mask & 0xa00 != 0 {
                sys::nvidia_luid()
            } else {
                None
            };
            let mut adapters = Vec::new();
            let mut tick = 0;
            loop {
                if tick % 30 == 0 {
                    if mask & 0x200 != 0 {
                        adapters = adapter_ids();
                    }
                    if com && hardware.is_none() {
                        hardware = connect_namespace(r"ROOT\LibreHardwareMonitor")
                            .or_else(|_| connect_namespace(r"ROOT\OpenHardwareMonitor"))
                            .ok()
                    }
                    if mask & 0xaa0 != 0 && pdh.is_none() {
                        pdh = sys::Pdh::new(true)
                    }
                }
                let mut values = [None; 8];
                let now = sys::system_times();
                values[0] = prev.zip(now).map(|(a, b)| sys::system_cpu(a, b) as f64);
                prev = now;
                let (used, total) = sys::memory();
                values[2] = (total > 0).then_some(used as f64 / 1073741824.);
                if let Some(query) = &pdh {
                    query.collect();
                    let instances = query.gpu_instances();
                    values[1] = calc::gpu_percent(&instances).map(f64::from);
                    values[3] = query.vram_bytes().map(|b| b / 1073741824.);
                    values[5] = adapters
                        .iter()
                        .filter(|id| calc::luid_busy(&instances, id.LowPart))
                        .find_map(|&id| gpu_temperature(id));
                    if nvidia.is_some_and(|id| calc::luid_busy(&instances, id)) {
                        let driver = nvml.get_or_insert_with(sys::Nvml::load);
                        if let Some(driver) = driver {
                            values[5] = values[5].or_else(|| driver.temperature().map(f64::from));
                            values[7] = driver.watts();
                        }
                    }
                }
                if let Some(service) = &hardware
                    && read_sensors(service, &mut values).is_err()
                {
                    hardware = None
                }
                let _ = tx.try_send(values);
                tick += 1;
                if !matches!(
                    exit.recv_timeout(Duration::from_secs(1)),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
            drop(hardware);
            if com {
                unsafe { CoUninitialize() }
            }
        });
        Self {
            mask,
            rx,
            _stop: stop,
        }
    }
}

fn adapter_ids() -> Vec<LUID> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
    };
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return vec![];
    };
    (0..16)
        .map_while(|i| unsafe { factory.EnumAdapters1(i).ok() })
        .filter_map(|a| {
            let d = unsafe { a.GetDesc1() }.ok()?;
            (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0).then_some(d.AdapterLuid)
        })
        .collect()
}
fn gpu_temperature(id: LUID) -> Option<f64> {
    use windows::Wdk::Graphics::Direct3D::*;
    let mut adapter = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: id,
        ..Default::default()
    };
    unsafe { D3DKMTOpenAdapterFromLuid(&mut adapter) }
        .ok()
        .ok()?;
    let mut data = D3DKMT_ADAPTER_PERFDATA::default();
    let mut query = D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter.hAdapter,
        Type: KMTQAITYPE_ADAPTERPERFDATA,
        pPrivateDriverData: std::ptr::from_mut(&mut data).cast(),
        PrivateDriverDataSize: size_of_val(&data) as u32,
    };
    let status = unsafe { D3DKMTQueryAdapterInfo(&mut query) };
    unsafe {
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: adapter.hAdapter,
        });
    }
    status.ok().ok()?;
    // WDDM reports tenths of a degree. Power here is a percentage, not watts.
    (1..=1500)
        .contains(&data.Temperature)
        .then_some(data.Temperature as f64 / 10.)
}

fn read_sensors(
    service: &IWbemServices,
    values: &mut [Option<f64>; 8],
) -> windows::core::Result<()> {
    const QUERY: &str = "SELECT Name,Value,SensorType FROM Sensor WHERE SensorType='Temperature' OR SensorType='Power'";
    let sensors = unsafe {
        service.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(QUERY),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
    }?;
    let mut fallback = [None; 4];
    loop {
        let mut objects = [None];
        let mut count = 0;
        unsafe { sensors.Next(200, &mut objects, &mut count) }.ok()?;
        let Some(obj) = &objects[0] else { break };
        let mut name = VARIANT::default();
        let mut kind = VARIANT::default();
        let mut value = VARIANT::default();
        unsafe {
            obj.Get(w!("Name"), 0, &mut name, None, None)?;
            obj.Get(w!("SensorType"), 0, &mut kind, None, None)?;
            obj.Get(w!("Value"), 0, &mut value, None, None)?;
        }
        let name = BSTR::try_from(&name)?.to_string();
        let power = BSTR::try_from(&kind)? == "Power";
        let Some((index, primary)) = sensor_slot(&name, power) else {
            continue;
        };
        if let Ok(v) = f64::try_from(&value)
            && v.is_finite()
            && v >= 0.
        {
            if primary {
                values[4 + index].get_or_insert(v);
            } else {
                fallback[index] = Some(fallback[index].map_or(v, |prev: f64| prev.max(v)));
            }
        }
    }
    for (slot, sample) in values[4..].iter_mut().zip(fallback) {
        *slot = slot.or(sample)
    }
    Ok(())
}

// Keep package readings ahead of individual cores regardless of WMI row order.
fn sensor_slot(name: &str, power: bool) -> Option<(usize, bool)> {
    match (power, name) {
        (false, "CPU Package" | "Core (Tctl/Tdie)" | "CPU (Tctl/Tdie)" | "CPU Tctl/Tdie") => {
            Some((0, true))
        }
        (false, n) if n.starts_with("CPU Core #") || n.starts_with("Core #") => Some((0, false)),
        (false, "GPU Core" | "GPU Temperature" | "GPU Package") => Some((1, true)),
        (true, "CPU Package" | "CPU Package Power" | "Package") => Some((2, true)),
        (true, "GPU Total Board Power" | "GPU Board Power" | "GPU Package" | "GPU Power") => {
            Some((3, true))
        }
        (true, "GPU Core" | "GPU ASIC Power") => Some((3, false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::sensor_slot;
    #[test]
    fn package_temperature_and_power_are_distinct() {
        assert_eq!(sensor_slot("CPU Package", true), Some((2, true)));
        assert_eq!(sensor_slot("CPU Package", false), Some((0, true)));
        assert_eq!(sensor_slot("Core (Tctl/Tdie)", false), Some((0, true)));
        assert_eq!(sensor_slot("CPU Core #1", false), Some((0, false)));
        assert_eq!(sensor_slot("GPU Core", false), Some((1, true)));
        assert_eq!(sensor_slot("GPU Board Power", true), Some((3, true)));
        assert_eq!(sensor_slot("GPU Memory", true), None);
    }
}
