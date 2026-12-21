use std::{fs::File, os::windows::io::AsRawHandle, time::Instant};
use windows::Win32::{Foundation::HANDLE, System::IO::DeviceIoControl};

#[used]
static PAWNIO_LICENSE: &[u8] = include_bytes!("../../../../assets/pawnio/COPYING");
#[used]
static PAWNIO_NOTICE: &[u8] = include_bytes!("../../../../assets/pawnio/README.md");

pub(super) struct Cpu {
    device: File,
    intel: bool,
    tj_max: Option<u32>,
    joules: Option<f64>,
    previous: Option<(Instant, u32)>,
}

impl Cpu {
    pub fn open() -> Option<Self> {
        #[cfg(not(target_arch = "x86_64"))]
        {
            None
        }
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::__cpuid;
            let id = __cpuid(0);
            let vendor = [
                id.ebx.to_le_bytes(),
                id.edx.to_le_bytes(),
                id.ecx.to_le_bytes(),
            ]
            .concat();
            let module: &[u8] = match vendor.as_slice() {
                b"GenuineIntel" => include_bytes!("../../../../assets/pawnio/IntelMSR.bin"),
                b"AuthenticAMD" => include_bytes!("../../../../assets/pawnio/AMDFamily17.bin"),
                _ => return None,
            };
            let device = File::options()
                .read(true)
                .write(true)
                .open(r"\\.\PawnIO")
                .ok()?;
            // The installed driver verifies the signed module for this handle.
            let mut returned = 0;
            unsafe {
                DeviceIoControl(
                    HANDLE(device.as_raw_handle()),
                    (41394 << 16) | (0x821 << 2),
                    Some(module.as_ptr().cast()),
                    module.len() as u32,
                    None,
                    0,
                    Some(&mut returned),
                    None,
                )
            }
            .ok()?;
            let mut cpu = Self {
                device,
                intel: vendor == b"GenuineIntel",
                tj_max: None,
                joules: None,
                previous: None,
            };
            if cpu.intel {
                cpu.tj_max = cpu
                    .msr(0x1a2)
                    .map(|v| (v >> 16) & 255)
                    .filter(|t| (60..=125).contains(t));
            }
            cpu.joules = cpu
                .msr(if cpu.intel { 0x606 } else { 0xc0010299 })
                .map(|v| 1.0 / (1u32 << ((v >> 8) & 31)) as f64);
            Some(cpu)
        }
    }

    // PawnIO module ABI: a zero-padded 32-byte function name and one 64-bit argument.
    fn read(&self, name: &[u8], address: u32) -> Option<u32> {
        let mut request = [0u8; 40];
        request[..name.len()].copy_from_slice(name);
        request[32..36].copy_from_slice(&address.to_le_bytes());
        let mut result = 0u64;
        let mut returned = 0;
        unsafe {
            DeviceIoControl(
                HANDLE(self.device.as_raw_handle()),
                (41394 << 16) | (0x841 << 2),
                Some(request.as_ptr().cast()),
                40,
                Some((&raw mut result).cast()),
                8,
                Some(&mut returned),
                None,
            )
        }
        .ok()?;
        (returned == 8).then_some(result as u32)
    }

    fn msr(&self, address: u32) -> Option<u32> {
        self.read(b"ioctl_read_msr", address)
    }

    pub fn temperature(&self) -> Option<f64> {
        if self.intel {
            intel_temperature(self.tj_max?, self.msr(0x1b1)?)
        } else {
            amd_temperature(self.read(b"ioctl_read_smn", 0x59800)?)
        }
    }

    pub fn watts(&mut self) -> Option<f64> {
        let unit = self.joules?;
        let energy = self.msr(if self.intel { 0x611 } else { 0xc001029b })?;
        let now = Instant::now();
        let (at, previous) = self.previous.replace((now, energy))?;
        let seconds = now.duration_since(at).as_secs_f64();
        if !(0.1..=5.).contains(&seconds) {
            return None;
        }
        let watts = energy.wrapping_sub(previous) as f64 * unit / seconds;
        (watts > 0. && watts <= 2000.).then_some(watts)
    }
}

fn intel_temperature(target: u32, status: u32) -> Option<f64> {
    if status == 0 || status == u32::MAX {
        return None;
    }
    let t = target as f64 - ((status >> 16) & 127) as f64;
    (t > 0.).then_some(t)
}

fn amd_temperature(raw: u32) -> Option<f64> {
    // Zen Tctl, including the extended temperature range.
    let offset = if raw & 0x80000 != 0 || raw & 0x30000 == 0x30000 {
        49.
    } else {
        0.
    };
    let t = (raw >> 21) as f64 / 8. - offset;
    (t > 0. && t <= 150.).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_registers() {
        assert_eq!(intel_temperature(100, 0x80320000), Some(50.));
        assert_eq!(intel_temperature(100, 0), None);
        assert_eq!(amd_temperature(400 << 21), Some(50.));
        assert_eq!(amd_temperature((792 << 21) | 0x80000), Some(50.));
        assert_eq!(amd_temperature(u32::MAX), None);
    }

    #[test]
    #[ignore = "requires an accessible PawnIO device and supported CPU"]
    fn live_pawnio() {
        let mut cpu = Cpu::open().expect("PawnIO unavailable");
        let _ = cpu.watts();
        std::thread::sleep(std::time::Duration::from_secs(1));
        let temperature = cpu.temperature();
        let watts = cpu.watts();
        eprintln!("Direct CPU {temperature:?} °C, {watts:?} W");
        assert!(temperature.is_some() && watts.is_some());
    }
}
