use super::text_input::TextInput;
use super::{
    slider::{Drag, SliderPage},
    *,
};
use crate::{
    appearance::Background as Theme,
    windows::meter::{GROUPS, LABELS, Options},
};
use std::{cell::Cell, rc::Rc, time::Instant};
const ROW: f32 = 36.;
const AQUA: u32 = 0x61e4ec;

#[derive(Clone, Copy)]
enum Motion {
    Row {
        id: usize,
        offset: Pixels,
        top: f32,
        group: bool,
    },
    Color {
        hue: bool,
        bounds: Bounds<Pixels>,
    },
}

#[derive(Clone, Copy)]
struct Hsv(f32, f32, f32);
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

pub(super) struct MeterPage {
    settings: Entity<AppearanceSettings>,
    drag: Option<Drag>,
    motion: Option<Motion>,
    positions: [f32; LABELS.len()],
    last_frame: Instant,
    picker: Option<Hsv>,
    hex: Entity<TextInput>,
    invalid: bool,
    failed: bool,
    fps_unavailable: Entity<bool>,
    notch: WeakEntity<crate::ui::notch::Notch>,
    restarting: bool,
    restart_error: bool,
}
impl MeterPage {
    pub fn new(
        settings: Entity<AppearanceSettings>,
        notch: WeakEntity<crate::ui::notch::Notch>,
        fps_unavailable: Entity<bool>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&fps_unavailable, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        let hex = cx.new(|cx| TextInput::new("meter-hex", "#RRGGBB", cx));
        let order = settings.read(cx).meter.ordered();
        let mut positions = [0.; LABELS.len()];
        for (i, id) in order.into_iter().enumerate() {
            positions[id] = i as f32 * ROW;
        }
        Self {
            motion: None,
            positions,
            last_frame: Instant::now(),
            picker: None,
            hex,
            invalid: false,
            settings,
            drag: None,
            failed: false,
            fps_unavailable,
            notch,
            restarting: false,
            restart_error: false,
        }
    }
    fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Options)) {
        self.failed = update_settings(&self.settings, |s| edit(&mut s.meter), cx).is_err();
        cx.notify();
    }
    fn elevate(&mut self, cx: &mut Context<Self>) {
        if self.restarting {
            return;
        }
        self.restart_error = false;
        match crate::windows::startup::restart_async(true) {
            Ok(ready) => {
                self.restarting = true;
                cx.spawn(async move |this, cx| {
                    if matches!(ready.recv().await, Ok(Ok(()))) {
                        cx.update(|cx| cx.quit())
                    } else {
                        let _ = this.update(cx, |p, cx| {
                            p.restarting = false;
                            p.restart_error = true;
                            cx.notify()
                        });
                    }
                })
                .detach();
            }
            Err(_) => self.restart_error = true,
        }
        cx.notify()
    }
    fn set_picker(&mut self, hsv: Hsv, cx: &mut Context<Self>) {
        self.invalid = false;
        self.picker = Some(hsv);
        self.hex.update(cx, |input, cx| {
            input.set_value(&format!("#{:06X}", hsv.rgb()), cx)
        });
        cx.notify()
    }
    fn apply_hex(&mut self, cx: &mut Context<Self>) {
        if let Some(color) = appearance::parse_color(self.hex.read(cx).value()) {
            self.set_picker(Hsv::from_rgb(color), cx);
            self.change(cx, |o| o.accent = Some(color));
        } else {
            self.invalid = true;
            cx.notify()
        }
    }
    fn pointer(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        match self.motion {
            Some(Motion::Row {
                id, offset, group, ..
            }) => {
                let len = if group { GROUPS.len() } else { LABELS.len() };
                let top = f32::from(point.y - offset).clamp(0., ROW * (len - 1) as f32);
                self.motion = Some(Motion::Row {
                    id,
                    offset,
                    top,
                    group,
                });
                cx.notify()
            }
            Some(Motion::Color { hue, bounds }) => {
                let Some(mut hsv) = self.picker else { return };
                let x = (f32::from(point.x - bounds.origin.x)
                    / f32::from(bounds.size.width).max(1.))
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
                self.settings
                    .update(cx, |s, _| s.meter.accent = Some(hsv.rgb()));
                let _ = self.notch.update(cx, |n, cx| n.preview_meter(cx));
            }
            None => {}
        }
    }
    fn finish(&mut self, cx: &mut Context<Self>) {
        match self.motion.take() {
            Some(Motion::Row { id, top, group, .. }) => {
                let to = (top / ROW).round() as usize;
                self.change(cx, |o| {
                    if group {
                        o.move_group(id, to);
                    } else {
                        o.move_label(id, to);
                    }
                });
            }
            Some(Motion::Color { .. }) => self.change(cx, |_| {}),
            None => {}
        }
    }
    fn track_motion(cx: &Context<Self>) -> impl IntoElement {
        let motion = cx.listener(|p, e: &MouseMoveEvent, _, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                p.pointer(e.position, cx)
            } else {
                p.finish(cx)
            }
        });
        let up = cx.listener(|p, e: &MouseUpEvent, _, cx| {
            if e.button == MouseButton::Left && p.motion.is_some() {
                p.pointer(e.position, cx);
                p.finish(cx)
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
                    p.motion = Some(Motion::Color {
                        hue,
                        bounds: bounds.get(),
                    });
                    p.pointer(e.position, cx)
                }),
            )
    }
    fn colors(&self, o: Options, cx: &Context<Self>) -> Div {
        let toggle = div()
            .id("meter-picker")
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .h(px(28.))
            .bg(rgb(CONTROL_BACKGROUND))
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(rgb(CONTROL_HOVER)))
            .child(div().size(px(16.)).rounded(px(4.)).bg(rgb(o.label_color())))
            .child(format!("#{:06X}", o.label_color()))
            .on_press(cx.listener(move |p, _, _, cx| {
                if p.picker.take().is_none() {
                    p.set_picker(Hsv::from_rgb(o.label_color()), cx)
                } else {
                    cx.notify()
                }
            }));
        div()
            .rounded_xl()
            .bg(rgb(0x28282a))
            .child(setting_row(
                "Label color",
                div().flex().gap(px(8.)).child(toggle).child(
                    chip("Follow theme", o.accent.is_none()).on_press(cx.listener(
                        |p, _, _, cx| {
                            p.picker = None;
                            p.change(cx, |o| o.accent = None)
                        },
                    )),
                ),
            ))
            .when_some(self.picker, |d, hsv| {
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
                                .child(self.hex.clone())
                                .child(
                                    action("Apply hex", true)
                                        .on_press(cx.listener(|p, _, _, cx| p.apply_hex(cx))),
                                )
                                .when(self.invalid, |d| {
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
    fn themes(o: Options, narrow: bool, cx: &Context<Self>) -> Div {
        let themes: Vec<_> = Theme::THEMES
            .into_iter()
            .map(|(t, label)| (Some(t), label))
            .chain([(None, "Transparent")])
            .collect();
        div().flex().flex_col().gap(px(8.)).children(
            themes.chunks(if narrow { 6 } else { 12 }).map(|row| {
                div()
                    .flex()
                    .gap(px(7.))
                    .children(row.iter().map(|&(theme, name)| {
                        let active = o.theme == theme;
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
                                    .h(px(40.))
                                    .rounded_lg()
                                    .overflow_hidden()
                                    .border_2()
                                    .border_color(if active { rgb(AQUA) } else { rgba(0xffffff24) })
                                    .hover(|d| d.border_color(rgb(AQUA)))
                                    .bg(rgb(match theme {
                                        Some(Theme::Glass) => 0x364044,
                                        Some(t) => t.color(),
                                        None => 0x414148,
                                    }))
                                    .when(theme.is_none(), |d| {
                                        d.child(
                                            div().absolute().inset_0().flex().flex_col().children(
                                                (0..4).map(|y| {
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
                                                }),
                                            ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .child(
                                                div()
                                                    .w(px(22.))
                                                    .h(px(5.))
                                                    .rounded_b(px(4.))
                                                    .bg(rgb(ink)),
                                            )
                                            .when(active, |d| {
                                                d.child(
                                                    div()
                                                        .text_size(px(18.))
                                                        .text_color(rgb(ink))
                                                        .child("✓"),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_center()
                                    .text_size(px(10.))
                                    .text_color(rgb(if active { AQUA } else { 0xc4c4cc }))
                                    .child(name),
                            )
                            .on_press(cx.listener(move |p, _, _, cx| {
                                p.picker = None;
                                p.change(cx, |o| {
                                    o.theme = theme;
                                    o.accent = None
                                })
                            }))
                    }))
            }),
        )
    }
}
fn position(o: &mut Options, row: usize, v: u32) {
    if row == 0 { o.x = v } else { o.y = v }
}
impl SliderPage for MeterPage {
    const ROWS: &'static [(&'static str, u32, u32)] =
        &[("Horizontal", 0, 100), ("Vertical", 0, 100)];
    const UNIT: &'static str = "%";
    fn drag(&mut self) -> &mut Option<Drag> {
        &mut self.drag
    }
    fn preview(&mut self, row: usize, v: u32, cx: &mut Context<Self>) {
        self.settings
            .update(cx, |s, _| position(&mut s.meter, row, v));
        let _ = self.notch.update(cx, |n, cx| n.preview_meter(cx));
    }
    fn commit(&mut self, row: usize, v: u32, cx: &mut Context<Self>) {
        self.change(cx, |o| position(o, row, v))
    }
}
fn chip(label: &'static str, on: bool) -> Stateful<Div> {
    action(label, true)
        .border_1()
        .border_color(rgb(if on { 0x558982 } else { CONTROL_BACKGROUND }))
        .when(on, |d| d.bg(rgb(0x1b403d)).text_color(rgb(0x98f7df)))
}

impl Render for MeterPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut o = self.settings.read(cx).meter;
        if let Some(Motion::Row { id, top, group, .. }) = self.motion {
            let to = (top / ROW).round() as usize;
            if group {
                o.move_group(id, to);
            } else {
                o.move_label(id, to);
            }
        }
        let row = || div().flex().flex_wrap().items_center().gap(px(6.));
        let group = |items: Div| items.p(px(10.)).rounded_xl().bg(rgb(0x28282a));
        let targets = row().children([("Games", true), ("Any foreground app", false)].map(
            |(label, games)| {
                chip(label, o.games == games).on_press(
                    cx.listener(move |page, _, _, cx| page.change(cx, |o| o.games = games)),
                )
            },
        ));
        let metrics = [
            "FPS",
            "Average FPS",
            "1% low",
            "Frame time",
            "CPU",
            "GPU",
            "RAM",
            "VRAM",
            "CPU °C",
            "GPU °C",
            "CPU watts",
            "GPU watts",
        ];
        let active = o.selected().count();
        let blend = if cx.reduce_motion() {
            1.
        } else {
            1. - (-self.last_frame.elapsed().as_secs_f32() * 24.).exp()
        };
        self.last_frame = Instant::now();
        let mut rows = Vec::new();
        for (pos, i) in o.ordered().into_iter().enumerate() {
            let on = o.selected().any(|id| id == i);
            let target = pos as f32 * ROW;
            let y = &mut self.positions[i];
            let lifted = if let Some(Motion::Row {
                id,
                top,
                group: false,
                ..
            }) = self.motion
                && id == i
            {
                *y = top;
                true
            } else {
                if (*y - target).abs() > 0.4 {
                    *y += (target - *y) * blend;
                    if blend < 1. {
                        window.request_animation_frame()
                    }
                } else {
                    *y = target
                }
                false
            };
            let last = on && active == 1;
            let switch = setting_switch(("meter-visible", i), on)
                .when(last, |d| {
                    d.opacity(0.55).tooltip(tip("Keep one reading visible"))
                })
                .when(!last, |d| {
                    d.on_press(cx.listener(move |p, _, _, cx| p.change(cx, |o| o.mask ^= 1 << i)))
                });
            let top = *y;
            rows.push((
                lifted,
                div()
                    .id(("meter-row", i))
                    .absolute()
                    .top(px(top))
                    .h(px(ROW))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .bg(rgb(if lifted { 0x414a56 } else { 0x28282a }))
                    .when(pos == 0, |d| d.rounded_t_xl())
                    .when(pos + 1 == LABELS.len(), |d| d.rounded_b_xl())
                    .when(lifted, |d| d.shadow_md().rounded_lg())
                    .hover(|d| d.bg(rgb(if lifted { 0x414a56 } else { 0x343438 })))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .cursor_pointer()
                            .child(pages::grip())
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_color(rgb(if on { 0xf4f4f5 } else { MUTED_TEXT }))
                                    .child(metrics[i]),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |p, e: &MouseDownEvent, _, cx| {
                                    p.motion = Some(Motion::Row {
                                        id: i,
                                        group: false,
                                        offset: e.position.y - px(top),
                                        top,
                                    });
                                    cx.notify()
                                }),
                            ),
                    )
                    .child(switch),
            ));
        }
        rows.sort_by_key(|(lifted, _)| *lifted);
        let readings = div()
            .relative()
            .flex_none()
            .h(px(ROW * LABELS.len() as f32))
            .overflow_hidden()
            .rounded_xl()
            .bg(rgb(0x28282a))
            .children(rows.into_iter().map(|(_, r)| r));
        let grouping = setting_row(
            "Group readings",
            setting_switch("meter-grouped", o.grouped)
                .on_press(cx.listener(|p, _, _, cx| p.change(cx, |o| o.grouped = !o.grouped))),
        );
        let mut group_rows = Vec::new();
        for (pos, id) in o.ordered_groups().into_iter().enumerate() {
            let lifted = match self.motion {
                Some(Motion::Row {
                    id: active,
                    top,
                    group: true,
                    ..
                }) if active == id => Some(top),
                _ => None,
            };
            let top = lifted.unwrap_or(pos as f32 * ROW);
            group_rows.push((
                lifted.is_some(),
                div()
                    .id(("meter-group", id))
                    .absolute()
                    .top(px(top))
                    .h(px(ROW))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .cursor_pointer()
                    .bg(rgb(if lifted.is_some() { 0x414a56 } else { 0x28282a }))
                    .hover(|d| d.bg(rgb(0x414a56)))
                    .when(lifted.is_some(), |d| d.shadow_md().rounded_lg())
                    .child(pages::grip())
                    .child(GROUPS[id])
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |p, e: &MouseDownEvent, _, cx| {
                            p.motion = Some(Motion::Row {
                                id,
                                offset: e.position.y - px(top),
                                top,
                                group: true,
                            });
                            cx.notify();
                        }),
                    ),
            ));
        }
        group_rows.sort_by_key(|(lifted, _)| *lifted);
        let groups = div()
            .relative()
            .flex_none()
            .h(px(ROW * GROUPS.len() as f32))
            .overflow_hidden()
            .rounded_xl()
            .children(group_rows.into_iter().map(|(_, row)| row));
        let layouts = group(
            row().children(
                [
                    "Horizontal",
                    "2 rows",
                    "3 rows",
                    "4 rows",
                    "5 rows",
                    "6 rows",
                    "Vertical",
                ]
                .into_iter()
                .enumerate()
                .map(|(i, label)| {
                    let rows = if i == 6 { LABELS.len() } else { i + 1 };
                    chip(label, rows == o.rows).on_press(
                        cx.listener(move |page, _, _, cx| page.change(cx, |o| o.rows = rows)),
                    )
                }),
            ),
        );
        let sample = [
            "144", "137", "98", "6.9ms", "34%", "92%", "12.8G", "6.4G", "62", "71", "58", "214",
        ];
        let preview_rows = if o.grouped {
            o.grid(LABELS.len())
        } else {
            vec![o.selected().collect()]
        };
        let preview = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded_xl()
            .text_color(rgb(o.ink()))
            .when_some(o.theme, |d, t| d.bg(rgb(t.color())))
            .p(px(12.))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(o.theme.map_or(0xe5e5e8, Theme::muted)))
                    .child("Preview"),
            )
            .children(preview_rows.into_iter().map(|indices| {
                row().children(indices.into_iter().map(|i| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .mr(px(12.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(o.label_color()))
                                .child(LABELS[i]),
                        )
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(sample[i]))
                }))
            }));
        let note = |text: &'static str| {
            div()
                .text_size(px(12.))
                .text_color(rgb(0xb4b4bc))
                .child(text)
        };
        let unavailable = o.enabled && *self.fps_unavailable.read(cx);
        let toggle = setting_switch("meter", o.enabled)
            .on_press(cx.listener(|p, _, _, cx| p.change(cx, |o| o.enabled = !o.enabled)));
        let header = div()
            .rounded_xl()
            .bg(rgb(0x28282a))
            .child(setting_row("Show FPS meter", toggle))
            .child(setting_row("Track", targets));
        let section = |name, items| {
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(section_title(name))
                .child(items)
        };
        let narrow = window.viewport_size().width < px(835.);
        let preview = div()
            .rounded_xl()
            .p(px(8.))
            .bg(linear_gradient(
                125.,
                linear_color_stop(rgb(0x46465e), 0.),
                linear_color_stop(rgb(0x304951), 1.),
            ))
            .child(preview);
        page_stack()
            .child(Self::track_drag(cx))
            .child(Self::track_motion(cx))
            .child(header)
            .when(unavailable, |d| {
                if crate::windows::startup::is_administrator() {
                    return d.child(note(
                        "Windows could not start frame capture. Try turning the meter off and on.",
                    ));
                }
                let restart = action("Restart as administrator", !self.restarting)
                    .on_press(cx.listener(|p, _, _, cx| p.elevate(cx)));
                d.child(
                    row()
                        .child(note("No frame source is available."))
                        .child(restart),
                )
                .when(self.restart_error, |d| {
                    d.child(note("Restart canceled or unavailable."))
                })
            })
            .child(preview)
            .child(section("Theme", Self::themes(o, narrow, cx)))
            .child(self.colors(o, cx))
            .child(section(
                "Readings",
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().rounded_xl().bg(rgb(0x28282a)).child(grouping))
                    .when(o.grouped, |d| d.child(groups))
                    .child(readings),
            ))
            .when(!o.grouped, |d| d.child(section("Layout", layouts)))
            .child(setting_group(
                "Position",
                [
                    Self::slider(0, o.x, true, AQUA, cx),
                    Self::slider(1, o.y, true, AQUA, cx),
                ],
            ))
            .child(note("A dash means the reading is unavailable."))
            .when(self.failed, |p| p.child(save_error()))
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
