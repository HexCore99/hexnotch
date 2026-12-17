// Adapted from PixelPerch (MIT), copyright 2026 Rover1218. See LICENSE.
//! Only the worker process initializes performance counters and NVIDIA libraries.
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use super::SortBy;
use super::calc::{AppRow, ProcId, display_fallback, group, sorted};
use super::sys::{self, Names, Nvml, Pdh, ProcReader};

const SAMPLE_MS: u64 = 1000;
/// The first sample comes sooner so the panel fills almost at once.
const FIRST_SAMPLE_MS: u64 = 300;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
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

type Icons = Vec<(String, Option<image::RgbaImage>)>;

enum Request {
    Sort(SortBy),
    Icons(HashSet<String>, async_channel::Sender<Icons>),
}

pub struct Sampler {
    cmd: Sender<Request>,
}

impl Sampler {
    pub fn start(tx: async_channel::Sender<SystemSample>, sort: SortBy) -> Sampler {
        let (cmd, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("taskmgr-bridge".into())
            .spawn(move || {
                if let Err(error) = bridge(tx, rx, sort) {
                    eprintln!("task manager worker failed: {error}");
                }
            });
        if let Err(e) = spawned {
            eprintln!("task manager sampler failed to start: {e}");
        }
        Sampler { cmd }
    }

    pub fn set_sort(&self, s: SortBy) {
        let _ = self.cmd.send(Request::Sort(s));
    }

    pub fn icons(&self, paths: HashSet<String>) -> async_channel::Receiver<Icons> {
        let (tx, rx) = async_channel::bounded(1);
        let _ = self.cmd.send(Request::Icons(paths, tx));
        rx
    }
}

// A single outstanding request keeps the pipe bounded. Dropping Sampler wakes
// recv_timeout immediately. EOF also closes the worker if HexNotch itself quits.
fn bridge(
    tx: async_channel::Sender<SystemSample>,
    rx: std::sync::mpsc::Receiver<Request>,
    mut sort: SortBy,
) -> io::Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--task-manager-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let result = (|| -> io::Result<()> {
        let input = child.stdin.as_mut().unwrap();
        let mut line = String::new();
        output.read_line(&mut line)?;
        if line != "ready\n" {
            return Err(io::Error::other("worker did not initialize"));
        }
        let mut next = Instant::now() + Duration::from_millis(FIRST_SAMPLE_MS);
        let mut sampled = false;
        loop {
            let refresh = match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Request::Icons(paths, reply)) => {
                    let mut icons = Vec::new();
                    for path in paths {
                        if reply.is_closed() {
                            break;
                        }
                        let pixels = request_icon(input, &mut output, &path)?;
                        icons.push((path, pixels));
                    }
                    let _ = reply.try_send(icons);
                    continue;
                }
                Ok(Request::Sort(s)) => {
                    sort = s;
                    if !sampled {
                        continue;
                    }
                    false
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => true,
            };
            input.write_all(&[u8::from(refresh), u8::from(sort == SortBy::Memory)])?;
            line.clear();
            output.read_line(&mut line)?;
            let sample = serde_json::from_str(&line)?;
            if tx.try_send(sample).is_err() {
                break;
            }
            if refresh {
                sampled = true;
                next = Instant::now() + Duration::from_millis(SAMPLE_MS);
            }
        }
        Ok(())
    })();
    drop(child.stdin.take());
    if result.is_err() {
        let _ = child.kill();
    }
    child.wait()?;
    result
}

// Icons are raw RGBA preceded by two little-endian u16 dimensions.
// A zero-sized reply means Windows could not provide an icon.
const ICON_REQUEST: [u8; 2] = [2, 0];

fn request_icon(
    input: &mut impl Write,
    output: &mut impl Read,
    path: &str,
) -> io::Result<Option<image::RgbaImage>> {
    let mut request = ICON_REQUEST.to_vec();
    serde_json::to_writer(&mut request, path)?;
    request.push(b'\n');
    input.write_all(&request)?;
    let mut size = [0; 4];
    output.read_exact(&mut size)?;
    let w = u16::from_le_bytes([size[0], size[1]]) as u32;
    let h = u16::from_le_bytes([size[2], size[3]]) as u32;
    if w == 0 || h == 0 {
        return Ok(None);
    }
    if w > 256 || h > 256 {
        return Err(io::Error::other("invalid icon size"));
    }
    let mut image = image::RgbaImage::new(w, h);
    output.read_exact(image.as_mut())?;
    Ok(Some(image))
}

pub fn run_worker() -> io::Result<()> {
    let mut state = State::new(SortBy::Cpu);
    state.prime();
    let mut out = io::BufWriter::new(io::stdout().lock());
    out.write_all(b"ready\n")?;
    out.flush()?;
    let mut input = io::stdin().lock();
    let mut request = [0; 2];
    let mut paths = HashSet::new();
    while input.read_exact(&mut request).is_ok() {
        // The Shell can keep libraries loaded after extracting icons. Keep it in
        // this process and only look up paths from the latest process snapshot.
        if request == ICON_REQUEST {
            let mut line = String::new();
            input.read_line(&mut line)?;
            let path: String = serde_json::from_str(&line)?;
            let icon = paths.get(&path).and_then(|p: &String| {
                crate::windows::app_icons::read_file_icon(std::path::Path::new(p))
            });
            if let Some(icon) = icon {
                out.write_all(&(icon.width() as u16).to_le_bytes())?;
                out.write_all(&(icon.height() as u16).to_le_bytes())?;
                out.write_all(icon.as_raw())?;
            } else {
                out.write_all(&[0; 4])?;
            }
            out.flush()?;
            continue;
        }
        state.sort = if request[1] == 1 {
            SortBy::Memory
        } else {
            SortBy::Cpu
        };
        let sample = if request[0] == 1 {
            state.sample()
        } else {
            state.resend()
        };
        paths = sample
            .apps
            .iter()
            .filter_map(|row| row.exe_path.clone())
            .collect();
        serde_json::to_writer(&mut out, &sample)?;
        out.write_all(b"\n")?;
        out.flush()?;
    }
    Ok(())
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

#[cfg(test)]
#[test]
fn icon_replies_are_bounded_and_consume_exactly_one_frame() {
    let mut bytes = &[1, 0, 1, 0, 10, 20, 30, 40, 0, 0, 0, 0, 1, 1, 1, 0][..];
    let mut input = Vec::new();
    let pixels = request_icon(&mut input, &mut bytes, "app")
        .unwrap()
        .unwrap();
    assert_eq!(pixels.as_raw(), &[10, 20, 30, 40]);
    assert!(
        request_icon(&mut input, &mut bytes, "missing")
            .unwrap()
            .is_none()
    );
    assert!(request_icon(&mut input, &mut bytes, "oversize").is_err());
}
