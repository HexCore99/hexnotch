# wi-notch

wi-notch is a Windows 11 desktop overlay that brings the clock, media controls, notifications, prayer times, and a Pomodoro timer together at the top of your display. Hover over the notch to expand it.

## Getting started

wi-notch requires **Windows 11 x64**. It is distributed as a portable, unsigned executable.

1. Download the `-windows-x64.exe` asset from the [latest GitHub release](https://github.com/HexCore99/wi-notch/releases/latest).
2. Run the executable, then hover over the notch. Select an icon along the bottom to jump to a page or use the top arrows to cycle through pages. Click the date or calendar icon to open the calendar, or select the gear to open Settings.

On builds with startup support, wi-notch opens when you sign in to Windows by default. You can change this in **Settings → General → Open on startup**. Click or right-click the wi-notch tray icon to open **Settings** or **Quit**. If the icon is hidden, open the arrow beside the Windows clock.

## Features

- **Clock and calendar** — Click the date and choose a day. Type a task and press Enter or click **+**. Check off completed tasks, remove them with **×**, or click **Today** to jump back. Dots mark dates with tasks. Tasks are saved locally in `%LOCALAPPDATA%\wi-notch\calendar-tasks.json`.
- **Shortcuts** — In **Settings → Shortcuts**, select an action and press a key combination. Use Ctrl, Alt or Win with letters, numbers, arrows, Space or Enter, or use F1–F11. Shift is optional. Esc cancels recording and × clears a binding. Shortcuts start unassigned and work while wi-notch runs. If Windows cannot assign a saved shortcut, wi-notch retries every two seconds. Reassign or disable that shortcut in the other app to release it. Expand or shrink the notch, move between visible pages, or jump to Search, Clipboard, Calendar or Music. Hidden pages stay disabled.
- **Media and volume** — View album art, the artist and the source app. Click or drag the wavy playback bar to seek when the app supports it. The speaker toggles mute and the small slider adjusts Windows output volume. Enable **Sync visualizer** for audio-reactive bars.
- **Notification center** — Preview incoming notifications, open their source apps, and dismiss individual notifications or clear Windows Notification Center in one action.
- **Pomodoro** — Name your 25-minute focus sessions, take 5-minute breaks, and take a 15-minute break after every fourth round. Open the chart in the upper right for seven days of focus time. Click a day for a breakdown by session topic. Use Week to go back or the timer icon to resume the timer view. Older totals without topic information appear as Unassigned. Paused time and breaks are excluded. Daily totals are saved in `%LOCALAPPDATA%\wi-notch\pomodoro-focus.json`.
- **Pages** — Drag a page to insert it at a new position. Other pages slide out of its way. Click **+** to set a page-specific height and **−** to hide the slider. **Default** restores the shared height from Appearance, initially 285 px. Switching a page off stops its background work and releases its caches. Pomodoro saves elapsed focus time and pauses. Shelf paths and unsaved clipboard items stay available until you quit. Switching a page back on restores its position. Re-enabling Search rebuilds its index.
- **Prayer times** — Look up cities offline and set reminders 10 minutes before a prayer or at its start. Calculation uses the Karachi method and Hanafi Asr, with Dhaka selected by default.
- **Clipboard** — Search and filter copied text, links, images, and files. Click an item to paste it into the previous app. In **Settings → Clipboard**, set a history limit of 5–50 items and choose whether to keep history between app and PC restarts. Persistence is off by default. Clipboard images use a single lossless PNG and a small preview. With persistence enabled, full images are cached on disk. Windows bitmap formats are generated when you paste. Use **Pause** on the Clipboard page or hide the page in **Settings → Pages** to stop collecting new items.
- **Search** — Find installed apps, files, or folders by name. **All** combines the three categories. Click a result or use ↑, ↓, and Enter to open it. Right-click a result for actions specific to its type. **Pin to favorites** adds an item to the right side of the empty search view. The left side shows up to 12 apps recently launched from wi-notch, stored locally in settings. Toggle **Recent** and **Favorites** independently. Typing shows ranked results. You can revisit either tab without losing your query, and clearing it restores both. Ctrl+Backspace deletes the previous word. Escape closes the menu or clears the query. Use **Locations** or **Settings → Search** to select folders or entire drives. Files inside those locations are searchable. The defaults are Desktop, Documents, and Downloads. At startup, wi-notch indexes names in a temporary file and watches the selected locations for changes. The file is deleted when the index closes. You can search while it indexes. Large drives may take longer to finish. Switching pages keeps the index and up to 60 ranked matches. Removing a location leaves its contents untouched, and items under another selected folder or drive remain searchable.
- **Task Manager** — View CPU, RAM, GPU, disk, and network graphs while the page is open. Sampling pauses when you leave and resumes with the previous graph history when you return. Sort apps by CPU or memory, use × to request that an app close after confirmation, or open Windows Task Manager with ↗. GPU temperature appears on supported active NVIDIA adapters. The Windows sampler adapts [PixelPerch code under the MIT license](src/windows/task_manager/LICENSE).
- **Screen Time** — Compare today with the past seven days, or select a day to see app usage. Only foreground time counts toward the total. Background time estimates how long previously used apps were running during active use. Hiding Screen Time in **Settings → Pages** pauses collection. The page stores seven days of app paths and totals locally in `%LOCALAPPDATA%\wi-notch\screen-time.json`. Use the trash button and confirm to erase the history.
- **Popups** — Show or hide volume, microphone mute, Caps Lock, brightness, Bluetooth connection and notification popups independently. Brightness depends on Windows reporting the change. Turning off notification popups keeps notification history and sound preferences intact.
- **Animation → Behaviour** — Set the hover delay, close delay and popup time. The defaults are 250 ms, 1 second and 1.5 seconds respectively. Keyboard shortcuts open pages immediately.
- **Appearance** — Choose one of ten themes and preview the closed and open notch. Wallpaper samples the Windows wallpaper at launch. Glass uses a translucent background. Hanging curves outwards into the top edge of the screen. Floating enables the top gap. Adjust each state's width, height and corner radius independently. Each page has a minimum height to keep controls visible. Drag a slider to preview and release to save.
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
