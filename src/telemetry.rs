//! Opt-in, bounded diagnostic reports. Never pass formatted runtime data here.
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    fs, io,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::Win32::System::Com::CoCreateGuid;

const LIMIT: usize = 32;
const MAX_FILE: u64 = 128 * 1024;
const ENDPOINT: &str = "https://hexnotch-feedback.siabulhassan.workers.dev/telemetry";
static COLLECTOR: OnceLock<Arc<Collector>> = OnceLock::new();

/// Preserve full stderr locally; upload only the static category and source site.
#[macro_export]
macro_rules! diagnostic_error {
    ($template:literal $(, $arg:expr)* $(,)?) => {{
        std::eprintln!($template $(, $arg)*);
        $crate::telemetry::record($template, concat!(file!(), ":", line!()));
    }};
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Event {
    id: String,
    version: String,
    occurred_at: u64,
    category: String,
    source: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Store {
    history: VecDeque<Event>,
    pending: VecDeque<Event>,
}

struct State {
    enabled: bool,
    generation: u64,
    store: Store,
    seen: HashSet<String>,
}

struct Collector {
    state: Mutex<State>,
    wake: Condvar,
    file: Option<PathBuf>,
    started: OnceLock<()>,
}

fn category(template: &str) -> String {
    // Only compile-time text before the first interpolation is retained.
    template
        .split('{')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_end_matches([':', ' '])
        .chars()
        .take(160)
        .collect()
}

impl Store {
    fn load(file: &std::path::Path) -> Self {
        let Ok(file) = fs::File::open(file) else {
            return Self::default();
        };
        if file
            .metadata()
            .map_or(true, |metadata| metadata.len() > MAX_FILE)
        {
            return Self::default();
        }
        let Ok(store) = serde_json::from_reader::<_, Self>(file) else {
            return Self::default();
        };
        if store.history.len() > LIMIT || store.pending.len() > LIMIT {
            return Self::default();
        }
        store
    }

    fn push(&mut self, event: Event) {
        if self.history.len() == LIMIT {
            self.history.pop_front();
        }
        self.history.push_back(event.clone());
        if self.pending.len() == LIMIT {
            self.pending.pop_front();
        }
        self.pending.push_back(event);
    }
}

impl Collector {
    fn persist(&self, state: &State) -> io::Result<()> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| io::Error::other("App data unavailable"))?;
        if !state.enabled {
            let mut failure = None;
            for path in [file.clone(), file.with_extension("tmp")] {
                if let Err(error) = fs::remove_file(path)
                    && error.kind() != io::ErrorKind::NotFound
                {
                    failure = Some(error);
                }
            }
            return failure.map_or(Ok(()), Err);
        }
        fs::create_dir_all(file.parent().unwrap())?;
        let temp = file.with_extension("tmp");
        let result = fs::write(&temp, serde_json::to_vec_pretty(&state.store)?)
            .and_then(|()| fs::rename(&temp, file));
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }

    fn start(self: &Arc<Self>) {
        self.started.get_or_init(|| {
            let collector = self.clone();
            // No polling when disabled or when the queue is empty.
            if let Err(error) = std::thread::Builder::new()
                .name("diagnostics".into())
                .spawn(move || collector.run())
            {
                std::eprintln!("Could not start diagnostics: {error}");
            }
        });
    }

    fn run(&self) {
        let mut next_attempt = std::time::Instant::now();
        loop {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            while !state.enabled || state.store.pending.is_empty() {
                state = match self.wake.wait(state) {
                    Ok(state) => state,
                    Err(_) => return,
                };
            }
            let delay = next_attempt.saturating_duration_since(std::time::Instant::now());
            if !delay.is_zero() {
                let _ = self.wake.wait_timeout(state, delay);
                continue;
            }
            let event = state.store.pending.front().unwrap().clone();
            let generation = state.generation;
            drop(state);
            // Recheck consent immediately before starting a request. A request already
            // in flight may finish after opt-out; it is never retried after opt-out.
            if !self
                .state
                .lock()
                .is_ok_and(|s| s.enabled && s.generation == generation)
            {
                continue;
            }
            let sent = send(&event);
            next_attempt = std::time::Instant::now() + Duration::from_secs(60);
            if sent
                && let Ok(mut state) = self.state.lock()
                && state.enabled
                && state.generation == generation
            {
                state.store.pending.retain(|pending| pending.id != event.id);
                let _ = self.persist(&state);
            }
        }
    }
}

fn send(event: &Event) -> bool {
    let endpoint = option_env!("HEXNOTCH_TELEMETRY_URL")
        .filter(|url| url.starts_with("https://"))
        .unwrap_or(ENDPOINT);
    let Ok(body) = serde_json::to_vec(event) else {
        return false;
    };
    crate::update::agent(Duration::from_secs(15), 0)
        .post(endpoint)
        .header("Content-Type", "application/json")
        .header("Idempotency-Key", &event.id)
        .send(body.as_slice())
        .is_ok_and(|response| response.status() == 202)
}

pub fn init(enabled: bool) {
    let file =
        crate::appearance::settings_directory().map(|path| path.join("diagnostics/errors.json"));
    let store = if enabled {
        file.as_deref().map(Store::load).unwrap_or_default()
    } else {
        Store::default()
    };
    let collector = Arc::new(Collector {
        state: Mutex::new(State {
            enabled,
            generation: 0,
            store,
            seen: HashSet::new(),
        }),
        wake: Condvar::new(),
        file,
        started: OnceLock::new(),
    });
    if COLLECTOR.set(collector.clone()).is_err() {
        return;
    }
    if enabled {
        collector.start();
    } else if let Ok(state) = collector.state.lock() {
        let _ = collector.persist(&state);
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(location) = info.location() {
            record(
                "Rust panic (message omitted)",
                &format!("{}:{}", location.file(), location.line()),
            );
        }
        previous(info);
    }));
}

/// Disabling clears queued reports and the bounded local history.
pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let Some(collector) = COLLECTOR.get() else {
        return Err(io::Error::other("Diagnostics not initialized"));
    };
    let mut state = collector
        .state
        .lock()
        .map_err(|_| io::Error::other("Diagnostics unavailable"))?;
    state.enabled = enabled;
    state.generation += 1;
    if !enabled {
        state.store = Store::default();
        state.seen.clear();
    }
    let result = collector.persist(&state);
    drop(state);
    if enabled {
        collector.start();
    }
    collector.wake.notify_one();
    result
}

pub fn record(template: &'static str, source: &str) {
    if let Some(collector) = COLLECTOR.get() {
        collector.record(template, source);
    }
}

impl Collector {
    fn record(&self, template: &'static str, source: &str) {
        // A panic may occur while diagnostics is locked. Never deadlock its hook.
        let Ok(mut state) = self.state.try_lock() else {
            return;
        };
        if !state.enabled || state.seen.len() >= LIMIT || !state.seen.insert(source.to_owned()) {
            return;
        }
        let category = category(template);
        if category.is_empty() {
            return;
        }
        // file!() / panic locations can be absolute in dependency builds. Keep only
        // a repository-relative src path, or the final filename for dependencies.
        let normalized = source.replace('\\', "/");
        let source = normalized
            .rfind("/src/")
            .map(|index| &normalized[index + 1..])
            .unwrap_or_else(|| {
                if normalized.starts_with("src/") {
                    &normalized
                } else {
                    normalized.rsplit('/').next().unwrap_or("unknown")
                }
            });
        let Ok(id) = (unsafe { CoCreateGuid() }) else {
            return;
        };
        state.store.push(Event {
            id: format!("{:032x}", id.to_u128()),
            version: crate::update::CURRENT_VERSION.into(),
            occurred_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            category,
            source: source.chars().take(200).collect(),
        });
        // Persist before waking the sender so panic reports survive process exit.
        let _ = self.persist(&state);
        self.wake.notify_one();
    }
}

pub fn open_logs() -> io::Result<()> {
    let path = crate::appearance::settings_directory()
        .ok_or_else(|| io::Error::other("App data unavailable"))?
        .join("diagnostics");
    fs::create_dir_all(&path)?;
    std::process::Command::new("explorer.exe")
        .arg(path)
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_gates_collection_and_runtime_values_are_not_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("errors.json");
        let collector = Collector {
            state: Mutex::new(State {
                enabled: false,
                generation: 0,
                store: Store::default(),
                seen: HashSet::new(),
            }),
            wake: Condvar::new(),
            file: Some(file.clone()),
            started: OnceLock::new(),
        };
        collector.record(
            "Could not read: {private_path}",
            r"C:\Users\PrivateName\project\src\main.rs:1",
        );
        assert!(!file.exists());
        assert!(collector.state.lock().unwrap().store.pending.is_empty());
        collector.state.lock().unwrap().enabled = true;
        for _ in 0..3 {
            collector.record(
                "Could not read: {private_path}",
                r"C:\Users\PrivateName\project\src\main.rs:1",
            );
        }
        let stored = fs::read_to_string(&file).unwrap();
        assert!(!stored.contains("PrivateName"));
        assert!(!stored.contains("private_path"));
        let store = Store::load(&file);
        assert_eq!(store.pending.len(), 1);
        assert_eq!(store.pending[0].source, "src/main.rs:1");
        assert_eq!(store.pending[0].category, "Could not read");
    }

    #[test]
    fn formatted_error_values_are_never_collected() {
        assert_eq!(
            category("Could not index folder: {error}"),
            "Could not index folder"
        );
        assert_eq!(
            category("Could not set brightness for {}"),
            "Could not set brightness for"
        );
        assert_eq!(
            category("Failed to update window region"),
            "Failed to update window region"
        );
    }

    fn event(index: usize) -> Event {
        Event {
            id: format!("{index:032x}"),
            version: "1.7.0".into(),
            occurred_at: 1,
            category: "Test error".into(),
            source: "src/main.rs:1".into(),
        }
    }

    #[test]
    fn bounded_outbox_and_history_survive_restart_and_opt_out_deletes_them() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("errors.json");
        let mut store = Store::default();
        for index in 0..100 {
            store.push(event(index));
        }
        assert_eq!(store.history.len(), LIMIT);
        assert_eq!(store.pending.front().unwrap().id, format!("{:032x}", 68));
        let collector = Collector {
            state: Mutex::new(State {
                enabled: true,
                generation: 0,
                store,
                seen: HashSet::new(),
            }),
            wake: Condvar::new(),
            file: Some(file.clone()),
            started: OnceLock::new(),
        };
        let mut state = collector.state.lock().unwrap();
        collector.persist(&state).unwrap();
        assert_eq!(Store::load(&file).pending.len(), LIMIT);
        state.enabled = false;
        state.store = Store::default();
        fs::write(file.with_extension("tmp"), "interrupted write").unwrap();
        collector.persist(&state).unwrap();
        assert!(!file.with_extension("tmp").exists());
        assert!(!file.exists());
        assert!(Store::load(&file).pending.is_empty());
    }
}
