#![windows_subsystem = "windows"]

use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};

const PACKAGE: &[u8] = include_bytes!(env!("WI_NOTCH_SETUP_PACKAGE"));
const PUBLISHER: &str = env!("WI_NOTCH_SETUP_PUBLISHER");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CONFIRM_INSTALL: u32 = 0x21;
const SHOW_INFO: u32 = 0x40;
const SHOW_ERROR: u32 = 0x10;
const ID_OK: i32 = 1;

const INSTALL: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
try {
    Add-AppxPackage -Path $env:WI_NOTCH_SETUP_PACKAGE
    $package = Get-AppxPackage -Name HexCore99.WiNotch |
        Where-Object { $_.Publisher -eq $env:WI_NOTCH_SETUP_PUBLISHER } |
        Select-Object -First 1
    if (!$package) { throw 'Windows could not find the installed app.' }
    [Console]::WriteLine($package.PackageFamilyName)
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#;

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(
        owner: *mut std::ffi::c_void,
        text: *const u16,
        title: *const u16,
        flags: u32,
    ) -> i32;
}

fn show_dialog(message: &str, flags: u32) -> i32 {
    let title: Vec<u16> = "HexNotch Setup\0".encode_utf16().collect();
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    unsafe { MessageBoxW(ptr::null_mut(), text.as_ptr(), title.as_ptr(), flags) }
}

struct StagedPackage(PathBuf);

impl StagedPackage {
    fn create() -> io::Result<Self> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let directory = env::temp_dir().join(format!(
            "hexnotch-setup-{}-{}",
            std::process::id(),
            time.as_nanos()
        ));
        fs::create_dir(&directory)?;
        let staged = Self(directory);
        fs::write(staged.path(), PACKAGE)?;
        Ok(staged)
    }

    fn path(&self) -> PathBuf {
        self.0.join("hexnotch.msix")
    }
}

impl Drop for StagedPackage {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.path());
        let _ = fs::remove_dir(&self.0);
    }
}

fn install(windows: &Path) -> Result<String, String> {
    let staged = StagedPackage::create().map_err(|error| error.to_string())?;
    let output = Command::new(windows.join("System32/WindowsPowerShell/v1.0/powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", INSTALL])
        .env("WI_NOTCH_SETUP_PACKAGE", staged.path())
        .env("WI_NOTCH_SETUP_PUBLISHER", PUBLISHER)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| error.to_string())?;

    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }

    let family = String::from_utf8_lossy(&output.stdout);
    let family = family.trim();
    if !family.starts_with("HexCore99.WiNotch_")
        || !family
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err("Windows returned an unexpected package identity.".into());
    }
    Ok(family.to_owned())
}

fn main() {
    if show_dialog(
        "Install HexNotch for your Windows account? Close any running copy of HexNotch before continuing.",
        CONFIRM_INSTALL,
    ) != ID_OK
    {
        return;
    }

    let Some(windows) = env::var_os("SystemRoot").map(PathBuf::from) else {
        show_dialog(
            "Setup could not find the Windows system folder.",
            SHOW_ERROR,
        );
        std::process::exit(1);
    };
    let family = match install(&windows) {
        Ok(family) => family,
        Err(error) => {
            show_dialog(
                &format!("Windows could not install HexNotch.\n\n{error}"),
                SHOW_ERROR,
            );
            std::process::exit(1);
        }
    };

    if Command::new(windows.join("explorer.exe"))
        .arg(format!(r"shell:AppsFolder\{family}!WiNotch"))
        .spawn()
        .is_err()
    {
        show_dialog(
            "HexNotch is installed. Open it from the Start menu.",
            SHOW_INFO,
        );
    }
}
