use crate::ui::palette::Palette;
use gpui::{prelude::*, *};
use std::{cell::Cell, time::Instant};

#[derive(Clone, Copy)]
struct Slide {
    start: Instant,
    from: (f32, f32),
    to: (f32, f32),
}

impl Slide {
    fn sample(self, now: Instant) -> (f32, f32) {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / 0.215).min(1.);
        if t >= 1. {
            return self.to;
        }
        let ease = 1. - (1. - t).powi(3) * (1. + 3. * t);
        let stretch =
            ((self.to.0 - self.from.0).abs() * 0.13).min(9.) * (4. * t * (1. - t)).powi(2);
        (
            self.from.0 + (self.to.0 - self.from.0) * ease - stretch,
            self.from.1 + (self.to.1 - self.from.1) * ease + stretch,
        )
    }
}

#[derive(Default)]
pub(super) struct FilterRail(Cell<Option<Slide>>);

impl FilterRail {
    // Restart from the painted edges on rapid changes, including keyboard input.
    fn edges(&self, to: (f32, f32), now: Instant, reduced: bool) -> (f32, f32) {
        let previous = self.0.get();
        let current = previous.map_or(to, |s| s.sample(now));
        if reduced || current == to {
            if previous.is_none_or(|s| s.from != to || s.to != to) {
                self.0.set(Some(Slide {
                    start: now,
                    from: to,
                    to,
                }));
            }
            return to;
        }
        if previous.is_none_or(|s| s.to != to) {
            self.0.set(Some(Slide {
                start: now,
                from: current,
                to,
            }));
        }
        current
    }

    pub(super) fn render<const N: usize>(
        &self,
        theme: Palette,
        widths: [f32; N],
        index: usize,
        window: &mut Window,
        cx: &App,
    ) -> Div {
        let left = 2. + widths[..index].iter().sum::<f32>();
        let to = (left, left + widths[index]);
        let (x, end) = self.edges(to, Instant::now(), cx.reduce_motion());
        if (x, end) != to {
            window.request_animation_frame();
        }
        div()
            .relative()
            .flex()
            .flex_none()
            .h(px(30.))
            .p(px(2.))
            .rounded(px(10.))
            .bg(rgb(theme.card))
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left(px(x))
                    .w(px(end - x))
                    .h(px(26.))
                    .rounded(px(8.))
                    .bg(rgb(theme.selected))
                    .border_1()
                    .border_color(rgba(theme.accent() << 8 | 0x55)),
            )
    }
}

pub(super) fn segment(
    theme: Palette,
    label: &'static str,
    width: f32,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(label)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(width))
        .h(px(26.))
        .rounded(px(8.))
        .cursor_pointer()
        .text_size(px(11.))
        .text_color(rgb(if active { theme.ink() } else { theme.muted() }))
        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
        .hover(|d| d.bg(rgba(theme.overlay(0x12))))
        .child(label)
}

// Only explicit filter changes animate the list. Typing and scrolling stay direct.
#[derive(Default)]
pub(super) struct Reveal(Option<Instant>);

impl Reveal {
    pub fn start(&mut self) {
        self.0 = Some(Instant::now());
    }

    pub fn apply(&self, list: Div, window: &mut Window, cx: &App) -> Div {
        let Some(start) = self.0 else {
            return list;
        };
        let t = start.elapsed().as_secs_f32() / 0.165;
        if t >= 1. || cx.reduce_motion() {
            return list;
        }
        window.request_animation_frame();
        let remaining = (1. - t).powi(3);
        list.relative()
            .top(px(5. * remaining))
            .opacity(1. - 0.52 * remaining)
    }
}

pub(super) fn empty(theme: Palette, icon: &'static str, label: &'static str) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(9.))
        .text_size(px(12.))
        .text_color(rgb(theme.muted()))
        .when(!label.is_empty(), |d| {
            d.child(
                div()
                    .size(px(30.))
                    .rounded(px(10.))
                    .bg(rgb(theme.card))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path(icon)
                            .size(px(16.))
                            .text_color(rgb(theme.muted())),
                    ),
            )
            .child(label)
        })
}

#[cfg(test)]
mod tests {
    use super::FilterRail;
    use std::time::{Duration, Instant};
    #[test]
    fn rapid_changes_keep_position_and_reduced_motion_snaps() {
        let rail = FilterRail::default();
        let now = Instant::now();
        let a = (2., 36.);
        let b = (140., 192.);
        assert_eq!(rail.edges(a, now, false), a);
        assert_eq!(rail.edges(b, now, false), a);
        let mid = now + Duration::from_millis(90);
        let edges = rail.edges(b, mid, false);
        assert!(edges.0 > a.0 && edges.0 < b.0 && edges.1 > edges.0);
        assert_eq!(rail.edges(a, mid, false), edges);
        assert_eq!(rail.edges(a, mid + Duration::from_millis(220), false), a);
        assert_eq!(rail.edges(b, mid, true), b);
    }
}
