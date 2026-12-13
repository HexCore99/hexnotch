use super::slider::{Drag, SliderPage, row_box};
use super::{save_error, update_settings};
use crate::appearance::{AppearanceSettings, Background, Layout};
use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};

const ROWS: [(&str, u32, u32); 7] = [
    ("Closed width", 150, 320),
    ("Closed height", 30, 54),
    ("Open width", 480, crate::notch_geometry::MAX_OPEN_WIDTH),
    (
        "Open height",
        crate::notch_geometry::EXPANDED_SIZE.1 as u32,
        crate::notch_geometry::MAX_OPEN_HEIGHT,
    ),
    ("Closed corners", 0, 28),
    ("Open corners", 0, 48),
    ("Gap from top", 0, 24),
];

fn values(l: Layout, gap: u32) -> [u32; 7] {
    [
        l.closed_width,
        l.closed_height,
        l.open_width,
        l.open_height,
        l.closed_corners,
        l.open_corners,
        gap,
    ]
}

fn assign(l: &mut Layout, gap: &mut u32, index: usize, value: u32) {
    match index {
        0 => l.closed_width = value,
        1 => l.closed_height = value,
        2 => l.open_width = value,
        3 => l.open_height = value,
        4 => l.closed_corners = value,
        5 => l.open_corners = value,
        6 => *gap = value,
        _ => unreachable!(),
    }
}

pub(super) struct AppearancePage {
    appearance: Entity<AppearanceSettings>,
    drag: Option<Drag>,
    save_failed: bool,
}

impl AppearancePage {
    pub(super) fn new(appearance: Entity<AppearanceSettings>) -> Self {
        Self {
            appearance,
            drag: None,
            save_failed: false,
        }
    }

    fn apply(&mut self, change: impl FnOnce(&mut AppearanceSettings), cx: &mut Context<Self>) {
        self.save_failed = update_settings(&self.appearance, change, cx).is_err();
        cx.notify();
    }
}

impl SliderPage for AppearancePage {
    const ROWS: &'static [(&'static str, u32, u32)] = &ROWS;
    fn drag(&mut self) -> &mut Option<Drag> {
        &mut self.drag
    }
    fn commit(&mut self, row: usize, value: u32, cx: &mut Context<Self>) {
        self.apply(|s| assign(&mut s.layout, &mut s.top_gap, row, value), cx);
    }
}

fn preview(l: Layout, gap: u32, theme: Background, open: bool) -> Div {
    let (w, h, r, scale) = if open {
        (l.open_width, l.open_height, l.open_corners, 0.15)
    } else {
        (l.closed_width, l.closed_height, l.closed_corners, 0.48)
    };
    let radius = px(r as f32 * scale);
    div()
        .flex_1()
        .h_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(if l.floating {
            (76. - h as f32 * scale) * 0.34 + gap.min(24) as f32 * 0.25
        } else {
            0.
        }))
        .child(
            div()
                .w(px(w as f32 * scale))
                .h(px(h as f32 * scale))
                .flex()
                .items_center()
                .rounded_b(radius)
                .relative()
                .when(l.floating, |d| d.rounded_t(radius))
                .when(!l.floating, |d| {
                    d.child(
                        crate::ui::notch::shoulders(12. * scale, theme)
                            .top(px(0.))
                            .left(px(0.))
                            .w_full(),
                    )
                })
                .bg(rgba(
                    theme.color() << 8 | if theme == Background::Glass { 190 } else { 255 },
                ))
                .text_color(rgb(theme.ink()))
                .text_size(px(9.))
                .when(open, |d| {
                    d.flex_col().justify_around().child("Music").child(
                        div()
                            .w(relative(0.8))
                            .h(px(3.))
                            .rounded_full()
                            .bg(rgba(0x88888866))
                            .child(
                                div()
                                    .w(relative(0.45))
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(theme.accent())),
                            ),
                    )
                })
                .when(!open, |d| {
                    d.justify_center().child("12:08").child(
                        div()
                            .ml(px(6.))
                            .size(px(4.))
                            .rounded_full()
                            .bg(rgb(theme.accent())),
                    )
                }),
        )
}

impl Render for AppearancePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.appearance.read(cx);
        let theme = s.background;
        let mut layout = s.layout;
        let mut gap = s.top_gap;
        if let Some(d) = self.drag {
            assign(&mut layout, &mut gap, d.row, d.value);
        }
        let accent = theme.accent();
        let colors = Background::THEMES.chunks(5).map(|group| {
            div()
                .flex()
                .gap(px(5.))
                .children(group.iter().map(|&(bg, label)| {
                    div()
                        .id(label)
                        .flex_1()
                        .h(px(42.))
                        .rounded_lg()
                        .border_2()
                        .border_color(if bg == theme {
                            rgba(accent << 8 | 255)
                        } else {
                            rgba(0xffffff12)
                        })
                        .bg(rgb(bg.color()))
                        .text_color(rgb(bg.ink()))
                        .text_size(px(11.))
                        .px(px(7.))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().w(px(30.)).h(px(5.)).rounded_full().bg(rgb(bg.ink())))
                                .child(div().size(px(7.)).rounded_full().bg(rgb(bg.accent()))),
                        )
                        .child(label)
                        .cursor_pointer()
                        .hover(|d| d.border_color(rgb(0xffffff)))
                        .on_press(
                            cx.listener(move |this, _, _, cx| {
                                this.apply(|s| s.background = bg, cx)
                            }),
                        )
                }))
        });
        div()
            .id("appearance-page")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(12.))
            .child(Self::track_drag(cx))
            .child(
                row_box()
                    .h(px(76.))
                    .bg(rgb(0x44444d))
                    .child(preview(layout, gap, theme, false))
                    .child(preview(layout, gap, theme, true)),
            )
            .child(div().mt(px(2.)).child("Theme"))
            .children(colors)
            .child(
                row_box()
                    .h(px(38.))
                    .mt(px(3.))
                    .child(div().flex_1().child("Shape"))
                    .children(
                        [(false, "Hanging"), (true, "Floating")].map(|(floating, label)| {
                            div()
                                .id(label)
                                .px(px(12.))
                                .py(px(4.))
                                .rounded_full()
                                .cursor_pointer()
                                .when(floating == layout.floating, |d| d.bg(rgb(0x505059)))
                                .hover(|d| d.bg(rgb(0x414149)))
                                .child(label)
                                .on_press(cx.listener(move |this, _, _, cx| {
                                    this.apply(|s| s.layout.floating = floating, cx)
                                }))
                        }),
                    ),
            )
            .children(
                values(layout, gap)
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| Self::slider(i, v, i != 6 || layout.floating, accent, cx)),
            )
            .when(self.save_failed, |d| d.child(save_error()))
    }
}
