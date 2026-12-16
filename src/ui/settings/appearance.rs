use super::slider::{Drag, SliderPage};
use super::{save_error, update_settings};
use crate::appearance::{AmbientStyle, AppearanceSettings, Background, Layout};
use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};
use std::time::Instant;

const ROWS: [(&str, u32, u32); 7] = [
    ("Width", 150, 320),
    ("Height", 30, 54),
    ("Width", 480, crate::notch_geometry::MAX_OPEN_WIDTH),
    (
        "Height",
        crate::notch_geometry::EXPANDED_SIZE.1 as u32,
        crate::notch_geometry::MAX_OPEN_HEIGHT,
    ),
    ("Corner radius", 0, 28),
    ("Corner radius", 0, 48),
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
    preview: Option<(AmbientStyle, Instant)>,
    drag: Option<Drag>,
    save_failed: bool,
}

impl AppearancePage {
    pub(super) fn new(appearance: Entity<AppearanceSettings>) -> Self {
        Self {
            appearance,
            preview: None,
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

fn preview(l: Layout, gap: u32, theme: Background, open: bool, ambient: AmbientStyle) -> Div {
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
            6. + gap.min(24) as f32 * 0.5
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
                        crate::ui::notch::shoulders(12. * scale, theme.into())
                            .top(px(0.))
                            .left(px(0.))
                            .w_full(),
                    )
                })
                .bg(rgba(crate::ui::palette::Palette::from(theme).fill()))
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
                    d.justify_center()
                        .child("12:08")
                        .when(ambient != AmbientStyle::None, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left(px(5.))
                                    .top_0()
                                    .bottom_0()
                                    .flex()
                                    .items_center()
                                    .child(crate::ui::ambient::mark(
                                        ambient,
                                        theme.into(),
                                        10.,
                                        None,
                                        false,
                                    )),
                            )
                        })
                }),
        )
}

const ACCENT: u32 = 0x62dce6;
const MUTED: u32 = 0xb9b9c1;
const LINE: u32 = 0x36363b;
const CLOSED: [usize; 3] = [0, 1, 4];
const OPEN: [usize; 3] = [2, 3, 5];

use super::section_title as heading;

fn reset(settings: &mut AppearanceSettings, rows: [usize; 3]) {
    let defaults = values(Layout::default(), 0);
    for row in rows {
        assign(
            &mut settings.layout,
            &mut settings.top_gap,
            row,
            defaults[row],
        );
    }
}

impl AppearancePage {
    fn themes(theme: Background, narrow: bool, cx: &Context<Self>) -> Div {
        let columns = if narrow { 5 } else { Background::THEMES.len() };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(Background::THEMES.chunks(columns).map(|row| {
                div()
                    .flex()
                    .flex_none()
                    .gap(px(10.))
                    .children(row.iter().copied().map(|(bg, label)| {
                        let active = bg == theme;
                        div()
                            .id(label)
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .w_full()
                                    .h(px(44.))
                                    .rounded_lg()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .border_2()
                                    .border_color(if active {
                                        rgb(ACCENT)
                                    } else {
                                        rgba(0xffffff20)
                                    })
                                    .bg(rgb(if bg == Background::Glass {
                                        0x364044
                                    } else {
                                        bg.color()
                                    }))
                                    .hover(|d| {
                                        d.border_color(rgb(if active { ACCENT } else { 0x8a8a92 }))
                                    })
                                    .child(
                                        div()
                                            .w(px(24.))
                                            .h(px(6.))
                                            .rounded_b(px(4.))
                                            .bg(rgb(bg.ink())),
                                    )
                                    .when(active, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(20.))
                                                .line_height(px(28.))
                                                .text_color(rgb(if bg == Background::Light {
                                                    0x006a76
                                                } else {
                                                    ACCENT
                                                }))
                                                .child("✓"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_center()
                                    .text_size(px(11.))
                                    .text_color(rgb(if active { ACCENT } else { MUTED }))
                                    .child(label),
                            )
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.apply(|s| s.background = bg, cx)
                            }))
                    }))
            }))
    }

    fn indicators(
        theme: Background,
        selected: AmbientStyle,
        preview: Option<(AmbientStyle, Instant)>,
        cx: &Context<Self>,
    ) -> Div {
        let options = [
            (AmbientStyle::Ribbon, "Ribbon"),
            (AmbientStyle::Glint, "Glint"),
            (AmbientStyle::Fan, "Fan"),
            (AmbientStyle::None, "None"),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .flex_none()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading("Ambient indicator"))
                    .when(!cx.reduce_motion(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child("Hover to preview"),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .children(options.map(|(style, label)| {
                        let active = style == selected;
                        let start = preview
                            .filter(|(target, _)| *target == style)
                            .map(|(_, time)| time);
                        div()
                            .id(label)
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.))
                            .cursor_pointer()
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(|s| s.bg(rgb(LINE)))
                            .rounded_lg()
                            .child(
                                div()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w_full()
                                    .h(px(46.))
                                    .rounded_lg()
                                    .bg(rgb(theme.color()))
                                    .border_2()
                                    .border_color(if active {
                                        rgb(ACCENT)
                                    } else {
                                        rgba(0xffffff20)
                                    })
                                    .hover(|s| {
                                        s.border_color(rgb(if active { ACCENT } else { 0x8a8a92 }))
                                    })
                                    .when(style != AmbientStyle::None, |d| {
                                        d.child(crate::ui::ambient::mark(
                                            style,
                                            theme.into(),
                                            30.,
                                            start,
                                            false,
                                        ))
                                    })
                                    .when(style == AmbientStyle::None, |d| {
                                        d.child(
                                            div()
                                                .w(px(16.))
                                                .h(px(2.))
                                                .rounded_full()
                                                .bg(rgb(theme.muted())),
                                        )
                                    })
                                    .when(active, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .right(px(8.))
                                                .text_color(rgb(theme.ink()))
                                                .text_size(px(14.))
                                                .child("✓"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(if active { ACCENT } else { MUTED }))
                                    .child(label),
                            )
                            .on_hover(cx.listener(move |this, hovered, _, cx| {
                                if style != AmbientStyle::None && !cx.reduce_motion() {
                                    if *hovered {
                                        this.preview = Some((style, Instant::now()));
                                    } else if this
                                        .preview
                                        .is_some_and(|(current, _)| current == style)
                                    {
                                        this.preview = None;
                                    }
                                    cx.notify();
                                }
                            }))
                            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    this.apply(|s| s.ambient = style, cx);
                                }
                            }))
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.apply(|s| s.ambient = style, cx)
                            }))
                    })),
            )
    }

    fn shape(floating: bool, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .child(heading("Notch shape"))
            .child(
                div()
                    .flex()
                    .rounded_lg()
                    .bg(rgb(0x2a2a2f))
                    .p(px(4.))
                    .gap(px(3.))
                    .children(
                        [(false, "Hanging"), (true, "Floating")].map(|(pill, label)| {
                            let active = pill == floating;
                            div()
                                .id(label)
                                .w(px(112.))
                                .h(px(32.))
                                .rounded_md()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(9.))
                                .text_color(rgb(if active { 0xffffff } else { MUTED }))
                                .when(active, |d| d.bg(rgb(0x494950)))
                                .when(!active, |d| d.hover(|d| d.bg(rgb(0x37373d))))
                                .child(
                                    div()
                                        .w(px(18.))
                                        .h(px(12.))
                                        .border_1()
                                        .border_color(rgb(if active { 0xffffff } else { MUTED }))
                                        .when(pill, |d| d.rounded_full())
                                        .when(!pill, |d| d.rounded_b(px(4.))),
                                )
                                .child(label)
                                .on_press(cx.listener(move |this, _, _, cx| {
                                    this.apply(|s| s.layout.floating = pill, cx)
                                }))
                        }),
                    ),
            )
    }

    fn control(i: usize, value: u32, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(1.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(rgb(0xd0d0d6))
                            .child(ROWS[i].0),
                    )
                    .child(
                        div()
                            .w(px(80.))
                            .h(px(29.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0x45454c))
                            .bg(rgb(0x28282d))
                            .child(format!("{value} px")),
                    ),
            )
            .child(
                div()
                    .px(px(6.))
                    .child(Self::slider_track(i, value, true, ACCENT, cx).w_full()),
            )
    }

    fn column(title: &'static str, rows: [usize; 3], v: &[u32; 7], cx: &Context<Self>) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .rounded_xl()
            .bg(rgb(0x28282a))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(heading(title))
                    .child(
                        div()
                            .id(title)
                            .tooltip(super::tip("Restore the default dimensions for this shape."))
                            .size(px(26.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .text_size(px(17.))
                            .text_color(rgb(MUTED))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(LINE)).text_color(rgb(ACCENT)))
                            .child("↺")
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.apply(|s| reset(s, rows), cx)
                            })),
                    ),
            )
            .children(rows.map(|i| Self::control(i, v[i], cx)))
    }
}

impl Render for AppearancePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.appearance.read(cx);
        let theme = s.background;
        let mut layout = s.layout;
        let mut gap = s.top_gap;
        if let Some(d) = self.drag {
            assign(&mut layout, &mut gap, d.row, d.value);
        }
        let v = values(layout, gap);
        super::page_stack()
            .child(Self::track_drag(cx))
            .child(
                div()
                    .flex()
                    .h(px(90.))
                    .flex_none()
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(linear_gradient(
                        125.,
                        linear_color_stop(rgb(0x46465e), 0.),
                        linear_color_stop(rgb(0x304951), 1.),
                    ))
                    .children([(false, "Closed"), (true, "Open")].map(|(open, label)| {
                        div()
                            .flex_1()
                            .relative()
                            .flex()
                            .justify_center()
                            .child(preview(layout, gap, theme, open, s.ambient))
                            .child(
                                div()
                                    .absolute()
                                    .bottom(px(6.))
                                    .text_size(px(11.))
                                    .text_color(rgb(0xe1e2ec))
                                    .child(label),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(heading("Theme"))
                    .child(Self::themes(
                        theme,
                        window.viewport_size().width < px(840.),
                        cx,
                    )),
            )
            .child(Self::indicators(theme, s.ambient, self.preview, cx))
            .child(Self::shape(layout.floating, cx))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(Self::column("Closed notch", CLOSED, &v, cx))
                    .child(Self::column("Open notch", OPEN, &v, cx)),
            )
            .when(layout.floating, |d| {
                d.child(super::setting_group(
                    "Position",
                    [div().p(px(12.)).child(Self::control(6, gap, cx))],
                ))
            })
            .when(self.save_failed, |d| d.child(save_error()))
    }
}
