---
name: gpui-performance
description: Profile and reduce HexNotch CPU, GPU, idle power, redraws, animation stutter or memory growth, and compare release builds under repeatable workloads.
---

# Attribute the cost before tuning

Use the [measurement protocol](references/measure.md) and `scripts/sample.ps1` for comparable process samples. Identify the build, PID, workload and symptom first. Separate startup, steady idle, periodic activity and visible animation.

- **Redraws** — Trace `cx.notify()`, observers and `window.request_animation_frame()` to the view that changed. In `gpui-pre` 0.3.15 the latter schedules the current view for next-frame notification. In `src/ui/notch.rs` check resize, page change, notification clear, volume and playback wave predicates. Also inspect `music_player.rs`, `button.rs`, `notifications.rs` and `settings/pages.rs` under `src/ui/`. Stop requesting frames when motion settles or becomes invisible. Preserve hover animation while inactive.
- **Wakeups** — Compare `placement_watch` (500 ms display refresh, 100 ms checks with Follow Mouse), `Clock` waking at minute boundaries, `sync_idle_policy`, `should_read_peak` and native watchers. Count unchanged snapshots reaching render. Coalesce redundant updates while keeping shortcuts, reminders and monitor recovery responsive.
- **Memory** — Separate retained data from GPU uploads. `ListImages::visible/begin_frame` tracks rendered previews and calls `window.drop_image` when stale. Inspect `uniform_list` ranges, clipboard PNG backing in `src/ui/notch/clipboard/storage.rs`, search catalog size and stale jobs. Check `sync_task_manager` for sampler shutdown and icon release. Compare repeated open/scroll/close cycles after settling before calling growth a leak.
- **Frame time** — Trace expensive work during `render_notch`, bounds changes in `place_notch`, image decoding and list construction. Check elapsed-time sampling in `src/ui/animation.rs`. Verify the fix with the same workload and report any responsiveness or visual tradeoff.
