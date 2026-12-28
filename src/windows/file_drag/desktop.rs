// A WebView drop target can reject OLE data from a higher-integrity source.
// Let Explorer start a short-lived copy at desktop permissions. Only file
// offers need this handoff. No clipboard contents go on the command line.
use super::*;
use crate::windows::startup;
use ::windows::Win32::{
    Foundation::E_FAIL,
    System::{
        Ole::{OleInitialize, OleUninitialize},
        Threading::{
            AttachThreadInput, GetCurrentThreadId, GetProcessIdOfThread, OpenThread,
            THREAD_QUERY_LIMITED_INFORMATION,
        },
    },
};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    time::{Duration, Instant},
};

const ARG: &str = "--clipboard-file-drag";
const PREFIX: &str = "wi-notch-drop-";

fn elevated_process(pid: u32) -> Result<bool> {
    use ::windows::{
        Win32::{
            Foundation::HANDLE,
            Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
            System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        core::Owned,
    };
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
        let mut token = HANDLE::default();
        OpenProcessToken(*process, TOKEN_QUERY, &mut token)?;
        let token = Owned::new(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut written = 0;
        GetTokenInformation(
            *token,
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut written,
        )?;
        Ok(elevation.TokenIsElevated != 0)
    }
}

// The desktop helper cannot drag into an elevated window. Check the top-level
// owner, since a browser's renderer can run at a lower integrity level.
pub(super) async fn elevated_destination(executor: &gpui::BackgroundExecutor) -> Option<bool> {
    use ::windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetWindowThreadProcessId, WindowFromPoint,
    };
    // A cached GIF can be ready while the pointer is still inside the notch.
    // Choose the source once it leaves, even if GIF search has keyboard focus.
    while left_button_pressed() && !escape_pressed() {
        let Some(point) = crate::windows::window::cursor_screen_position() else {
            break;
        };
        let mut pid = 0;
        unsafe {
            let root = GetAncestor(WindowFromPoint(point), GA_ROOT);
            GetWindowThreadProcessId(root, Some(&mut pid));
        }
        if pid != std::process::id() {
            return Some(pid != 0 && elevated_process(pid).unwrap_or(false));
        }
        executor.timer(Duration::from_millis(12)).await;
    }
    None
}

#[test]
fn drag_source_can_query_its_own_elevation() {
    assert_eq!(
        elevated_process(std::process::id()).unwrap(),
        startup::is_administrator()
    );
    assert!(elevated_process(0).is_err());
}

#[derive(Serialize, Deserialize)]
struct Request {
    paths: Vec<Vec<u16>>,
    label: String,
    png: bool,
    #[serde(default)]
    mode: TransferMode,
}

impl Request {
    fn data(&self) -> Result<IDataObject> {
        let paths: Vec<_> = self
            .paths
            .iter()
            .map(|p| PathBuf::from(OsString::from_wide(p)))
            .collect();
        if paths.is_empty() || paths.iter().any(|p| !p.is_absolute()) {
            return Err(E_FAIL.into());
        }
        let data = if self.mode == TransferMode::Move {
            data_object(&paths, self.mode)?
        } else {
            let mut offer = ClipboardOffer::files(&paths)?;
            if self.png {
                offer.add_png(&fs::read(&paths[0])?)?;
            }
            offer.into_object()?.0
        };

        Ok(data)
    }
}

pub(super) async fn drag(
    paths: &[PathBuf],
    label: &str,
    png: bool,
    mode: TransferMode,
    state: &DropState,
    executor: &gpui::BackgroundExecutor,
) -> Result<bool> {
    let request = Request {
        paths: paths
            .iter()
            .map(|p| p.as_os_str().encode_wide().collect())
            .collect(),
        label: label.to_owned(),
        png,
        mode,
    };
    let dir = executor
        .spawn(async move {
            let dir = tempfile::Builder::new().prefix(PREFIX).tempdir()?;
            let file = fs::File::create_new(dir.path().join("request"))?;
            serde_json::to_writer(file, &request)?;
            std::io::Result::Ok(dir)
        })
        .await?;
    if !left_button_pressed() {
        return Ok(false);
    }
    let exe = env::current_exe()?;
    let args = format!(r#"{ARG} "{}""#, dir.path().display());
    let _ = unsafe { ReleaseCapture() };
    state.set_outgoing(true);
    let result = match startup::launch_from_desktop(&exe, &args) {
        // Explorer may read the fallback shortcut after the launch call returns.
        Ok(_shortcut) => wait_for_drop(dir.path(), executor).await,
        Err(error) => Err(error.into()),
    };
    state.set_outgoing(false);
    result
}

// The window receiving the press initiates the handoff. Only connect
// to this same binary, and keep the thread handle alive until detach.
struct InputQueue {
    source: u32,
    worker: u32,
    handle: ::windows::Win32::Foundation::HANDLE,
}

impl InputQueue {
    fn connect(worker: u32) -> Result<Self> {
        unsafe {
            let source = GetCurrentThreadId();
            let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, worker)?;
            let pid = GetProcessIdOfThread(handle);
            if pid == std::process::id()
                || crate::windows::screen_time::process_path(pid)
                    .is_none_or(|path| env::current_exe().as_ref().ok() != Some(&path))
                || !AttachThreadInput(source, worker, true).as_bool()
            {
                let _ = ::windows::Win32::Foundation::CloseHandle(handle);
                return Err(E_FAIL.into());
            }
            Ok(Self {
                source,
                worker,
                handle,
            })
        }
    }
}

impl Drop for InputQueue {
    fn drop(&mut self) {
        unsafe {
            let _ = AttachThreadInput(self.source, self.worker, false);
            let _ = ::windows::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

async fn wait_for_drop(dir: &Path, executor: &gpui::BackgroundExecutor) -> Result<bool> {
    let start = Instant::now();
    let mut released = None;
    let ready = dir.join("ready");
    let mut queue = None;
    let failed = dir.join("failed");
    let copied = dir.join("copied");
    let cancelled = dir.join("cancelled");
    loop {
        executor.timer(Duration::from_millis(25)).await;
        if failed.exists() {
            return Err(E_FAIL.into());
        }
        if copied.exists() {
            return Ok(true);
        }
        if cancelled.exists() {
            return Ok(false);
        }
        if queue.is_none() {
            if !left_button_pressed() {
                return Ok(false);
            }
            if start.elapsed() > Duration::from_secs(3) {
                return Err(E_FAIL.into());
            }
            if let Ok(bytes) = fs::read(&ready)
                && let Ok(id) = bytes.try_into()
            {
                let input = InputQueue::connect(u32::from_le_bytes(id))?;
                queue = Some(input);
                fs::File::create_new(dir.join("start"))?;
            }
        }
        if !left_button_pressed() {
            released.get_or_insert_with(Instant::now);
        }
        if released.is_some_and(|time| time.elapsed() > Duration::from_secs(4)) {
            return Err(E_FAIL.into());
        }
    }
}

pub fn run_desktop_worker() -> bool {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    let Some(dir) = args.next().map(PathBuf::from) else {
        return true;
    };
    if startup::is_administrator()
        || !dir.is_absolute()
        || !dir
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with(PREFIX))
    {
        return true;
    }
    if unsafe { OleInitialize(None) }.is_ok() {
        let result = run(&dir);
        unsafe { OleUninitialize() };
        let name = match result {
            Ok(true) => "copied",
            Ok(false) => "cancelled",
            Err(_) => "failed",
        };
        let _ = fs::File::create_new(dir.join(name));
    }
    true
}

fn run(dir: &Path) -> Result<bool> {
    let bytes = fs::read(dir.join("request"))?;
    let request: Request = serde_json::from_slice(&bytes).map_err(|_| E_FAIL)?;
    let data = request.data()?;

    use std::io::Write;
    let _ = preview::attach(&data, &request.label);
    fs::File::create_new(dir.join("ready"))?
        .write_all(&unsafe { GetCurrentThreadId() }.to_le_bytes())?;
    let start = dir.join("start");
    let now = Instant::now();
    while !start.exists() {
        if !dir.exists() || now.elapsed() > Duration::from_secs(3) {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    start_ole(data, request.mode, &DropState::default())
}

#[cfg(test)]
#[test]
fn shelf_helper_keeps_copy_and_move_effects_through_transport() {
    unsafe { OleInitialize(None).unwrap() };
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("試験 📂.txt");
    fs::write(&path, "original").unwrap();
    for (mode, expected) in [
        (TransferMode::Copy, DROPEFFECT_COPY),
        (TransferMode::Move, DROPEFFECT_MOVE),
    ] {
        let request = Request {
            paths: vec![path.as_os_str().encode_wide().collect()],
            label: "1 file".into(),
            png: false,
            mode,
        };
        let received: Request =
            serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
        let data = received.data().unwrap();
        assert_eq!(read_paths(&data), vec![path.clone()]);
        assert_eq!(
            reported_effect(&data, CFSTR_PREFERREDDROPEFFECT),
            Some(expected)
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    }
    unsafe { OleUninitialize() };
}

#[cfg(test)]
#[test]
#[ignore = "requires an interactive desktop with Explorer"]
fn image_helper_reaches_drag_ready() {
    use ::windows::Win32::UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PeekMessageW};
    unsafe { OleInitialize(None).unwrap() };
    // Exercise the helper without touching the clipboard or dropping into a real app.
    let dir = tempfile::Builder::new().prefix(PREFIX).tempdir().unwrap();
    let png = dir.path().join("test image.png");
    fs::write(&png, include_bytes!("../../../assets/icons/hexnotch.png")).unwrap();
    let request = Request {
        paths: vec![png.as_os_str().encode_wide().collect()],
        label: "Image".to_owned(),
        png: true,
        mode: TransferMode::Copy,
    };
    fs::write(
        dir.path().join("request"),
        serde_json::to_vec(&request).unwrap(),
    )
    .unwrap();
    let args = format!(
        r#"--exact windows::file_drag::desktop::image_helper_probe --ignored --skip "{}""#,
        dir.path().display()
    );
    let _shortcut = startup::launch_from_desktop(&env::current_exe().unwrap(), &args).unwrap();
    let now = Instant::now();
    let ready = dir.path().join("ready");
    let queue = loop {
        if let Ok(bytes) = fs::read(&ready)
            && let Ok(id) = bytes.try_into()
        {
            unsafe {
                let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
            }
            break InputQueue::connect(u32::from_le_bytes(id)).unwrap();
        }
        assert!(
            now.elapsed() < Duration::from_secs(3),
            "image helper did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(queue);
    // Removing the request before signalling start cancels the gesture.
    dir.close().unwrap();
    unsafe { OleUninitialize() };
}

#[cfg(test)]
#[test]
#[ignore = "child process for image_helper_reaches_drag_ready"]
fn image_helper_probe() {
    let Some(dir) = env::args_os().next_back().map(PathBuf::from) else {
        return;
    };
    if !dir.is_absolute()
        || !dir
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with(PREFIX))
    {
        return;
    }
    assert!(!startup::is_administrator());
    unsafe { OleInitialize(None).unwrap() };
    let result = run(&dir);
    unsafe { OleUninitialize() };
    assert!(!result.unwrap());
}
