use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier},
    Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW},
    core::{HSTRING, PCWSTR, Result, w},
};

// Packaged builds already have a Windows identity. Installer and portable builds
// register their own per-user display name, without a separate snipping identity.
fn notifier() -> Result<ToastNotifier> {
    if super::super::startup::is_packaged() {
        return ToastNotificationManager::CreateToastNotifier();
    }
    const ID: &str = "HexNotch.Desktop";
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{ID}"));
    for (name, value) in [
        (w!("DisplayName"), HSTRING::from("HexNotch")),
        (
            w!("IconUri"),
            HSTRING::from(std::env::current_exe()?.as_os_str()),
        ),
    ] {
        set_string(&key, name, &value)?;
    }
    ToastNotificationManager::CreateToastNotifierWithId(&ID.into())
}

fn set_string(key: &HSTRING, name: PCWSTR, value: &HSTRING) -> Result<()> {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            ((value.len() + 1) * 2) as u32,
        )
        .ok()
    }
}

pub(in crate::windows) const PREFIX: &str = "hexnotch-snip:";

fn register_protocol() -> Result<()> {
    if super::super::startup::is_packaged() {
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let key = r"Software\Classes\hexnotch-snip";
    set_string(
        &key.into(),
        PCWSTR::null(),
        &"URL:HexNotch screenshot folder".into(),
    )?;
    set_string(&key.into(), w!("URL Protocol"), &HSTRING::new())?;
    set_string(
        &format!(r"{key}\shell\open\command").into(),
        PCWSTR::null(),
        &format!(r#""{}" "%1""#, exe.display()).into(),
    )
}

// A toast may be clicked after a restart or a Save As to a different directory.
// Only accept opaque IDs minted for real saves, never shell arguments or paths
// supplied by a URL. Windows keeps up to 20 notifications per app.
fn folder_history() -> std::io::Result<PathBuf> {
    crate::appearance::settings_directory()
        .map(|dir| dir.join("snip-folders.json"))
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "LOCALAPPDATA is unavailable")
        })
}

fn folders(file: &Path) -> Vec<(String, PathBuf)> {
    std::fs::read(file)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

fn folder_link(saved: &Path) -> Result<String> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let folder = saved
        .parent()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let folder = std::path::absolute(folder)?;
    // The notch can still handle the link if Windows could not register the URI.
    if let Err(error) = register_protocol() {
        crate::diagnostic_error!("Could not register screenshot folder activation: {error}");
    }
    remember_folder(&folder_history()?, folder)
}

fn remember_folder(file: &Path, folder: PathBuf) -> Result<String> {
    let root = file
        .parent()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let mut recent = folders(file);
    if let Some((token, last)) = recent.first()
        && *last == folder
    {
        return Ok(format!("{PREFIX}{token}"));
    }
    let token = if let Some((id, _)) = recent.iter().find(|(_, path)| *path == folder) {
        id.clone()
    } else {
        format!("{:032x}", windows::core::GUID::new()?.to_u128())
    };
    recent.retain(|(_, path)| *path != folder);
    recent.insert(0, (token.clone(), folder));
    recent.truncate(32);
    std::fs::create_dir_all(root)?;
    let mut tmp = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut tmp, &recent).map_err(std::io::Error::other)?;
    tmp.persist(file).map_err(|e| e.error)?;
    Ok(format!("{PREFIX}{token}"))
}

fn resolve(link: &str, recent: Vec<(String, PathBuf)>) -> Option<PathBuf> {
    let token = link.strip_prefix(PREFIX)?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    recent
        .into_iter()
        .find(|(id, path)| id == token && path.is_absolute())
        .map(|(_, path)| path)
}

pub(in crate::windows) fn open_folder(link: &str) -> bool {
    let Ok(file) = folder_history() else {
        return false;
    };
    let Some(folder) = resolve(link, folders(&file)) else {
        return false;
    };
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    if !folder.is_dir() {
        return false;
    }
    std::process::Command::new(PathBuf::from(root).join("explorer.exe"))
        .arg(folder)
        .spawn()
        .is_ok()
}

// Handle the shell launch before elevation and the single-instance lock.
pub fn handle_activation() -> bool {
    let Some(arg) = std::env::args_os().nth(1) else {
        return false;
    };
    let Some(link) = arg.to_str().filter(|arg| arg.starts_with(PREFIX)) else {
        return false;
    };
    if !open_folder(link) {
        crate::diagnostic_error!("The saved screenshot folder is unavailable.");
    }
    true
}

fn content(title: &str, detail: &str, link: Option<&str>) -> Result<XmlDocument> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(r#"<toast><visual><binding template="ToastGeneric"><text/><text/></binding></visual></toast>"#))?;
    if let Some(link) = link {
        let root = xml.DocumentElement()?;
        root.SetAttribute(&"activationType".into(), &"protocol".into())?;
        root.SetAttribute(&"launch".into(), &link.into())?;
    }
    let lines = xml.GetElementsByTagName(&HSTRING::from("text"))?;
    for (index, value) in [title, detail].into_iter().enumerate() {
        lines
            .Item(index as u32)?
            .SetInnerText(&HSTRING::from(value))?;
    }
    Ok(xml)
}

fn show(title: &str, detail: &str, saved: Option<&Path>) -> Result<()> {
    let link = saved.and_then(|path| {
        folder_link(path)
            .inspect_err(|err| crate::diagnostic_error!("Could not link a saved screenshot: {err}"))
            .ok()
    });
    let toast =
        ToastNotification::CreateToastNotification(&content(title, detail, link.as_deref())?)?;
    notifier()?.Show(&toast)
}

// Called from the capture worker's STA. Windows delivers the toast to the same
// listener used by previews and the notch's notification center.
pub(super) unsafe extern "C" fn publish(title: PCWSTR, detail: PCWSTR, saved: PCWSTR) {
    let _ = std::panic::catch_unwind(|| {
        let title = String::from_utf16_lossy(unsafe { title.as_wide() });
        let detail = String::from_utf16_lossy(unsafe { detail.as_wide() });
        let path = (!saved.is_null())
            .then(|| PathBuf::from(OsString::from_wide(unsafe { saved.as_wide() })));
        if let Err(error) = show(&title, &detail, path.as_deref()) {
            crate::diagnostic_error!("Windows could not show a snip notification: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_as_keeps_older_folder_links_valid_after_a_restart() {
        let directory = tempfile::tempdir().unwrap();
        let history = directory.path().join("folders.json");
        let first = directory.path().join("Downloads");
        let other = directory.path().join("Pictures & edits");
        let a = remember_folder(&history, first.clone()).unwrap();
        let b = remember_folder(&history, other.clone()).unwrap();
        assert_ne!(a, b);
        assert_eq!(remember_folder(&history, first.clone()).unwrap(), a);
        let entries = folders(&history);
        assert_eq!(entries.len(), 2);
        assert_eq!(resolve(&a, entries.clone()), Some(first));
        assert_eq!(resolve(&b, entries), Some(other));
    }

    #[test]
    fn save_clicks_resolve_the_original_folder_only() {
        let id = "e9ef31c14913465fa4f290966f9d577e";
        let folder = PathBuf::from(r"C:\Snips & images\冬");
        let recent = vec![
            (id.to_owned(), folder.clone()),
            ("other".into(), PathBuf::from(r"D:\Other")),
        ];
        let link = format!("{PREFIX}{id}");
        let root = content("Screenshot saved", "a.png", Some(&link))
            .unwrap()
            .DocumentElement()
            .unwrap();
        assert_eq!(
            root.GetAttribute(&"activationType".into()).unwrap(),
            "protocol"
        );
        assert_eq!(
            resolve(
                &root.GetAttribute(&"launch".into()).unwrap().to_string(),
                recent.clone()
            ),
            Some(folder)
        );
        assert!(resolve("hexnotch-snip:C:/Windows", recent.clone()).is_none());
        assert!(resolve(&format!("{link}/.."), recent).is_none());
        assert!(
            content("Copied", "20 × 40", None)
                .unwrap()
                .DocumentElement()
                .unwrap()
                .GetAttribute(&"launch".into())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn filename_stays_in_the_second_toast_line() {
        let xml = content("Screenshot saved", "A & B.png", None).unwrap();
        let nodes = xml.GetElementsByTagName(&HSTRING::from("text")).unwrap();
        assert_eq!(nodes.Length().unwrap(), 2);
        assert_eq!(
            nodes.Item(1).unwrap().InnerText().unwrap().to_string(),
            "A & B.png"
        );
    }
}
