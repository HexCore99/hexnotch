# wi-notch

wi-notch is a Windows 11 desktop overlay that brings the clock, media controls, notifications, prayer times, and a Pomodoro timer together at the top of your display. Hover over the notch to expand it.

## Getting started

wi-notch requires **Windows 11 x64**. It is distributed as a portable, unsigned executable.

1. Download the `-windows-x64.exe` asset from the [latest GitHub release](https://github.com/HexCore99/wi-notch/releases/latest).
2. Run the executable, then hover over the notch. Use the side arrows to switch pages, click the date to open the calendar, or select the gear to open Settings.

On builds with startup support, wi-notch opens when you sign in to Windows by default. You can change this in **Settings → General → Open on startup**. Click or right-click the wi-notch tray icon to open **Settings** or **Quit**. If the icon is hidden, open the arrow beside the Windows clock.

## Features

- **Clock and calendar** — See the time and date at a glance and browse months in the calendar.
- **Media and volume** — Control playback for supported Windows media sessions, see album art and playback progress, and view system volume and mute changes. Enable **Sync visualizer** for audio-reactive bars.
- **Notification center** — Preview incoming notifications, open their source apps, and dismiss individual notifications or clear Windows Notification Center in one action.
- **Pomodoro** — Name your 25-minute focus sessions, take 5-minute breaks, and take a 15-minute break after every fourth round.
- **Prayer times** — Look up cities offline and set reminders 10 minutes before a prayer or at its start. Calculation uses the Karachi method and Hanafi Asr, with Dhaka selected by default.
- **Clipboard** — Search and filter copied text, links, images, and files. Click an item to paste it into the previous app. History lives in memory until wi-notch exits. Use **Pause** on the Clipboard page or hide the page in **Settings → General** to stop collecting new items.
- **Customization** — Choose a display, adjust the notch position and appearance, customize animation timings and alert sounds, and reorder or hide pages.

## Windows notifications

Open the bell, select **Enable Windows notifications** if prompted, and approve the Windows permission request. You can manage access in **Windows Settings → Privacy & security → Notifications**.

wi-notch keeps notification text in memory. For supported browsers, it reads Windows notification history to open individual notifications.

## Updates

In portable builds that include the updater, open **Settings → Update** to check for a new release. **Download and update** verifies the download, replaces the current executable, and restarts wi-notch.

To update manually, close wi-notch and replace the executable with the latest release asset. Settings carry over because they are stored in `%LOCALAPPDATA%\wi-notch\settings.json`.

## Build from source

You’ll need Git, stable Rust with the `x86_64-pc-windows-msvc` toolchain, and Visual Studio or Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK. [Rust MSVC setup guide](https://rust-lang.github.io/rustup/installation/windows-msvc.html)

```powershell
git clone https://github.com/HexCore99/wi-notch.git
cd wi-notch
cargo test --locked
cargo build --release --locked
.\target\release\wi-notch.exe
```

For development with Windows notification access, enable Windows Developer Mode, close any running instance, and run `cargo run --locked`. Cargo registers and opens **wi-notch (Development)**. [Development packaging guide](packaging/README.md)

If Windows reports a missing `VCRUNTIME140.dll`, install the x64 Microsoft Visual C++ Redistributable. [Microsoft runtime downloads](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist#latest-supported-redistributable-version)

## Reporting issues

If you encounter a problem, include the wi-notch version, your Windows version, and steps to reproduce it. [GitHub Issues](https://github.com/HexCore99/wi-notch/issues)

## Credits

- The interface uses Zed’s GPUI through `gpui-pre` and its matching platform crate. [GPUI snapshot](https://crates.io/crates/gpui-pre/0.3.15)
- City data is adapted from the GeoNames `cities15000`, `admin1CodesASCII`, and `countryInfo` datasets under CC BY 4.0. [GeoNames datasets](https://download.geonames.org/export/dump/) · [License](https://creativecommons.org/licenses/by/4.0/)
- Selected icons come from Bootstrap Icons. [Icon license](assets/icons/LICENSE)
