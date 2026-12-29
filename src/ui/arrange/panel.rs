use super::drag::{COLS, HEIGHT, PICKER_HEIGHT, SWAP, TILE, TOP, WIDTH, panel_origin};
use super::*;
use crate::ui::button::PressFeedback;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum View {
    Closed,
    Preview,
    Home,
    Saved,
    Manual(String),
    Restore,
}

impl View {
    fn height(&self) -> f32 {
        if *self == Self::Saved { 98. } else { 320. }
    }
}

pub(super) struct Panel {
    manager: Entity<Manager>,
    thumbnails: Vec<native::Thumbnail>,
    started: Instant,
}

impl Manager {
    pub(super) fn hide(&mut self, cx: &mut Context<Self>) {
        let visible = self.showing();
        native::clear_panel();
        self.generation += 1;
        self.view = View::Closed;
        if visible && let Some(handle) = self.panel {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |p, w, _| {
                    p.thumbnails.clear();
                    native::hide_popup(w);
                });
            });
        }
    }
    pub(super) fn discard_panel(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.panel.take() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, w, _| w.remove_window());
            });
        }
    }

    // GPUI builds a renderer for every HWND. Keep one hidden, small panel
    // while enabled, and reuse it for the preview and interactive views.
    pub(super) fn prepare_panel(&self, cx: &mut Context<Self>) {
        if self.panel.is_some() {
            return;
        }
        let manager = cx.entity();
        cx.defer(move |cx| {
            if manager.read(cx).watch.is_none() || manager.read(cx).panel.is_some() {
                return;
            }
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(WIDTH), px(320.)), cx)),
                kind: WindowKind::PopUp,
                titlebar: None,
                focus: false,
                show: false,
                is_resizable: false,
                is_minimizable: false,
                is_movable: false,
                inactive_frame_interval: None,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let handle = cx.open_window(options, |w, cx| {
                w.set_window_title("HexNotch · Window Manager");
                let id = w.window_handle().window_id();
                cx.new(|cx| {
                    cx.on_release(move |panel: &mut Panel, cx| {
                        let weak = panel.manager.downgrade();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |m, cx| {
                                if m.panel.is_some_and(|h| h.window_id() == id) {
                                    m.panel = None;
                                    m.close(cx);
                                }
                            });
                        });
                    })
                    .detach();
                    cx.observe(&manager, |_, owner, cx| {
                        if owner.read(cx).showing() {
                            cx.notify()
                        }
                    })
                    .detach();
                    Panel {
                        manager: manager.clone(),
                        thumbnails: vec![],
                        started: Instant::now(),
                    }
                })
            });
            manager.update(cx, |m, cx| match handle {
                Ok(handle) => m.panel = Some(handle),
                Err(e) => {
                    m.close(cx);
                    m.watch = None;
                    m.snap_ok = m.snap.sync(false);
                    crate::diagnostic_error!("Window picker failed: {e}");
                }
            });
        });
    }
    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        self.hide(cx);
        self.restore = None;
        if let Some(resize) = self.drag.take().and_then(|d| d.resize) {
            resize.cancel()
        }
        self.tracking = None;
    }
    pub(super) fn show(&mut self, view: View, cx: &mut Context<Self>) {
        self.hide(cx);
        self.page = 0;
        let preview = view == View::Preview;
        let screen = if preview {
            self.drag.as_ref().and_then(|d| self.screen(&d.screen))
        } else {
            self.pointer_screen()
        };
        let Some(screen) = screen.cloned() else {
            return;
        };
        let a = self.settings.read(cx);
        let scale = screen.scale();
        let height = view.height();
        let origin = panel_origin(&screen, a, height);
        let x = screen.bounds.x + (f32::from(origin.x) * scale).round() as i32;
        let y = screen.bounds.y + (f32::from(origin.y) * scale).round() as i32;
        let rect = if preview {
            screen.bounds
        } else {
            Rect {
                x,
                y,
                r: x + (WIDTH * scale).round() as i32,
                b: y + (height * scale).round() as i32,
            }
        };
        self.view = view;
        self.prepare_panel(cx);
        let generation = self.generation;
        let manager = cx.entity();
        cx.defer(move |cx| {
            let m = manager.read(cx);
            if m.generation != generation {
                return;
            }
            let Some(handle) = m.panel else { return };
            if handle
                .update(cx, |p, w, cx| {
                    p.started = Instant::now();
                    native::popup(w, rect, preview);
                    w.bounds_changed(cx);
                    cx.notify();
                })
                .is_err()
            {
                manager.update(cx, |m, cx| {
                    m.panel = None;
                    m.close(cx)
                });
            }
        });
        if self.view == View::Saved {
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = weak.update(cx, |m, cx| {
                    if m.generation == generation {
                        m.hide(cx)
                    }
                });
            })
            .detach()
        }
    }
    fn fill(&mut self, key: Key, cx: &mut Context<Self>) {
        let View::Manual(id) = self.view.clone() else {
            return;
        };
        let Some(g) = self.groups.get_mut(&id) else {
            return;
        };
        if let Some(i) = g.slots.iter().position(Vec::is_empty) {
            g.slots[i].push(key);
            self.detached.remove(&key);
        }
        let done = g.slots.iter().all(|s| !s.is_empty())
            || self
                .apps
                .iter()
                .all(|a| a.screen != id || g.find(a.key).is_some());
        self.place(&id, false);
        self.page = 0;
        if done {
            if self.save.is_some() || !self.message.is_empty() {
                self.show(View::Saved, cx)
            } else {
                self.close(cx)
            }
        } else {
            cx.notify()
        }
    }
}
fn zone(z: Rect, w: f32, h: f32, pad: f32) -> Div {
    let f = UNIT as f32;
    div()
        .absolute()
        .left(px(w * z.x as f32 / f + pad))
        .top(px(h * z.y as f32 / f + pad))
        .w(px((w * z.width() as f32 / f - 2. * pad).max(1.)))
        .h(px((h * z.height() as f32 / f - 2. * pad).max(1.)))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
}
pub(in crate::ui) fn miniature(
    l: &Layout,
    selected: Option<usize>,
    w: f32,
    h: f32,
    color: u32,
    accent: u32,
) -> Div {
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .children(l.zones.iter().enumerate().map(|(i, &z)| {
            let chosen = Some(i) == selected;
            zone(z, w, h, 1.5)
                .rounded(px(4.))
                .bg(rgba(
                    (if chosen { accent } else { color }) << 8
                        | if chosen {
                            255
                        } else if l.free {
                            110
                        } else {
                            150
                        },
                ))
                .when(chosen, |d| d.border_2().border_color(rgb(accent)))
        }))
}
fn preview(m: &Manager, d: &Drag, p: Palette, cx: &App) -> Div {
    let Some(s) = m.screen(&d.screen) else {
        return div();
    };
    let a = m.settings.read(cx);
    let scale = s.scale();
    let mut root = div()
        .w(px(s.bounds.width() as f32 / scale))
        .h(px(s.bounds.height() as f32 / scale))
        .flex_none()
        .relative()
        .text_size(px(12.))
        .text_color(rgb(p.ink()));
    let mut caption = "Choose a zone".to_owned();
    let mut chips = div()
        .absolute()
        .left(px(10.))
        .top(px(SWAP))
        .flex()
        .w(px(480.))
        .h(px(44.))
        .items_center();
    if let Some((index, selected)) = d.selected {
        let area = s.work;
        let plan = d.plan(area);
        let (layout, assignments) = plan
            .as_ref()
            .map(|(l, slots)| (l, slots))
            .unwrap_or((&d.layouts[index], &d.assignments));
        let z = layout.zones[selected];
        caption = format!(
            "{}   ·   {}% × {}%",
            layout.name,
            z.width() / 100,
            z.height() / 100
        );
        if plan.is_none() {
            caption = "This app needs a larger zone".into();
        }
        let mut desktop = div()
            .absolute()
            .left(px((area.x - s.bounds.x) as f32 / scale))
            .top(px((area.y - s.bounds.y) as f32 / scale));
        for (i, &r) in layout.zones.iter().enumerate() {
            let label = assignments[i]
                .and_then(|k| m.app(k))
                .map(AppWindow::label)
                .unwrap_or_else(|| format!("Zone {}", i + 1));
            let active = i == selected;
            let color = if active { p.accent() } else { p.ink() };
            desktop = desktop.child(
                zone(
                    r,
                    area.width() as f32 / scale,
                    area.height() as f32 / scale,
                    5.,
                )
                .rounded_xl()
                .border_2()
                .border_color(rgba(color << 8 | 185))
                .bg(rgba(color << 8 | if active { 60 } else { 22 }))
                .child(
                    div()
                        .px(px(16.))
                        .py(px(8.))
                        .rounded_full()
                        .bg(rgb(p.color()))
                        .child(label.clone()),
                ),
            );
            chips = chips.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .mx(px(2.))
                    .py(px(7.))
                    .rounded_md()
                    .text_center()
                    .truncate()
                    .bg(rgb(if active { p.selected } else { p.control }))
                    .child(if layout.zones.len() > 5 {
                        (i + 1).to_string()
                    } else if layout.free {
                        format!("{}  {label}", i + 1)
                    } else {
                        label
                    }),
            );
        }
        root = root.child(desktop);
    }
    let origin = panel_origin(s, a, PICKER_HEIGHT);
    let mut picker = div()
        .absolute()
        .top(origin.y)
        .left(origin.x)
        .w(px(WIDTH))
        .h(px(PICKER_HEIGHT))
        .map(|d| crate::ui::notch::round_notch(d, px(22.), a.notch_edge, a.layout.floating))
        .bg(rgba(p.fill()))
        .shadow_lg()
        .child(
            div()
                .absolute()
                .top(px(8.))
                .w_full()
                .text_center()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(caption),
        );
    for (col, layout) in d.layouts.iter().enumerate().skip(d.page * COLS).take(COLS) {
        let selected = d.selected.filter(|(n, _)| *n == col).map(|(_, n)| n);
        picker = picker.child(
            div()
                .absolute()
                .top(px(TOP))
                .left(px(30. + (col % COLS) as f32 * 88.))
                .w(px(TILE))
                .child(miniature(
                    layout,
                    selected,
                    TILE,
                    HEIGHT,
                    p.muted(),
                    p.accent(),
                ))
                .child(
                    div()
                        .text_center()
                        .text_size(px(11.))
                        .truncate()
                        .child(layout.name.clone()),
                ),
        );
    }
    if d.layouts.len() > COLS {
        for (x, label) in [(7., "‹"), (478., "›")] {
            picker = picker.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(45.))
                    .text_size(px(22.))
                    .text_color(rgb(crate::icons::color("arrow-right.svg", p.light())))
                    .child(label),
            )
        }
    }
    let hint = if d.layout().is_some_and(|l| l.free) {
        "Hover the left edge of a chip to target a zone · Hold over an app to swap"
    } else if m.options.mode != Mode::Manual {
        "Scroll or Shift + drag to resize   ·   Hover an app below to swap"
    } else {
        "Scroll or Shift + drag to resize   ·   Esc to cancel"
    };
    root.child(
        picker
            .child(
                div()
                    .absolute()
                    .top(px(111.))
                    .w_full()
                    .text_center()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted()))
                    .child(hint),
            )
            .child(chips),
    )
}

#[derive(Clone)]
pub(in crate::ui) struct LayoutDrag(pub usize, pub String);

impl Render for LayoutDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(160.))
            .px(px(12.))
            .py(px(6.))
            .rounded_md()
            .bg(rgb(0x354965))
            .text_color(rgb(0xffffff))
            .text_size(px(12.))
            .truncate()
            .child(self.1.clone())
    }
}

pub(in crate::ui) fn layout_card(l: &Layout, i: usize, ink: u32, accent: u32) -> Stateful<Div> {
    div()
        .id(("wm-layout", i))
        .p(px(5.))
        .rounded_md()
        .border_1()
        .border_color(transparent_black())
        .cursor(CursorStyle::OpenHand)
        .on_drag(LayoutDrag(i, l.name.clone()), |item, _, _, cx| {
            cx.new(|_| item.clone())
        })
        .drag_over::<LayoutDrag>(move |s, drag, _, _| {
            if drag.0 != i {
                s.border_color(rgb(accent))
            } else {
                s
            }
        })
        .child(miniature(l, None, 67., 37., ink, accent))
        .child(
            div()
                .w(px(67.))
                .text_center()
                .truncate()
                .text_size(px(11.))
                .child(l.name.clone()),
        )
}

impl Panel {
    fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        p: Palette,
        action: impl Fn(&mut Manager, &mut Context<Manager>) + 'static,
    ) -> Stateful<Div> {
        let manager = self.manager.clone();
        div()
            .id(id)
            .flex_none()
            .px(px(11.))
            .h(px(28.))
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.control))
            .hover(move |d| d.bg(rgb(p.hover)))
            .cursor_pointer()
            .child(label.into())
            .on_press(move |_, _, cx| manager.update(cx, |m, cx| action(m, cx)))
    }
    fn app_row(
        &self,
        a: &AppWindow,
        p: Palette,
        cx: &Context<Self>,
        choose: bool,
    ) -> Stateful<Div> {
        let k = a.key;
        let mut row = div()
            .id(("app", k.id as usize))
            .w_full()
            .h(px(35.))
            .flex_none()
            .px(px(10.))
            .rounded_md()
            .flex()
            .items_center()
            .gap(px(9.))
            .bg(rgb(p.card))
            .hover(move |d| d.bg(rgb(p.hover)))
            .cursor_pointer();
        if let Some(icon) = self.manager.read(cx).icons.get(&a.path) {
            row = row.child(img(icon.clone()).size(px(18.)))
        }
        row.child(div().flex_1().truncate().child(a.title.clone()))
            .on_press(cx.listener(move |this, _, _, cx| {
                this.manager.update(cx, |m, cx| {
                    if choose {
                        m.choose(Some(k), cx)
                    } else if native::activate(k) {
                        m.close(cx)
                    } else {
                        m.message = "Could not activate this window.".into();
                        cx.notify()
                    }
                });
            }))
    }
    fn home(&self, m: &Manager, p: Palette, cx: &Context<Self>) -> Div {
        let mut list = div()
            .id("wm-home")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(5.));
        let mut cards = div().flex().flex_none().flex_wrap().gap(px(7.));
        for (i, l) in m.options.choices().iter().enumerate() {
            cards = cards.child(
                layout_card(l, i, p.ink(), p.accent())
                    .bg(rgb(p.control))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .on_drop(cx.listener(move |this, item: &LayoutDrag, _, cx| {
                        if item.0 == i {
                            return;
                        }
                        this.manager.update(cx, |m, cx| {
                            if update_settings(
                                &m.settings,
                                |a| a.arranger.swap_layouts(item.0, i),
                                cx,
                            )
                            .is_err()
                            {
                                m.message = "Could not save layout order.".into();
                                cx.notify();
                            }
                        })
                    })),
            );
        }
        list = list
            .child(
                div()
                    .text_color(rgb(p.muted()))
                    .child("Drag layouts to swap their order in the notch"),
            )
            .child(cards);
        if !m.options.workspaces.is_empty() {
            list = list.child(div().text_color(rgb(p.muted())).child("Workspaces"));
            for (i, workspace) in m.options.workspaces.iter().enumerate() {
                let ws = workspace.clone();
                list = list.child(
                    self.button(("ws", i), ws.name.clone(), p, move |m, cx| {
                        m.start_restore(ws.clone(), cx)
                    })
                    .w_full()
                    .overflow_hidden(),
                );
            }
        }
        let mut stacks = 0;
        for (name, g) in &m.groups {
            for (i, slot) in g.slots.iter().enumerate().filter(|(_, s)| s.len() > 1) {
                stacks += 1;
                let display = m
                    .screen(name)
                    .map(|s| s.monitor.label())
                    .unwrap_or_default();
                list = list.child(
                    div()
                        .mt(px(6.))
                        .text_color(rgb(p.muted()))
                        .child(format!("{display}   ·   Zone {}", i + 1)),
                );
                for a in slot.iter().filter_map(|k| m.app(*k)) {
                    list = list.child(self.app_row(a, p, cx, false))
                }
            }
        }
        if stacks == 0 {
            list =
                list.child(div().mt(px(12.)).text_color(rgb(p.muted())).child(
                    "Drag a window to the notch to arrange it. Stacked windows appear here.",
                ));
        }
        if m.options.workspaces.is_empty() {
            list = list.child(
                div()
                    .text_color(rgb(p.muted()))
                    .child("Save your first workspace in Settings → Window Manager."),
            );
        }
        div().flex_1().min_h_0().flex().flex_col().child(list)
    }
    fn manual(&mut self, m: &Manager, id: &str, p: Palette, w: &Window, cx: &Context<Self>) -> Div {
        let Some(g) = m.groups.get(id) else {
            return div();
        };
        let items: Vec<_> = m
            .apps
            .iter()
            .filter(|a| a.screen == id && g.find(a.key).is_none())
            .collect();
        let pages = items.len().div_ceil(6).max(1);
        let index = g.slots.iter().position(Vec::is_empty);
        let mut root = div().relative().flex_1().child(
            div()
                .flex()
                .gap(px(10.))
                .items_center()
                .child(miniature(&g.layout, index, 52., 28., p.muted(), p.accent()))
                .child(if items.is_empty() {
                    "No more windows on this display".into()
                } else {
                    format!("Choose a window for zone {}", index.unwrap_or_default() + 1)
                }),
        );
        for (i, a) in items.into_iter().skip(6 * m.page).take(6).enumerate() {
            let x = (i % 3) as f32 * 156.;
            let y = 36. + (i / 3) as f32 * 86.;
            let k = a.key;
            let scale = w.scale_factor();
            let l = ((x + 22.) * scale) as i32;
            let t = ((y + if m.message.is_empty() { 60. } else { 90. }) * scale) as i32;
            if let Some(thumb) = native::Thumbnail::new(
                w,
                k,
                Rect {
                    x: l,
                    y: t,
                    r: l + (138. * scale) as i32,
                    b: t + (48. * scale) as i32,
                },
            ) {
                self.thumbnails.push(thumb)
            }
            root = root.child(
                div()
                    .id(("candidate", i))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(148.))
                    .h(px(80.))
                    .rounded_md()
                    .bg(rgb(p.card))
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .cursor_pointer()
                    .pt(px(56.))
                    .px(px(5.))
                    .text_size(px(11.))
                    .truncate()
                    .child(a.title.clone())
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.manager.update(cx, |m, cx| m.fill(k, cx))
                    })),
            );
        }
        if pages > 1 {
            root = root.child(
                self.button(
                    "more",
                    format!("More  {}/{}", m.page + 1, pages),
                    p,
                    move |m, cx| {
                        m.page = (m.page + 1) % pages;
                        cx.notify()
                    },
                )
                .absolute()
                .right(px(0.))
                .top(px(0.)),
            )
        }
        root
    }
    fn restore(&self, m: &Manager, r: &Restore, p: Palette, cx: &Context<Self>) -> Div {
        let mut body = div().flex().flex_col().flex_1().min_h_0().gap(px(8.));
        if let Some((index, choices)) = &r.pending {
            let title = r
                .workspace
                .screens
                .iter()
                .flat_map(|s| &s.apps)
                .nth(*index)
                .map(|a| a.title.clone())
                .unwrap_or_default();
            return body
                .child(
                    div()
                        .truncate()
                        .child(format!("Choose a match for {title}")),
                )
                .child(
                    div()
                        .id("match-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(
                            choices
                                .iter()
                                .filter_map(|k| m.app(*k))
                                .map(|a| self.app_row(a, p, cx, true)),
                        ),
                )
                .child(self.button("skip", "Skip this window", p, |m, cx| m.choose(None, cx)));
        }
        if r.waiting {
            return body.child("Opening missing apps…");
        }
        body = body.child("A display is missing. Preview the temporary layout below.");
        body = body.child(
            div()
                .id("preview-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(r.preview.iter().map(|(id, l, names)| {
                    let label = m.screen(id).map(|s| s.monitor.label()).unwrap_or_default();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .mb(px(10.))
                        .child(
                            miniature(l, None, 155., 90., p.muted(), p.accent()).children(
                                l.zones.iter().enumerate().map(|(i, z)| {
                                    zone(*z, 155., 90., 0.)
                                        .text_size(px(11.))
                                        .child((i + 1).to_string())
                                }),
                            ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .child(div().child(label))
                                .child(div().text_color(rgb(p.muted())).child(names.join(" · "))),
                        )
                })),
        );
        body.child(
            self.button("confirm", "Apply temporary layout", p, |m, cx| {
                m.choose(None, cx)
            }),
        )
    }
}

impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.thumbnails.clear();
        let entity = self.manager.clone();
        let m = entity.read(cx);
        let settings = m.settings.read(cx);
        let p = Palette::from(settings.background);
        if m.view == View::Preview {
            return m
                .drag
                .as_ref()
                .map(|d| preview(m, d, p, cx))
                .unwrap_or_else(div);
        }
        let header = match m.view {
            View::Closed => return div(),
            View::Manual(..) => "Fill remaining zones",
            View::Restore => "Restore workspace",
            View::Saved => "Window layout",
            _ => "Window Manager",
        };
        let mut actions = div().flex().gap(px(6.));
        if m.save.is_some() && m.view != View::Restore {
            actions = actions.child(
                self.button("save", "Save Changes", p, Manager::save_layout)
                    .text_color(rgb(p.accent())),
            );
        }
        actions = actions.child(self.button(
            "close",
            if m.view == View::Restore {
                "Cancel"
            } else {
                "Done"
            },
            p,
            Manager::close,
        ));
        let mut root = div()
            .w(px(WIDTH))
            .h(px(m.view.height()))
            .flex_none()
            .overflow_hidden()
            .map(|d| {
                crate::ui::notch::round_notch(
                    d,
                    px(22.),
                    settings.notch_edge,
                    settings.layout.floating,
                )
            })
            .bg(rgba(p.fill()))
            .text_color(rgb(p.ink()))
            .text_size(px(13.))
            .flex()
            .flex_col()
            .px(px(18.))
            .pt(px(14.))
            .pb(px(14.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .h(px(28.))
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(header))
                    .child(actions),
            );
        if !m.message.is_empty() {
            root = root.child(
                div()
                    .text_color(rgb(p.muted()))
                    .h(px(18.))
                    .flex_none()
                    .truncate()
                    .child(m.message.clone()),
            )
        }
        root = match &m.view {
            View::Manual(id) => root.child(self.manual(m, id, p, w, cx)),
            View::Home => root.child(self.home(m, p, cx)),
            View::Restore => {
                if let Some(r) = &m.restore {
                    root.child(self.restore(m, r, p, cx))
                } else {
                    root
                }
            }
            View::Saved if m.message.is_empty() => {
                root.child("The new split is temporary until you save it.")
            }
            _ => root,
        };
        let progress = self.started.elapsed().as_secs_f32() / 0.13;
        if progress < 1. && !cx.reduce_motion() && self.thumbnails.is_empty() {
            w.request_animation_frame();
            root = root.opacity(1. - (1. - progress).powi(3))
        }
        root
    }
}
