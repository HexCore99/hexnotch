use std::{env, fs, path::PathBuf};

fn main() {
    // FrameView ships with the NVIDIA app. Link its public client when the
    // build machine has the SDK, keeping other builds independent of it.
    println!("cargo:rustc-check-cfg=cfg(frameview)");
    println!("cargo:rerun-if-env-changed=FRAMEVIEW_SDK");
    if env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-msvc") {
        let sdk = env::var_os("FRAMEVIEW_SDK")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("ProgramFiles").unwrap_or_default())
                    .join(r"NVIDIA Corporation\FrameViewSDK\SDK\Public_Release")
            });
        let client = sdk.join("FvSDK_x64.lib");
        if client.is_file() {
            println!("cargo:rerun-if-changed={}", client.display());
            println!("cargo:rustc-cfg=frameview");
            println!("cargo:rustc-link-search=native={}", sdk.display());
            println!("cargo:rustc-link-lib=static=FvSDK_x64");
        }
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=src/windows/snip.cpp");
        println!("cargo:rerun-if-changed=src/windows/snip_annotations.h");
        println!("cargo:rerun-if-changed=src/windows/snip_toolbar.h");
        println!("cargo:rerun-if-changed=src/windows/snip_settings.h");
        println!("cargo:rerun-if-changed=src/windows/snip_pin.h");
        cc::Build::new()
            .cpp(true)
            .std("c++17")
            .flag_if_supported("/EHsc")
            .flag_if_supported("/utf-8")
            .file("src/windows/snip.cpp")
            .compile("hexnotch_snip");
        for library in [
            "uxtheme", "gdiplus", "comdlg32", "gdi32", "user32", "ole32", "shcore", "shell32",
            "uuid",
        ] {
            println!("cargo:rustc-link-lib={library}");
        }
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
