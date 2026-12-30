use super::sys;
use crate::windows::{popups::brightness::connect_namespace, task_manager::calc};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};
mod core_temp;
mod cpu;
use crate::windows::gpu::Gpu;
use windows::{
    Win32::System::{
        Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
        Variant::VARIANT,
        Wmi::*,
    },
    core::{BSTR, w},
};

type Sample = [Option<f64>; 8];

const CPU_USAGE: u16 = 1 << 4;
const GPU_USAGE: u16 = 1 << 5;
const RAM: u16 = 1 << 6;
const VRAM: u16 = 1 << 7;
const CPU_TEMP: u16 = 1 << 8;
const GPU_TEMP: u16 = 1 << 9;
const CPU_POWER: u16 = 1 << 10;
const GPU_POWER: u16 = 1 << 11;
const GPU_ENGINES: u16 = GPU_USAGE | GPU_TEMP | GPU_POWER;
const GPU_METRICS: u16 = GPU_ENGINES | VRAM;

pub(super) struct Worker {
    pub mask: u16,
    pub rx: Receiver<Sample>,
    _stop: Sender<()>,
}

impl Worker {
    pub fn start(mask: u16) -> Self {
        let (tx, rx) = bounded(1);
        let (stop, exit) = bounded::<()>(0);
        std::thread::spawn(move || {
            if !matches!(exit.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
                return;
            }
            let publish = |values| {
                let _ = tx.try_send(values);
                matches!(
                    exit.recv_timeout(Duration::from_secs(1)),
                    Err(RecvTimeoutError::Timeout)
                )
            };
            if mask & GPU_METRICS == 0 {
                sample_loop(mask, publish);
            } else if let Err(error) = bridge(mask, &exit, publish) {
                crate::diagnostic_error!("Meter sensor worker failed: {error}");
                // Keep the inexpensive readings available if process creation is blocked.
                let local = mask & !GPU_METRICS;
                if local != 0 {
                    sample_loop(local, publish);
                }
            }
        });
        Self {
            mask,
            rx,
            _stop: stop,
        }
    }
}

// GPU counters and vendor DLLs can keep substantial private memory even after
// closing their handles. Give them the lifetime of a visible meter. All pipe
// I/O and process teardown happen on the sampling thread, never in GPUI.
fn bridge(mask: u16, exit: &Receiver<()>, publish: impl Fn(Sample) -> bool) -> io::Result<()> {
    // A settings change may arrive while the previous driver query is still
    // finishing. Only start the latest selection once that helper has exited.
    static SESSION: Mutex<()> = Mutex::new(());
    let _guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if !matches!(exit.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
        return Ok(());
    }
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--meter-sensors")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| -> io::Result<()> {
        let input = child.stdin.as_mut().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        loop {
            input.write_all(&mask.to_le_bytes())?;
            line.clear();
            output.read_line(&mut line)?;
            if !publish(serde_json::from_str(&line)?) {
                return Ok(());
            }
        }
    })();
    drop(child.stdin.take());
    if result.is_err() {
        let _ = child.kill();
    }
    child.wait()?;
    result
}

// One sample per request. EOF also releases the driver if HexNotch exits.
pub fn run_sensor_worker() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut request = [0; 2];
    input.read_exact(&mut request)?;
    let mask = u16::from_le_bytes(request);
    if mask & GPU_METRICS == 0 || mask & !0xff0 != 0 {
        return Ok(());
    }
    sample_loop(mask, |values| {
        serde_json::to_writer(&mut output, &values).is_ok()
            && output.write_all(b"\n").is_ok()
            && output.flush().is_ok()
            && input.read_exact(&mut request).is_ok()
            && u16::from_le_bytes(request) == mask
    });
    Ok(())
}

fn sample_loop(mask: u16, mut publish: impl FnMut(Sample) -> bool) {
    let com = mask & 0xf00 != 0 && unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut hardware = None;
    let mut pdh = None;
    let mut gpu = Gpu::default();
    let mut cpu = None;
    let mut prev = (mask & CPU_USAGE != 0).then(sys::system_times).flatten();
    let mut tick = 0;
    loop {
        let retry = tick % 30 == 0;
        if retry {
            if mask & (CPU_TEMP | CPU_POWER) != 0 && cpu.is_none() {
                cpu = cpu::Cpu::open();
            }
            if mask & GPU_METRICS != 0 && pdh.is_none() {
                pdh = sys::Pdh::for_meter(mask & GPU_ENGINES != 0, mask & VRAM != 0);
            }
        }
        let mut values = [None; 8];
        if mask & CPU_USAGE != 0 {
            let now = sys::system_times();
            values[0] = prev.zip(now).map(|(a, b)| sys::system_cpu(a, b) as f64);
            prev = now;
        }
        if mask & RAM != 0 {
            let (used, total) = sys::memory();
            values[2] = (total > 0).then_some(used as f64 / 1073741824.);
        }
        let mut instances = Vec::new();
        if let Some(query) = &mut pdh {
            query.collect();
            if mask & GPU_ENGINES != 0 {
                instances = query.gpu_instances();
                if mask & GPU_USAGE != 0 {
                    values[1] = calc::gpu_percent(&instances).map(f64::from);
                }
            }
            if mask & VRAM != 0 {
                values[3] = query.vram_bytes().map(|b| b / 1073741824.);
            }
        }
        if mask & (GPU_TEMP | GPU_POWER) != 0 {
            (values[5], values[7]) =
                gpu.sample(&instances, mask & GPU_TEMP != 0, mask & GPU_POWER != 0);
        }
        if let Some(cpu) = &mut cpu {
            if mask & CPU_TEMP != 0 {
                values[4] = cpu.temperature();
            }
            if mask & CPU_POWER != 0 {
                values[6] = cpu.watts();
            }
        }
        let missing = (4..8).any(|i| mask & (1 << (4 + i)) != 0 && values[i].is_none());
        if missing && com {
            if retry && hardware.is_none() {
                hardware = connect_namespace(r"ROOT\LibreHardwareMonitor")
                    .or_else(|_| connect_namespace(r"ROOT\OpenHardwareMonitor"))
                    .ok();
            }
            if let Some(service) = &hardware
                && read_sensors(service, &mut values).is_err()
            {
                hardware = None;
            }
        }
        if ((mask & CPU_TEMP != 0 && values[4].is_none())
            || (mask & CPU_POWER != 0 && values[6].is_none()))
            && let Some((temp, power)) = core_temp::sample()
        {
            values[4] = values[4].or(temp);
            values[6] = values[6].or(power);
        }
        // WMI and Core Temp can return more readings than were requested.
        for (index, value) in values.iter_mut().enumerate().skip(4) {
            if mask & (1 << (4 + index)) == 0 {
                *value = None;
            }
        }
        if !publish(values) {
            break;
        }
        tick += 1;
    }
    drop(gpu);
    drop(hardware);
    if com {
        unsafe { CoUninitialize() }
    }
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
            && v > 0.
            && v <= if power { 2000. } else { 150. }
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
        (
            false,
            "CPU Package" | "Core (Tctl/Tdie)" | "CPU (Tctl/Tdie)" | "CPU Tctl/Tdie"
            | "Core (Tdie)" | "CPU Die (average)",
        ) => Some((0, true)),
        (false, n) if n.starts_with("CPU Core #") || n.starts_with("Core #") => Some((0, false)),
        (false, "GPU Core" | "GPU Temperature" | "GPU Package") => Some((1, true)),
        (true, "CPU Package" | "CPU Package Power" | "Package") => Some((2, true)),
        (
            true,
            "GPU Total Board Power"
            | "GPU Board Power"
            | "GPU Package Power"
            | "GPU Total"
            | "GPU Package"
            | "GPU Power",
        ) => Some((3, true)),
        (true, "GPU Core" | "GPU ASIC Power") => Some((3, false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::sensor_slot;

    #[test]
    fn ram_only_stays_local_and_stops_on_drop() {
        use crossbeam_channel::RecvTimeoutError;
        use std::time::Duration;

        let worker = super::Worker::start(super::RAM);
        let rx = worker.rx.clone();
        let mut values = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(values[2].take().is_some());
        assert_eq!(values, [None; 8]);
        drop(worker);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)),
            Err(RecvTimeoutError::Disconnected)
        );
    }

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
