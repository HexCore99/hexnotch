use super::task_manager::{calc, sys::Nvml};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::LUID;
mod adlx;

const AMD: u32 = 0x1002;

#[derive(Default)]
pub(super) struct Gpu {
    adapters: Vec<(LUID, u32)>,
    refresh: Option<Instant>,
    nvml: Option<Option<Nvml>>,
    adlx: Option<Option<adlx::Adlx>>,
}
impl Gpu {
    pub fn sample(
        &mut self,
        instances: &[(String, f64)],
        temperature: bool,
        power: bool,
    ) -> (Option<f64>, Option<f64>) {
        if self
            .refresh
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(30))
        {
            self.adapters = adapter_ids();
            self.refresh = Some(Instant::now());
            if matches!(self.nvml, Some(None)) {
                self.nvml = None;
            }
            if matches!(self.adlx, Some(None)) {
                self.adlx = None;
            }
        }
        // Prefer active hardware. WDDM can still report temperature without PDH.
        // Never initialize NVML just to probe a sleeping laptop GPU.
        let ranked = rank_adapters(&self.adapters, instances);
        let busy = ranked.first().is_some_and(|a| a.2 > 0.);
        for (id, vendor, activity) in ranked {
            // Don't attribute a sleeping GPU's temperature to an active GPU.
            if busy && activity == 0. {
                break;
            }
            let mut temp = temperature.then(|| gpu_temperature(id)).flatten();
            let mut watts = None;
            // A sole adapter can report idle power even without PDH counters.
            // On hybrid systems avoid waking an inactive Radeon.
            if power
                && vendor == AMD
                && (activity > 0. || self.adapters.len() == 1)
                && let Some(driver) = self.adlx.get_or_insert_with(adlx::Adlx::load)
            {
                let single_amd = self.adapters.iter().filter(|a| a.1 == AMD).count() == 1;
                watts = driver.watts(id, single_amd);
            }
            if activity > 0.
                && vendor == 0x10de
                && (power || (temperature && temp.is_none()))
                && let Some(driver) = self.nvml.get_or_insert_with(Nvml::load)
            {
                if temperature && temp.is_none() {
                    temp = driver
                        .temperature()
                        .filter(|v| (1..=150).contains(v))
                        .map(f64::from);
                }
                if power {
                    watts = driver.watts();
                }
            }
            if temp.is_some() || watts.is_some() {
                return (temp, watts);
            }
        }
        (None, None)
    }
}

fn rank_adapters(adapters: &[(LUID, u32)], instances: &[(String, f64)]) -> Vec<(LUID, u32, f64)> {
    let mut ranked: Vec<_> = adapters
        .iter()
        .map(|&(id, vendor)| (id, vendor, calc::luid_activity(instances, id.LowPart)))
        .collect();
    ranked.sort_by(|a, b| b.2.total_cmp(&a.2));
    ranked
}

fn adapter_ids() -> Vec<(LUID, u32)> {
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
            (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
                .then_some((d.AdapterLuid, d.VendorId))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_and_cpu_only() {
        let adapters = [
            (
                LUID {
                    LowPart: 1,
                    HighPart: 0,
                },
                0x8086,
            ),
            (
                LUID {
                    LowPart: 2,
                    HighPart: 0,
                },
                0x1002,
            ),
        ];
        let engines = [
            ("pid_1_luid_0x00000000_0x00000001_phys_0".into(), 3.),
            ("pid_2_luid_0x00000000_0x00000002_phys_0".into(), 89.),
        ];
        assert_eq!(rank_adapters(&adapters, &engines)[0].1, 0x1002);
        assert_eq!(rank_adapters(&adapters, &[])[0].1, 0x8086);
        let mut gpu = Gpu {
            refresh: Some(Instant::now()),
            ..Default::default()
        };
        assert_eq!(gpu.sample(&[], true, true), (None, None));
    }

    #[test]
    #[ignore = "requires a Radeon with ADLX power telemetry"]
    fn live_radeon_watts() {
        let ids: Vec<_> = adapter_ids()
            .into_iter()
            .filter_map(|(id, vendor)| (vendor == AMD).then_some(id))
            .collect();
        assert!(!ids.is_empty(), "No AMD adapter");
        let driver = adlx::Adlx::load().expect("Unable to initialize ADLX");
        let mut found = false;
        for &id in &ids {
            let reading = driver.watts(id, ids.len() == 1);
            eprintln!("AMD {id:?}: {reading:?} W");
            found |= reading.is_some();
        }
        assert!(found, "ADLX returned no valid power reading");
    }

    #[test]
    #[ignore = "queries the Windows display drivers on this computer"]
    fn live_adapter_temperatures() {
        for (id, vendor) in adapter_ids() {
            eprintln!(
                "vendor {vendor:04x} WDDM temperature {:?}",
                gpu_temperature(id)
            );
        }
    }
}
