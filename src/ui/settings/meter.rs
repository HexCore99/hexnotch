use super::color::{ColorPage, Picker};
use super::text_input::{TextChanged, TextInput};
use super::{
    slider::{Drag, SliderPage},
    *,
};
use crate::windows::meter::{
    GROUPS, LABELS, METRIC_GROUP, METRIC_NAMES, Options, format_value, is_executable, metric_unit,
};
use crate::{
    ui::meter_fonts,
    windows::meter::fonts::{self, FontFamily},
};
use std::path::PathBuf;
use std::time::Instant;
const ROW: f32 = 36.;
const READINGS_HEIGHT: f32 = ROW * LABELS.len() as f32;

pub(super) fn tip_callout(icon: &'static str, text: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(9.))
        .rounded_lg()
        .border_1()
        .border_color(rgb(0x344b65))
        .bg(rgb(0x1f2c3d))
        .px(px(11.))
        .py(px(8.))
        .text_size(px(12.))
        .text_color(rgb(0xe0efff))
        .child(super::settings_icon(icon, 14.).flex_none())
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
    font_filter: Entity<TextInput>,
    font_names: Vec<String>,
    choosing_font: bool,
    importing_font: bool,
    font_error: Option<&'static str>,
    rename: Option<(usize, Point<Pixels>)>,
    label_input: Entity<TextInput>,
    rename_error: Option<&'static str>,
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
        let font_filter = cx.new(|cx| {
            TextInput::new("meter-font-filter", "Search installed fonts…", cx).tab_stop()
        });
        cx.subscribe(&font_filter, |_, _, _: &TextChanged, cx| cx.notify())
            .detach();
        let label_input =
            cx.new(|cx| TextInput::new("meter-label-name", "Label name", cx).tab_stop());
        cx.subscribe(&label_input, |page, _, _: &TextChanged, cx| {
            page.rename_error = None;
            cx.notify();
        })
        .detach();
        let imported = settings.read(cx).meter_font_file.is_some();
        let family = settings.read(cx).meter.font_family;
        let font_error = (imported && meter_fonts::path_for(family, cx).is_none()).then_some(
            "The imported font couldn’t be loaded. Choose another font or import it again.",
        );
        Self {
            rename: None,
            label_input,
            rename_error: None,
            font_filter,
            font_names: Vec::new(),
            choosing_font: false,
            importing_font: false,
            font_error,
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
    fn begin_rename(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self.settings.read(cx).meter.label(index).to_owned();
        self.rename = Some((index, position));
        self.rename_error = None;
        self.motion = None;
        self.label_input.update(cx, |input, cx| {
            input.set_value(&label, cx);
            input.select_all(cx);
            input.focus_field(window, cx);
        });
        cx.notify();
    }
    fn close_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename = None;
        self.rename_error = None;
        window.blur(cx);
        cx.notify();
    }
    fn save_label(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((index, _)) = self.rename else {
            return;
        };
        let text = if reset {
            String::new()
        } else {
            self.label_input.read(cx).value().to_owned()
        };
        let mut options = self.settings.read(cx).meter;
        if let Err(error) = options.set_label(index, &text) {
            self.rename_error = Some(error);
            cx.notify();
            return;
        }
        // Save before closing so failed persistence can be retried in the editor.
        let saved = self.settings.update(cx, |settings, cx| {
            let mut next = settings.clone();
            next.meter = options;
            next.save()?;
            *settings = next;
            cx.notify();
            Ok::<_, std::io::Error>(())
        });
        if saved.is_err() {
            self.rename_error = Some("Couldn’t save the label. Try again.");
            cx.notify();
            return;
        }
        self.failed = false;
        self.close_rename(window, cx);
    }
    fn rename_popup(&self, index: usize, cx: &Context<Self>) -> Stateful<Div> {
        div().id("meter-rename-popup").w(px(310.)).p(px(12.)).flex().flex_col().gap(px(10.))
            .rounded_lg().bg(rgb(0x323234)).border_1().border_color(rgb(0x48484c)).shadow_lg().occlude()
            .text_size(px(13.)).font_family("Segoe UI").text_color(rgb(0xf4f4f5))
            .on_mouse_down_out(cx.listener(|page, _, window, cx| page.close_rename(window, cx)))
            .capture_key_down(cx.listener(|page, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => { cx.stop_propagation(); page.save_label(false, window, cx); }
                    "escape" => { cx.stop_propagation(); page.close_rename(window, cx); }
                    _ => {},
                }
            }))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Rename {} label", METRIC_NAMES[index])))
            .child(self.label_input.clone())
            .child(div().text_size(px(11.)).text_color(rgb(MUTED_TEXT))
                .child(format!("Unit: {} (fixed). Up to 24 characters. Leave blank to use the default label.", metric_unit(index))))
            .when_some(self.rename_error, |popup, error| popup.child(div().text_size(px(12.)).text_color(rgb(0xffa59c)).child(error)))
            .child(div().flex().flex_wrap().justify_between().gap(px(6.))
                .child(action("Reset label", true).on_press(cx.listener(|page, _, window, cx| page.save_label(true, window, cx))))
                .child(div().flex().gap(px(6.))
                    .child(action("Cancel", true).on_press(cx.listener(|page, _, window, cx| page.close_rename(window, cx))))
                    .child(action("Save", true).on_press(cx.listener(|page, _, window, cx| page.save_label(false, window, cx))))))
    }
    fn refresh_fonts(&mut self, cx: &App) {
        self.font_names = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .filter(|name| meter_fonts::native_family(name, cx).is_some())
            .collect();
        self.font_names.sort_by_key(|name| name.to_lowercase());
        self.font_names.dedup();
    }
    fn select_font(&mut self, family: FontFamily, cx: &mut Context<Self>) {
        let path = meter_fonts::path_for(family, cx);
        self.failed = update_settings(
            &self.settings,
            |s| {
                s.meter.font_family = family;
                s.meter.font_revision = s.meter.font_revision.wrapping_add(1);
                s.meter_font_file = path;
            },
            cx,
        )
        .is_err();
        self.choosing_font = false;
        self.font_error = None;
        cx.notify();
    }
    fn import_font(&mut self, cx: &mut Context<Self>) {
        if self.importing_font {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a TTF or OTF font".into()),
        });
        self.importing_font = true;
        self.font_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    let path = paths[0].clone();
                    Some(
                        cx.background_executor()
                            .spawn(async move { fonts::import(&path) })
                            .await,
                    )
                }
                Ok(Ok(None)) => None,
                _ => Some(Err("Couldn’t open the font picker.")),
            };
            let _ = this.update(cx, |page, cx| {
                page.importing_font = false;
                match result {
                    Some(Ok(font)) => match meter_fonts::register(font, cx) {
                        Ok(family) => {
                            page.refresh_fonts(cx);
                            page.select_font(family, cx);
                        }
                        Err(error) => page.font_error = Some(error),
                    },
                    Some(Err(error)) => page.font_error = Some(error),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn typography(&self, o: Options, cx: &Context<Self>) -> Div {
        let name = meter_fonts::preview_family(o.font_family, cx);
        let query = self.font_filter.read(cx).value().to_lowercase();
        setting_group("Typography", [
            setting_row(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                .child("Font").child(div().text_size(px(11.)).text_color(rgb(MUTED_TEXT)).truncate().child(name)),
                action("Choose…", !self.importing_font).on_press_if(!self.importing_font,
                    cx.listener(|page, _, _, cx| {
                        page.choosing_font = !page.choosing_font;
                        if page.choosing_font { page.refresh_fonts(cx); page.font_filter.update(cx, TextInput::clear); }
                        cx.notify();
                    }))),
            Self::slider(2, o.text_size(), true, ACCENT, cx),
            Self::slider(3, o.text_weight(), true, ACCENT, cx),
        ])
        .when(self.choosing_font, |group| group.child(div().rounded_lg().bg(rgb(0x242426)).p(px(10.)).flex().flex_col().gap(px(8.))
            .child(self.font_filter.clone())
            .child(div().id("meter-font-list").max_h(px(180.)).overflow_y_scroll()
                .children(self.font_names.iter().enumerate().filter(|(_, name)| name.to_lowercase().contains(&query)).map(|(index, name)| {
                    let family = meter_fonts::native_family(name, cx).unwrap();
                    div().id(("meter-font", index)).px(px(8.)).py(px(6.)).rounded_md().cursor_pointer()
                        .hover(|style| style.bg(rgb(0x37373c))).child(name.clone())
                        .on_press(cx.listener(move |page, _, _, cx| page.select_font(family, cx)))
                })))))
        .child(div().flex().flex_wrap().gap(px(8.)).child(action(if self.importing_font { "Importing…" } else { "Import font…" }, !self.importing_font)
            .on_press_if(!self.importing_font, cx.listener(|page, _, _, cx| page.import_font(cx))))
            .child(action("Reset typography", !self.importing_font).on_press_if(!self.importing_font, cx.listener(|page, _, _, cx| {
                page.failed = update_settings(&page.settings, |s| { s.meter.font_family = Default::default(); s.meter.font_size = 16; s.meter.font_weight = 600; s.meter.font_revision = s.meter.font_revision.wrapping_add(1); s.meter_font_file = None; }, cx).is_err();
                page.font_error = None; cx.notify();
            }))))
        .child(div().text_size(px(11.)).text_color(rgb(MUTED_TEXT)).child("Size scales labels and values together. Weight: 100 Thin · 400 Regular · 600 Semibold · 900 Black. Imported TTF/OTF files stay private to HexNotch."))
        .when_some(self.font_error, |group, error| group.child(div().text_size(px(12.)).text_color(rgb(0xffa59c)).child(error)))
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
    fn notch_preview(
        &self,
        o: Options,
        sample: [f64; LABELS.len()],
        window: &Window,
        cx: &App,
    ) -> Div {
        use crate::notch_geometry::Edge;
        use crate::ui::{
            meter_strip::MeterStrip,
            notch::{round_notch, shoulders},
            palette::Palette,
        };
        let settings = self.settings.read(cx);
        let theme = Palette::from(settings.background);
        let layout = settings.layout;
        let edge = settings.notch_edge;
        let strip = MeterStrip::new(
            o,
            &sample.map(Some),
            layout,
            edge,
            if edge.vertical() {
                READINGS_HEIGHT - 64.
            } else {
                f32::from(window.viewport_size().width) - 296.
            },
        );
        let radius = px((layout.closed_corners as f32).min(edge.axes(strip.size).1 / 2.));
        let body = round_notch(
            strip.render(theme).relative().bg(rgba(theme.fill())),
            radius,
            edge,
            layout.floating,
        )
        .when(!layout.floating, |d| {
            d.child(shoulders(12., theme, edge).top_0().left_0())
        });
        div()
            .h(px(if edge.vertical() {
                READINGS_HEIGHT - 24.
            } else if layout.floating {
                114.
            } else {
                94.
            }))
            .flex()
            .when(!edge.vertical(), |d| d.flex_col())
            .items_center()
            .when(layout.floating, |d| d.justify_center())
            .when(
                !layout.floating && matches!(edge, Edge::Bottom | Edge::Right),
                |d| d.justify_end(),
            )
            .child(body)
    }

    fn overlay_preview(
        o: Options,
        sample: [f64; LABELS.len()],
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let row = || div().flex().flex_wrap().items_center().gap(px(6.));
        let preview_family: SharedString = meter_fonts::preview_family(o.font_family, cx).into();
        let font_scale = o.text_size() as f32 / 16.;
        let label_width = o
            .selected()
            .map(|i| o.label(i).chars().count())
            .max()
            .unwrap_or(1) as f32
            * o.text_size() as f32
            * 0.75
            * 0.7;
        let value_width = o
            .selected()
            .map(|i| format_value(i, Some(sample[i])).chars().count())
            .max()
            .unwrap_or(1) as f32
            * o.text_size() as f32
            * 0.7;
        let preview_cell_width = (label_width + value_width + 14.).max(134. * font_scale);
        let preview_columns = ((f32::from(window.viewport_size().width) - 276.).max(180.)
            / preview_cell_width)
            .floor()
            .max(1.) as usize;
        let preview_cell = |i: usize| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .font_family(preview_family.clone())
                .font_weight(FontWeight(o.text_weight() as f32))
                .text_size(px(o.text_size() as f32))
                .line_height(px(o.text_size() as f32 * 1.3))
                .child(
                    div()
                        .id(("meter-preview-label", i))
                        .text_size(px(o.text_size() as f32 * 0.75))
                        .text_color(rgba(o.label_rgba()))
                        .child(o.label(i).to_owned())
                        .cursor_pointer()
                        .tooltip(tip("Right-click to rename this label. Units stay fixed."))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |page, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                page.begin_rename(i, event.position, window, cx);
                            }),
                        ),
                )
                .child(div().child(format_value(i, Some(sample[i]))))
        };
        let preview_rows: Vec<_> = if o.grouped && o.vertical_groups {
            o.layout(preview_columns)
                .into_iter()
                .map(|indices| {
                    div()
                        .flex()
                        .gap(px(8.))
                        .children(indices.into_iter().map(|i| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .max_w(px(preview_cell_width))
                                .when_some(i, |cell, i| cell.child(preview_cell(i)))
                        }))
                })
                .collect()
        } else {
            o.grid(preview_columns)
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
        let preview_overflows =
            preview_rows.len() as f32 * (o.text_size() as f32 * 1.3 + 4.) + 40. > 180.;
        div()
            .id("meter-text-preview")
            .h(px(180.))
            .overflow_y_scroll()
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
                    .child(if preview_overflows {
                        "Preview · Scroll to see all readings"
                    } else {
                        "Preview"
                    }),
            )
            .children(preview_rows.into_iter().map(|row| row.flex_none()))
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
    const ROWS: &'static [(&'static str, u32, u32)] = &[
        ("Horizontal", 0, 100),
        ("Vertical", 0, 100),
        ("Font size", 10, 32),
        ("Font weight", 100, 900),
    ];
    fn unit(row: usize) -> &'static str {
        match row {
            2 => "px",
            3 => "",
            _ => "%",
        }
    }
    fn clamp_value(row: usize, value: u32) -> u32 {
        if row == 3 {
            ((value.clamp(100, 900) + 50) / 100 * 100).clamp(100, 900)
        } else {
            value
        }
    }
    fn drag(&mut self) -> &mut Option<Drag> {
        &mut self.drag
    }
    fn preview(&mut self, row: usize, v: u32, cx: &mut Context<Self>) {
        self.settings.update(cx, |s, _| {
            if row < 2 {
                s.meter.set_position_axis(row, v);
            } else if row == 2 {
                s.meter.font_size = v;
            } else {
                s.meter.font_weight = v;
            }
        });
        let _ = self.notch.update(cx, |n, cx| n.preview_meter(cx));
    }
    fn commit(&mut self, row: usize, v: u32, cx: &mut Context<Self>) {
        self.change(cx, |o| {
            if row < 2 {
                o.set_position_axis(row, v);
            } else if row == 2 {
                o.font_size = v;
            } else {
                o.font_weight = v;
            }
        })
    }
}
impl ColorPage for MeterPage {
    fn picker(&mut self) -> &mut Picker {
        &mut self.picker
    }
    fn commit_color(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        self.change(cx, |o| {
            o.accent = color;
            if color.is_none() {
                o.label_opacity = 100;
            }
        })
    }
    fn color_opacity(&self, cx: &App) -> u32 {
        self.settings.read(cx).meter.label_opacity.min(100)
    }
    fn preview_opacity(&mut self, opacity: u32, cx: &mut Context<Self>) {
        self.settings
            .update(cx, |s, _| s.meter.label_opacity = opacity.min(100));
        let _ = self.notch.update(cx, |n, cx| n.preview_meter(cx));
        cx.notify();
    }
    fn commit_opacity(&mut self, opacity: u32, cx: &mut Context<Self>) {
        self.change(cx, |o| o.label_opacity = opacity.min(100));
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
        let group = |items: Div| items.p(px(10.)).rounded_xl().bg(rgb(super::SURFACE));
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
                    .bg(rgb(if lifted { 0x414a56 } else { super::SURFACE }))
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
                                    .child(if o.custom_labels[i].as_str().is_empty() {
                                        metrics[i].to_owned()
                                    } else {
                                        format!("{} · {}", o.label(i), metrics[i])
                                    }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |page, event: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    page.begin_rename(i, event.position, window, cx);
                                }),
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
            .h(px(READINGS_HEIGHT))
            .overflow_hidden()
            .rounded_xl()
            .bg(rgb(super::SURFACE))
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
                    .bg(rgb(if lifted.is_some() {
                        0x414a56
                    } else {
                        super::SURFACE
                    }))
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
        let preview = if o.on_notch {
            self.notch_preview(o, sample, window, cx).into_any_element()
        } else {
            Self::overlay_preview(o, sample, window, cx).into_any_element()
        };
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
            .bg(rgb(super::SURFACE))
            .child(setting_row("Show FPS meter", toggle))
            .child(
                setting_row(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child("Show on notch")
                        .child(note("Replace the clock or minimal strip while tracking.")),
                    setting_switch("meter-on-notch", o.on_notch).on_press(cx.listener(
                        |page, _, _, cx| {
                            page.change(cx, |o| {
                                o.on_notch = !o.on_notch;
                                if o.on_notch {
                                    o.enabled = true;
                                }
                            })
                        },
                    )),
                )
                .py(px(6.)),
            )
            .child(setting_row("Track", targets));
        let section = |name, items| {
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(section_title(name))
                .child(items)
        };
        let edge = self.settings.read(cx).notch_edge;
        let side_preview = o.on_notch && edge.vertical();
        let preview_at_top = edge != crate::notch_geometry::Edge::Bottom;
        let preview = div()
            .rounded_xl()
            .overflow_hidden()
            .when(!o.on_notch, |d| d.p(px(8.)))
            .bg(linear_gradient(
                125.,
                linear_color_stop(rgb(0x41496a), 0.),
                linear_color_stop(rgb(0x254753), 1.),
            ))
            .relative()
            .child(preview)
            .when(o.on_notch, |d| {
                d.child(
                    div()
                        .absolute()
                        .when(!edge.vertical(), |d| d.left(px(12.)))
                        .when(edge.vertical(), |d| {
                            d.left(px(12.)).right(px(12.)).text_center()
                        })
                        .when(preview_at_top, |d| d.bottom(px(8.)))
                        .when(!preview_at_top, |d| d.top(px(8.)))
                        .text_color(rgb(0xe5e5e8))
                        .text_size(px(11.))
                        .child(if o.games && !side_preview {
                            "Notch preview · Choose Any foreground app to see it outside games."
                        } else {
                            "Notch preview"
                        }),
                )
            });
        // Keep the preview beside the switches so the list stays in place
        // as readings are added or removed.
        let (preview, readings) = if side_preview {
            let preview = preview.w(px(128.)).h(px(READINGS_HEIGHT)).flex_none();
            let readings = readings.flex_1().min_w_0();
            let row = div().flex().gap(px(10.));
            let row = if edge == crate::notch_geometry::Edge::Left {
                row.child(preview).child(readings)
            } else {
                row.child(readings).child(preview)
            };
            (None, row)
        } else {
            (Some(preview), readings)
        };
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
            .children(preview)
            .when(side_preview && o.games, |d| d.child(note("Choose Any foreground app to see the meter outside games.")))
            .when(!o.on_notch, |d| d.child(Self::colors(
                &self.picker,
                "Label color",
                o.label_color(),
                o.label_opacity,
                o.accent.is_none(),
                cx,
            ))
            .child(self.typography(o, cx))
            .child(section("Layout", layouts)))
            .child(section(
                "Readings",
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when(o.on_notch, |d| d.child(note(if edge.vertical() {
                        "Drag readings or groups to set their order from top to bottom."
                    } else {
                        "Drag readings or groups to set their order from left to right."
                    })))
                    .child(div().rounded_xl().bg(rgb(super::SURFACE)).child(grouping))
                    .when(o.grouped, |d| d.child(groups))
                    .child(readings)
                    .child(note(if o.on_notch {
                        "Right-click a reading to rename it. A dash means no reading is available."
                    } else {
                        "Drag readings or groups to reorder them. A dash means no reading is available. Right-click a label here or in the preview to rename it. Units stay fixed."
                    })),
            ))
            .when(!o.on_notch, |d| d.child(setting_group(
                "Position",
                [
                    Self::slider(0, o.x, true, ACCENT, cx),
                    Self::slider(1, o.y, true, ACCENT, cx),
                ],
            ))
            .child(tip_callout("menu-info.svg", "Hold Ctrl and left-drag the meter to move it.")))
            .when(o.games, |d| d.child(included))
            .child(excluded)
            .when(o.games, |d| {
                d.child(note("Set shortcuts to add or exclude the current app while it’s in the foreground."))
            })
            .when_some(self.app_error, |d, error| d.child(note(error)))
            .when(self.failed, |p| p.child(save_error()))
            .when_some(self.rename, |page, (index, position)| page.child(deferred(
                anchored().position(position).snap_to_window_with_margin(px(8.)).child(self.rename_popup(index, cx))
            ).with_priority(2)))
    }
}
