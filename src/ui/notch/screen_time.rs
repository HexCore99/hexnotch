use crate::ui::button::PressFeedback;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, mpsc::Sender},
    time::{Duration, Instant},
};

use chrono::{Days, Local, NaiveDate};
use gpui::{prelude::*, *};

use super::{Mode, Notch, PAGE_ARROW_WIDTH, Page, render_icon_pixels};
use crate::windows::{
    app_icons::read_file_icon,
    screen_time::{self, Command, History, Usage},
};

#[derive(Clone, Copy, Default, PartialEq)]
enum Period {
    #[default]
    Today,
    Week,
    Day(NaiveDate),
}

#[derive(Default)]
pub(super) struct ScreenTime {
    scroll: UniformListScrollHandle,
    history: History,
    commands: Option<Sender<Command>>,
    enabled: bool,
    watch: Option<Task<()>>,
    period: Period,
    clear_until: Option<Instant>,
    icons: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    error: bool,
}

impl Notch {
    pub(super) fn sync_screen_time(&mut self, cx: &mut Context<Self>) {
        let enabled = self.appearance.read(cx).page_visible(Page::ScreenTime);
        let state = &mut self.screen_time;
        if state.enabled == enabled {
            return;
        }
        state.enabled = enabled;
        if !enabled {
            state.watch = None;
            if let Some(commands) = state.commands.take() {
                let (done, wait) = async_channel::bounded(1);
                let _ = commands.send(Command::Shutdown(done));
                let _ = wait.recv_blocking();
            }
            for image in state.icons.drain().filter_map(|(_, image)| image) {
                cx.drop_image(image, None);
            }
            *state = Default::default();
            return;
        }
        let Ok((commands, updates)) = screen_time::start() else {
            state.error = true;
            return;
        };
        state.commands = Some(commands);
        state.watch = Some(cx.spawn(async move |this, cx| {
            while let Ok(update) = updates.recv().await {
                let Ok(missing) = this.update(cx, |notch, cx| {
                    let state = &mut notch.screen_time;
                    state.error = update.is_err();
                    if let Ok(history) = update {
                        state.history = history;
                    }
                    let today = Local::now().date_naive();
                    let apps = state.history.apps(today - Days::new(6), today);
                    state.icons.retain(|path, image| {
                        if apps.iter().any(|(app, _)| app == path) {
                            return true;
                        }
                        if let Some(image) = image.take() {
                            cx.drop_image(image, None);
                        }
                        false
                    });
                    if notch.mode == Mode::Expanded(Some(Page::ScreenTime)) {
                        cx.notify();
                    }
                    apps.into_iter()
                        .filter(|(app, _)| !state.icons.contains_key(*app))
                        .map(|(app, _)| app.to_owned())
                        .collect::<Vec<_>>()
                }) else {
                    break;
                };
                if missing.is_empty() {
                    continue;
                }
                let images = cx
                    .background_executor()
                    .spawn(async move {
                        missing
                            .into_iter()
                            .map(|path| {
                                let image = read_file_icon(&path)
                                    .and_then(|pixels| render_icon_pixels(&pixels));
                                (path, image)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let _ = this.update(cx, |notch, cx| {
                    notch.screen_time.icons.extend(images);
                    if notch.mode == Mode::Expanded(Some(Page::ScreenTime)) {
                        cx.notify();
                    }
                });
            }
        }));
    }

    pub(super) fn shutdown_screen_time(&mut self) -> Option<async_channel::Receiver<()>> {
        let commands = self.screen_time.commands.take()?;
        let (done, wait) = async_channel::bounded(1);
        commands.send(Command::Shutdown(done)).ok()?;
        Some(wait)
    }

    fn choose_period(&mut self, period: Period, cx: &mut Context<Self>) {
        self.screen_time
            .scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.screen_time.period = period;
        self.screen_time.clear_until = None;
        cx.notify();
    }

    fn clear_screen_time(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.screen_time;
        if state
            .clear_until
            .take()
            .is_some_and(|end| Instant::now() < end)
        {
            state.error = state
                .commands
                .as_ref()
                .is_none_or(|tx| tx.send(Command::Clear).is_err());
            state.period = Period::Today;
        } else {
            let delay = Duration::from_secs(3);
            state.clear_until = Some(Instant::now() + delay);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn screen_time_panel(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let theme = self.palette;
        let muted = theme.muted();

        let state = &self.screen_time;
        let today = Local::now().date_naive();
        let start = today - Days::new(6);
        let period = match state.period {
            Period::Day(day) if day < start || day >= today => Period::Today,
            other => other,
        };
        let (first, last) = match period {
            Period::Today => (today, today),
            Period::Week => (start, today),
            Period::Day(day) => (day, day),
        };
        let days = std::array::from_fn::<_, 7, _>(|i| {
            let date = start + Days::new(i as u64);
            (date, state.history.total(date))
        });
        let max = days.iter().map(|(_, sec)| *sec).max().unwrap_or(0).max(1);
        let apps = state.history.apps(first, last);
        let total = apps.iter().map(|(_, t)| t.active).sum::<u64>();
        let longest = apps.first().map_or(1, |(_, t)| t.active.max(1));
        let subtitle = if period == Period::Week {
            let used = days.iter().filter(|(_, t)| *t > 0).count().max(1);
            format!("{} per active day", duration(total / used as u64))
        } else {
            first.format("%A, %-d %B").to_string()
        };
        let armed = state.clear_until.is_some_and(|end| Instant::now() < end);
        let controls = div()
            .flex()
            .items_center()
            .gap(px(3.))
            .h(px(26.))
            .children([("Today", Period::Today), ("7 days", Period::Week)].map(
                |(label, choice)| {
                    div()
                        .id(label)
                        .flex()
                        .items_center()
                        .h(px(25.))
                        .px(px(9.))
                        .rounded_full()
                        .text_size(px(11.))
                        .cursor_pointer()
                        .text_color(rgb(muted))
                        .when(choice == period, |d| {
                            d.bg(rgba(0x88888844)).text_color(rgb(theme.ink()))
                        })
                        .hover(|d| d.bg(rgba(theme.overlay(0x30))))
                        .child(label)
                        .on_press(cx.listener(move |n, _, _, cx| n.choose_period(choice, cx)))
                },
            ))
            .child(div().flex_1())
            .child(
                div()
                    .id("clear-screen-time")
                    .h(px(26.))
                    .min_w(px(24.))
                    .flex()
                    .justify_center()
                    .items_center()
                    .cursor_pointer()
                    .text_color(rgb(muted))
                    .hover(|d| d.text_color(rgb(theme.warning())))
                    .when(armed, |d| {
                        d.text_size(px(11.))
                            .text_color(rgb(theme.warning()))
                            .child("Clear all?")
                    })
                    .when(!armed, |d| {
                        d.child(svg().path("trash.svg").size(px(15.)).text_color(rgb(muted)))
                    })
                    .on_press(cx.listener(|n, _, _, cx| n.clear_screen_time(cx))),
            );
        let chart_height = (height - 110.).max(40.);
        let chart = div()
            .flex()
            .justify_between()
            .children(days.into_iter().enumerate().map(|(i, (day, secs))| {
                let selected = (first..=last).contains(&day);
                div()
                    .id(("usage-day", i))
                    .w(px(22.))
                    .h(px(chart_height))
                    .flex()
                    .flex_col()
                    .justify_end()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .rounded_md()
                    .hover(|d| d.bg(rgba(theme.overlay(0x18))))
                    .child(
                        div()
                            .rounded(px(4.))
                            .w(px(16.))
                            .h(px(((chart_height - 23.) * secs as f32 / max as f32).max(3.)))
                            .bg(rgb(if selected {
                                theme.accent()
                            } else if secs == 0 {
                                theme.control
                            } else {
                                theme.border
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(if selected { theme.ink() } else { muted }))
                            .child(day.format("%a").to_string()),
                    )
                    .on_press(cx.listener(move |n, _, _, cx| {
                        n.choose_period(
                            if day == today {
                                Period::Today
                            } else {
                                Period::Day(day)
                            },
                            cx,
                        )
                    }))
            }));
        let summary = div()
            .w(px(174.))
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .child(controls)
            .child(
                div()
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::BOLD)
                            .child(duration(total)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(muted))
                            .child(subtitle),
                    ),
            )
            .child(chart);
        let list = if apps.is_empty() {
            div()
                .flex_1()
                .min_w(px(0.))
                .when(state.error, |d| {
                    d.text_size(px(12.)).child("Couldn’t save screen time")
                })
                .when(!state.error, |d| {
                    d.flex()
                        .flex_col()
                        .justify_center()
                        .items_center()
                        .gap(px(5.))
                        .child(div().text_size(px(14.)).child("No screen time yet"))
                        .child(div().text_size(px(11.)).text_color(rgb(muted)).child(
                            if first == today {
                                "Use an app for a few seconds"
                            } else {
                                "No activity recorded"
                            },
                        ))
                })
        } else {
            let notch = cx.entity();
            let rows = apps
                .into_iter()
                .map(|(path, usage)| {
                    (
                        path.to_owned(),
                        usage,
                        state.icons.get(path).cloned().flatten(),
                    )
                })
                .collect::<Vec<_>>();
            let list = uniform_list(
                SharedString::from(format!("usage-{first}-{last}")),
                rows.len(),
                move |range, _, cx| {
                    let images = &notch.read(cx).list_images;
                    rows[range]
                        .iter()
                        .map(|(path, usage, icon)| {
                            app_row(
                                theme,
                                path,
                                *usage,
                                longest,
                                icon.clone().map(|image| images.visible(image)),
                            )
                            .w_full()
                        })
                        .collect()
                },
            );
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .when(state.error, |d| {
                    d.child(div().text_size(px(12.)).child("Couldn’t save screen time"))
                })
                .child(crate::ui::scrollbar::with_scrollbar(
                    theme,
                    "usage-bar",
                    list,
                    &state.scroll,
                ))
        };
        div()
            .w(px(width - 2. * PAGE_ARROW_WIDTH))
            .h(px(height))
            .flex_none()
            .flex()
            .py(px(9.))
            .gap(px(16.))
            .child(summary)
            .child(list)
    }
}

fn app_row(
    theme: crate::ui::palette::Palette,
    path: &Path,
    time: Usage,
    longest: u64,
    icon: Option<Arc<RenderImage>>,
) -> Div {
    let muted = theme.muted();
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let label = match name.as_ref() {
        "explorer" => "File Explorer".to_string(),
        _ => name.chars().next().map_or_else(String::new, |c| {
            c.to_uppercase().to_string() + &name[c.len_utf8()..]
        }),
    };
    let icon = match icon {
        Some(image) => img(image).size(px(19.)).into_any_element(),
        None => div()
            .size(px(19.))
            .rounded_md()
            .bg(rgb(theme.control))
            .text_center()
            .text_size(px(12.))
            .child(label.chars().next().unwrap_or('?').to_string())
            .into_any_element(),
    };
    div()
        .h(px(39.))
        .flex()
        .gap(px(8.))
        .items_center()
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .child(label),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(muted))
                                .child(duration(time.active)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(12.))
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .h(px(3.))
                                .rounded_full()
                                .bg(rgb(theme.control))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(rgb(theme.accent()))
                                        .w(relative(time.active as f32 / longest as f32)),
                                ),
                        )
                        .when(time.background > 0, |d| {
                            d.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(muted))
                                    .child(format!("+{} background", duration(time.background))),
                            )
                        }),
                ),
        )
}

fn duration(seconds: u64) -> String {
    match seconds {
        0 => "0 min".into(),
        1..60 => "<1 min".into(),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{} h {} min", seconds / 3600, seconds / 60 % 60),
    }
}
