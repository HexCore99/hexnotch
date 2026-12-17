use std::{env, fs, path::PathBuf};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/icons/hexnotch.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/icons/hexnotch.ico")
            .set("FileDescription", "HexNotch")
            .set("ProductName", "HexNotch")
            .set("OriginalFilename", "HexNotch.exe")
            .compile_for("HexNotch")
            .expect("Could not embed Windows app icon and version information");
    }

    const PORTABLE_RELEASE: &str = "WI_NOTCH_PORTABLE_RELEASE";
    println!("cargo:rerun-if-env-changed={PORTABLE_RELEASE}");
    println!("cargo:rustc-check-cfg=cfg(wi_notch_portable_release)");
    if env::var(PORTABLE_RELEASE).as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=wi_notch_portable_release");
    }

    const NOTIFICATION_WAV: &str = "WI_NOTCH_NOTIFICATION_WAV";
    println!("cargo:rerun-if-env-changed={NOTIFICATION_WAV}");

    let source = env::var_os(NOTIFICATION_WAV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("assets/sounds/notification.wav"));
    println!("cargo:rerun-if-changed={}", source.display());

    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    fs::copy(&source, output.join("notification.wav"))
        .unwrap_or_else(|error| panic!("Could not bundle {}: {error}", source.display()));
}
