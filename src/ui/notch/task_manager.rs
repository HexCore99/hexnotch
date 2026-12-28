use super::{Mode, Notch, PAGE_ARROW_WIDTH, Page, render_icon_pixels};
use crate::ui::button::PressFeedback;
use crate::windows::task_manager::{self, AppRow, Sampler, SortBy, SystemSample};
use gpui::{prelude::*, *};
use std::{collections::HashMap, sync::Arc};

const COLORS: [u32; 5] = [0x42e4e2, 0xb391ff, 0x55e590, 0xffb740, 0x53abff];
const POINTS: usize = 60;
const ROW_HEIGHT: f32 = 23.;

#[derive(Default)]
pub(super) struct TaskManager {
    live: Option<(Sampler, Task<()>)>,
    scroll: UniformListScrollHandle,
    sample: SystemSample,
    history: [Vec<f32>; 5],
    sort: SortBy,
    icons: HashMap<String, Option<Arc<RenderImage>>>,
    confirm: Option<AppRow>,
    message: Option<&'static str>,
}

impl TaskManager {
    fn update(&mut self, sample: SystemSample) {
        if sample.reading != self.sample.reading {
            let ram = 100. * sample.mem_used as f32 / sample.mem_total.max(1) as f32;
            let values = [
                sample.cpu,
                ram,
                sample.gpu.unwrap_or_default(),
                sample.disk_bps as f32,
                sample.net_bps as f32,
            ];
            for (history, value) in self.history.iter_mut().zip(values) {
                if history.len() == POINTS {
                    history.remove(0);
                }
                history.push(value);
            }
        }
        self.sample = sample;
    }
}

impl Notch {
    pub(super) fn sync_task_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible =
            self.mode == Mode::Expanded(Some(Page::TaskManager)) && self.calendar.is_none();
        let state = &mut self.task_manager;
        if !self.appearance.read(cx).page_visible(Page::TaskManager) {
            if state.live.is_some() || !state.history[0].is_empty() || !state.icons.is_empty() {
                for image in state.icons.drain().filter_map(|(_, image)| image) {
                    cx.drop_image(image, Some(window));
                }
                *state = Default::default();
            }
            return;
        }
        if visible == state.live.is_some() {
            return;
        }
        if !visible {
            state.live = None;
            for image in state.icons.drain().filter_map(|(_, image)| image) {
                cx.drop_image(image, Some(window));
            }
            state.sample.apps = Vec::new();
            state.confirm = None;
            state.message = None;
            return;
        }
        // Each sampler restarts its sequence at 1. Keep the last display and graph
        // while it primes the counters, even if the last visit had just one reading.
        state.sample.reading = 0;
        let (tx, rx) = async_channel::unbounded();
        let sampler = Sampler::start(tx, state.sort);
        let watch = cx.spawn(async move |this, cx| {
            while let Ok(sample) = rx.recv().await {
                let Ok(request) = this.update(cx, |notch, cx| {
                    let state = &mut notch.task_manager;
                    state.update(sample);
                    cx.notify();
                    // Keep icon decoding bounded even with hundreds of process rows.
                    let start = ((-f32::from(state.scroll.0.borrow().base_handle.offset().y)
                        / ROW_HEIGHT) as usize)
                        .saturating_sub(4);
                    let visible = state.sample.apps.iter().skip(start).take(32);
                    let paths = visible
                        .clone()
                        .filter_map(|row| row.exe_path.as_ref())
                        .filter(|path| !state.icons.contains_key(*path))
                        .cloned()
                        .collect::<std::collections::HashSet<_>>();
                    if state.icons.len() > 64 {
                        state.icons.retain(|path, icon| {
                            if visible.clone().any(|r| r.exe_path.as_ref() == Some(path)) {
                                return true;
                            }
                            if let Some(image) = icon.take() {
                                cx.drop_image(image, None);
                            }
                            false
                        });
                    }
                    if paths.is_empty() {
                        return None;
                    }
                    state.live.as_ref().map(|(sampler, _)| sampler.icons(paths))
                }) else {
                    break;
                };
                let Some(request) = request else {
                    continue;
                };
                let Ok(pixels) = request.recv().await else {
                    break;
                };
                let icons = cx
                    .background_executor()
                    .spawn(async move {
                        pixels
                            .into_iter()
                            .map(|(path, icon)| {
                                let image = icon.as_ref().and_then(render_icon_pixels);
                                (path, image)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let _ = this.update(cx, |notch, cx| {
                    notch.task_manager.icons.extend(icons);
                    cx.notify();
                });
            }
            let _ = this.update(cx, |notch, cx| {
                notch.task_manager.message = Some("Monitor unavailable");
                cx.notify();
            });
        });
        state.live = Some((sampler, watch));
    }

    pub(super) fn task_manager_panel(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let theme = self.palette;
        let muted = theme.muted();

        let state = &self.task_manager;
        let s = &state.sample;
        let ready = s.reading > 0;
        let gpu = match (s.gpu, s.gpu_temp_c) {
            (Some(percent), Some(temp)) => format!("{percent:.0}% {temp}°"),
            (Some(percent), _) => format!("{percent:.0}%"),
            _ => "—".into(),
        };
        let values = [
            format!("{:.0}%", s.cpu),
            format!(
                "{:.0}%",
                100. * s.mem_used as f64 / s.mem_total.max(1) as f64
            ),
            gpu,
            rate(s.disk_bps),
            rate(s.net_bps),
        ];
        let cards = div().flex().gap(px(5.)).h(px(60.)).children(
            ["CPU", "RAM", "GPU", "DISK", "NET"]
                .into_iter()
                .enumerate()
                .map(|(i, label)| {
                    let value = if ready {
                        values[i].clone()
                    } else {
                        "—".into()
                    };
                    let history = state.history[i].clone();
                    let color = COLORS[i];
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .rounded(px(9.))
                        .bg(rgba(theme.overlay(0x14)))
                        .flex()
                        .flex_col()
                        .p(px(5.))
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_size(px(9.)).text_color(rgb(muted)).child(label))
                                .child(
                                    div()
                                        .text_size(px(if value.len() > 7 { 9. } else { 10. }))
                                        .whitespace_nowrap()
                                        .child(value),
                                ),
                        )
                        .child(graph(history, color, if i < 3 { 100. } else { 65536. }))
                }),
        );
        let header = div()
            .h(px(26.))
            .flex()
            .gap(px(4.))
            .items_center()
            .text_size(px(11.))
            .child(
                div()
                    .flex_1()
                    .text_color(rgb(muted))
                    .child(state.message.unwrap_or("Processes")),
            )
            .children(
                [("CPU", SortBy::Cpu), ("Memory", SortBy::Memory)].map(|(label, sort)| {
                    div()
                        .id(label)
                        .px(px(8.))
                        .rounded_full()
                        .cursor_pointer()
                        .text_color(rgb(muted))
                        .when(state.sort == sort, |d| {
                            d.bg(rgb(theme.selected)).text_color(rgb(theme.ink()))
                        })
                        .hover(|d| d.bg(rgba(theme.overlay(0x24))))
                        .child(label)
                        .on_press(cx.listener(move |n, _, _, cx| {
                            let state = &mut n.task_manager;
                            state
                                .scroll
                                .0
                                .borrow()
                                .base_handle
                                .set_offset(point(px(0.), px(0.)));
                            state.sort = sort;
                            state.message = None;
                            if let Some((sampler, _)) = &state.live {
                                sampler.set_sort(sort);
                            }
                            cx.notify();
                        }))
                }),
            )
            .child(
                div()
                    .id("windows-task-manager")
                    .cursor_pointer()
                    .w(px(22.))
                    .h(px(22.))
                    .flex()
                    .justify_center()
                    .items_center()
                    .rounded_md()
                    .hover(|d| d.bg(rgba(theme.overlay(0x24))))
                    .child(theme.icon("open-external.svg", 13.))
                    .on_press(cx.listener(|n, _, window, cx| {
                        n.task_manager.message =
                            task_manager::open_task_manager(window).err().map(|error| {
                                crate::diagnostic_error!("Could not open Task Manager: {error}");
                                use ::windows::Win32::Foundation::{
                                    ERROR_ACCESS_DENIED, ERROR_ACCESS_DISABLED_BY_POLICY,
                                    ERROR_CANCELLED,
                                };
                                if error.code() == ERROR_CANCELLED.to_hresult() {
                                    "Launch canceled"
                                } else if error.code() == ERROR_ACCESS_DENIED.to_hresult()
                                    || error.code() == ERROR_ACCESS_DISABLED_BY_POLICY.to_hresult()
                                {
                                    "Task Manager blocked by Windows"
                                } else {
                                    "Couldn’t open Task Manager"
                                }
                            });
                        cx.notify();
                    })),
            );
        let notch = cx.entity();
        let body = uniform_list("process-rows", s.apps.len(), move |range, window, cx| {
            let state = &notch.read(cx).task_manager;
            state.sample.apps[range]
                .iter()
                .map(|row| {
                    let icon = row
                        .exe_path
                        .as_ref()
                        .and_then(|p| state.icons.get(p))
                        .cloned()
                        .flatten();
                    let selected = row.clone();
                    div()
                        .flex()
                        .items_center()
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .flex_none()
                        .gap(px(6.))
                        .text_size(px(11.))
                        .child(
                            div()
                                .size(px(16.))
                                .when_some(icon.clone(), |d, image| d.child(img(image).size_full()))
                                .when(icon.is_none(), |d| {
                                    d.child(theme.icon("display-fill.svg", 16.))
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .child(row.display.clone()),
                        )
                        .child(
                            div()
                                .w(px(47.))
                                .text_right()
                                .child(format!("{:.1}%", row.cpu)),
                        )
                        .child(
                            div()
                                .w(px(75.))
                                .text_right()
                                .text_color(rgb(muted))
                                .child(format!("{:.1} MB", row.mem as f64 / 1048576.)),
                        )
                        .child(
                            div()
                                .w(px(34.))
                                .text_center()
                                .text_color(rgb(muted))
                                .when(row.admin, |d| d.text_size(px(10.)).child("admin"))
                                .when(!row.protected && !row.admin, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "close-{}",
                                                row.procs[0].pid
                                            )))
                                            .rounded_md()
                                            .bg(rgba(theme.overlay(0x14)))
                                            .text_color(rgb(crate::icons::red(theme.light())))
                                            .cursor_pointer()
                                            .hover(|d| {
                                                d.bg(rgb(0x853e49)).text_color(rgb(0xffffff))
                                            })
                                            .child("×")
                                            .on_press(window.listener_for(
                                                &notch,
                                                move |n, _, _, cx| {
                                                    n.task_manager.confirm = Some(selected.clone());
                                                    n.task_manager.message = None;
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                }),
                        )
                })
                .collect()
        });
        let panel = div()
            .flex_none()
            .w(px(width - 2. * PAGE_ARROW_WIDTH))
            .h(px(height))
            .py(px(8.))
            .flex()
            .flex_col()
            .child(cards);
        if let Some(row) = &state.confirm {
            return panel.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(9.))
                    .text_size(px(13.))
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .child(format!("Close all windows of {}?", row.display)),
                    )
                    .child(div().flex().gap(px(10.)).children(
                        [("Cancel", false), ("Close app", true)].map(|(label, ok)| {
                            div()
                                .id(label)
                                .cursor_pointer()
                                .rounded_md()
                                .px(px(12.))
                                .py(px(4.))
                                .bg(rgb(theme.control))
                                .when(ok, |d| d.text_color(rgb(theme.warning())))
                                .hover(|d| d.bg(rgb(theme.hover)))
                                .child(label)
                                .on_press(cx.listener(move |n, _, _, cx| {
                                    if let Some(row) = n.task_manager.confirm.take()
                                        && ok
                                    {
                                        n.task_manager.message =
                                            Some(if task_manager::polite_close(&row) > 0 {
                                                "Close requested"
                                            } else {
                                                "No window to close"
                                            });
                                    }
                                    cx.notify();
                                }))
                        }),
                    )),
            );
        }
        let panel = panel.child(header);
        if !ready {
            return panel.child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .text_color(rgb(muted))
                    .text_size(px(12.))
                    .child("Reading system activity…"),
            );
        }
        panel.child(crate::ui::scrollbar::with_scrollbar(
            theme,
            "process-bar",
            body,
            &state.scroll,
        ))
    }
}

fn rate(bytes: u64) -> String {
    let kib = bytes as f64 / 1024.;
    if kib >= 1048576. {
        format!("{:.1} GB/s", kib / 1048576.)
    } else if kib >= 102400. {
        format!("{:.0} MB/s", kib / 1024.)
    } else if kib >= 1024. {
        format!("{:.1} MB/s", kib / 1024.)
    } else {
        format!("{kib:.0} KB/s")
    }
}

fn graph(values: Vec<f32>, color: u32, floor: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if values.len() < 2 {
                return;
            }
            let peak = values.iter().copied().fold(floor, f32::max);
            let mut line = PathBuilder::stroke(px(1.5));
            let mut area = PathBuilder::fill();
            let start = bounds.origin + point(px(1.), bounds.size.height - px(2.));
            area.move_to(start);
            let mut end = start;
            for (i, v) in values.iter().enumerate() {
                end = start
                    + point(
                        (bounds.size.width - px(3.)) * (i as f32 / (values.len() - 1) as f32),
                        -(bounds.size.height - px(5.)) * (*v / peak),
                    );
                if i == 0 {
                    line.move_to(end)
                } else {
                    line.line_to(end)
                }
                area.line_to(end);
            }
            area.line_to(point(end.x, start.y));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, rgba((color << 8) | 0x24));
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, rgb(color));
            }
            window.paint_quad(
                fill(
                    Bounds::new(end - point(px(2.), px(2.)), size(px(4.), px(4.))),
                    rgb(color),
                )
                .corner_radii(px(2.)),
            );
        },
    )
    .w_full()
    .flex_1()
}

#[cfg(test)]
mod tests {
    use super::{SystemSample, TaskManager};
    #[test]
    fn resorting_does_not_advance_history() {
        let mut state = TaskManager::default();
        let sample = SystemSample {
            reading: 1,
            cpu: 12.,
            ..Default::default()
        };
        state.update(sample.clone());
        state.update(SystemSample {
            reading: 2,
            cpu: 36.,
            ..sample
        });
        state.update(state.sample.clone());
        assert_eq!(&state.history[0], &[12., 36.]);
    }
}
