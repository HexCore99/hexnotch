use super::{Hit, Kind, known_folder, shell_string};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    Win32::{
        Foundation::{CO_E_APPNOTFOUND, ERROR_NO_ASSOCIATION},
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

// Games and portable programs often read assets relative to their working
// directory. Let the shell handle shortcuts, associations and AppsFolder IDs
// so existing "Start in" values and launch arguments remain authoritative.
fn program_directory(target: &Path) -> Option<HSTRING> {
    let ext = target.extension()?;
    if target.is_absolute()
        && ["exe", "com", "bat", "cmd"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
    {
        target.parent().map(HSTRING::from)
    } else {
        None
    }
}

fn execute(target: &Path, verb: PCWSTR) -> Result<()> {
    execute_with_parameters(target, verb, None)
}

fn execute_with_parameters(
    target: &Path,
    verb: PCWSTR,
    parameters: Option<&HSTRING>,
) -> Result<()> {
    let path = HSTRING::from(target);
    let directory = program_directory(target);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb,
        lpFile: PCWSTR(path.as_ptr()),
        lpParameters: parameters.map_or(PCWSTR::null(), |args| PCWSTR(args.as_ptr())),
        lpDirectory: directory
            .as_ref()
            .map_or(PCWSTR::null(), |dir| PCWSTR(dir.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if target.is_absolute() || !verb.is_null() {
        info.fMask |= SEE_MASK_INVOKEIDLIST;
    }
    unsafe { ShellExecuteExW(&mut info) }
}

// A shell class or a packaged app can own an extension without exposing
// a command. Only bypass the shell's generic unknown-file verb if none
// of these association mechanisms is present.
fn needs_chooser(target: &Path) -> bool {
    if !target.is_absolute() || program_directory(target).is_some() {
        return false;
    }
    let ext = target.extension().unwrap_or_default().to_string_lossy();
    if ["lnk", "url", "scr", "cpl", "msc", "msi"]
        .iter()
        .any(|s| ext.eq_ignore_ascii_case(s))
    {
        return false;
    }
    let suffix = HSTRING::from(format!(".{ext}"));
    let registered = [
        ASSOCSTR_PROGID,
        ASSOCSTR_COMMAND,
        ASSOCSTR_DELEGATEEXECUTE,
        ASSOCSTR_FRIENDLYAPPNAME,
    ]
    .into_iter()
    .any(|field| {
        let mut len = 0;
        // A size query returns S_FALSE when the requested string exists.
        unsafe {
            AssocQueryStringW(
                ASSOCF_INIT_IGNOREUNKNOWN,
                field,
                &suffix,
                w!("open"),
                None,
                &mut len,
            )
        }
        .is_ok()
            && len > 1
    });
    !registered && target.is_file()
}

fn missing_handler(error: &Error) -> bool {
    error.code() == CO_E_APPNOTFOUND || error.code() == ERROR_NO_ASSOCIATION.to_hresult()
}

fn open_folder(path: &Path) -> Result<()> {
    let system = std::env::var_os("SystemRoot").ok_or_else(Error::from_win32)?;
    Command::new(PathBuf::from(system).join("explorer.exe"))
        .arg(path)
        .spawn()?;
    Ok(())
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
        if let Some(system) = super::settings::target(&self.path).filter(|_| self.kind == Kind::App)
        {
            let verb = match action {
                Action::Open => PCWSTR::null(),
                Action::Admin => w!("runas"),
                _ => {
                    return Err(Error::from_hresult(
                        windows::Win32::Foundation::E_INVALIDARG,
                    ));
                }
            };
            let root = std::env::var_os("SystemRoot").ok_or_else(Error::from_win32)?;
            let directory = PathBuf::from(root).join("System32");
            let parameters = (!system).then(|| {
                HSTRING::from(format!(
                    "\"{}\",EditEnvironmentVariables",
                    directory.join("sysdm.cpl").display()
                ))
            });
            execute_with_parameters(
                &directory.join(if system {
                    "SystemPropertiesAdvanced.exe"
                } else {
                    "rundll32.exe"
                }),
                verb,
                parameters.as_ref(),
            )?;
            return Ok(None);
        }
        match action {
            Action::Open if self.kind == Kind::Folder => open_folder(&self.path)?,
            Action::Open if self.kind == Kind::File && needs_chooser(&self.path) => {
                return self.perform_sta(Action::OpenWith);
            }
            Action::Open => {
                if let Err(error) = execute(&self.path, PCWSTR::null()) {
                    if self.kind == Kind::File && missing_handler(&error) && self.path.is_file() {
                        return self.perform_sta(Action::OpenWith);
                    }
                    return Err(error);
                }
            }
            Action::Admin => execute(&self.target(), w!("runas"))?,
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
            Action::Location => with_item(&self.target(), |item| unsafe {
                SHOpenFolderAndSelectItems(item, None, 0)
            })?,
            Action::Properties => {
                let target = self.target();
                if target.is_absolute() {
                    let path = HSTRING::from(target.as_path());
                    unsafe { SHObjectProperties(None, SHOP_FILEPATH, &path, None).ok()? };
                } else {
                    execute(&target, w!("properties"))?;
                }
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
        if self.kind != Kind::Folder
            && let Some(dir) = program_directory(&self.path)
        {
            unsafe { link.SetWorkingDirectory(&dir)? };
        }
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
    #[ignore = "compiles and launches a temporary Windows executable"]
    fn executable_reads_its_own_relative_assets() {
        let temp = tempfile::tempdir().unwrap();
        let game = temp.path().join("Test Game 資料");
        std::fs::create_dir(&game).unwrap();
        let source = temp.path().join("probe.rs");
        let exe = game.join("Game.EXE");
        std::fs::write(game.join("asset.txt"), "loaded").unwrap();
        std::fs::write(
            &source,
            r#"
            #![windows_subsystem = "windows"]
            fn main() {
                let dir = std::env::current_exe().unwrap();
                let result = std::fs::read_to_string("asset.txt")
                    .unwrap_or_else(|_| std::env::current_dir().unwrap().display().to_string());
                std::fs::write(dir.with_extension("result"), result).unwrap();
            }
        "#,
        )
        .unwrap();
        assert!(
            Command::new("rustc")
                .arg(source)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
        let game_hit = Hit {
            kind: Kind::App,
            name: "Launch game".into(),
            path: exe.clone(),
        };
        game_hit.write_shortcut(temp.path()).unwrap();
        unsafe { CoUninitialize() };
        for (kind, path) in [
            (Kind::App, exe.clone()),
            (Kind::File, exe.clone()),
            (Kind::File, temp.path().join("Launch game.lnk")),
        ] {
            let hit = Hit {
                kind,
                name: "Game".into(),
                path,
            };
            hit.perform(Action::Open).recv_blocking().unwrap().unwrap();
            let output = exe.with_extension("result");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                if let Ok(value) = std::fs::read_to_string(&output)
                    && !value.is_empty()
                {
                    assert_eq!(value, "loaded");
                    std::fs::remove_file(&output).unwrap();
                    break;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }

    #[test]
    fn unknown_files_use_the_chooser_without_intercepting_programs_or_shortcuts() {
        let temp = tempfile::tempdir().unwrap();
        for (file, expected) in [
            ("test.winotch_unassigned_8ca329", true),
            ("game.EXE", false),
            ("Game.lnk", false),
            ("file.txt", false),
        ] {
            let path = temp.path().join(file);
            std::fs::write(&path, []).unwrap();
            assert_eq!(needs_chooser(&path), expected, "{file}");
        }
        assert!(!needs_chooser(temp.path()));
    }

    #[test]
    fn missing_association_is_distinct_from_access_denied_or_cancellation() {
        use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_CANCELLED};
        assert!(missing_handler(&CO_E_APPNOTFOUND.into()));
        assert!(missing_handler(&ERROR_NO_ASSOCIATION.into()));
        assert!(!missing_handler(&ERROR_ACCESS_DENIED.into()));
        assert!(!missing_handler(&ERROR_CANCELLED.into()));
    }

    #[test]
    fn only_direct_programs_override_the_working_directory() {
        for path in [
            r"shell:AppsFolder\Vendor.Game.exe",
            r"C:\Links\game.lnk",
            r"C:\Docs\file.pdf",
            "game.exe",
        ] {
            assert!(program_directory(Path::new(path)).is_none());
        }
        for path in [
            r"C:\Game.EXE",
            r"C:\run.cmd",
            r"C:\run.BAT",
            r"C:\program.com",
        ] {
            assert_eq!(
                program_directory(Path::new(path))
                    .unwrap()
                    .to_string_lossy(),
                r"C:\"
            );
        }
    }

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
        {
            let link: IShellLinkW =
                unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
            let file: IPersistFile = link.cast().unwrap();
            let shortcut = folder.path().join("Notch (2).lnk");
            let mut dir = [0u16; 1024];
            unsafe {
                file.Load(
                    &HSTRING::from(shortcut.as_path()),
                    windows::Win32::System::Com::STGM_READ,
                )
                .unwrap();
                link.GetWorkingDirectory(&mut dir).unwrap();
            }
            let len = dir.iter().position(|&c| c == 0).unwrap();
            assert_eq!(
                Path::new(&String::from_utf16(&dir[..len]).unwrap()),
                app.path.parent().unwrap()
            );
        }
        unsafe { CoUninitialize() };
    }
}
