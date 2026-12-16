//! Control Panel search targets are not listed by AppsFolder.
use super::{Hit, Kind};
use std::path::{Path, PathBuf};
use windows::{Win32::UI::Shell::SHLoadIndirectString, core::HSTRING};

const SYSTEM: &str = "winotch-settings:environment-system";
const ACCOUNT: &str = "winotch-settings:environment-account";

pub(super) fn entries() -> Vec<Hit> {
    [
        (SYSTEM, 24266, "Edit the system environment variables"),
        (
            ACCOUNT,
            24265,
            "Edit environment variables for your account",
        ),
    ]
    .into_iter()
    .map(|(path, resource, fallback)| {
        let source = HSTRING::from(format!("@shell32.dll,-{resource}"));
        let mut label = [0_u16; 512];
        let name = unsafe { SHLoadIndirectString(&source, &mut label, None) }
            .ok()
            .and_then(|_| String::from_utf16(&label[..label.iter().position(|&c| c == 0)?]).ok())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| fallback.to_owned());
        Hit {
            kind: Kind::App,
            name,
            path: PathBuf::from(path),
        }
    })
    .collect()
}

pub(super) fn target(path: &Path) -> Option<bool> {
    match path.to_str()? {
        SYSTEM => Some(true),
        ACCOUNT => Some(false),
        _ => None,
    }
}

pub(super) fn search_name(hit: &Hit) -> std::borrow::Cow<'_, str> {
    if target(&hit.path).is_some() {
        format!("{} environment variables env vars path", hit.name).into()
    } else {
        hit.name.as_str().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_settings_identifiers_are_launchable() {
        assert_eq!(target(Path::new(SYSTEM)), Some(true));
        assert_eq!(target(Path::new(ACCOUNT)), Some(false));
        assert_eq!(target(Path::new("winotch-settings:cmd.exe")), None);
        assert_eq!(
            target(Path::new("winotch-settings:environment-system /x")),
            None
        );
    }
}
