use super::color::{ColorPage, Picker};
use super::{
    slider::{Drag, SliderPage},
    *,
};
use crate::windows::meter::{GROUPS, LABELS, METRIC_GROUP, Options, format_value, is_executable};
use std::path::PathBuf;
use std::time::Instant;
const ROW: f32 = 36.;
const AQUA: u32 = 0x61e4ec;

pub(super) fn tip_callout(icon: &'static str, text: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(9.))
        .rounded_lg()
        .border_1()
        .border_color(rgb(0x345652))
        .bg(rgb(0x213331))
        .px(px(11.))
        .py(px(8.))
        .text_size(px(12.))
        .text_color(rgb(0xe1f2ef))
        .child(
            svg()
                .path(icon)
                .size(px(14.))
                .flex_none()
                .text_color(rgb(AQUA)),
        )
        .child(div().min_w_0().child(text))
}

#[derive(Clone, Copy)]
struct Motion {
    id: usize,
    offset: Pixels,
    top: f32,
    group: bool,
}
pub(super) struct MeterPage {
    settings: Entity<AppearanceSettings>,
    drag: Option<Drag>,
    motion: Option<Motion>,
    positions: [f32; LABELS.len()],
    last_frame: Instant,
    picker: Picker,
    failed: bool,
    app_error: Option<&'static str>,
    fps_unavailable: Entity<bool>,
    notch: WeakEntity<crate::ui::notch::Notch>,
    admin: bool,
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
        let order = settings.read(cx).meter.ordered();
        let mut positions = [0.; LABELS.len()];
        for (i, id) in order.into_iter().enumerate() {
            positions[id] = i as f32 * ROW;
        }
        Self {
            motion: None,
            positions,
            last_frame: Instant::now(),
            picker: Picker::new("meter-hex", cx),
            settings,
            drag: None,
            failed: false,
            app_error: None,
            fps_unavailable,
            notch,
            admin: crate::windows::startup::is_administrator(),
        }
    }
    fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Options)) {
        self.failed = update_settings(&self.settings, |s| edit(&mut s.meter), cx).is_err();
        cx.notify();
    }
    fn choose_app(&mut self, include: bool, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose an executable".into()),
        });
        cx.spawn(async move |this, cx| {
            let selection = selection.await;
            let _ = this.update(cx, |page, cx| {
                page.app_error = match selection {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next().filter(|p| is_executable(p)) {
                            page.failed = update_settings(
                                &page.settings,
                                |s| s.meter_games.set(path, include),
                                cx,
                            )
                            .is_err();
                            None
                        } else {
                            Some("Choose an .exe file.")
                        }
                    }
                    Ok(Ok(None)) => None,
                    _ => Some("Couldn’t open the executable picker."),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn app_group(
        title: &'static str,
        button: &'static str,
        paths: &[PathBuf],
        include: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let rows = paths.iter().enumerate().map(|(i, path)| {
            let label = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            let full_path = path.display().to_string();
            let path = path.clone();
            setting_row(
                div()
                    .min_w_0()
                    .flex_1()
                    .py(px(5.))
                    .child(div().truncate().child(label))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED_TEXT))
                            .child(full_path),
                    ),
                div()
                    .id((title, i))
                    .child(
                        action("Remove", true).on_press(cx.listener(move |page, _, _, cx| {
                            page.failed = update_settings(
                                &page.settings,
                                |s| s.meter_games.remove(&path),
                                cx,
                            )
                            .is_err();
                            cx.notify();
                        })),
                    ),
            )
        });
        let add = setting_row(
            if paths.is_empty() {
                "No executables added"
            } else {
                "Add an executable"
            },
            action(button, true)
                .on_press(cx.listener(move |page, _, _, cx| page.choose_app(include, cx))),
        );
        setting_group(title, rows.chain([add]))
    }
    fn pointer(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(Motion {
            id, offset, group, ..
        }) = self.motion
        {
            let len = if group { GROUPS.len() } else { LABELS.len() };
            let top = f32::from(point.y - offset).clamp(0., ROW * (len - 1) as f32);
            self.motion = Some(Motion {
                id,
                offset,
                top,
                group,
            });
            cx.notify()
        }
    }
    fn finish(&mut self, cx: &mut Context<Self>) {
        if let Some(Motion { id, top, group, .. }) = self.motion.take() {
            let to = (top / ROW).round() as usize;
            self.change(cx, |o| {
                if group {
                    o.move_group(id, to);
                } else {
                    o.move_label(id, to);
                }
            });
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
            .update(cx, |s, _| s.meter.set_position_axis(row, v));
        let _ = self.notch.update(cx, |n, cx| n.preview_meter(cx));
    }
    fn commit(&mut self, row: usize, v: u32, cx: &mut Context<Self>) {
        self.change(cx, |o| o.set_position_axis(row, v))
    }
}
impl ColorPage for MeterPage {
    fn picker(&mut self) -> &mut Picker {
        &mut self.picker
    }
    fn commit_color(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        self.change(cx, |o| o.accent = color)
    }
    fn preview_color(&mut self, color: u32, cx: &mut Context<Self>) {
        self.settings
            .update(cx, |s, _| s.meter.accent = Some(color));
        let _ = self.notch.update(cx, |n, cx| n.preview_meter(cx));
    }
}
impl Render for MeterPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut o = self.settings.read(cx).meter;
        let rules = &self.settings.read(cx).meter_games;
        let included = Self::app_group("My games", "Add game", &rules.included, true, cx);
        let excluded = Self::app_group("Excluded apps", "Exclude app", &rules.excluded, false, cx);
        if let Some(Motion { id, top, group, .. }) = self.motion {
            let to = (top / ROW).round() as usize;
            if group {
                o.move_group(id, to);
            } else {
                o.move_label(id, to);
            }
        }
        let row = || div().flex().flex_wrap().items_center().gap(px(6.));
        let group = |items: Div| items.p(px(10.)).rounded_xl().bg(rgb(0x28282a));
        let targets = row()
            .when(o.games, |d| {
                d.child(
                    div()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded_md()
                        .bg(rgb(0x473922))
                        .text_color(rgb(0xffd28b))
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Beta"),
                )
            })
            .children(
                [("Games", true), ("Any foreground app", false)].map(|(label, games)| {
                    chip(label, o.games == games).on_press(
                        cx.listener(move |page, _, _, cx| page.change(cx, |o| o.games = games)),
                    )
                }),
            );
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
            let lifted = if let Some(Motion {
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
                .on_press_if(
                    !last,
                    cx.listener(move |p, _, _, cx| p.change(cx, |o| o.mask ^= 1 << i)),
                );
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
                                    p.motion = Some(Motion {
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
                Some(Motion {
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
                            p.motion = Some(Motion {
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
        let layout_choices: &[(usize, &str)] = if o.grouped {
            &[
                (1, "Side by side"),
                (2, "2 rows"),
                (3, "3 rows"),
                (GROUPS.len(), "Separate rows"),
                (0, "Vertical"),
            ]
        } else {
            &[
                (1, "Horizontal"),
                (2, "2 rows"),
                (3, "3 rows"),
                (4, "4 rows"),
                (5, "5 rows"),
                (6, "6 rows"),
                (LABELS.len(), "Vertical"),
            ]
        };
        let selected_rows = if o.grouped {
            if o.vertical_groups { 0 } else { o.group_rows }
        } else {
            o.rows
        };
        let layouts = group(row().children(layout_choices.iter().map(|&(rows, label)| {
            chip(label, rows == selected_rows).on_press(cx.listener(move |page, _, _, cx| {
                page.change(cx, |o| {
                    if o.grouped {
                        o.vertical_groups = rows == 0;
                        if rows != 0 {
                            o.group_rows = rows;
                        }
                    } else {
                        o.rows = rows;
                    }
                });
            }))
        })));
        let sample = [
            144., 137., 98., 6.9, 34., 92., 12.8, 6.4, 62., 54., 58., 31.,
        ];
        let preview_cell = |i: usize| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(o.label_color()))
                        .child(LABELS[i]),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format_value(i, Some(sample[i]))),
                )
        };
        let preview_rows: Vec<_> = if o.grouped && o.vertical_groups {
            o.layout(GROUPS.len())
                .into_iter()
                .map(|indices| {
                    div()
                        .flex()
                        .gap(px(8.))
                        .children(indices.into_iter().map(|i| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .max_w(px(100.))
                                .when_some(i, |cell, i| cell.child(preview_cell(i)))
                        }))
                })
                .collect()
        } else {
            o.grid(LABELS.len())
                .into_iter()
                .map(|indices| {
                    let preview_row = row().gap_x(px(18.));
                    if o.grouped {
                        preview_row.children(
                            indices
                                .chunk_by(|&a, &b| METRIC_GROUP[a] == METRIC_GROUP[b])
                                .map(|group| {
                                    row()
                                        .gap(px(10.))
                                        .children(group.iter().copied().map(preview_cell))
                                }),
                        )
                    } else {
                        preview_row.children(indices.into_iter().map(preview_cell))
                    }
                })
                .collect()
        };
        let preview = div()
            .flex()
            .flex_col()
            .gap(px(if o.grouped && o.vertical_groups {
                2.
            } else {
                4.
            }))
            .rounded_xl()
            .text_color(rgb(0xffffff))
            .p(px(12.))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(0xe5e5e8))
                    .child("Preview"),
            )
            .children(preview_rows);
        let note = |text: &'static str| {
            div()
                .text_size(px(12.))
                .text_color(rgb(0xb4b4bc))
                .child(text)
        };
        let admin = self.admin;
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
            .when(unavailable, |d| {
                d.child(note(if admin {
                    "Windows could not start frame capture. Try turning the meter off and on."
                } else {
                    "No frame source is available. Try restarting as administrator."
                }))
            })
            .child(header)
            .when(o.games, |d| d.child(included))
            .child(excluded)
            .when(o.games, |d| {
                d.child(note("Set shortcuts to add or exclude the current app while it’s in the foreground."))
            })
            .when_some(self.app_error, |d, error| d.child(note(error)))
            .child(preview)
            .child(Self::colors(
                &self.picker,
                "Label color",
                o.label_color(),
                o.accent.is_none(),
                cx,
            ))
            .child(section("Layout", layouts))
            .child(section(
                "Readings",
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().rounded_xl().bg(rgb(0x28282a)).child(grouping))
                    .when(o.grouped, |d| d.child(groups))
                    .child(readings)
                    .child(note("Drag readings or groups to reorder them. A dash means no reading is available.")),
            ))
            .child(setting_group(
                "Position",
                [
                    Self::slider(0, o.x, true, AQUA, cx),
                    Self::slider(1, o.y, true, AQUA, cx),
                ],
            ))
            .child(tip_callout("menu-info.svg", "Hold Ctrl and left-drag the meter to move it."))
            .when(self.failed, |p| p.child(save_error()))
    }
}
