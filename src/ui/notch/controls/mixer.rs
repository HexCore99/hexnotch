use super::*;
use crate::windows::audio::mixer::{self as native, App, Change, Key};

pub(super) struct Mixer {
    apps: Vec<App>,
    commands: Option<std::sync::mpsc::Sender<(Key, Change)>>,
    _watch: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    selected: Option<Key>,
    drag: Option<(Key, Bounds<Pixels>)>,
    settle: Option<Instant>,
    error: Option<&'static str>,
    loaded: bool,
}

fn level_at(x: Pixels, bounds: Bounds<Pixels>) -> u8 {
    (f32::from(x - bounds.origin.x) / f32::from(bounds.size.width).max(1.) * 100.)
        .clamp(0., 100.)
        .round() as u8
}

impl Notch {
    pub(super) fn open_mixer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        self.hotkeys.remember_focus();
        self.keyboard_open = true;
        window.activate_window();
        focus.focus(window, cx);
        let mut mixer = Mixer {
            apps: Vec::new(),
            commands: None,
            _watch: None,
            scroll: UniformListScrollHandle::new(),
            focus,
            selected: None,
            drag: None,
            settle: None,
            error: None,
            loaded: false,
        };
        match native::start() {
            Ok(worker) => {
                mixer.commands = Some(worker.commands);
                mixer._watch = Some(cx.spawn(async move |this, cx| {
                    while let Ok(snapshot) = worker.updates.recv().await {
                        if this
                            .update(cx, |n, cx| {
                                let Some(m) = &mut n.controls.mixer else {
                                    return;
                                };
                                // Keep the local thumb stable until the worker has applied the drag.
                                if m.drag.is_some() || m.settle.is_some_and(|t| t > Instant::now())
                                {
                                    return;
                                }
                                if m.loaded && m.apps == snapshot.apps && m.error == snapshot.error
                                {
                                    return;
                                }
                                m.loaded = true;
                                m.apps = snapshot.apps;
                                m.error = snapshot.error;
                                if !m.apps.iter().any(|a| Some(&a.key) == m.selected.as_ref()) {
                                    m.selected = m.apps.first().map(|a| a.key.clone());
                                }
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
            Err(_) => {
                mixer.loaded = true;
                mixer.error = Some("Could not start the volume mixer.");
            }
        }
        self.controls.picker = None;
        self.controls.mixer = Some(mixer);
        cx.notify();
    }

    fn change_app(&mut self, key: Key, change: Change, cx: &mut Context<Self>) {
        let Some(m) = &mut self.controls.mixer else {
            return;
        };
        let Some(app) = m.apps.iter_mut().find(|a| a.key == key) else {
            return;
        };
        let unchanged = match change {
            Change::Level(v) => {
                let same = app.percent == v && !app.mixed_volume;
                app.percent = v;
                app.mixed_volume = false;
                same
            }
            Change::Mute(v) => {
                let same = app.muted == v && !app.mixed_mute;
                app.muted = v;
                app.mixed_mute = false;
                same
            }
        };
        if m.selected.as_ref() != Some(&key) {
            m.selected = Some(key.clone());
        } else if unchanged {
            return;
        }
        if !unchanged {
            m.error = None;
            if m.commands
                .as_ref()
                .is_none_or(|s| s.send((key, change)).is_err())
            {
                m.error = Some("Audio mixer disconnected. Go back and reopen it.");
            }
            m.settle = Some(Instant::now() + native::SETTLE);
        }
        cx.notify();
    }

    fn mixer_drag(&mut self, x: Pixels, end: bool, cx: &mut Context<Self>) {
        let Some(m) = &mut self.controls.mixer else {
            return;
        };
        let Some((key, bounds)) = m.drag.clone() else {
            return;
        };
        if end {
            m.drag = None;
        }
        self.change_app(key, Change::Level(level_at(x, bounds)), cx);
    }

    pub(super) fn mixer_panel(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let m = self.controls.mixer.as_ref().unwrap();
        let t = self.palette;
        let button = move |id: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .bg(rgb(t.card))
                .hover(|d| d.bg(rgb(t.hover)))
                .cursor_pointer()
        };
        let motion = cx.listener(|n, e: &MouseMoveEvent, _, cx| {
            n.mixer_drag(
                e.position.x,
                e.pressed_button != Some(MouseButton::Left),
                cx,
            );
        });
        let release = cx.listener(|n, e: &MouseUpEvent, _, cx| {
            if e.button == MouseButton::Left {
                n.mixer_drag(e.position.x, true, cx);
            }
        });
        div()
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(rgb(t.ink()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_none()
                    .child(button("mixer-back").child("Back").on_press(cx.listener(
                        |n, _, w, cx| {
                            n.controls.mixer = None;
                            w.blur(cx);
                            cx.notify();
                        },
                    )))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(14.))
                            .child("App volume"),
                    )
                    .child(
                        button("mixer-settings")
                            .child("Settings")
                            .on_press(|_, _, cx| cx.open_url("ms-settings:apps-volume")),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(t.muted()))
                    .child("↑↓ Select · ←→ Volume · Space Mute"),
            )
            .when_some(m.error, |d, error| {
                d.child(div().text_color(rgb(t.warning())).child(error))
            })
            .when(m.apps.is_empty(), |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(t.muted()))
                        .child(if m.loaded {
                            "Play audio in an app to see it here."
                        } else {
                            "Loading audio apps…"
                        }),
                )
            })
            .when(!m.apps.is_empty(), |d| {
                let notch = cx.entity();
                let rows = uniform_list("mixer-apps", m.apps.len(), move |range, window, cx| {
                    let Some(m) = &notch.read(cx).controls.mixer else {
                        return Vec::new();
                    };
                    m.apps[range]
                        .iter()
                        .map(|app| {
                            let key = &app.key;
                            let mute_key = key.clone();
                            let drag_key = key.clone();
                            let muted = app.muted;
                            let bounds = Rc::new(Cell::new(Bounds::default()));
                            let painted = bounds.clone();
                            let selected = m.selected.as_ref() == Some(key);
                            let row = div()
                                .id(key.row_id())
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .p(px(8.))
                                .w_full()
                                .rounded_lg()
                                .border_1()
                                .border_color(rgb(if selected { t.accent() } else { t.border }))
                                .bg(rgb(t.card))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(app.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_color(rgb(t.muted()))
                                                        .child(format!("{}%", app.percent)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(rgb(t.muted()))
                                                .truncate()
                                                .child(app.output.clone()),
                                        )
                                        .child(
                                            div()
                                                .id("mixer-slider")
                                                .relative()
                                                .h(px(20.))
                                                .w_full()
                                                .cursor_pointer()
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .top(px(8.))
                                                        .w_full()
                                                        .h(px(4.))
                                                        .rounded_full()
                                                        .bg(rgb(t.control))
                                                        .child(
                                                            div()
                                                                .h_full()
                                                                .w(relative(
                                                                    f32::from(app.percent) / 100.,
                                                                ))
                                                                .rounded_full()
                                                                .bg(rgb(t.accent())),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .top(px(4.))
                                                        .left(relative(
                                                            f32::from(app.percent) / 100.,
                                                        ))
                                                        .ml(px(-5.))
                                                        .size(px(12.))
                                                        .rounded_full()
                                                        .bg(rgb(t.ink())),
                                                )
                                                .child(
                                                    canvas(
                                                        move |b, _, _| painted.set(b),
                                                        |_, _, _, _| {},
                                                    )
                                                    .absolute()
                                                    .inset_0(),
                                                )
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    window.listener_for(
                                                        &notch,
                                                        move |n, e: &MouseDownEvent, w, cx| {
                                                            cx.stop_propagation();
                                                            if let Some(m) = &mut n.controls.mixer {
                                                                m.focus.focus(w, cx);
                                                                m.drag = Some((
                                                                    drag_key.clone(),
                                                                    bounds.get(),
                                                                ));
                                                            }
                                                            n.mixer_drag(e.position.x, false, cx);
                                                        },
                                                    ),
                                                ),
                                        ),
                                )
                                .child(
                                    button("app-mute")
                                        .w(px(78.))
                                        .flex_none()
                                        .child(t.icon(
                                            if muted {
                                                "volume-mute.svg"
                                            } else {
                                                "volume-high.svg"
                                            },
                                            17.,
                                        ))
                                        .child(if muted { "Unmute" } else { "Mute" })
                                        .on_press(window.listener_for(
                                            &notch,
                                            move |n, _, _, cx| {
                                                n.change_app(
                                                    mute_key.clone(),
                                                    Change::Mute(!muted),
                                                    cx,
                                                )
                                            },
                                        )),
                                );
                            div().w_full().pb(px(5.)).child(row)
                        })
                        .collect()
                });
                d.child(rows.flex_1().min_h_0().track_scroll(&m.scroll))
            })
            .child(
                div()
                    .id("mixer-keys")
                    .track_focus(&m.focus)
                    .on_key_down(cx.listener(|n, e: &KeyDownEvent, w, cx| {
                        let Some(m) = &mut n.controls.mixer else {
                            return;
                        };
                        let index = m
                            .apps
                            .iter()
                            .position(|a| Some(&a.key) == m.selected.as_ref())
                            .unwrap_or(0);
                        match e.keystroke.key.as_str() {
                            "escape" => {
                                n.controls.mixer = None;
                                w.blur(cx);
                            }
                            "up" | "down" if !m.apps.is_empty() => {
                                let next = if e.keystroke.key == "up" {
                                    index.saturating_sub(1)
                                } else {
                                    (index + 1).min(m.apps.len() - 1)
                                };
                                m.selected = Some(m.apps[next].key.clone());
                                m.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
                            }
                            "left" | "right" | "space" if !m.apps.is_empty() => {
                                let app = &m.apps[index];
                                let change = match e.keystroke.key.as_str() {
                                    "space" => Change::Mute(!app.muted),
                                    "left" => Change::Level(app.percent.saturating_sub(5)),
                                    _ => Change::Level((app.percent + 5).min(100)),
                                };
                                let key = app.key.clone();
                                n.change_app(key, change, cx);
                            }
                            _ => return,
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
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
                .size(px(0.)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::level_at;
    use gpui::{Bounds, point, px, size};
    #[test]
    fn app_slider_clamps_coordinates() {
        let bounds = Bounds::new(point(px(80.), px(0.)), size(px(200.), px(20.)));
        for (x, expected) in [(0., 0), (80., 0), (180., 50), (280., 100), (400., 100)] {
            assert_eq!(level_at(px(x), bounds), expected);
        }
    }
}
