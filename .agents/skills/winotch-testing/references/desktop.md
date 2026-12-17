# Desktop verification

## Launch the intended binary

- For the portable path, build with `cargo build --locked` and launch `target/debug/HexNotch.exe` directly. Check running paths and PIDs first to avoid competing hotkeys. Use a disposable test account or child-only absolute LOCALAPPDATA directory for synthetic data under `wi-notch`. This redirects app storage only. Portable startup registration, global input, clipboard and notifications can still affect the real desktop. Record and restore any changed system state.
- For notification identity, read `packaging/README.md`. On x64 MSVC, `.cargo/config.toml` routes `cargo run --locked` via `packaging/run-dev.cmd` to register and launch HexNotch. First registration needs Developer Mode. Verify the launched copy under the development package. Test allowed and denied paths as available. Record other Windows versions as exploratory.

## Capture and compare

1. Use synthetic text, files, artwork and notifications. Match theme, wallpaper, scaling, clock state and input sequence. Capture the composited desktop at native resolution with a fixed crop large enough for rebound, shadows and popups. Verify the topmost surface appears in a short test. Keep the cursor and click positions visible. Hold each result long enough to inspect.
2. Save lossless before/after screenshots at rest, expanded and after dismissal. Compare aligned crops at 100%, masking only unrelated dynamic areas. Inspect edges, transparent gaps, active indicators, clipping, text and target positions. Verify click-through separately. Pixels alone cannot prove input routing.
3. For motion, record real timestamps at the supported capture rate. In a fresh artifact directory inspect the original clip and consecutive frames around reversal, peak, page swap and settle. Adjust the example time range to the interaction.

```powershell
ffprobe -v error -select_streams v:0 -show_entries frame=best_effort_timestamp_time -of csv=p=0 interaction.mp4
ffmpeg -n -ss 0.20 -i interaction.mp4 -t 0.60 -fps_mode passthrough frame-%04d.png
```

Check for jumps, seams, duplicated content, frozen frames and late redraws. Distinguish capture gaps from presentation stalls. When available, `demo-recording/README.md` describes offscreen fixture recordings via `python demo-recording/record.py pomodoro-timer`. Verify the ignored harness matches the checkout. Keep QA artifacts separate from published demos. Use live capture for native placement, focus and DWM.

## Select relevant compatibility cases

- Hover open/leave/re-enter, reverse mid-animation, switch pages rapidly, then check selection and focus restoration with a text editor behind the notch. Hold Alt across repeated arrow presses when bound. Exercise hidden pages and Settings shortcut capture.
- Compare 100% and fractional scaling, negative monitor origins, fixed vs Follow Mouse, unplug/reconnect and resume. Verify the top gap and outside clicks after each change.
- For integrations try absent media, denied notifications, unavailable devices, clipboard restart persistence and canceled shelf drags as applicable. Verify actual file outcomes in disposable folders.
