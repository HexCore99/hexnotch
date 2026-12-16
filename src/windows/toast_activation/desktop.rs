// Per-user COM servers such as Spark run at desktop integrity. Resolve there,
// but let the listener in the parent validate and claim the click before delivery.
use super::{BodyAction, app_activator, body_action, in_apartment, invoke, open_history};
use crate::windows::{notification_history::payload_for, notifications::ToastKey, startup};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows::{Win32::Foundation::E_FAIL, core::Result};

const ARG: &str = "--notification-click";
const PREFIX: &str = "wi-notch-click-";

pub(super) struct Worker(tempfile::TempDir);

pub(super) fn prepare(
    key: ToastKey,
    original: &(String, Vec<u8>),
    claimed: &AtomicBool,
) -> Option<Worker> {
    prepare_with(&env::current_exe().ok()?, key, original, claimed)
}

fn prepare_with(
    exe: &Path,
    key: ToastKey,
    original: &(String, Vec<u8>),
    claimed: &AtomicBool,
) -> Option<Worker> {
    let dir = tempfile::Builder::new().prefix(PREFIX).tempdir().ok()?;
    // No message text or launch arguments in files or on the command line.
    let request = (
        key.id,
        key.created,
        &original.0,
        format!("{:x}", Sha256::digest(&original.1)),
    );
    serde_json::to_writer(
        fs::File::create_new(dir.path().join("request")).ok()?,
        &request,
    )
    .ok()?;
    let args = format!(r#"{ARG} "{}""#, dir.path().display());
    let _shortcut = startup::launch_from_desktop(exe, &args).ok()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) && !claimed.load(Ordering::Acquire) {
        if dir.path().join("failed").exists() {
            break;
        }
        if dir.path().join("ready").exists() {
            return Some(Worker(dir));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

impl Worker {
    pub(super) fn deliver(self) -> Result<bool> {
        let dir = self.0.path();
        fs::File::create_new(dir.join("start"))?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if dir.join("accepted").exists() {
                return Ok(true);
            }
            if dir.join("failed").exists() {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // An outstanding Activate may still succeed. Don't launch a second time.
        Err(E_FAIL.into())
    }
}

pub fn run_click_worker() -> bool {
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
    let accepted = in_apartment(|| Ok(run(&dir) == Some(true))).unwrap_or(false);
    let _ = fs::File::create_new(dir.join(if accepted { "accepted" } else { "failed" }));
    true
}

fn run(dir: &Path) -> Option<bool> {
    let (id, created, app, digest): (u32, i64, String, String) =
        serde_json::from_reader(fs::File::open(dir.join("request")).ok()?).ok()?;
    let read = || payload_for(&open_history()?, ToastKey { id, created }, &app);
    let original = read()?;
    if original.0 != app || format!("{:x}", Sha256::digest(&original.1)) != digest {
        return None;
    }
    let BodyAction::Callback { app_id, args } = body_action(app.clone(), &original.1)? else {
        return None;
    };
    let activator = app_activator(&app_id, &AtomicBool::new(false))?;
    fs::File::create_new(dir.join("ready")).ok()?;
    let start = Instant::now();
    while !dir.join("start").exists() {
        if !dir.exists() || start.elapsed() > Duration::from_secs(4) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if read()? != original {
        return None;
    }
    Some(invoke(&activator, &app_id, &args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_reports_rejected_delivery() {
        let dir = tempfile::tempdir().unwrap();
        fs::File::create_new(dir.path().join("failed")).unwrap();
        assert!(!Worker(dir).deliver().unwrap());
    }

    #[test]
    #[ignore = "requires a debug build, Explorer, and live notifications for WINOTCH_TEST_APP_IDS"]
    fn desktop_handoff_without_clicking() {
        let exe = Path::new("target/debug/wi-notch.exe")
            .canonicalize()
            .unwrap();
        let exe = Path::new(exe.to_str().unwrap().trim_start_matches(r"\\?\"));
        let ids = env::var("WINOTCH_TEST_APP_IDS").unwrap();
        in_apartment(|| {
            let db = open_history().unwrap();
            for app in ids.split(';') {
                let key = db.query_row(
                    "SELECT n.Id, n.ArrivalTime FROM Notification n JOIN NotificationHandler h ON h.RecordId=n.HandlerId WHERE h.PrimaryId=?1 AND n.Type='toast' ORDER BY n.ArrivalTime DESC LIMIT 1",
                    [app], |row| Ok(ToastKey { id: row.get(0)?, created: row.get(1)? })
                ).unwrap();
                let original = payload_for(&db, key, app).unwrap();
                let worker = prepare_with(exe, key, &original, &AtomicBool::new(false)).expect(app);
                assert!(!worker.0.path().join("start").exists());
                drop(worker);
            }
            Ok(())
        }).unwrap();
    }
}
