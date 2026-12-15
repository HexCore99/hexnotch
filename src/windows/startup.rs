use std::{env, io, os::windows::ffi::OsStrExt};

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

// Shared with AppMutex in packaging/wi-notch.iss, independent of the exe path.
pub fn claim_instance() -> windows::core::Result<Option<std::os::windows::io::OwnedHandle>> {
    claim_mutex(w!(r"Local\HexCore99.WiNotch"))
}

fn claim_mutex(
    name: windows::core::PCWSTR,
) -> windows::core::Result<Option<std::os::windows::io::OwnedHandle>> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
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

pub fn request_administrator() -> io::Result<()> {
    restart(true)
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

pub fn restart(administrator: bool) -> io::Result<()> {
    let arguments = format!("--restart-after={}", std::process::id());
    if administrator {
        return launch_elevated(&format!("--administrator-requested {arguments}"));
    }
    // A direct child would inherit elevation. Ask the desktop shell to launch it.
    let executable = env::current_exe()?;
    launch_from_desktop(&executable, &arguments).map_err(io::Error::other)
}

pub(super) fn launch_from_desktop(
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
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    unsafe { OleInitialize(None).unwrap() };
    let result = desktop_launcher().map(drop);
    unsafe { OleUninitialize() };
    result.unwrap();
}

// Give the old instance time to flush state and release its tray icon and hotkeys.
pub fn wait_for_restart() {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let Some(pid) = env::args_os().find_map(|arg| {
        arg.to_str()?
            .strip_prefix("--restart-after=")?
            .parse::<u32>()
            .ok()
    }) else {
        return;
    };
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(handle, 5000);
            let _ = CloseHandle(handle);
        }
    }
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
