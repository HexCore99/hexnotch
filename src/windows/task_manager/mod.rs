// Adapted from PixelPerch (MIT), copyright 2026 Rover1218. See LICENSE.
mod calc;
mod sampler;
mod sys;
pub use calc::AppRow;
pub use sampler::{Sampler, SystemSample};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SortBy {
    #[default]
    Cpu,
    Memory,
}

use calc::ProcId;
// Keep the notice with portable builds as well as source distributions.
#[used]
static PIXELPERCH_LICENSE: &[u8] = include_bytes!("LICENSE");
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};
use windows::core::BOOL;

pub fn open_task_manager() -> std::io::Result<()> {
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| std::io::Error::other("Missing SystemRoot"))?;
    std::process::Command::new(std::path::PathBuf::from(root).join("System32/taskmgr.exe"))
        .spawn()?;
    Ok(())
}

fn filetime(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

/// Asks every visible top-level window of these processes to close (the app
/// can still show its own "save changes?" prompt). Returns how many were asked.
pub fn polite_close(row: &AppRow) -> usize {
    if row.admin || row.protected {
        return 0;
    }
    struct Search<'a> {
        targets: &'a [ProcId],
        posted: usize,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        let search = unsafe { &mut *(lp.0 as *mut Search<'_>) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != std::process::id()
            && search.targets.iter().any(|id| id.pid == pid)
            && unsafe { IsWindowVisible(hwnd) }.as_bool()
            && proc_id(pid).is_some_and(|id| search.targets.contains(&id))
            && unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok()
        {
            search.posted += 1;
        }
        BOOL(1)
    }
    let mut search = Search {
        targets: &row.procs,
        posted: 0,
    };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(std::ptr::from_mut(&mut search) as isize));
    }
    search.posted
}

/// The ProcId of a running process (pid + creation time).
fn proc_id(pid: u32) -> Option<ProcId> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let (mut created, mut a, mut b, mut c) = Default::default();
    let ok = unsafe { GetProcessTimes(h, &mut created, &mut a, &mut b, &mut c) }.is_ok();
    unsafe {
        let _ = CloseHandle(h);
    }
    ok.then(|| ProcId {
        pid,
        create_time: filetime(created),
    })
}
