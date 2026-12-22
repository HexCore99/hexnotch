//! Windows' localized settings catalogue and installed Control Panel applets.
use super::{Hit, Kind, query};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::OnceLock,
};
use windows::{
    Win32::{
        Globalization::GetUserDefaultUILanguage,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
        },
        UI::Shell::{
            AO_NONE, ApplicationActivationManager, BHID_EnumItems, IApplicationActivationManager,
            IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SHLoadIndirectString,
            SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
        },
    },
    core::{Error, HSTRING, PCWSTR, w},
};

const SYSTEM: &str = "winotch-settings:environment-system";
const ACCOUNT: &str = "winotch-settings:environment-account";
const SETTINGS_APP: &str =
    "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
static CATALOG: OnceLock<Catalog> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum Launch {
    Page(String),
    Control(String),
    Command(String),
    Shell(String),
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    identity: String,
    name: String,
    keywords: String,
    launch: Launch,
    #[serde(skip)]
    search: String,
}
#[derive(Serialize, Deserialize)]
struct Cache {
    version: u32,
    key: String,
    entries: Vec<Entry>,
}
struct Catalog {
    entries: Vec<Entry>,
    paths: HashMap<PathBuf, usize>,
}
impl Catalog {
    fn new(mut entries: Vec<Entry>) -> Self {
        let paths = entries
            .iter_mut()
            .enumerate()
            .map(|(index, entry)| {
                entry.search = query::fold(
                    format!("{} {}", entry.name, entry.keywords.replace(';', " ")).trim(),
                );
                let mut hash = Sha256::new();
                hash.update(entry.identity.as_bytes());
                hash.update(serde_json::to_vec(&entry.launch).expect("serializable launch"));
                (
                    PathBuf::from(format!("winotch-settings:catalog/{:x}", hash.finalize())),
                    index,
                )
            })
            .collect();
        Self { entries, paths }
    }
    fn hits(&self) -> Vec<Hit> {
        self.paths
            .iter()
            .map(|(path, &i)| Hit {
                kind: Kind::App,
                name: self.entries[i].name.clone(),
                path: path.clone(),
            })
            .collect()
    }
    fn entry(&self, path: &Path) -> Option<&Entry> {
        self.entries.get(*self.paths.get(path)?)
    }
}
fn resolve(reference: &str) -> Option<String> {
    if !reference.starts_with('@') {
        return (!reference.is_empty()).then(|| reference.to_owned());
    }
    let mut text = [0_u16; 4096];
    unsafe { SHLoadIndirectString(&HSTRING::from(reference), &mut text, None) }.ok()?;
    let value = String::from_utf16(&text[..text.iter().position(|&c| c == 0)?]).ok()?;
    (!value.is_empty() && !value.starts_with('@')).then_some(value)
}
// Preserve existing favorites, and offer these targets while the first catalogue loads.
pub(super) fn entries() -> Vec<Hit> {
    [
        (
            SYSTEM,
            "@shell32.dll,-24266",
            "Edit the system environment variables",
        ),
        (
            ACCOUNT,
            "@shell32.dll,-24265",
            "Edit environment variables for your account",
        ),
    ]
    .into_iter()
    .map(|(path, reference, fallback)| Hit {
        kind: Kind::App,
        name: resolve(reference).unwrap_or_else(|| fallback.into()),
        path: path.into(),
    })
    .collect()
}
fn legacy(path: &Path) -> Option<Launch> {
    match path.to_str()? {
        SYSTEM => Some(Launch::Command(
            "%windir%\\system32\\SystemPropertiesAdvanced.exe".into(),
        )),
        ACCOUNT => Some(Launch::Command(
            "%windir%\\system32\\rundll32.exe sysdm.cpl,EditEnvironmentVariables".into(),
        )),
        _ => None,
    }
}
pub(super) fn saved_hit(path: &Path) -> Option<Hit> {
    legacy(path)?;
    entries().into_iter().find(|hit| hit.path == path)
}
pub(super) fn target(path: &Path) -> Option<Launch> {
    legacy(path).or_else(|| Some(CATALOG.get()?.entry(path)?.launch.clone()))
}
pub(super) fn label(path: &Path) -> Option<&'static str> {
    if matches!(path.to_str(), Some(SYSTEM | ACCOUNT)) {
        return Some("Control Panel");
    }
    Some(match &CATALOG.get()?.entry(path)?.launch {
        Launch::Page(_) => "Settings",
        Launch::Shell(uri) if uri.starts_with("ms-settings:") => "Settings",
        _ => "Control Panel",
    })
}
pub(super) fn search_name(hit: &Hit) -> std::borrow::Cow<'_, str> {
    if let Some(entry) = CATALOG.get().and_then(|c| c.entry(&hit.path)) {
        entry.search.as_str().into()
    } else if matches!(hit.path.to_str(), Some(SYSTEM | ACCOUNT)) {
        query::fold(&format!("{} environment variables env vars path", hit.name)).into()
    } else {
        query::fold(&hit.name).into()
    }
}
fn classify(page: Option<&str>, link: Option<&str>) -> Option<Launch> {
    if let Some(link) =
        link.filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control() || c == '"'))
    {
        let lower = link.to_ascii_lowercase();
        if lower.contains(".exe") {
            return Some(Launch::Command(link.into()));
        }
        if lower.starts_with("shell:")
            || lower.starts_with("ms-settings:")
            || lower.starts_with("ms-contact-support:")
        {
            return Some(Launch::Shell(link.into()));
        }
        let name = link.split('\\').next()?;
        return (name.starts_with("Microsoft.")
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'))
        .then(|| Launch::Control(link.into()));
    }
    page.filter(|p| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
    .map(|p| Launch::Page(p.into()))
}
fn parse(xml: &str, resolve: &mut impl FnMut(&str) -> Option<String>) -> Vec<Entry> {
    let Ok(document) = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')) else {
        return vec![];
    };
    let mut entries = Vec::new();
    for item in document
        .descendants()
        .filter(|n| n.has_tag_name("SearchableContent"))
    {
        let text = |tag: &str| {
            item.descendants()
                .find(|n| n.has_tag_name(tag))
                .and_then(|n| n.text())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let page = item
            .descendants()
            .find(|n| n.has_tag_name("Path"))
            .and_then(|path| path.children().find(|n| n.has_tag_name("Node")))
            .filter(|node| node.attribute("Type") == Some("Page"))
            .and_then(|n| n.text())
            .map(str::trim)
            .or_else(|| text("PageID"));
        let Some(launch) = classify(page, text("DeepLink")) else {
            continue;
        };
        let Some(name) = text("Description").and_then(&mut *resolve) else {
            continue;
        };
        let mut keywords = Vec::new();
        for field in ["HighKeywords", "Keywords"].into_iter().filter_map(text) {
            if let Some(joined) = field.strip_prefix("@@") {
                keywords.extend(
                    joined
                        .split('@')
                        .filter(|p| !p.is_empty())
                        .filter_map(|p| resolve(&format!("@{p}"))),
                );
            } else if let Some(value) = resolve(field) {
                keywords.push(value);
            }
        }
        entries.push(Entry {
            identity: text("Description").unwrap_or_default().to_owned(),
            name,
            keywords: keywords.join(";"),
            launch,
            search: String::new(),
        });
    }
    entries
}
fn control_panel() -> windows::core::Result<Vec<Entry>> {
    let folder: IShellItem =
        unsafe { SHCreateItemFromParsingName(w!("shell:ControlPanelFolder"), None) }?;
    let items: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems) }?;
    let mut output = Vec::new();
    loop {
        let mut batch = [None];
        let mut count = 0;
        unsafe { items.Next(&mut batch, Some(&mut count)) }?;
        let Some(item) = batch[0].take().filter(|_| count == 1) else {
            break;
        };
        let name = super::shell_string(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }?);
        let path =
            super::shell_string(unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) }?);
        if let (Some(name), Some(path)) = (name, path) {
            output.push(Entry {
                identity: path.clone(),
                name,
                keywords: "control panel".into(),
                launch: Launch::Shell(path),
                search: String::new(),
            });
        }
    }
    Ok(output)
}
fn load() -> Catalog {
    let cache =
        crate::appearance::settings_directory().map(|dir| dir.join("windows-settings-cache.json"));
    load_at(cache.as_deref())
}
fn load_at(cache: Option<&Path>) -> Catalog {
    let directory = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .map(|root| root.join("ImmersiveControlPanel/Settings"));
    let mut files: Vec<_> = directory
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| {
            p.file_name().is_some_and(|n| {
                let n = n.to_string_lossy().to_ascii_lowercase();
                n.starts_with("allsystemsettings_") && n.ends_with(".xml")
            })
        })
        .collect();
    files.sort();
    let mut fingerprint = DefaultHasher::new();
    unsafe { GetUserDefaultUILanguage() }.hash(&mut fingerprint);
    for path in &files {
        path.hash(&mut fingerprint);
        if let Ok(metadata) = path.metadata() {
            metadata.len().hash(&mut fingerprint);
            metadata.modified().ok().hash(&mut fingerprint);
        }
    }
    let key = format!("{:x}", fingerprint.finish());
    let cached = cache
        .as_ref()
        .filter(|p| p.metadata().is_ok_and(|m| m.len() <= 16 * 1024 * 1024))
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Cache>(&b).ok())
        .filter(|c| c.version == 1 && c.key == key);
    let mut entries = if let Some(cache) = cached {
        cache.entries
    } else {
        let mut entries = Vec::new();
        let mut strings = HashMap::new();
        for file in &files {
            if !file.metadata().is_ok_and(|m| m.len() <= 32 * 1024 * 1024) {
                continue;
            }
            let Ok(bytes) = std::fs::read(file) else {
                continue;
            };
            let xml = if bytes.starts_with(&[0xff, 0xfe]) {
                String::from_utf16_lossy(
                    &bytes[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect::<Vec<_>>(),
                )
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            entries.extend(parse(&xml, &mut |r| {
                strings
                    .entry(r.to_owned())
                    .or_insert_with(|| resolve(r))
                    .clone()
            }));
        }
        let mut seen = HashSet::new();
        entries.retain(|e| seen.insert((query::fold(&e.name), e.launch.clone())));
        if let Some(path) = cache
            && !entries.is_empty()
        {
            let data = Cache {
                version: 1,
                key,
                entries: entries.clone(),
            };
            if let Ok(bytes) = serde_json::to_vec(&data) {
                let temp = path.with_extension("json.tmp");
                if path
                    .parent()
                    .is_some_and(|parent| std::fs::create_dir_all(parent).is_ok())
                    && std::fs::write(&temp, bytes).is_ok()
                {
                    let _ = std::fs::rename(temp, path);
                }
            }
        }
        entries
    };
    // Software can install an applet without changing Windows' XML catalogue.
    match control_panel() {
        Ok(items) => {
            let names: HashSet<_> = entries.iter().map(|e| query::fold(&e.name)).collect();
            entries.extend(
                items
                    .into_iter()
                    .filter(|e| !names.contains(&query::fold(&e.name))),
            );
        }
        Err(e) => crate::diagnostic_error!("Could not enumerate Control Panel: {e}"),
    }
    let mut seen = HashSet::new();
    entries.retain(|e| seen.insert((query::fold(&e.name), e.launch.clone())));
    eprintln!(
        "Windows settings catalogue: {} searchable entries",
        entries.len()
    );
    Catalog::new(entries)
}
pub(super) fn start() -> crossbeam_channel::Receiver<Vec<Hit>> {
    let (send, receive) = crossbeam_channel::bounded(1);
    let _ = std::thread::Builder::new()
        .name("notch-settings-catalog".into())
        .spawn(move || {
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
            let _ = send.send(CATALOG.get_or_init(load).hits());
            if initialized {
                unsafe { CoUninitialize() };
            }
        });
    receive
}
fn expand(text: &str) -> Option<String> {
    let mut output = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        output.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        let end = tail.find('%')?;
        output.push_str(&std::env::var(&tail[..end]).ok()?);
        rest = &tail[end + 1..];
    }
    output.push_str(rest);
    (!output.contains('\0')).then_some(output)
}
fn command(line: &str) -> Option<(PathBuf, String)> {
    let line = expand(line)?;
    let end = line.to_ascii_lowercase().find(".exe")? + 4;
    let program = PathBuf::from(line[..end].trim().trim_matches('"'));
    let args = line[end..].trim_start_matches('"').trim().to_owned();
    program.is_absolute().then_some((program, args))
}
pub(super) fn open(launch: Launch, admin: bool) -> windows::core::Result<()> {
    let invalid = || Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG);
    let system = || {
        std::env::var_os("SystemRoot")
            .map(|r| PathBuf::from(r).join("System32"))
            .ok_or_else(invalid)
    };
    let verb = if admin { w!("runas") } else { PCWSTR::null() };
    let (program, args) = match launch {
        Launch::Page(page) => {
            let manager: IApplicationActivationManager = unsafe {
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_INPROC_SERVER)
            }?;
            unsafe {
                manager.ActivateApplication(
                    &HSTRING::from(SETTINGS_APP),
                    &HSTRING::from(format!("page={page}")),
                    AO_NONE,
                )
            }?;
            return Ok(());
        }
        Launch::Control(link) => {
            let (name, page) = link
                .split_once('\\')
                .map_or((link.as_str(), None), |(n, p)| (n, Some(p)));
            let mut args = format!("/name \"{name}\"");
            if let Some(page) = page {
                args.push_str(&format!(" /page \"{page}\""));
            }
            (system()?.join("control.exe"), args)
        }
        Launch::Command(line) => command(&line).ok_or_else(invalid)?,
        Launch::Shell(path) => (PathBuf::from(path), String::new()),
    };
    super::actions::execute_with_parameters(
        &program,
        verb,
        (!args.is_empty()).then(|| HSTRING::from(args)).as_ref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_localized_pages_classic_tasks_and_joined_keywords() {
        let xml = r#"<PCSettings>
          <SearchableContent><Description>@page</Description>
            <SettingPaths><Path><Node Type="Page">SettingsPageUpdates</Node>
              <Node Type="Group">Updates</Node></Path></SettingPaths>
            <HighKeywords>@@first@second</HighKeywords><Keywords>patch;restart</Keywords>
          </SearchableContent>
          <SearchableContent><Description>Mouse options</Description>
            <DeepLink>Microsoft.Mouse\2</DeepLink></SearchableContent>
          <SearchableContent><Description>Old settings</Description>
            <PageID>SettingsPageLegacy</PageID></SearchableContent>
          <SearchableContent><Description>@missing</Description>
            <PageID>Missing</PageID></SearchableContent>
        </PCSettings>"#;
        let entries = parse(xml, &mut |s| match s {
            "@page" => Some("Windows Update".into()),
            "@first" => Some("security".into()),
            "@second" => Some("download".into()),
            "@missing" => None,
            _ => Some(s.into()),
        });
        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries[0].launch,
            Launch::Page("SettingsPageUpdates".into())
        );
        assert_eq!(entries[0].keywords, "security;download;patch;restart");
        assert_eq!(
            entries[1].launch,
            Launch::Control("Microsoft.Mouse\\2".into())
        );
        assert_eq!(entries[2].launch, Launch::Page("SettingsPageLegacy".into()));
        assert!(parse("broken XML", &mut resolve).is_empty());
    }

    #[test]
    fn identity_survives_localization_and_cache_round_trip() {
        let mut entries = parse(
            "<R><SearchableContent><Description>@name</Description><PageID>SettingsPageUpdates</PageID></SearchableContent></R>",
            &mut |_| Some("Windows Update".into()),
        );
        let original = Catalog::new(entries.clone()).hits().remove(0).path;
        entries[0].name = "Localized display name".into();
        let entries = serde_json::from_slice(&serde_json::to_vec(&entries).unwrap()).unwrap();
        let catalog = Catalog::new(entries);
        assert_eq!(catalog.hits()[0].path, original);
        assert_eq!(
            catalog.entry(&original).unwrap().search,
            "localized display name"
        );
        assert!(target(Path::new("winotch-settings:not-a-target")).is_none());
        assert!(saved_hit(Path::new(SYSTEM)).is_some());
    }

    #[test]
    fn classifies_only_supported_launch_routes() {
        assert_eq!(
            classify(None, Some("ms-settings:display")),
            Some(Launch::Shell("ms-settings:display".into()))
        );
        assert!(classify(None, Some("opaque-security-page")).is_none());
        assert!(classify(Some("bad page"), None).is_none());
        assert!(command("relative.exe argument").is_none());
        let (program, arguments) =
            command("%windir%\\system32\\mmc.exe %windir%\\system32\\devmgmt.msc").unwrap();
        assert!(program.is_absolute());
        assert!(arguments.ends_with("\\system32\\devmgmt.msc"));
    }

    #[test]
    #[ignore = "Reads the installed Windows settings catalogue and localized Shell applets"]
    fn installed_catalogue_cold_and_cached() {
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let directory =
            std::env::temp_dir().join(format!("winotch-settings-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let cache = directory.join("cache.json");
        let start = std::time::Instant::now();
        let cold = load_at(Some(&cache));
        let elapsed = start.elapsed();
        let start = std::time::Instant::now();
        let warm = load_at(Some(&cache));
        eprintln!(
            "Cold {elapsed:?}, warm {:?}; {} entries",
            start.elapsed(),
            cold.entries.len()
        );
        assert!(cache.exists());
        assert_eq!(cold.entries.len(), warm.entries.len());
        assert_eq!(cold.paths, warm.paths);
        assert!(cold.entries.len() > 100);
        for term in [
            "environment",
            "windows update",
            "device manager",
            "power",
            "display",
            "mouse",
            "installed apps",
        ] {
            let matches: Vec<_> = cold
                .entries
                .iter()
                .filter(|e| e.search.contains(term))
                .take(3)
                .collect();
            eprintln!(
                "{term}: {:?}",
                matches
                    .iter()
                    .map(|e| (&e.name, &e.launch))
                    .collect::<Vec<_>>()
            );
            assert!(
                !matches.is_empty(),
                "Missing {term} (test expects English Windows)"
            );
        }
        let applets = control_panel().unwrap();
        eprintln!("{} installed Control Panel applets", applets.len());
        assert!(applets.len() > 10);
        std::fs::write(&cache, b"incomplete cache").unwrap();
        let recovered = load_at(Some(&cache));
        assert_eq!(recovered.entries.len(), cold.entries.len());
        assert!(serde_json::from_slice::<Cache>(&std::fs::read(&cache).unwrap()).is_ok());
        std::fs::remove_file(cache).unwrap();
        std::fs::remove_dir(directory).unwrap();
        if initialized {
            unsafe { CoUninitialize() };
        }
    }
}
