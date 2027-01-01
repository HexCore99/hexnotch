use super::*;
use crate::{
    ui::settings::{text_input::TextInput, update_settings},
    windows::{
        controls::devices::{self, Choice, Target},
        display::FOLLOW_MOUSE,
    },
};
use ::windows::Devices::WiFi::WiFiConnectionStatus;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Display,
    Speaker,
    Mic,
    Wifi,
    Bluetooth,
    Power,
}
impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Display => "Brightness display",
            Self::Speaker => "Sound output",
            Self::Mic => "Microphone",
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
            Self::Power => "Power mode",
        }
    }
    fn settings(self) -> &'static str {
        match self {
            Self::Wifi => "ms-settings:network-wifi",
            Self::Bluetooth => "ms-settings:bluetooth",
            Self::Display => "ms-settings:display",
            Self::Power => "ms-settings:powersleep",
            _ => "ms-settings:sound",
        }
    }
}
struct WifiOperation {
    index: usize,
    disconnect: bool,
    started: Instant,
}

pub(super) struct Picker {
    kind: Kind,
    rows: Vec<Choice>,
    task: Option<Task<()>>,
    discovery: Option<Task<()>>,
    message: Option<&'static str>,
    password: Option<(usize, Entity<TextInput>)>,
    wifi_operation: Option<WifiOperation>,
    scroll: ScrollHandle,
}

impl Notch {
    pub(in crate::ui::notch) fn panel_brightness(&self, cx: &App) -> Option<(String, u8)> {
        let selection = self
            .appearance
            .read(cx)
            .brightness_display
            .as_deref()
            .unwrap_or(FOLLOW_MOUSE);
        let monitor = if selection == FOLLOW_MOUSE {
            placement_monitor(&self.displays, Some(selection), cursor_monitor())
        } else {
            self.displays.iter().find(|d| d.identity() == selection)
        }?;
        self.brightness_control
            .current(monitor, self.displays.len() == 1)
    }

    fn display_rows(&self, cx: &App) -> Vec<Choice> {
        let current = self
            .appearance
            .read(cx)
            .brightness_display
            .as_deref()
            .unwrap_or(FOLLOW_MOUSE);
        let mut rows = vec![Choice {
            name: "Follow mouse".into(),
            status: if current == FOLLOW_MOUSE {
                "Selected"
            } else {
                "Automatic"
            }
            .into(),
            selected: current == FOLLOW_MOUSE,
            target: Target::Display(FOLLOW_MOUSE.into()),
        }];
        for monitor in &self.displays {
            let selected = monitor.identity() == current;
            let reading = self
                .brightness_control
                .current(monitor, self.displays.len() == 1);
            rows.push(Choice {
                name: monitor.label(),
                status: reading.map_or_else(|| "Unavailable".into(), |(_, v)| format!("{v}%")),
                selected,
                target: Target::Display(monitor.identity().to_owned()),
            });
        }
        rows
    }

    pub(super) fn open_picker(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let mut picker = Picker {
            kind,
            rows: vec![],
            task: None,
            discovery: None,
            message: None,
            password: None,
            wifi_operation: None,
            scroll: ScrollHandle::new(),
        };
        if kind == Kind::Display {
            picker.rows = self.display_rows(cx);
        } else {
            let executor = cx.background_executor().clone();
            picker.task = Some(cx.spawn(async move |this, cx| {
                let rows = if kind == Kind::Wifi {
                    devices::networks().await
                } else {
                    executor
                        .spawn(async move {
                            if kind == Kind::Power {
                                native::power::plans()
                            } else if kind == Kind::Bluetooth {
                                devices::bluetooth()
                            } else {
                                devices::audio(kind == Kind::Mic)
                            }
                        })
                        .await
                };
                let _ = this.update(cx, |n, cx| {
                    let Some(p) = &mut n.controls.picker else {
                        return;
                    };
                    p.task = None;
                    match rows {
                        Ok(rows) => {
                            p.rows = rows;
                            if kind == Kind::Bluetooth {
                                p.discovery = Some(cx.spawn(async move |this, cx| {
                                    if let Ok(scan) = devices::nearby() {
                                        let deadline = Instant::now() + Duration::from_secs(20);
                                        while let Some(wait) =
                                            deadline.checked_duration_since(Instant::now())
                                        {
                                            let next = futures_lite::future::race(
                                                async { scan.found.recv().await.ok() },
                                                async {
                                                    cx.background_executor().timer(wait).await;
                                                    None
                                                },
                                            )
                                            .await;
                                            let Some(row) = next else { break };
                                            if this
                                                .update(cx, |n, cx| {
                                                    if let Some(p) = &mut n.controls.picker
                                                        && !p
                                                            .rows
                                                            .iter()
                                                            .any(|r| r.name == row.name)
                                                    {
                                                        p.rows.push(row);
                                                        cx.notify();
                                                    }
                                                })
                                                .is_err()
                                            {
                                                break;
                                            }
                                        }
                                    }
                                    let _ = this.update(cx, |n, cx| {
                                        if let Some(p) = &mut n.controls.picker {
                                            p.discovery = None;
                                            cx.notify()
                                        }
                                    });
                                }));
                            }
                        }
                        Err(error) => {
                            p.message = Some(
                                if kind == Kind::Wifi
                                    && error.code() == ::windows::Win32::Foundation::E_ACCESSDENIED
                                {
                                    "Allow location access in Windows to see Wi-Fi networks."
                                } else if kind == Kind::Power {
                                    "Could not load power plans. Open Windows power settings."
                                } else {
                                    "Could not load devices. Check Windows settings."
                                },
                            )
                        }
                    }
                    cx.notify()
                });
            }));
        }
        self.controls.picker = Some(picker);
        cx.notify()
    }

    fn choose_device(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.controls.picker else {
            return;
        };
        let Some(row) = p.rows.get(index) else { return };
        if p.task.is_some() {
            return;
        }
        let kind = p.kind;
        let target = row.target.clone();
        match &target {
            Target::Display(id) => {
                let selection = (id != FOLLOW_MOUSE).then(|| id.clone());
                if update_settings(&self.appearance, |s| s.brightness_display = selection, cx)
                    .is_err()
                {
                    p.message = Some("Could not save display selection.");
                } else {
                    self.controls.picker = None;
                    self.controls.settle = None;
                    self.controls.brightness = self.panel_brightness(cx);
                }
                cx.notify();
                return;
            }
            Target::Bluetooth => {
                cx.open_url(kind.settings());
                return;
            }
            Target::Network(_, _, true) if p.password.is_none() && !row.selected => {
                let owner = cx.weak_entity();
                let field = cx.new(|cx| {
                    TextInput::new("wifi-password", "Network password", cx)
                        .password()
                        .in_notch(owner)
                });
                self.hotkeys.remember_focus();
                self.keyboard_open = true;
                window.activate_window();
                field.update(cx, |f, cx| f.focus_field(window, cx));
                p.password = Some((index, field));
                p.message = None;
                cx.notify();
                return;
            }
            _ => {}
        }
        let disconnect = row.selected;
        let password = p
            .password
            .as_ref()
            .map(|(_, field)| field.read(cx).value().to_owned());
        if password.as_ref().is_some_and(String::is_empty) {
            p.message = Some("Enter the network password.");
            cx.notify();
            return;
        }
        if p.password.take().is_some() {
            window.blur(cx);
        }
        p.message = None;
        let network_name = row.name.clone();
        let power_plan = match &target {
            Target::PowerScheme(id) => Some(native::power::Plan {
                id: *id,
                name: row.name.clone(),
            }),
            _ => None,
        };
        if kind == Kind::Wifi {
            p.wifi_operation = Some(WifiOperation {
                index,
                disconnect,
                started: Instant::now(),
            });
            p.scroll.scroll_to_item(index);
        }
        let executor = cx.background_executor().clone();
        p.task = Some(cx.spawn(async move |this, cx| {
            let result = match target {
                Target::PowerScheme(guid) => executor
                    .spawn(async move { native::power::select(guid) }).await
                    .map_err(|_| "Could not change power mode. Windows or your administrator may restrict this plan."),
                Target::Pair(device) => {
                    if devices::pair(device).await.unwrap_or(false) {
                        Ok(())
                    } else {
                        Err("Could not pair this device. Try Bluetooth settings.")
                    }
                }
                Target::Endpoint(id) => executor
                    .spawn(async move { devices::switch(&id) })
                    .await
                    .map_err(|_| "Could not switch audio device."),
                Target::SavedNetwork{adapter_id, ..} if disconnect => executor
                    .spawn(async move { devices::disconnect_wifi(adapter_id) }).await
                    .map_err(|_| "Could not disconnect."),
                Target::SavedNetwork{adapter_id, profile, ssid} => {
                    match executor.spawn(async move { devices::connect_saved(adapter_id, &profile, &ssid) }).await {
                        Ok(true) => Ok(()),
                        _ => Err("Could not connect using the saved Windows profile. Try again or check Wi-Fi settings."),
                    }
                }
                Target::Network(adapter, _, _) if disconnect => {
                    let adapter_id=adapter.NetworkAdapter().and_then(|adapter|adapter.NetworkAdapterId());
                    match adapter_id {
                        Ok(id) => executor.spawn(async move { devices::disconnect_wifi(id) }).await.map_err(|_| "Could not disconnect."),
                        Err(_) => Err("Could not disconnect."),
                    }
                }
                Target::Network(adapter, net, _) => {
                    match devices::join(adapter, net, password).await {
                        Ok(WiFiConnectionStatus::Success) => Ok(()),
                        Ok(WiFiConnectionStatus::InvalidCredential) => {
                            Err("Incorrect password. Choose the network to retry.")
                        }
                        _ => Err("Could not connect. Check the network and try again."),
                    }
                }
                _ => return,
            };
            // Refresh in the same picker so the network list and progress row
            // remain visible all the way through a connection or disconnect.
            let refreshed = if result.is_ok() && kind == Kind::Wifi {
                Some(devices::networks().await)
            } else {
                None
            };
            let _ = this.update(cx, |n, cx| {
                if let Err(message) = result {
                    if let Some(p) = &mut n.controls.picker {
                        p.task = None;
                        p.wifi_operation = None;
                        p.message = Some(message);
                        p.scroll.scroll_to_item(index);
                    }
                } else if let Some(refreshed) = refreshed {
                    if let Some(p) = &mut n.controls.picker {
                        p.task = None;
                        p.wifi_operation = None;
                        match refreshed {
                            Ok(rows) => {
                                p.rows = rows;
                                if let Some(index) = p.rows.iter().position(|row| row.name == network_name) {
                                    p.scroll.scroll_to_item(index);
                                }
                            }
                            Err(_) => {
                                p.message = Some("Connection request completed. Refresh to check its status.");
                            }
                        }
                    }
                } else if kind == Kind::Power {
                    n.controls.state.power_mode = power_plan;
                    n.controls.picker = None;
                } else if kind == Kind::Bluetooth {
                    n.open_picker(kind, cx);
                } else {
                    n.controls.picker = None;
                    n.controls.volume = None;
                    n.controls.mic = None;
                }
                cx.notify()
            });
        }));
        cx.notify();
    }

    pub(super) fn picker_panel(
        &self,
        p: &Picker,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.palette;
        let kind = p.kind;
        let busy = p.task.is_some();
        let button = |name: &'static str| {
            div()
                .id(name)
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(t.card))
                .hover(|d| d.bg(rgb(t.hover)))
                .cursor_pointer()
                .h(px(26.))
                .px(px(12.))
                .child(name)
        };
        let mut body = div()
            .flex()
            .flex_col()
            .w(px(width))
            .h(px(height))
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(rgb(t.ink()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .flex_none()
                    .child(button("Back").on_press(cx.listener(|n, _, w, cx| {
                        if let Some(p) = &mut n.controls.picker
                            && p.password.take().is_some()
                        {
                            w.blur(cx);
                            p.message = None;
                        } else {
                            n.controls.picker = None;
                        }
                        cx.notify();
                    })))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(14.))
                            .child(kind.title()),
                    )
                    .when(!busy && p.password.is_none(), |d| {
                        d.child(
                            button("Refresh")
                                .on_press(cx.listener(move |n, _, _, cx| n.open_picker(kind, cx))),
                        )
                    })
                    .child(
                        button("Settings").on_press(move |_, _, cx| cx.open_url(kind.settings())),
                    ),
            );
        if let Some(message) = p.message {
            body = body.child(div().text_color(rgb(t.warning())).child(message))
        }
        if let Some((index, field)) = &p.password {
            let index = *index;
            return body.child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(8.))
                    .flex_1()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(p.rows[index].name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(field.clone()))
                            .child(
                                button("Connect")
                                    .bg(rgb(t.accent()))
                                    .text_color(rgb(t.on_accent()))
                                    .on_press(cx.listener(move |n, _, w, cx| {
                                        n.choose_device(index, w, cx)
                                    })),
                            ),
                    )
                    .capture_key_down(cx.listener(move |n, e: &KeyDownEvent, w, cx| {
                        if e.keystroke.key == "enter" {
                            cx.stop_propagation();
                            n.choose_device(index, w, cx)
                        }
                    })),
            );
        }
        if (busy && p.wifi_operation.is_none()) || p.rows.is_empty() {
            let text = if busy {
                if p.rows.is_empty() {
                    "Loading…"
                } else {
                    "Applying…"
                }
            } else if p.message.is_some() {
                ""
            } else if kind == Kind::Wifi {
                "No networks found. Check that Wi-Fi is on."
            } else if kind == Kind::Power {
                "No power plans found. Open Windows power settings."
            } else if p.discovery.is_some() {
                "Searching nearby…"
            } else {
                "No devices found."
            };
            return body.child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .text_color(rgb(t.muted()))
                    .child(text),
            );
        }
        body.child(
            div()
                .id(("device-rows", kind as usize))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&p.scroll)
                .children(p.rows.iter().enumerate().map(|(i, r)| {
                    let power_style = match &r.target {
                        Target::PowerScheme(id) => power_appearance(&native::power::Plan {
                            id: *id,
                            name: r.name.clone(),
                        }),
                        _ => None,
                    };
                    let (icon, color, light, dark) =
                        power_style.unwrap_or(("battery.svg", t.accent(), t.selected, t.selected));
                    let power_selected = kind == Kind::Power && r.selected;
                    let face = if power_selected {
                        if t.light() { light } else { dark }
                    } else if r.selected {
                        t.selected
                    } else {
                        t.card
                    };
                    let operation = p.wifi_operation.as_ref().filter(|op| op.index == i);
                    let status = if let Some(operation) = operation {
                        if operation.disconnect {
                            "Disconnecting…".into()
                        } else {
                            "Connecting…".into()
                        }
                    } else if kind == Kind::Wifi && r.selected {
                        "Connected · Disconnect".into()
                    } else {
                        r.status.clone()
                    };
                    div()
                        .id(("device", i))
                        .h(px(35.))
                        .px(px(12.))
                        .mb(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .rounded_lg()
                        .bg(rgb(face))
                        .when(kind == Kind::Power, |row| {
                            row.border_1()
                                .border_color(rgb(if power_selected { color } else { face }))
                                .child(
                                    div()
                                        .size(px(25.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .bg(rgb(color))
                                        .child(t.icon(icon, 14.).text_color(rgb(0xffffff))),
                                )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(r.name.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_color(rgb(if power_selected { color } else { t.muted() }))
                                .when(power_selected, |status| status.child("✓"))
                                .when_some(operation, |d, op| {
                                    d.child(connection_spinner(op.started, t.accent()))
                                })
                                .child(status),
                        )
                        .when(!busy, |d| {
                            d.cursor_pointer()
                                .hover(move |d| {
                                    d.bg(rgb(if power_selected { face } else { t.hover }))
                                })
                                .on_press(cx.listener(move |n, _, w, cx| n.choose_device(i, w, cx)))
                        })
                })),
        )
    }
}

// A small, theme-aware spinner. It schedules frames only while the active
// operation row is rendered and stays static when reduced motion is enabled.
fn connection_spinner(started: Instant, color: u32) -> impl IntoElement {
    const DOTS: usize = 8;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let step = if cx.reduce_motion() {
                0
            } else {
                window.request_animation_frame();
                (started.elapsed().as_secs_f32() * 12.) as usize % DOTS
            };
            for i in 0..DOTS {
                let angle = i as f32 * std::f32::consts::TAU / DOTS as f32;
                let radius = px(4.5);
                let center = bounds.center();
                let origin = point(
                    center.x + radius * angle.cos() - px(1.25),
                    center.y + radius * angle.sin() - px(1.25),
                );
                let alpha = 45 + (DOTS - (step + DOTS - i) % DOTS) as u32 * 26;
                window.paint_quad(
                    fill(
                        Bounds::new(origin, size(px(2.5), px(2.5))),
                        rgba(color << 8 | alpha),
                    )
                    .corner_radii(px(1.25)),
                );
            }
        },
    )
    .size(px(13.))
}
