# Test Windows notifications in wi-notch

Use an x64 Windows PC with Developer Mode enabled for the first registration. From the repository root, run `cargo run --locked`. Cargo builds the app, updates the executable in `%LOCALAPPDATA%\wi-notch\development-package`, and launches it with the same Windows identity as **Winoch** in Start. The registered folder survives `cargo clean`.

Click the bell, choose **Enable Windows notifications** if prompted, and allow access. Windows remembers the permission for later runs. Move the pointer away from the notch and trigger a toast in a Windows app to test it. Check **Settings → Privacy & security → Notifications** to change permission later.

Close wi-notch before running a new build. The Cargo command returns after asking Windows to launch the app. To build and register without launching, use `powershell.exe -NoProfile -File .\packaging\register-dev.ps1`. Add `-StageOnly` to stage the package without registering it.

To unregister the development app for your account, close it and run `Get-AppxPackage -Name HexCore99.WiNotch.Dev | Remove-AppxPackage` in PowerShell.

[Windows notification listener](https://learn.microsoft.com/en-us/windows/apps/develop/notifications/app-notifications/notification-listener) · [Development registration](https://learn.microsoft.com/powershell/module/appx/add-appxpackage?view=windows-11)

## Build a signed Windows x64 installer

The public installer is one executable with a signed MSIX inside it. It registers wi-notch for the current Windows user and opens the app. On first use of the notification center, Windows asks the user for permission to read notifications.

1. Build the MSIX with the exact subject of your signing certificate. Use a four-part package version higher than the last public package version and include the release's third-party notices.

   ```powershell
   powershell.exe -NoProfile -File .\packaging\build-installer.ps1 `
     -Publisher '<certificate subject>' -PackageVersion 0.1.0.2 `
     -NoticesDirectory '<path to third-party notices>'
   ```

2. Sign `target\installer\wi-notch-x64.msix` using a Windows-trusted code-signing certificate. [Microsoft's MSIX signing guide](https://learn.microsoft.com/en-us/windows/msix/package/signing-package-overview)
3. Bundle the signed package into the setup executable.

   ```powershell
   powershell.exe -NoProfile -File .\packaging\build-installer.ps1 `
     -SignedPackage .\target\installer\wi-notch-x64.msix
   ```

4. Sign and timestamp `target\installer\wi-notch-setup-x64.exe`. Verify its signature and test installation, launch, and the notification permission prompt on Windows 11 x64 with Developer Mode off before publishing.

## Publish a portable release

Update the version in `Cargo.toml` and refresh `Cargo.lock`. Push a new stable tag that matches the version, for example `v0.3.0`, from the release commit on `main`. The release workflow tests the tag and uploads `wi-notch-v0.3.0-windows-x64.exe` to GitHub Releases. Pushes to `main` run tests.

The portable updater uses the official GitHub release asset and its SHA-256 digest. Users on older builds first download a release with the **Update** section manually.
