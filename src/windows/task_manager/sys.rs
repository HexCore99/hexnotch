// Adapted from PixelPerch (MIT), copyright 2026 Rover1218. See LICENSE.
//! Raw readers for the task manager sampler: processes, CPU, memory, GPU,
//! disk, network, and names. Every reader fails soft (None / empty).

use std::collections::HashMap;
use std::ffi::c_void;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, FILETIME, FreeLibrary, HMODULE, STATUS_INFO_LENGTH_MISMATCH,
    UNICODE_STRING,
};

use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetSystemTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, s, w};

use super::calc::{ProcId, ProcRaw};

/// The documented head of SYSTEM_PROCESS_INFORMATION. windows-rs hides the
/// private working set and the times inside `Reserved1`.
#[repr(C)]
struct SpiHead {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UNICODE_STRING,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
}
const _: () = assert!(std::mem::offset_of!(SpiHead, image_name) == 56);
const _: () = assert!(std::mem::offset_of!(SpiHead, unique_process_id) == 80);

/// Reusable buffer for the process snapshot (one syscall per tick).
#[derive(Default)]
pub struct ProcReader {
    buf: Vec<u64>,
}

impl ProcReader {
    /// Every process except the System Idle Process (pid 0).
    pub fn read(&mut self) -> Vec<ProcRaw> {
        if self.buf.is_empty() {
            self.buf = vec![0; 64 * 1024];
        }
        loop {
            let bytes = (self.buf.len() * 8) as u32;
            let mut needed = 0u32;
            let st = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.buf.as_mut_ptr().cast(),
                    bytes,
                    &mut needed,
                )
            };
            if st == STATUS_INFO_LENGTH_MISMATCH {
                // Processes can start between calls; leave headroom.
                self.buf = vec![0; (needed as usize + 64 * 1024) / 8];
                continue;
            }
            if st.is_err() {
                return Vec::new();
            }
            return unsafe { parse_spi(self.buf.as_ptr().cast(), bytes as usize) };
        }
    }
}

unsafe fn parse_spi(base: *const u8, len: usize) -> Vec<ProcRaw> {
    let mut out = Vec::with_capacity(400);
    let mut off = 0usize;
    loop {
        if off + size_of::<SpiHead>() > len {
            break;
        }
        let e = unsafe { &*(base.add(off) as *const SpiHead) };
        let pid = e.unique_process_id as u32;
        if pid != 0 {
            let name = &e.image_name;
            let image = if name.Buffer.is_null() || name.Length == 0 {
                if pid == 4 {
                    "System".to_string()
                } else {
                    String::new()
                }
            } else {
                let s =
                    unsafe { std::slice::from_raw_parts(name.Buffer.0, name.Length as usize / 2) };
                String::from_utf16_lossy(s)
            };
            out.push(ProcRaw {
                id: ProcId {
                    pid,
                    create_time: e.create_time as u64,
                },
                image,
                parent_pid: e.inherited_from_unique_process_id as u32,
                cpu_100ns: (e.kernel_time + e.user_time) as u64,
                private_ws: e.working_set_private_size.max(0) as u64,
            });
        }
        if e.next_entry_offset == 0 {
            break;
        }
        off += e.next_entry_offset as usize;
    }
    out
}

fn ft(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

/// (idle, kernel + user) in 100 ns units; kernel includes idle.
pub fn system_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some((ft(idle), ft(kernel) + ft(user)))
}

/// Machine CPU % between two `system_times` readings.
pub fn system_cpu(prev: (u64, u64), cur: (u64, u64)) -> f32 {
    let idle = cur.0.saturating_sub(prev.0) as f64;
    let total = cur.1.saturating_sub(prev.1) as f64;
    if total <= 0.0 {
        return 0.0;
    }
    ((1.0 - idle / total) * 100.0).clamp(0.0, 100.0) as f32
}

/// (used, total) physical memory in bytes.
pub fn memory() -> (u64, u64) {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    match unsafe { GlobalMemoryStatusEx(&mut m) } {
        Ok(()) => (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys),
        Err(_) => (0, 0),
    }
}

/// Total octets moved on hardware interfaces that are up. Filter-layer
/// duplicates (QoS, WFP) and loopback are skipped so nothing counts twice.
pub fn net_octets() -> u64 {
    const HARDWARE: u8 = 1;
    const FILTER: u8 = 2;
    const LOOPBACK: u32 = 24;
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) }.is_err() || table.is_null() {
        return 0;
    }
    let total = unsafe {
        let t = &*table;
        std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize)
            .iter()
            .filter(|r| {
                let f = r.InterfaceAndOperStatusFlags._bitfield;
                r.Type != LOOPBACK
                    && r.OperStatus == IfOperStatusUp
                    && f & HARDWARE != 0
                    && f & FILTER == 0
            })
            .map(|r| r.InOctets + r.OutOctets)
            .sum()
    };
    unsafe { FreeMibTable(table as *const c_void) };
    total
}

/// PDH query for GPU engines and total disk throughput.
pub struct Pdh {
    query: PDH_HQUERY,
    gpu: Option<PDH_HCOUNTER>,
    disk: Option<PDH_HCOUNTER>,
    vram: Option<PDH_HCOUNTER>,
    buffer: Vec<u64>,
}

impl Pdh {
    pub fn open() -> Option<Pdh> {
        Self::new(true, true, false)
    }

    pub fn for_meter(engines: bool, vram: bool) -> Option<Pdh> {
        Self::new(engines, false, vram)
    }

    fn new(engines: bool, disk: bool, vram: bool) -> Option<Pdh> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let add = |path: PCWSTR| {
            let mut c = PDH_HCOUNTER::default();
            (unsafe { PdhAddEnglishCounterW(query, path, 0, &mut c) } == 0).then_some(c)
        };
        let gpu = engines
            .then(|| add(w!("\\GPU Engine(*)\\Utilization Percentage")))
            .flatten();
        let disk = disk
            .then(|| add(w!("\\PhysicalDisk(_Total)\\Disk Bytes/sec")))
            .flatten();
        let vram = vram
            .then(|| add(w!("\\GPU Adapter Memory(*)\\Dedicated Usage")))
            .flatten();
        Some(Pdh {
            query,
            gpu,
            disk,
            vram,
            buffer: Vec::new(),
        })
    }

    pub fn collect(&self) {
        unsafe { PdhCollectQueryData(self.query) };
    }

    pub fn disk_bps(&self) -> u64 {
        let Some(c) = self.disk else { return 0 };
        let mut v = PDH_FMT_COUNTERVALUE::default();
        if unsafe { PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE, None, &mut v) } != 0 {
            return 0;
        }
        unsafe { v.Anonymous.doubleValue }.max(0.0) as u64
    }

    /// Idle engines do not contribute to utilisation or adapter selection.
    /// Keep one valid reading even when all are idle to distinguish 0% from
    /// unavailable counters, without decoding hundreds of unused names.
    pub fn gpu_instances(&mut self) -> Vec<(String, f64)> {
        let mut readings = Vec::new();
        for item in self.instances(self.gpu) {
            if item.FmtValue.CStatus > 1 {
                continue;
            }
            let value = unsafe { item.FmtValue.Anonymous.doubleValue };
            if value != 0. || readings.is_empty() {
                let name = unsafe { item.szName.to_string() }.unwrap_or_default();
                readings.push((name, value));
            }
        }
        readings
    }

    pub fn vram_bytes(&mut self) -> Option<f64> {
        self.instances(self.vram)
            .iter()
            .filter(|item| item.FmtValue.CStatus <= 1)
            .map(|item| unsafe { item.FmtValue.Anonymous.doubleValue })
            .reduce(|a, b| a + b)
    }

    fn instances(&mut self, counter: Option<PDH_HCOUNTER>) -> &[PDH_FMT_COUNTERVALUE_ITEM_W] {
        let Some(c) = counter else { return &[] };
        let (mut size, mut count) = (0u32, 0u32);
        let st =
            unsafe { PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, None) };
        if st != PDH_MORE_DATA || size == 0 {
            return &[];
        }
        // u64 storage keeps the item array 8-byte aligned.
        let words = (size as usize).div_ceil(8);
        if self.buffer.len() < words {
            self.buffer.resize(words, 0);
        }
        let items = self.buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if unsafe {
            PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items))
        } != 0
        {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(items, count as usize) }
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

type NvmlFn0 = unsafe extern "C" fn() -> i32;
type NvmlHandle = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type NvmlTemp = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;

/// NVIDIA temperature through nvml.dll, loaded at runtime.
pub struct Nvml {
    lib: HMODULE,
    device: *mut c_void,
    temp: NvmlTemp,
    shutdown: NvmlFn0,
}

impl Nvml {
    pub fn load() -> Option<Nvml> {
        let lib = unsafe {
            LoadLibraryExW(
                w!("nvml.dll"),
                None,
                windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .ok()?;
        let n = unsafe { Self::bind(lib) };
        if n.is_none() {
            unsafe {
                let _ = FreeLibrary(lib);
            }
        }
        n
    }

    unsafe fn bind(lib: HMODULE) -> Option<Nvml> {
        unsafe {
            let init: NvmlFn0 = std::mem::transmute(GetProcAddress(lib, s!("nvmlInit_v2"))?);
            let handle: NvmlHandle =
                std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetHandleByIndex_v2"))?);
            let temp: NvmlTemp =
                std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetTemperature"))?);
            let shutdown: NvmlFn0 = std::mem::transmute(GetProcAddress(lib, s!("nvmlShutdown"))?);
            if init() != 0 {
                return None;
            }
            let mut device = std::ptr::null_mut();
            if handle(0, &mut device) != 0 {
                shutdown();
                return None;
            }
            Some(Nvml {
                lib,
                device,
                temp,
                shutdown,
            })
        }
    }

    pub fn watts(&self) -> Option<f64> {
        let mut mw = 0u32;
        unsafe {
            let power: unsafe extern "C" fn(*mut c_void, *mut u32) -> i32 =
                std::mem::transmute(GetProcAddress(self.lib, s!("nvmlDeviceGetPowerUsage"))?);
            (power(self.device, &mut mw) == 0).then_some(mw as f64 / 1000.)
        }
    }
    pub fn temperature(&self) -> Option<u32> {
        const NVML_TEMPERATURE_GPU: u32 = 0;
        let mut t = 0u32;
        (unsafe { (self.temp)(self.device, NVML_TEMPERATURE_GPU, &mut t) } == 0).then_some(t)
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
            let _ = FreeLibrary(self.lib);
        }
    }
}

/// Full Win32 path of a process's exe (None for protected processes).
pub fn exe_path(pid: u32) -> Option<String> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let r = unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    };
    unsafe {
        let _ = CloseHandle(h);
    }
    r.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// True when we are denied PROCESS_TERMINATE (the process runs elevated or
/// belongs to another user).
pub fn needs_admin(pid: u32) -> bool {
    match unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) } {
        Ok(h) => {
            unsafe {
                let _ = CloseHandle(h);
            }
            false
        }
        Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

/// The exe's FileDescription ("Google Chrome"), if it has one.
pub fn file_description(path: &str) -> Option<String> {
    let p = HSTRING::from(path);
    let size = unsafe { GetFileVersionInfoSizeW(&p, None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    unsafe { GetFileVersionInfoW(&p, None, size, data.as_mut_ptr().cast()) }.ok()?;
    let block = data.as_ptr() as *const c_void;
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    let lang =
        if unsafe { VerQueryValueW(block, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len) }
            .as_bool()
            && len >= 4
        {
            let pair = unsafe { std::slice::from_raw_parts(ptr as *const u16, 2) };
            format!("{:04x}{:04x}", pair[0], pair[1])
        } else {
            "040904b0".to_string()
        };
    let sub = HSTRING::from(format!("\\StringFileInfo\\{lang}\\FileDescription"));
    if !unsafe { VerQueryValueW(block, &sub, &mut ptr, &mut len) }.as_bool() || len == 0 {
        return None;
    }
    let text = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
    first_string(text)
}

/// Up to the first zero: some programs give a wrong length, and what follows
/// in their resources comes along.
fn first_string(text: &[u16]) -> Option<String> {
    let s = String::from_utf16_lossy(text.split(|c| *c == 0).next()?)
        .trim()
        .to_string();
    (!s.is_empty()).then_some(s)
}

/// Resolve each running process group once, including separate installations.
#[derive(Default)]
pub struct Names {
    by_key: HashMap<ProcId, (Option<String>, Option<String>)>,
    admin: HashMap<ProcId, bool>,
}

impl Names {
    /// (exe path, FileDescription) for a group; tries each pid until one opens.
    pub fn resolve(&mut self, procs: &[ProcId]) -> (Option<String>, Option<String>) {
        let key = procs[0];
        if let Some(v) = self.by_key.get(&key) {
            return v.clone();
        }
        let path = procs.iter().find_map(|p| exe_path(p.pid));
        let desc = path.as_deref().and_then(file_description);
        self.by_key.insert(key, (path.clone(), desc.clone()));
        (path, desc)
    }

    pub fn admin(&mut self, id: ProcId) -> bool {
        *self.admin.entry(id).or_insert_with(|| needs_admin(id.pid))
    }

    /// Drop cached admin results for processes that are gone.
    pub fn retain(&mut self, alive: &std::collections::HashSet<ProcId>) {
        self.by_key.retain(|id, _| alive.contains(id));
        self.admin.retain(|id, _| alive.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_ends_at_its_first_zero() {
        let name = |t: &str| first_string(&t.encode_utf16().collect::<Vec<u16>>());
        assert_eq!(
            name("Some App\0\08\u{18}\u{1}FileVer").as_deref(),
            Some("Some App")
        );
        assert_eq!(
            (name("Other").as_deref(), name("\0x"), name("")),
            (Some("Other"), None, None)
        );
    }
}
