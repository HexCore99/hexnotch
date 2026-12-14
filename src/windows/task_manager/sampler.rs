// Adapted from PixelPerch (MIT), copyright 2026 Rover1218. See LICENSE.
//! The sampling thread. Started when the task manager panel opens and
//! stopped when it closes, so it costs nothing the rest of the time.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use super::SortBy;
use super::calc::{AppRow, ProcId, display_fallback, group, sorted};
use super::sys::{self, Names, Nvml, Pdh, ProcReader};

const SAMPLE_MS: u64 = 1000;
/// The first sample comes sooner so the panel fills almost at once.
const FIRST_SAMPLE_MS: u64 = 300;

#[derive(Clone, Debug, Default)]
pub struct SystemSample {
    pub reading: u64,
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub gpu: Option<f32>,
    pub gpu_temp_c: Option<u32>,
    pub disk_bps: u64,
    pub net_bps: u64,
    pub apps: Vec<AppRow>,
}

pub struct Sampler {
    cmd: Sender<SortBy>,
}

impl Sampler {
    pub fn start(tx: async_channel::Sender<SystemSample>, sort: SortBy) -> Sampler {
        let (cmd, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("taskmgr-sampler".into())
            .spawn(move || {
                let mut st = State::new(sort);
                st.prime();
                let mut wait = FIRST_SAMPLE_MS;
                loop {
                    match rx.recv_timeout(Duration::from_millis(wait)) {
                        Ok(s) => {
                            st.sort = s;
                            if st.last.reading > 0 && tx.try_send(st.resend()).is_err() {
                                break;
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    if tx.try_send(st.sample()).is_err() {
                        break;
                    }
                    wait = SAMPLE_MS;
                }
            });
        if let Err(e) = spawned {
            eprintln!("task manager sampler failed to start: {e}");
        }
        Sampler { cmd }
    }

    pub fn set_sort(&self, s: SortBy) {
        let _ = self.cmd.send(s);
    }
}

struct State {
    sort: SortBy,
    procs: ProcReader,
    names: Names,
    pdh: Option<Pdh>,
    nvidia: Option<u32>,
    nvml: Option<Nvml>,
    nvml_failed: bool,
    prev_cpu: HashMap<ProcId, u64>,
    prev_sys: Option<(u64, u64)>,
    prev_net: u64,
    prev_at: Instant,
    cpus: u32,
    last: SystemSample,
    all_rows: Vec<AppRow>,
}

impl State {
    fn new(sort: SortBy) -> State {
        State {
            sort,
            procs: ProcReader::default(),
            names: Names::default(),
            pdh: Pdh::open(),
            nvidia: sys::nvidia_luid(),
            nvml: None,
            nvml_failed: false,
            prev_cpu: HashMap::new(),
            prev_sys: None,
            prev_net: 0,
            prev_at: Instant::now(),
            cpus: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
            last: SystemSample::default(),
            all_rows: Vec::new(),
        }
    }

    /// Baseline counters so the first real sample has deltas.
    fn prime(&mut self) {
        self.prev_cpu = self
            .procs
            .read()
            .into_iter()
            .map(|p| (p.id, p.cpu_100ns))
            .collect();
        self.prev_sys = sys::system_times();
        self.prev_net = sys::net_octets();
        if let Some(p) = &self.pdh {
            p.collect();
        }
        self.prev_at = Instant::now();
    }

    fn sample(&mut self) -> SystemSample {
        let now = Instant::now();
        let elapsed_100ns = (now - self.prev_at).as_nanos() as u64 / 100;
        let secs = (now - self.prev_at).as_secs_f64().max(0.001);
        self.prev_at = now;

        let raw = self.procs.read();
        self.all_rows = group(&self.prev_cpu, &raw, elapsed_100ns, self.cpus);
        self.prev_cpu = raw.iter().map(|p| (p.id, p.cpu_100ns)).collect();
        let alive: HashSet<ProcId> = self.prev_cpu.keys().copied().collect();
        self.names.retain(&alive);

        let sys_now = sys::system_times();
        let cpu = match (self.prev_sys, sys_now) {
            (Some(a), Some(b)) => sys::system_cpu(a, b),
            _ => 0.0,
        };
        self.prev_sys = sys_now;

        let net = sys::net_octets();
        let net_bps = (net.saturating_sub(self.prev_net) as f64 / secs) as u64;
        self.prev_net = net;

        let (gpu, gpu_temp_c, disk_bps) = self.gpu_and_disk();
        let (mem_used, mem_total) = sys::memory();
        self.last = SystemSample {
            reading: self.last.reading + 1,
            cpu,
            mem_used,
            mem_total,
            gpu,
            gpu_temp_c,
            disk_bps,
            net_bps,
            apps: Vec::new(),
        };
        self.resend()
    }

    /// The last machine totals with the rows re-sorted (after a sort change).
    fn resend(&mut self) -> SystemSample {
        let mut top = sorted(self.all_rows.clone(), self.sort);
        for row in &mut top {
            let (path, desc) = self.names.resolve(&row.procs);
            row.display = desc.unwrap_or_else(|| display_fallback(&row.display));
            if row.procs.len() > 1 {
                row.display.push_str(&format!(" ({})", row.procs.len()));
            }
            row.exe_path = path;
            row.admin = !row.protected && row.procs.iter().any(|&id| self.names.admin(id));
        }
        SystemSample {
            apps: top,
            ..self.last.clone()
        }
    }

    fn gpu_and_disk(&mut self) -> (Option<f32>, Option<u32>, u64) {
        let Some(pdh) = &self.pdh else {
            return (None, None, 0);
        };
        pdh.collect();
        let inst = pdh.gpu_instances();
        let disk = pdh.disk_bps();
        let gpu = super::calc::gpu_percent(&inst);
        // Only ask NVML while the NVIDIA GPU is already awake: querying a
        // sleeping laptop dGPU would wake it and cost battery.
        let awake = self
            .nvidia
            .is_some_and(|luid| super::calc::luid_busy(&inst, luid));
        if awake && self.nvml.is_none() && !self.nvml_failed {
            self.nvml = Nvml::load();
            self.nvml_failed = self.nvml.is_none();
        }
        let temp = if awake {
            self.nvml.as_ref().and_then(Nvml::temperature)
        } else {
            None
        };
        (gpu, temp, disk)
    }
}

#[cfg(test)]
#[test]
fn windows_process_snapshot_matches_visible_rows() {
    let mut state = State::new(SortBy::Memory);
    state.prime();
    let sample = state.sample();
    assert!(
        sample
            .apps
            .iter()
            .any(|row| row.procs.iter().any(|id| id.pid == std::process::id()))
    );
    assert!(sample.apps.windows(2).all(|w| w[0].mem >= w[1].mem));
    assert!(
        sample
            .apps
            .iter()
            .all(|row| !matches!(row.key.as_str(), "memory compression" | "memcompression"))
    );
    let raw = state.procs.read();
    println!(
        "Raw processes {}, compression present {}, visible groups {}",
        raw.len(),
        raw.iter()
            .any(|p| p.image.eq_ignore_ascii_case("Memory Compression")),
        sample.apps.len()
    );
}
