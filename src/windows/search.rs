use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW, GetLogicalDrives},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            WindowsProgramming::{DRIVE_FIXED, GetPrivateProfileStringW},
        },
        UI::Shell::{
            BHID_EnumItems, FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Documents,
            FOLDERID_Downloads, FOLDERID_Programs, IEnumShellItems, IShellItem,
            KF_FLAG_DONT_VERIFY, SHCreateItemFromParsingName, SHGetKnownFolderPath, SIGDN,
            SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
        },
    },
    core::{GUID, HSTRING, PCWSTR, PWSTR, w},
};

mod actions;
mod settings;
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

impl Kind {
    fn search_order(self) -> u8 {
        match self {
            Self::App => 0,
            Self::Folder => 2,
            Self::File => 3,
            Self::All => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub kind: Kind,
    pub name: String,
    pub path: PathBuf,
}

impl Hit {
    pub fn is_system_setting(&self) -> bool {
        self.system_setting_label().is_some()
    }

    pub fn system_setting_label(&self) -> Option<&'static str> {
        (self.kind == Kind::App)
            .then(|| settings::label(&self.path))
            .flatten()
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
        if settings::label(&path).is_some() {
            return (path, None);
        }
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

pub struct Results {
    pub scan_finished: bool,
    pub recent_count: usize,
    pub id: u64,
    pub hits: Vec<Hit>,
    pub busy: bool,
}

pub const LIMIT: usize = 60;
mod catalog;
use catalog::{Catalog, Source};
#[derive(Default)]
struct Directory {
    names: String,
    items: Vec<(usize, Option<Box<std::ffi::OsStr>>, Kind)>,
}

impl Directory {
    fn add(&mut self, name: std::ffi::OsString, kind: Kind) {
        let offset = self.names.len();
        let text = name.to_string_lossy();
        let spelling = if text.is_ascii() {
            self.names.push_str(&text);
            self.names[offset..].make_ascii_lowercase();
            self.names[offset..] != *text
        } else {
            query::append_folded(&mut self.names, text.chars());
            self.names[offset..] != *text || matches!(text, std::borrow::Cow::Owned(_))
        };
        self.items
            .push((offset, spelling.then(|| name.into_boxed_os_str()), kind));
        self.names.push('\0');
    }
}

#[derive(Default)]
struct Index {
    dirs: Catalog,
    roots: Vec<Hit>,
    building: bool,
}

enum Update {
    Directory(PathBuf, Directory),
    Root(Hit),
    Removed(PathBuf),
    Ready,
    Reset,
}

impl Index {
    fn apply(&mut self, update: Update) {
        match update {
            Update::Directory(dir, items) => {
                if let Err(error) = self.dirs.insert(dir, items) {
                    crate::diagnostic_error!("Could not index folder: {error}");
                }
            }
            Update::Removed(path) => {
                if let Err(error) = self.dirs.remove(path.clone()) {
                    crate::diagnostic_error!("Could not update index: {error}");
                }
                self.roots.retain(|root| root.path != path);
            }
            Update::Root(hit) => self.roots.push(hit),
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

mod query;
use query::{Query, matches_parent};

impl Request {
    // Installed apps come from the Shell catalogue. Disk copies remain files
    // in the overview; Apps and saved launches can still expose standalone games.
    fn result_kind(&self, kind: Kind, name: &str) -> Kind {
        if kind == Kind::File
            && (self.kind == Kind::App || self.query.is_empty())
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
        if cancelled() {
            return None;
        }
        let files = !self.query.is_empty();
        let query = Query::parse(&self.query);
        let parent = query.parent.as_deref();
        let mut terms = query.text.split_whitespace().collect::<Vec<_>>();
        if !query.glob {
            index.dirs.select_probe(&mut terms);
        }
        let probe = query.probe(&terms);
        let overview =
            self.kind == Kind::All && parent.is_none() && !query.filtered() && !query.glob;
        // Reserve independent shortlists so a broad app/settings match cannot
        // evict another section before we render the overview.
        let mut groups: [BTreeMap<_, _>; 3] = std::array::from_fn(|_| BTreeMap::new());
        let mut include = |kind: Kind, lower: &str, source: Source, path_match: bool| {
            let kind = match self.result_kind(kind, lower) {
                Kind::App if kind == Kind::File && !source.executable_spelling() => Kind::File,
                classified => classified,
            };
            if self.kind != Kind::All && self.kind != kind {
                return false;
            }
            let Some(cost) = (if path_match {
                query.accepts(lower, kind).then_some(950)
            } else {
                query.rank(lower, &terms, matches!(source, Source::Indexed(..)), kind)
            }) else {
                return false;
            };
            let depth = source.depth();
            let rank = cost + depth.min(24) * 4;
            let priority = if matches!(&source, Source::Existing(hit) if hit.is_system_setting()) {
                1
            } else {
                kind.search_order()
            };
            let group = if overview {
                priority.min(2) as usize
            } else {
                0
            };
            let limit = if overview { [4, 4, 8][group] } else { LIMIT };
            let best = &mut groups[group];
            if best.len() == limit {
                let ((p, r, n, _, _), _) = best.last_key_value().unwrap();
                if (priority, rank, lower) > (*p, *r, String::as_str(n)) {
                    return true;
                }
            }
            let hit = source.hit(kind);

            best.insert(
                (priority, rank, lower.to_owned(), depth, hit.path.clone()),
                hit,
            );
            if best.len() > limit {
                best.pop_last();
            }
            true
        };
        let mut found = false;
        if parent.is_none()
            && !query.folders_only
            && !query.filtered()
            && !query.glob
            && !terms.is_empty()
            && matches!(self.kind, Kind::App | Kind::All)
        {
            for hit in apps {
                if cancelled() {
                    return None;
                }
                found |= include(
                    hit.kind,
                    &settings::search_name(hit),
                    Source::Existing(hit),
                    false,
                );
            }
        }
        if files && (!terms.is_empty() || query.filtered()) && !self.query.contains('\0') {
            for hit in &index.roots {
                if let Some(filter) = parent
                    && !hit
                        .path
                        .parent()
                        .is_some_and(|p| matches_parent(&p.to_string_lossy(), filter))
                {
                    continue;
                }
                found |= include(
                    hit.kind,
                    &query::fold(&hit.name),
                    Source::Existing(hit),
                    false,
                );
            }
            let mut outcome = index
                .dirs
                .search(probe, parent, &cancelled, |kind, name, source| {
                    found |= include(kind, name, source, false);
                });
            if matches!(outcome, Ok(true))
                && !found
                && parent.is_none()
                && !query.glob
                && terms.len() > 1
            {
                outcome = index
                    .dirs
                    .search_paths(&terms, cancelled, |kind, name, source| {
                        include(kind, name, source, true);
                    });
            }
            match outcome {
                Ok(false) => return None,
                Ok(true) => {}
                Err(error) => {
                    crate::diagnostic_error!("Could not read index: {error}");
                    return Some(Results {
                        scan_finished: !index.building,
                        recent_count: 0,
                        id: self.id,
                        hits: groups.into_iter().flat_map(BTreeMap::into_values).collect(),
                        busy: false,
                    });
                }
            }
        }
        if files {
            // Re-rank only the bounded shortlist. Existing recents and pins
            // provide a preference signal without logging file usage or queries.
            let mut ordered = groups
                .into_iter()
                .flat_map(BTreeMap::into_iter)
                .collect::<Vec<_>>();
            if !self.recent.is_empty() || !self.favorites.is_empty() {
                ordered.sort_by_cached_key(|((priority, cost, ..), hit)| {
                    let bonus = if let Some(i) = self.recent.iter().position(|p| p == &hit.path) {
                        72 - 4 * i.min(11)
                    } else if self.favorites.contains(&hit.path) {
                        24
                    } else {
                        0
                    };
                    (*priority, *cost as isize - bonus as isize)
                });
            }
            return Some(Results {
                scan_finished: !index.building,
                recent_count: 0,
                id: self.id,
                hits: ordered.into_iter().map(|(_, hit)| hit).collect(),
                busy: index.building,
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
                .or_else(|| settings::saved_hit(path))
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
        })
    }
}

type Updates = crossbeam_channel::Sender<Update>;

// Cloud-backed and compressed directories can be reparse points without
// redirecting the path. Skip only name surrogates (links and junctions),
// which can form cycles or lead outside the selected locations.
fn descend(path: &Path, metadata: &fs::Metadata) -> bool {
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
        let Ok(handle) = FindFirstFileW(&HSTRING::from(path), &mut data) else {
            return false;
        };
        let _ = FindClose(handle);
    }
    data.dwReserved0 & NAME_SURROGATE == 0
}

fn scan(
    roots: &[PathBuf],
    changes: &Updates,
    pending: VecDeque<PathBuf>,
    recursive: bool,
    stop: &crossbeam_channel::Receiver<()>,
) -> bool {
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
            Err(_) => {
                if let Some(stack) = branch
                    && !stack.is_empty()
                {
                    branches.push_back(stack);
                }
                if changes.send(Update::Removed(dir)).is_err() {
                    return false;
                }
                continue;
            }
        };
        let mut items = Directory::default();
        for (i, entry) in entries.flatten().enumerate() {
            if i.is_multiple_of(256)
                && !matches!(stop.try_recv(), Err(crossbeam_channel::TryRecvError::Empty))
            {
                return false;
            }
            let Ok(m) = entry.metadata() else { continue };
            if recursive && m.is_dir() {
                let child = entry.path();
                if !roots.contains(&child) && descend(&child, &m) {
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
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // This thread only walks and refreshes directories. Queries keep normal priority.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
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
        if !root.is_dir() {
            continue;
        }
        selected.push(root);
    }
    // Retain explicitly selected nested roots for scan priority and direct
    // access, but avoid duplicate recursive notifications on the same tree.
    let mut watched: Vec<&Path> = Vec::new();
    let mut candidates = selected.iter().collect::<Vec<_>>();
    candidates.sort_by_key(|p| p.components().count());
    for root in candidates {
        if watched.iter().any(|parent| root.starts_with(parent)) {
            continue;
        }
        if let Ok(w) = &mut watcher {
            match w.watch(root, RecursiveMode::Recursive) {
                Ok(()) => watched.push(root),
                Err(error) => crate::diagnostic_error!("Live updates unavailable: {error}"),
            }
        }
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
        if !scan(&selected, &changes, selected.clone().into(), true, &stop)
            || changes.send(Update::Ready).is_err()
        {
            return;
        }
        loop {
            let first = crossbeam_channel::select! {
                recv(stop) -> _ => return,
                recv(events) -> result => match result {Ok(event)=>event,Err(_)=>return},
            };
            if !matches!(
                stop.recv_timeout(Duration::from_millis(40)),
                Err(crossbeam_channel::RecvTimeoutError::Timeout)
            ) {
                return;
            }
            let mut paths = HashSet::new();
            let mut refresh = false;
            for event in std::iter::once(first).chain(events.try_iter().take(8192)) {
                match event {
                    Ok(event) if !event.need_rescan() && event.kind != EventKind::Any => {
                        paths.extend(event.paths)
                    }
                    _ => refresh = true,
                }
            }
            // Consume the entire burst before restarting, including events
            // that preceded an overflow during the initial scan.
            if overflow.swap(false, Ordering::AcqRel) || refresh {
                if changes.send(Update::Reset).is_err() {
                    return;
                }
                continue 'refresh;
            }
            let mut parents = HashSet::new();
            let mut added = HashSet::new();
            for path in paths {
                if !selected.iter().any(|r| path.starts_with(r) && path != *r) {
                    continue;
                }
                if let Some(parent) = path.parent() {
                    parents.insert(parent.to_owned());
                }
                if fs::symlink_metadata(&path).is_ok_and(|m| descend(&path, &m)) {
                    added.insert(path);
                } else if changes.send(Update::Removed(path)).is_err() {
                    return;
                }
            }
            // A copied tree can generate an event for every descendant.
            // Rescan only its topmost directory and the changed parents outside it.
            let covered = |p: &Path| p.ancestors().any(|a| added.contains(a));
            parents.retain(|p| !covered(p));
            let trees = added
                .iter()
                .filter(|p| !p.ancestors().skip(1).any(|a| added.contains(a)))
                .cloned()
                .collect();
            if !scan(
                &selected,
                &changes,
                parents.into_iter().collect(),
                false,
                &stop,
            ) || !scan(&selected, &changes, trees, true, &stop)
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
    let mut apps = applications()
        .inspect_err(|error| crate::diagnostic_error!("Could not list installed apps: {error}"))
        .unwrap_or_default();
    apps.extend(settings::entries());
    if initialized {
        unsafe { CoUninitialize() };
    }
    let mut current: Option<Request> = None;
    let mut settings_updates = settings::start();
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
            Settings(Option<Vec<Hit>>),
            Change(Option<Update>),
            Refresh,
        }
        let input = crossbeam_channel::select_biased! {
            recv(requests) -> req => match req {
                Ok(req) => Input::Query(requests.try_iter().last().unwrap_or(req)),
                Err(_) => return,
            },
            recv(timeout) -> _ => Input::Refresh,
            recv(settings_updates) -> entries => Input::Settings(entries.ok()),
            recv(updates) -> change => Input::Change(change.ok()),
        };
        match input {
            Input::Settings(entries) => {
                settings_updates = crossbeam_channel::never();
                if let Some(entries) = entries.filter(|entries| !entries.is_empty()) {
                    apps.retain(|hit| !hit.is_system_setting());
                    apps.extend(entries);
                }
            }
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
                            crate::diagnostic_error!("Could not start scan: {error}");
                        }
                    }
                }
                current = Some(req);
            }
            Input::Refresh => {}
            Input::Change(update) => {
                let ready = matches!(update, Some(Update::Ready) | None);
                if let Some(update) = update {
                    index.apply(update);
                    if !index.building
                        && updates.is_empty()
                        && requests.is_empty()
                        && let Err(error) = index.dirs.compact_if_needed(|| !requests.is_empty())
                    {
                        crate::diagnostic_error!("Could not compact index: {error}");
                    }
                } else {
                    updates = crossbeam_channel::never();
                    if index.building {
                        crate::diagnostic_error!("Scan stopped unexpectedly");
                    }
                    index.building = false;
                }
                if !ready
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
        if let Some(result) = req.search(&apps, &index, || {
            !requests.is_empty() || results.is_closed()
        }) && results.try_send(result).is_err()
        {
            return;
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
        assert!(scan(
            &roots,
            &tx,
            roots.clone().into(),
            true,
            &crossbeam_channel::never()
        ));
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
            (Kind::All, 3, Kind::File),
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
    fn scan_completes_with_unavailable_locations_and_after_recovery() {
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
    fn indexed_filters_wildcards_and_app_initials() {
        let mut index = Index::default();
        let mut dir = Directory::default();
        for name in [
            "Résumé 1.PDF",
            "Résumé 12.pdf",
            "resume 1.txt",
            "Spring.jpg",
            "a.mp4",
            "photo.png",
            "Şarkı.mp3",
            "setup.exé",
            "Game.EXE",
        ] {
            dir.add(name.into(), Kind::File);
        }
        index.apply(Update::Directory(r"C:\Work\Notes".into(), dir));
        let apps = [Hit {
            kind: Kind::App,
            path: r"shell:AppsFolder\Editor".into(),
            name: "Visual Studio Code".into(),
        }];
        let find = |query: &str, kind| {
            let request = Request {
                kind,
                query: query.into(),
                id: 1,
                scan_id: 0,
                roots: vec![],
                favorites: vec![],
                recent: vec![],
            };
            let mut names = request
                .search(&apps, &index, || false)
                .unwrap()
                .hits
                .into_iter()
                .map(|hit| hit.name)
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        assert_eq!(find(r"Notes\RESUME ?.pdf", Kind::File), ["Résumé 1.PDF"]);
        assert_eq!(
            find("resume ext:pdf,txt -ext:txt", Kind::All),
            ["Résumé 1.PDF", "Résumé 12.pdf"]
        );
        assert_eq!(find("ext:jpg;png", Kind::File), ["Spring.jpg", "photo.png"]);
        assert_eq!(find("kind:video", Kind::All), ["a.mp4"]);
        assert_eq!(find("notes game", Kind::App), ["Game.EXE"]);
        assert_eq!(
            find("work notes spring ext:jpg", Kind::File),
            ["Spring.jpg"]
        );
        assert!(find("notes spring -ext:jpg", Kind::File).is_empty());
        assert!(find("work notes", Kind::File).is_empty());
        assert_eq!(find("sarki", Kind::All), ["Şarkı.mp3"]);
        assert_eq!(find("vsc", Kind::App), ["Visual Studio Code"]);
        assert_eq!(find("*", Kind::App), ["Game.EXE"]);
        assert_eq!(find("-ext:pdf", Kind::File).len(), 7);
        assert_eq!(find("???.???", Kind::File).len(), 0);
        assert_eq!(find("*.exe", Kind::App), ["Game.EXE"]);
        assert_eq!(find("*", Kind::File).len(), 9);
        assert!(find("*.jpg", Kind::Folder).is_empty());
    }

    #[test]
    fn qualified_paths_unicode_and_ranking() {
        let mut index = Index::default();
        let folder = PathBuf::from(r"C:\Work\Résumé 资料");
        for root in [folder.clone(), r"D:\OtherRésumé 资料".into()] {
            let mut dir = Directory::default();
            for name in [
                "report",
                "Report.PDF",
                "report draft.txt",
                "aReport.txt",
                "MY Report.txt",
                "📁 বাংলা 01.txt",
            ] {
                dir.add(name.into(), Kind::File);
            }
            dir.add("Report".into(), Kind::Folder);
            index.apply(Update::Directory(root, dir));
        }
        let results = |query: &str, kind| {
            Request {
                scan_id: 0,
                id: 1,
                roots: vec![],
                recent: vec![],
                favorites: vec![],
                kind,
                query: query.to_lowercase(),
            }
            .search(&[], &index, || false)
            .unwrap()
            .hits
        };
        let hits = results("RÉSUMÉ 资料/report", Kind::File);
        assert_eq!(
            hits.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
            [
                "report",
                "Report.PDF",
                "report draft.txt",
                "MY Report.txt",
                "aReport.txt"
            ]
        );
        assert!(hits.iter().all(|h| h.path.parent() == Some(&folder)));
        assert_eq!(
            results(r"c:\Work\Résumé 资料\01 বাংলা", Kind::All)[0].path,
            folder.join("📁 বাংলা 01.txt")
        );
        let folders = results(r"report\", Kind::All);
        assert_eq!(folders.len(), 2);
        assert!(folders.iter().all(|h| h.kind == Kind::Folder));
        assert!(results("report\0", Kind::All).is_empty());
    }

    #[test]
    fn live_subtree_moves_and_deletion_with_overlapping_roots() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("selected");
        fs::create_dir(&root).unwrap();
        let roots = vec![root.clone(), temp.path().to_owned()];
        let (tx, rx) = crossbeam_channel::bounded(16);
        let (shutdown, stop) = crossbeam_channel::bounded(0);
        let handle = std::thread::spawn(move || maintain(roots, tx, stop));
        let mut index = Index {
            building: true,
            ..Default::default()
        };
        let mut wait_for = |predicate: &dyn Fn(&Index) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = rx.recv_deadline(deadline).unwrap();
                index.apply(update);
                if predicate(&index) {
                    break;
                }
            }
        };
        wait_for(&|i| !i.building);
        let old = root.join("old");
        let new = root.join("new");
        let file = Path::new("nested/資料.txt");
        fs::create_dir_all(old.join("nested")).unwrap();
        fs::write(old.join(file), []).unwrap();
        wait_for(&|i| i.dirs.favorite(&old.join(file)).is_some());
        fs::rename(&old, &new).unwrap();
        wait_for(&|i| {
            i.dirs.favorite(&old.join(file)).is_none() && i.dirs.favorite(&new.join(file)).is_some()
        });
        fs::remove_file(new.join(file)).unwrap();
        fs::remove_dir(new.join("nested")).unwrap();
        fs::remove_dir(&new).unwrap();
        wait_for(&|i| i.dirs.favorite(&new.join(file)).is_none());
        drop(shutdown);
        drop(rx);
        handle.join().unwrap();
    }

    #[test]
    fn shutdown_interrupts_a_large_scan() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("one"), []).unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let (shutdown, stop) = crossbeam_channel::bounded(0);
        drop(shutdown);
        assert!(!scan(
            &[],
            &tx,
            VecDeque::from([root.path().to_owned()]),
            true,
            &stop
        ));
        assert!(rx.is_empty());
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
    fn environment_settings_rank_above_files_and_resolve_as_favorites() {
        let apps = settings::entries();
        let mut index = Index::default();
        let mut dir = Directory::default();
        dir.add("EnvironmentVariables".into(), Kind::Folder);
        dir.add("Environment.Variables.dll".into(), Kind::File);
        index.dirs.insert(r"C:\test".into(), dir).unwrap();
        let mut request = Request {
            scan_id: 0,
            id: 1,
            query: "enviro".into(),
            kind: Kind::All,
            roots: vec![],
            recent: vec![],
            favorites: vec![],
        };
        for query in ["enviro", "environment variable", "env vars", "path"] {
            request.query = query.into();
            let hits = request.search(&apps, &index, || false).unwrap().hits;
            assert!(hits.len() >= 2, "{query}");
            assert!(hits[..2].iter().all(Hit::is_system_setting), "{query}");
        }
        request.query.clear();
        request.favorites.push(apps[0].path.clone());
        assert_eq!(
            request.search(&apps, &index, || false).unwrap().hits,
            apps[..1]
        );
        // Old environment-variable pins still resolve after the full catalogue
        // replaces the initial two fallback rows.
        assert_eq!(
            request.search(&[], &index, || false).unwrap().hits,
            apps[..1]
        );
        request.query = "environment variable".into();
        request.kind = Kind::File;
        assert!(
            request
                .search(&apps, &index, || false)
                .unwrap()
                .hits
                .iter()
                .all(|h| !h.is_system_setting())
        );
    }

    #[test]
    fn apps_precede_settings_even_when_a_setting_was_opened_recently() {
        let mut apps = settings::entries();
        let setting = apps[0].path.clone();
        apps.push(Hit {
            kind: Kind::App,
            name: "Environment helper".into(),
            path: r"C:\helper.exe".into(),
        });
        let request = Request {
            scan_id: 0,
            id: 1,
            query: "environment".into(),
            kind: Kind::All,
            roots: vec![],
            recent: vec![setting],
            favorites: vec![],
        };
        let results = request.search(&apps, &Index::default(), || false).unwrap();
        assert_eq!(results.hits[0].path, apps[2].path);
        assert!(results.hits[1..].iter().all(Hit::is_system_setting));
    }

    #[test]
    fn type_groups_survive_shortlisting_and_recent_file_bonuses() {
        let apps = [Hit {
            kind: Kind::App,
            name: "Monthly report helper".into(),
            path: r"shell:AppsFolder\ReportHelper".into(),
        }];
        let root = PathBuf::from(r"C:\test");
        let mut dir = Directory::default();
        dir.add("ReportTool.exe".into(), Kind::File);
        dir.add("Report".into(), Kind::Folder);
        dir.add("Monthly report folder".into(), Kind::Folder);
        for i in 0..LIMIT + 20 {
            dir.add(format!("Report-{i:03}.txt").into(), Kind::File);
        }
        let mut index = Index::default();
        index.dirs.insert(root.clone(), dir).unwrap();
        let mut request = Request {
            scan_id: 0,
            id: 1,
            query: "report".into(),
            kind: Kind::All,
            roots: vec![],
            recent: vec![root.join("Report-000.txt")],
            favorites: vec![root.join("Report-001.txt")],
        };
        let hits = request.search(&apps, &index, || false).unwrap().hits;
        assert_eq!(hits.len(), 9);
        assert_eq!(hits[0].kind, Kind::App);
        assert!(hits[1..3].iter().all(|h| h.kind == Kind::Folder));
        assert!(hits[3..].iter().all(|h| h.kind == Kind::File));
        assert_eq!(hits[1].name, "Report", "relevance stays within each group");
        assert_eq!(
            hits[3].name, "Report-000.txt",
            "recent preference stays within files"
        );
        for kind in [Kind::App, Kind::Folder, Kind::File] {
            request.kind = kind;
            assert!(
                request
                    .search(&apps, &index, || false)
                    .unwrap()
                    .hits
                    .iter()
                    .all(|h| h.kind == kind)
            );
        }
    }

    #[test]
    fn overview_reserves_room_for_settings_and_files_after_many_apps() {
        let mut apps: Vec<_> = (0..80)
            .map(|i| Hit {
                kind: Kind::App,
                name: format!("Environment helper {i}"),
                path: format!("shell:AppsFolder\\Helper{i}").into(),
            })
            .collect();
        apps.extend(settings::entries());
        let mut directory = Directory::default();
        for i in 0..80 {
            directory.add(format!("environment-{i}.exe").into(), Kind::File);
        }
        directory.add("Environment folder".into(), Kind::Folder);
        let mut index = Index::default();
        index.dirs.insert(r"C:\test".into(), directory).unwrap();
        let mut request = Request {
            scan_id: 0,
            id: 1,
            query: "environment".into(),
            kind: Kind::All,
            roots: vec![],
            recent: vec![],
            favorites: vec![],
        };
        let hits = request.search(&apps, &index, || false).unwrap().hits;
        assert_eq!(hits.len(), 14);
        assert!(
            hits[..4]
                .iter()
                .all(|h| h.kind == Kind::App && !h.is_system_setting())
        );
        assert!(hits[4..6].iter().all(Hit::is_system_setting));
        assert_eq!(hits[6].kind, Kind::Folder);
        assert!(hits[7..].iter().all(|h| h.kind == Kind::File));
        request.kind = Kind::App;
        assert_eq!(
            request.search(&apps, &index, || false).unwrap().hits.len(),
            LIMIT
        );
        request.kind = Kind::File;
        assert_eq!(
            request.search(&apps, &index, || false).unwrap().hits.len(),
            LIMIT
        );
    }

    #[test]
    #[ignore = "Reads installed Windows app and settings catalogues"]
    fn installed_powershell_overview() {
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let mut apps = applications().unwrap();
        let names: Vec<_> = apps
            .iter()
            .filter(|h| query::fold(&h.name).contains("powershell"))
            .map(|h| h.name.clone())
            .collect();
        eprintln!("Installed PowerShell apps: {names:?}");
        assert!(!names.is_empty());
        apps.extend(
            settings::start()
                .recv_timeout(Duration::from_secs(30))
                .unwrap(),
        );
        let mut index = Index::default();
        for i in 0..40 {
            let mut directory = Directory::default();
            directory.add("powershell.exe".into(), Kind::File);
            directory.add("PowerShell".into(), Kind::Folder);
            index
                .dirs
                .insert(PathBuf::from(format!(r"C:\fixture\{i}")), directory)
                .unwrap();
        }
        let req = Request {
            scan_id: 0,
            id: 1,
            query: "powershell".into(),
            kind: Kind::All,
            roots: vec![],
            recent: vec![],
            favorites: vec![],
        };
        let results = req.search(&apps, &index, || false).unwrap();
        for h in &results.hits {
            eprintln!("{:?}: {}", h.kind, h.name);
        }
        assert!(results.hits.iter().any(Hit::is_system_setting));
        assert!(results.hits.iter().any(|h| h.kind == Kind::Folder));
        assert!(results.hits.len() <= 16);
        if initialized {
            unsafe { CoUninitialize() };
        }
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
