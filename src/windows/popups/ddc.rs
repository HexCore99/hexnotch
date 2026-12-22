//! Read external-monitor brightness (Twinkle Tray, Monitorian, monitor buttons).
//! DDC/CI reads can block in the display driver, so keep them off the UI thread.
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Devices::Display::{
        DestroyPhysicalMonitor, GetMonitorBrightness, GetMonitorCapabilities,
        GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
        MC_CAPS_BRIGHTNESS, PHYSICAL_MONITOR, SetMonitorBrightness,
    },
    Foundation::{LPARAM, RECT},
    Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
};
use windows::core::BOOL;

struct Monitor {
    name: String,
    physical: PHYSICAL_MONITOR,
    last: Option<u8>,
    failures: u8,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = unsafe { DestroyPhysicalMonitor(self.physical.hPhysicalMonitor) };
    }
}
fn percent(min: u32, value: u32, max: u32) -> Option<u8> {
    if max <= min || value < min || value > max {
        return None;
    }
    Some(((u64::from(value - min) * 100 + u64::from(max - min) / 2) / u64::from(max - min)) as u8)
}
impl Monitor {
    fn set_brightness(&self, level: u8) -> bool {
        let (mut min, mut value, mut max) = (0, 0, 0);
        if unsafe {
            GetMonitorBrightness(
                self.physical.hPhysicalMonitor,
                &mut min,
                &mut value,
                &mut max,
            )
        } == 0
            || max <= min
        {
            return false;
        }
        let value = min + ((u64::from(max - min) * u64::from(level.min(100)) + 50) / 100) as u32;
        (unsafe { SetMonitorBrightness(self.physical.hPhysicalMonitor, value) }) != 0
    }
    fn brightness(&self) -> Option<u8> {
        let (mut min, mut value, mut max) = (0, 0, 0);
        (unsafe {
            GetMonitorBrightness(
                self.physical.hPhysicalMonitor,
                &mut min,
                &mut value,
                &mut max,
            )
        } != 0)
            .then(|| percent(min, value, max))
            .flatten()
    }
}
fn displays() -> Vec<HMONITOR> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) }.push(monitor);
        true.into()
    }
    let mut monitors = Vec::new();
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(std::ptr::from_mut(&mut monitors) as isize),
        )
    };
    monitors
}
fn discover(displays: &[HMONITOR]) -> (Vec<Monitor>, bool) {
    let mut monitors = Vec::new();
    let mut retry = false;
    for (index, &display) in displays.iter().enumerate() {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let name = if unsafe { GetMonitorInfoW(display, (&raw mut info).cast()) }.as_bool() {
            let device = String::from_utf16_lossy(&info.szDevice);
            let suffix = device
                .trim_end_matches('\0')
                .rsplit('\\')
                .next()
                .unwrap_or("");
            suffix
                .strip_prefix("DISPLAY")
                .map(|number| format!("Display {number}"))
        } else {
            None
        }
        .unwrap_or_else(|| format!("Display {}", index + 1));
        let mut count = 0;
        if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(display, &mut count) }.is_err()
            || count > 32
        {
            retry = true;
            continue;
        }
        let mut physical = vec![PHYSICAL_MONITOR::default(); count as usize];
        if unsafe { GetPhysicalMonitorsFromHMONITOR(display, &mut physical) }.is_err() {
            retry = true;
            continue;
        }
        for (physical_index, physical) in physical.into_iter().enumerate() {
            let monitor = Monitor {
                name: if count > 1 {
                    format!("{name}.{}", physical_index + 1)
                } else {
                    name.clone()
                },
                physical,
                last: None,
                failures: 0,
            };
            let (mut caps, mut temperature) = (0, 0);
            let capabilities_read = unsafe {
                GetMonitorCapabilities(
                    monitor.physical.hPhysicalMonitor,
                    &mut caps,
                    &mut temperature,
                )
            } != 0;
            if !capabilities_read {
                retry = true;
            }
            if capabilities_read && caps & MC_CAPS_BRIGHTNESS != 0 {
                monitors.push(monitor);
            }
        }
    }
    (monitors, retry)
}

pub(super) fn run(
    stop: crossbeam_channel::Receiver<()>,
    sender: async_channel::Sender<super::Status>,
    enabled: Arc<AtomicBool>,
    control: super::brightness::Control,
    wake: crossbeam_channel::Receiver<()>,
) {
    let mut topology = Vec::new();
    let mut monitors: Vec<Monitor> = Vec::new();
    let mut rescan = Instant::now();
    let mut discovery_incomplete = true;
    loop {
        crossbeam_channel::select! {
            recv(stop) -> _ => break,
            recv(wake) -> _ => {},
            default(Duration::from_secs(1)) => {},
        }
        if !enabled.load(Ordering::Relaxed) && control.external.lock().unwrap().is_empty() {
            for monitor in &mut monitors {
                monitor.last = None;
            }
            continue;
        }
        let current = displays();
        if current != topology
            || (Instant::now() >= rescan
                && (discovery_incomplete
                    || monitors.is_empty()
                    || monitors.iter().any(|m| m.failures >= 3)))
        {
            let previous: HashMap<_, _> =
                monitors.iter().map(|m| (m.name.clone(), m.last)).collect();
            (monitors, discovery_incomplete) = discover(&current);
            for monitor in &mut monitors {
                monitor.last = previous.get(&monitor.name).copied().flatten();
            }
            topology = current;
            rescan = Instant::now() + Duration::from_secs(30);
        }
        let pending = std::mem::take(&mut *control.external.lock().unwrap());
        let mut readings = HashMap::new();
        for monitor in &mut monitors {
            if let Some(&level) = pending.get(&monitor.name)
                && !monitor.set_brightness(level)
            {
                crate::diagnostic_error!("Could not set brightness for {}", monitor.name);
            }
            let Some(level) = monitor.brightness() else {
                monitor.failures = monitor.failures.saturating_add(1);
                continue;
            };
            monitor.failures = 0;
            readings.insert(monitor.name.clone(), level);
            if monitor
                .last
                .replace(level)
                .is_some_and(|previous| previous != level)
                || pending.contains_key(&monitor.name)
            {
                let _ = sender.try_send(super::Status::MonitorBrightness(
                    monitor.name.clone(),
                    level,
                ));
            }
        }
        *control.reading.lock().unwrap() = readings;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn monitor_ranges_map_to_percent_without_accepting_invalid_values() {
        assert_eq!(super::percent(0, 55, 100), Some(55));
        assert_eq!(super::percent(10, 60, 110), Some(50));
        assert_eq!(super::percent(0, 1, 3), Some(33));
        assert_eq!(super::percent(0, 101, 100), None);
        assert_eq!(super::percent(100, 100, 100), None);
    }
    #[test]
    #[ignore = "Reads physical monitor capabilities and brightness without changing them"]
    fn native_external_monitor_brightness() {
        let displays = super::displays();
        let (monitors, _) = super::discover(&displays);
        assert!(!monitors.is_empty(), "No DDC/CI brightness-capable monitor");
        for monitor in monitors {
            let level = monitor.brightness();
            let description = monitor.physical.szPhysicalMonitorDescription;
            let name = String::from_utf16_lossy(&description);
            eprintln!(
                "{} ({}): brightness={level:?}",
                monitor.name,
                name.trim_end_matches('\0')
            );
            assert!(level.is_some());
        }
    }
}
