use windows::{
    Win32::{Foundation::CloseHandle, System::Memory::*},
    core::w,
};

// CoreTempSharedDataEx v2 through fPower. Copy and release the read-only
// mapping each sample so exiting Core Temp cannot leave stale readings.
#[repr(C)]
struct Data {
    loads: [u32; 256],
    targets: [u32; 128],
    cores: u32,
    packages: u32,
    temps: [f32; 256],
    clocks: [f32; 4],
    name: [u8; 100],
    fahrenheit: u8,
    delta: u8,
    tdp_supported: u8,
    power_supported: u8,
    version: u32,
    tdp: [u32; 128],
    power: [f32; 128],
}

pub(super) fn sample() -> Option<(Option<f64>, Option<f64>)> {
    let data = unsafe {
        let file = OpenFileMappingW(FILE_MAP_READ.0, false, w!("CoreTempMappingObjectEx")).ok()?;
        let view = MapViewOfFile(file, FILE_MAP_READ, 0, 0, size_of::<Data>());
        let _ = CloseHandle(file);
        if view.Value.is_null() {
            return None;
        }
        let data = view.Value.cast::<Data>().read_volatile();
        let _ = UnmapViewOfFile(view);
        data
    };
    data.readings()
}

impl Data {
    fn readings(&self) -> Option<(Option<f64>, Option<f64>)> {
        let cores = self.cores as usize;
        let packages = self.packages as usize;
        if cores == 0 || packages == 0 || packages > 128 || cores > 256 / packages {
            return None;
        }
        let temp = self.temps[..cores * packages]
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| {
                let mut t = v as f64;
                if self.fahrenheit != 0 {
                    t = (t - 32.) / 1.8;
                }
                if self.delta != 0 {
                    t = self.targets[i / cores] as f64 - t;
                }
                (t > 0. && t <= 150.).then_some(t)
            })
            .reduce(f64::max);
        let watts = self.power[..packages]
            .iter()
            .map(|&v| v as f64)
            .sum::<f64>();
        Some((
            temp,
            (self.version >= 2 && self.power_supported != 0 && watts > 0. && watts <= 2000.)
                .then_some(watts),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn core_temp_layout_and_units() {
        assert_eq!(std::mem::offset_of!(Data, power), 3204);
        let mut d: Data = unsafe { std::mem::zeroed() };
        assert!(d.readings().is_none());
        d.cores = 2;
        d.packages = 1;
        d.temps[..2].copy_from_slice(&[104., 122.]);
        d.fahrenheit = 1;
        assert_eq!(d.readings(), Some((Some(50.), None)));
        d.targets[0] = 100;
        d.delta = 1;
        assert_eq!(d.readings(), Some((Some(60.), None)));
        d.cores = u32::MAX;
        assert!(d.readings().is_none());
    }
}
