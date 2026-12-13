use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};

use chrono::{Days, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::CloseHandle,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Power::{CallNtPowerInformation, ES_DISPLAY_REQUIRED, SystemExecutionState},
            SystemInformation::GetTickCount64,
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId},
        },
    },
    core::PWSTR,
};

const INTERVAL: Duration = Duration::from_secs(5);

#[derive(Default, Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
pub struct Usage {
    pub active: u64,
    pub background: u64,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct History(BTreeMap<NaiveDate, BTreeMap<PathBuf, Usage>>);

impl History {
    pub fn total(&self, day: NaiveDate) -> u64 {
        self.0
            .get(&day)
            .into_iter()
            .flatten()
            .map(|(_, t)| t.active)
            .sum()
    }

    pub fn apps(&self, first: NaiveDate, last: NaiveDate) -> Vec<(&Path, Usage)> {
        let mut totals = BTreeMap::<&Path, Usage>::new();
        for (path, time) in self.0.range(first..=last).flat_map(|(_, apps)| apps) {
            let entry = totals.entry(path).or_default();
            entry.active += time.active;
            entry.background += time.background;
        }
        let mut rows: Vec<_> = totals.into_iter().collect();
        rows.sort_by_key(|(_, t)| std::cmp::Reverse((t.active, t.background)));
        rows
    }

    fn prune(&mut self, today: NaiveDate) {
        self.0
            .retain(|day, _| (today - Days::new(6)..=today).contains(day));
    }

    fn known_apps(&self) -> HashSet<&Path> {
        self.0
            .values()
            .flat_map(|apps| apps.iter())
            .filter(|(_, t)| t.active > 0)
            .map(|(path, _)| path.as_path())
            .collect()
    }

    fn record(
        &mut self,
        today: NaiveDate,
        front: PathBuf,
        running: &HashSet<PathBuf>,
        seconds: u64,
    ) {
        let apps = self.0.entry(today).or_default();
        for path in running {
            if *path != front {
                apps.entry(path.clone()).or_default().background += seconds;
            }
        }
        apps.entry(front).or_default().active += seconds;
    }

    fn save(&self, file: &Path) -> io::Result<()> {
        let temp = tempfile::NamedTempFile::new_in(file.parent().unwrap())?;
        serde_json::to_writer(temp.as_file(), self)?;
        temp.persist(file)?;
        Ok(())
    }
}

pub enum Command {
    Enabled(bool),
    Clear,
    Shutdown(async_channel::Sender<()>),
}

pub fn start() -> io::Result<(
    mpsc::Sender<Command>,
    async_channel::Receiver<io::Result<History>>,
)> {
    let directory = crate::appearance::settings_directory()
        .ok_or_else(|| io::Error::other("No settings directory"))?;
    let (tx, rx) = mpsc::channel();
    let (updates, results) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("screen-time".into())
        .spawn(move || {
            let mut enabled = true;
            let file = directory.join("screen-time.json");
            let mut history = match fs::read(&file) {
                Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
                Err(err) if err.kind() == io::ErrorKind::NotFound => History::default(),
                Err(err) => {
                    let _ = updates.try_send(Err(err));
                    return;
                }
            };
            let previous = history.0.len();
            history.prune(Local::now().date_naive());
            let mut dirty = previous != history.0.len();
            let _ = updates.try_send(Ok(history.clone()));
            let mut last = unsafe { GetTickCount64() };
            let mut saved_at = 0;
            loop {
                let event = if enabled {
                    rx.recv_timeout(INTERVAL)
                } else {
                    rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                };
                let now = unsafe { GetTickCount64() };
                let elapsed = now.saturating_sub(last);
                last = now;
                let today = Local::now().date_naive();
                match event {
                    Ok(Command::Shutdown(_)) | Err(RecvTimeoutError::Disconnected) => {
                        if dirty && let Err(err) = history.save(&file) {
                            eprintln!("Unable to save screen time: {err}");
                        }
                        if let Ok(Command::Shutdown(done)) = event {
                            let _ = done.try_send(());
                        }
                        break;
                    }
                    Ok(Command::Enabled(value)) => {
                        enabled = value;
                        if !dirty {
                            continue;
                        }
                    }
                    Ok(Command::Clear) => history = History::default(),
                    Err(RecvTimeoutError::Timeout) => {
                        let old_len = history.0.len();
                        history.prune(today);
                        if elapsed <= 10_000
                            && active(now)
                            && let Some(front) = foreground()
                        {
                            let running = running_apps(&history.known_apps(), &front);
                            history.record(today, front, &running, elapsed / 1000);
                        } else if history.0.len() == old_len && !dirty {
                            continue;
                        }
                        dirty = true;
                        // Publish live samples immediately, but batch disk writes.
                        if saved_at != 0 && now - saved_at < 30_000 {
                            if updates.try_send(Ok(history.clone())).is_err() {
                                break;
                            }
                            continue;
                        }
                    }
                }
                let saved = fs::create_dir_all(&directory).and_then(|_| history.save(&file));
                dirty = saved.is_err();
                saved_at = now;
                if updates.try_send(saved.map(|_| history.clone())).is_err() {
                    break;
                }
            }
        })?;
    Ok((tx, results))
}

fn active(tick: u64) -> bool {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if !GetLastInputInfo(&mut input).as_bool() {
            return false;
        }
        if (tick as u32).wrapping_sub(input.dwTime) < 120_000 {
            return true;
        }
        // Video playback can keep the display awake without keyboard or mouse input.
        let mut state = 0u32;
        CallNtPowerInformation(
            SystemExecutionState,
            None,
            0,
            Some(std::ptr::addr_of_mut!(state).cast()),
            4,
        )
        .is_ok()
            && state & ES_DISPLAY_REQUIRED.0 != 0
    }
}

fn foreground() -> Option<PathBuf> {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let path = process_path(pid)?;
        let mut buf = [0u16; 128];
        match path.file_name()?.to_string_lossy().to_lowercase().as_str() {
            "lockapp.exe"
            | "logonui.exe"
            | "searchhost.exe"
            | "searchapp.exe"
            | "startmenuexperiencehost.exe"
            | "shellexperiencehost.exe"
            | "textinputhost.exe"
            | "screenclippinghost.exe" => None,
            "explorer.exe" => {
                let count = GetClassNameW(hwnd, &mut buf);
                matches!(
                    String::from_utf16_lossy(&buf[..count as usize]).as_str(),
                    "CabinetWClass" | "ExploreWClass"
                )
                .then_some(path)
            }
            _ => Some(path),
        }
    }
}

fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 4096];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

fn running_apps(known: &HashSet<&Path>, front: &Path) -> HashSet<PathBuf> {
    let mut running = HashSet::new();
    let candidates: HashSet<_> = known
        .iter()
        .filter(|path| **path != front)
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy().to_lowercase())
        .filter(|name| name != "explorer.exe")
        .collect();
    if candidates.is_empty() {
        return running;
    }
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return running;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut result = Process32FirstW(snapshot, &mut entry);
        while result.is_ok() {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase();
            if candidates.contains(&name)
                && let Some(path) = process_path(entry.th32ProcessID)
                && known.contains(path.as_path())
            {
                running.insert(path);
            }
            result = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    running
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_exclude_background_and_rank_apps_by_foreground_time() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let yesterday = day - Days::new(1);
        let mut history = History::default();
        let running = HashSet::from([PathBuf::from("A.exe"), PathBuf::from("B.exe")]);
        history.record(yesterday, "A.exe".into(), &HashSet::new(), 10);
        history.record(day, "B.exe".into(), &running, 30);
        history.record(day, "A.exe".into(), &running, 5);
        assert_eq!(history.total(day), 35);
        let apps = history.apps(yesterday, day);
        assert_eq!(
            apps,
            vec![
                (
                    Path::new("B.exe"),
                    Usage {
                        active: 30,
                        background: 5
                    }
                ),
                (
                    Path::new("A.exe"),
                    Usage {
                        active: 15,
                        background: 30
                    }
                ),
            ]
        );
    }

    #[test]
    fn history_round_trips_prunes_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("screen-time.json");
        let day = NaiveDate::from_ymd_opt(2026, 1, 3).unwrap();
        let mut history = History::default();
        for ago in 0..8 {
            history.record(
                day - Days::new(ago),
                "editor.exe".into(),
                &HashSet::new(),
                60,
            );
        }
        history.save(&file).unwrap();
        let mut restored: History = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        restored.prune(day);
        assert_eq!(restored.total(day - Days::new(7)), 0);
        assert_eq!(restored.apps(day - Days::new(6), day)[0].1.active, 420);
        History::default().save(&file).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "{}");
    }
}
