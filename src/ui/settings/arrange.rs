use super::{text_input::TextInput, *};
use crate::{
    tiling::{LIMIT, Layout, Mode, Options, Rect, UNIT, Workspace},
    ui::{
        arrange::panel::{LayoutDrag, layout_card, miniature},
        notch::Notch,
    },
    windows::{arrange::multitasking, meter::is_executable},
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
struct ZoneDrag(usize);
impl Render for ZoneDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(4.))
            .rounded_md()
            .bg(rgb(CONTROL_BACKGROUND))
            .text_color(rgb(ACCENT))
            .child(format!("Zone {}", self.0 + 1))
    }
}
struct Edit {
    origin: (i32, i32),
    original: Layout,
    kind: Gesture,
}
enum Gesture {
    Move,
    Resize,
    Draw,
    Edge(bool, bool),
}
pub(super) struct WindowPage {
    settings: Entity<AppearanceSettings>,
    notch: WeakEntity<Notch>,
    layout: Layout,
    selected: usize,
    edit: Option<Edit>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    name: Entity<TextInput>,
    workspace: Entity<TextInput>,
    launch: bool,
    error: Option<&'static str>,
    failed: bool,
    draw: bool,
    grid: Option<(usize, usize)>,
}
fn note(s: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(MUTED_TEXT))
        .child(s.into())
}
fn item_action(label: &'static str, index: usize, enabled: bool) -> Stateful<Div> {
    div()
        .id((label, index))
        .px(px(10.))
        .py(px(5.))
        .rounded_md()
        .text_size(px(12.))
        .bg(rgb(CONTROL_BACKGROUND))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|h| h.bg(rgb(CONTROL_HOVER)))
        })
        .when(!enabled, |d| d.opacity(0.5))
        .child(label)
}
fn row() -> Div {
    div().flex().items_center().gap(px(7.)).flex_wrap()
}
impl WindowPage {
    pub(super) fn new(
        settings: Entity<AppearanceSettings>,
        notch: WeakEntity<Notch>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        let layout = settings.read(cx).arranger.choices().remove(0);
        let name = cx.new(|cx| TextInput::new("window-layout-name", "Layout name", cx));
        name.update(cx, |t, cx| t.set_value(&layout.name, cx));
        Self {
            settings,
            notch,
            layout,
            selected: 0,
            edit: None,
            bounds: Default::default(),
            name,
            workspace: cx.new(|cx| TextInput::new("workspace-name", "Workspace name", cx)),
            launch: false,
            error: None,
            failed: false,
            draw: false,
            grid: None,
        }
    }
    fn change(&mut self, update: impl FnOnce(&mut Options), cx: &mut Context<Self>) {
        self.failed = update_settings(&self.settings, |s| update(&mut s.arranger), cx).is_err();
        self.error = None;
        cx.notify()
    }
    fn capture(&mut self, cx: &mut Context<Self>) {
        let name = self.workspace.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.error = Some("Enter a workspace name.");
            cx.notify();
            return;
        }
        let Ok(owner) = self.notch.read_with(cx, |n, _| n.arranger.clone()) else {
            return;
        };
        let Some(ws) = owner.update(cx, |m, _| m.capture(name, self.launch)) else {
            self.error =
                Some("Open at least one eligible window. Capture up to 12 zones per screen.");
            cx.notify();
            return;
        };
        self.change(
            |s| {
                s.workspaces.retain(|w| w.name != ws.name);
                s.workspaces.insert(0, ws);
            },
            cx,
        );
        self.workspace.update(cx, |t, cx| t.clear(cx));
    }
    fn restore(&self, ws: Workspace, cx: &mut Context<Self>) {
        if let Ok(owner) = self.notch.read_with(cx, |n, _| n.arranger.clone()) {
            owner.update(cx, |m, cx| m.start_restore(ws, cx));
        }
    }
    fn exclude(&self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Exclude an application".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |page, cx| match result {
                Ok(Ok(None)) => {}
                Ok(Ok(Some(paths))) if paths.first().is_some_and(|p| is_executable(p)) => {
                    page.change(
                        |o| {
                            if !o.excluded.contains(&paths[0]) {
                                o.excluded.push(paths[0].clone())
                            }
                        },
                        cx,
                    );
                }
                _ => {
                    page.error = Some("Choose an executable file.");
                    cx.notify()
                }
            });
        })
        .detach()
    }
    fn coords(&self, p: Point<Pixels>) -> (i32, i32) {
        let b = self.bounds.get();
        let at = |v: Pixels, w: Pixels| {
            ((f32::from(v) / f32::from(w).max(1.)).clamp(0., 1.) * UNIT as f32) as i32
        };
        (
            at(p.x - b.origin.x, b.size.width),
            at(p.y - b.origin.y, b.size.height),
        )
    }
    fn down(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let (x, y) = self.coords(p);
        let original = self.layout.clone();
        let hit = self.layout.zones.iter().rposition(|z| z.contains(x, y));
        let kind = if self.layout.free && (self.draw || hit.is_none()) {
            if self.layout.zones.len() >= LIMIT {
                return;
            }
            self.selected = self.layout.zones.len();
            self.layout.zones.push(
                Rect {
                    x,
                    y,
                    r: x + 800,
                    b: y + 800,
                }
                .fit(),
            );
            self.draw = false;
            Gesture::Draw
        } else if self.layout.free {
            let i = hit.unwrap();
            self.selected = i;
            let z = self.layout.zones[i];
            if z.r - x < 430 && z.b - y < 800 {
                Gesture::Resize
            } else {
                Gesture::Move
            }
        } else {
            let mut nearest = None;
            for (i, &z) in self.layout.zones.iter().enumerate() {
                for (vertical, v, other, distance) in [(true, x, y, 180), (false, y, x, 340)] {
                    let (_, edge) = z.edges(vertical);
                    let (a, b) = z.edges(!vertical);
                    if edge < UNIT && (edge - v).abs() < distance && (a..=b).contains(&other) {
                        nearest = Some((i, vertical))
                    }
                }
            }
            if let Some((i, vertical)) = nearest {
                self.selected = i;
                Gesture::Edge(vertical, true)
            } else {
                if let Some(i) = hit {
                    self.selected = i
                }
                cx.notify();
                return;
            }
        };
        self.edit = Some(Edit {
            origin: (x, y),
            original,
            kind,
        });
        cx.notify()
    }
    fn motion(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(edit) = &self.edit else { return };
        let (x, y) = self.coords(p);
        let (ox, oy) = edit.origin;
        let i = self.selected;
        let (dx, dy) = (x - ox, y - oy);
        match edit.kind {
            Gesture::Edge(vertical, end) => {
                if dx != 0 || dy != 0 {
                    self.grid = None;
                }
                self.layout.clone_from(&edit.original);
                self.layout
                    .adjust(i, vertical, end, if vertical { dx } else { dy });
            }
            Gesture::Move => self.layout.zones[i] = edit.original.zones[i].moved(dx, dy),
            Gesture::Resize => {
                let z = edit.original.zones[i];
                self.layout.zones[i] = Rect {
                    r: z.r + dx,
                    b: z.b + dy,
                    ..z
                }
                .fit()
            }
            Gesture::Draw => {
                self.layout.zones[i] = Rect {
                    x: ox.min(x),
                    y: oy.min(y),
                    r: ox.max(x),
                    b: oy.max(y),
                }
                .fit()
            }
        }
        cx.notify()
    }
    fn board(&self, cx: &Context<Self>) -> Div {
        let store = self.bounds.clone();
        let track = cx.listener(|this, e: &MouseMoveEvent, _, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                this.motion(e.position, cx)
            } else {
                this.edit = None
            }
        });
        let release = cx.listener(|this, e: &MouseUpEvent, _, cx| {
            if e.button == MouseButton::Left {
                this.motion(e.position, cx);
                this.edit = None
            }
        });
        let mut board = div()
            .relative()
            .w_full()
            .h(px(193.))
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(0x161922))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| this.down(e.position, cx)),
            )
            .child(
                canvas(
                    move |b, _, _| store.set(b),
                    move |_, (), w, _| {
                        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, c| {
                            if phase == DispatchPhase::Capture {
                                track(e, w, c)
                            }
                        });
                        w.on_mouse_event(move |e: &MouseUpEvent, phase, w, c| {
                            if phase == DispatchPhase::Capture {
                                release(e, w, c)
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            );
        let rel = |v: i32| relative(v as f32 / UNIT as f32);
        for (i, &z) in self.layout.zones.iter().enumerate() {
            let selected = i == self.selected;
            board = board.child(
                div()
                    .absolute()
                    .left(rel(z.x))
                    .top(rel(z.y))
                    .w(rel(z.width()))
                    .h(rel(z.height()))
                    .p(px(2.))
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .rounded_md()
                            .border_1()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_color(rgb(if selected { ACCENT } else { 0x515b6e }))
                            .bg(rgba(if selected { 0x4675a9ba } else { 0x373f50c0 }))
                            .text_color(rgb(if selected { 0xffffff } else { 0xc3cddd }))
                            .text_size(px(13.))
                            .child((i + 1).to_string())
                            .when(self.layout.free, |d| {
                                d.cursor(CursorStyle::OpenHand).child(
                                    div()
                                        .absolute()
                                        .bottom(px(2.))
                                        .right(px(3.))
                                        .text_size(px(13.))
                                        .child("◢"),
                                )
                            })
                            .when(!self.layout.free, |d| d.cursor_pointer()),
                    ),
            );
        }
        board
    }
    fn select_layout(&mut self, l: Layout, cx: &mut Context<Self>) {
        self.name.update(cx, |t, cx| t.set_value(&l.name, cx));
        self.layout = l;
        self.grid = None;
        self.error = None;
        self.selected = 0;
        self.draw = false;
        self.edit = None;
        cx.notify()
    }
    fn zone_order(&self, cx: &Context<Self>) -> Div {
        let mut chips = row();
        for i in 0..self.layout.zones.len() {
            chips = chips.child(
                div()
                    .id(("zone-order", i))
                    .flex_none()
                    .rounded_md()
                    .bg(rgb(CONTROL_BACKGROUND))
                    .p(px(4.))
                    .border_1()
                    .border_color(if self.selected == i {
                        rgb(ACCENT).into()
                    } else {
                        transparent_black()
                    })
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(11.))
                    .child((i + 1).to_string())
                    .child(miniature(&self.layout, Some(i), 38., 22., 0x8a93a3, ACCENT))
                    .cursor(CursorStyle::OpenHand)
                    .on_drag(ZoneDrag(i), |item, _, _, cx| cx.new(|_| item.clone()))
                    .drag_over::<ZoneDrag>(|s, _, _, _| s.border_color(rgb(ACCENT)))
                    .on_drop(cx.listener(move |this, item: &ZoneDrag, _, cx| {
                        if item.0 < this.layout.zones.len() && i < this.layout.zones.len() {
                            this.layout.zones.swap(item.0, i);
                            this.selected = i;
                            cx.notify()
                        }
                    }))
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.selected = i;
                        cx.notify()
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(note("Drag to swap the fill order, then save your layout."))
            .child(chips)
    }
    fn grid_controls(&self, (cols, rows): (usize, usize), cx: &Context<Self>) -> Div {
        let mut controls = row();
        for (axis, label, value) in [(0usize, "Columns", cols), (1, "Rows", rows)] {
            let mut group = row().id(("grid-dimension", axis)).child(note(label));
            for up in [false, true] {
                let next = if up { value + 1 } else { value - 1 };
                let (x, y) = if axis == 0 {
                    (next, rows)
                } else {
                    (cols, next)
                };
                let enabled = (1..=LIMIT).contains(&(x * y));
                group = group.child(step_button(
                    up,
                    enabled,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(layout) = Layout::grid(x, y) {
                            this.layout = layout;
                            this.grid = Some((x, y));
                            this.selected = 0;
                            this.error = None;
                            cx.notify();
                        }
                    }),
                ));
                if !up {
                    group = group.child(div().text_center().w(px(16.)).child(value.to_string()))
                }
            }
            controls = controls.child(group);
        }
        controls
    }
    fn editor(&self, o: &Options, cx: &Context<Self>) -> Div {
        let mut choices = row();
        for (i, l) in o.choices().into_iter().enumerate() {
            let button = layout_card(&l, i, 0xcbd9ed, ACCENT)
                .bg(rgb(CONTROL_BACKGROUND))
                .when(l.name == self.layout.name, |s| s.border_color(rgb(ACCENT)))
                .hover(|s| s.bg(rgb(CONTROL_HOVER)))
                .on_drop(cx.listener(move |this, item: &LayoutDrag, _, cx| {
                    if item.0 != i {
                        this.change(|o| o.swap_layouts(item.0, i), cx)
                    }
                }));
            choices = choices
                .child(button.on_press(
                    cx.listener(move |this, _, _, cx| this.select_layout(l.clone(), cx)),
                ));
        }
        let types = row()
            .child(
                action("New grid", true).on_press(cx.listener(|this, _, _, cx| {
                    this.select_layout(Layout::grid(2, 2).unwrap(), cx);
                    this.grid = Some((2, 2));
                })),
            )
            .child(action("New split", true).on_press(
                cx.listener(|this, _, _, cx| this.select_layout(Layout::single("", false), cx)),
            ))
            .child(
                action("New freeform", true).on_press(cx.listener(|this, _, _, cx| {
                    let mut l = Layout::single("", true);
                    l.zones[0] = Rect {
                        x: 500,
                        y: 600,
                        r: 6100,
                        b: 8100,
                    };
                    this.select_layout(l, cx)
                })),
            );
        let mut tools = row();
        if self.layout.free {
            tools = tools.child(
                action(
                    if self.draw {
                        "Cancel drawing"
                    } else {
                        "Draw zone"
                    },
                    true,
                )
                .on_press(cx.listener(|this, _, _, cx| {
                    this.draw = !this.draw;
                    cx.notify()
                })),
            )
        } else {
            for (label, vertical) in [("Split vertically", true), ("Split horizontally", false)] {
                tools = tools.child(action(label, true).on_press(cx.listener(
                    move |this, _, _, cx| {
                        this.grid = None;
                        if !this.layout.split(this.selected, vertical) {
                            this.error = Some("Choose a larger zone or remove another zone.")
                        }
                        cx.notify()
                    },
                )))
            }
        }
        let can_remove = self.layout.zones.len() > 1;
        tools = tools.child(action("Remove zone", can_remove).on_press_if(
            can_remove,
            cx.listener(|this, _, _, cx| {
                if this.layout.remove(this.selected) {
                    this.grid = None;
                    this.selected = 0;
                    this.error = None
                } else {
                    this.error = Some("Merge adjacent smaller zones first.")
                }
                cx.notify()
            }),
        ));
        let z = self.layout.zones[self.selected];
        let mut save = row()
            .child(div().flex_1().min_w_0().child(self.name.clone()))
            .child(
                action("Save layout", true).on_press(cx.listener(|this, _, _, cx| {
                    let name = this.name.read(cx).value().trim().to_string();
                    if name.is_empty() {
                        this.error = Some("Enter a layout name.");
                        cx.notify();
                        return;
                    }
                    this.grid = None;
                    this.layout.name = name;
                    let layout = this.layout.clone();
                    this.change(|o| o.save(layout), cx);
                })),
            );
        if let Some(i) = o.layouts.iter().position(|l| l.name == self.layout.name) {
            save = save.child(action("Delete", true).on_press(cx.listener(
                move |this, _, _, cx| {
                    this.change(
                        |o| {
                            o.delete(i);
                        },
                        cx,
                    );
                    let first = this.settings.read(cx).arranger.choices().remove(0);
                    this.select_layout(first, cx)
                },
            )));
        }
        let hint = if self.layout.free {
            "Drag a zone to move it. Resize from its lower right corner or draw a new zone."
        } else {
            "Select a zone to split into columns or rows. Drag a divider to adjust both sides."
        };
        let dimensions = format!(
            "Zone {} of {}    ·    {:.1}% wide    ×    {:.1}% high",
            self.selected + 1,
            self.layout.zones.len(),
            z.width() as f32 / 100.,
            z.height() as f32 / 100.
        );
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section_title("Notch layouts"))
            .child(note(
                "Drag a layout onto another to swap them. Click to edit.",
            ))
            .child(choices)
            .child(
                div()
                    .rounded_xl()
                    .bg(rgb(SURFACE))
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(types)
                    .when_some(self.grid, |d, grid| d.child(self.grid_controls(grid, cx)))
                    .child(tools)
                    .child(note(hint))
                    .child(self.board(cx))
                    .child(note(dimensions))
                    .when(self.layout.zones.len() > 1, |d| {
                        d.child(self.zone_order(cx))
                    })
                    .child(save),
            )
    }
    fn workspaces(&self, o: &Options, cx: &Context<Self>) -> Div {
        let mut rows = vec![
            setting_row(
                "Launch missing apps on restore",
                setting_switch("launch-missing", self.launch).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.launch = !this.launch;
                        cx.notify()
                    },
                )),
            ),
            setting_row(
                div().flex_1().min_w_0().child(self.workspace.clone()),
                action("Save workspace", true)
                    .on_press(cx.listener(|this, _, _, cx| this.capture(cx))),
            ),
        ];
        for (i, ws) in o.workspaces.iter().enumerate() {
            let ws = ws.clone();
            let buttons = row()
                .child(
                    setting_switch(("wm-launch", i), ws.launch)
                        .tooltip(tip("Launch missing apps in this workspace"))
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.change(|o| o.workspaces[i].launch = !o.workspaces[i].launch, cx)
                        })),
                )
                .child(item_action("Restore", i, o.enabled).on_press_if(
                    o.enabled,
                    cx.listener(move |this, _, _, cx| {
                        let workspace = this.settings.read(cx).arranger.workspaces[i].clone();
                        this.restore(workspace, cx)
                    }),
                ))
                .child(item_action("Delete", i, true).on_press(cx.listener(
                    move |this, _, _, cx| {
                        this.change(
                            |o| {
                                o.workspaces.remove(i);
                            },
                            cx,
                        )
                    },
                )));
            rows.push(setting_row(
                div().flex_1().min_w_0().truncate().child(ws.name),
                buttons,
            ))
        }
        let hint = "Save an arrangement or the current desktop. Titles and app paths stay on this PC. Reuse a name to update it.";
        div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(setting_group("Workspaces", rows))
            .child(note(hint))
    }
}
impl Render for WindowPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let o = &self.settings.read(cx).arranger;
        let mut modes = row();
        for (mode, label) in [
            (Mode::Smart, "Smart"),
            (Mode::Manual, "Manual"),
            (Mode::Automatic, "Automatic"),
        ] {
            let active = mode == o.mode;
            modes = modes.child(
                action(label, true)
                    .when(active, |d| d.bg(rgb(0x384f6a)).text_color(rgb(ACCENT)))
                    .on_press(
                        cx.listener(move |this, _, _, cx| this.change(|o| o.mode = mode, cx)),
                    ),
            );
        }
        let mode_hint = match o.mode {
            Mode::Smart => "Preview recent apps together. Hover a suggested app to swap it.",
            Mode::Manual => "Choose windows from thumbnails after dropping into a zone.",
            Mode::Automatic => {
                "Drop the first window on each display to start tiling. Drag a window out to detach it."
            }
        };
        let enabled = setting_switch("wm-enabled", o.enabled)
            .on_press(cx.listener(|this, _, _, cx| this.change(|o| o.enabled = !o.enabled, cx)));
        let setup = note(
            self.notch
                .read_with(cx, |n, cx| n.arranger.read(cx).snap_status())
                .unwrap_or("Windows Snap is managed while this feature is active."),
        );
        let mut rows = vec![
            setting_row("Enable Window Manager", enabled),
            setting_row("Arrangement", modes),
            div().px(px(14.)).py(px(10.)).child(note(mode_hint)),
            setting_row(
                div().flex_1().min_w_0().py(px(9.)).child(setup),
                action("Multitasking", true).on_press(|_, _, _| multitasking()),
            ),
        ];
        if o.enabled {
            rows.push(setting_row(
                "Stacks and saved workspaces",
                action("Open in notch", true).on_press(cx.listener(|this, _, _, cx| {
                    if let Ok(owner) = this.notch.read_with(cx, |n, _| n.arranger.clone()) {
                        owner.update(cx, |m, cx| m.dashboard(cx))
                    }
                })),
            ))
        }
        let mut excluded = vec![setting_row(
            "Leave these apps alone",
            action("Exclude app", true).on_press(cx.listener(|this, _, _, cx| this.exclude(cx))),
        )];
        for (i, path) in o.excluded.iter().enumerate() {
            excluded.push(setting_row(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(path.to_string_lossy().into_owned()),
                item_action("Remove", i, true).on_press(cx.listener(move |this, _, _, cx| {
                    this.change(
                        |o| {
                            o.excluded.remove(i);
                        },
                        cx,
                    )
                })),
            ));
        }
        let hint =
            "Set stack controls in Shortcuts. Games, dialogs and popups are skipped automatically.";
        page_stack()
            .child(setting_group("Window snapping", rows))
            .child(self.editor(o, cx))
            .when(self.failed, |d| d.child(save_error()))
            .when_some(self.error, |d, e| {
                d.child(note(e).text_color(rgb(0xffb6aa)))
            })
            .child(self.workspaces(o, cx))
            .child(setting_group("Excluded apps", excluded))
            .child(note(hint))
    }
}
