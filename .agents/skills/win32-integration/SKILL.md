---
name: win32-integration
description: Implement or diagnose HexNotch native Windows behavior, including HWND placement, focus, mixed DPI, DWM clipping, WinRT services and COM resource lifetimes.
---

# Trace the native boundary

1. Start in `src/windows/mod.rs` and the owning module. Check the caller in `src/main.rs` or `src/ui/` for thread, lifetime and fallback expectations. Use `::windows` where the local `windows` module would shadow the crate.
2. Verify `cargo tree --locked --depth 1` and the feature list in `Cargo.toml`. Direct bindings are `windows` 0.61.3, `windows-core` 0.61.2, `windows-future` 0.2.1 and `raw-window-handle` 0.6.2. GPUI's Windows backend uses `windows` 0.62.2. Keep types from different releases separate. Inspect the direct crate's generated `src/Windows/<namespace>/mod.rs` for parameter types, feature gates and return conventions. Microsoft Learn defines the OS contract.
3. For geometry, activation or hit testing use the [window trace](references/window.md). For services follow the corresponding path below.
4. Keep unsafe scopes small. Identify borrowed versus owned handles, the failure sentinel, cleanup on every exit and the thread responsible. Keep callbacks short, prevent unwinding across FFI and remove registrations before their state disappears.

## Services

- `notifications.rs` separates `request_access` from `poll`. Keep the [listener request](https://learn.microsoft.com/en-us/windows/uwp/design/shell/tiles-and-notifications/notification-listener) on the UI thread, preserve denied/unavailable states, and check package identity against `packaging/README.md`. Use `media.rs` and `streams.rs` for async WinRT sessions and artwork. Handle missing sessions and stale completions.
- Compare STA Shell work in `search/actions.rs` with MTA work in `audio.rs`. Match the apartment to the API. Pair each successful [CoInitializeEx](https://learn.microsoft.com/en-us/windows/win32/api/combaseapi/nf-combaseapi-coinitializeex), including S_FALSE, with CoUninitialize on that thread after releasing objects. Keep thread-affine objects on their owner across awaits. Send owned snapshots to GPUI.
- Check `file_drag.rs` and `clipboard.rs` for data transfer ownership, `tray.rs` for subclass teardown and `popups.rs` for watch cleanup. Exercise cancellation, unavailable devices and shutdown while work is outstanding.
