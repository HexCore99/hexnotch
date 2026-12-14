# WiNotch 0.8.3 | Feature inventory

The source column is relative to src. Each row is a recording scenario. P1 denotes the introduction, P2 the primary workflows and P3 supporting controls. Blocked rows have source evidence only unless a runtime observation is noted.

| Priority | Feature | Scenario | Source | Capture |
|---|---|---|---|---|
| P1 | hover | Hover to expand the clock and move away to collapse | ui/notch.rs | reviewed |
| P2 | minimal | Hover over the always-minimal strip | ui/notch.rs | reviewed |
| P1 | idle | Wait for auto-minimal after leaving | ui/notch.rs | reviewed |
| P2 | navigation | Switch pages with the arrows and dock | ui/notch/navigation.rs | reviewed |
| P2 | shortcuts | Open Search and switch with Alt+Right and Alt+Left | windows/hotkeys.rs | reviewed |
| P1 | search | Type Atlas and navigate ranked results with the keyboard | ui/notch/search.rs | reviewed |
| P2 | filters | Switch between file and folder results | ui/notch/search.rs | reviewed |
| P2 | favorites | Pin a result from its context menu and revisit Favorites | ui/notch/search.rs | reviewed |
| P2 | collections | Toggle Favorites without losing a query | ui/notch/search.rs | reviewed |
| P2 | recent | Revisit Recent while searching | ui/notch/search.rs | reviewed |
| P2 | edit-query | Remove a word with Ctrl+Backspace and clear with Escape | ui/notch/search.rs | reviewed |
| P2 | launch | Launch a matching demo application with Enter | ui/notch/search.rs | reviewed |
| P2 | file-actions | Open a file or folder and use Open with, location, copy, path or properties | ui/notch/search.rs | Blocked. The file menu appears in Favorites. The Windows file picker, Explorer and Properties expose real locations. Copy actions replace the live clipboard. |
| P2 | shell-actions | Show folder terminal, elevated launch and desktop shortcut actions | ui/notch/search.rs | Blocked. Shell actions open the real desktop, terminal or elevation prompt outside the isolated profile. |
| P2 | index | Watch a new file appear during indexing | ui/notch/search.rs | reviewed |
| P2 | clipboard-filter | Filter history by links and text | ui/notch/clipboard.rs | reviewed |
| P1 | clipboard-search | Find Atlas snippets | ui/notch/clipboard.rs | reviewed |
| P2 | clipboard-pin | Pin a card and remove an item | ui/notch/clipboard.rs | reviewed |
| P2 | clipboard-pause | Pause and resume capture | ui/notch/clipboard.rs | reviewed |
| P2 | clipboard-clear | Confirm clear and retain pinned entries | ui/notch/clipboard.rs | reviewed |
| P2 | clipboard-scroll | Drag the scrollbar through history | ui/notch/clipboard.rs | reviewed |
| P2 | paste | Paste a saved item into the previous app | ui/notch/clipboard.rs | Blocked. Pasting replaces the live Windows clipboard. The isolated history database cannot restore all clipboard formats. |
| P2 | calendar | Browse months and return to Today | ui/calendar.rs | reviewed |
| P2 | agenda | Choose a day and return to its task list | ui/calendar.rs | reviewed |
| P2 | add-task | Enter a new task | ui/calendar.rs | reviewed |
| P1 | complete-task | Mark a task complete and undo it | ui/calendar.rs | reviewed |
| P2 | remove-task | Remove a task | ui/calendar.rs | reviewed |
| P1 | focus | Start a session and pause | ui/notch/pomodoro.rs | reviewed |
| P2 | resume | Resume and stop the countdown | ui/notch/pomodoro.rs | reviewed |
| P2 | sessions | Select a named focus session | ui/notch/pomodoro.rs | reviewed |
| P2 | focus-history | Inspect the seven-day chart and a topic breakdown | ui/notch/pomodoro.rs | reviewed |
| P2 | reset | Reset the Pomodoro cycle | ui/notch/pomodoro.rs | reviewed |
| P2 | breaks | Finish a real round and enter a short or long break | ui/notch/pomodoro.rs | Blocked. A fresh live timer requires 25 uninterrupted minutes for a short break and four rounds for a long break. There is no supported time override in the running build. |
| P2 | focus-alert | Observe completion and repeating reminder | ui/notch/pomodoro.rs | Blocked. The completion alert requires an elapsed focus round. The repeat preference has its own clip. |
| P2 | prayer | Open the daily prayer timeline | ui/prayer_times.rs | reviewed |
| P2 | prayer-alert | Observe a scheduled prayer reminder | ui/prayer_times.rs | Blocked. The next live scheduled reminder falls outside the capture window. The app uses the system clock. |
| P2 | screen-time | Compare today and seven days | ui/notch/screen_time.rs | reviewed |
| P1 | daily-usage | Inspect daily foreground and background usage | ui/notch/screen_time.rs | reviewed |
| P2 | clear-usage | Confirm deletion of sample history | ui/notch/screen_time.rs | reviewed |
| P2 | performance | Open live CPU, RAM, GPU, disk and network graphs | ui/notch/task_manager.rs | reviewed |
| P2 | sort | Sort processes by memory and CPU | ui/notch/task_manager.rs | reviewed |
| P2 | close-process | Review the close confirmation without closing the process | ui/notch/task_manager.rs | reviewed |
| P2 | system-manager | Open Windows Task Manager | ui/notch/task_manager.rs | Blocked. The external system window can expose live user and process details outside the staged area. |
| P2 | shelf | Drop demo files onto the shelf | ui/notch/shelf.rs | reviewed |
| P2 | selection | Select a group and switch transfer mode | ui/notch/shelf.rs | reviewed |
| P2 | transfer | Drag a group to a destination | ui/notch/shelf.rs | reviewed |
| P2 | shelf-clear | Clear the shelf after copying | ui/notch/shelf.rs | reviewed |
| P2 | remove-file | Remove one card without deleting its file | ui/notch/shelf.rs | reviewed |
| P2 | multi-select | Ctrl+click individual cards | ui/notch/shelf.rs | reviewed |
| P2 | playback | Play and pause a demo track | ui/music_player.rs | reviewed |
| P2 | tracks | Skip between tracks | ui/music_player.rs | reviewed |
| P2 | seek | Seek on the waveform | ui/music_player.rs | reviewed |
| P2 | volume | Adjust volume and toggle mute | ui/music_player.rs | Blocked. The volume control changes the shared Windows output device. No dedicated demo endpoint was available. |
| P2 | visualizer | See audio-reactive bars | ui/notch/playback_wave.rs | reviewed |
| P2 | looping | Collapse to the looping playback indicator | ui/notch/playback_wave.rs | reviewed |
| P2 | waveform | Watch the animated played portion of the timeline | ui/music_player.rs | reviewed |
| P2 | notifications | Open the bell and enable access | ui/notifications.rs | Blocked. The Windows listener shares the signed-in notification history. The bell indicated existing alerts even with previews disabled. |
| P2 | preview | Receive a demo notification | ui/notifications.rs | Blocked. Real notifications share the same feed as existing private alerts. No isolated notification session was available. |
| P2 | dismiss | Dismiss one notification or clear the center | ui/notifications.rs | Blocked. Clearing the live center would remove existing notifications outside the demo profile. |
| P2 | deep-link | Open a notification target | ui/notifications.rs | Blocked. There was no isolated notification target. Opening an existing alert could expose a message or account. |
| P2 | volume-popup | Change output volume | windows/popups.rs | Blocked. The HUD responds to shared device volume changes and no dedicated demo endpoint was available. |
| P2 | mic-popup | Toggle microphone mute | windows/popups.rs | Blocked. Only a live system microphone mute change triggers this overlay. No isolated input endpoint was available. |
| P2 | caps-popup | Toggle Caps Lock | windows/popups.rs | reviewed |
| P2 | brightness-popup | Change screen brightness | windows/popups.rs | Blocked. Needs an actual Windows brightness change on a supported panel. No test display was available. |
| P2 | bluetooth-popup | Connect a Bluetooth device | windows/popups.rs | Blocked. No spare paired Bluetooth accessory was available for a controlled reconnect. |
| P2 | tray | Open settings or quit via the tray | windows/tray.rs | Blocked. The Windows tray shares the real desktop and shows unrelated application icons. |
| P3 | startup | Change Windows startup preference | ui/settings/general.rs | reviewed |
| P3 | minimal-settings | Adjust automatic and always minimal modes | ui/settings/general.rs | reviewed |
| P3 | sync | Toggle visualizer sync | ui/settings/general.rs | reviewed |
| P3 | themes | Select themes and inspect preview | ui/settings/appearance.rs | reviewed |
| P3 | shape | Switch between Hanging and Floating | ui/settings/appearance.rs | reviewed |
| P3 | floating-gap | Adjust the floating gap in preview | ui/settings/appearance.rs | reviewed |
| P3 | dimensions | Resize open and closed previews | ui/settings/appearance.rs | reviewed |
| P3 | corners | Change corner radii | ui/settings/appearance.rs | reviewed |
| P3 | timing | Tune hover and leave delays | ui/settings/animation.rs | reviewed |
| P3 | popup-duration | Adjust popup duration | ui/settings/animation.rs | reviewed |
| P3 | page-order | Drag pages into a new order | ui/settings/pages.rs | reviewed |
| P3 | visibility | Hide and restore a dock page | ui/settings/pages.rs | reviewed |
| P3 | height | Set page height and reset | ui/settings/pages.rs | reviewed |
| P3 | display | Select monitor, primary or Follow Mouse | ui/settings/display.rs | reviewed |
| P3 | popups | Toggle categories independently | ui/settings/popups.rs | reviewed |
| P3 | sounds | Toggle alerts for notifications, prayer and focus | ui/settings/notifications.rs | reviewed |
| P3 | custom-sound | Choose a WAV and preview it | ui/settings/notifications.rs | Blocked. The native WAV picker opens on live Windows locations, which cannot be isolated by the application profile. Silent footage also cannot demonstrate the preview sound. |
| P3 | retention | Set history limit and persistence | ui/settings/clipboard.rs | reviewed |
| P3 | city | Search offline and select a city | ui/settings/prayer.rs | reviewed |
| P3 | reminders | Configure before and at-start reminders | ui/settings/prayer.rs | reviewed |
| P3 | topics | Add or remove session topics | ui/settings/pomodoro.rs | reviewed |
| P3 | repeat | Toggle repeating reminders | ui/settings/pomodoro.rs | reviewed |
| P3 | bindings | Assign and clear a shortcut | ui/settings/shortcuts.rs | reviewed |
| P3 | locations | Add and remove indexed locations | ui/settings/search.rs | Blocked. The settings list prints the full absolute Windows account path. Opening Add folders also exposes real folders. |
| P3 | admin | Change elevated startup mode | ui/settings/search.rs | Blocked. Requires restarting the process through the real Windows elevation dialog. |
| P3 | updates | Check for updates | ui/settings/update.rs | reviewed |
| P3 | install | Install a verified release and restart | ui/settings/update.rs | Blocked. The current update check did not offer a newer installer. A real upgrade would replace the running binary. |