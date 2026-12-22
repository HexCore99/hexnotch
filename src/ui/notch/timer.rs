use std::{
    f32::consts::TAU,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};

use super::{Mode, Notch, PAGE_ARROW_WIDTH, Page, pomodoro::PROMPT_HEIGHT};
use crate::{
    appearance::AlertSound,
    ui::{
        button::PressFeedback,
        palette::Palette,
        scrollbar::{GUTTER, with_scroll_handle},
        settings::{
            text_input::{TextChanged, TextInput},
            update_settings,
        },
    },
    windows::{
        audio::{TimerAlarm, play_alert_sound},
        media::SessionManager,
    },
};

const ALARM_PAUSE: Duration = Duration::from_secs(8);
pub(super) const ALERT_WIDTH: f32 = 280.;
pub(super) const ALERT_HEIGHT: f32 = 48.;
const PRESETS: [u64; 4] = [5, 10, 25, 30];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ready,
    Running(Instant),
    Paused(Duration),
    Finished,
}

impl State {
    fn remaining(self, now: Instant, duration: Duration) -> Duration {
        match self {
            Self::Ready => duration,
            Self::Running(deadline) => deadline.saturating_duration_since(now),
            Self::Paused(remaining) => remaining,
            Self::Finished => Duration::ZERO,
        }
    }
}

pub(super) struct Countdown {
    input: Entity<TextInput>,
    duration: Duration,
    selected_minutes: u64,
    preset_scroll: ScrollHandle,
    save_failed: bool,
    state: State,
    tick: Option<Task<()>>,
    alarm: Option<Task<()>>,
}

impl Countdown {
    pub(super) fn new(cx: &mut Context<Notch>) -> Self {
        let owner = cx.weak_entity();
        let input = cx.new(|cx| {
            TextInput::new("timer-minutes", "Minutes", cx)
                .vertical_padding(6.)
                .in_notch(owner)
        });
        cx.subscribe(&input, |this, _, _: &TextChanged, cx| {
            if this.timer.state == State::Finished {
                this.reset_timer(cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            input,
            duration: Duration::from_secs(PRESETS[0] * 60),
            selected_minutes: PRESETS[0],
            preset_scroll: ScrollHandle::new(),
            save_failed: false,
            state: State::Ready,
            tick: None,
            alarm: None,
        }
    }

    fn requested_duration(&self, cx: &App) -> Option<Duration> {
        let value = self.input.read(cx).value().trim();
        let minutes = if value.is_empty() {
            self.selected_minutes
        } else {
            parse_minutes(value)?
        };
        Some(Duration::from_secs(minutes * 60))
    }

    fn select(&mut self, minutes: u64, cx: &mut Context<Notch>) {
        self.stop_alarm();
        self.selected_minutes = minutes;
        self.state = State::Ready;
        self.input.update(cx, |input, cx| input.clear(cx));
        cx.notify();
    }

    pub(super) fn running(&self) -> bool {
        matches!(self.state, State::Running(_))
    }

    pub(super) fn awaiting_dismissal(&self) -> bool {
        self.state == State::Finished
    }

    fn stop_alarm(&mut self) {
        self.alarm = None;
    }
}

impl Notch {
    fn toggle_timer(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        match self.timer.state {
            State::Running(deadline) => {
                self.timer.tick = None;
                if deadline <= now {
                    self.finish_timer(cx);
                } else {
                    self.timer.state = State::Paused(deadline - now);
                }
            }
            State::Paused(remaining) => self.start_timer(now + remaining, cx),
            State::Ready | State::Finished => {
                let Some(duration) = self.timer.requested_duration(cx) else {
                    return;
                };
                self.timer.duration = duration;
                self.start_timer(now + duration, cx);
            }
        }
        self.sync_idle_policy(cx);
        cx.notify();
    }

    fn start_timer(&mut self, deadline: Instant, cx: &mut Context<Self>) {
        self.timer.stop_alarm();
        self.timer.state = State::Running(deadline);
        self.timer.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if !remaining.is_zero() {
                    let next_tick = remaining - Duration::from_secs(whole_seconds(remaining) - 1);
                    cx.background_executor().timer(next_tick).await;
                }
                let running = this.update(cx, |notch, cx| {
                    if notch.timer.state != State::Running(deadline) {
                        return false;
                    }
                    if Instant::now() >= deadline {
                        notch.finish_timer(cx);
                        return false;
                    }
                    if matches!(
                        notch.mode,
                        Mode::Compact | Mode::Expanded(Some(Page::Timer))
                    ) && notch.calendar.is_none()
                    {
                        cx.notify();
                    }
                    true
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn finish_timer(&mut self, cx: &mut Context<Self>) {
        self.timer.state = State::Finished;
        if self.appearance.read(cx).timer_repeat_sound {
            self.sync_timer_alarm(cx);
        } else {
            play_alert_sound(
                AlertSound::Timer,
                &self.appearance.read(cx).notification_sounds,
            );
        }
        cx.spawn(async |_, cx| {
            let _ = futures_lite::future::or(
                async {
                    let manager = SessionManager::connect().await?;
                    manager.pause_current().await
                },
                async {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    None
                },
            )
            .await;
        })
        .detach();
        if matches!(self.mode, Mode::Preview(_)) {
            self.finish_preview(cx);
        }
        self.sync_idle_policy(cx);
        cx.notify();
    }

    pub(super) fn sync_timer_alarm(&mut self, cx: &mut Context<Self>) {
        let settings = self.appearance.read(cx);
        let sound = settings.notification_sounds.get(AlertSound::Timer);
        if !self.timer.awaiting_dismissal() || !settings.timer_repeat_sound || !sound.enabled {
            self.timer.stop_alarm();
        } else if self.timer.alarm.is_none() {
            let file = sound.custom_file.clone();
            self.timer.alarm = Some(cx.spawn(async move |this, cx| {
                let alarm = match TimerAlarm::start(file.as_deref()).await {
                    Ok(alarm) => alarm,
                    Err(error) => {
                        crate::diagnostic_error!("Couldn’t start the timer alarm: {error}");
                        let _ = this.update(cx, |notch, cx| {
                            play_alert_sound(
                                AlertSound::Timer,
                                &notch.appearance.read(cx).notification_sounds,
                            );
                        });
                        return;
                    }
                };
                // Let custom WAVs finish before counting the quiet interval.
                while alarm.wait_for_end().await {
                    cx.background_executor().timer(ALARM_PAUSE).await;
                    if let Err(error) = alarm.replay() {
                        crate::diagnostic_error!("Couldn’t replay the timer alarm: {error}");
                        break;
                    }
                }
            }));
        }
    }

    fn reset_timer(&mut self, cx: &mut Context<Self>) {
        self.timer.tick = None;
        self.timer.stop_alarm();
        self.timer.state = State::Ready;
        self.sync_idle_policy(cx);
        cx.notify();
    }

    pub(super) fn compact_timer(&self, now: Instant) -> Div {
        let remaining = self.timer.state.remaining(now, self.timer.duration);
        let progress = remaining.as_secs_f32() / self.timer.duration.as_secs_f32();
        div()
            .relative()
            .size(px(20.))
            .child(timer_ring(self.palette, progress, 2.))
    }

    pub(super) fn timer_prompt(&self, cx: &Context<Self>) -> Div {
        let theme = self.palette;
        let minutes = self.timer.duration.as_secs() / 60;
        let accent = timer_ring_color(theme);
        div()
            .w(px(ALERT_WIDTH))
            .h(px(PROMPT_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(12.))
            .text_size(px(13.))
            .child(
                div()
                    .size(px(28.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgba((accent << 8) | 0x22))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path("hourglass.svg")
                            .size(px(16.))
                            .text_color(rgb(accent)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child("Time’s up")
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted()))
                            .child(format!("{minutes} min")),
                    ),
            )
            .child(
                timer_button("timer-dismiss", theme)
                    .rounded_full()
                    .border_0()
                    .bg(rgb(theme.ink()))
                    .text_color(rgb(theme.color()))
                    .px(px(14.))
                    .cursor_pointer()
                    .hover(|button| button.opacity(0.84))
                    .on_press(cx.listener(|this, _, _, cx| this.reset_timer(cx)))
                    .child("Dismiss"),
            )
    }

    fn add_timer_preset(&mut self, minutes: u64, row: usize, cx: &mut Context<Self>) {
        self.timer.save_failed = update_settings(
            &self.appearance,
            |settings| {
                settings.timer_presets.push(minutes);
                settings.timer_presets.sort_unstable();
            },
            cx,
        )
        .is_err();
        self.timer.select(minutes, cx);
        self.timer.preset_scroll.scroll_to_item(row);
    }

    pub(super) fn timer_panel(
        &self,
        now: Instant,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.palette;
        let state = self.timer.state;
        let editable = matches!(state, State::Ready | State::Finished);
        let requested = self.timer.requested_duration(cx);
        let duration = if state == State::Ready {
            requested.unwrap_or_default()
        } else {
            self.timer.duration
        };
        let remaining = state.remaining(now, duration);
        let progress = if editable {
            0.
        } else {
            (remaining.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.)
        };
        let seconds = whole_seconds(remaining);
        let time = if state == State::Ready && requested.is_none() {
            String::from("--:--")
        } else if seconds >= 3600 {
            format!(
                "{}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )
        } else {
            format!("{:02}:{:02}", seconds / 60, seconds % 60)
        };
        let status = match state {
            State::Ready => "Ready",
            State::Running(_) => "Remaining",
            State::Paused(_) => "Paused",
            State::Finished => "Time’s up",
        };
        let action = match state {
            State::Ready => "Start",
            State::Running(_) => "Pause",
            State::Paused(_) => "Resume",
            State::Finished => "Start again",
        };
        let width = (width - 2. * PAGE_ARROW_WIDTH).max(0.);
        let half_width = width * 0.5;
        let dial_size = (height - 60.).min(half_width - 18.).max(0.);
        let time_scale = if time.len() > 5 { 0.175 } else { 0.218 };
        let valid = !editable || requested.is_some();
        let entered = parse_minutes(self.timer.input.read(cx).value());
        let mut custom: Vec<_> = self
            .appearance
            .read(cx)
            .timer_presets
            .iter()
            .copied()
            .filter(|minutes| (1..=1440).contains(minutes) && !PRESETS.contains(minutes))
            .collect();
        custom.sort_unstable();
        custom.dedup();
        let addable = entered
            .filter(|minutes| !PRESETS.contains(minutes))
            .and_then(|minutes| match custom.binary_search(&minutes) {
                Ok(_) => None,
                Err(index) => Some((minutes, (PRESETS.len() + index) / 2)),
            });
        let selected = if editable {
            requested.unwrap_or_default()
        } else {
            duration
        }
        .as_secs()
            / 60;
        let presets: Vec<_> = PRESETS
            .into_iter()
            .map(|m| (m, false))
            .chain(custom.into_iter().map(|m| (m, true)))
            .collect();

        div()
            .w(px(width))
            .h(px(height))
            .flex_none()
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(half_width))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .relative()
                            .size(px(dial_size))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(3.))
                            .child(timer_ring(theme, progress, 8.))
                            .child(
                                div()
                                    .text_size(px((dial_size * time_scale).clamp(18., 66.)))
                                    .font_family("Consolas")
                                    .font_weight(FontWeight(400.))
                                    .child(time),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted()))
                                    .child(status),
                            ),
                    )
                    .child(
                        div()
                            .w(px(dial_size.min(224.)))
                            .flex()
                            .gap(px(8.))
                            .child(
                                timer_button("timer-action", theme)
                                    .flex_1()
                                    .bg(rgb(theme.accent()))
                                    .border_color(rgb(theme.accent()))
                                    .text_color(rgb(theme.on_accent()))
                                    .when(valid, |button| {
                                        button
                                            .cursor_pointer()
                                            .hover(|button| button.bg(rgb(theme.accent_hover())))
                                            .on_press(
                                                cx.listener(|this, _, _, cx| this.toggle_timer(cx)),
                                            )
                                    })
                                    .when(!valid, |button| button.opacity(0.45))
                                    .child(action),
                            )
                            .child(
                                timer_button("timer-reset", theme)
                                    .flex_1()
                                    .when(state != State::Ready, |button| {
                                        button
                                            .cursor_pointer()
                                            .hover(|button| button.bg(rgb(theme.hover)))
                                            .on_press(cx.listener(|this, _, _, cx| {
                                                this.reset_timer(cx);
                                            }))
                                    })
                                    .when(state == State::Ready, |button| button.opacity(0.45))
                                    .child("Reset"),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(half_width))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .px(px(13.))
                    .py(px(12.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(14.))
                            .font_weight(FontWeight(700.))
                            .child("Durations"),
                    )
                    .child(with_scroll_handle(
                        theme,
                        "timer-scrollbar",
                        div()
                            .id("timer-presets")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .track_scroll(&self.timer.preset_scroll)
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .children(presets.chunks(2).map(|row| {
                                div()
                                    .flex()
                                    .flex_none()
                                    .h(px((height * 0.17).clamp(40., 52.)))
                                    .gap(px(6.))
                                    .children(row.iter().map(|&(minutes, custom)| {
                                        self.timer_preset(
                                            minutes,
                                            custom,
                                            selected == minutes,
                                            editable,
                                            cx,
                                        )
                                    }))
                                    .when(row.len() == 1, |row| row.child(div().flex_1()))
                            })),
                        &self.timer.preset_scroll,
                    ))
                    .child(
                        div()
                            .h(px(34.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .pr(px(GUTTER))
                            .gap(px(7.))
                            .when(editable, |row| {
                                row.child(
                                    div().flex_1().min_w(px(0.)).child(self.timer.input.clone()),
                                )
                                .child(
                                    timer_button("timer-add", theme)
                                        .px(px(9.))
                                        .when_some(addable, |button, (minutes, row)| {
                                            button
                                                .cursor_pointer()
                                                .hover(|button| button.bg(rgb(theme.hover)))
                                                .on_press(cx.listener(move |this, _, _, cx| {
                                                    this.add_timer_preset(minutes, row, cx)
                                                }))
                                        })
                                        .when(addable.is_none(), |button| button.opacity(0.45))
                                        .child("+ Add timer"),
                                )
                            })
                            .when(!editable, |row| {
                                row.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(theme.muted()))
                                        .child(format!("{} min selected", duration.as_secs() / 60)),
                                )
                            }),
                    )
                    .when(self.timer.save_failed, |panel| {
                        panel.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted()))
                                .child("Couldn’t save timer presets"),
                        )
                    }),
            )
    }

    fn timer_preset(
        &self,
        minutes: u64,
        custom: bool,
        selected: bool,
        editable: bool,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.palette;
        let reserve_remove = custom && editable;
        div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(rgb(if selected {
                theme.accent()
            } else {
                theme.border
            }))
            .bg(rgb(if selected { theme.selected } else { theme.card }))
            .when(!editable && !selected, |card| card.opacity(0.55))
            .child(
                div()
                    .id(("timer-preset", minutes as usize))
                    .h_full()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(3.))
                    .when(editable, |button| {
                        button.cursor_pointer().on_press(
                            cx.listener(move |this, _, _, cx| this.timer.select(minutes, cx)),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(FontWeight(750.))
                            .child(minutes.to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted()))
                            .child("min"),
                    ),
            )
            .when(reserve_remove, |card| {
                card.child(
                    div()
                        .id(("remove-timer", minutes as usize))
                        .flex_none()
                        .size(px(22.))
                        .rounded_md()
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|button| button.bg(rgb(theme.hover)))
                        .child(
                            svg()
                                .path("x.svg")
                                .size(px(10.))
                                .text_color(rgb(theme.muted())),
                        )
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.timer.save_failed = update_settings(
                                &this.appearance,
                                |settings| {
                                    settings.timer_presets.retain(|preset| *preset != minutes);
                                },
                                cx,
                            )
                            .is_err();
                            cx.notify();
                        })),
                )
            })
    }
}

fn parse_minutes(value: &str) -> Option<u64> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|minutes| (1..=1440).contains(minutes))
}

fn whole_seconds(remaining: Duration) -> u64 {
    remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0)
}

fn timer_button(id: impl Into<ElementId>, theme: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .border_1()
        .border_color(rgb(theme.border))
        .bg(rgb(theme.card))
        .text_size(px(12.))
}

fn timer_ring_color(theme: Palette) -> u32 {
    if theme.light() { 0xa55b0b } else { 0xffbb47 }
}

fn timer_ring(theme: Palette, progress: f32, stroke: f32) -> impl IntoElement {
    let stroke = px(stroke);
    let color = timer_ring_color(theme);
    let track = if theme.light() {
        theme.border
    } else {
        theme.control
    };
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .size_full()
                .rounded_full()
                .border(stroke)
                .border_color(rgb(if progress >= 0.9999 { color } else { track })),
        )
        .when(progress > 0. && progress < 0.9999, |ring| {
            ring.child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        let center = bounds.center();
                        let radius = (bounds.size.width - stroke) / 2.;
                        let angle = progress * TAU;
                        let tip = point(
                            center.x + radius * angle.sin(),
                            center.y - radius * angle.cos(),
                        );
                        let mut arc = PathBuilder::stroke(stroke).with_style(PathStyle::Stroke(
                            StrokeOptions {
                                line_width: f32::from(stroke),
                                line_cap: LineCap::Round,
                                ..Default::default()
                            },
                        ));
                        arc.move_to(point(center.x, center.y - radius));
                        arc.arc_to(point(radius, radius), px(0.), progress > 0.5, true, tip);
                        if let Ok(path) = arc.build() {
                            window.paint_path(path, rgb(color));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{State, whole_seconds};
    use std::time::{Duration, Instant};

    #[test]
    fn countdown_uses_the_deadline_and_keeps_partial_seconds_visible() {
        let start = Instant::now();
        let duration = Duration::from_secs(300);
        let deadline = start + duration;
        let running = State::Running(deadline);
        let remaining = running.remaining(deadline - Duration::from_millis(250), duration);

        assert_eq!(running.remaining(start, duration), duration);
        assert_eq!(whole_seconds(remaining), 1);
        assert_eq!(
            State::Paused(remaining).remaining(deadline, duration),
            remaining
        );
        assert_eq!(
            State::Running(deadline + remaining).remaining(deadline, duration),
            remaining
        );
        assert_eq!(
            running.remaining(deadline + duration, duration),
            Duration::ZERO
        );
        assert_eq!(State::Finished.remaining(start, duration), Duration::ZERO);
    }
}
