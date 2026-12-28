//! The first approved restart registers one on-demand launch for this account
//! and executable. The task never takes a command or arguments from its caller.
use std::{
    env,
    hash::{Hash, Hasher},
    os::windows::ffi::OsStrExt,
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, ERROR_FILE_NOT_FOUND, RPC_E_CHANGED_MODE, VARIANT_FALSE},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            TaskScheduler::*,
            Variant::VARIANT,
        },
    },
    core::{BSTR, HRESULT, Interface, Result},
};

pub const TASK_ARGUMENT: &str = "--administrator-task";
static STARTUP_ERROR: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

pub fn startup_error() -> Option<&'static str> {
    STARTUP_ERROR.get().copied()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    Continue,
    Exit,
    RequestApproval,
    Register,
}

pub fn plan(enabled: bool) -> Launch {
    // The updater must confirm this exact process before its rollback deadline.
    if env::var_os("WI_NOTCH_UPDATE_STARTUP_MARKER").is_some() {
        return Launch::Continue;
    }
    let scheduled = env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == TASK_ARGUMENT);
    decide(enabled, scheduled, super::is_administrator(), launch)
}

fn decide(
    enabled: bool,
    scheduled: bool,
    elevated: bool,
    run: impl FnOnce() -> Result<bool>,
) -> Launch {
    if scheduled {
        // Never relaunch recursively or honor a stale task after opt-out.
        return if enabled && elevated {
            Launch::Continue
        } else {
            Launch::Exit
        };
    }
    if !enabled {
        return Launch::Continue;
    }
    if elevated {
        return Launch::Register;
    }
    match run() {
        Ok(true) => Launch::Exit,
        Ok(false) => Launch::RequestApproval,
        Err(error) => {
            crate::diagnostic_error!("Couldn’t start the saved administrator task: {error}");
            let _ = STARTUP_ERROR
                .set("Windows couldn’t start the saved task. Running with standard permissions.");
            Launch::Continue
        }
    }
}

fn with_scheduler<T>(
    action: impl FnOnce(&ITaskService, &ITaskFolder, &BSTR, &Path) -> Result<T>,
) -> Result<T> {
    // Startup runs before GPUI initializes COM. Settings can already be in
    // another apartment, in which case its owner balances initialization.
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if initialized != RPC_E_CHANGED_MODE {
        initialized.ok()?;
    }
    let result = (|| unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let empty = VARIANT::default();
        service.Connect(&empty, &empty, &empty, &empty)?;
        let root = service.GetFolder(&BSTR::from(r"\"))?;
        let exe = env::current_exe().map_err(windows::core::Error::from)?;
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        service
            .ConnectedDomain()?
            .to_string()
            .to_lowercase()
            .hash(&mut hash);
        service
            .ConnectedUser()?
            .to_string()
            .to_lowercase()
            .hash(&mut hash);
        exe.as_os_str().to_ascii_lowercase().hash(&mut hash);
        let name = BSTR::from(format!("HexNotch-Administrator-{:016x}", hash.finish()));
        action(&service, &root, &name, &exe)
    })();
    if initialized.is_ok() {
        unsafe { CoUninitialize() };
    }
    result
}

fn definition(service: &ITaskService, exe: &Path) -> Result<ITaskDefinition> {
    // Pass native strings directly. schtasks rejected the old UTF-8 XML
    // declaration when it converted the temporary file to UTF-16.
    unsafe {
        let task = service.NewTask(0)?;
        let principal = task.Principal()?;
        principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
        principal.SetRunLevel(TASK_RUNLEVEL_HIGHEST)?;
        let settings = task.Settings()?;
        settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)?;
        settings.SetExecutionTimeLimit(&BSTR::from("PT0S"))?;
        settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE)?;
        settings.SetStopIfGoingOnBatteries(VARIANT_FALSE)?;
        let exec: IExecAction = task.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
        exec.SetPath(&BSTR::from_wide(
            &exe.as_os_str().encode_wide().collect::<Vec<_>>(),
        ))?;
        exec.SetArguments(&BSTR::from(TASK_ARGUMENT))?;
        Ok(task)
    }
}

pub fn remember() {
    if let Err(error) = register() {
        crate::diagnostic_error!("Couldn’t remember administrator permission: {error}");
        let _ = STARTUP_ERROR.set(
            "Windows couldn’t save administrator access for future launches. Check Task Scheduler.",
        );
    }
}

fn register() -> Result<()> {
    if !super::is_administrator() {
        return Err(E_ACCESSDENIED.into());
    }
    with_scheduler(|service, root, name, exe| unsafe {
        let task = definition(service, exe)?;
        // The interactive token and empty credentials bind this to the
        // connected user without storing a password or changing the task ACL.
        let empty = VARIANT::default();
        root.RegisterTaskDefinition(
            name,
            &task,
            TASK_CREATE_OR_UPDATE.0,
            &empty,
            &empty,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &empty,
        )?;
        Ok(())
    })
}

/// Only a missing registration needs another approval. A scheduler error
/// should leave the app usable with standard permissions.
fn launch() -> Result<bool> {
    with_scheduler(|_, root, name, _| unsafe {
        match root.GetTask(name) {
            Ok(task) => {
                task.Run(&VARIANT::default())?;
                Ok(true)
            }
            Err(error) if error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => Ok(false),
            Err(error) => Err(error),
        }
    })
}

pub fn remove() -> Result<()> {
    with_scheduler(
        |_, root, name, _| match unsafe { root.DeleteTask(name, 0) } {
            Err(error) if error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => Ok(()),
            result => result,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_is_requested_only_when_the_task_is_missing() {
        let unused = || panic!("unexpected scheduler launch");
        assert_eq!(decide(false, false, false, unused), Launch::Continue);
        assert_eq!(
            decide(true, false, false, || Ok(false)),
            Launch::RequestApproval
        );
        assert_eq!(decide(true, false, true, unused), Launch::Register);
        assert_eq!(decide(true, false, false, || Ok(true)), Launch::Exit);
        assert_eq!(decide(true, true, true, unused), Launch::Continue);
        assert_eq!(decide(false, true, true, unused), Launch::Exit);
        assert_eq!(decide(true, true, false, unused), Launch::Exit);
        assert_eq!(
            decide(true, false, false, || Err(E_ACCESSDENIED.into())),
            Launch::Continue
        );
    }

    #[test]
    #[ignore = "requires the Windows Task Scheduler service"]
    fn native_definition_round_trips_without_registration() -> Result<()> {
        with_scheduler(|service, _, _, _| unsafe {
            let path = Path::new(r"C:\Test & 開発\HexNotch.exe");
            let task = definition(service, path)?;
            let mut xml = BSTR::new();
            task.XmlText(&mut xml)?;
            let restored = service.NewTask(0)?;
            restored.SetXmlText(&xml)?;
            let mut level = TASK_RUNLEVEL_LUA;
            restored.Principal()?.RunLevel(&mut level)?;
            assert_eq!(level, TASK_RUNLEVEL_HIGHEST);
            let mut count = 0;
            restored.Triggers()?.Count(&mut count)?;
            assert_eq!(count, 0);
            let actions = restored.Actions()?;
            actions.Count(&mut count)?;
            assert_eq!(count, 1);
            let exec: IExecAction = actions.get_Item(1)?.cast()?;
            let mut command = BSTR::new();
            let mut arguments = BSTR::new();
            exec.Path(&mut command)?;
            exec.Arguments(&mut arguments)?;
            assert_eq!(command.to_string(), path.to_str().unwrap());
            assert_eq!(arguments.to_string(), TASK_ARGUMENT);
            Ok(())
        })
    }
}
