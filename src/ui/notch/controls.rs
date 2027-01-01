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

// Known plans keep their appearance even when Windows localizes or renames them.
// Duplicated and vendor plans may have their own GUIDs.
fn power_appearance(plan: &native::power::Plan) -> Option<(&'static str, u32, u32, u32)> {
    use ::windows::{Win32::System::SystemServices::*, core::GUID};
    const ULTIMATE: GUID = GUID::from_u128(0xe9a42b02_d5df_448d_aa00_03f14749eb61);
    let styles = [
        (
            ULTIMATE,
            "ultimate performance",
            ("power-rocket.svg", 0x99374b, 0xf8dce2, 0x3a202a),
        ),
        (
            GUID_MIN_POWER_SAVINGS,
            "performance",
            ("power-bolt.svg", 0x98500a, 0xfae3c5, 0x392a1a),
        ),
        (
            GUID_MAX_POWER_SAVINGS,
            "power saver",
            ("power-leaf.svg", 0x23734b, 0xd9eedc, 0x1b3429),
        ),
        (
            GUID_TYPICAL_POWER_SAVINGS,
            "balanced",
            ("power-balanced.svg", 0x285fb1, 0xdce9ff, 0x202f49),
        ),
    ];
    styles
        .iter()
        .find(|(id, _, _)| *id == plan.id)
        .or_else(|| {
            let name = plan.name.to_ascii_lowercase();
            styles.iter().find(|(_, alias, _)| name.contains(alias))
        })
        .map(|(_, _, style)| *style)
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

    fn panel_drag(&mut self, x: Pixels, end: bool, cx: &mut Context<Self>) {
        let panel = &mut self.controls;
        let Some((audio, bounds)) = panel.drag else {
            return;
        };
        let level = super::brightness::percentage(x, bounds);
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

    fn horizontal_slider(
        &self,
        audio: bool,
        width: f32,
        height: f32,
        radius: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let panel = &self.controls;
        let theme = self.palette;
        let (id, label, icon, level) = if audio {
            (
                "panel-audio",
                "Volume",
                if panel.volume.is_some_and(|v| v.muted) {
                    "volume-mute.svg"
                } else {
                    "volume-high.svg"
                },
                panel.volume.map(|v| v.percent),
            )
        } else {
            (
                "panel-brightness",
                "Brightness",
                "brightness.svg",
                panel.brightness.as_ref().map(|b| b.1),
            )
        };
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let painted = bounds.clone();
        let fill = f32::from(level.unwrap_or_default()) / 100.;
        let readout = level.map_or("—".into(), |v| format!("{v}%"));
        let content = |color, icon_color| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(width))
                .h(px(height))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(9.))
                .text_size(px(12.))
                .text_color(rgb(color))
                .font_weight(FontWeight::SEMIBOLD)
                .child(theme.icon(icon, 17.).text_color(rgb(icon_color)))
                .child(label)
                .child(div().flex_1())
                .child(div().font_weight(FontWeight::BOLD).child(readout.clone()))
        };
        div()
            .id(id)
            .aria_label(label)
            .relative()
            .flex_none()
            .overflow_hidden()
            .rounded(px(radius))
            .w(px(width))
            .h(px(height))
            .bg(rgb(theme.control))
            .child(content(
                theme.ink(),
                if theme.light() { 0x946000 } else { 0xffd35d },
            ))
            .when(fill > 0., |bar| {
                let (background, ink, icon) = if theme.light() {
                    (0x272632, 0xffffff, 0xffcf50)
                } else {
                    (0xe9eaf0, 0x191a21, 0x916000)
                };
                bar.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(relative(fill))
                        .overflow_hidden()
                        .child(content(ink, icon).rounded(px(radius)).bg(rgb(background))),
                )
            })
            .when(level.is_some(), |bar| {
                bar.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |n, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        n.controls.drag = Some((audio, bounds.get()));
                        n.panel_drag(e.position.x, false, cx);
                    }),
                )
            })
            .when(audio && level.is_some(), |bar| {
                bar.child(
                    div()
                        .id("mute-icon")
                        .absolute()
                        .left(px(7.))
                        .top_0()
                        .bottom_0()
                        .w(px(27.))
                        .cursor_pointer()
                        .tooltip(crate::ui::settings::tip("Mute or unmute output"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_press(cx.listener(|n, _, _, cx| {
                            cx.stop_propagation();
                            n.control_action(Action::Mute, cx);
                        })),
                )
            })
            .child(
                canvas(move |b, _, _| painted.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
    }

    pub(super) fn controls_panel(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        use Action::*;
        let panel = &self.controls;
        if panel.mixer.is_some() {
            return self.mixer_panel(width - 2. * PAGE_ARROW_WIDTH, height, cx);
        }
        if let Some(picker) = &panel.picker {
            return self.picker_panel(picker, width - 2. * PAGE_ARROW_WIDTH, height, cx);
        }

        let state = &panel.state;
        let settings = self.appearance.read(cx);
        let meter = settings.meter.enabled;
        let focus = !settings.popups.notifications;
        let theme = self.palette;
        let width = (width - 30.).max(1.);
        let gap = (height * 0.027).clamp(5., 8.);
        let margin = 3.;
        let row_height = ((height - 2. * margin - gap * 4.) / 6.).clamp(20., 44.);
        let tile_height = ((height - 2. * margin - gap * 4. - row_height * 3.) / 2.).max(1.);
        let tile_width = (width - gap * 3.) / 4.;
        let side_width = (width * 0.165).clamp(90., 112.);
        let slider_width = (width - side_width - gap).max(1.);
        let compact = tile_width < 125.;
        let badge = (tile_height * 0.56).clamp(18., if compact { 23. } else { 33. });
        let radius = (row_height * 0.33).clamp(8., 14.);
        let accent = if theme.light() {
            0x1b60ca
        } else {
            theme.accent()
        };
        let accent_ink = if theme.light() {
            0xffffff
        } else {
            theme.on_accent()
        };
        let active = if theme.light() {
            0xd2e2ff
        } else {
            theme.selected
        };
        let wifi_detail = connection_detail(state.wifi, &state.wifi_names);
        let bluetooth_detail = connection_detail(state.bluetooth, &state.bluetooth_names);
        let power_style = state.power_mode.as_ref().and_then(power_appearance);
        let status = |action, enabled, detail: Option<&str>| {
            if panel.failed == Some(action) {
                "Failed".into()
            } else if panel.pending == Some(action) {
                "…".into()
            } else {
                detail
                    .unwrap_or(match enabled {
                        Some(true) => "On",
                        Some(false) => "Off",
                        None => "Unavailable",
                    })
                    .to_owned()
            }
        };
        let chevron = |color| {
            div()
                .flex_none()
                .text_size(px(14.))
                .text_color(rgb(color))
                .child("›")
        };
        let arrow_button = |label: &'static str| {
            div()
                .id(label)
                .aria_label(label)
                .tooltip(crate::ui::settings::tip(label))
                .flex_none()
                .w(px(if compact { 14. } else { 16. }))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded(px(7.))
                .hover(|arrow| arrow.bg(rgba(theme.overlay(0x18))))
                .child(chevron(if theme.light() { accent } else { theme.ink() }))
        };
        let tile = |id: &'static str,
                    icon: &'static str,
                    label: &'static str,
                    text: String,
                    on: bool,
                    end: Option<AnyElement>| {
            let power = if id == "Power mode" {
                power_style
            } else {
                None
            };
            let (face, badge_color, symbol_color) = if let Some((_, badge, light, dark)) = power {
                (if theme.light() { light } else { dark }, badge, 0xffffff)
            } else if on {
                (active, accent, accent_ink)
            } else {
                (theme.card, theme.control, theme.ink())
            };
            div()
                .id(id)
                .aria_label(id)
                .flex_1()
                .min_w_0()
                .h(px(tile_height))
                .flex()
                .items_center()
                .gap(px(if compact { 4. } else { 8. }))
                .pl(px(if compact { 6. } else { 9. }))
                .pr(px(if compact { 3. } else { 4. }))
                .rounded(px(radius + 2.))
                .overflow_hidden()
                .bg(rgb(face))
                .child(
                    div()
                        .size(px(badge))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(badge_color))
                        .child(
                            theme
                                .icon(icon, (badge * 0.49).max(11.))
                                .text_color(rgb(symbol_color)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(theme.ink()))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(if compact { 10. } else { 12. }))
                                .line_height(px(14.))
                                .font_weight(FontWeight::BOLD)
                                .child(label),
                        )
                        .child(
                            div()
                                .when(id != "Power mode" || tile_height < 44., |label| {
                                    label.truncate()
                                })
                                .text_size(px(if compact { 9. } else { 11. }))
                                .line_height(px(13.))
                                .text_color(rgb(theme.muted()))
                                .child(text),
                        ),
                )
                .when_some(end, |tile, end| tile.child(end))
        };
        let interactive = |tile: Stateful<Div>| {
            tile.cursor_pointer()
                .hover(|tile| tile.bg(rgb(theme.hover)))
        };
        let device =
            |id, icon, label, action, enabled: Option<bool>, detail: Option<&str>, kind| {
                let arrow = arrow_button(id).on_press(cx.listener(move |n, _, _, cx| {
                    cx.stop_propagation();
                    n.open_picker(kind, cx)
                }));
                tile(
                    label,
                    icon,
                    label,
                    status(action, enabled, detail),
                    enabled == Some(true),
                    Some(arrow.into_any_element()),
                )
                .when(enabled.is_some(), |tile| {
                    interactive(tile)
                        .on_press(cx.listener(move |n, _, _, cx| n.control_action(action, cx)))
                })
            };
        let entry = |label: &'static str| {
            div()
                .id(label)
                .aria_label(label)
                .flex_1()
                .min_w_0()
                .h(px(row_height))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(2.))
                .rounded(px(radius))
                .bg(rgb(theme.card))
                .hover(|button| button.bg(rgb(theme.hover)))
                .cursor_pointer()
                .text_size(px(11.))
                .text_color(rgb(theme.ink()))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
                .child(chevron(theme.muted()))
        };
        let action_button = |label: &'static str, icon, primary: bool| {
            div()
                .id(icon)
                .flex_1()
                .min_w_0()
                .h(px(row_height))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .rounded(px(radius))
                .bg(rgb(if primary { accent } else { theme.card }))
                .hover(|button| {
                    button.bg(rgb(if primary && !theme.light() {
                        theme.accent_hover()
                    } else if primary {
                        0x1755b5
                    } else {
                        theme.hover
                    }))
                })
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if primary { accent_ink } else { theme.ink() }))
                .child(theme.icon(icon, 16.).text_color(rgb(if primary {
                    accent_ink
                } else {
                    theme.ink()
                })))
                .child(label)
        };
        let motion = cx.listener(|n, e: &MouseMoveEvent, _, cx| {
            n.panel_drag(
                e.position.x,
                e.pressed_button != Some(MouseButton::Left),
                cx,
            );
        });
        let release = cx.listener(|n, e: &MouseUpEvent, _, cx| {
            if e.button == MouseButton::Left {
                n.panel_drag(e.position.x, true, cx);
            }
        });
        let row = || div().flex().w_full().flex_none().gap(px(gap));
        div()
            .relative()
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .gap(px(gap))
            .py(px(margin))
            .child(
                row()
                    .child(self.horizontal_slider(false, slider_width, row_height, radius, cx))
                    .child(
                        div().flex().flex_1().child(
                            entry("Display").on_press(
                                cx.listener(|n, _, _, cx| n.open_picker(Kind::Display, cx)),
                            ),
                        ),
                    ),
            )
            .child(
                row()
                    .child(self.horizontal_slider(true, slider_width, row_height, radius, cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .gap(px(gap))
                            .child(
                                entry("Apps").on_press(
                                    cx.listener(|n, _, window, cx| n.open_mixer(window, cx)),
                                ),
                            )
                            .child(entry("Output").on_press(
                                cx.listener(|n, _, _, cx| n.open_picker(Kind::Speaker, cx)),
                            )),
                    ),
            )
            .child(
                row()
                    .child(device(
                        "Choose Wi-Fi network",
                        "wifi.svg",
                        "Wi-Fi",
                        Wifi,
                        state.wifi,
                        wifi_detail.as_deref(),
                        Kind::Wifi,
                    ))
                    .child(device(
                        "Choose Bluetooth device",
                        "bluetooth.svg",
                        "Bluetooth",
                        Bluetooth,
                        state.bluetooth,
                        bluetooth_detail.as_deref(),
                        Kind::Bluetooth,
                    ))
                    .child(device(
                        "Choose microphone",
                        "mic.svg",
                        if compact { "Mic" } else { "Microphone" },
                        Mic,
                        panel.mic.map(|muted| !muted),
                        None,
                        Kind::Mic,
                    ))
                    .child(
                        tile(
                            "Dark mode",
                            "moon.svg",
                            "Dark mode",
                            status(Dark, state.dark, None),
                            state.dark == Some(true),
                            None,
                        )
                        .when(state.dark.is_some(), |tile| {
                            interactive(tile)
                                .on_press(cx.listener(|n, _, _, cx| n.control_action(Dark, cx)))
                        }),
                    ),
            )
            .child(
                row()
                    .child(
                        interactive(tile(
                            "Keep awake",
                            "awake.svg",
                            "Keep awake",
                            status(Awake, Some(panel.awake), None),
                            panel.awake,
                            None,
                        ))
                        .on_press(cx.listener(|n, _, _, cx| n.control_action(Awake, cx))),
                    )
                    .child(
                        interactive(tile(
                            "Focus",
                            "focus.svg",
                            "Focus",
                            if focus { "On" } else { "Off" }.into(),
                            focus,
                            None,
                        ))
                        .tooltip(crate::ui::settings::tip(
                            "Pause HexNotch notification previews",
                        ))
                        .on_press(cx.listener(|n, _, _, cx| {
                            if let Err(error) = crate::ui::settings::update_settings(
                                &n.appearance,
                                |s| {
                                    s.popups.notifications = !s.popups.notifications;
                                },
                                cx,
                            ) {
                                crate::diagnostic_error!("Could not save Focus setting: {error}");
                            }
                        })),
                    )
                    .child(
                        interactive(tile(
                            "FPS meter",
                            "focus-chart.svg",
                            "FPS meter",
                            if meter { "On" } else { "Off" }.into(),
                            meter,
                            Some(
                                arrow_button("FPS meter settings")
                                    .on_press(cx.listener(|n, _, _, cx| {
                                        cx.stop_propagation();
                                        n.open_settings_page(Some(SettingsPage::Meter), cx);
                                    }))
                                    .into_any_element(),
                            ),
                        ))
                        .on_press(cx.listener(|n, _, _, cx| n.toggle_meter(cx))),
                    )
                    .child(
                        tile(
                            "Power mode",
                            power_style.map_or("battery.svg", |style| style.0),
                            if compact { "Power" } else { "Power mode" },
                            state
                                .power_mode
                                .as_ref()
                                .map_or("Choose plan", |plan| &plan.name)
                                .into(),
                            false,
                            Some(
                                div()
                                    .pr(px(4.))
                                    .child(chevron(if theme.light() {
                                        accent
                                    } else {
                                        theme.ink()
                                    }))
                                    .into_any_element(),
                            ),
                        )
                        .cursor_pointer()
                        .hover(|tile| tile.opacity(0.87))
                        .on_press(cx.listener(|n, _, _, cx| n.open_picker(Kind::Power, cx))),
                    ),
            )
            .child(
                row()
                    .child(
                        action_button("Snip", "snip.svg", true).on_press(
                            cx.listener(|n, _, window, cx| n.snip_from_notch(window, cx)),
                        ),
                    )
                    .child(
                        action_button("Turn off screen", "screen-off.svg", false)
                            .on_press(cx.listener(|n, _, _, cx| n.control_action(Screen, cx))),
                    ),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                            if phase == DispatchPhase::Capture {
                                motion(e, w, cx);
                            }
                        });
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                            if phase == DispatchPhase::Capture {
                                release(e, w, cx);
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
    use super::{native::power::Plan, power_appearance};
    use ::windows::{Win32::System::SystemServices::GUID_TYPICAL_POWER_SAVINGS, core::GUID};

    #[test]
    fn power_icons_follow_known_plans_and_named_duplicates() {
        let icon = |id, name: &str| {
            power_appearance(&Plan {
                id,
                name: name.into(),
            })
            .map(|style| style.0)
        };
        assert_eq!(
            icon(GUID_TYPICAL_POWER_SAVINGS, "Custom Performance"),
            Some("power-balanced.svg")
        );
        assert_eq!(
            icon(GUID::zeroed(), "Ultimate Performance"),
            Some("power-rocket.svg")
        );
        assert_eq!(icon(GUID::zeroed(), "My custom plan"), None);
    }
}
