use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW, GetLogicalDrives},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            WindowsProgramming::{DRIVE_FIXED, GetPrivateProfileStringW},
        },
        UI::{
            Shell::{
                BHID_EnumItems, FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Documents,
                FOLDERID_Downloads, FOLDERID_Programs, IEnumShellItems, IShellItem,
                KF_FLAG_DONT_VERIFY, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
                SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SHGetKnownFolderPath, SIGDN,
                SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellExecuteExW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{GUID, HSTRING, PCWSTR, PWSTR, w},
};

mod actions;
use super::app_icons::{read_file_icon, read_icon_resource};
pub use actions::Action;

pub fn drives() -> Vec<PathBuf> {
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, letter)| PathBuf::from(format!("{letter}:\\")))
        .collect()
}

pub(super) fn shell_string(ptr: PWSTR) -> Option<String> {
    unsafe {
        let text = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        text.filter(|s| !s.is_empty())
    }
}

pub fn defaults() -> Vec<PathBuf> {
    [FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads]
        .into_iter()
        .filter_map(known_folder)
        .chain(drives().into_iter().filter(|root| unsafe {
            GetDriveTypeW(&HSTRING::from(root.as_os_str())) == DRIVE_FIXED
        }))
        .collect()
}

pub(super) fn known_folder(id: GUID) -> Option<PathBuf> {
    let path = unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None) }.ok()?;
    shell_string(path).map(PathBuf::from)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Ord, PartialOrd)]
pub enum Kind {
    #[default]
    All,
    App,
    File,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub kind: Kind,
    pub name: String,
    pub path: PathBuf,
}

impl Hit {
    fn launch(&self) -> windows::core::Result<()> {
        if self.kind == Kind::Folder {
            let root =
                std::env::var_os("SystemRoot").ok_or_else(windows::core::Error::from_win32)?;
            std::process::Command::new(PathBuf::from(root).join("explorer.exe"))
                .arg(&self.path)
                .spawn()
                .map_err(|_| windows::core::Error::from_win32())?;
            return Ok(());
        }
        let path = HSTRING::from(self.path.as_path());
        let mut launch = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpFile: windows::core::PCWSTR(path.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        unsafe { ShellExecuteExW(&mut launch) }
    }
}

fn applications() -> windows::core::Result<Vec<Hit>> {
    fn name(item: &IShellItem, form: SIGDN) -> Option<String> {
        shell_string(unsafe { item.GetDisplayName(form) }.ok()?)
    }
    let mut apps = Vec::new();
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut batch = [None];
            let mut count = 0;
            items.Next(&mut batch, Some(&mut count))?;
            let Some(item) = batch[0].take().filter(|_| count == 1) else {
                break;
            };
            if let (Some(title), Some(id)) = (
                name(&item, SIGDN_NORMALDISPLAY),
                name(&item, SIGDN_PARENTRELATIVEPARSING),
            ) {
                apps.push(Hit {
                    kind: Kind::App,
                    name: title,
                    path: PathBuf::from(format!(r"shell:AppsFolder\{id}")),
                });
            }
        }
    }
    Ok(apps)
}

pub fn app_icons(paths: Vec<PathBuf>) -> impl Iterator<Item = (PathBuf, Option<image::RgbaImage>)> {
    let mut shortcuts = None;
    paths.into_iter().map(move |path| {
        // AppsFolder can return a generic document icon for a URL shortcut.
        let shortcut_icon = path
            .to_str()
            .and_then(|path| path.strip_prefix(r"shell:AppsFolder\"))
            .filter(|id| id.contains("://"))
            .and_then(|url| {
                shortcuts
                    .get_or_insert_with(|| {
                        internet_shortcuts(
                            [FOLDERID_CommonPrograms, FOLDERID_Programs]
                                .into_iter()
                                .filter_map(known_folder)
                                .collect(),
                        )
                    })
                    .get(url)
            })
            .and_then(|(file, index)| read_icon_resource(file, *index));
        let icon = shortcut_icon.or_else(|| read_file_icon(&path));
        (path, icon)
    })
}

fn internet_shortcuts(mut directories: Vec<PathBuf>) -> HashMap<String, (PathBuf, i32)> {
    let mut icons = HashMap::new();
    while let Some(directory) = directories.pop() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if entry.metadata().is_ok_and(|metadata| {
                    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
                }) {
                    directories.push(path);
                }
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("url"))
                && let Some((url, icon)) = internet_shortcut_icon(&path)
            {
                icons.entry(url).or_insert(icon);
            }
        }
    }
    icons
}

fn internet_shortcut_icon(path: &Path) -> Option<(String, (PathBuf, i32))> {
    let filename = HSTRING::from(path);
    let property = |key: PCWSTR| {
        let mut value = [0u16; 4096];
        let len = unsafe {
            GetPrivateProfileStringW(
                w!("InternetShortcut"),
                key,
                PCWSTR::null(),
                Some(&mut value),
                &filename,
            )
        } as usize;
        (len > 0 && len < value.len() - 1).then(|| String::from_utf16_lossy(&value[..len]))
    };
    let url = property(w!("URL"))?;
    let file = path.parent()?.join(property(w!("IconFile"))?);
    let index = property(w!("IconIndex"))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    Some((url, (file, index)))
}

pub struct Request {
    // Keep this on every query so coalescing keystrokes cannot lose a re-scan.
    pub scan_id: u64,
    pub id: u64,
    pub query: String,
    pub kind: Kind,
    pub roots: Vec<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub favorites: Vec<PathBuf>,
}

// The OS can report a directory enumeration failure without naming the entry.
pub type ScanIssues = Arc<BTreeSet<(PathBuf, String)>>;

pub struct Results {
    pub scan_finished: bool,
    pub recent_count: usize,
    pub id: u64,
    pub hits: Vec<Hit>,
    pub busy: bool,
    pub issues: ScanIssues,
}

pub const LIMIT: usize = 60;
mod catalog;
use catalog::{Catalog, Source};
#[derive(Default)]
struct Directory {
    names: String,
    items: Vec<(usize, Box<std::ffi::OsStr>, Kind)>,
}

impl Directory {
    fn add(&mut self, name: std::ffi::OsString, kind: Kind) {
        let offset = self.names.len();
        self.names.push_str(&name.to_string_lossy().to_lowercase());
        self.items.push((offset, name.into_boxed_os_str(), kind));
        self.names.push('\0');
    }
}

#[derive(Default)]
struct Index {
    dirs: Catalog,
    roots: Vec<Hit>,
    issues: ScanIssues,
    building: bool,
}

// Match complete paths relative to the volume, never arbitrary user folder names.
fn windows_protected(path: &Path) -> bool {
    use std::path::Component;
    let mut parts = path.components();
    if !matches!(parts.next(), Some(Component::Prefix(_)))
        || parts.next() != Some(Component::RootDir)
    {
        return false;
    }
    let relative = parts
        .as_path()
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    let first = relative.split('\\').next().unwrap_or_default();
    matches!(
        first,
        "system volume information"
            | "$recycle.bin"
            | "recovery"
            | "config.msi"
            | "$windows.~bt"
            | "$windows.~ws"
            | "documents and settings"
    ) || matches!(
        relative.as_str(),
        "pagefile.sys" | "swapfile.sys" | "hiberfil.sys" | "dumpstack.log.tmp"
    ) || [
        r"program files\windowsapps",
        r"program files\modifiablewindowsapps",
        r"programdata\microsoft\windows defender",
        r"programdata\microsoft\crypto\rsa\machinekeys",
        r"windows\system32\config",
        r"windows\system32\sru",
        r"windows\system32\logfiles\wmi",
        r"windows\system32\winevt\logs",
        r"windows\serviceprofiles",
        r"windows\security",
        r"windows\system32\tasks",
        r"windows\winsxs\temp",
    ]
    .iter()
    .any(|prefix| Path::new(&relative).starts_with(prefix))
}

enum Update {
    Directory(PathBuf, Directory),
    Root(Hit),
    Removed(PathBuf),
    Skipped(PathBuf, &'static str, io::Error),
    Ready,
    Reset,
}

impl Index {
    fn apply(&mut self, update: Update) {
        match update {
            Update::Directory(dir, items) => {
                if let Err(error) = self.dirs.insert(dir, items) {
                    eprintln!("Could not index folder: {error}");
                }
            }
            Update::Removed(path) => {
                if let Err(error) = self.dirs.remove(path.clone()) {
                    eprintln!("Could not update index: {error}");
                }
                self.roots.retain(|root| root.path != path);
            }
            Update::Root(hit) => self.roots.push(hit),
            Update::Skipped(path, action, error) => {
                if error.kind() == io::ErrorKind::PermissionDenied && !windows_protected(&path) {
                    Arc::make_mut(&mut self.issues).insert((path, format!("{action}: {error}")));
                }
            }
            Update::Ready => {
                self.dirs.finish_scan();
                self.building = false;
            }
            Update::Reset => {
                *self = Self {
                    building: true,
                    ..Default::default()
                }
            }
        }
    }
}

impl Request {
    // Store executable names once as files. All and Apps expose launch actions,
    // while Files still offers file operations on the same path.
    fn result_kind(&self, kind: Kind, name: &str) -> Kind {
        if kind == Kind::File
            && self.kind != Kind::File
            && name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe"))
        {
            Kind::App
        } else {
            kind
        }
    }

    fn search(&self, apps: &[Hit], index: &Index, cancelled: impl Fn() -> bool) -> Option<Results> {
        let files = !self.query.is_empty();
        let terms = self.query.split_whitespace().collect::<Vec<_>>();
        let mut best = BTreeMap::new();
        let mut include = |kind: Kind, lower: &str, source: Source| {
            let kind = self.result_kind(kind, lower);
            if self.kind != Kind::All && self.kind != kind {
                return;
            }
            let rank = if lower == self.query {
                0
            } else if lower.starts_with(&self.query) {
                1
            } else if (terms.len() == 1 && matches!(source, Source::Indexed(..)))
                || terms.iter().all(|part| lower.contains(part))
            {
                2
            } else {
                return;
            };
            if best.len() == LIMIT {
                let ((r, k, n, _), _) = best.last_key_value().unwrap();
                if (rank, kind, lower) > (*r, *k, String::as_str(n)) {
                    return;
                }
            }
            let hit = source.hit(kind);
            best.insert((rank, kind, lower.to_owned(), hit.path.clone()), hit);
            if best.len() > LIMIT {
                best.pop_last();
            }
        };
        if !self.query.is_empty() && matches!(self.kind, Kind::App | Kind::All) {
            for hit in apps {
                include(hit.kind, &hit.name.to_lowercase(), Source::Existing(hit));
            }
        }
        if files && !terms.is_empty() {
            for hit in &index.roots {
                include(hit.kind, &hit.name.to_lowercase(), Source::Existing(hit));
            }
            match index.dirs.search(terms[0], cancelled, &mut include) {
                Ok(false) => return None,
                Ok(true) => {}
                Err(error) => {
                    eprintln!("Could not read index: {error}");
                    return Some(Results {
                        scan_finished: !index.building,
                        recent_count: 0,
                        id: self.id,
                        hits: best.into_values().collect(),
                        busy: false,
                        issues: index.issues.clone(),
                    });
                }
            }
        }
        if !self.query.is_empty() {
            return Some(Results {
                scan_finished: !index.building,
                recent_count: 0,
                id: self.id,
                hits: best.into_values().collect(),
                busy: files && index.building,
                issues: index.issues.clone(),
            });
        }
        // Resolve disk launches against the current index so removed locations
        // and deleted games disappear from both parts of the grid.
        let resolve = |path: &PathBuf| {
            let mut hit = apps
                .iter()
                .chain(&index.roots)
                .find(|h| &h.path == path)
                .cloned()
                .or_else(|| index.dirs.favorite(path))?;
            hit.kind = self.result_kind(hit.kind, &hit.name);
            Some(hit)
        };
        let mut hits = Vec::new();
        if matches!(self.kind, Kind::All | Kind::App) {
            hits.extend(
                self.recent
                    .iter()
                    .filter_map(resolve)
                    .filter(|hit| hit.kind == Kind::App),
            );
        }
        let recent_count = hits.len();
        for path in &self.favorites {
            if let Some(hit) = resolve(path)
                && (self.kind == Kind::All || self.kind == hit.kind)
            {
                hits.push(hit);
            }
        }
        Some(Results {
            scan_finished: !index.building,
            recent_count,
            id: self.id,
            hits,
            busy: false,
            issues: index.issues.clone(),
        })
    }
}

type Updates = crossbeam_channel::Sender<Update>;

// Cloud-backed and compressed directories can be reparse points without
// redirecting the path. Skip only name surrogates (links and junctions),
// which can form cycles or lead outside the selected locations.
fn descend(path: &Path, metadata: &fs::Metadata, changes: &Updates) -> bool {
    if !metadata.is_dir() {
        return false;
    }
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
        return true;
    }
    use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    const NAME_SURROGATE: u32 = 0x2000_0000;
    let mut data = WIN32_FIND_DATAW::default();
    unsafe {
        let handle = match FindFirstFileW(&HSTRING::from(path), &mut data) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = changes.send(Update::Skipped(
                    path.to_owned(),
                    "Could not inspect folder",
                    io::Error::from_raw_os_error(error.code().0 & 0xffff),
                ));
                return false;
            }
        };
        let _ = FindClose(handle);
    }
    data.dwReserved0 & NAME_SURROGATE == 0
}

fn scan(roots: &[PathBuf], changes: &Updates, pending: VecDeque<PathBuf>, recursive: bool) -> bool {
    // Visit each selected location, then rotate between top-level branches.
    // A large Windows or Steam tree cannot monopolize the initial scan.
    // Inside each branch keep a depth-first stack to limit memory use.
    let mut branches: VecDeque<Vec<PathBuf>> = VecDeque::new();
    let mut first = pending.into_iter();
    loop {
        let (dir, mut branch) = if let Some(root) = first.next() {
            (root, None)
        } else if let Some(mut stack) = branches.pop_front() {
            let dir = stack.pop().unwrap();
            (dir, Some(stack))
        } else {
            break;
        };
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) => {
                if let Some(stack) = branch
                    && !stack.is_empty()
                {
                    branches.push_back(stack);
                }
                if changes.send(Update::Removed(dir.clone())).is_err()
                    || changes
                        .send(Update::Skipped(dir, "Could not read folder", error))
                        .is_err()
                {
                    return false;
                }
                continue;
            }
        };
        let mut items = Directory::default();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    if changes
                        .send(Update::Skipped(
                            dir.clone(),
                            "Could not list an entry in this folder",
                            error,
                        ))
                        .is_err()
                    {
                        return false;
                    }
                    continue;
                }
            };
            let m = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) => {
                    if changes
                        .send(Update::Skipped(
                            entry.path(),
                            "Could not read item details",
                            error,
                        ))
                        .is_err()
                    {
                        return false;
                    }
                    continue;
                }
            };
            if recursive && m.is_dir() {
                let child = entry.path();
                if !roots.contains(&child) && descend(&child, &m, changes) {
                    if let Some(stack) = branch.as_mut() {
                        stack.push(child);
                    } else {
                        branches.push_back(vec![child]);
                    }
                }
            }
            items.add(
                entry.file_name(),
                if m.is_dir() { Kind::Folder } else { Kind::File },
            );
        }
        if let Some(stack) = branch
            && !stack.is_empty()
        {
            branches.push_back(stack);
        }
        if changes.send(Update::Directory(dir, items)).is_err() {
            return false;
        }
    }
    true
}

fn maintain(roots: Vec<PathBuf>, changes: Updates, stop: crossbeam_channel::Receiver<()>) {
    use notify::{EventKind, RecursiveMode, Watcher, event::ModifyKind};
    // Bound change bursts while an initial scan is still running. If events
    // overflow, request one fresh snapshot rather than silently losing changes.
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let (send, events) = crossbeam_channel::bounded(8192);
    let overflow = Arc::new(AtomicBool::new(false));
    let missed = overflow.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(e) = &event {
            let content_only = matches!(
                e.kind,
                EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Metadata(_))
                    | EventKind::Access(_)
            );
            if content_only && !e.need_rescan() {
                return;
            }
        }
        if send.try_send(event).is_err() {
            missed.store(true, Ordering::Release);
        }
    });
    let mut selected = Vec::new();
    for root in roots {
        if selected.contains(&root) {
            continue;
        }
        if !root.is_absolute() {
            continue;
        }
        match fs::metadata(&root) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => continue,
            Err(error) => {
                let _ = changes.send(Update::Skipped(root, "Could not open location", error));
                continue;
            }
        }
        if let Ok(w) = &mut watcher
            && let Err(error) = w.watch(&root, RecursiveMode::Recursive)
        {
            eprintln!("Live updates unavailable: {error}");
        }
        selected.push(root);
    }
    'refresh: loop {
        for root in &selected {
            if let Some(name) = root.file_name() {
                let _ = changes.send(Update::Root(Hit {
                    kind: Kind::Folder,
                    name: name.to_string_lossy().into_owned(),
                    path: root.clone(),
                }));
            }
        }
        if !scan(&selected, &changes, selected.clone().into(), true)
            || changes.send(Update::Ready).is_err()
        {
            return;
        }
        loop {
            let first = crossbeam_channel::select! {
                recv(stop) -> _ => return,
                recv(events) -> result => match result {Ok(event)=>event,Err(_)=>return},
            };
            std::thread::sleep(Duration::from_millis(75));
            let mut paths = HashSet::new();
            for event in std::iter::once(first).chain(events.try_iter().take(8192)) {
                let event = match event {
                    Ok(event) => event,
                    Err(error) => {
                        eprintln!("Live update failed: {error}");
                        continue;
                    }
                };
                if overflow.swap(false, Ordering::AcqRel)
                    || event.need_rescan()
                    || event.kind == EventKind::Any
                {
                    if changes.send(Update::Reset).is_err() {
                        return;
                    }
                    continue 'refresh;
                }
                paths.extend(event.paths);
            }
            let mut parents = HashSet::new();
            let mut added = VecDeque::new();
            for path in paths {
                if !selected.iter().any(|r| path.starts_with(r) && path != *r) {
                    continue;
                }
                if let Some(parent) = path.parent() {
                    parents.insert(parent.to_owned());
                }
                if fs::symlink_metadata(&path).is_ok_and(|m| descend(&path, &m, &changes)) {
                    added.push_back(path);
                } else if changes.send(Update::Removed(path)).is_err() {
                    return;
                }
            }
            if !scan(&selected, &changes, parents.into_iter().collect(), false)
                || !scan(&selected, &changes, added, true)
            {
                return;
            }
        }
    }
}

pub fn worker(
    requests: crossbeam_channel::Receiver<Request>,
    results: async_channel::Sender<Results>,
) {
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let apps =
        applications().inspect_err(|error| eprintln!("Could not list installed apps: {error}"));
    if initialized {
        unsafe { CoUninitialize() };
    }
    let mut current: Option<Request> = None;
    let mut index = Index::default();
    let mut updates = crossbeam_channel::never();
    let mut _stop = None;
    let mut last = Instant::now();
    let mut dirty = false;
    loop {
        // Keystrokes take priority. Only background index notifications are coalesced.
        const INTERVAL: Duration = Duration::from_millis(150);
        let timeout = if dirty {
            crossbeam_channel::at(last + INTERVAL)
        } else {
            crossbeam_channel::never()
        };
        enum Input {
            Query(Request),
            Change(Option<Update>),
            Refresh,
        }
        let input = crossbeam_channel::select_biased! {
            recv(requests) -> req => match req {
                Ok(req) => Input::Query(requests.try_iter().last().unwrap_or(req)),
                Err(_) => return,
            },
            recv(timeout) -> _ => Input::Refresh,
            recv(updates) -> change => Input::Change(change.ok()),
        };
        match input {
            Input::Query(req) => {
                if current
                    .as_ref()
                    .is_none_or(|old| old.scan_id != req.scan_id || old.roots != req.roots)
                {
                    // Dropping the receivers and shutdown handle retires the old scan
                    // and prevents late results from a removed location getting in.
                    index = Index::default();
                    updates = crossbeam_channel::never();
                    _stop = None;
                    if !req.roots.is_empty() {
                        let roots = req.roots.clone();
                        let (tx, rx) = crossbeam_channel::bounded(16);
                        let (shutdown, stop) = crossbeam_channel::bounded(0);
                        _stop = Some(shutdown);
                        updates = rx;
                        let started = std::thread::Builder::new()
                            .name("notch-index".into())
                            .spawn(move || maintain(roots, tx, stop));
                        index.building = started.is_ok();
                        if let Err(error) = started {
                            eprintln!("Could not start scan: {error}");
                        }
                    }
                }
                current = Some(req);
            }
            Input::Refresh => {}
            Input::Change(update) => {
                let ready = matches!(update, Some(Update::Ready) | None);
                let before = index.issues.len();
                if let Some(update) = update {
                    index.apply(update);
                    if !index.building && updates.is_empty() && requests.is_empty() {
                        if let Err(error) = index.dirs.compact_if_needed() {
                            eprintln!("Could not compact index: {error}");
                        }
                    }
                } else {
                    updates = crossbeam_channel::never();
                    if index.building {
                        eprintln!("Scan stopped unexpectedly");
                    }
                    index.building = false;
                }
                if !ready
                    && before == index.issues.len()
                    && current.as_ref().is_none_or(|r| {
                        r.query.is_empty()
                            && r.favorites.is_empty()
                            && !r.recent.iter().any(|path| path.is_absolute())
                    })
                {
                    continue;
                }
                dirty = true;
                if !ready && last.elapsed() < INTERVAL {
                    continue;
                }
            }
        }
        dirty = false;
        let Some(req) = &current else {
            continue;
        };
        if let Some(result) = req.search(apps.as_deref().unwrap_or_default(), &index, || {
            !requests.is_empty()
        }) {
            if results.try_send(result).is_err() {
                return;
            }
        }
        last = Instant::now();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internet_shortcuts_find_icons_by_launch_url() -> std::io::Result<()> {
        let programs = tempfile::tempdir()?;
        let games = programs.path().join("Games");
        fs::create_dir(&games)?;
        fs::write(
            games.join("Example.url"),
            "[InternetShortcut]\r\nURL=steam://rungameid/123\r\nIconFile=game.exe\r\nIconIndex=-23\r\n",
        )?;
        let icons = internet_shortcuts(vec![programs.path().into()]);
        assert_eq!(
            icons["steam://rungameid/123"],
            (games.join("game.exe"), -23)
        );
        Ok(())
    }

    #[test]
    fn drive_scan_finds_standalone_games_and_preserves_file_actions() -> std::io::Result<()> {
        let drive = tempfile::tempdir()?;
        let game = drive.path().join("Games/A Plague Tale Requiem");
        fs::create_dir_all(&game)?;
        let exe = game.join("APlagueTaleRequiem_x64.EXE");
        fs::write(&exe, [])?;
        fs::write(game.join("APlagueTaleRequiem_x64.exe.bak"), [])?;
        fs::create_dir(game.join("APlagueTale.exe"))?;
        let roots = vec![drive.path().to_owned()];
        let (tx, rx) = crossbeam_channel::unbounded();
        assert!(scan(&roots, &tx, roots.clone().into(), true));
        let mut index = Index::default();
        for change in rx.try_iter() {
            index.apply(change);
        }
        index.apply(Update::Ready);
        let mut request = Request {
            scan_id: 0,
            id: 1,
            query: "aplaguetale".into(),
            kind: Kind::App,
            roots,
            recent: vec![exe.clone()],
            favorites: vec![exe.clone()],
        };
        for (kind, count, exe_kind) in [
            (Kind::App, 1, Kind::App),
            (Kind::File, 2, Kind::File),
            (Kind::All, 3, Kind::App),
        ] {
            request.kind = kind;
            let hits = request.search(&[], &index, || false).unwrap().hits;
            assert_eq!(hits.len(), count);
            assert!(hits.iter().any(|h| h.path == exe && h.kind == exe_kind));
        }
        request.kind = Kind::App;
        request.query.clear();
        let grid = request.search(&[], &index, || false).unwrap();
        assert_eq!(grid.recent_count, 1);
        assert_eq!(grid.hits.len(), 2);
        index.apply(Update::Removed(game));
        assert!(
            request
                .search(&[], &index, || false)
                .unwrap()
                .hits
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn only_permission_denials_outside_protected_locations_are_listed() {
        let mut index = Index::default();
        for path in [
            r"C:\System Volume Information\tracking.log",
            r"D:\$RECYCLE.BIN\private",
            r"C:\Program Files\WindowsApps\app",
            r"C:\Windows\System32\CONFIG\SAM",
            r"C:\pagefile.sys",
            r"D:\Projects\Recovery\file.txt",
            r"D:\Projects\private",
        ] {
            index.apply(Update::Skipped(
                path.into(),
                "Read",
                io::Error::from_raw_os_error(5),
            ));
        }
        index.apply(Update::Skipped(
            r"D:\Missing".into(),
            "Read",
            io::Error::from_raw_os_error(2),
        ));
        assert_eq!(index.issues.len(), 2);
        assert!(
            index
                .issues
                .iter()
                .all(|(path, _)| path.starts_with(r"D:\Projects"))
        );
        index.apply(Update::Reset);
        assert!(index.issues.is_empty());
    }

    #[test]
    fn unavailable_and_invalid_locations_are_not_permission_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let file = dir.path().join("file.txt");
        fs::write(&file, "").unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let (send, results) = async_channel::unbounded();
        let worker = std::thread::spawn(move || worker(rx, send));
        for id in 0..=1 {
            if id == 1 {
                fs::create_dir(&missing).unwrap();
                fs::remove_file(&file).unwrap();
                fs::create_dir(&file).unwrap();
            }
            tx.send(Request {
                scan_id: id,
                id,
                roots: vec![missing.clone(), file.clone()],
                query: String::new(),
                kind: Kind::All,
                recent: vec![],
                favorites: vec![],
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                assert!(Instant::now() < deadline);
                let Ok(result) = results.try_recv() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                if result.id != id || !result.scan_finished {
                    continue;
                }
                assert!(result.issues.is_empty());
                break;
            }
        }
        drop(tx);
        worker.join().unwrap();
    }

    #[test]
    fn manual_rescan_rebuilds_unchanged_roots_even_with_an_empty_query() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let (send, results) = async_channel::unbounded();
        let worker = std::thread::spawn(move || worker(rx, send));
        for scan_id in 0..=1 {
            tx.send(Request {
                scan_id,
                id: scan_id,
                roots: vec![dir.path().to_owned()],
                query: String::new(),
                kind: Kind::App,
                recent: vec![],
                favorites: vec![],
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut started = false;
            loop {
                assert!(Instant::now() < deadline);
                if let Ok(result) = results.try_recv() {
                    if result.id != scan_id {
                        continue;
                    }
                    if result.scan_finished {
                        assert!(started, "expected a fresh scan for unchanged locations");
                        break;
                    }
                    started = true;
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
        drop(tx);
        worker.join().unwrap();
    }

    #[test]
    fn changing_locations_discards_previous_hits() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let (send, results) = async_channel::unbounded();
        let worker = std::thread::spawn(move || worker(rx, send));
        for id in 1..=2 {
            let root = dir.path().join(format!("location{id}"));
            fs::create_dir(&root).unwrap();
            let file = root.join("needle.txt");
            fs::write(&file, "").unwrap();
            tx.send(Request {
                scan_id: 0,
                id,
                query: "needle".into(),
                kind: Kind::File,
                recent: vec![],
                favorites: vec![],
                roots: vec![root],
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                assert!(Instant::now() < deadline);
                if let Ok(result) = results.try_recv() {
                    if result.id == id && !result.busy {
                        assert_eq!(result.hits.len(), 1);
                        assert_eq!(result.hits[0].path, file);
                        break;
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
        drop(tx);
        worker.join().unwrap();
    }

    #[test]
    fn large_index_search() {
        let mut index = Index::default();
        for folder in 0..2000 {
            let mut dir = Directory::default();
            for file in 0..100 {
                dir.add(format!("sample-{folder}-{file}.pdf").into(), Kind::File);
            }
            index
                .dirs
                .insert(PathBuf::from(format!("folder-{folder}")), dir)
                .unwrap();
        }
        for query in ["sample-1912-98.pdf", "912-", "s"] {
            let req = Request {
                scan_id: 0,
                id: 1,
                query: query.into(),
                kind: Kind::File,
                recent: vec![],
                favorites: vec![],
                roots: vec![],
            };
            let result = req.search(&[], &index, || false).unwrap();
            assert_eq!(
                result.hits.len(),
                if query.ends_with(".pdf") { 1 } else { LIMIT }
            );
        }
    }

    #[test]
    fn empty_search_resolves_recents_and_pins_and_typing_restores_ranked_apps() {
        let apps = ["Calculator", "Calendar"].map(|name| Hit {
            name: name.into(),
            path: PathBuf::from(name),
            kind: Kind::App,
        });
        let mut request = Request {
            scan_id: 0,
            id: 1,
            kind: Kind::All,
            query: String::new(),
            roots: vec![],
            recent: vec![],
            favorites: vec![],
        };
        let index = Index::default();
        let results = |r: &Request| r.search(&apps, &index, || false).unwrap().hits;
        assert!(results(&request).is_empty());
        request.favorites.push(apps[1].path.clone());
        assert_eq!(results(&request), apps[1..]);
        request.recent = vec!["missing".into(), apps[0].path.clone(), apps[1].path.clone()];
        let both = request.search(&apps, &index, || false).unwrap();
        assert_eq!(both.recent_count, 2);
        assert_eq!(&both.hits[..2], &apps);
        assert_eq!(both.hits[2], apps[1]);
        request.query = "cal".into();
        assert_eq!(results(&request), apps);
        request.query.clear();
        request.kind = Kind::Folder;
        assert!(results(&request).is_empty());
    }

    #[test]
    fn scope_filters_ranking_and_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Reports");
        fs::create_dir_all(root.join("Report folder")).unwrap();
        fs::write(root.join("Report folder").join("March report.pdf"), "").unwrap();
        let single = dir.path().join("report.txt");
        fs::write(&single, "").unwrap();
        fs::write(dir.path().join("report outside.txt"), "").unwrap();
        let apps = [Hit {
            kind: Kind::App,
            name: "Report".into(),
            path: "shell:AppsFolder\\Reports".into(),
        }];
        let mut request = Request {
            scan_id: 0,
            id: 3,
            query: "report".into(),
            kind: Kind::All,
            recent: vec![],
            favorites: vec![],
            roots: vec![root.clone(), single, root],
        };
        let (tx, rx) = crossbeam_channel::bounded(64);
        let (_shutdown, stop) = crossbeam_channel::bounded(0);
        let roots = request.roots.clone();
        std::thread::spawn(move || maintain(roots, tx, stop));
        let mut index = Index::default();
        loop {
            let change = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            if matches!(change, Update::Ready) {
                break;
            }
            index.apply(change);
        }
        for (kind, count) in [
            (Kind::All, 4),
            (Kind::File, 1),
            (Kind::Folder, 2),
            (Kind::App, 1),
        ] {
            request.kind = kind;
            let hits = request.search(&apps, &index, || false).unwrap().hits;
            assert_eq!(hits.len(), count);
            assert!(hits.iter().all(|h| kind == Kind::All || h.kind == kind));
            if kind == Kind::All {
                assert_eq!(hits[0].name, "Report");
            }
        }
        request.kind = Kind::Folder;
        request.favorites = vec![
            dir.path().join("not indexed"),
            request.roots[0].join("Report folder"),
        ];
        request.query.clear();
        let pinned = request.search(&apps, &index, || false).unwrap();
        assert_eq!(pinned.hits.len(), 1);
        assert_eq!(pinned.hits[0].name, "Report folder");
        request.query = "report".into();
        let filtered = request.search(&apps, &index, || false).unwrap();
        assert_eq!(filtered.hits.len(), 2);
        assert_eq!(filtered.hits[0].name, "Report folder");
        request.kind = Kind::File;
        assert!(request.search(&apps, &index, || true).is_none());
        request.query = "report march".into();
        assert_eq!(
            request.search(&apps, &index, || false).unwrap().hits.len(),
            1
        );
        fs::rename(
            request.roots[0].join("Report folder/March report.pdf"),
            request.roots[0].join("Report folder/April report.pdf"),
        )
        .unwrap();
        request.query = "april".into();
        while request
            .search(&apps, &index, || false)
            .unwrap()
            .hits
            .is_empty()
        {
            index.apply(rx.recv_timeout(Duration::from_secs(5)).unwrap());
        }
        request.query = "march".into();
        assert!(
            request
                .search(&apps, &index, || false)
                .unwrap()
                .hits
                .is_empty()
        );
    }
}
