use super::*;
use crate::windows::{
    audio::Volume,
    controls::{self as native, Action, Snapshot},
};
use std::{cell::Cell, rc::Rc};

mod mixer;
mod picker;
use picker::{Kind, Picker};
#[derive(Default)]
pub(super) struct Panel {
    mixer: Option<mixer::Mixer>,
    picker: Option<Picker>,
    live: Option<Task<()>>,
    state: Snapshot,
    volume: Option<Volume>,
    mic: Option<bool>,
    brightness: Option<(String, u8)>,
    drag: Option<(bool, Bounds<Pixels>)>,
    settle: Option<Instant>,
    awake: bool,
    pending: Option<Action>,
    failed: Option<Action>,
}
impl Panel {
    pub(super) fn update(
        &mut self,
        volume: Option<Volume>,
        check_mic: bool,
        mic: Option<bool>,
        brightness: Option<(String, u8)>,
    ) -> bool {
        let mut changed = false;
        if check_mic && mic != self.mic {
            self.mic = mic;
            changed = true
        }
        if self.drag.is_none() && self.settle.is_none_or(|t| Instant::now() >= t) {
            changed |= self.volume != volume || self.brightness != brightness;
            self.volume = volume;
            self.brightness = brightness;
        }
        changed
    }
}

fn percent(y: Pixels, b: Bounds<Pixels>) -> u8 {
    let h = f32::from(b.size.height).max(1.);
    ((1. - f32::from(y - b.origin.y) / h).clamp(0., 1.) * 100.).round() as u8
}

fn connection_detail(on: Option<bool>, names: &[String]) -> Option<String> {
    if on != Some(true) {
        return None;
    }
    Some(if names.is_empty() {
        "Not connected".into()
    } else {
        names.join(", ")
    })
}

impl Notch {
    pub(super) fn controls_dashboard_visible(&self) -> bool {
        self.mode == Mode::Expanded(Some(Page::Controls))
            && self.calendar.is_none()
            && self.controls.mixer.is_none()
            && self.controls.picker.is_none()
    }

    pub(super) fn sync_controls(&mut self, cx: &mut Context<Self>) {
        let panel = &mut self.controls;
        if self.mode != Mode::Expanded(Some(Page::Controls)) || self.calendar.is_some() {
            panel.picker = None;
            panel.mixer = None;
            panel.live = None;
            panel.drag = None;
            panel.failed = None;
            return;
        }
        // The picker and mixer replace the dashboard and own their own updates.
        if panel.mixer.is_some() || panel.picker.is_some() {
            panel.live = None;
            return;
        }
        if panel.live.is_some() {
            return;
        }
        let executor = cx.background_executor().clone();
        panel.live = Some(cx.spawn(async move |this, cx| {
            loop {
                let state = executor.spawn(async { native::read() }).await;
                if this
                    .update(cx, |n, cx| {
                        if n.controls.pending.is_none() && n.controls.state != state {
                            n.controls.state = state;
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
                executor.timer(Duration::from_secs(3)).await;
            }
        }));
    }

    fn control_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let panel = &mut self.controls;
        if panel.pending.is_some() {
            return;
        }
        panel.failed = None;
        if action == Action::Awake {
            if native::awake(!panel.awake) {
                panel.awake = !panel.awake
            } else {
                panel.failed = Some(action)
            }
            cx.notify();
            return;
        }
        panel.pending = Some(action);
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let ok = match action {
                Action::Wifi | Action::Bluetooth => native::toggle_radio(action).await,
                _ => executor.spawn(async move { native::perform(action) }).await,
            };
            let state = executor.spawn(async { native::read() }).await;
            let _ = this.update(cx, |n, cx| {
                n.controls.pending = None;
                n.controls.failed = ok.is_none().then_some(action);
                n.controls.state = state;
                cx.notify();
            });
        })
        .detach();
    }

    fn panel_drag(&mut self, y: Pixels, end: bool, cx: &mut Context<Self>) {
        let panel = &mut self.controls;
        let Some((audio, bounds)) = panel.drag else {
            return;
        };
        let level = percent(y, bounds);
        if audio {
            if let Some(v) = &mut panel.volume
                && v.percent != level
                && let Some(device) = self.volume_feedback.device_id()
            {
                self.volume_request = Some((device.to_owned(), level));
                v.percent = level;
            }
        } else if let Some((name, value)) = &mut panel.brightness
            && *value != level
        {
            self.brightness_control.set(name, level);
            *value = level;
        }
        if end {
            panel.drag = None;
            panel.settle =
                Some(Instant::now() + Duration::from_millis(if audio { 250 } else { 750 }));
        }
        cx.notify()
    }

    fn vertical_slider(
        &self,
        audio: bool,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let height = height - 28.;
        let p = &self.controls;
        let theme = self.palette;
        let level = if audio {
            p.volume.map(|v| v.percent)
        } else {
            p.brightness.as_ref().map(|b| b.1)
        };
        let icon = if !audio {
            "brightness.svg"
        } else if p.volume.is_some_and(|v| v.muted) {
            "volume-mute.svg"
        } else {
            "volume-high.svg"
        };
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let painted = bounds.clone();
        let fill = level.unwrap_or_default() as f32 / 100.;
        let content = move |color, light| {
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(px(height))
                .flex()
                .flex_col()
                .items_center()
                .justify_between()
                .py(px(8.))
                .text_color(rgb(color))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .child(level.map_or("—".into(), |v| format!("{v}%"))),
                )
                .child(crate::icons::colored(icon, 19., light))
        };
        let kind = if audio { Kind::Speaker } else { Kind::Display };
        let bar = div()
            .id(if audio {
                "panel-audio"
            } else {
                "panel-brightness"
            })
            .relative()
            .overflow_hidden()
            .rounded(px(width * 0.33))
            .w(px(width))
            .h(px(height))
            .bg(rgb(theme.control))
            .child(content(theme.ink(), theme.light()))
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .w_full()
                    .h(relative(fill))
                    .overflow_hidden()
                    .child(
                        content(
                            if theme.light() { 0xffffff } else { 0x19191a },
                            !theme.light(),
                        )
                        .rounded(px(width * 0.33))
                        .bg(rgb(if theme.light() {
                            0x252630
                        } else {
                            0xededee
                        })),
                    ),
            )
            .when(level.is_some(), |d| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |n, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        n.controls.drag = Some((audio, bounds.get()));
                        n.panel_drag(e.position.y, false, cx)
                    }),
                )
            })
            .when(audio && level.is_some(), |d| {
                d.child(
                    div()
                        .id("mute-icon")
                        .absolute()
                        .bottom(px(8.))
                        .left(px((width - 19.) / 2.))
                        .size(px(19.))
                        .cursor_pointer()
                        .rounded_full()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_press(cx.listener(|n, _, _, cx| {
                            cx.stop_propagation();
                            n.control_action(Action::Mute, cx)
                        })),
                )
            })
            .child(
                canvas(move |b, _, _| painted.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            );
        div().flex().flex_col().gap(px(4.)).child(bar).child(
            div()
                .id(if audio {
                    "speaker-list"
                } else {
                    "display-list"
                })
                .w(px(width))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(theme.card))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(theme.hover)))
                .child(theme.icon(
                    if audio {
                        "volume-high.svg"
                    } else {
                        "brightness.svg"
                    },
                    13.,
                ))
                .child(theme.icon("chevron-down.svg", 12.))
                .on_press(cx.listener(move |n, _, _, cx| n.open_picker(kind, cx))),
        )
    }

    pub(super) fn controls_panel(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        use Action::*;
        let p = &self.controls;
        if p.mixer.is_some() {
            return self.mixer_panel(width - 2. * PAGE_ARROW_WIDTH, height, cx);
        }
        if let Some(picker) = &p.picker {
            return self.picker_panel(picker, width - 2. * PAGE_ARROW_WIDTH, height, cx);
        }
        let s = &p.state;
        let meter = self.appearance.read(cx).meter.enabled;
        let t = self.palette;
        let wifi_detail = connection_detail(s.wifi, &s.wifi_names);
        let bluetooth_detail = connection_detail(s.bluetooth, &s.bluetooth_names);
        let width = width - 2. * PAGE_ARROW_WIDTH;
        let gap = (height * 0.045).clamp(6., 10.);
        let bottom = (height * 0.21).clamp(32., 48.);
        let top = height - bottom - gap;
        let tile_h = (top - gap) / 2.;
        let slider = (width * 0.091).clamp(43., 51.);
        let tile_w = (width - slider * 2. - gap * 4.) / 3.;
        let pad = (tile_w * 0.11).min(13.);
        let font = (tile_w / 7.3).min(tile_h * 0.216).clamp(10., 15.);
        let badge = (tile_h - 2. * font - 18.).clamp(16., 30.);
        let active = if t.light() { 0xd4e7ff } else { 0x0e2642 };
        let base = if t.color() == 0 { 0x191919 } else { t.card };
        let label = |text: String, bold: bool| {
            div()
                .text_size(px(if bold { font } else { font - 1. }))
                .line_height(px(font + 1.))
                .text_color(rgb(if bold { t.ink() } else { t.muted() }))
                .when(bold, |d| d.font_weight(FontWeight::BOLD))
                .child(text)
        };
        let tile = |tile_w: f32,
                    icon: &'static str,
                    title: String,
                    action: Option<Action>,
                    on: Option<bool>,
                    detail: Option<&str>| {
            let selected = on == Some(true);
            let status = if action.is_some() && p.failed == action {
                "Failed"
            } else if action.is_some() && p.pending == action {
                "…"
            } else {
                detail.unwrap_or(match on {
                    Some(true) => "On",
                    Some(false) => "Off",
                    None => "Unavailable",
                })
            };
            div()
                .id(icon)
                .relative()
                .flex()
                .flex_col()
                .justify_center()
                .px(px(pad))
                .w(px(tile_w))
                .h(px(tile_h))
                .rounded(px((tile_h * 0.24).min(21.)))
                .bg(rgb(if selected { active } else { base }))
                .child(
                    div()
                        .size(px(badge))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .mb(px(4.))
                        .bg(rgb(if selected { 0x287cf6 } else { t.control }))
                        .child(
                            t.icon(icon, badge * 0.59)
                                .when(selected, |i| i.text_color(rgb(0xffffff)))
                                .when(action.is_some() && on.is_none(), |i| i.opacity(0.55)),
                        ),
                )
                .when_some(
                    match action {
                        Some(Wifi) => Some(Kind::Wifi),
                        Some(Bluetooth) => Some(Kind::Bluetooth),
                        Some(Mic) => Some(Kind::Mic),
                        _ => None,
                    },
                    |d, kind| {
                        d.child(
                            div()
                                .id("devices")
                                .absolute()
                                .top(px(3.))
                                .right(px(4.))
                                .size(px(28.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .cursor_pointer()
                                .hover(|d| d.bg(rgb(t.border)))
                                .child(t.icon("arrow-right.svg", 15.))
                                .on_press(cx.listener(move |n, _, _, cx| {
                                    cx.stop_propagation();
                                    n.open_picker(kind, cx)
                                })),
                        )
                    },
                )
                .child(label(title, true))
                .child(label(status.into(), false).min_w_0().truncate())
                .when_some(action.filter(|_| on.is_some()), |d, a| {
                    d.cursor_pointer()
                        .hover(|d| {
                            d.bg(rgb(if selected {
                                if t.light() { 0xbddaff } else { 0x16375b }
                            } else {
                                t.hover
                            }))
                        })
                        .on_press(cx.listener(move |n, _, _, cx| n.control_action(a, cx)))
                })
        };
        let button = |icon: &'static str, title: &'static str, a: Action| {
            div()
                .id(icon)
                .flex()
                .flex_1()
                .h(px(bottom))
                .rounded_full()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .bg(rgb(if a == Awake && p.awake { active } else { base }))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(t.hover)))
                .child(t.icon(icon, 17.))
                .child(label(title.into(), true))
                .when(a == Awake || p.failed == Some(a), |d| {
                    d.child(label(
                        if p.failed == Some(a) {
                            "Failed"
                        } else if p.awake {
                            "On"
                        } else {
                            "Off"
                        }
                        .into(),
                        false,
                    ))
                })
                .on_press(cx.listener(move |n, _, _, cx| n.control_action(a, cx)))
        };
        let motion = cx.listener(|n, e: &MouseMoveEvent, _, cx| {
            n.panel_drag(
                e.position.y,
                e.pressed_button != Some(MouseButton::Left),
                cx,
            )
        });
        let release = cx.listener(|n, e: &MouseUpEvent, _, cx| {
            if e.button == MouseButton::Left {
                n.panel_drag(e.position.y, true, cx)
            }
        });
        let row = || div().flex().gap(px(gap));
        div()
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .gap(px(gap))
            .child(
                row()
                    .child(self.vertical_slider(false, slider, top, cx))
                    .child(self.vertical_slider(true, slider, top, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(gap))
                            .child(
                                row()
                                    .child(tile(
                                        tile_w,
                                        "wifi.svg",
                                        "Wi-Fi".into(),
                                        Some(Wifi),
                                        s.wifi,
                                        wifi_detail.as_deref(),
                                    ))
                                    .child(tile(
                                        tile_w,
                                        "bluetooth.svg",
                                        "Bluetooth".into(),
                                        Some(Bluetooth),
                                        s.bluetooth,
                                        bluetooth_detail.as_deref(),
                                    ))
                                    .child(tile(
                                        tile_w,
                                        "mic.svg",
                                        "Microphone".into(),
                                        Some(Mic),
                                        p.mic.map(|m| !m),
                                        None,
                                    )),
                            )
                            .child(
                                row()
                                    .child(tile(
                                        tile_w,
                                        "moon.svg",
                                        "Dark mode".into(),
                                        Some(Dark),
                                        s.dark,
                                        None,
                                    ))
                                    .child(
                                        tile(
                                            tile_w,
                                            "focus-chart.svg",
                                            "FPS meter".into(),
                                            None,
                                            Some(meter),
                                            None,
                                        )
                                        .cursor_pointer()
                                        .hover(|d| d.bg(rgb(t.hover)))
                                        .child(
                                            div()
                                                .id("meter-settings")
                                                .absolute()
                                                .top(px(3.))
                                                .right(px(4.))
                                                .size(px(28.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_full()
                                                .cursor_pointer()
                                                .hover(|d| d.bg(rgb(t.border)))
                                                .child(t.icon("arrow-right.svg", 15.))
                                                .on_press(cx.listener(|n, _, _, cx| {
                                                    cx.stop_propagation();
                                                    n.open_settings_page(
                                                        Some(SettingsPage::Meter),
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .on_press(cx.listener(|n, _, _, cx| n.toggle_meter(cx))),
                                    )
                                    .child(
                                        tile(
                                            tile_w,
                                            "battery.svg",
                                            "Power mode".into(),
                                            None,
                                            None,
                                            Some(s.power_mode.as_deref().unwrap_or("Choose plan")),
                                        )
                                        .cursor_pointer()
                                        .hover(|d| d.bg(rgb(t.hover)))
                                        .child(
                                            div()
                                                .id("power-plans")
                                                .absolute()
                                                .top(px(3.))
                                                .right(px(4.))
                                                .size(px(28.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(t.icon("arrow-right.svg", 15.)),
                                        )
                                        .on_press(
                                            cx.listener(|n, _, _, cx| {
                                                n.open_picker(Kind::Power, cx)
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .child(
                        div()
                            .id("app-volume")
                            .flex_1()
                            .h(px(bottom))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .bg(rgb(base))
                            .hover(|d| d.bg(rgb(t.hover)))
                            .cursor_pointer()
                            .child(t.icon("volume-high.svg", 17.))
                            .child(label("App volume".into(), true))
                            .on_press(cx.listener(|n, _, w, cx| n.open_mixer(w, cx))),
                    )
                    .child(button("awake.svg", "Keep awake", Awake))
                    .child(button("screen-off.svg", "Turn off screen", Screen)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                            if phase == DispatchPhase::Capture {
                                motion(e, w, cx)
                            }
                        });
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                            if phase == DispatchPhase::Capture {
                                release(e, w, cx)
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::percent;
    use gpui::{Bounds, point, px, size};
    #[test]
    fn vertical_slider_clamps_and_inverts_screen_coordinates() {
        let bounds = Bounds::new(point(px(80.), px(30.)), size(px(64.), px(150.)));
        for (y, value) in [(0., 100), (30., 100), (105., 50), (180., 0), (300., 0)] {
            assert_eq!(percent(px(y), bounds), value)
        }
    }
}
