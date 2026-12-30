//! NVIDIA FrameView public SDK, x64 MSVC. Its installed service supplies
//! presentation timestamps through a read pipe without elevating HexNotch.
use super::{SECOND, Shared, Target};
use crossbeam_channel::{RecvTimeoutError, Sender, bounded};
use std::{
    ffi::c_void,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HANDLE, HMODULE},
        Storage::FileSystem::ReadFile,
        System::{
            LibraryLoader::{
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
            },
            Performance::QueryPerformanceFrequency,
            Pipes::PeekNamedPipe,
        },
        UI::Shell::FOLDERID_ProgramFiles,
    },
    core::HSTRING,
};

type Session = *mut c_void;
// The SDK ships a C++ import library. Only scalar and pointer arguments
// cross this boundary. Signatures correspond to Public_Release/FvSDK.h.
unsafe extern "C" {
    #[link_name = "?FvSDK_Initialize@@YA?AW4FvStatus@@XZ"]
    fn initialize() -> u32;
    #[link_name = "?FvSDK_CreateSession@@YA?AW4FvStatus@@PEAPEAUFvSession__@@@Z"]
    fn create(s: *mut Session) -> u32;
    #[link_name = "?FvSDK_EnableMetrics@@YA?AW4FvStatus@@PEAUFvSession__@@PEAW4_FvMetricType@@I@Z"]
    fn enable(s: Session, metrics: *mut u32, n: u32) -> u32;
    #[link_name = "?FvSDK_GetPerFrameDataPipe@@YA?AW4FvStatus@@PEAUFvSession__@@PEAPEAX@Z"]
    fn get_pipe(s: Session, pipe: *mut HANDLE) -> u32;
    #[link_name = "?FvSDK_StopSession@@YA?AW4FvStatus@@PEAUFvSession__@@@Z"]
    fn stop(s: Session) -> u32;
    #[link_name = "?FvSDK_DestroySession@@YA?AW4FvStatus@@PEAUFvSession__@@@Z"]
    fn destroy(s: Session) -> u32;
    #[link_name = "?FvSDK_Shutdown@@YA?AW4FvStatus@@XZ"]
    fn shutdown() -> u32;
}

struct Client {
    lib: HMODULE,
    session: Session,
    pipe: HANDLE,
    frequency: i64,
    pending: Vec<u8>,
}
impl Client {
    fn path() -> Option<std::path::PathBuf> {
        let path = crate::windows::search::known_folder(FOLDERID_ProgramFiles)?
            .join(r"NVIDIA Corporation\FrameViewSDK\SDK\Public_Release\FvSDK_x64.dll");
        path.is_file().then_some(path)
    }
    fn open(path: &std::path::Path) -> Option<Self> {
        unsafe {
            let lib = LoadLibraryExW(
                &HSTRING::from(path.as_os_str()),
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
            .ok()?;
            if initialize() != 0 {
                let _ = FreeLibrary(lib);
                return None;
            }
            let mut client = Self {
                lib,
                session: std::ptr::null_mut(),
                pipe: HANDLE::default(),
                frequency: 0,
                pending: Vec::new(),
            };
            let mut frame = 0x5be0db9e; // eFrame
            // CreateSession starts collection in this SDK.
            if create(&mut client.session) != 0
                || client.session.is_null()
                || enable(client.session, &mut frame, 1) != 0
                || get_pipe(client.session, &mut client.pipe) != 0
                || client.pipe.is_invalid()
                || QueryPerformanceFrequency(&mut client.frequency).is_err()
                || client.frequency <= 0
            {
                return None;
            }
            Some(client)
        }
    }
    fn poll(&mut self, target: &Shared) -> Option<()> {
        let mut buf = [0u8; 16384];
        for _ in 0..32 {
            let mut available = 0;
            unsafe { PeekNamedPipe(self.pipe, None, 0, None, Some(&mut available), None) }.ok()?;
            if available == 0 {
                break;
            }
            let mut n = 0;
            unsafe { ReadFile(self.pipe, Some(&mut buf), Some(&mut n), None) }.ok()?;
            if n == 0 {
                return None;
            }
            self.pending.extend_from_slice(&buf[..n as usize]);
            let mut start = 0;
            let mut state = target.lock().ok()?;
            for (end, &byte) in self.pending.iter().enumerate() {
                if byte == b'\n' {
                    if let Ok(line) = std::str::from_utf8(&self.pending[start..end]) {
                        ingest(&mut state, line, self.frequency);
                    }
                    start = end + 1;
                }
            }
            drop(state);
            self.pending.drain(..start);
            if self.pending.len() > 4096 {
                return None;
            }
        }
        Some(())
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            if !self.session.is_null() {
                stop(self.session);
                destroy(self.session);
            }
            shutdown();
            let _ = FreeLibrary(self.lib);
        }
    }
}

fn ingest(state: &mut Target, line: &str, frequency: i64) -> Option<()> {
    let mut fields = line.split(',');
    if state.pid == 0 || fields.next()?.parse::<u32>().ok()? != state.pid {
        return None;
    }
    let chain = u64::from_str_radix(fields.next()?.trim_start_matches("0x"), 16).ok()?;
    let ticks = fields.next()?.parse::<i64>().ok()?;
    let time = i64::try_from(ticks as i128 * SECOND as i128 / frequency as i128).ok()?;
    if state.chains.len() < 32 || state.chains.contains_key(&chain) {
        state.chains.entry(chain).or_default().push(time);
    }
    Some(())
}

// Serialize SDK lifetimes across toggles. Only process shutdown waits on the UI thread.
static SESSION: Mutex<()> = Mutex::new(());

pub(in crate::windows::meter) fn finish_session() {
    drop(SESSION.lock());
}

pub(super) struct Worker {
    _stop: Sender<()>,
    failed: Arc<AtomicBool>,
}
impl Worker {
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
    pub(super) fn start(target: Shared) -> Option<Self> {
        let path = Client::path()?;
        let (tx, rx) = bounded(1);
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        std::thread::Builder::new()
            .name("FrameView".into())
            .spawn(move || {
                let Ok(_guard) = SESSION.lock() else { return };
                // A queued worker may have already been disabled before it started.
                if !matches!(rx.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
                    return;
                }
                let mut client = None;
                let mut last_active = Instant::now();
                let mut retry = Instant::now();
                loop {
                    let active = target.lock().is_ok_and(|t| t.pid != 0);
                    if active {
                        last_active = Instant::now();
                        if client.is_none() && last_active >= retry {
                            client = Client::open(&path);
                            flag.store(client.is_none(), Ordering::Relaxed);
                            if client.is_none() {
                                retry = Instant::now() + Duration::from_secs(20);
                            }
                        }
                    } else if last_active.elapsed() > Duration::from_secs(5) {
                        client = None
                    }
                    if let Some(c) = &mut client
                        && c.poll(&target).is_none()
                    {
                        client = None;
                        flag.store(true, Ordering::Relaxed);
                        retry = Instant::now() + Duration::from_secs(2);
                    }
                    let ms = if client.is_some() { 50 } else { 250 };
                    if !matches!(
                        rx.recv_timeout(Duration::from_millis(ms)),
                        Err(RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { _stop: tx, failed })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frameview_uses_qpc_and_filters_background_apps() {
        let mut state = Target {
            pid: 42,
            ..Default::default()
        };
        for row in [
            "ProcessId,SwapChainAddress,QpcTime",
            "21,0x20,500000000,9.0",
            "42,0xAB,500000000,10.0",
            "42,0xAB,500120000,10.0",
        ] {
            ingest(&mut state, row, 12000000);
        }
        assert_eq!(state.chains.len(), 1);
        assert_eq!(
            state.chains[&0xab].stats(Some(&mut Vec::new())),
            [Some(100.), Some(100.), None, Some(10.)]
        );
    }
}
