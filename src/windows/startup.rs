use std::{
    env, io,
    os::windows::{ffi::OsStrExt, io::OwnedHandle},
    time::{Duration, Instant},
};

use windows::{
    ApplicationModel::{StartupTask, StartupTaskState},
    Win32::{
        Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_FILE_NOT_FOUND},
        Storage::Packaging::Appx::GetCurrentPackageFullName,
        System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW},
    },
    core::{HSTRING, w},
};

const STARTUP_TASK_ID: &str = "WiNotchStartup";

// Shared with AppMutex in packaging/hexnotch.iss, independent of the exe path.
const INSTANCE: windows::core::PCWSTR = w!(r"Local\HexCore99.WiNotch");

// A task scoped to this executable lets an opted-in user launch with the
// permissions already approved during the first elevated restart.
fn administrator_task_name() -> io::Result<String> {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    env::current_exe()?.hash(&mut hash);
    Ok(format!("HexNotch-Administrator-{:016x}", hash.finish()))
}

fn administrator_task_command() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("schtasks.exe");
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    command
}

pub fn register_administrator_task() -> io::Result<()> {
    if !is_administrator() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Administrator access is required.",
        ));
    }
    let executable = env::current_exe()?;
    let executable = executable
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let domain = env::var("USERDOMAIN").map_err(io::Error::other)?;
    let username = env::var("USERNAME").map_err(io::Error::other)?;
    let user = format!("{domain}\\{username}");
    let user = user
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Principals><Principal id="User"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><AllowStartOnDemand>true</AllowStartOnDemand><ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>
  <Actions Context="User"><Exec><Command>{executable}</Command></Exec></Actions>
</Task>"#
    );
    let mut file = tempfile::NamedTempFile::new()?;
    std::io::Write::write_all(&mut file, xml.as_bytes())?;
    let status = administrator_task_command()
        .args(["/Create", "/TN", &administrator_task_name()?, "/XML"])
        .arg(file.path())
        .arg("/F")
        .output()?;
    if status.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&status.stderr).into_owned(),
        ))
    }
}

pub fn launch_administrator_task() -> bool {
    let Ok(name) = administrator_task_name() else {
        return false;
    };
    administrator_task_command()
        .args(["/Run", "/TN", &name])
        .output()
        .is_ok_and(|output| output.status.success())
}

pub fn remove_administrator_task() -> io::Result<()> {
    let name = administrator_task_name()?;
    let query = administrator_task_command()
        .args(["/Query", "/TN", &name])
        .output()?;
    if !query.status.success() {
        return Ok(());
    }
    let result = administrator_task_command()
        .args(["/Delete", "/TN", &name, "/F"])
        .output()?;
    if result.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr).into_owned(),
        ))
    }
}

pub fn claim_instance() -> windows::core::Result<Option<OwnedHandle>> {
    for arg in env::args_os() {
        let Some(arg) = arg.to_str() else { continue };
        for (prefix, elevated) in [
            ("--standard-restart=", false),
            ("--elevated-restart=", true),
        ] {
            if let Some(id) = arg.strip_prefix(prefix).and_then(|id| id.parse().ok()) {
                return claim_restart(id, INSTANCE, elevated);
            }
        }
    }
    claim_mutex(INSTANCE)
}

fn claim_restart(
    id: u128,
    instance: windows::core::PCWSTR,
    elevated: bool,
) -> windows::core::Result<Option<OwnedHandle>> {
    if is_administrator() != elevated {
        return Ok(None);
    }
    // A standard process may not be allowed to open the elevated parent.
    // Announce readiness, then wait for its instance handle to disappear.
    let Some(_ready) = claim_mutex(windows::core::PCWSTR(ready_name(id).as_ptr()))? else {
        return Ok(None);
    };
    let start = Instant::now();
    loop {
        match claim_mutex(instance) {
            Ok(Some(handle)) => return Ok(Some(handle)),
            Err(error) if error.code() != windows::Win32::Foundation::E_ACCESSDENIED => {
                return Err(error);
            }
            _ if start.elapsed() >= Duration::from_secs(10) => return Ok(None),
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn claim_mutex(name: windows::core::PCWSTR) -> windows::core::Result<Option<OwnedHandle>> {
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
        System::Threading::CreateMutexW,
    };

    // Only the handle lifetime matters. Windows closes it even on a crash.
    let handle = unsafe { CreateMutexW(None, false, name)? };
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let handle = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    Ok((!exists).then_some(handle))
}

#[test]
fn duplicate_launch_is_blocked_until_the_first_handle_closes() {
    let name = HSTRING::from(format!(r"Local\WiNotch.Test.{}", std::process::id()));
    let name_ptr = windows::core::PCWSTR(name.as_ptr());
    let first = claim_mutex(name_ptr).unwrap().unwrap();
    assert!(claim_mutex(name_ptr).unwrap().is_none());
    drop(first);
    assert!(claim_mutex(name_ptr).unwrap().is_some());
}

pub fn is_administrator() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

// ShellExecuteEx and Explorer can pump window messages during UAC. Never
// run them inside a GPUI event callback while the view is borrowed.
pub fn restart_async(elevated: bool) -> io::Result<async_channel::Receiver<io::Result<()>>> {
    let (send, receive) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("HexNotch restart".into())
        .spawn(move || {
            let _ = send.try_send(restart(elevated));
        })?;
    Ok(receive)
}

// Called before GPUI starts or on the dedicated restart thread.
pub fn restart(elevated: bool) -> io::Result<()> {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    unsafe { OleInitialize(None)? };
    let pending = begin_restart(elevated);
    unsafe { OleUninitialize() };
    pending?.wait()
}

fn launch_elevated(arguments: &str) -> io::Result<()> {
    use windows::Win32::UI::{
        Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    };
    let executable = HSTRING::from(env::current_exe()?.as_path());
    let arguments = HSTRING::from(arguments);
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: windows::core::PCWSTR(executable.as_ptr()),
        lpParameters: windows::core::PCWSTR(arguments.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut launch) }.map_err(io::Error::other)
}

fn ready_name(id: u128) -> HSTRING {
    HSTRING::from(format!(r"Local\HexCore99.WiNotch.Ready.{id}"))
}

struct PendingRestart {
    id: u128,
    // Explorer reads the shortcut asynchronously.
    _shortcut: Option<tempfile::TempPath>,
}

impl PendingRestart {
    fn wait(self) -> io::Result<()> {
        use windows::Win32::{
            Foundation::CloseHandle,
            System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
        };
        let name = ready_name(self.id);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(handle) = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) } {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "HexNotch didn’t confirm the requested permissions. The current instance is still running.",
        ))
    }
}

fn begin_restart(elevated: bool) -> io::Result<PendingRestart> {
    let id = windows::core::GUID::new()?.to_u128();
    if elevated {
        launch_elevated(&format!("--elevated-restart={id}"))?;
        return Ok(PendingRestart {
            id,
            _shortcut: None,
        });
    }
    let arguments = format!("--standard-restart={id}");
    let executable = env::current_exe()?;
    let shortcut = launch_from_desktop(&executable, &arguments)?;
    Ok(PendingRestart {
        id,
        _shortcut: shortcut,
    })
}

// FindWindowSW can return no desktop dispatch. Explorer can still open a
// shortcut in the desktop session, including its separate argument string.
fn launch_shortcut(
    executable: &std::path::Path,
    arguments: &str,
) -> io::Result<tempfile::TempPath> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows::{
        Win32::{
            System::{
                Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
                SystemInformation::GetWindowsDirectoryW,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::Interface,
    };

    let mut directory = [0u16; 260];
    let length = unsafe { GetWindowsDirectoryW(Some(&mut directory)) } as usize;
    if length == 0 || length >= directory.len() {
        return Err(io::Error::other("Couldn’t locate Windows Explorer."));
    }
    let explorer = PathBuf::from(OsString::from_wide(&directory[..length])).join("explorer.exe");
    let shortcut = tempfile::Builder::new()
        .prefix("WiNotch-")
        .suffix(".lnk")
        .tempfile()?
        .into_temp_path();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(executable))?;
        link.SetArguments(&HSTRING::from(arguments))?;
        #[cfg(test)]
        link.SetShowCmd(windows::Win32::UI::WindowsAndMessaging::SW_HIDE)?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(shortcut.as_ref() as &std::path::Path), false)?;
    }
    std::process::Command::new(explorer)
        .arg(&shortcut)
        .spawn()?;
    Ok(shortcut)
}

pub(super) fn launch_from_desktop(
    executable: &std::path::Path,
    arguments: &str,
) -> io::Result<Option<tempfile::TempPath>> {
    match shell_execute(executable, arguments) {
        Ok(()) => Ok(None),
        Err(_) => launch_shortcut(executable, arguments).map(Some),
    }
}

pub(super) fn shell_execute(
    executable: &std::path::Path,
    arguments: &str,
) -> windows::core::Result<()> {
    use windows::{Win32::System::Variant::VARIANT, core::BSTR};
    let empty = VARIANT::default();
    let file = BSTR::from_wide(&executable.as_os_str().encode_wide().collect::<Vec<_>>());
    let launcher = desktop_launcher()?;
    unsafe { launcher.ShellExecute(&file, &VARIANT::from(arguments), &empty, &empty, &empty) }
}

fn desktop_launcher() -> windows::core::Result<windows::Win32::UI::Shell::IShellDispatch2> {
    use windows::{
        Win32::{
            System::{
                Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IDispatch, IServiceProvider},
                Variant::VARIANT,
            },
            UI::Shell::{
                IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows,
                SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
                ShellWindows,
            },
        },
        core::Interface,
    };
    let empty = VARIANT::default();
    unsafe {
        let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let desktop = shell.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desktop
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        // Explorer exposes the background object through IDispatch first.
        let view: IShellFolderViewDual = browser
            .QueryActiveShellView()?
            .GetItemObject::<IDispatch>(SVGIO_BACKGROUND)?
            .cast()?;
        let launcher: IShellDispatch2 = view.Application()?.cast()?;
        Ok(launcher)
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires an interactive Windows Explorer desktop"]
fn resolves_desktop_launcher_for_standard_restart() {
    verify_restart(false);
}

#[cfg(test)]
#[test]
#[ignore = "requires accepting the Windows administrator prompt"]
fn restarts_with_administrator_permissions() {
    assert!(!is_administrator());
    std::thread::spawn(|| verify_restart(true)).join().unwrap();
}

#[cfg(test)]
fn verify_restart(elevated: bool) {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    let id = windows::core::GUID::new().unwrap().to_u128();
    let instance = ready_name(id ^ 1);
    let first = claim_mutex(windows::core::PCWSTR(instance.as_ptr()))
        .unwrap()
        .unwrap();
    // Pass a unique test identifier through a libtest option the probe can read.
    let arguments =
        format!("--exact windows::startup::restart_probe --ignored --skip {id}-{elevated}");
    unsafe { OleInitialize(None).unwrap() };
    let result = if elevated {
        launch_elevated(&arguments).map(|_| None)
    } else {
        launch_shortcut(&env::current_exe().unwrap(), &arguments).map(Some)
    };
    unsafe { OleUninitialize() };
    let shortcut = result.unwrap();
    let path = shortcut.as_ref().map(|p| p.to_path_buf());
    PendingRestart {
        id,
        _shortcut: shortcut,
    }
    .wait()
    .unwrap();
    assert!(path.is_none_or(|p| !p.exists()));
    drop(first);
    // The probe acknowledges only after acquiring the released instance.
    PendingRestart {
        id: id ^ 2,
        _shortcut: None,
    }
    .wait()
    .unwrap();
}

#[cfg(test)]
#[test]
#[ignore = "child probe for Explorer restart"]
fn restart_probe() {
    let Some((id, elevated)) = env::args().next_back().and_then(|arg| {
        let (id, elevated) = arg.split_once('-')?;
        Some((id.parse::<u128>().ok()?, elevated.parse::<bool>().ok()?))
    }) else {
        return;
    };
    let instance = ready_name(id ^ 1);
    let _instance = claim_restart(id, windows::core::PCWSTR(instance.as_ptr()), elevated)
        .unwrap()
        .unwrap();
    let _done = claim_mutex(windows::core::PCWSTR(ready_name(id ^ 2).as_ptr()))
        .unwrap()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
}

pub fn is_packaged() -> bool {
    let mut length = 0;
    unsafe { GetCurrentPackageFullName(&mut length, None) != APPMODEL_ERROR_NO_PACKAGE }
}

pub async fn packaged_state() -> windows::core::Result<StartupTaskState> {
    StartupTask::GetAsync(&HSTRING::from(STARTUP_TASK_ID))?
        .await?
        .State()
}

pub async fn set_packaged_enabled(enabled: bool) -> windows::core::Result<StartupTaskState> {
    let task = StartupTask::GetAsync(&HSTRING::from(STARTUP_TASK_ID))?.await?;
    if enabled {
        task.RequestEnableAsync()?.await
    } else {
        task.Disable()?;
        task.State()
    }
}

pub fn set_portable_enabled(enabled: bool) -> io::Result<()> {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = w!("wi-notch");
    if !enabled {
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name) };
        return if result == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            result.ok().map_err(io::Error::other)
        };
    }

    let executable = env::current_exe()?;
    let command: Vec<u16> = [u16::from(b'"')]
        .into_iter()
        .chain(executable.as_os_str().encode_wide())
        .chain([u16::from(b'"'), 0])
        .collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            REG_SZ.0,
            Some(command.as_ptr().cast()),
            size_of_val(command.as_slice()) as u32,
        )
    }
    .ok()
    .map_err(io::Error::other)
}
