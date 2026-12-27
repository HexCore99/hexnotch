use super::*;
use std::time::Instant;

const GROUPS: [(&str, &[Page]); 3] = [
    ("App", &[Page::General, Page::Shortcuts, Page::Update]),
    (
        "Notch",
        &[
            Page::Appearance,
            Page::Pages,
            Page::Display,
            Page::Animation,
            Page::Popups,
        ],
    ),
    (
        "Features",
        &[
            Page::Music,
            Page::Clipboard,
            Page::Gifs,
            Page::Search,
            Page::Meter,
            Page::Pomodoro,
            Page::PrayerTimes,
            Page::Notifications,
        ],
    ),
];

impl Page {
    fn icon(self) -> &'static str {
        match self {
            Self::General => "settings.svg",
            Self::Shortcuts => "keyboard.svg",
            Self::Update => "chevrons-up.svg",
            Self::Appearance => "circle-half.svg",
            Self::Pages => "list-bullets.svg",
            Self::Display => "monitor.svg",
            Self::Animation => "easing-curve.svg",
            Self::Popups => "bell.svg",
            Self::Music => "music.svg",
            Self::Gifs => "gif.svg",
            Self::Clipboard => "clipboard.svg",
            Self::Search => "search.svg",
            Self::Meter => "focus-chart.svg",
            Self::Pomodoro => "timer.svg",
            Self::PrayerTimes => "moon.svg",
            Self::Notifications => "volume-high.svg",
            Self::Feedback => "feedback.svg",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Edges {
    top: f32,
    bottom: f32,
}

struct Slide {
    start: Instant,
    from: Edges,
    to: Edges,
}

impl Slide {
    fn sample(&self, now: Instant) -> Edges {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / 0.31).min(1.);
        if t >= 1. {
            return self.to;
        }
        // Give the leading edge a head start. Limit the stretch on long jumps
        // so the selection never expands into a whole block of rows.
        let ease = |x: f32| 1. - (1. - x).powi(3) * (1. + 3. * x);
        let distance = self.to.top - self.from.top;
        let shift = (self.to.bottom - self.from.bottom + distance) * 0.5;
        let stretch = (shift.abs() * 0.24).min(15.) * (4. * t * (1. - t)).powi(2);
        let progress = ease(t);
        Edges {
            top: self.from.top + distance * progress - stretch,
            bottom: self.from.bottom + (self.to.bottom - self.from.bottom) * progress + stretch,
        }
    }
}

#[derive(Default)]
pub(super) struct Sidebar {
    slide: Option<Slide>,
    hovered: Option<Page>,
}

impl Sidebar {
    fn selection(&mut self, target: Edges, now: Instant, reduced: bool) -> Edges {
        let Some(slide) = &self.slide else {
            self.slide = Some(Slide {
                from: target,
                to: target,
                start: now,
            });
            return target;
        };
        if reduced {
            self.slide = Some(Slide {
                from: target,
                to: target,
                start: now,
            });
            return target;
        }
        let current = slide.sample(now);
        if slide.to != target {
            self.slide = Some(Slide {
                from: current,
                to: target,
                start: now,
            });
        }
        current
    }
}

struct Layout {
    header: f32,
    group: f32,
    step: f32,
    feedback: f32,
}
impl Layout {
    fn new(height: f32) -> Self {
        let header = if height < 650. { 52. } else { 68. };
        let group = if height < 650. { 22. } else { 30. };
        let rows = GROUPS.iter().map(|(_, pages)| pages.len()).sum::<usize>() + 1;
        let step =
            ((height - header - group * GROUPS.len() as f32 - 22.) / rows as f32).clamp(24., 38.);
        Self {
            header,
            group,
            step,
            feedback: height - step - 10.,
        }
    }
    fn top(&self, page: Page) -> f32 {
        if page == Page::Feedback {
            return self.feedback;
        }
        let mut y = self.header;
        for (_, pages) in GROUPS {
            y += self.group;
            for &p in pages {
                if p == page {
                    return y;
                }
                y += self.step;
            }
        }
        unreachable!()
    }
    fn edges(&self, page: Page) -> Edges {
        let top = self.top(page);
        Edges {
            top,
            bottom: top + self.step - 2.,
        }
    }
}

impl SettingsView {
    fn sidebar_item(&self, page: Page, layout: &Layout, cx: &Context<Self>) -> Div {
        let selected = self.page == page;
        let update = page == Page::Update && self.updates.read(cx).available_version.is_some();
        div()
            .absolute()
            .top(px(layout.top(page)))
            .left(px(10.))
            .right(px(10.))
            .child(
                div()
                    .id(page.title())
                    .w_full()
                    .h(px(layout.step - 2.))
                    .rounded(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .px(px(13.))
                    .cursor_pointer()
                    .text_color(rgb(if selected { 0xffffff } else { 0xd3d9e6 }))
                    .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(
                        svg()
                            .path(page.icon())
                            .size(px(16.))
                            .text_color(rgb(if selected { ACCENT } else { 0xaab7cc })),
                    )
                    .child(page.title())
                    .when(update, |d| {
                        d.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(0xffd48a))
                                .child("New"),
                        )
                    })
                    .when(!selected && self.sidebar.hovered == Some(page), |d| {
                        d.bg(rgba(0xc3dcff16))
                    })
                    .on_press(cx.listener(move |this, _, _, cx| this.show_page(page, cx)))
                    .with_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over && this.sidebar.hovered != Some(page) {
                            this.sidebar.hovered = Some(page);
                        } else if !*over && this.sidebar.hovered == Some(page) {
                            this.sidebar.hovered = None;
                        } else {
                            return;
                        }
                        cx.notify();
                    })),
            )
    }

    pub(super) fn sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let viewport = window.viewport_size();
        let height = f32::from(viewport.height).max(556.);
        let layout = Layout::new(height);
        let target = layout.edges(self.page);
        let now = Instant::now();
        let reduced = cx.reduce_motion();
        let mark = self.sidebar.selection(target, now, reduced);
        if mark != target {
            window.request_animation_frame();
        }
        let mut rail = div()
            .relative()
            .w(px(if viewport.width < px(800.) {
                184.
            } else {
                210.
            }))
            .flex_none()
            .h(px(height))
            .rounded_l_xl()
            .bg(linear_gradient(
                160.,
                linear_color_stop(rgb(0x202a40), 0.),
                linear_color_stop(rgb(0x111522), 1.),
            ))
            .border_r_1()
            .border_color(rgba(0xb3d4ff15))
            .child(
                div()
                    .h(px(layout.header))
                    .pl(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(img("hexnotch-window.png").size(px(32.)).flex_none())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("HexNotch"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .text_color(rgb(MUTED_TEXT))
                                    .child("Settings"),
                            ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(mark.top))
                    .left(px(10.))
                    .right(px(10.))
                    .h(px(mark.bottom - mark.top))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(rgba(0xb1dbff35))
                    .bg(linear_gradient(
                        105.,
                        linear_color_stop(rgba(0x79baff45), 0.),
                        linear_color_stop(rgba(0x97a6ff1c), 1.),
                    ))
                    .flex()
                    .items_center()
                    .child(div().w(px(3.)).h(px(15.)).rounded_full().bg(rgb(ACCENT))),
            );
        for (title, pages) in GROUPS {
            rail = rail
                .child(
                    div()
                        .absolute()
                        .left(px(23.))
                        .top(px(layout.top(pages[0]) - layout.group))
                        .h(px(layout.group))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(rgb(0x96a5bf))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(pages.iter().map(|&p| self.sidebar_item(p, &layout, cx)));
        }
        rail.child(
            div()
                .absolute()
                .left(px(18.))
                .right(px(18.))
                .top(px(layout.feedback - 7.))
                .h(px(1.))
                .bg(rgba(0xffffff15)),
        )
        .child(self.sidebar_item(Page::Feedback, &layout, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{Instant, Layout, Page, Sidebar};
    use std::time::Duration;
    #[test]
    fn interrupted_selection_is_continuous_and_settles() {
        let layout = Layout::new(742.);
        let mut state = Sidebar::default();
        let start = Instant::now();
        let a = layout.edges(Page::General);
        let b = layout.edges(Page::PrayerTimes);
        let c = layout.edges(Page::Shortcuts);
        assert_eq!(state.selection(a, start, false), a);
        assert_eq!(state.selection(b, start, false), a);
        let mid = start + Duration::from_millis(110);
        let moving = state.selection(b, mid, false);
        assert!(moving.top > a.top && moving.bottom < b.bottom);
        assert!(moving.bottom - moving.top > a.bottom - a.top);
        assert_eq!(state.selection(c, mid, false), moving);
        assert_eq!(
            state.selection(c, mid + Duration::from_millis(320), false),
            c
        );
        assert_eq!(state.selection(a, mid, true), a);
    }
    #[test]
    fn all_destinations_fit_at_supported_heights() {
        for h in [556., 600., 649., 650., 724., 742.] {
            let l = Layout::new(h);
            assert!(l.edges(Page::Notifications).bottom < l.feedback - 7.);
            assert!(l.edges(Page::Feedback).bottom < h);
        }
    }
}
