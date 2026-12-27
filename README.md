# HexNotch

<img src="assets/icons/hexnotch-window.png" alt="HexNotch icon" width="96" height="96" />

**HexNotch (formerly WiNotch)** is a customizable desktop notch for Windows.

Hover at the top of your display to launch an app, move files, control music, or check your next task. Move away and the notch shrinks back to a clock or a minimal strip.

[Website](https://siabulhassan.com/hexnotch/) · [Download for Windows x64](https://github.com/HexCore99/hexnotch/releases/latest) · [Screenshots](#screenshots) · [Changelog](CHANGELOG.md) · [Build from source](#build-from-source) · [Report an issue](https://github.com/HexCore99/hexnotch/issues)

## Screenshots

All eight pages are shown in the Graphite theme with sample content. Choose which pages appear under **Settings → Pages**.

| [Music](#music) · Playback and volume | [Search](#search) · Recent apps and favorites |
| :---: | :---: |
| ![Moonlit Tide playing with an animated seek bar, playback buttons and volume slider](docs/screenshots/music.png) | ![Search filters above recent and favorite apps](docs/screenshots/search.png) |
| **[Clipboard](#clipboard) · Search and pin items** | **[File Shelf](#file-shelf) · Drag to copy or move** |
| ![Clipboard history with text and link cards, filters and pin buttons](docs/screenshots/clipboard.png) | ![A folder and three files on the shelf with Notes.txt selected for copying](docs/screenshots/shelf.png) |
| **[Screen Time](#screen-time) · Daily app usage** | **[Task Manager](#task-manager) · Live resource graphs** |
| ![Seven days of screen time and a breakdown of foreground and background use](docs/screenshots/screen-time.png) | ![CPU, memory, GPU, disk and network graphs above a process list](docs/screenshots/task-manager.png) |
| **[Pomodoro](#pomodoro) · Focus sessions** | **[Prayer Times](#prayer-times) · Daily schedule** |
| ![A 25-minute focus timer with the Design session selected](docs/screenshots/pomodoro.png) | ![The prayer schedule for Dhaka with a countdown to Asr](docs/screenshots/prayer.png) |

## Getting started

This source targets **Windows 11 x64** and **Windows 10 22H2 x64 (build 19045)** with a Direct3D 11 driver. Windows 10 desktop validation is pending. Earlier installers require Windows 11. On Windows 10, use a build that explicitly includes the [compatibility changes](docs/windows-compatibility.md).

1. Download **HexNotch-Setup-x64.exe** from a compatible [release](https://github.com/HexCore99/hexnotch/releases/latest) or use the supplied test installer. Both downloads are unsigned. Releases through v0.9.3 only offer the portable executable.
2. Quit any older copies from the system tray, run Setup, then open **HexNotch** from Start. Hover over the notch to expand it.
3. Choose a page from the bottom row or cycle through pages with the top arrows. Click the date or calendar icon for tasks, the bell for notifications, or the gear for Settings.
4. Open **Settings → Pages** to arrange your tools. Set up **Search** locations and **Shortcuts** to launch them from anywhere in Windows.

Click or right-click the HexNotch icon in the Windows system tray to open **Settings** or **Quit**. If the icon is hidden, expand the tray beside the Windows clock.

For a new installation, Setup uses `%LOCALAPPDATA%\Programs\HexNotch`. It reuses the installed directory when upgrading from WiNotch. To uninstall, quit HexNotch and select it under **Settings → Apps → Installed apps** (**Apps & features** on Windows 10). Settings and history remain in `%LOCALAPPDATA%\wi-notch`.

The versioned file ending in `-windows-x64.exe` runs directly without an uninstall entry. To remove a portable copy, turn off **Open on startup**, quit it and delete that executable. When switching to Setup, launch the installed copy once to apply your existing startup preference to the new location.

## Features and behaviour

Hover to return to the last page you were using, including an open calendar or notification list. The arrows cycle through visible pages in your chosen order, then Calendar and Notifications, and wrap around. The gear opens Settings in a separate window.

| Feature | How it behaves |
| --- | --- |
| [Music](#music) | Control the active player. Drag the waveform to seek on supported tracks, or use the volume slider to change Windows output volume. |
| [Search](#search) | Start with recent apps and favorites. Type a name to search, then use **Tab** or **Shift+Tab** to cycle through filters without clearing the query. |
| [Clipboard](#clipboard) | Click a card to paste into the previous app, or drag it to copy without changing the Windows clipboard. Pinned items survive **Clear**. |
| [GIFs](#gifs) | Search KLIPY, star favorites and paste animated GIFs into a chat. Requires a KLIPY key. |
| [File Shelf](#file-shelf) | Stage files and folders, then drag them out to copy or move them. Clearing the shelf leaves the originals in place. |
| [Screen Time](#screen-time) | Review seven days of app usage. Only foreground time counts toward the total. Hiding the page pauses tracking. |
| [Task Manager](#task-manager) | Monitor resource usage while the page is open. Leaving pauses sampling and preserves the graphs for your return. |
| [Pomodoro](#pomodoro) | Run focus rounds with timed breaks. The timer prompts you before each new phase, and only focus time counts toward your history. |
| [Prayer Times](#prayer-times) | Choose a city offline and get reminders ten minutes before a prayer or when it starts. |
| [Calendar and tasks](#calendar-and-tasks) | Select a date to add or complete tasks. Dots mark dates with tasks, and **Today** jumps back to the current date. |
| [Notifications and popups](#notifications-and-popups) | Click an alert to try its original action. Turn off notification popups to keep the bell history without interrupting your work. |
| [Themes and wallpaper](#themes-and-wallpaper) | Cards, controls, and text follow the notch theme. **Wallpaper** refreshes its colors when Windows updates the desktop image. |
| [Global shortcuts](#global-shortcuts) | Toggle a tool from another app or use **Alt+Left** and **Alt+Right** to switch pages while keeping the notch open. |

### Themes and wallpaper

Open **Settings → Appearance** to preview ten themes. **Wallpaper** takes its background and accent colors from the desktop image. **Glass** lets the desktop show through. Choose **Light** for dark text on pale cards or a fixed color such as **Ocean** to keep the same look when the wallpaper changes. Open a custom color palette to adjust **Opacity** from 0–100%. The minimal-notch color and FPS label color keep separate opacity settings, preview changes while dragging, and save on release.

The notch, cards, buttons, search fields, and scrollbars change colors together over 220 ms. Switching themes again mid-transition starts from the colors currently on screen. With reduced motion enabled, the new colors appear immediately.

For the compact clock, choose **Ribbon**, **Glint**, or **Fan** as the ambient indicator, or select **None** to hide it.

### Search

Find **Apps**, **Files**, or **Folders** by name. **Apps** includes installed apps and standalone .exe files in your search locations. Executables also appear under **Files** for file operations. **All** combines all three. Click a match to open it, or navigate with the arrow keys and press **Enter**.

- **Recent** shows up to 12 apps launched through HexNotch, newest first. **Favorites** holds pinned apps, files, and folders. Both groups appear side by side when the search field is empty.
- Type to see up to 60 ranked results. Toggle either group to revisit it without losing your query. Clear the field to restore both groups. **Ctrl+Backspace** removes the previous word. **Esc** closes a context menu or clears the query.
- Right-click a result to pin it, copy its path, or inspect its properties. You can also run an app as administrator, create a desktop shortcut, choose how to open a file, or open a folder in a terminal.
- Choose **Locations** or **Settings → Search** to add folders or whole drives. The defaults are Desktop, Documents, Downloads, and all fixed drives. Removing a location leaves the files untouched.

Use **Up** and **Down** to wrap through results. **Ctrl+Enter** reveals the selected file or folder in Explorer. **Tab** and **Shift+Tab** still cycle categories.

| Try typing | What it finds |
| --- | --- |
| `Reports\march` | Names containing `march` directly in a Reports folder |
| `march reports` | Both words in any order, with a folder and filename fallback when no names match |
| `resume` | Matches including `Résumé` |
| `invoice-??.pdf` | PDF filenames with exactly two characters after the dash |
| `*.mp4` | Names ending in `.mp4` |
| `budget ext:pdf,xlsx` | Budget PDFs and Excel workbooks |
| `kind:image -ext:gif` | Common image formats except GIF |
| `vsc` | Installed apps such as Visual Studio Code by initials |

A trailing slash limits matches to folders. Ranking considers exact names, filename stems, prefixes, word boundaries, name length and folder depth. Recent apps and favorites get a boost among the best matches.

Search indexes names and watches selected locations for changes. You can search during indexing, though results may be incomplete on large drives. Switching pages keeps the index ready. Disabling Search releases it, and enabling Search builds it again.

Enable **Settings → Search → Clear input when closed** to empty the query whenever Search closes or you switch to another page. This option is off by default.

If a result is missing, open **Settings → Search** and choose **Re-scan**. The scanner skips links and junctions to avoid loops, so add the target folder directly if a game library points to another drive.

Enable **Always run as administrator** to search folders that require administrator access. This applies to the whole app on its next launch. Choose **Restart now** to apply the change immediately. Windows may ask for approval, and some folders may still deny access.

### GIFs

Get an app key from [KLIPY](https://docs.klipy.com/getting-started). Open **Settings → GIFs**, paste the key and click **Save key**. HexNotch stores it in `%LOCALAPPDATA%\wi-notch\klipy.key` on this PC. You can also set `KLIPY_API_KEY` before launching HexNotch. The environment variable takes priority.

Focus your chat input and press **Ctrl+Shift+G**. Search or browse **Trending**, **Favorites** and **Recent**. Click the star on a tile to save or remove a favorite. HexNotch stores favorite and recent identifiers locally. Search queries and media requests go directly to KLIPY.

Left-click to copy the animated GIF as a Windows file attachment and request one paste. HexNotch keeps the selected attachment in a temporary file until the clipboard changes or HexNotch closes. HexNotch leaves the draft unsent. If you change windows during the download, paste manually. Some apps ignore file pastes. Right-click the GIF to copy its link instead.

### Clipboard

Search copied text, links, images, and files in a three-column grid. Filter by type, pin useful items, or click an entry to paste it into the previous app. **Pause** stops capture. Click **Clear** twice to remove unpinned items.

Drag a card into a compatible app to copy its full contents without changing the Windows clipboard. Press **Esc** to cancel. Files and folders always copy, even when File Shelf is set to **Move**. If any path in a group is unavailable, the whole drag is cancelled.

Some apps, including WhatsApp Desktop, accept files but ignore text dropped into the message box. Hold **Ctrl** as you start dragging text or a link to attach it as a UTF-8 `.txt` file. For inline text, click the card to paste into the previously focused field.

Image drags offer PNG data and a temporary PNG file. After a successful drop, HexNotch keeps temporary attachments for five minutes or until it quits. Apps that read attachments later may need a saved file instead.

When HexNotch runs as administrator, it asks Explorer to start a short-lived copy at standard permissions for Clipboard file and image drags. This lets desktop apps accept attachments without changing your administrator setting.

In **Settings → Clipboard**, choose a limit of 5–50 items and whether to keep history across restarts. By default, HexNotch saves up to 50 items locally across restarts.

### File Shelf

Drag files or folders onto the shelf while you switch windows. Use **Ctrl+click** or **Select all** to group items, choose **Copy** or **Move**, and drag them to the destination. Removing an item from the shelf leaves the original file in place. Shelf contents last until HexNotch quits.

### Music

The player shows the cover, title, artist and playback app. Use the playback buttons to skip tracks or pause and resume. The wavy part of the progress bar shows how much has played. Drag the marker to seek when the app supports it. The times below show elapsed and remaining time.

The speaker button mutes Windows output. The slider beside it changes system volume. To make the bars on the **compact notch** react to audio, turn on **Settings → General → Sync visualizer**.

### Pomodoro

Choose a session name and start a 25-minute focus round. Pause, resume, stop, or reset the timer. Take a five-minute break between rounds and a 15-minute break after every fourth round.

Open the chart in the upper right to review seven days of focus time. Select a day to compare topics, choose **Week** to return, or click the timer icon to resume the timer view. Pauses and breaks are excluded. Older entries without a topic appear as **Unassigned**.

Manage session names and repeating 30-second reminders in **Settings → Pomodoro**.

![Pomodoro focus totals for the last seven days](docs/screenshots/focus-history.png)

### Calendar and tasks

Click the date or calendar icon, browse months, and select a day. Type a task and press **Enter** or click **+**. Check off completed tasks or remove them with **×**. Dots mark dates with tasks. **Today** returns to the current date.

### Prayer Times

Look up cities offline and set reminders 10 minutes before a prayer or at its start. Dhaka is selected by default and uses the Karachi method with Hanafi Asr. In **Settings → Prayer Times** you can pick another calculation method (Muslim World League, ISNA, Umm al-Qura, Egyptian, Diyanet and more), switch Asr between Standard (Shafi’i, Maliki, Hanbali) and Hanafi, and choose how Fajr and Isha are estimated at high latitudes.

### Screen Time

Compare today with the past seven days, or select a day to see app usage. Only foreground time counts toward the total. Background time estimates how long previously used apps were running during active use. Hiding Screen Time in **Settings → Pages** pauses collection. The page stores seven days of app paths and totals locally in `%LOCALAPPDATA%\wi-notch\screen-time.json`. Use the trash button and confirm to erase the history.

### Task Manager

View CPU, RAM, GPU, disk, and network graphs while the page is open. Sampling pauses when you leave and resumes with the previous graph history when you return. Sort apps by CPU or memory, use × to request that an app close after confirmation, or open Windows Task Manager with ↗. GPU temperature appears when the AMD, Intel, or NVIDIA display driver exposes a sensor. The Windows sampler adapts [PixelPerch code under the MIT license](src/windows/task_manager/LICENSE).

Search, Clipboard, Screen Time, and Task Manager show draggable scrollbars when their lists overflow.

### Performance meter sensors

For direct CPU temperature and package power on supported Intel and AMD Zen processors, install [PawnIO](https://pawnio.eu/) if needed and run HexNotch as administrator. HexNotch includes the [signed sensor modules](assets/pawnio/README.md). It never installs a driver automatically. Power needs two samples, about a second apart.

The meter can also read Libre Hardware Monitor or Open Hardware Monitor through WMI, or use the hottest core and package power from a running Core Temp instance. CPU readings work independently of the GPU.

The meter checks Windows display drivers for GPU temperature, preferring busy adapters. NVIDIA telemetry can supply temperature and watts on active devices. On supported AMD GPUs, HexNotch reads total board power through the driver's ADLX library and falls back to GPU-only power when board power is unavailable. A compatible monitoring provider can supply missing readings. A dash means no reading is available. Some integrated GPUs have no separate temperature sensor.

### Notifications and popups

Preview incoming notifications, open their source apps, and dismiss individual notifications or clear Windows Notification Center in one action.

Open the bell, select **Enable Windows notifications** if prompted, and approve the Windows permission request. Manage access under **Settings → Privacy & security → Notifications** (**Privacy → Notifications** on Windows 10). Windows may restrict listener access for unpackaged apps. See the [package identity guide](packaging/README.md) if access is unavailable.

HexNotch keeps notification text in memory. Click a popup or a notification in the list to try its original action. HexNotch checks that the alert is still current, then looks up its original link or launch arguments in local Windows notification history. This read-only lookup depends on an undocumented Windows storage format. Windows may ask for confirmation before opening a custom link.

The receiving app decides which message or page opens. When HexNotch runs as administrator, a short-lived copy at normal desktop permissions delivers notification callbacks to apps such as Spark. The helper reads the original action from Windows history. Its temporary request contains the app ID, notification ID, timestamp and a payload hash.

If the action is unavailable or its handler takes more than three seconds to connect, HexNotch tries to focus or open the source app and leaves the notification in Windows Notification Center. NVIDIA App notifications with an `nvidiaapp:` link open the app directly. Click the notification in Windows Notification Center to try Windows’ own activation path. Removed or expired notifications are ignored.

In **Settings → Popups**, show or hide volume, microphone mute, Caps Lock, brightness, Bluetooth connection and notification popups independently. Brightness depends on Windows reporting the change. Turning off notification popups keeps notification history and sound preferences intact. The built-in notification sound is “Long Pop” by [Mixkit](https://mixkit.co/license/).

## Settings

| Section | Controls |
| --- | --- |
| **General** | Choose **Open on startup** where supported, **Minimize when idle** with an idle delay, **Always minimal** for a hoverable strip, and **Sync visualizer**. |
| **Appearance** | Preview ten themes, including Wallpaper and Glass. Choose Hanging for curved shoulders at the screen edge or Floating for an adjustable top gap. Set open and closed widths, heights, and corner radii independently. |
| **Timing** | Adjust the hover delay (250 ms), close delay (1 second), and popup duration (2.65 seconds). |
| **Display** | Choose a monitor, follow the Windows primary display, or select **Follow pointer**. |
| **Sounds** | Enable, preview, or replace the built-in sounds for Windows notifications, prayer reminders, and Pomodoro with custom WAV files. |
| **FPS meter** | Under **Typography**, set font size (10–32 px), weight (100–900), choose an installed font, or **Import font…** from a TTF/OTF file up to 20 MB. Imported fonts are copied into `%LOCALAPPDATA%\wi-notch\fonts` and loaded privately for HexNotch. Right-click a label in the preview or Readings list to rename it. Names are saved per reading; temperature stays in °C, power in W, and RAM/VRAM in GiB. |

### Pages

**Page dock at top** keeps page navigation above the content. Turn it off to move the dock to the bottom and show the date and time at the top.

Drag any of the eight pages into position. Adjust each page’s height with its inline slider. **Reset all heights to default** restores the shared height from Appearance for visible and hidden pages. Each page has a minimum height to keep controls visible.

Switching a page off stops its background work and releases its caches. Screen Time and Clipboard stop collecting data. Pomodoro saves elapsed focus time and pauses. Unsaved clipboard items and shelf paths remain available for the current session. Re-enabling a page restores its position.

### Global shortcuts

Assign **Toggle minimal mode** to switch the **Always minimal** preference on or off without opening Settings. This shortcut is unassigned by default.

Open **Settings → Shortcuts**, select an action, and press a combination. The default shortcuts are **Alt+Left** and **Alt+Right** for previous and next page, **Alt+Space** for Search, **Ctrl+Shift+V** for Clipboard, **Ctrl+Shift+G** for GIFs, and **Ctrl+Shift+M** for Music.

Press the same shortcut again to toggle the notch. Next and Previous switch pages on every press, including when you keep the modifier held and tap the shortcut key.

| Navigation | Open directly |
| --- | --- |
| Expand notch, shrink notch, next page, previous page | File search, Clipboard, Calendar, Music, GIFs |

Use **Ctrl**, **Alt**, or **Win** with a letter, number, arrow key, **Space**, or **Enter**. **Shift** is optional. You can also use **F1–F11**. Press **Esc** to cancel recording or **×** to clear a binding. Shortcuts skip hidden pages.

If a saved shortcut shows **Waiting**, another app may already own it. Release the combination in that app. HexNotch retries every two seconds while the shortcut is unavailable.

## Local data

Paste `%LOCALAPPDATA%\wi-notch` into File Explorer to open the data folder.

| File | Contents |
| --- | --- |
| `settings.json` | Preferences, page order, shortcuts, search locations, recent apps, and favorites |
| `calendar-tasks.json` | Tasks and completion status by date |
| `pomodoro-focus.json` | Daily focus totals and session topics |
| `screen-time.json` | Seven days of app paths and usage totals |
| `clipboard-history.sqlite3` | Clipboard history when persistence is enabled |

The search index is temporary and is deleted when it closes. Clipboard images use a lossless PNG and a small preview. With persistence enabled, full images are cached on disk.

## Updates

**Upgrading from WiNotch v1.2.0?** Quit WiNotch from the tray and run **HexNotch-Setup-x64.exe** in the same Windows account. For a portable copy, replace the old executable with the new portable download and run it once. This is a one-time manual download because the v1.2.0 updater cannot follow the GitHub repository redirect. [Upgrade and compatibility details](docs/rebranding.md)

In installed and portable releases, open **Settings → Updates** to check for a new release. **Download and update** verifies the download, replaces the current executable, and restarts HexNotch.

The **Change log** section below the update controls shows published GitHub release notes. Expand a version to read its notes, or choose **Load older releases** to browse the full release history.

To update manually, quit HexNotch and run the new Setup or replace your portable executable with the new portable file. Settings carry over because they are stored in `%LOCALAPPDATA%\wi-notch\settings.json`.

## Optional error reports

**Settings → General → Privacy & diagnostics → Send error reports** is off by default. If you enable it, HexNotch sends error categories, source code locations, timestamps, app version and a random report ID to the developer’s email through Cloudflare and Resend. Cloudflare receives your IP address. Raw error values, panic messages, personal file paths, clipboard content and device identifiers are omitted.

**Open logs** shows the local diagnostic file, which keeps up to 32 reports. Turning reporting off clears local reports and the delivery queue; a request already sending may finish. Reports already emailed remain in the developer’s inbox until deleted. See the [diagnostics implementation and deployment notes](feedback-worker/README.md#optional-automatic-error-reports).

## Build from source

You’ll need Git, stable Rust with the `x86_64-pc-windows-msvc` toolchain, and Visual Studio or Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK. [Rust MSVC setup guide](https://rust-lang.github.io/rustup/installation/windows-msvc.html)

```powershell
git clone https://github.com/HexCore99/hexnotch.git
cd hexnotch
cargo test --locked
cargo build --release --locked
.\target\release\HexNotch.exe
```

For development with Windows notification access, enable Windows Developer Mode, close any running instance, and run `cargo run --locked`. Cargo registers and opens **HexNotch**. [Development packaging guide](packaging/README.md)

If Windows reports a missing `VCRUNTIME140.dll`, install the x64 Microsoft Visual C++ Redistributable. [Microsoft runtime downloads](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist#latest-supported-redistributable-version)

## Reporting issues

If you encounter a problem, include the HexNotch version, your Windows version, and steps to reproduce it. [GitHub Issues](https://github.com/HexCore99/hexnotch/issues)

## Credits

- The interface uses Zed’s GPUI through `gpui-pre` and its matching platform crate. [GPUI snapshot](https://crates.io/crates/gpui-pre/0.3.15)
- City data is adapted from the GeoNames `cities15000`, `admin1CodesASCII`, and `countryInfo` datasets under CC BY 4.0. [GeoNames datasets](https://download.geonames.org/export/dump/) · [License](https://creativecommons.org/licenses/by/4.0/)
- Selected icons come from Bootstrap Icons. [Icon license](assets/icons/LICENSE)
