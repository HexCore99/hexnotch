# HexNotch

<img src="assets/icons/hexnotch-window.png" alt="HexNotch icon" width="96" height="96" />

**HexNotch (formerly WiNotch)** is a customizable desktop notch for Windows.

Hover over the notch on your chosen screen edge to search apps and files, control music, manage to-dos, write notes, pick GIFs, revisit clipboard history, and access Windows controls. Open the bell for notifications or toggle the FPS meter from Control Center. Move away and the notch shrinks back to a clock or a minimal strip.

## What you can do

| Find & reuse | Stay productive | Control your desktop |
| --- | --- | --- |
| [Search](#search) — apps, files, folders and Windows settings | [Tasks](#tasks-and-calendar) — list and Kanban board | [Music](#music) — Classic and Panorama players |
| [Clipboard](#clipboard) — search, pin, paste and drag | [Notes](#notes) — Markdown, rich text and a detached editor | [Control Center](#control-center) — quick controls and device pickers |
| [GIF picker](#gifs) — trending, search and favorites | [Pomodoro](#pomodoro) and [Timer](#timer) | [FPS meter](#fps-meter) — frame rate and hardware telemetry |
| [File Shelf](#file-shelf) — copy and move files | [Calendar](#tasks-and-calendar), [Screen Time](#screen-time) and [Prayer Times](#prayer-times) | [Notifications and popups](#notifications-and-popups) and [Task Manager](#task-manager) |

[Website](https://siabulhassan.com/hexnotch/) · [Download for Windows x64](https://github.com/HexCore99/hexnotch/releases/latest) · [Screenshots](#screenshots) · [Changelog](CHANGELOG.md) · [Build from source](#build-from-source) · [Report an issue](https://github.com/HexCore99/hexnotch/issues)

## Screenshots

[Watch the demos](https://siabulhassan.com/hexnotch/) or select a screenshot to see it at full size. The gallery uses sample data and includes some earlier layouts. Choose which tools appear in **Settings → Pages**.

### Plan and write

| [Task list](#tasks-and-calendar) | [Kanban board](#tasks-and-calendar) |
| :---: | :---: |
| ![Task list](docs/screenshots/tasks.webp) | ![Kanban board](docs/screenshots/task-board.webp) |
| [Markdown editor](#notes) | [Rendered checklist](#notes) |
| ![Markdown editor](docs/screenshots/notes.webp) | ![Rendered checklist](docs/screenshots/notes-preview.webp) |
| [Calendar and daily agenda](#tasks-and-calendar) | [Running countdown](#timer) |
| ![Calendar and daily agenda](docs/screenshots/calendar.webp) | ![Running countdown](docs/screenshots/countdown.webp) |
| [Pomodoro focus session](#pomodoro) | [Weekly focus history](#pomodoro) |
| ![Pomodoro focus session](docs/screenshots/pomodoro.png) | ![Weekly focus history](docs/screenshots/focus-history.png) |
| [Daily prayer schedule](#prayer-times) | [Daily and weekly app usage](#screen-time) |
| ![Daily prayer schedule](docs/screenshots/prayer.png) | ![Daily and weekly app usage](docs/screenshots/screen-time.png) |

### Find and share

| [Search and favorites](#search) | [Flyout Search](#search) |
| :---: | :---: |
| ![Brave and Zen in recent apps with favorite files](docs/screenshots/search.webp) | ![Flyout Search](docs/screenshots/flyout-current.webp) |
| [Clipboard history](#clipboard) | [Filter links](#clipboard) |
| ![Clipboard history](docs/screenshots/clipboard.png) | ![Filter links](docs/screenshots/clipboard-filter.webp) |
| [File Shelf selection](#file-shelf) | [Animated GIF results](#gifs) |
| ![File Shelf selection](docs/screenshots/shelf.png) | ![Animated GIF results](docs/screenshots/gif-results.webp) |
| [Find a PDF](#search) | [Find a video](#search) |
| ![Design Patterns PDF results](docs/screenshots/edit-query.webp) | ![Taskora video result](docs/screenshots/video-search.webp) |

### Music and system controls

| [Playback and volume](#music) | [Music visualizer](#music) |
| :---: | :---: |
| ![Playback and volume](docs/screenshots/music.png) | ![Music visualizer](docs/screenshots/visualizer.webp) |
| [Control Center](#control-center) | [Sound output picker](#control-center) |
| ![Control Center](docs/screenshots/quick-controls.webp) | ![Sound output picker](docs/screenshots/control-output.webp) |
| [Task Manager graphs and processes](#task-manager) | [FPS meter settings](#fps-meter) |
| ![Task Manager graphs and processes](docs/screenshots/task-manager.png) | ![FPS meter settings](docs/screenshots/fps-settings.webp) |

### Alerts and popups

| [Notification history](#notifications-and-popups) | [Incoming notification](#notifications-and-popups) |
| :---: | :---: |
| ![Notification history](docs/screenshots/notification-center.webp) | ![Incoming notification](docs/screenshots/notification-preview.webp) |
| [Volume indicator](#notifications-and-popups) | [Caps Lock feedback](#notifications-and-popups) |
| ![Volume indicator](docs/screenshots/volume-popup.webp) | ![Caps Lock feedback](docs/screenshots/caps-popup.webp) |

### Personalization

| [Collapsed clock](#features-and-behaviour) | [Minimal mode](#features-and-behaviour) |
| :---: | :---: |
| ![Collapsed clock](docs/screenshots/idle.webp) | ![Minimal mode](docs/screenshots/minimal-strip.webp) |
| [Ribbon indicator](#settings) | [Appearance settings](#themes-and-wallpaper) |
| ![Ribbon indicator](docs/screenshots/ribbon.webp) | ![Appearance settings](docs/screenshots/themes.webp) |
| [Light theme](#themes-and-wallpaper) | [Ocean theme](#themes-and-wallpaper) |
| ![Light theme](docs/screenshots/light.webp) | ![Ocean theme](docs/screenshots/ocean.webp) |
| [Page order and visibility](#pages) | [Global shortcuts](#global-shortcuts) |
| ![Page order and visibility](docs/screenshots/page-order.webp) | ![Global shortcuts](docs/screenshots/bindings.webp) |
| [Notification sounds](#notifications-and-popups) | [Prayer reminders](#prayer-times) |
| ![Notification sounds](docs/screenshots/sounds.webp) | ![Prayer reminders](docs/screenshots/reminders.webp) |

## Getting started

This source targets **Windows 11 x64** and **Windows 10 22H2 x64 (build 19045)** with a Direct3D 11 driver. Windows 10 desktop validation is pending. Earlier installers require Windows 11. On Windows 10, use a build that explicitly includes the [compatibility changes](docs/windows-compatibility.md).

1. Download **HexNotch-Setup-x64.exe** from a compatible [release](https://github.com/HexCore99/hexnotch/releases/latest) or use the supplied test installer. Both downloads are unsigned. Releases through v0.9.3 only offer the portable executable.
2. Quit any older copies from the system tray, run Setup, then open **HexNotch** from Start. Hover over the notch to expand it.
3. Choose a page from the dock or cycle through pages with the arrows. Click the date or calendar icon for your agenda, the Tasks page for your to-dos, the bell for notifications, or the gear for Settings.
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
| [Tasks and calendar](#tasks-and-calendar) | Organize to-dos in a list or Kanban board, set priorities and due dates, and review dated tasks in Calendar. |
| [Notes](#notes) | Create locally saved notes, switch between Markdown and rich text, or detach a note into its own window. |
| [Control Center](#control-center) | Adjust system volume, brightness, connectivity and more. Toggle the FPS meter. |
| [FPS meter](#fps-meter) | Display frame rate and hardware measurements when available. |
| [Timer](#timer) | Run a separate countdown timer with an alarm. |
| [Notifications and popups](#notifications-and-popups) | Click an alert to try its original action. Turn off notification popups to keep the bell history without interrupting your work. |
| [Themes and wallpaper](#themes-and-wallpaper) | Cards, controls, and text follow the notch theme. **Wallpaper** refreshes its colors when Windows updates the desktop image. |
| [Global shortcuts](#global-shortcuts) | Toggle a tool from another app or use **Alt+Left** and **Alt+Right** to switch pages while keeping the notch open. |

### Themes and wallpaper

Open **Settings → Appearance** to preview eleven themes. **Wallpaper** takes its background and accent colors from the desktop image. **Glass** lets the desktop show through. Choose **Light** for dark text on pale cards or a fixed color such as **Ocean** to keep the same look when the wallpaper changes. Open a custom color palette to adjust **Opacity** from 0–100%. The minimal-notch color and FPS label color keep separate opacity settings, preview changes while dragging, and save on release.

The notch, cards, buttons, search fields, and scrollbars change colors together over 220 ms. Switching themes again mid-transition starts from the colors currently on screen. With reduced motion enabled, the new colors appear immediately.

For the compact clock, choose **Ribbon**, **Glint**, or **Fan** as the ambient indicator, or select **None** to hide it.

### Alt+Tab

Turn on **Settings → Better Alt+Tab → Use HexNotch for Alt+Tab**. Choose **Carousel** for large previews or **All windows** for a grid. The selected window is larger and raised, with a strong frame and a “Selected” badge. Large grids page as you navigate.

Tap Alt+Tab to return to the previous window, or hold Alt after pressing Tab to browse live previews on the active display. The notch animates into a search bar. Press Tab again to move forward, Shift+Tab to go back, or use the arrows or mouse wheel. Release Alt or click a card to switch.

Start typing to filter window titles, or hold **Alt** and left-drag a card to rearrange the windows. Either action keeps the switcher open after releasing Alt. Press Enter to focus the selected window, or **1–9** to focus a numbered result directly. Backspace edits the search. Esc or a click outside the controls cancels. Delete or a middle click asks a window to close.

In Carousel, the dragged window stays selected and centred. Drag left to move the left neighbour behind it to the right, or drag right for the reverse. Hold the drag to either side to keep cycling through the neighbouring windows; move back toward where you started or release the mouse to stop. The window’s number and position counter change with its order, and number shortcuts always follow the displayed badges. Spring motion keeps repeated switches and reversals smooth. In All windows, hovering selects and zooms a preview just like Tab. Cards smoothly move into their new positions as you Alt-drag; the dragged preview follows the pointer and settles into the marked slot on release.

**Remember my order** keeps your arrangement while those windows are open in the current HexNotch session; **Reset order** returns to the current Windows stacking order. You can also enable **Focus a single match automatically**, which switches after a 650 ms pause when one search result remains.

This is off by default. Ctrl+Alt+Tab and Win+Tab still use Windows. If you also run PixelPerch, enable the Alt+Tab replacement in only one app.

### Search

Find **Apps**, **Files**, **Folders**, and Windows Settings or Control Panel entries by name. Use the optional animated flyout search with your configured shortcut (Alt+Space by default). **Apps** includes installed apps and standalone .exe files in your search locations. Executables also appear under **Files** for file operations. **All** combines the available result types. Click a match to open it, or navigate with the arrow keys and press **Enter**.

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

Enable **Always run as administrator** to search folders that require administrator access. This applies to the whole app. Choose **Restart now** and approve the Windows prompt once. HexNotch saves an on-demand task in Windows Task Scheduler for your account and this executable path. Later launches use that task. Turning the setting off removes it. Restart to return to standard permissions. Moving the executable or enabling the setting again requires a new approval.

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

Choose the **Classic** or **Panorama** layout in Settings to suit your preferred player style.

The speaker button mutes Windows output. The slider beside it changes system volume. To make the bars on the **compact notch** react to audio, turn on **Settings → General → Sync visualizer**.

### Pomodoro

Choose a saved session or select **+ New session** at the top of the Pomodoro page. Enter a name and press **Enter** or **Save** to select it. Switching sessions during a round keeps the timer running and credits elapsed time to the previous session.

Start a 25-minute focus round. Pause, resume, stop, or reset the timer. Take a five-minute break between rounds and a 15-minute break after every fourth round.

Open the chart in the upper right to review seven days of focus time. Select a day to compare topics, choose **Week** to return, or click the timer icon to resume the timer view. Pauses and breaks are excluded. Older entries without a topic appear as **Unassigned**.

Manage session names and repeating 30-second reminders in **Settings → Pomodoro**.

### Tasks and calendar

Open **Tasks** to manage your to-do list or switch to a Kanban board with **To Do**, **Doing**, and **Done** columns. Drag cards between columns, pin important tasks, and use All, Open, Done or Late filters. Each task supports a title, description, priority and optional due date.

Open **Calendar** from the notch date or calendar icon. Browse month or week views, select a day to see its agenda, and create or complete tasks. Priority-colored dots mark dates with tasks. **Today** returns to the current date. Dated tasks stay synchronized between the two views.

### Notes

Create multiple notes with editable titles and automatic local saving. Switch between Markdown (with preview and syntax-highlighted code) and rich text (headings, bold, italic, strikethrough, lists and checklists). Undo and redo edits, close a draft and reopen it later, or open and save Markdown and plain-text files.

Detach a note into a separate resizable window with pin and dock controls. HexNotch checks for external file changes before overwriting an existing note file.

### Control Center

Open the controls page to adjust volume and brightness, toggle Wi-Fi and Bluetooth, mute the microphone, switch dark mode, keep the screen awake or turn it off. Device pickers let you select output audio, microphone and brightness display, or view available Wi-Fi networks and Bluetooth devices. Availability depends on Windows, the hardware and permissions.

The **FPS meter** tile enables or disables the performance overlay. Its settings button opens the dedicated FPS meter preferences.

The **Power mode** tile shows the active Windows power plan. Click it to choose from your installed plans, including custom and manufacturer plans. The active plan is marked in the picker; **Settings** opens Windows power settings. This switches power plans rather than Windows' separate power-mode overlay. Windows or administrator policies may restrict changes.

Choose **App volume** for one slider and mute button per app. Sessions from the same executable are grouped across output devices; changing a control applies to all of that app's current sessions. The subtitle shows the output or the number of outputs and sessions. **Mixed levels** means the sessions have different volume or mute settings: the slider shows the highest volume, and the mute button shows **Unmute** only when all sessions are muted. Apps appear after they create an audio session. Select a row with **Up/Down**, adjust volume with **Left/Right**, press **Space** to mute or unmute, and **Esc** to go back. Moving a slider preserves mute states. The mixer refreshes while open and stops its worker when you leave it. Exclusive-mode audio may bypass Windows session volume controls.

### FPS meter

Turn on **Settings → FPS meter → Show on notch** to replace the clock or minimal strip with your readings while tracking. Select **Any foreground app** to see them outside games. Under **Readings**, switch items on or off and drag them into order. Readings run left to right on the top and bottom edges, and top to bottom on the left and right edges. Turn off **Show on notch** to return to the separate overlay with its saved layout and position.

Monitor FPS, average FPS, 1% lows, frame time, CPU, GPU, RAM and VRAM with configurable readings, typography and colors. Frame measurements depend on a supported foreground application and frame tracing; unsupported or unavailable readings are shown as a dash. See [performance meter sensors](#performance-meter-sensors) for temperature and power requirements.

### Timer

Use the standalone countdown timer to set a duration, pause or resume, and receive an alarm when time runs out. It is separate from Pomodoro focus sessions.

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
| **Appearance** | Preview eleven themes, including Wallpaper and Glass. Choose Top, Bottom, Left or Right under Position. Bottom sits above the taskbar. Left and Right stack the clock and page dock vertically. Choose Hanging for curved shoulders or Floating for an adjustable gap. Alt+drag along the edge to move the notch, or use Center to reset it. Set open and closed widths, heights, and corner radii independently. |
| **Timing & motion** | Choose Classic or Soft Spring animations and adjust the hover delay, close delay and popup duration. |
| **Display** | Choose a monitor, follow the Windows primary display, or select **Follow pointer**. |
| **Sounds** | Enable, preview, or replace the built-in sounds for Windows notifications, prayer reminders, and Pomodoro with custom WAV files. |
| **FPS meter** | Under **Typography**, set font size (10–32 px), weight (100–900), choose an installed font, or **Import font…** from a TTF/OTF file up to 20 MB. Imported fonts are copied into `%LOCALAPPDATA%\wi-notch\fonts` and loaded privately for HexNotch. Right-click a label in the preview or Readings list to rename it. Names are saved per reading; temperature stays in °C, power in W, and RAM/VRAM in GiB. |

### Pages

The page dock follows the selected screen edge. Turn off the dock placement switch in **Settings → Pages** to move it to the opposite side of the panel. On the left and right edges, the arrows and page transitions run vertically.

Drag pages into your preferred order. Adjust each page’s height with its inline slider. **Reset all heights to default** restores the shared height from Appearance for visible and hidden pages. Each page has a minimum height to keep controls visible.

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
| `tasks.json` | Shared Tasks and Calendar records, including priorities and due dates |
| `calendar-tasks.json` | Legacy calendar tasks (retained for migration) |
| `notes.json` | Notes and closed drafts |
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

- The Alt+Tab carousel and keyboard handling are adapted from PixelPerch by Rover1218. [MIT license](docs/PixelPerch-LICENSE)
- The interface uses Zed’s GPUI through `gpui-pre` and its matching platform crate. [GPUI snapshot](https://crates.io/crates/gpui-pre/0.3.15)
- City data is adapted from the GeoNames `cities15000`, `admin1CodesASCII`, and `countryInfo` datasets under CC BY 4.0. [GeoNames datasets](https://download.geonames.org/export/dump/) · [License](https://creativecommons.org/licenses/by/4.0/)
- Selected icons come from Bootstrap Icons. [Icon license](assets/icons/LICENSE)
