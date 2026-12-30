# Changelog

User-visible changes to HexNotch and its earlier releases as WiNotch.

## v1.10.0

### Added

- Dock the notch to the top, bottom, left, or right screen edge. Adjust its position, length, thickness, and gap in Appearance.
- Show live FPS and selected hardware readings directly on the notch, including in minimal mode. Reorder readings and preview the strip in Settings.
- Create and switch Pomodoro sessions directly from the notch with a scrollable session picker and inline creation. Switching mid-round keeps the timer running and credits elapsed focus to the previous session.

### Improved

- Use Windows Task Scheduler's native API for remembered administrator startup, with clearer errors and a fallback to standard permissions.
- Improved icon contrast across themes, calendar task markers, note panels, and game detection for FPS tracking.
- Refined notch transitions, clock updates, and music wave rendering. Reduced unnecessary sensor and frame processing work.
- Isolated hardware sensor collection in a worker process and requested only the readings in use.
- Refreshed the README with feature tables and an expanded screenshot gallery.

### Removed

- Removed the experimental Window Manager and its tiling controls.

### Thanks to contributors

- [@IstiauqAhmedSiam](https://github.com/IstiauqAhmedSiam) for notch positioning improvements, including Alt + drag, Escape to cancel, and the Center control.

## v1.9.0

### Added

- Added a GIF page with KLIPY search, Trending, Favorites, and Recent tabs. Configure a KLIPY API key in Settings → GIFs to get started.
- Added GIF copying, pasting, and dragging to other apps. Pasted GIFs also appear in Clipboard history with thumbnails.
- Added a shortcut to open GIFs while a chat input is focused.
- Added the ability to close and reopen notes while keeping their drafts, plus a draggable scrollbar in note text fields.
- Added horizontal notch positioning. Use Alt + left-drag to move the notch, press Esc to cancel, or choose Center in Appearance to reset its position.

### Improved

- GIFs pasted or dropped into WhatsApp Desktop are converted to silent H.264 video to preserve animation. Other apps continue to receive the original GIF.
- Improved paste destination tracking and detection of elevated drop targets.
- Improved changelog rendering for links and installation instructions in Settings.

### Thanks to contributors

- [@IstiauqAhmedSiam](https://github.com/IstiauqAhmedSiam) for draggable notch positioning, the Center control, and drag cancellation in [PR #14](https://github.com/HexCore99/hexnotch/pull/14).

## v1.8.2

### Added

- Added page name labels when hovering over navigation icons. Labels appear above the icons when the dock is at the bottom.
- Added a Classic music player layout alongside Panorama, with previews in Settings.
- Added a configurable shortcut to switch between minimal and normal notch modes.
- Added options to open note files and save notes to a chosen folder as Markdown or plain text.
- Added a separate, resizable Notes window with pin and dock controls.

### Improved

- Improved file dragging when HexNotch runs as administrator and preserved the selected copy or move mode.
- Added protection against overwriting note files changed outside HexNotch.
- Refined rich text editing and formatting behavior when editing selections.

### Requested Feature

- Classic music player.
- Shortcut for minimal and normal notch modes.
- Save notes in a folder.

### Thanks to contributors

- [@IstiauqAhmedSiam](https://github.com/IstiauqAhmedSiam) for adding navigation hover labels and positioning them for the bottom dock in [PR #15](https://github.com/HexCore99/hexnotch/pull/15).

## v1.8.1

### Fixed

- Convert note content when switching between Markdown and rich text, rather than only changing the editing mode.
- Preserve supported formatting during conversion, including headings, bold, italic, strikethrough, lists, and checklists.
- Preserve original source and formatting when switching back without further edits.
- Keep cursor and selection positions aligned with converted text.
- Reset stale composition, drag, and text-layout state after switching modes.

### Improved

- Preserve heading levels during Markdown conversion.
- Avoid copying saved alternate note content on every rich text redraw.
- Include retained alternate content in undo-history memory accounting.

## v1.8.0

### Added

- Added a Notes page with multiple notes, editable titles, automatic local saving, and deletion confirmation.
- Added Markdown editing and preview, including syntax highlighting for code.
- Added a rich text editor with headings, bold, italic, strikethrough, lists, checklists, paragraph sizes, and font weights.
- Added undo and redo support for note editing.
- Added Classic and Soft Spring notch motion options with an animated preview in Settings.

### Improved

- Refined page transitions, including changing direction during an ongoing transition.
- Added animated filter selections and smoother scrolling in Search and Clipboard.
- Reorganized the Settings sidebar into groups with animated selection feedback.
- Refined Settings colors, icons, labels, and page controls.
- Reduced the search index's memory cache and compacted tracking of outdated entries.
- Removed the wallpaper watcher from application startup.

## v1.7.21

### Fixed

- Fixed the release test so version updates no longer fail the build.

### Improved

- Remember administrator mode through Windows Task Scheduler after the first approval, so later launches can run without another elevation prompt.
- Remove the scheduled task when administrator mode is turned off.
- Explain how Windows remembers the administrator setting in Permissions settings.

## v1.7.2

### Improved

- Remember administrator mode through Windows Task Scheduler after the first approval, so later launches can run without another elevation prompt.
- Remove the scheduled task when administrator mode is turned off.
- Explain how Windows remembers the administrator setting in Permissions settings.

## v1.5.1

### Added

- Added the Cream theme in Appearance settings, with a warm off-white background, beige cards, and golden-brown accents.

### Improved

- Moved task creation and editing into a centered popup shared by Tasks and Calendar, with fields for the title, description, priority, and due date.
- Made the New task button compact and kept it outside the scrolling task area.
- Improved page-height sliders so the entire track is usable for each page's supported range. Tasks remains adjustable from 340 to 420 pixels.

### Fixed

- Prevented partially visible Kanban cards from appearing at the edges of scrolling columns.
- Fixed double-digit page numbering and aligned page-height controls in Settings.
- Aligned the priority-colored task indicators beneath dates in month and week views. Both views now show up to five task dots and a count for additional tasks.

## v1.5.0

### Tasks and Kanban

- Added a dedicated Tasks page with list and drag-and-drop Kanban views for To Do, Doing, and Done.
- Added All, Open, Done, and Late filters, task counts, four priority levels, optional due dates, pinning, and manual ordering.
- Added task creation, editing, deletion, and completion with a collapsible editor. Long descriptions wrap and scroll while editing.
- Added a compact animated date picker with quick options for Today, Tomorrow, In a week, and No date.
- Added bulk completion and a Clear done confirmation that highlights the exact tasks scheduled for deletion.

### Calendar

- Redesigned the expanded Calendar with animated month and week views, priority-colored date indicators, and a scrollable daily agenda.
- Connected Calendar and Tasks through shared local storage. Creating, editing, completing, or deleting a dated task in either view updates both.
- Added a Today shortcut and separate month and week browsing, while keeping the selected day's agenda visible until another date is selected.
- Added one-time migration of existing Calendar tasks into the shared task list, preserving the original Calendar data file as a backup.

### Appearance

- Applied the active HexNotch theme to the new task list, board, calendar, and date picker.
- Added Tasks to the configurable page order and visibility settings, with a taller default panel for the new layouts.

## v1.4.0

- Added a Quick Controls panel for common Windows controls.
- Added device selection for audio, network, and display controls.
- Added a minimal color option and refined notch interactions and hover behavior.
- Added a setting to choose the flyout search animation.
- Added choosing notch behavior from system tray

## v1.3.0–v1.3.1

- Renamed WiNotch to HexNotch, including the Windows application, downloads, and product website. Refreshed the app icons and logo.
- Added live brightness and volume control by dragging their feedback popups. Brightness availability depends on display support.
- Improved search with Windows Settings and Control Panel entries, a searchable settings catalogue, and an animated flyout search overlay. Flyout search is enabled by default, and Escape dismisses it.
- Added live page-height previews and polished the search overview.
- Updated the installer to upgrade existing WiNotch installations in place. Settings and history stay in the same data folder, and the Start menu shortcut and startup registration are updated.
- Updated the updater to use the renamed GitHub repository. WiNotch v1.2.0 users need a one-time manual upgrade before in-app updates work again.

See the [v1.3.0 release notes](docs/releases/v1.3.0.md) for upgrade steps and [GitHub Releases](https://github.com/HexCore99/hexnotch/releases) for downloads.

## v1.1.0–v1.2.0

- Added Windows 10 22H2 x64 as a distribution target alongside Windows 11 x64.
- Improved notch hover targets, including the visible shoulders, and added contrast behind monochrome notification icons.
- Added a tray display menu and made history clearing asynchronous.
- Added system settings to search and Escape dismissal for search interactions.
- Added an optional flyout search overlay with an animated ribbon transition, then enabled it by default.
- Added live previews while adjusting page heights.
- Added configurable prayer calculation methods and high-latitude rules.

## v0.9.3–v1.0.0

- Added drag-and-drop support for clipboard content and the File Shelf, plus palette-based theming.
- Added a Windows installer and prevented multiple app instances.
- Improved notification permission restarts and notification click action recovery.
- Rebranded the app from Winoch to WiNotch and refreshed the settings UI.
- Added selectable prayer calculation methods and high-latitude rules.
- Improved document search and added system settings search entries.

## v0.8.0–v0.9.1

- Added an option to always run as administrator, including elevation and restart support.
- Added expandable, paginated details for search scanning issues and made calendar layout responsive.
- Added a GIF and emoji picker to TODO.
- Added a showcase production pipeline and a separate task manager worker.
- Improved music timeline recovery, added compact clock ambient marks, and restored notification actions.
- Updated default settings and improved restarting Explorer after leaving administrator mode.

## v0.6.0–v0.7.7

- Added Search, Task Manager, Screen Time, global shortcuts, and a tray icon.
- Added a searchable Windows app and file catalogue, scrollbars, and a settings icon.
- Improved task manager process grouping and listing.
- Added toggle behavior to notch shortcuts and improved repeated keyboard navigation.
- Simplified page reordering, added inline page-height sliders, and unified page navigation.
- Redesigned Appearance settings and updated default settings.
- Optimized Windows release builds.

## v0.3.0

- Added the Clipboard History page.
