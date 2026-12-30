//! Read Present starts without injecting code into games. ETW timestamps are
//! converted to 100 ns units by ProcessTrace, independent of delivery latency.
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::System::Diagnostics::Etw::*,
    core::{GUID, PCWSTR, PWSTR, w},
};

#[cfg(frameview)]
pub(super) mod frameview;

const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
const D3D9: GUID = GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9);
const DXGKRNL: GUID = GUID::from_u128(0x802ec45a_1e99_4b83_9920_87c98277ba9d);
// Microsoft-Windows-DxgKrnl::PresentHistory_Start, as used by PresentMon.
const PRESENT_HISTORY_START: u16 = 0x00ab;
const DXGKRNL_BASE: u64 = 1;
const SECOND: i64 = 10_000_000;

#[derive(Default)]
struct Stream {
    timestamps: VecDeque<i64>,
    received: Option<Instant>,
}
impl Stream {
    fn push(&mut self, t: i64) {
        if t <= 0 {
            return;
        }
        let times = &mut self.timestamps;
        if let Some(&last) = times.back() {
            if t < last - SECOND {
                return;
            }
            if t - last > 2 * SECOND {
                times.clear()
            }
        }
        // FrameView can report the displayed frame before earlier dropped
        // presents. Order by the game's QPC timestamps, not pipe arrival.
        if times.back().is_some_and(|&last| t <= last) {
            match times.binary_search(&t) {
                Ok(_) => return,
                Err(i) => times.insert(i, t),
            }
        } else {
            times.push_back(t)
        }
        self.received = Some(Instant::now());
        while times.len() > 60001
            || times
                .get(1)
                .is_some_and(|at| times.back().unwrap() - at > 30 * SECOND)
        {
            times.pop_front();
        }
    }
    fn recent(&self) -> usize {
        let times = &self.timestamps;
        let Some(&last) = times.back() else { return 0 };
        (times.len() - times.partition_point(|&t| t <= last - SECOND)).min(times.len() - 1)
    }
    fn sustained(&self) -> bool {
        let times = &self.timestamps;
        let Some(&last) = times.back() else {
            return false;
        };
        let first = times.partition_point(|&at| at <= last - SECOND);
        times.len() - first >= 4 && last - times[first] >= SECOND / 2
    }
    fn stats(&self, low_buffer: Option<&mut Vec<i64>>) -> [Option<f64>; 4] {
        let stamps = &self.timestamps;
        if stamps.len() < 2 {
            return [None; 4];
        }
        let end = stamps.len() - 1;
        let recent = self.recent();
        let rate = |count: usize, sum: i64| SECOND as f64 * count as f64 / sum as f64;
        let fps = rate(recent, stamps[end] - stamps[end - recent]);
        let avg = rate(end, stamps[end] - stamps[0]);
        let low = low_buffer.filter(|_| end >= 100).map(|times| {
            times.clear();
            times.extend(stamps.iter().zip(stamps.iter().skip(1)).map(|(a, b)| b - a));
            let n = times.len().div_ceil(100);
            times.select_nth_unstable_by(n - 1, |a, b| b.cmp(a));
            rate(n, times[..n].iter().sum())
        });
        [Some(fps), Some(avg), low, Some(1000. / fps)]
    }
}
#[derive(Default)]
struct Target {
    pid: u32,
    chains: HashMap<u64, Stream>,
    kernel_threads: HashMap<u32, Stream>,
}
type Shared = Arc<Mutex<Target>>;

unsafe extern "system" fn present(record: *mut EVENT_RECORD) {
    let e = unsafe { &*record };
    let h = &e.EventHeader;
    let dxgi = h.ProviderId == DXGI && h.EventDescriptor.Id == 42;
    let dxgkrnl = h.ProviderId == DXGKRNL && h.EventDescriptor.Id == PRESENT_HISTORY_START;
    if !(dxgi || dxgkrnl || h.ProviderId == D3D9 && h.EventDescriptor.Id == 1) {
        return;
    }
    let target = unsafe { &*e.UserContext.cast::<Mutex<Target>>() };
    let Ok(mut state) = target.lock() else { return };
    if state.pid == 0 || state.pid != h.ProcessId {
        return;
    }
    if dxgkrnl {
        record_kernel_present(&mut state, e);
        return;
    }
    let small = h.Flags & EVENT_HEADER_FLAG_32_BIT_HEADER as u16 != 0;
    let width = if small { 4 } else { 8 };
    if (e.UserDataLength as usize) < width + 4 || e.UserData.is_null() {
        return;
    }
    let data = e.UserData.cast::<u8>();
    // DXGI_PRESENT_TEST only checks visibility.
    if dxgi && unsafe { *data.add(width) } & 1 != 0 {
        return;
    }
    let id = unsafe {
        if small {
            data.cast::<u32>().read_unaligned() as u64
        } else {
            data.cast::<u64>().read_unaligned()
        }
    };
    if state.chains.len() < 32 || state.chains.contains_key(&id) {
        state.chains.entry(id).or_default().push(h.TimeStamp);
    }
}

fn record_kernel_present(target: &mut Target, record: &EVENT_RECORD) {
    let Some(model) = present_model(record) else {
        return;
    };
    // Keep redirected graphics presents and ignore GDI and composition-only events.
    if !(2..=4).contains(&model) {
        return;
    }
    let thread = record.EventHeader.ThreadId;
    if target.kernel_threads.len() < 32 || target.kernel_threads.contains_key(&thread) {
        target
            .kernel_threads
            .entry(thread)
            .or_default()
            .push(record.EventHeader.TimeStamp);
    }
}

fn present_model(record: &EVENT_RECORD) -> Option<u32> {
    if record.UserData.is_null() {
        return None;
    }
    if record.EventHeader.EventDescriptor.Version == 2 {
        // Manifest v2 puts hAdapter and Token (both pointers) before Model.
        let width = if record.EventHeader.Flags & EVENT_HEADER_FLAG_32_BIT_HEADER as u16 != 0 {
            4
        } else {
            8
        };
        let offset = width * 2;
        if usize::from(record.UserDataLength) < offset + 4 {
            return None;
        }
        return Some(unsafe {
            record
                .UserData
                .cast::<u8>()
                .add(offset)
                .cast::<u32>()
                .read_unaligned()
        });
    }
    let field = PROPERTY_DATA_DESCRIPTOR {
        PropertyName: w!("Model").as_ptr() as u64,
        ArrayIndex: u32::MAX,
        ..Default::default()
    };
    let mut model = [0u8; 4];
    (unsafe { TdhGetProperty(record, None, &[field], &mut model) } == 0)
        .then(|| u32::from_le_bytes(model))
}

#[repr(C)]
#[derive(Default)]
struct Properties {
    info: EVENT_TRACE_PROPERTIES,
    name: [u16; 32],
}

pub(super) struct Trace {
    handle: Option<CONTROLTRACE_HANDLE>,
    #[cfg(frameview)]
    worker: Option<frameview::Worker>,
    target: Shared,
    low_buffer: Vec<i64>,
}
impl Trace {
    pub fn start() -> Option<Self> {
        if let Some(trace) = Self::etw() {
            return Some(trace);
        }
        #[cfg(frameview)]
        {
            let target = Shared::default();
            let worker = frameview::Worker::start(target.clone())?;
            Some(Self {
                handle: None,
                worker: Some(worker),
                low_buffer: Vec::new(),
                target,
            })
        }
        #[cfg(not(frameview))]
        None
    }
    pub fn failed(&self) -> bool {
        #[cfg(frameview)]
        if let Some(worker) = &self.worker {
            return worker.failed();
        }
        false
    }
    fn etw() -> Option<Self> {
        let name = w!("HexNotch.FrameMeter");
        let mut props = Properties::default();
        let p = &mut props.info;
        p.Wnode.BufferSize = size_of::<Properties>() as u32;
        p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        p.Wnode.ClientContext = 1;
        p.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        p.FlushTimer = 1;
        let mut handle = CONTROLTRACE_HANDLE::default();
        if let Err(err) = unsafe { StartTraceW(&mut handle, name, &mut props.info) }.ok() {
            crate::diagnostic_error!("Direct ETW capture unavailable: {err}");
            return None;
        }
        let trace = Self {
            handle: Some(handle),
            #[cfg(frameview)]
            worker: None,
            target: Shared::default(),
            low_buffer: Vec::new(),
        };
        unsafe {
            EnableTraceEx2(
                handle,
                &DXGI,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                5,
                2,
                0,
                0,
                None,
            )
            .ok()
            .ok()?;
            let _ = EnableTraceEx2(
                handle,
                &D3D9,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                5,
                2,
                0,
                0,
                None,
            );
            let event = EVENT_FILTER_EVENT_ID {
                FilterIn: true,
                Count: 1,
                Events: [PRESENT_HISTORY_START],
                ..Default::default()
            };
            let mut filter = EVENT_FILTER_DESCRIPTOR {
                Ptr: std::ptr::from_ref(&event) as u64,
                Size: size_of_val(&event) as u32,
                Type: EVENT_FILTER_TYPE_EVENT_ID,
            };
            let parameters = ENABLE_TRACE_PARAMETERS {
                Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
                EnableFilterDesc: &mut filter,
                FilterDescCount: 1,
                ..Default::default()
            };
            let _ = EnableTraceEx2(
                handle,
                &DXGKRNL,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                5,
                DXGKRNL_BASE,
                0,
                0,
                Some(&parameters),
            );
        }
        let target = trace.target.clone();
        std::thread::Builder::new()
            .name("Present events".into())
            .spawn(move || {
                let mut log = EVENT_TRACE_LOGFILEW {
                    LoggerName: PWSTR(w!("HexNotch.FrameMeter").as_ptr().cast_mut()),
                    Context: Arc::as_ptr(&target).cast_mut().cast(),
                    ..Default::default()
                };
                log.Anonymous1.ProcessTraceMode =
                    PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_REAL_TIME;
                log.Anonymous2.EventRecordCallback = Some(present);
                unsafe {
                    let reader = OpenTraceW(&mut log);
                    if reader.Value != u64::MAX {
                        let _ = ProcessTrace(&[reader], None, None);
                        let _ = CloseTrace(reader);
                    }
                }
                drop(target);
            })
            .ok()?;
        Some(trace)
    }
    #[cfg(test)]
    pub(super) fn report(&self, values: &[Option<f64>]) {
        let t = self.target.lock().unwrap();
        let Some(s) = primary_stream(&t) else {
            eprintln!("waiting pid={} failed={}", t.pid, self.failed());
            return;
        };
        eprintln!(
            "sample,{},{},{},{},{:.3},{:.3},{:.3},{:.3}",
            t.pid,
            s.timestamps.back().unwrap(),
            s.timestamps.len() - 1,
            s.timestamps.back().unwrap() - s.timestamps[0],
            values[0].unwrap_or_default(),
            values[1].unwrap_or_default(),
            values[2].unwrap_or_default(),
            values[3].unwrap_or_default()
        );
    }
    pub fn sample(&mut self, pid: u32, frame_mask: u16) -> ([Option<f64>; 4], bool) {
        let Ok(mut t) = self.target.lock() else {
            return ([None; 4], false);
        };
        if t.pid != pid {
            *t = Target {
                pid,
                ..Default::default()
            }
        }
        if frame_mask & 4 == 0 || pid == 0 {
            self.low_buffer = Vec::new();
        }
        if pid == 0 {
            return ([None; 4], false);
        }
        let fresh = |s: &mut Stream| {
            s.received
                .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        };
        t.chains.retain(|_, s| fresh(s));
        t.kernel_threads.retain(|_, s| fresh(s));
        primary_stream(&t)
            .map(|s| {
                let rates = if frame_mask == 0 {
                    [None; 4]
                } else {
                    s.stats((frame_mask & 4 != 0).then_some(&mut self.low_buffer))
                };
                (rates, s.sustained())
            })
            .unwrap_or_default()
    }
}

fn primary_stream(target: &Target) -> Option<&Stream> {
    target
        .chains
        .values()
        .filter(|s| s.recent() != 0)
        .max_by_key(|s| s.recent())
        .or_else(|| target.kernel_threads.values().max_by_key(|s| s.recent()))
}
impl Drop for Trace {
    fn drop(&mut self) {
        let Some(handle) = self.handle else { return };
        let mut props = Properties::default();
        props.info.Wnode.BufferSize = size_of::<Properties>() as u32;
        unsafe {
            let _ = ControlTraceW(
                handle,
                PCWSTR::null(),
                &mut props.info,
                EVENT_TRACE_CONTROL_STOP,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn present_callback_filters_tests_and_unrelated_processes() {
        let target = Mutex::new(Target {
            pid: 42,
            ..Default::default()
        });
        let mut payload = [123u32, 0, 0];
        let mut event = EVENT_RECORD {
            UserContext: std::ptr::from_ref(&target).cast_mut().cast(),
            UserData: payload.as_mut_ptr().cast(),
            UserDataLength: 12,
            ..Default::default()
        };
        event.EventHeader.ProviderId = DXGI;
        event.EventHeader.EventDescriptor.Id = 42;
        event.EventHeader.TimeStamp = SECOND * 10;
        unsafe { present(&mut event) };
        event.EventHeader.ProcessId = 42;
        payload[2] = 1;
        event.UserData = payload.as_mut_ptr().cast();
        unsafe { present(&mut event) };
        assert!(target.lock().unwrap().chains.is_empty());
        payload[2] = 0;
        event.UserData = payload.as_mut_ptr().cast();
        unsafe { present(&mut event) };
        event.EventHeader.TimeStamp += 100000;
        event.EventHeader.Flags = EVENT_HEADER_FLAG_32_BIT_HEADER as u16;
        unsafe { present(&mut event) };
        let guard = target.lock().unwrap();
        assert_eq!(
            guard.chains[&123].stats(Some(&mut Vec::new())),
            [Some(100.), Some(100.), None, Some(10.)]
        );
    }

    #[test]
    fn kernel_presents_are_a_separate_fallback_stream() {
        let target = Mutex::new(Target {
            pid: 42,
            ..Default::default()
        });
        let mut payload = [0u32; 5];
        let mut event = EVENT_RECORD {
            UserContext: std::ptr::from_ref(&target).cast_mut().cast(),
            UserData: payload.as_mut_ptr().cast(),
            UserDataLength: size_of_val(&payload) as u16,
            ..Default::default()
        };
        let header = &mut event.EventHeader;
        header.ProviderId = DXGKRNL;
        header.EventDescriptor.Id = PRESENT_HISTORY_START;
        header.EventDescriptor.Version = 2;
        header.ProcessId = 42;
        header.ThreadId = 7;
        header.TimeStamp = SECOND;
        payload[4] = 1; // GDI
        event.UserData = payload.as_mut_ptr().cast();
        unsafe { present(&mut event) };
        assert!(target.lock().unwrap().kernel_threads.is_empty());
        payload[4] = 2;
        event.UserData = payload.as_mut_ptr().cast();
        for _ in 0..30 {
            event.EventHeader.TimeStamp += SECOND / 30;
            unsafe { present(&mut event) };
        }
        let mut state = target.lock().unwrap();
        assert!(primary_stream(&state).unwrap().sustained());
        let mut dxgi = Stream::default();
        dxgi.push(SECOND);
        dxgi.push(SECOND + SECOND / 120);
        state.chains.insert(1, dxgi);
        let fps = primary_stream(&state).unwrap().stats(Some(&mut Vec::new()))[0].unwrap();
        assert!((fps - 120.).abs() < 0.01);
    }

    #[test]
    fn late_and_duplicate_presents_preserve_fps_and_lows() {
        let mut stream = Stream::default();
        for block in 0..40 {
            for i in [5, 0, 1, 3, 2, 4, 3] {
                stream.push(SECOND * 3 + (block * 6 + i) * 10000);
            }
        }
        assert_eq!(
            stream.stats(Some(&mut Vec::new())),
            [Some(1000.), Some(1000.), Some(1000.), Some(1.)]
        );
    }

    #[test]
    fn rolling_average_expires_old_intervals() {
        let mut stream = Stream::default();
        let mut time = 10 * SECOND;
        stream.push(time);
        for _ in 0..5 {
            time += SECOND;
            stream.push(time)
        }
        for _ in 0..3100 {
            time += SECOND / 100;
            stream.push(time)
        }
        assert_eq!(
            stream.stats(Some(&mut Vec::new())),
            [Some(100.), Some(100.), Some(100.), Some(10.)]
        );
    }

    #[test]
    fn rates_and_slowest_percent_use_frame_duration() {
        let mut s = Stream::default();
        let mut t = SECOND * 4;
        s.push(t);
        for i in 0..100 {
            t += if i == 0 { 500000 } else { 100000 };
            s.push(t);
        }
        let mut scratch = Vec::new();
        let [fps, avg, low, ms] = s.stats(Some(&mut scratch));
        assert_eq!(s.stats(None), [fps, avg, None, ms]);
        assert_eq!(s.stats(Some(&mut scratch))[2], low);
        assert_eq!(scratch.len(), 100);
        assert_eq!(low, Some(20.));
        assert!((avg.unwrap() - 100. / 1.04).abs() < 1e-8);
        assert_eq!(fps, avg);
        assert!((ms.unwrap() - 10.4).abs() < 1e-8);
        s.push(t + 3 * SECOND);
        assert_eq!(s.stats(Some(&mut Vec::new())), [None; 4]);
    }
}
