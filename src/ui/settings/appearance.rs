use super::color::{ColorPage, Picker};
use super::motion::PressFeedback;
use super::slider::{Drag, SliderPage};
use super::{save_error, update_settings};
use crate::appearance::{AmbientStyle, AppearanceSettings, Background, CENTERED_NOTCH, Layout};
use crate::notch_geometry::Edge;
use gpui::{prelude::*, *};
use std::time::Instant;

const ROWS: [(&str, u32, u32); 7] = [
    ("Length", 150, 320),
    ("Thickness", 30, 54),
    ("Width", 480, crate::notch_geometry::MAX_OPEN_WIDTH),
    (
        "Height",
        crate::notch_geometry::EXPANDED_SIZE.1 as u32,
        crate::notch_geometry::MAX_OPEN_HEIGHT,
    ),
    ("Corner radius", 0, 28),
    ("Corner radius", 0, 48),
    ("Gap from edge", 0, 24),
];

pub(super) fn parse_color(input: &str) -> Option<u32> {
    let input = input.trim();
    let hex = input.strip_prefix('#').unwrap_or(input);
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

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
    picker: Picker,
    preview: Option<(AmbientStyle, Instant)>,
    drag: Option<Drag>,
    save_failed: bool,
}

impl AppearancePage {
    pub(super) fn new(appearance: Entity<AppearanceSettings>, cx: &mut Context<Self>) -> Self {
        Self {
            appearance,
            picker: Picker::new("minimal-color-hex", cx),
            preview: None,
            drag: None,
            save_failed: false,
        }
    }

    fn apply(&mut self, change: impl FnOnce(&mut AppearanceSettings), cx: &mut Context<Self>) {
        self.save_failed = update_settings(&self.appearance, change, cx).is_err();
        cx.notify();
    }

    fn themes(selected: Background, narrow: bool, cx: &Context<Self>) -> Div {
        div().flex().flex_col().gap(px(8.)).children(
            Background::THEMES
                .chunks(if narrow { 6 } else { Background::THEMES.len() })
                .map(|row| {
                    div()
                        .flex()
                        .gap(px(7.))
                        .children(row.iter().map(|&(theme, name)| {
                            let active = selected == theme;
                            let ink = theme.ink();
                            div()
                                .id(name)
                                .flex_1()
                                .when(!narrow && name == "Wallpaper", |d| d.min_w(px(54.)))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .cursor_pointer()
                                .tooltip(super::tip(name))
                                .child(
                                    div()
                                        .relative()
                                        .h(px(44.))
                                        .rounded_lg()
                                        .overflow_hidden()
                                        .border_2()
                                        .border_color(if active {
                                            rgb(ACCENT)
                                        } else {
                                            rgba(0xffffff24)
                                        })
                                        .hover(|d| d.border_color(rgb(ACCENT)))
                                        .bg(rgb(if theme == Background::Glass {
                                            0x364044
                                        } else {
                                            theme.color()
                                        }))
                                        .child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .w(px(24.))
                                                        .h(px(6.))
                                                        .rounded_b(px(4.))
                                                        .bg(rgb(ink)),
                                                )
                                                .when(active, |d| {
                                                    d.child(super::motion::check(ink, cx))
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(px(10.))
                                        .text_color(rgb(if active { ACCENT } else { 0xc4c4cc }))
                                        .child(name),
                                )
                                .on_press(cx.listener(move |p, _, _, cx| {
                                    p.picker.close();
                                    p.apply(|s| s.background = theme, cx);
                                }))
                        }))
                }),
        )
    }
}

impl ColorPage for AppearancePage {
    fn picker(&mut self) -> &mut Picker {
        &mut self.picker
    }
    fn commit_color(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        self.apply(
            |s| {
                s.minimal_color = color;
                if color.is_none() {
                    s.minimal_opacity = 100;
                }
            },
            cx,
        )
    }
    fn color_opacity(&self, cx: &App) -> u32 {
        self.appearance.read(cx).minimal_opacity.min(100)
    }
    fn preview_opacity(&mut self, opacity: u32, cx: &mut Context<Self>) {
        self.appearance.update(cx, |s, cx| {
            s.minimal_opacity = opacity.min(100);
            cx.notify();
        });
        cx.notify();
    }
    fn commit_opacity(&mut self, opacity: u32, cx: &mut Context<Self>) {
        self.apply(|s| s.minimal_opacity = opacity.min(100), cx);
    }
    fn preview_color(&mut self, color: u32, cx: &mut Context<Self>) {
        self.appearance.update(cx, |s, cx| {
            if s.minimal_color != Some(color) {
                s.minimal_color = Some(color);
                cx.notify();
            }
        });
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

fn preview(
    l: Layout,
    gap: u32,
    theme: Background,
    open: bool,
    ambient: AmbientStyle,
    edge: Edge,
) -> Div {
    let (w, h, r, scale) = if open {
        (l.open_width, l.open_height, l.open_corners, 0.15)
    } else {
        (l.closed_width, l.closed_height, l.closed_corners, 0.48)
    };
    let vertical = edge.vertical();
    let scale = if vertical && !open {
        (68. / w as f32).min(scale)
    } else {
        scale
    };
    let (width, height) = if open { (w, h) } else { edge.axes((w, h)) };
    let radius = px(r as f32 * scale);
    let inset = px(if l.floating {
        6. + gap.min(24) as f32 * 0.5
    } else {
        0.
    });
    div()
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .when(!vertical, |d| d.flex_col())
        .when(matches!(edge, Edge::Right | Edge::Bottom), |d| {
            d.justify_end()
        })
        .when(vertical, |d| d.px(inset))
        .when(!vertical, |d| d.py(inset))
        .child(
            div()
                .w(px(width as f32 * scale))
                .h(px(height as f32 * scale))
                .flex()
                .items_center()
                .relative()
                .map(|d| crate::ui::notch::round_notch(d, radius, edge, l.floating))
                .when(!l.floating, |d| {
                    d.child(
                        crate::ui::notch::shoulders(12. * scale, theme.into(), edge)
                            .top_0()
                            .left_0(),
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
                .when(!open && vertical, |d| {
                    d.flex_col()
                        .justify_center()
                        .text_size(px((27. * scale).min(10.)))
                        .child("12")
                        .child("08")
                })
                .when(!open && !vertical, |d| {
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

use super::ACCENT;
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
    fn minimal_color(
        &self,
        theme: Background,
        custom: Option<u32>,
        opacity: u32,
        floating: bool,
        cx: &Context<Self>,
    ) -> Div {
        let palette = crate::ui::palette::Palette::from(theme);
        let palette = palette.with_minimal_color(custom, opacity, 1.);
        let colors = [
            (0x000000, "Black"),
            (0xffffff, "White"),
            (0x287cf6, "Blue"),
            (0x51c98b, "Green"),
            (0xffa569, "Orange"),
            (0xff94c7, "Pink"),
            (0x9b88f8, "Violet"),
        ];
        let edge = self.appearance.read(cx).notch_edge;
        let preview = div()
            .w(px(94.))
            .h(px(32.))
            .rounded_md()
            .bg(rgb(0x41496a))
            .flex()
            .items_center()
            .when(!edge.vertical(), |d| d.flex_col())
            .when(matches!(edge, Edge::Right | Edge::Bottom), |d| {
                d.justify_end()
            })
            .when(floating, |d| d.p(px(5.)))
            .child(
                div()
                    .relative()
                    .when(edge.vertical(), |d| d.w(px(5.)).h(px(19.)))
                    .when(!edge.vertical(), |d| d.w(px(64.)).h(px(8.)))
                    .map(|d| crate::ui::notch::round_notch(d, px(4.), edge, floating))
                    .bg(rgba(palette.fill()))
                    .when(!floating, |d| {
                        d.child(
                            crate::ui::notch::shoulders(
                                if edge.vertical() { 4. } else { 8. },
                                palette,
                                edge,
                            )
                            .top_0()
                            .left_0()
                            .w_full(),
                        )
                    }),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(heading("Minimal notch color"))
            .child(Self::colors(
                &self.picker,
                preview,
                palette.color(),
                opacity,
                custom.is_none(),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .children(colors.into_iter().map(|(color, label)| {
                        let selected = custom == Some(color);
                        div()
                            .id(("minimal-color", color as usize))
                            .size(px(27.))
                            .rounded_md()
                            .flex()
                            .justify_center()
                            .items_center()
                            .bg(rgb(color))
                            .border_2()
                            .border_color(rgb(if selected { ACCENT } else { LINE }))
                            .hover(|d| d.border_color(rgb(ACCENT)))
                            .cursor_pointer()
                            .tooltip(super::tip(label))
                            .when(selected, |d| {
                                d.text_color(rgb(if color == 0 { 0xffffff } else { 0x101018 }))
                                    .child("✓")
                            })
                            .on_press(cx.listener(move |page, _, _, cx| {
                                page.picker.close();
                                page.commit_color(Some(color), cx)
                            }))
                    })),
            )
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
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.apply(|s| s.ambient = style, cx)
                            }))
                            .with_hover(cx.listener(move |this, hovered, _, cx| {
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
                    .bg(rgb(super::SURFACE))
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
                                .when(active, |d| d.bg(rgb(0x324b69)))
                                .when(!active, |d| d.hover(|d| d.bg(rgb(super::CONTROL_HOVER))))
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

    fn edge_picker(edge: Edge, cx: &Context<Self>) -> Div {
        super::setting_row(
            div().child("Screen edge"),
            div()
                .flex()
                .gap(px(3.))
                .rounded_lg()
                .bg(rgb(super::CONTROL_BACKGROUND))
                .p(px(3.))
                .children(
                    [
                        (Edge::Top, "Top"),
                        (Edge::Bottom, "Bottom"),
                        (Edge::Left, "Left"),
                        (Edge::Right, "Right"),
                    ]
                    .map(|(choice, label)| {
                        let selected = choice == edge;
                        div()
                            .id(label)
                            .w(px(65.))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .rounded_md()
                            .text_size(px(13.))
                            .text_color(rgb(if selected { 0xffffff } else { MUTED }))
                            .when(selected, |d| d.bg(rgb(0x324b69)))
                            .when(!selected, |d| d.hover(|d| d.bg(rgb(super::CONTROL_HOVER))))
                            .child(label)
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.apply(|s| s.notch_edge = choice, cx)
                            }))
                    }),
                ),
        )
        .h(px(54.))
    }

    fn notch_position(position: u32, cx: &Context<Self>) -> Div {
        let moved = position != CENTERED_NOTCH;
        super::setting_row(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child("Notch position")
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(12.))
                        .text_color(rgb(0xd2d6df))
                        .child(keycap("Alt"))
                        .child("+ drag to move")
                        .child(div().px(px(3.)).text_color(rgb(MUTED)).child("·"))
                        .child(keycap("Esc"))
                        .child("to cancel"),
                ),
            super::action("Center", moved)
                .tooltip(super::tip(
                    "Move the notch back to the middle of the screen.",
                ))
                .on_press_if(
                    moved,
                    cx.listener(|this, _, _, cx| {
                        this.apply(|s| s.notch_position = CENTERED_NOTCH, cx)
                    }),
                ),
        )
        .h(px(54.))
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
                            .bg(rgb(super::SURFACE))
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
            .bg(rgb(super::SURFACE))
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
                            .text_color(rgb(ACCENT))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(LINE)))
                            .child("↺")
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.apply(|s| reset(s, rows), cx)
                            })),
                    ),
            )
            .children(rows.map(|i| Self::control(i, v[i], cx)))
    }
}

/// A key drawn as a small keycap, so a gesture's modifier reads at a glance.
fn keycap(key: &'static str) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_b_2()
        .border_color(rgb(0x4d5466))
        .bg(rgb(super::CONTROL_BACKGROUND))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xffffff))
        .child(key)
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
            .child(div().flex().h(px(90.)).flex_none().gap(px(8.)).children(
                [(false, "Closed"), (true, "Open")].map(|(open, label)| {
                    div()
                        .flex_1()
                        .relative()
                        .flex()
                        .rounded_lg()
                        .overflow_hidden()
                        .bg(linear_gradient(
                            125.,
                            linear_color_stop(rgb(0x41496a), 0.),
                            linear_color_stop(rgb(0x254753), 1.),
                        ))
                        .justify_center()
                        .child(preview(layout, gap, theme, open, s.ambient, s.notch_edge))
                        .child(
                            div()
                                .absolute()
                                .when(s.notch_edge == Edge::Bottom, |d| d.top(px(6.)))
                                .when(s.notch_edge != Edge::Bottom, |d| d.bottom(px(6.)))
                                .text_size(px(11.))
                                .text_color(rgb(0xe1e2ec))
                                .child(label),
                        )
                }),
            ))
            .child(super::setting_group(
                "Position",
                [
                    Self::edge_picker(s.notch_edge, cx),
                    Self::notch_position(s.notch_position, cx),
                ]
                .into_iter()
                .chain(
                    layout
                        .floating
                        .then(|| div().p(px(12.)).child(Self::control(6, gap, cx))),
                ),
            ))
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
            .child(self.minimal_color(
                theme,
                s.minimal_color,
                s.minimal_opacity,
                layout.floating,
                cx,
            ))
            .child(Self::indicators(theme, s.ambient, self.preview, cx))
            .child(Self::shape(layout.floating, cx))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(Self::column("Closed notch", CLOSED, &v, cx))
                    .child(Self::column("Open notch", OPEN, &v, cx)),
            )
            .when(self.save_failed, |d| d.child(save_error()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_rgb_hex_colors_and_rejects_invalid_values() {
        assert_eq!(super::parse_color("#FF7A55"), Some(0xff7a55));
        assert_eq!(super::parse_color(" 287cf6 "), Some(0x287cf6));
        assert_eq!(super::parse_color("000000"), Some(0));
        for invalid in ["", "#FFF", "0xFFFFFF", "#FFFFFFFF", "#ZZZZZZ"] {
            assert_eq!(super::parse_color(invalid), None);
        }
    }
}
