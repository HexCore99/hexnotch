# Implementation paths

## Pages and settings

Trace `src/appearance.rs` (`NotchPage`, legacy order, hidden pages, minimum and per-page heights) through `src/ui/notch/navigation.rs` and `src/ui/notch.rs`. Check destination order, active selection, mode, shortcut routing, target height, visible page and actual body dispatch separately. Calendar and Notifications have special navigation paths. Test wrapping with hidden pages and selection after leaving and returning. For a new page, migrate old order lengths and inspect `src/ui/settings/pages.rs`.

For persisted changes follow `src/ui/settings/animation.rs`. `settings::update_settings` compares the previous value, notifies on change and returns the save result. Surface save failure even though memory already changed. Test older and malformed preferences with the temporary directory patterns in `appearance.rs`.

## Timing and invalidation

Use one `Instant` per render. `track_hover` schedules a wake for a delay. `set_mode` changes intent. `render_notch` starts `SizeAnimation` only on a changed target, from the current dimensions. Sample with elapsed time, clear on completion, and preserve the outgoing panel during clipping. `page_transition_frame` separately picks the outgoing or incoming body and opacity. Extend the existing active-frame predicate only for visible motion. In the pinned `window.rs`, `request_animation_frame` schedules a notification for the current view on the next frame.

## Work across awaits

Check `app/context.rs` for `observe`, `listener`, `spawn` and `spawn_in`. A listener receives the view, event reference, window and typed context. Retain subscriptions or deliberately detach them for their intended lifetime.

Follow `placement_watch` for `cx.spawn_in(window, async move |this, cx| ...)` with weak `this.update_in` for window work. Follow `sync_task_manager` for `cx.spawn`, channel receive and `this.update`. Exit on a closed channel or lost entity. Hold cancellable tasks in state and replace/drop them on mode changes. Move blocking work with owned inputs to the background executor or an appropriate native thread. Recheck the current query, page or artwork identity before applying late results. Never hold a view borrow across an await.
