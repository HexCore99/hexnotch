use super::{
    text_input::{TextChanged, TextInput},
    *,
};
use crate::appearance::Background as Theme;
use std::{cell::Cell, rc::Rc};
#[derive(Clone, Copy)]
pub(super) struct Hsv(f32, f32, f32);
impl Hsv {
    fn from_rgb(color: u32) -> Self {
        let [_, r, g, b] = color.to_be_bytes().map(|c| c as f32 / 255.);
        let max = r.max(g).max(b);
        let diff = max - r.min(g).min(b);
        let hue = if diff == 0. {
            0.
        } else if max == r {
            ((g - b) / diff).rem_euclid(6.)
        } else if max == g {
            (b - r) / diff + 2.
        } else {
            (r - g) / diff + 4.
        };
        Self(hue / 6., if max == 0. { 0. } else { diff / max }, max)
    }
    fn rgb(self) -> u32 {
        let Self(h, s, v) = self;
        let channel = |k: f32| {
            let n = (k + h * 6.).rem_euclid(6.);
            (255. * v * (1. - s * n.min(4. - n).clamp(0., 1.))).round() as u8
        };
        u32::from_be_bytes([0, channel(5.), channel(3.), channel(1.)])
    }
}

pub(super) struct Picker {
    hsv: Option<Hsv>,
    hex: Entity<TextInput>,
    invalid: bool,
    drag: Option<(bool, Bounds<Pixels>)>,
}
impl Picker {
    pub fn new<P: ColorPage>(id: &'static str, cx: &mut Context<P>) -> Self {
        let hex = cx.new(|cx| TextInput::new(id, "#RRGGBB", cx));
        cx.subscribe(&hex, |page, _, _: &TextChanged, cx| {
            if page.picker().invalid {
                page.picker().invalid = false;
                cx.notify();
            }
        })
        .detach();
        Self {
            hsv: None,
            hex,
            invalid: false,
            drag: None,
        }
    }
    pub fn close(&mut self) {
        self.hsv = None;
        self.invalid = false;
        self.drag = None;
    }
}
pub(super) trait ColorPage: Sized + 'static {
    const NOTCH_PREVIEW: bool;
    fn select_theme(&mut self, theme: Option<Theme>, cx: &mut Context<Self>);
    fn themes(selected: Option<Theme>, narrow: bool, cx: &Context<Self>) -> Div {
        let themes: Vec<_> = Theme::THEMES
            .into_iter()
            .map(|(t, label)| (Some(t), label))
            .chain((!Self::NOTCH_PREVIEW).then_some((None, "Transparent")))
            .collect();
        div().flex().flex_col().gap(px(8.)).children(
            themes
                .chunks(if narrow { 6 } else { themes.len() })
                .map(|row| {
                    div()
                        .flex()
                        .gap(px(7.))
                        .children(row.iter().map(|&(theme, name)| {
                            let active = selected == theme;
                            let ink = theme.map_or(0xffffff, Theme::ink);
                            div()
                                .id(name)
                                .flex_1()
                                .when(!narrow && name == "Transparent", |d| d.min_w(px(63.)))
                                .when(!narrow && name == "Wallpaper", |d| d.min_w(px(54.)))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .cursor_pointer()
                                .tooltip(tip(name))
                                .child(
                                    div()
                                        .relative()
                                        .h(px(if Self::NOTCH_PREVIEW { 44. } else { 40. }))
                                        .rounded_lg()
                                        .overflow_hidden()
                                        .border_2()
                                        .border_color(if active {
                                            rgb(0x61e4ec)
                                        } else {
                                            rgba(0xffffff24)
                                        })
                                        .hover(|d| d.border_color(rgb(0x61e4ec)))
                                        .bg(rgb(match theme {
                                            Some(Theme::Glass) => 0x364044,
                                            Some(t) => t.color(),
                                            None => 0x414148,
                                        }))
                                        .when(theme.is_none(), |d| {
                                            d.child(
                                                div()
                                                    .absolute()
                                                    .inset_0()
                                                    .flex()
                                                    .flex_col()
                                                    .children((0..4).map(|y| {
                                                        div().flex().flex_1().children((0..8).map(
                                                            move |x| {
                                                                div().flex_1().bg(rgb(
                                                                    if (x + y) % 2 == 0 {
                                                                        0x505056
                                                                    } else {
                                                                        0x36363c
                                                                    },
                                                                ))
                                                            },
                                                        ))
                                                    })),
                                            )
                                        })
                                        .child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .when(!Self::NOTCH_PREVIEW, |d| d.justify_center())
                                                .when(Self::NOTCH_PREVIEW, |d| {
                                                    d.child(
                                                        div()
                                                            .w(px(24.))
                                                            .h(px(6.))
                                                            .rounded_b(px(4.))
                                                            .bg(rgb(ink)),
                                                    )
                                                })
                                                .when(active, |d| d.child(motion::check(ink, cx))),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(px(10.))
                                        .text_color(rgb(if active { 0x61e4ec } else { 0xc4c4cc }))
                                        .child(name),
                                )
                                .on_press(cx.listener(move |p, _, _, cx| {
                                    p.picker().close();
                                    p.select_theme(theme, cx);
                                }))
                        }))
                }),
        )
    }

    fn picker(&mut self) -> &mut Picker;
    fn commit_color(&mut self, color: Option<u32>, cx: &mut Context<Self>);
    fn preview_color(&mut self, color: u32, cx: &mut Context<Self>);
    fn set_picker(&mut self, hsv: Hsv, cx: &mut Context<Self>) {
        self.picker().invalid = false;
        self.picker().hsv = Some(hsv);
        self.picker().hex.update(cx, |input, cx| {
            input.set_value(&format!("#{:06X}", hsv.rgb()), cx)
        });
        cx.notify()
    }
    fn apply_hex(&mut self, cx: &mut Context<Self>) {
        if let Some(color) = appearance::parse_color(self.picker().hex.read(cx).value()) {
            self.picker().close();
            self.commit_color(Some(color), cx);
        } else {
            self.picker().invalid = true;
            cx.notify()
        }
    }

    fn pointer_color(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some((hue, bounds)) = self.picker().drag {
            let Some(mut hsv) = self.picker().hsv else {
                return;
            };
            let x = (f32::from(point.x - bounds.origin.x) / f32::from(bounds.size.width).max(1.))
                .clamp(0., 1.);
            if hue {
                hsv.0 = x
            } else {
                hsv.1 = x;
                hsv.2 = 1.
                    - (f32::from(point.y - bounds.origin.y)
                        / f32::from(bounds.size.height).max(1.))
                    .clamp(0., 1.);
            }
            self.set_picker(hsv, cx);

            self.preview_color(hsv.rgb(), cx);
        }
    }
    fn finish_color(&mut self, cx: &mut Context<Self>) {
        if self.picker().drag.take().is_some()
            && let Some(hsv) = self.picker().hsv
        {
            self.commit_color(Some(hsv.rgb()), cx);
        }
    }
    fn track_color(cx: &Context<Self>) -> impl IntoElement {
        let motion = cx.listener(|p, e: &MouseMoveEvent, _, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                p.pointer_color(e.position, cx)
            } else {
                p.finish_color(cx)
            }
        });
        let up = cx.listener(|p, e: &MouseUpEvent, _, cx| {
            if e.button == MouseButton::Left && p.picker().drag.is_some() {
                p.pointer_color(e.position, cx);
                p.finish_color(cx)
            }
        });
        canvas(
            |_, _, _| (),
            move |_, (), w, _| {
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture {
                        motion(e, w, cx)
                    }
                });
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture {
                        up(e, w, cx)
                    }
                });
            },
        )
        .absolute()
        .size(px(0.))
    }
    fn spectrum(hsv: Hsv, hue: bool, cx: &Context<Self>) -> Div {
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measure = bounds.clone();
        let gradient = |angle, a, b| {
            linear_gradient(
                angle,
                linear_color_stop(rgba(a), 0.),
                linear_color_stop(rgba(b), 1.),
            )
        };
        div()
            .relative()
            .flex()
            .w_full()
            .h(px(if hue { 18. } else { 100. }))
            .rounded_md()
            .overflow_hidden()
            .when(hue, |d| {
                d.children((0..6).map(|i| {
                    let stop = |index: usize| Hsv(index as f32 / 6., 1., 1.).rgb() << 8 | 255;
                    div()
                        .flex_1()
                        .h_full()
                        .bg(gradient(90., stop(i), stop(i + 1)))
                }))
            })
            .when(!hue, |d| {
                d.bg(gradient(
                    90.,
                    0xffffffff,
                    Hsv(hsv.0, 1., 1.).rgb() << 8 | 255,
                ))
                .child(div().size_full().bg(gradient(180., 0, 0x000000ff)))
            })
            .child(
                div()
                    .absolute()
                    .left(relative(if hue { hsv.0 } else { hsv.1 }))
                    .top(relative(if hue { 0.5 } else { 1. - hsv.2 }))
                    .ml(px(-6.))
                    .mt(px(-6.))
                    .size(px(12.))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(0xffffff))
                    .shadow_md(),
            )
            .child(
                canvas(move |b, _, _| measure.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |p, e: &MouseDownEvent, _, cx| {
                    p.picker().drag = Some((hue, bounds.get()));
                    p.pointer_color(e.position, cx)
                }),
            )
    }

    fn colors(
        picker: &Picker,
        label: impl IntoElement,
        color: u32,
        follow: bool,
        cx: &Context<Self>,
    ) -> Div {
        let toggle = div()
            .id("color-picker")
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .h(px(28.))
            .bg(rgb(CONTROL_BACKGROUND))
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(rgb(CONTROL_HOVER)))
            .child(div().size(px(16.)).rounded(px(4.)).bg(rgb(color)))
            .child(format!("#{:06X}", color))
            .on_press(cx.listener(move |p, _, _, cx| {
                if p.picker().hsv.take().is_none() {
                    p.set_picker(Hsv::from_rgb(color), cx)
                } else {
                    cx.notify()
                }
            }));
        div()
            .rounded_xl()
            .bg(rgb(0x28282a))
            .child(Self::track_color(cx))
            .child(setting_row(
                label,
                div().flex().gap(px(8.)).child(toggle).child(
                    chip("Follow theme", follow).on_press(cx.listener(|p, _, _, cx| {
                        p.picker().close();
                        p.commit_color(None, cx)
                    })),
                ),
            ))
            .when_some(picker.hsv, |d, hsv| {
                d.child(
                    div()
                        .flex()
                        .gap(px(14.))
                        .px(px(12.))
                        .pb(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(Self::spectrum(hsv, false, cx))
                                .child(Self::spectrum(hsv, true, cx)),
                        )
                        .child(
                            div()
                                .w(px(118.))
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(picker.hex.clone())
                                .child(
                                    action("Apply hex", true)
                                        .on_press(cx.listener(|p, _, _, cx| p.apply_hex(cx))),
                                )
                                .when(picker.invalid, |d| {
                                    d.child(div().text_color(rgb(0xff9292)).child("Use #RRGGBB"))
                                })
                                .capture_key_down(cx.listener(|p, e: &KeyDownEvent, _, cx| {
                                    if e.keystroke.key == "enter" {
                                        cx.stop_propagation();
                                        p.apply_hex(cx)
                                    }
                                })),
                        ),
                )
            })
    }
}
#[cfg(test)]
mod tests {
    use super::Hsv;
    #[test]
    fn picker_preserves_hex_colors() {
        for rgb in [
            0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0x808080, 0xf4f6ff, 0xffa569, 0x845811,
        ] {
            assert_eq!(Hsv::from_rgb(rgb).rgb(), rgb)
        }
    }
}
