use super::{Hit, Kind, known_folder, shell_string};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    Win32::{
        Storage::EnhancedStorage::PKEY_Link_TargetParsingPath,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, IPersistFile,
        },
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{Error, HSTRING, Interface, PCWSTR, Result, w},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    Admin,
    OpenWith,
    Terminal,
    Location,
    Favorite,
    Copy,
    CopyPath,
    Shortcut,
    Properties,
}

impl Hit {
    // Shell handlers can pump messages. Run each on its own STA outside GPUI.
    pub fn perform(self, action: Action) -> async_channel::Receiver<Result<Option<String>>> {
        let (tx, rx) = async_channel::bounded(1);
        let _ = std::thread::Builder::new()
            .name("search-action".into())
            .spawn(move || {
                if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
                    return;
                }
                let result = self.perform_sta(action);
                unsafe { CoUninitialize() };
                let _ = tx.try_send(result);
            });
        rx
    }

    fn target(&self) -> PathBuf {
        if self.kind == Kind::App {
            let path = HSTRING::from(self.path.as_path());
            if let Ok(item) =
                unsafe { SHCreateItemFromParsingName::<_, _, IShellItem2>(&path, None) }
            {
                for name in [
                    unsafe { item.GetString(&PKEY_Link_TargetParsingPath) }
                        .ok()
                        .and_then(shell_string),
                    unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
                        .ok()
                        .and_then(shell_string),
                ]
                .into_iter()
                .flatten()
                {
                    let path = PathBuf::from(name);
                    if path.is_absolute() && path.is_file() {
                        return path;
                    }
                }
            }
        }
        self.path.clone()
    }

    fn perform_sta(&self, action: Action) -> Result<Option<String>> {
        match action {
            Action::Open => self.launch()?,
            Action::Shortcut => self.shortcut()?,
            Action::CopyPath => return Ok(Some(self.target().to_string_lossy().into_owned())),
            Action::Terminal => {
                let system = std::env::var_os("SystemRoot").ok_or_else(Error::from_win32)?;
                Command::new(
                    PathBuf::from(system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
                )
                .creation_flags(windows::Win32::System::Threading::CREATE_NEW_CONSOLE.0)
                .current_dir(&self.path)
                .args(["-NoLogo", "-NoProfile", "-NoExit"])
                .spawn()?;
            }
            Action::OpenWith => {
                let path = HSTRING::from(self.path.as_path());
                unsafe {
                    SHOpenWithDialog(
                        None,
                        &OPENASINFO {
                            pcszFile: PCWSTR(path.as_ptr()),
                            oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION,
                            ..Default::default()
                        },
                    )?
                };
            }
            Action::Location if self.kind == Kind::Folder => {
                let parent = self.path.parent().unwrap_or(&self.path);
                Hit {
                    path: parent.into(),
                    ..self.clone()
                }
                .launch()?;
            }
            Action::Location => with_item(&self.target(), |item| unsafe {
                SHOpenFolderAndSelectItems(item, None, 0)
            })?,
            Action::Admin | Action::Properties => {
                let target = self.target();
                let path = HSTRING::from(target.as_path());
                if action == Action::Properties && target.is_absolute() {
                    unsafe { SHObjectProperties(None, SHOP_FILEPATH, &path, None).ok()? };
                    return Ok(None);
                }
                let mut info = SHELLEXECUTEINFOW {
                    cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                    fMask: SEE_MASK_NOASYNC | SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
                    lpVerb: if action == Action::Admin {
                        w!("runas")
                    } else {
                        w!("properties")
                    },
                    lpFile: PCWSTR(path.as_ptr()),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                unsafe { ShellExecuteExW(&mut info)? };
            }
            Action::Favorite | Action::Copy => unreachable!("handled by the notch"),
        }
        Ok(None)
    }

    fn shortcut(&self) -> Result<()> {
        let desktop = known_folder(FOLDERID_Desktop).ok_or_else(Error::from_win32)?;
        self.write_shortcut(&desktop)
    }

    fn write_shortcut(&self, desktop: &Path) -> Result<()> {
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
        with_item(&self.path, |item| unsafe { link.SetIDList(item) })?;
        let file: IPersistFile = link.cast()?;
        let name = self
            .name
            .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
        let mut temp = tempfile::Builder::new()
            .suffix(".lnk")
            .tempfile_in(desktop)?
            .into_temp_path();
        unsafe { file.Save(&HSTRING::from(temp.as_ref() as &Path), false)? };
        for i in 1..=999 {
            let label = if i == 1 {
                format!("{name}.lnk")
            } else {
                format!("{name} ({i}).lnk")
            };
            match temp.persist_noclobber(desktop.join(label)) {
                Ok(()) => return Ok(()),
                Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => {
                    temp = err.path
                }
                Err(err) => return Err(err.error.into()),
            }
        }
        Err(Error::from_win32())
    }
}

fn with_item(path: &Path, f: impl FnOnce(*const Common::ITEMIDLIST) -> Result<()>) -> Result<()> {
    let mut item = std::ptr::null_mut();
    unsafe { SHParseDisplayName(&HSTRING::from(path), None, &mut item, 0, None)? };
    let result = f(item);
    unsafe { CoTaskMemFree(Some(item.cast())) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_preserves_existing_files() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
        let folder = tempfile::tempdir().unwrap();
        let existing = folder.path().join("Notch.lnk");
        std::fs::write(&existing, b"existing").unwrap();
        let app = Hit {
            kind: Kind::App,
            name: "Notch".into(),
            path: std::env::current_exe().unwrap(),
        };
        app.write_shortcut(folder.path()).unwrap();
        assert_eq!(std::fs::read(&existing).unwrap(), b"existing");
        assert!(
            folder
                .path()
                .join("Notch (2).lnk")
                .metadata()
                .unwrap()
                .len()
                > 0
        );
        unsafe { CoUninitialize() };
    }
}
