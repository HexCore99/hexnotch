# WiNotch 0.9.6 | Feature inventory

The source paths refer to src. Each row represents a production scenario. Reused clips preserve the demonstrated behavior, with possible earlier black-theme shades, clock times and sample data.

| Action | Feature | Demo or limitation | Evidence |
|---|---|---|---|
| add | [Fan to None to Ribbon](features/ambient-indicator/mark-switch.mp4) | Watch the compact clock while the mark disappears and returns. | ui/settings/appearance.rs |
| add | [Ribbon](features/ambient-indicator/ribbon.mp4) | Two folds travel across the left side of the clock. | ui/ambient.rs |
| add | [Glint](features/ambient-indicator/glint.mp4) | Two stars turn at different points in the cycle. | ui/ambient.rs |
| add | [Fan](features/ambient-indicator/fan.mp4) | Three leaves open and close beside the clock. | ui/ambient.rs |
| add | [Preview indicators](features/ambient-indicator/preview.mp4) | Hover over each style to preview its motion in Appearance. | ui/settings/appearance.rs |
| add | [Choose an indicator](features/ambient-indicator/customize.mp4) | Switch between Glint, Fan, None and Ribbon with the live clock visible. | ui/settings/appearance.rs |
| add | [Glint on expansion](features/ambient-indicator/reveal.mp4) | The mark fades as the clock expands to Search. | ui/ambient.rs |
| add | [Fan on collapse](features/ambient-indicator/return.mp4) | Leave the notch and watch Fan return to the compact clock. | ui/ambient.rs |
| add | [Drop text](features/clipboard/text.mp4) | Drag a clipboard note into a Windows text field. | ui/notch/clipboard/drag.rs |
| add | [Drop an image](features/clipboard/image.mp4) | Transfer a 512 × 512 PNG from history into a document. | ui/notch/clipboard/drag.rs |
| add | [Drop a link](features/clipboard/link.mp4) | Insert a URL as inline text. | ui/notch/clipboard/drag.rs |
| add | [Attach a note](features/clipboard/attach-text.mp4) | Hold Ctrl when dragging text to send a UTF-8 text file. | ui/notch/clipboard/drag.rs |
| add | [Attach a link](features/clipboard/attach-link.mp4) | Hold Ctrl while starting a URL drag to send a text file. | ui/notch/clipboard/drag.rs |
| add | [Copy a group](features/clipboard/files.mp4) | Copy both files from one history card. | ui/notch/clipboard/drag.rs |
| add | [Drop a folder](features/clipboard/folder.mp4) | Drag a sample folder to a compatible destination. | ui/notch/clipboard/drag.rs |
| add | [Cancel a drag](features/clipboard/cancel.mp4) | Press Esc over the target to leave its text field empty. | ui/notch/clipboard/drag.rs |
| add | [Unavailable file](features/clipboard/unavailable.mp4) | WiNotch cancels a group transfer when one file is missing. | ui/notch/clipboard/drag.rs |
| add | [Select one shelf item](features/other/select-one.mp4) | Click one file to narrow a group selection. | ui/notch/shelf.rs |
| add | [Light theme](features/other/light.mp4) | See light fields, cards and charts across three pages. | ui/palette.rs |
| add | [Ocean theme](features/other/ocean.mp4) | Follow the Ocean palette through Search, Focus and Prayer Times. | ui/palette.rs |
| replace | [Hover](features/ambient-indicator/hover.mp4) | Hover to expand the clock and move away to collapse | ui/notch.rs |
| reuse | [Minimal](../features/mp4/minimal-strip.mp4) | Hover over the always-minimal strip | ui/notch.rs |
| replace | [Idle](features/ambient-indicator/idle.mp4) | Wait for auto-minimal after leaving | ui/notch.rs |
| reuse | [Navigation](../features/mp4/navigation.mp4) | Switch pages with the arrows and dock | ui/notch/navigation.rs |
| replace | [Shortcuts](features/other/shortcuts.mp4) | Open Search and switch with Alt+Right and Alt+Left | windows/hotkeys.rs |
| reuse | [Search](../features/mp4/search.mp4) | Type Atlas and navigate ranked results with the keyboard | ui/notch/search.rs |
| reuse | [Filters](../features/mp4/filters.mp4) | Switch between file and folder results | ui/notch/search.rs |
| reuse | [Favorites](../features/mp4/favorites.mp4) | Pin a result from its context menu and revisit Favorites | ui/notch/search.rs |
| reuse | [Collections](../features/mp4/collections.mp4) | Toggle Favorites without losing a query | ui/notch/search.rs |
| reuse | [Recent](../features/mp4/recent.mp4) | Revisit Recent while searching | ui/notch/search.rs |
| reuse | [Edit Query](../features/mp4/edit-query.mp4) | Remove a word with Ctrl+Backspace and clear with Escape | ui/notch/search.rs |
| reuse | [Launch](../features/mp4/launch.mp4) | Launch a matching demo application with Enter | ui/notch/search.rs |
| defer | File Actions | The file menu appears in Favorites. The Windows file picker, Explorer and Properties expose real locations. Copy actions replace the live clipboard. | ui/notch/search.rs |
| defer | Shell Actions | Shell actions open the real desktop, terminal or elevation prompt outside the isolated profile. | ui/notch/search.rs |
| reuse | [Index](../features/mp4/index.mp4) | Watch a new file appear during indexing | ui/notch/search.rs |
| replace | [Clipboard Filter](features/clipboard/clipboard-filter.mp4) | Filter links, images and files and return to All. | ui/notch/clipboard.rs |
| replace | [Clipboard Search](features/clipboard/clipboard-search.mp4) | Find Atlas files and notes. | ui/notch/clipboard.rs |
| replace | [Clipboard Pin](features/clipboard/clipboard-pin.mp4) | Pin an image and remove a link. | ui/notch/clipboard.rs |
| replace | [Clipboard Pause](features/clipboard/clipboard-pause.mp4) | Pause and resume capture | ui/notch/clipboard.rs |
| replace | [Clipboard Clear](features/clipboard/clipboard-clear.mp4) | Confirm clear and retain pinned entries | ui/notch/clipboard.rs |
| replace | [Clipboard Scroll](features/clipboard/clipboard-scroll.mp4) | Drag the scrollbar through history | ui/notch/clipboard.rs |
| defer | Paste | Pasting replaces the live Windows clipboard. The isolated history database cannot restore all clipboard formats. | ui/notch/clipboard.rs |
| reuse | [Calendar](../features/mp4/calendar.mp4) | Browse months and return to Today | ui/calendar.rs |
| reuse | [Agenda](../features/mp4/agenda.mp4) | Choose a day and return to its task list | ui/calendar.rs |
| reuse | [Add Task](../features/mp4/add-task.mp4) | Enter a new task | ui/calendar.rs |
| reuse | [Complete Task](../features/mp4/complete-task.mp4) | Mark a task complete and undo it | ui/calendar.rs |
| reuse | [Remove Task](../features/mp4/remove-task.mp4) | Remove a task | ui/calendar.rs |
| reuse | [Focus](../features/mp4/focus.mp4) | Start a session and pause | ui/notch/pomodoro.rs |
| reuse | [Resume](../features/mp4/resume.mp4) | Resume and stop the countdown | ui/notch/pomodoro.rs |
| reuse | [Sessions](../features/mp4/sessions.mp4) | Select a named focus session | ui/notch/pomodoro.rs |
| reuse | [Focus History](../features/mp4/focus-history.mp4) | Inspect the seven-day chart and a topic breakdown | ui/notch/pomodoro.rs |
| reuse | [Reset](../features/mp4/reset.mp4) | Reset the Pomodoro cycle | ui/notch/pomodoro.rs |
| defer | Breaks | A fresh live timer requires 25 uninterrupted minutes for a short break and four rounds for a long break. There is no supported time override in the running build. | ui/notch/pomodoro.rs |
| defer | Focus Alert | The completion alert requires an elapsed focus round. The repeat preference has its own clip. | ui/notch/pomodoro.rs |
| reuse | [Prayer](../features/mp4/prayer.mp4) | Open the daily prayer timeline | ui/prayer_times.rs |
| defer | Prayer Alert | The next live scheduled reminder falls outside the capture window. The app uses the system clock. | ui/prayer_times.rs |
| reuse | [Screen Time](../features/mp4/screen-time.mp4) | Compare today and seven days | ui/notch/screen_time.rs |
| reuse | [Daily Usage](../features/mp4/daily-usage.mp4) | Inspect daily foreground and background usage | ui/notch/screen_time.rs |
| reuse | [Clear Usage](../features/mp4/clear-usage.mp4) | Confirm deletion of sample history | ui/notch/screen_time.rs |
| reuse | [Performance](../features/mp4/performance.mp4) | Open live CPU, RAM, GPU, disk and network graphs | ui/notch/task_manager.rs |
| reuse | [Sort](../features/mp4/sort.mp4) | Sort processes by memory and CPU | ui/notch/task_manager.rs |
| reuse | [Close Process](../features/mp4/close-review.mp4) | Review the close confirmation without closing the process | ui/notch/task_manager.rs |
| defer | System Manager | The external system window can expose live user and process details outside the staged area. | ui/notch/task_manager.rs |
| reuse | [Shelf](../features/mp4/file-drop.mp4) | Drop demo files onto the shelf | ui/notch/shelf.rs |
| reuse | [Selection](../features/mp4/group.mp4) | Select a group and switch transfer mode | ui/notch/shelf.rs |
| replace | [Transfer](features/other/transfer.mp4) | Drag three selected files into a second application. | ui/notch/shelf.rs |
| reuse | [Shelf Clear](../features/mp4/clear-files.mp4) | Clear the shelf after copying | ui/notch/shelf.rs |
| reuse | [Remove File](../features/mp4/remove-file.mp4) | Remove one card without deleting its file | ui/notch/shelf.rs |
| reuse | [Multi Select](../features/mp4/multi-select.mp4) | Ctrl+click individual cards | ui/notch/shelf.rs |
| reuse | [Playback](../features/mp4/playback.mp4) | Play and pause a demo track | ui/music_player.rs |
| reuse | [Tracks](../features/mp4/tracks.mp4) | Skip between tracks | ui/music_player.rs |
| reuse | [Seek](../features/mp4/seek.mp4) | Seek on the waveform | ui/music_player.rs |
| defer | Volume | The volume control changes the shared Windows output device. No dedicated demo endpoint was available. | ui/music_player.rs |
| replace | [Visualizer](features/other/visualizer.mp4) | See audio-reactive bars | ui/notch/playback_wave.rs |
| replace | [Looping](features/other/looping.mp4) | Collapse to the looping playback indicator | ui/notch/playback_wave.rs |
| reuse | [Waveform](../features/mp4/visualizer.mp4) | Watch the animated played portion of the timeline | ui/music_player.rs |
| defer | Notifications | The Windows listener shares the signed-in notification history. The bell indicated existing alerts even with previews disabled. | ui/notifications.rs |
| defer | Preview | Real notifications share the same feed as existing private alerts. No isolated notification session was available. | ui/notifications.rs |
| defer | Dismiss | Clearing the live center would remove existing notifications outside the demo profile. | ui/notifications.rs |
| defer | Deep Link | There was no isolated notification target. Opening an existing alert could expose a message or account. | ui/notifications.rs |
| defer | Volume Popup | The HUD responds to shared device volume changes and no dedicated demo endpoint was available. | windows/popups.rs |
| defer | Mic Popup | Only a live system microphone mute change triggers this overlay. No isolated input endpoint was available. | windows/popups.rs |
| replace | [Caps Popup](features/other/caps-popup.mp4) | Toggle Caps Lock | windows/popups.rs |
| defer | Brightness Popup | Needs an actual Windows brightness change on a supported panel. No test display was available. | windows/popups.rs |
| defer | Bluetooth Popup | No spare paired Bluetooth accessory was available for a controlled reconnect. | windows/popups.rs |
| defer | Tray | The Windows tray shares the real desktop and shows unrelated application icons. | windows/tray.rs |
| reuse | [Startup](../features/mp4/autostart.mp4) | Change Windows startup preference | ui/settings/general.rs |
| reuse | [Minimal Settings](../features/mp4/minimal-settings.mp4) | Adjust automatic and always minimal modes | ui/settings/general.rs |
| reuse | [Sync](../features/mp4/sync.mp4) | Toggle visualizer sync | ui/settings/general.rs |
| replace | [Themes](features/other/themes.mp4) | Select themes and inspect preview | ui/settings/appearance.rs |
| replace | [Shape](features/other/shape.mp4) | Switch between Hanging and Floating | ui/settings/appearance.rs |
| replace | [Floating Gap](features/other/floating-gap.mp4) | Adjust the floating gap in preview | ui/settings/appearance.rs |
| replace | [Dimensions](features/other/dimensions.mp4) | Resize open and closed previews | ui/settings/appearance.rs |
| replace | [Corners](features/other/corners.mp4) | Change corner radii | ui/settings/appearance.rs |
| reuse | [Timing](../features/mp4/timing.mp4) | Tune hover and leave delays | ui/settings/animation.rs |
| reuse | [Popup Duration](../features/mp4/popup-duration.mp4) | Adjust popup duration | ui/settings/animation.rs |
| reuse | [Page Order](../features/mp4/page-order.mp4) | Drag pages into a new order | ui/settings/pages.rs |
| reuse | [Visibility](../features/mp4/page-toggle.mp4) | Hide and restore a dock page | ui/settings/pages.rs |
| reuse | [Height](../features/mp4/height.mp4) | Set page height and reset | ui/settings/pages.rs |
| reuse | [Display](../features/mp4/display.mp4) | Select monitor, primary or Follow Mouse | ui/settings/display.rs |
| reuse | [Popups](../features/mp4/popups.mp4) | Toggle categories independently | ui/settings/popups.rs |
| reuse | [Sounds](../features/mp4/sounds.mp4) | Toggle alerts for notifications, prayer and focus | ui/settings/notifications.rs |
| defer | Custom Sound | The native WAV picker opens on live Windows locations, which cannot be isolated by the application profile. Silent footage also cannot demonstrate the preview sound. | ui/settings/notifications.rs |
| reuse | [Retention](../features/mp4/retention.mp4) | Set history limit and persistence | ui/settings/clipboard.rs |
| reuse | [City](../features/mp4/city.mp4) | Search offline and select a city | ui/settings/prayer.rs |
| reuse | [Reminders](../features/mp4/reminders.mp4) | Configure before and at-start reminders | ui/settings/prayer.rs |
| reuse | [Topics](../features/mp4/topics.mp4) | Add or remove session topics | ui/settings/pomodoro.rs |
| reuse | [Repeat](../features/mp4/repeat.mp4) | Toggle repeating reminders | ui/settings/pomodoro.rs |
| reuse | [Bindings](../features/mp4/bindings.mp4) | Assign and clear a shortcut | ui/settings/shortcuts.rs |
| defer | Locations | The settings list prints the full absolute Windows account path. Opening Add folders also exposes real folders. | ui/settings/search.rs |
| defer | Admin | The settings take was obscured by another window. The restored session held the single-instance lock during the retry. UAC was never initiated. | ui/settings/search.rs |
| replace | [Updates](features/other/updates.mp4) | Check for updates | ui/settings/update.rs |
| defer | Install | The current update check did not offer a newer installer. A real upgrade would replace the running binary. | ui/settings/update.rs |
| defer | Music timeline recovery | The local player reports a valid timeline. Recovery requires repeated missing samples from a supported Zen session. | windows/media.rs |
| defer | Notification action recovery | Requires a known Windows toast and its activation handler. Existing notification history belongs to the signed-in user. | windows/toast_activation.rs |
| defer | Automatic wallpaper refresh | The backdrop used for capture is a separate window. No change to the actual Windows wallpaper was staged. | windows/wallpaper.rs |
| defer | Elevated attachment handoff | Transfers were verified at standard integrity. The elevated Explorer handoff needs a separate administrative desktop test. | windows/file_drag/desktop.rs |
| defer | Permission restart handshake | A real privilege change launches a UAC prompt outside the capture surface. The restart itself was not staged. | windows/startup.rs |
| defer | Setup and single-instance protection | The single-instance lock was observed live. Running Setup would change the installed application and registration. No installer session was recorded. | windows/startup.rs |
| defer | Keyboard selection | Another window interrupted the keyboard take and the active instance held the application lock. | ui/settings/appearance.rs |