use gpui::{prelude::*, *};
use std::cell::Cell;

pub(super) const GUTTER: f32 = 9.;

fn thumb(height: f32, max: f32, offset: f32) -> (f32, f32) {
    let len = (height * height / (height + max)).max(18.).min(height);
    (len, (height - len) * (-offset / max).clamp(0., 1.))
}

// Use the same ScrollHandle as wheel and keyboard navigation. Measure in
// paint so changing filters or resizing the notch updates the thumb immediately.
pub(super) fn with_scrollbar(
    theme: super::palette::Palette,
    id: &'static str,
    list: UniformList,
    scroll: &UniformListScrollHandle,
) -> Div {
    let list = list.min_w_0().flex_1().h_full().track_scroll(scroll);
    let handle = scroll.0.borrow().base_handle.clone();
    with_scroll_handle(theme, id, list, &handle)
}

pub(super) fn with_scroll_handle(
    theme: super::palette::Palette,
    id: &'static str,
    content: impl IntoElement,
    scroll: &ScrollHandle,
) -> Div {
    let handle = scroll.clone();
    let bar = canvas(
        |_, window, cx| window.use_state(cx, |_, _| Cell::<Option<f32>>::new(None)),
        move |bounds, drag, window, cx| {
            let max = f32::from(handle.max_offset().y);
            let height = f32::from(bounds.size.height);
            if max <= 0. || height <= 0. {
                drag.read(cx).set(None);
                return;
            }
            let (len, y) = thumb(height, max, handle.offset().y.into());
            let over = bounds.contains(&window.mouse_position());
            let active = over || drag.read(cx).get().is_some();
            let width = if active { 5. } else { 3. };
            let rect = Bounds::new(
                bounds.origin + point(px((GUTTER - width) * 0.5), px(y)),
                size(px(width), px(len)),
            );
            window.paint_quad(
                fill(rect, rgba(theme.overlay(if active { 0xad } else { 0x65 })))
                    .corner_radii(px(3.)),
            );
            let seek = move |pos: Pixels, grab: f32, w: &mut Window| {
                let fraction = ((f32::from(pos - bounds.origin.y) - grab) / (height - len).max(1.))
                    .clamp(0., 1.);
                handle.set_offset(point(px(0.), px(-max * fraction)));
                w.refresh();
            };
            let start = drag.clone();
            let jump = seek.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                if phase == DispatchPhase::Bubble
                    && e.button == MouseButton::Left
                    && bounds.contains(&e.position)
                {
                    let grab = if rect.contains(&e.position) {
                        f32::from(e.position.y - rect.origin.y)
                    } else {
                        len / 2.
                    };
                    start.read(cx).set(Some(grab));
                    jump(e.position.y, grab, w);
                    cx.stop_propagation();
                }
            });
            let moving = drag.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if let Some(grab) = moving.read(cx).get() {
                    if e.pressed_button == Some(MouseButton::Left) {
                        seek(e.position.y, grab, w);
                    } else {
                        moving.read(cx).set(None);
                        w.refresh();
                    }
                } else if over != bounds.contains(&e.position) {
                    w.refresh();
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                if phase == DispatchPhase::Capture
                    && e.button == MouseButton::Left
                    && drag.read(cx).take().is_some()
                {
                    w.refresh();
                }
            });
        },
    )
    .size_full();
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .child(content)
        .child(div().id(id).w(px(GUTTER)).flex_none().h_full().child(bar))
}

#[cfg(test)]
mod tests {
    #[test]
    fn thumb_tracks_both_ends_and_has_a_minimum_size() {
        assert_eq!(super::thumb(100., 100., 0.), (50., 0.));
        assert_eq!(super::thumb(100., 900., -900.), (18., 82.));
    }
}
