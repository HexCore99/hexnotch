use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::{
            ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
        },
        System::Registry::*,
        UI::WindowsAndMessaging::{
            GetClientRect, GetForegroundWindow, GetShellWindow, GetWindowThreadProcessId,
        },
    },
    core::{PCWSTR, PWSTR},
};

#[derive(Clone, Default, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct GameRules {
    pub included: Vec<PathBuf>,
    pub excluded: Vec<PathBuf>,
}

impl GameRules {
    pub fn set(&mut self, path: PathBuf, include: bool) {
        self.remove(&path);
        if include {
            self.included.push(path);
        } else {
            self.excluded.push(path);
        }
    }

    pub fn remove(&mut self, path: &Path) {
        let key = path_key(path);
        self.included.retain(|p| path_key(p) != key);
        self.excluded.retain(|p| path_key(p) != key);
    }
}

fn path_key(path: &Path) -> String {
    let key = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if let Some(unc) = key.strip_prefix(r"\\?\unc\") {
        format!(r"\\{unc}")
    } else {
        key.strip_prefix(r"\\?\").unwrap_or(&key).to_owned()
    }
}

pub fn is_executable(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

pub(super) fn foreground() -> (HWND, u32) {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id() || hwnd == GetShellWindow() {
            pid = 0;
        }
        (hwnd, pid)
    }
}

pub fn foreground_executable() -> Option<PathBuf> {
    let (_, pid) = foreground();
    (pid != 0)
        .then(|| super::sys::exe_path(pid))
        .flatten()
        .map(PathBuf::from)
        .filter(|path| is_executable(path))
}

pub(in crate::windows) fn fullscreen(hwnd: HWND) -> bool {
    let mut rect = RECT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetClientRect(hwnd, &mut rect).is_err()
            || !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL), &mut info).as_bool()
        {
            return false;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return false;
        }
        let monitor = info.rcMonitor;
        origin.x <= monitor.left
            && origin.y <= monitor.top
            && origin.x + rect.right >= monitor.right
            && origin.y + rect.bottom >= monitor.bottom
    }
}

#[derive(PartialEq, Eq, Debug)]
pub(in crate::windows) enum Match {
    Excluded,
    Game,
    Candidate,
    Unknown,
}

#[derive(Default)]
pub(in crate::windows) struct Detector {
    library: Library,
    scan: Option<Receiver<Library>>,
    last_scan: Option<Instant>,
    pid: u32,
    path: Option<String>,
}

impl Detector {
    pub fn classify_path(&mut self, path: &Path, rules: &GameRules) -> Match {
        self.refresh_library();
        classify(&path_key(path), true, rules, &self.library)
    }

    pub fn classify(&mut self, pid: u32, games: bool, rules: &GameRules) -> Match {
        if games {
            self.refresh_library();
        }
        if self.pid != pid
            || (pid != 0 && self.path.is_none() && (games || !rules.excluded.is_empty()))
        {
            self.pid = pid;
            self.path = (pid != 0)
                .then(|| super::sys::exe_path(pid))
                .flatten()
                .map(|path| path_key(Path::new(&path)));
        }
        self.path.as_deref().map_or(Match::Unknown, |path| {
            classify(path, games, rules, &self.library)
        })
    }

    fn refresh_library(&mut self) {
        if let Some(scan) = &self.scan {
            match scan.try_recv() {
                Ok(library) => self.library = library,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            self.scan = None;
        }
        if self
            .last_scan
            .is_none_or(|time| time.elapsed() >= Duration::from_secs(60))
        {
            let (tx, rx) = mpsc::channel();
            self.last_scan = Some(Instant::now());
            if std::thread::Builder::new()
                .name("Game library scan".into())
                .spawn(move || {
                    let _ = tx.send(Library::scan());
                })
                .is_ok()
            {
                self.scan = Some(rx);
            }
        }
    }
}

fn classify(path: &str, games: bool, rules: &GameRules, library: &Library) -> Match {
    let matches = |paths: &[PathBuf]| paths.iter().any(|p| path_key(p) == path);
    if matches(&rules.excluded) {
        return Match::Excluded;
    }
    if !games {
        return Match::Unknown;
    }
    if matches(&rules.included) {
        return Match::Game;
    }
    let exe = path.rsplit('\\').next().unwrap_or_default();
    if !exe.ends_with(".exe") || is_helper(path, exe) {
        return Match::Unknown;
    }
    if library.roots.iter().any(|root| path.starts_with(root)) {
        return Match::Game;
    }
    if [
        r"\steamapps\common\",
        r"\xboxgames\",
        r"\gog games\",
        r"\gog galaxy\games\",
        r"\epic games\",
        r"\riot games\",
    ]
    .iter()
    .any(|dir| path.contains(dir))
    {
        return Match::Game;
    }
    let registered = library.windows_games.contains(path);
    let game_folder = path.contains(r"\games\");
    // A Windows entry alone can also describe a desktop app. Two independent
    // matches, or an Unreal shipping binary, don't need a working FPS source.
    if (registered && game_folder)
        || exe.ends_with("-win64-shipping.exe")
        || exe.ends_with("-win32-shipping.exe")
    {
        return Match::Game;
    }
    if registered || game_folder {
        return Match::Candidate;
    }
    Match::Unknown
}

fn is_helper(path: &str, exe: &str) -> bool {
    let name = exe.trim_end_matches(".exe");
    matches!(
        name,
        "steam"
            | "steamwebhelper"
            | "epicwebhelper"
            | "galaxyclient"
            | "gamingapp"
            | "battle.net"
            | "riotclientservices"
            | "riotclientux"
            | "setup"
            | "unins000"
            | "install"
            | "installermessage"
            | "uninstall"
            | "updater"
            | "dxsetup"
            | "obs64"
            | "chrome"
            | "firefox"
            | "msedge"
            | "brave"
            | "opera"
            | "vlc"
            | "mpv"
    ) || [
        "launcher",
        "crashreport",
        "crashpad",
        "anticheat",
        "easyanticheat",
        "battleye",
        "vc_redist",
        "wallpaper32",
        "wallpaper64",
    ]
    .iter()
    .any(|part| name.contains(part))
        || [
            r"\wallpaper_engine\",
            r"\_commonredist\",
            r"\riot client\",
            r"\epic games\launcher\",
        ]
        .iter()
        .any(|dir| path.contains(dir))
}

#[derive(Default)]
struct Library {
    roots: HashSet<String>,
    windows_games: HashSet<String>,
}

impl Library {
    fn add_root(&mut self, path: &Path) {
        if path.is_absolute() && path.file_name().is_some() {
            self.roots
                .insert(format!("{}\\", path_key(path).trim_end_matches('\\')));
        }
    }

    fn scan() -> Self {
        let mut library = Self::default();
        let steam_key = r"Software\Valve\Steam";
        let steam = reg_string(HKEY_CURRENT_USER, steam_key, "SteamPath", REG_SAM_FLAGS(0))
            .or_else(|| {
                reg_string(
                    HKEY_LOCAL_MACHINE,
                    steam_key,
                    "InstallPath",
                    KEY_WOW64_32KEY,
                )
            });
        if let Some(steam) = steam {
            library.scan_steam(Path::new(&steam));
        }
        if let Some(program_data) = std::env::var_os("ProgramData") {
            library.scan_epic(
                &PathBuf::from(program_data).join(r"Epic\EpicGamesLauncher\Data\Manifests"),
            );
        }
        for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
            for_each_subkey(HKEY_LOCAL_MACHINE, r"Software\GOG.com\Games", view, |key| {
                if let Some(path) = reg_string(key, "", "path", REG_SAM_FLAGS(0)) {
                    library.add_root(Path::new(&path));
                }
            });
        }
        for_each_subkey(
            HKEY_CURRENT_USER,
            r"System\GameConfigStore\Children",
            REG_SAM_FLAGS(0),
            |key| {
                if let Some(path) = reg_string(key, "", "MatchedExeFullPath", REG_SAM_FLAGS(0))
                    && is_executable(Path::new(&path))
                {
                    library.windows_games.insert(path_key(Path::new(&path)));
                }
            },
        );
        library
    }

    fn scan_steam(&mut self, steam: &Path) {
        let mut folders = HashSet::from([steam.to_owned()]);
        if let Ok(vdf) = fs::read_to_string(steam.join(r"steamapps\libraryfolders.vdf")) {
            for (key, value) in vdf_pairs(&vdf) {
                let path = PathBuf::from(value);
                if (key.eq_ignore_ascii_case("path") || key.parse::<u32>().is_ok())
                    && path.is_absolute()
                {
                    folders.insert(path);
                }
            }
        }
        for folder in folders {
            let apps = folder.join("steamapps");
            for item in fs::read_dir(&apps).into_iter().flatten().flatten() {
                let name = item.file_name();
                let Some(id) = name
                    .to_str()
                    .and_then(|s| s.strip_prefix("appmanifest_"))
                    .and_then(|s| s.strip_suffix(".acf"))
                else {
                    continue;
                };
                // Wallpaper Engine and Steamworks Common Redistributables.
                if !id.bytes().all(|c| c.is_ascii_digit()) || matches!(id, "" | "431960" | "228980")
                {
                    continue;
                }
                if let Ok(acf) = fs::read_to_string(item.path())
                    && let Some((_, dir)) = vdf_pairs(&acf)
                        .into_iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case("installdir"))
                {
                    let mut parts = Path::new(&dir).components();
                    if matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none()
                    {
                        self.add_root(&apps.join("common").join(dir));
                    }
                }
            }
        }
    }

    fn scan_epic(&mut self, manifests: &Path) {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Manifest {
            install_location: PathBuf,
            #[serde(default, rename = "bIsIncompleteInstall")]
            incomplete: bool,
            #[serde(default)]
            launch_executable: String,
        }
        for item in fs::read_dir(manifests).into_iter().flatten().flatten() {
            let path = item.path();
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("item"))
                && let Ok(data) = fs::read_to_string(path)
                && let Ok(manifest) =
                    serde_json::from_str::<Manifest>(data.trim_start_matches('\u{feff}'))
                && !manifest.incomplete
                && !manifest.launch_executable.is_empty()
            {
                self.add_root(&manifest.install_location);
            }
        }
    }
}

// Steam KeyValues uses quoted keys/values, nested objects and escaped backslashes.
fn vdf_pairs(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut key = None;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' | '}' => key = None,
            '/' if chars.peek() == Some(&'/') => {
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                let mut token = String::new();
                while let Some(ch) = chars.next() {
                    if ch == '"' {
                        break;
                    }
                    if ch == '\\' && matches!(chars.peek(), Some('\\' | '"')) {
                        token.push(chars.next().unwrap());
                    } else {
                        token.push(ch);
                    }
                }
                if let Some(key) = key.take() {
                    pairs.push((key, token));
                } else {
                    key = Some(token);
                }
            }
            _ => {}
        }
    }
    pairs
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn reg_string(key: HKEY, subkey: &str, value: &str, view: REG_SAM_FLAGS) -> Option<String> {
    let subkey = wide(subkey);
    let value = wide(value);
    let mut data = [0u16; 32768];
    let mut bytes = size_of_val(&data) as u32;
    let flags = RRF_RT_REG_SZ
        | RRF_RT_REG_EXPAND_SZ
        | REG_ROUTINE_FLAGS(match view {
            KEY_WOW64_32KEY => RRF_SUBKEY_WOW6432KEY.0,
            KEY_WOW64_64KEY => RRF_SUBKEY_WOW6464KEY.0,
            _ => 0,
        });
    unsafe {
        RegGetValueW(
            key,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            flags,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
    }
    Some(String::from_utf16_lossy(
        &data[..(bytes as usize / 2).saturating_sub(1)],
    ))
}

struct RegistryKey(HKEY);

impl RegistryKey {
    fn open(parent: HKEY, name: PCWSTR, flags: REG_SAM_FLAGS) -> Option<Self> {
        let mut key = HKEY::default();
        unsafe {
            RegOpenKeyExW(parent, name, None, KEY_READ | flags, &mut key)
                .ok()
                .ok()?
        };
        Some(Self(key))
    }
}

impl Drop for RegistryKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn for_each_subkey(parent: HKEY, name: &str, view: REG_SAM_FLAGS, mut visit: impl FnMut(HKEY)) {
    let name = wide(name);
    let Some(root) = RegistryKey::open(parent, PCWSTR(name.as_ptr()), view) else {
        return;
    };
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        if unsafe {
            RegEnumKeyExW(
                root.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        }
        .is_err()
        {
            break;
        }
        if let Some(key) = RegistryKey::open(root.0, PCWSTR(name.as_ptr()), view) {
            visit(key.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_rules_override_automatic_detection() {
        let mut library = Library::default();
        library.add_root(Path::new(r"D:\Custom\Game"));
        let mut rules = GameRules::default();
        let exe = r"d:\custom\game\launchergame.exe";
        assert_eq!(classify(exe, true, &rules, &library), Match::Unknown);
        rules.set(PathBuf::from(r"D:/Custom/Game/LauncherGame.EXE"), true);
        assert_eq!(classify(exe, true, &rules, &library), Match::Game);
        rules.excluded.push(PathBuf::from(exe));
        assert_eq!(classify(exe, true, &rules, &library), Match::Excluded);
        assert_eq!(classify(exe, false, &rules, &library), Match::Excluded);
        let restored: GameRules =
            serde_json::from_str(&serde_json::to_string(&rules).unwrap()).unwrap();
        assert_eq!(restored, rules);
        rules.set(PathBuf::from(exe), true);
        assert!(rules.excluded.is_empty());
        rules.remove(Path::new(exe));
        assert!(rules.included.is_empty());
        assert_eq!(
            classify(r"d:\custom\game 2\game.exe", true, &rules, &library),
            Match::Unknown
        );
        assert_eq!(
            classify(r"c:\games\folder\game.exe", true, &rules, &library),
            Match::Candidate
        );
        assert_eq!(
            classify(r"c:\games\folder\chrome.exe", true, &rules, &library),
            Match::Unknown
        );
        assert_eq!(
            classify(
                r"d:\xboxgames\game\content\game.exe",
                true,
                &rules,
                &library
            ),
            Match::Game
        );
        assert_eq!(
            classify(
                r"d:\steam\steamapps\common\wallpaper_engine\wallpaper64.exe",
                true,
                &rules,
                &library
            ),
            Match::Unknown
        );
    }

    #[test]
    fn game_evidence_combines_without_requiring_frame_capture() {
        let mut library = Library::default();
        let mut rules = GameRules::default();
        let game = r"d:\games\adventure\bin\adventure.exe";
        let app = r"c:\tools\editor.exe";
        library.windows_games.extend([game.into(), app.into()]);
        assert_eq!(classify(game, true, &rules, &library), Match::Game);
        assert_eq!(classify(app, true, &rules, &library), Match::Candidate);
        let shipping = r"d:\custom\title-win64-shipping.exe";
        assert_eq!(classify(shipping, true, &rules, &library), Match::Game);
        assert_eq!(
            classify(
                r"d:\games\launcher-win64-shipping.exe",
                true,
                &rules,
                &library
            ),
            Match::Unknown
        );
        rules.set(game.into(), false);
        assert_eq!(classify(game, true, &rules, &library), Match::Excluded);
    }

    #[test]
    fn launcher_manifests_find_games_on_custom_paths() {
        let temp = tempfile::tempdir().unwrap();
        let steam = temp.path().join("Steam");
        let custom = temp.path().join("Custom Library");
        let epic = temp.path().join("EpicManifests");
        for folder in [
            steam.join("steamapps"),
            custom.join("steamapps"),
            epic.clone(),
        ] {
            fs::create_dir_all(folder).unwrap();
        }
        let escaped = custom.to_string_lossy().replace('\\', "\\\\");
        fs::write(steam.join(r"steamapps\libraryfolders.vdf"), format!(
            "\"libraryfolders\" {{ \"1\" {{ \"path\" \"{escaped}\" \"apps\" {{ \"123\" \"456\" }} }} }}"
        )).unwrap();
        fs::write(
            custom.join(r"steamapps\appmanifest_123.acf"),
            r#""AppState" { "installdir" "My Game" }"#,
        )
        .unwrap();
        let epic_game = temp.path().join("Another Drive Folder");
        fs::write(
            epic.join("title.item"),
            serde_json::json!({
                "InstallLocation": epic_game, "LaunchExecutable": "game.exe",
            })
            .to_string(),
        )
        .unwrap();
        let mut library = Library::default();
        library.scan_steam(&steam);
        library.scan_epic(&epic);
        for exe in [
            custom.join(r"steamapps\common\My Game\bin\game.exe"),
            epic_game.join("game.exe"),
        ] {
            assert!(
                library
                    .roots
                    .iter()
                    .any(|root| path_key(&exe).starts_with(root))
            );
        }
    }
}
