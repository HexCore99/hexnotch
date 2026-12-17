# Windows desktop compatibility

The same x64 executable targets Windows 10 22H2 build 19045 and Windows 11. **Windows 10 validation is pending.** Earlier Windows 10 builds are outside the target. The Inno installer and optional MSIX manifest both enforce the minimum. The portable file has no installer gate.

## What changed

The release installer previously required build 22000. [Inno Setup checks MinVersion before installation](https://jrsoftware.org/inno-setup/documentation/topic_setup_minversion.htm). The Appx manifest belongs to a separate packaging path.

On first window creation, a second failure could occur. The old frame setup propagated errors from [Windows 11 border and corner attributes](https://learn.microsoft.com/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute) to the startup assertion. The notch and Settings now request each decoration independently. Windows 10 can use the non-client rendering policy without the newer options. The notch still removes the caption, sets popup and topmost styles, and clips its own outline. No OS polling or extra drawing is needed.

## Runtime audit

- Both windows request GPUI transparency. GPUI Windows 0.3.15 resolves SetWindowCompositionAttribute dynamically and treats dark frame hints as optional. HexNotch does not request Mica or acrylic. Glass uses app colors and transparency. The release manifest requests PerMonitorV2 and common controls v6.
- GPUI uses D3D11, DirectComposition, DirectWrite 5 and [DXGI factory 6](https://learn.microsoft.com/windows/win32/api/dxgi1_6/nn-dxgi1_6-idxgifactory6). It tries adapters with feature levels 11.1, 11.0 and 10.1. Use a current graphics driver. A VM without suitable acceleration may fail independently of the OS version. Vsync uses DwmFlush with a sleep fallback.
- Shell search, file shelf and clipboard use Win32, COM and OLE. Tray, app shortcuts, keyboard hooks, display enumeration, DPI and power events use native Windows APIs. Check mixed scaling, focus, elevated app boundaries and Explorer restarts on real desktops.
- Media and Bluetooth depend on WinRT sessions and devices. Audio uses Windows endpoints. Power, brightness, mic and GPU data depend on available devices and drivers. Task Manager uses system queries, PDH and DXGI. NVIDIA temperature uses optional dynamically loaded NVML. Missing temperature on other GPUs is expected.
- Notification access can be denied or unavailable. The Inno and portable builds are unpackaged. The [optional identity package](../packaging/README.md) declares the listener capability. Toast artwork and original actions depend on the local Windows notification database schema. Failed lookups can leave artwork empty or open the source app instead. Windows 10 calls its notification surface Action Center.
- The release workflow builds x64 MSVC with static CRT, bundled SQLite and automatic installation enabled. Both unpackaged variants use the same signed-in user's Run key, settings directory and digest-checked update path. The optional package uses StartupTask and requires separate servicing. Do not replace an installed build with a local development build to test updates.
- The [hosted runner](https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md) is Windows Server. CI logs the actual OS, tests the minimum versions and simulates DWM failures. Tag builds also install twice, verify the shortcut and payload, start the release worker and uninstall. This does not establish desktop compatibility.

## Desktop validation checklist

Repeat on Windows 10 Pro 22H2 x64 (especially 19045.6466 with Vega 11) and Windows 11 x64. Include integrated and dedicated GPUs. Use a disposable standard account, Developer Mode off and a clean profile. Record winver, driver, GPU actually used, DPI, monitor layout, app version, file hashes and results per step. Use synthetic clipboard, notification and file data.

1. Quit other copies. Run the portable EXE before installing any extra runtime. Check for loader errors, visible notch and tray icon. Launch again and confirm only one instance. Quit from the tray.
2. Run HexNotch-Setup-x64.exe with /LOG="%TEMP%\HexNotch-install.log". Confirm the wizard opens, installation completes without elevation and **Launch HexNotch** works. Quit and relaunch via Start. Check shortcut target, duplicate prevention, Settings and Quit. Restart Explorer and check the tray icon returns.
3. Change theme, pages, shortcut, monitor and startup settings. Pin a clipboard entry and add a task. Sign out and back in. Confirm one launch. Quit and reinstall, then repeat over an older working installation where available. Confirm preferences, tasks and pins survive, including upgrades from the old Winoch path.
4. Check transparent corners against bright and dark backgrounds. Try Graphite, Light, Wallpaper and Glass, minimal mode and the gap. Hover, reverse mid-animation, switch pages rapidly and leave. Check alignment, topmost behavior, clicks outside the shape, keyboard focus, taskbar auto-hide and fullscreen apps. Open and close Settings repeatedly.
5. Test 100%, 125% and 150% scaling, a negative-origin secondary display, fixed and Follow pointer placement, primary changes, unplug/reconnect, sleep and resume. Check for seams, opaque rectangles and stale hit regions.
6. Play, pause, skip, seek and change volume. Switch players and close all players. Check album art and ambient indicators. Test battery/AC, volume, mic, Caps Lock, Bluetooth and brightness with and without devices.
7. Test notification allow, deny and unavailable states. Trigger a toast, inspect text and artwork, click through, dismiss and clear disposable alerts. Test expired alerts and app fallback. Record the packaging mode and whether Windows offers access.
8. Copy text, images and files. Pin, restart, paste into another app and cancel a drag. Copy and move disposable files through Shelf. Confirm file contents and originals. Search for an app, file and folder. Launch and reveal results, then rename and delete a fixture and verify the index updates.
9. Exercise all configured global shortcuts, calendar tasks, Pomodoro focus and break transitions, prayer city and reminders, sounds, Screen Time and Task Manager sorting. Check the sampling worker exits after leaving Task Manager.
10. Compare settled CPU, working set and GPU activity against the previous working build on the same hardware after indexing. Record a minute at rest, repeated hover reversals and media playback. Check frame pacing and growth after repeated Settings opens. Separate cold startup from idle.
11. With a newer compatible release available, check for updates from each unpackaged variant. Verify the replacement restarts, retains settings and stays at the same path. In a disposable fixture verify bad digests are rejected and failed startup rolls back. Avoid publishing a release just for testing.
12. Quit, uninstall from Apps & features (Windows 10) or Installed apps (Windows 11). Check the shortcut, installed executable and matching Run entry disappear and user data remains. Reinstall and check recovery. Report exact errors, sanitized Setup logs and any Application event faulting module.
