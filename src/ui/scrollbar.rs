use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc, time::Instant};

pub(super) const GUTTER: f32 = 9.;

// Only discrete wheel steps need interpolation. Pixel deltas already carry
// touchpad momentum, and scrollbar drags must follow the pointer exactly.
#[derive(Clone, Copy)]
struct Travel {
    start: Instant,
    from: f32,
    to: f32,
    last: f32,
}

impl Travel {
    fn step(
        previous: Option<Self>,
        from: f32,
        delta: f32,
        limit: f32,
        now: Instant,
    ) -> Option<Self> {
        let pending = previous
            .filter(|p| p.last == from && (p.to - from) * delta > 0.)
            .map_or(from, |p| p.to);
        let to = (pending + delta).clamp(-limit.max(0.), 0.);
        (to != from).then_some(Self {
            start: now,
            from,
            to,
            last: from,
        })
    }

    fn sample(self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / 0.145).min(1.);
        self.to + (self.from - self.to) * (1. - t).powi(3)
    }
}

#[derive(Default)]
pub(super) struct Wheel(Rc<Cell<Option<Travel>>>);

impl Wheel {
    pub fn cancel(&self) {
        self.0.set(None);
    }

    pub fn advance(&self, handle: &ScrollHandle, window: &mut Window, cx: &App) {
        let Some(mut travel) = self.0.take() else {
            return;
        };
        let current = handle.offset();
        if current.y != px(travel.last) {
            return;
        }
        let limit = f32::from(handle.max_offset().y).max(0.);
        travel.to = travel.to.clamp(-limit, 0.);
        let next = travel.sample(Instant::now()).clamp(-limit, 0.);
        if cx.reduce_motion() || (next - travel.to).abs() < 0.25 {
            handle.set_offset(point(current.x, px(travel.to)));
        } else {
            travel.last = next;
            handle.set_offset(point(current.x, px(next)));
            self.0.set(Some(travel));
            window.request_animation_frame();
        }
    }

    pub fn wrap(&self, list: Div, handle: ScrollHandle) -> Div {
        let state = self.0.clone();
        // The last child sees the wheel before the list's built-in bubble
        // handler. A normal (non-occluding) hitbox leaves clicks untouched.
        list.relative().child(
            div()
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, {
                    let state = state.clone();
                    move |_, _, _| state.set(None)
                })
                .on_scroll(move |event, window, cx| {
                    if cx.reduce_motion()
                        || event.delta.precise()
                        || handle.max_offset().y <= px(0.)
                    {
                        state.set(None);
                        return;
                    }
                    let delta = f32::from(event.delta.pixel_delta(window.line_height()).y);
                    if delta == 0. {
                        return;
                    }
                    let travel = Travel::step(
                        state.get(),
                        handle.offset().y.into(),
                        delta,
                        handle.max_offset().y.into(),
                        Instant::now(),
                    );
                    state.set(travel);
                    cx.stop_propagation();
                    if travel.is_some() {
                        window.refresh();
                    }
                }),
        )
    }
}

pub(super) fn thumb(height: f32, max: f32, offset: f32) -> (f32, f32) {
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

#[cfg(test)]
mod wheel_tests {
    use super::Travel;
    use std::time::{Duration, Instant};
    #[test]
    fn steps_accumulate_reverse_clamp_and_finish() {
        let start = Instant::now();
        let first = Travel::step(None, 0., -60., 100., start).unwrap();
        let second = Travel::step(Some(first), 0., -60., 100., start).unwrap();
        assert_eq!(second.to, -100.);
        let mid = second.sample(start + Duration::from_millis(50));
        assert!(mid < 0. && mid > -100.);
        let back = Travel::step(
            Some(Travel {
                last: mid,
                ..second
            }),
            mid,
            20.,
            100.,
            start,
        )
        .unwrap();
        assert_eq!(back.to, mid + 20.);
        assert_eq!(back.sample(start + Duration::from_millis(150)), back.to);
        assert!(Travel::step(None, 0., 20., 100., start).is_none());
        assert!(Travel::step(None, -100., -20., 100., start).is_none());
    }
}
