---
name: gpui-development
description: Implement or debug HexNotch Rust GPUI views, page state, event handlers, settings, animation scheduling and asynchronous UI updates.
---

# Work from the running view

- Check `Cargo.toml` and `Cargo.lock` first. HexNotch uses Rust 2024 and aliases `gpui-pre` and `gpui-pre-platform` 0.3.15 with default features disabled. Run `python .agents/skills/gpui-development/scripts/locked_sources.py` from the repository root to locate the selected sources. If uncached, use `cargo fetch --locked` when appropriate. Check signatures and rustdoc there before borrowing examples from Zed or another GPUI release.
- Trace `src/main.rs` from `gpui_platform::application().with_assets(icons::Icons)` to `cx.open_window` and `cx.new`. `Notch` owns mode, selection and coordinating tasks. Put feature helpers in `src/ui/notch/<feature>.rs` using the existing scoped `impl Notch` pattern. Follow `Clock` or `MusicPlayer` for independently observed entities. Keep native calls in `src/windows/`.
- In `Render::render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement`, rebuild the element tree from durable state. `render_notch` resolves hover, target geometry, animation and body before the root adds shoulders. Check `element.rs` for request_layout → prepaint → paint. Use flex, `px`, `.when`, and stable IDs for stateful controls. For bounds-dependent drawing study `canvas` in `src/ui/button.rs`.
- Bind actions with `.on_press(cx.listener(...))` using `PressFeedback` on `Stateful<Div>`. Read shared entities with `.read(cx)`, mutate through `.update(cx, ...)`, and notify the changed owner when observers need a refresh. Avoid self-triggering render loops.
- For page wiring, timing, persistence or background work, follow the relevant [implementation path](references/paths.md). Check changes with `cargo check --locked` and focused tests for the affected state transitions.
