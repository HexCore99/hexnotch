# Test Windows notifications in HexNotch

The installer and package manifest target Windows 10 22H2 (19045) and Windows 11 x64. Follow the [desktop validation checklist](../docs/windows-compatibility.md) on both before claiming support. The release workflow records the actual runner OS. Its Windows Server smoke test cannot validate client rendering or permissions.

Use an x64 Windows PC with Developer Mode enabled for the first registration. From the repository root, run `cargo run --locked`. Cargo builds the app, updates the executable in `%LOCALAPPDATA%\wi-notch\development-package`, and launches it with the same Windows identity as **HexNotch** in Start. The registered folder survives `cargo clean`.

Click the bell, choose **Enable Windows notifications** if prompted, and allow access. Windows remembers the permission for later runs. Move the pointer away from the notch and trigger a toast in a Windows app to test it. Check **Settings → Privacy & security → Notifications** to change permission later.

Close HexNotch before running a new build. The Cargo command returns after asking Windows to launch the app. To build and register without launching, use `powershell.exe -NoProfile -File .\packaging\register-dev.ps1`. Add `-StageOnly` to stage the package without registering it.

To unregister the development app for your account, close it and run `Get-AppxPackage -Name HexCore99.WiNotch.Dev | Remove-AppxPackage` in PowerShell.

[Windows notification listener](https://learn.microsoft.com/en-us/windows/apps/develop/notifications/app-notifications/notification-listener) · [Development registration](https://learn.microsoft.com/powershell/module/appx/add-appxpackage?view=windows-11)

## Optional signed MSIX installer

This separate build path provides Windows package identity for the notification listener. The GitHub release workflow uses the unpackaged Inno Setup installer below.

1. Build the MSIX with the exact subject of your signing certificate. Use a four-part package version higher than the last public package version and include the release's third-party notices.

   ```powershell
   powershell.exe -NoProfile -File .\packaging\build-installer.ps1 `
     -Publisher '<certificate subject>' -PackageVersion 0.1.0.2 `
     -NoticesDirectory '<path to third-party notices>'
   ```

2. Sign `target\installer\hexnotch-x64.msix` using a Windows-trusted code-signing certificate. [Microsoft's MSIX signing guide](https://learn.microsoft.com/en-us/windows/msix/package/signing-package-overview)
3. Bundle the signed package into the setup executable.

   ```powershell
   powershell.exe -NoProfile -File .\packaging\build-installer.ps1 `
     -SignedPackage .\target\installer\hexnotch-x64.msix
   ```

4. Sign and timestamp `target\installer\HexNotch-MSIX-Setup-x64.exe`. Verify its signature and test installation, launch, and the notification permission prompt on both target systems with Developer Mode off before publishing.

## Publish the Windows installer and portable release

Update the version in `Cargo.toml` and refresh `Cargo.lock`. Push a new stable tag matching the version from the release commit on `main`. The workflow tests the tag and publishes `HexNotch-Setup-x64.exe` and `hexnotch-v<version>-windows-x64.exe`. Pull requests build both artifacts and smoke-test clean installation, uninstall, and an upgrade from the published WiNotch v1.2.0 installer. Only a matching release tag can publish.

To build Setup locally, stage the versioned executable in `target` using the release workflow's build flags. Run `ISCC.exe /DAppVersion=1.3.0 packaging/hexnotch.iss` with Inno Setup 6.4 or newer, substituting the Cargo version. The output is in `target`. Keep the AppId stable across upgrades and the AppMutex in sync with `src/windows/startup.rs`.

Both variants update from the versioned executable and its GitHub SHA-256 digest. Updating a portable copy leaves it portable. Run Setup once to register an installation.

WiNotch v1.2.0 users upgrade manually once. See the [migration strategy](../docs/rebranding.md) for the retained identifiers and updater limitation.
