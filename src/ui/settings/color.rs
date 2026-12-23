use super::{
    text_input::{TextChanged, TextInput},
    *,
};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColorDrag {
    Saturation,
    Hue,
    Opacity,
}

fn alpha(opacity: u32) -> u32 {
    (opacity.min(100) * 255 + 50) / 100
}

fn opacity_at(point: Point<Pixels>, bounds: Bounds<Pixels>) -> u32 {
    let x = f32::from(point.x - bounds.origin.x - px(6.));
    let width = (f32::from(bounds.size.width) - 12.).max(1.);
    ((x / width).clamp(0., 1.) * 100.).round() as u32
}

fn transparency_grid() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, (), window, _| {
            window.paint_quad(fill(bounds, rgb(0x46464c)));
            let cell = 6.;
            let columns = (f32::from(bounds.size.width) / cell).ceil() as u32;
            let rows = (f32::from(bounds.size.height) / cell).ceil() as u32;
            for row in 0..rows {
                for col in 0..columns {
                    if (row + col) % 2 == 0 {
                        let offset = point(px(col as f32 * cell), px(row as f32 * cell));
                        let size = size(
                            px(cell).min(bounds.size.width - offset.x),
                            px(cell).min(bounds.size.height - offset.y),
                        );
                        window.paint_quad(fill(
                            Bounds::new(bounds.origin + offset, size),
                            rgb(0x77777f),
                        ));
                    }
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

pub(super) struct Picker {
    hsv: Option<Hsv>,
    hex: Entity<TextInput>,
    invalid: bool,
    drag: Option<(ColorDrag, Bounds<Pixels>)>,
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
    fn picker(&mut self) -> &mut Picker;
    fn commit_color(&mut self, color: Option<u32>, cx: &mut Context<Self>);
    fn preview_color(&mut self, color: u32, cx: &mut Context<Self>);
    fn color_opacity(&self, cx: &App) -> u32;
    fn preview_opacity(&mut self, opacity: u32, cx: &mut Context<Self>);
    fn commit_opacity(&mut self, opacity: u32, cx: &mut Context<Self>);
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
        if let Some((target, bounds)) = self.picker().drag {
            let Some(mut hsv) = self.picker().hsv else {
                return;
            };
            if target == ColorDrag::Opacity {
                let opacity = opacity_at(point, bounds);
                if opacity != self.color_opacity(cx) {
                    self.preview_opacity(opacity, cx);
                }
                return;
            }
            let x = (f32::from(point.x - bounds.origin.x) / f32::from(bounds.size.width).max(1.))
                .clamp(0., 1.);
            if target == ColorDrag::Hue {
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
        if let Some((target, _)) = self.picker().drag.take() {
            if target == ColorDrag::Opacity {
                self.commit_opacity(self.color_opacity(cx), cx);
            } else if let Some(hsv) = self.picker().hsv {
                self.commit_color(Some(hsv.rgb()), cx);
            }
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
                    p.picker().drag = Some((
                        if hue {
                            ColorDrag::Hue
                        } else {
                            ColorDrag::Saturation
                        },
                        bounds.get(),
                    ));
                    p.pointer_color(e.position, cx)
                }),
            )
    }

    fn opacity_slider(color: u32, opacity: u32, cx: &Context<Self>) -> Div {
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measure = bounds.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED_TEXT))
                    .child("Opacity")
                    .child(format!("{}%", opacity.min(100))),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(18.))
                    .rounded_md()
                    .overflow_hidden()
                    .cursor_pointer()
                    .child(transparency_grid())
                    .child(div().absolute().inset_0().bg(linear_gradient(
                        90.,
                        linear_color_stop(rgba(color << 8), 0.),
                        linear_color_stop(rgba(color << 8 | 255), 1.),
                    )))
                    .child(
                        canvas(
                            move |bounds, _, _| measure.set(bounds),
                            move |bounds, (), window, _| {
                                let radius = px(6.);
                                let center = bounds.origin
                                    + point(
                                        radius
                                            + (bounds.size.width - radius * 2.)
                                                * (opacity.min(100) as f32 / 100.),
                                        bounds.size.height / 2.,
                                    );
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            center - point(radius, radius),
                                            size(radius * 2., radius * 2.),
                                        ),
                                        rgba(0),
                                    )
                                    .corner_radii(radius)
                                    .border_widths(px(2.))
                                    .border_color(rgb(0xffffff)),
                                );
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |page, event: &MouseDownEvent, _, cx| {
                            page.picker().drag = Some((ColorDrag::Opacity, bounds.get()));
                            page.pointer_color(event.position, cx);
                        }),
                    ),
            )
    }

    fn colors(
        picker: &Picker,
        label: impl IntoElement,
        color: u32,
        opacity: u32,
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
            .child(
                div()
                    .relative()
                    .size(px(16.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .child(transparency_grid())
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(rgba(color << 8 | alpha(opacity))),
                    ),
            )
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
            .bg(rgb(super::SURFACE))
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
                                .child(Self::spectrum(hsv, true, cx))
                                .child(Self::opacity_slider(hsv.rgb(), opacity, cx)),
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
    use super::{Hsv, alpha, opacity_at};
    use gpui::{Bounds, point, px, size};
    #[test]
    fn opacity_pointer_matches_thumb_centers_and_clamps_outside_the_track() {
        let bounds = Bounds::new(point(px(10.), px(0.)), size(px(200.), px(18.)));
        assert_eq!(opacity_at(point(px(16.), px(9.)), bounds), 0);
        assert_eq!(opacity_at(point(px(110.), px(9.)), bounds), 50);
        assert_eq!(opacity_at(point(px(204.), px(9.)), bounds), 100);
        assert_eq!(opacity_at(point(px(-200.), px(9.)), bounds), 0);
        assert_eq!(opacity_at(point(px(500.), px(9.)), bounds), 100);
    }

    #[test]
    fn opacity_maps_percentages_to_alpha_without_overflow() {
        assert_eq!(alpha(0), 0);
        assert_eq!(alpha(50), 128);
        assert_eq!(alpha(100), 255);
        assert_eq!(alpha(u32::MAX), 255);
    }

    #[test]
    fn picker_preserves_hex_colors() {
        for rgb in [
            0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0x808080, 0xf4f6ff, 0xffa569, 0x845811,
        ] {
            assert_eq!(Hsv::from_rgb(rgb).rgb(), rgb)
        }
    }
}
