use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{self, Command},
    thread,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use windows::Win32::{
    Foundation::APPMODEL_ERROR_NO_PACKAGE, Storage::Packaging::Appx::GetCurrentPackageFullName,
    System::Threading::CREATE_NO_WINDOW,
};

use super::Release;

const STARTUP_MARKER: &str = "WI_NOTCH_UPDATE_STARTUP_MARKER";

pub struct PortableInstall {
    target: PathBuf,
}

impl PortableInstall {
    pub fn detect() -> Result<Self, &'static str> {
        if !cfg!(wi_notch_portable_release) {
            return Err("Automatic installation is available in official Windows releases.");
        }
        let mut length = 0;
        if unsafe { GetCurrentPackageFullName(&mut length, None) } != APPMODEL_ERROR_NO_PACKAGE {
            return Err("Use the official release page to update this Windows package.");
        }
        let target = env::current_exe().map_err(|_| "Couldn’t find the running executable.")?;
        let directory = target.parent().ok_or("Couldn’t find the app folder.")?;
        let metadata = target
            .metadata()
            .map_err(|_| "Couldn’t read the running executable.")?;
        if metadata.permissions().readonly() {
            return Err("The app file is read-only. Use the release page to update.");
        }
        tempfile::tempfile_in(directory).map_err(
            |_| "HexNotch can’t write to its app folder. Use the release page to update.",
        )?;
        Ok(Self { target })
    }

    pub fn prepare(self, release: &Release, progress: impl FnMut(u64)) -> Result<(), String> {
        self.prepare_inner(release, progress)
            .map_err(|error| error.to_string())
    }

    fn prepare_inner(
        self,
        release: &Release,
        progress: impl FnMut(u64),
    ) -> Result<(), Box<dyn std::error::Error>> {
        let executable = self.target;
        let directory = executable.parent().ok_or("Couldn’t find the app folder.")?;
        let transaction = tempfile::Builder::new()
            .prefix(".wi-notch-update-")
            .tempdir_in(directory)?;
        let original_digest = {
            let mut executable = fs::File::open(&executable)?;
            let mut digest = Sha256::new();
            io::copy(&mut executable, &mut digest)?;
            format!("{:x}", digest.finalize())
        };
        let mut pending = fs::File::create(transaction.path().join("new.exe"))?;
        release.download(&mut pending, progress)?;
        pending.sync_all()?;
        drop(pending);

        let powershell = env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("Couldn’t locate Windows PowerShell.")?
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let command = include_str!("install.ps1");
        let encoded = STANDARD.encode(
            command
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        let ready = transaction.path().join("helper-ready");
        let mut helper = Command::new(powershell)
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
            .creation_flags(CREATE_NO_WINDOW.0)
            .env("WI_NOTCH_UPDATE_TARGET", &executable)
            .env("WI_NOTCH_UPDATE_TRANSACTION", transaction.path())
            .env("WI_NOTCH_UPDATE_PARENT_PID", process::id().to_string())
            .env("WI_NOTCH_UPDATE_ORIGINAL_DIGEST", original_digest)
            .env("WI_NOTCH_UPDATE_NEW_DIGEST", &release.digest)
            .env("WI_NOTCH_UPDATE_VERSION", release.version.to_string())
            .env_remove(STARTUP_MARKER)
            .env_remove("WI_NOTCH_UPDATE_FAILURE")
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = helper.try_wait()? {
                let error = fs::read_to_string(transaction.path().join("helper-error"))
                    .unwrap_or_else(|_| format!("Couldn’t start the updater ({status})."));
                return Err(error.into());
            }
            if ready.is_file() {
                // The helper owns the transaction after signaling it is waiting for this app.
                let _ = transaction.keep();
                return Ok(());
            }
            if Instant::now() >= deadline {
                let _ = helper.kill();
                let _ = helper.wait();
                return Err("The updater did not start. Try again.".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

pub fn confirm_startup() {
    if let Some(marker) = env::var_os(STARTUP_MARKER)
        && let Err(error) = fs::File::create_new(marker)
    {
        crate::diagnostic_error!("Couldn’t confirm that the updated app started: {error}");
    }
}
