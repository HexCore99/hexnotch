use super::{Notch, PAGE_ARROW_WIDTH};
use crate::ui::calendar::{Calendar, Markers};
use crate::ui::{button::PressFeedback, palette::Palette, settings::text_input::TextInput};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use gpui::{prelude::*, *};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use std::{fs, io, path::Path};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Stage {
    #[default]
    Todo,
    Doing,
    Done,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Priority {
    #[default]
    None,
    Low,
    Medium,
    High,
}

impl Priority {
    fn color(self, p: Palette) -> u32 {
        match self {
            Self::None => p.border,
            Self::Low => {
                if p.light() {
                    0x168553
                } else {
                    0x58d79c
                }
            }
            Self::Medium => {
                if p.light() {
                    0xb47100
                } else {
                    0xffbf55
                }
            }
            Self::High => {
                if p.light() {
                    0xcc3948
                } else {
                    0xff7676
                }
            }
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Item {
    id: usize,
    title: String,
    description: String,
    due: Option<NaiveDate>,
    priority: Priority,
    pinned: bool,
    stage: Stage,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Open,
    Done,
    Late,
}

impl Item {
    fn matches(&self, filter: Filter, today: NaiveDate) -> bool {
        match filter {
            Filter::All => true,
            Filter::Open => self.stage != Stage::Done,
            Filter::Done => self.stage == Stage::Done,
            Filter::Late => self.stage != Stage::Done && self.due.is_some_and(|d| d < today),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Tasks {
    board: bool,
    items: Vec<Item>,
    #[serde(default)]
    calendar_imported: bool,
}

impl Tasks {
    fn clear_done(&mut self, ids: &[usize]) {
        let ids: std::collections::HashSet<_> = ids.iter().copied().collect();
        self.items
            .retain(|item| item.stage != Stage::Done || !ids.contains(&item.id));
    }

    fn read(dir: &Path) -> io::Result<Self> {
        Ok(match fs::read(dir.join("tasks.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e),
        })
    }

    fn load(dir: &Path) -> io::Result<Self> {
        let mut data = Self::read(dir)?;
        // Keep the old file as a backup. Persist the marker with the imported
        // items so deleting a task can never bring it back on the next load.
        if !data.calendar_imported {
            #[derive(Deserialize)]
            struct LegacyItem {
                text: String,
                done: bool,
            }
            let bytes = match fs::read(dir.join("calendar-tasks.json")) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(data),
                Err(e) => return Err(e),
            };
            let old: std::collections::BTreeMap<NaiveDate, Vec<LegacyItem>> =
                serde_json::from_slice(&bytes)?;
            let mut id = data.items.iter().map(|i| i.id).max().unwrap_or_default();
            for (date, entries) in old {
                for entry in entries {
                    id = id
                        .checked_add(1)
                        .ok_or_else(|| io::Error::other("Task ID overflow"))?;
                    data.items.push(Item {
                        id,
                        title: entry.text,
                        due: Some(date),
                        stage: if entry.done { Stage::Done } else { Stage::Todo },
                        ..Default::default()
                    });
                }
            }
            data.calendar_imported = true;
            data.save(dir)?;
        }
        Ok(data)
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(temp.as_file(), self)?;
        temp.persist(dir.join("tasks.json"))?;
        Ok(())
    }

    fn reorder(&mut self, from: usize, to: usize) {
        let index = |id| self.items.iter().position(|i| i.id == id);
        if let (Some(a), Some(b)) = (index(from), index(to)) {
            if a == b
                || self.items[a].pinned != self.items[b].pinned
                || (self.items[a].stage == Stage::Done) != (self.items[b].stage == Stage::Done)
            {
                return;
            }
            let item = self.items.remove(a);
            self.items.insert(b, item);
        }
    }

    fn update(&mut self, id: usize, change: impl FnOnce(&mut Item)) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            change(item);
        }
    }
}

pub(super) struct TaskPanel {
    data: Tasks,
    error: Option<&'static str>,
    filter: Filter,
    title: Entity<TextInput>,
    description: Entity<TextInput>,
    editing: Option<usize>,
    draft: Option<Item>,
    priority: Priority,
    due: Option<NaiveDate>,
    month: Option<NaiveDate>,
    hovered: Option<usize>,
    composing: bool,
    clear_preview: Option<Vec<usize>>,
    month_direction: i8,
    confirm_all: bool,
    scroll: ScrollHandle,
    agenda_scroll: ScrollHandle,
}

impl TaskPanel {
    fn choose_date(&mut self, date: Option<NaiveDate>, cx: &mut Context<Notch>) {
        self.due = date;
        self.month = None;
        cx.notify();
    }

    pub(super) fn new(cx: &mut Context<Notch>) -> Self {
        let dir = crate::appearance::settings_directory();
        let loaded = dir.as_ref().and_then(|dir| Tasks::load(dir).ok());
        let (data, error) = match loaded {
            Some(data) => (data, None),
            None => match dir.and_then(|dir| Tasks::read(&dir).ok()) {
                Some(data) => (data, Some("Couldn’t import calendar tasks")),
                None => (Tasks::default(), Some("Can’t load tasks")),
            },
        };
        let owner = cx.weak_entity();
        Self {
            title: cx.new(|cx| {
                TextInput::new("task-name", "Task title", cx)
                    .vertical_padding(3.)
                    .in_notch(owner.clone())
            }),
            description: cx.new(|cx| {
                TextInput::new("task-details", "Description (optional)", cx)
                    .wrapped()
                    .in_notch(owner)
            }),
            error,
            data,
            filter: Filter::All,
            editing: None,
            draft: None,
            priority: Priority::None,
            due: None,
            month: None,
            hovered: None,
            composing: false,
            clear_preview: None,
            month_direction: 0,
            confirm_all: false,
            scroll: ScrollHandle::new(),
            agenda_scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn open_calendar(&mut self) {
        self.close();
        self.agenda_scroll.set_offset(point(px(0.), px(0.)));
    }

    pub(super) fn close(&mut self) {
        self.clear_preview = None;
        self.confirm_all = false;
        self.hovered = None;
        self.month = None;
    }

    fn change(&mut self, cx: &mut Context<Notch>, edit: impl FnOnce(&mut Tasks)) -> bool {
        let result = (|| -> io::Result<Tasks> {
            let dir = crate::appearance::settings_directory()
                .ok_or_else(|| io::Error::other("Missing settings directory"))?;
            let mut data = Tasks::read(&dir)?;
            edit(&mut data);
            data.save(&dir)?;
            Ok(data)
        })();
        self.clear_preview = None;
        self.confirm_all = false;
        cx.notify();
        match result {
            Ok(data) => {
                self.data = data;
                self.error = None;
                true
            }
            Err(_) => {
                self.error = Some("Couldn’t save tasks");
                false
            }
        }
    }

    fn reset(&mut self, cx: &mut Context<Notch>) {
        self.composing = self.draft.is_some();
        self.editing = None;
        self.month = None;
        let draft = self.draft.take().unwrap_or_default();
        self.fill_editor(&draft, cx);
        cx.notify();
    }

    fn fill_editor(&mut self, item: &Item, cx: &mut Context<Notch>) {
        self.priority = item.priority;
        self.due = item.due;
        self.title.update(cx, |t, cx| t.set_value(&item.title, cx));
        self.description
            .update(cx, |t, cx| t.set_value(&item.description, cx));
    }

    fn edit(&mut self, id: usize, window: &mut Window, cx: &mut Context<Notch>) {
        let Some(item) = self.data.items.iter().find(|i| i.id == id).cloned() else {
            return;
        };
        if self.editing.is_none() && self.composing {
            self.draft = Some(Item {
                title: self.title.read(cx).value().to_owned(),
                description: self.description.read(cx).value().to_owned(),
                priority: self.priority,
                due: self.due,
                ..Default::default()
            });
        }
        self.clear_preview = None;
        self.confirm_all = false;
        self.composing = true;
        if self.editing != Some(id) {
            self.editing = Some(id);
            self.fill_editor(&item, cx);
        }
        self.title.update(cx, |t, cx| t.focus_field(window, cx));
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Notch>) -> bool {
        let title = self.title.read(cx).value().trim().to_owned();
        if title.is_empty() {
            return false;
        }
        let description = self.description.read(cx).value().trim().to_owned();
        let (due, priority, editing) = (self.due, self.priority, self.editing);
        if self.change(cx, |data| {
            if let Some(id) = editing {
                data.update(id, |i| {
                    i.title = title;
                    i.description = description;
                    i.priority = priority;
                    i.due = due;
                });
            } else {
                let id = data
                    .items
                    .iter()
                    .map(|i| i.id)
                    .max()
                    .unwrap_or(0)
                    .saturating_add(1);
                data.items.insert(
                    0,
                    Item {
                        id,
                        title,
                        description,
                        due,
                        priority,
                        ..Default::default()
                    },
                );
            }
        }) {
            if editing.is_none() {
                self.filter = Filter::All;
                self.scroll.set_offset(point(px(0.), px(0.)));
            }
            self.reset(cx);
            true
        } else {
            false
        }
    }
}

#[derive(Clone)]
struct CardDrag {
    id: usize,
    title: String,
    palette: Palette,
}

impl Render for CardDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .rounded_md()
            .p(px(8.))
            .max_w(px(190.))
            .truncate()
            .text_size(px(12.))
            .bg(rgb(p.selected))
            .text_color(rgb(p.ink()))
            .child(self.title.clone())
    }
}

fn task_surface(p: Palette) -> Rgba {
    if p.light() {
        rgb(p.card)
    } else {
        rgba(p.overlay(0x0c))
    }
}

fn button(id: impl Into<ElementId>, p: Palette, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .h(px(25.))
        .px(px(7.))
        .rounded_md()
        .cursor_pointer()
        .bg(if selected {
            rgba(p.accent() << 8 | 0x2b)
        } else {
            task_surface(p)
        })
        .text_color(rgb(if selected { p.ink() } else { p.muted() }))
        .hover(move |d| d.bg(rgb(p.hover)).text_color(rgb(p.ink())))
}

fn icon(p: Palette, path: &'static str) -> Svg {
    svg()
        .text_color(rgb(p.ink()))
        .path(path)
        .size(px(13.))
        .flex_none()
}

// Keep a card's full layout in the scroll range, but omit both painting and
// hitboxes when the viewport cuts through it. This also works for wrapped
// titles and cards with optional due dates, whose heights vary.
struct WholeTaskCard {
    child: AnyElement,
}

impl Element for WholeTaskCard {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let viewport = window.content_mask().bounds;
        let fully_visible = bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom();
        if fully_visible {
            self.child.prepaint(window, cx);
        }
        fully_visible
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        fully_visible: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *fully_visible {
            self.child.paint(window, cx);
        }
    }
}

impl Notch {
    pub(super) fn tasks_panel(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let t = &self.tasks;
        let p = self.palette;
        let today = Local::now().date_naive();
        let count = |filter| {
            t.data
                .items
                .iter()
                .filter(|i| i.matches(filter, today))
                .count()
        };
        let open = count(Filter::Open);
        if let Some(ids) = &t.clear_preview {
            return self.task_clear_preview(ids, today, width - 2. * PAGE_ARROW_WIDTH, height, cx);
        }
        let compact = height < 335.;
        let toolbar =
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(rgb(p.muted()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(t.error.is_some(), |d| d.text_color(rgb(p.warning())))
                        .child(
                            t.error
                                .map(str::to_owned)
                                .unwrap_or_else(|| format!("TASKS · {open}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(p.border))
                        .p(px(2.))
                        .bg(task_surface(p))
                        .children(
                            [(false, "list-bullets.svg"), (true, "task-board.svg")]
                                .into_iter()
                                .map(|(board, path)| {
                                    let active = board == t.data.board;
                                    button(path, p, active)
                                        .size(px(23.))
                                        .px_0()
                                        .rounded(px(5.))
                                        .child(icon(p, path).size(px(15.)).text_color(rgb(
                                            if active { p.accent() } else { p.muted() },
                                        )))
                                        .on_press(cx.listener(move |n, _, _, cx| {
                                            n.tasks.close();
                                            if n.tasks.data.board != board {
                                                n.tasks.change(cx, |data| data.board = board);
                                            }
                                            cx.notify();
                                        }))
                                }),
                        ),
                )
                .child(
                    button("complete-all", p, t.confirm_all)
                        .w(px(96.))
                        .h(px(27.))
                        .border_1()
                        .border_color(rgb(p.border))
                        .child(if t.confirm_all {
                            "Confirm all"
                        } else {
                            "Complete all"
                        })
                        .when(open == 0, |d| d.opacity(0.5).cursor_default())
                        .when(open > 0, |d| {
                            d.on_press(cx.listener(|n, _, _, cx| {
                                if n.tasks.confirm_all {
                                    n.tasks.change(cx, |data| {
                                        for i in &mut data.items {
                                            i.stage = Stage::Done;
                                        }
                                    });
                                } else {
                                    n.tasks.clear_preview = None;
                                    n.tasks.confirm_all = true;
                                    cx.notify();
                                }
                            }))
                        }),
                );
        let content = if t.data.board {
            div().flex().gap(px(13.)).px(px(2.)).children(
                [Stage::Todo, Stage::Doing, Stage::Done]
                    .into_iter()
                    .enumerate()
                    .map(|(index, stage)| {
                        let (name, color) = match stage {
                            Stage::Todo => ("TO DO", if p.light() { 0x6251cc } else { 0x9382ff }),
                            Stage::Doing => ("DOING", Priority::Medium.color(p)),
                            Stage::Done => ("DONE", Priority::Low.color(p)),
                        };
                        let cards = t.ordered().filter(|i| i.stage == stage);
                        let total = cards.clone().count();
                        div()
                            .id(("lane", index))
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .rounded_md()
                            .drag_over::<CardDrag>(move |s, _, _, _| s.bg(rgb(p.selected)))
                            .on_drop(cx.listener(move |n, drag: &CardDrag, _, cx| {
                                n.tasks
                                    .change(cx, |data| data.update(drag.id, |i| i.stage = stage));
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(5.))
                                    .pb(px(5.))
                                    .px(px(2.))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.muted()))
                                    .border_b_1()
                                    .border_color(rgb(color))
                                    .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
                                    .child(div().flex_1().child(name))
                                    .child(badge(p).child(total.to_string())),
                            )
                            .child(
                                div()
                                    .id(("cards", index))
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .when(total == 0, |d| d.child(empty("Drop here", p)))
                                    .children(cards.map(|i| WholeTaskCard {
                                        child: self.task_card(i, today, cx).into_any_element(),
                                    })),
                            )
                    }),
            )
        } else {
            let filters = div()
                .flex()
                .flex_col()
                .w(px(103.))
                .pr(px(8.))
                .border_r_1()
                .border_color(rgb(p.border))
                .gap(px(5.))
                .children(
                    [
                        (Filter::All, "All", "task-all.svg"),
                        (Filter::Open, "Open", "task-open.svg"),
                        (Filter::Done, "Done", "task-done.svg"),
                        (Filter::Late, "Late", "task-late.svg"),
                    ]
                    .into_iter()
                    .map(|(filter, label, path)| {
                        let active = t.filter == filter;
                        button(label, p, active)
                            .px(px(9.))
                            .rounded(px(10.))
                            .h(px(if compact { 36. } else { 41. }))
                            .border_1()
                            .border_color(if active {
                                rgba(p.accent() << 8 | 0x66)
                            } else {
                                rgba(0)
                            })
                            .child(icon(p, path).size(px(15.)).text_color(rgb(if active {
                                p.ink()
                            } else {
                                p.muted()
                            })))
                            .child(div().flex_1().child(label))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(active, |d| d.text_color(rgb(p.accent())))
                                    .child(count(filter).to_string()),
                            )
                            .on_press(cx.listener(move |n, _, _, cx| {
                                n.tasks.filter = filter;
                                n.tasks.scroll.set_offset(point(px(0.), px(0.)));
                                n.tasks.clear_preview = None;
                                n.tasks.confirm_all = false;
                                cx.notify();
                            }))
                    }),
                );
            let rows = t.ordered().filter(|i| i.matches(t.filter, today));
            div().flex().gap(px(8.)).child(filters).child(
                div()
                    .id("task-list")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .track_scroll(&t.scroll)
                    .when(count(t.filter) == 0, |d| {
                        d.child(empty(
                            match t.filter {
                                Filter::All => "Add your first task below",
                                Filter::Open => "No open tasks",
                                Filter::Done => "No completed tasks",
                                Filter::Late => "Nothing overdue",
                            },
                            p,
                        ))
                    })
                    .children(rows.map(|i| self.task_row(i, today, cx))),
            )
        };
        div()
            .relative()
            .w(px(width - 2. * PAGE_ARROW_WIDTH))
            .h(px(height))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(if compact { 5. } else { 10. }))
            .pb(px(4.))
            .text_size(px(13.))
            .text_color(rgb(p.ink()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(7.))
                    .h(px(if compact { 21. } else { 27. }))
                    .text_size(px(14.))
                    .border_b_1()
                    .border_color(rgba(p.overlay(0x16)))
                    .text_color(rgb(p.muted()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        icon(p, "tasks.svg")
                            .size(px(15.))
                            .text_color(rgb(p.muted())),
                    )
                    .child("Tasks"),
            )
            .child(toolbar.flex_none())
            .child(content.flex_1().min_h_0().overflow_hidden())
            .child(self.task_actions(count(Filter::Done), cx))
            .when(t.composing, |d| {
                d.child(self.task_popup(today, width - 2. * PAGE_ARROW_WIDTH, height, cx))
            })
    }

    fn task_actions(&self, done: usize, cx: &Context<Self>) -> Div {
        let p = self.palette;

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.))
            .child(
                button("new-task", p, true)
                    .h(px(27.))
                    .border_1()
                    .border_color(rgb(p.accent()))
                    .rounded(px(7.))
                    .text_size(px(12.))
                    .child("+  New task")
                    .on_press(cx.listener(|n, _, window, cx| {
                        n.tasks.close();
                        n.tasks.composing = true;
                        n.tasks
                            .title
                            .update(cx, |input, cx| input.focus_field(window, cx));
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                button("clear-done", p, false)
                    .h(px(27.))
                    .w(px(90.))
                    .border_1()
                    .border_color(rgb(p.border))
                    .child("Clear done")
                    .when(done == 0, |b| b.opacity(0.45).cursor_default())
                    .when(done > 0, |b| {
                        b.on_press(cx.listener(|n, _, _, cx| {
                            n.tasks.close();
                            n.tasks.clear_preview = Some(
                                n.tasks
                                    .ordered()
                                    .filter(|i| i.stage == Stage::Done)
                                    .map(|i| i.id)
                                    .collect(),
                            );
                            cx.notify();
                        }))
                    }),
            )
    }

    fn task_card(&self, i: &Item, today: NaiveDate, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let id = i.id;
        div()
            .id(("task-card", id))
            .mt(px(7.))
            .rounded(px(8.))
            .py(px(7.))
            .px(px(10.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(5.))
            .bg(task_surface(p))
            .border_l_2()
            .border_color(rgb(i.priority.color(p)))
            .cursor(CursorStyle::OpenHand)
            .hover(move |d| d.bg(rgb(p.hover)))
            .child(
                div()
                    .w_full()
                    .line_height(px(17.))
                    .line_clamp(2)
                    .text_ellipsis()
                    .when(i.stage == Stage::Done, |d| {
                        d.line_through().text_color(rgb(p.muted())).opacity(0.75)
                    })
                    .child(i.title.clone()),
            )
            .when_some(i.due, |d, date| d.child(date_label(i, date, today, p)))
            .on_drag(i.drag(p), |drag, _, _, cx| cx.new(|_| drag.clone()))
            .on_click(cx.listener(move |n, _, window, cx| n.tasks.edit(id, window, cx)))
    }

    fn task_row(&self, i: &Item, today: NaiveDate, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let id = i.id;
        let done = i.stage == Stage::Done;
        let hovered = self.tasks.hovered == Some(id);
        let line = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(29.))
            .text_size(px(14.))
            .child(
                div()
                    .id(("move", id))
                    .cursor(CursorStyle::OpenHand)
                    .text_color(rgb(p.border))
                    .text_size(px(10.))
                    .child("⠿")
                    .on_drag(i.drag(p), |drag, _, _, cx| cx.new(|_| drag.clone())),
            )
            .child(
                div()
                    .size(px(9.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(i.priority.color(p))),
            )
            .child(
                button(("check", id), p, done)
                    .when(!done, |d| d.bg(rgba(0)))
                    .size(px(17.))
                    .px_0()
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(p.border))
                    .child(if done { "✓" } else { "" })
                    .on_press(cx.listener(move |n, _, _, cx| {
                        n.tasks.change(cx, |data| {
                            data.update(id, |item| {
                                item.stage = if done { Stage::Todo } else { Stage::Done }
                            })
                        });
                    })),
            )
            .child(
                div()
                    .id(("edit", id))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .when(done, |d| d.text_color(rgb(p.muted())).line_through())
                    .child(i.title.clone())
                    .on_click(cx.listener(move |n, _, window, cx| n.tasks.edit(id, window, cx))),
            )
            .when(!hovered, |d| {
                d.when(i.pinned, |d| {
                    d.child(icon(p, "menu-pin.svg").text_color(rgb(p.accent())))
                })
                .when_some(i.due, |d, date| d.child(date_label(i, date, today, p)))
            })
            .when(hovered, |d| {
                d.child(
                    button(("due", id), p, false)
                        .px(px(4.))
                        .child(icon(p, "calendar.svg"))
                        .on_press(cx.listener(move |n, _, window, cx| {
                            n.tasks.edit(id, window, cx);
                            n.tasks.month_direction = 0;
                            n.tasks.month = Some(n.tasks.due.unwrap_or(today));
                        })),
                )
                .child(
                    button(("pin", id), p, i.pinned)
                        .px(px(4.))
                        .child(icon(p, "menu-pin.svg"))
                        .on_press(cx.listener(move |n, _, _, cx| {
                            n.tasks
                                .change(cx, |data| data.update(id, |i| i.pinned = !i.pinned));
                        })),
                )
                .child(
                    button(("delete", id), p, false)
                        .px(px(4.))
                        .child(icon(p, "trash.svg").text_color(rgb(p.warning())))
                        .on_press(cx.listener(move |n, _, _, cx| {
                            if n.tasks.change(cx, |data| data.items.retain(|i| i.id != id))
                                && n.tasks.editing == Some(id)
                            {
                                n.tasks.reset(cx);
                            }
                        })),
                )
            });
        div()
            .id(("task-row", id))
            .mb(px(2.))
            .px(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(0))
            .bg(if hovered {
                rgb(p.hover)
            } else {
                task_surface(p)
            })
            .when(i.matches(Filter::Late, today), |d| {
                d.border_color(rgba(Priority::High.color(p) << 8 | 0x75))
            })
            .on_hover(cx.listener(move |n, over: &bool, _, cx| {
                if *over {
                    n.tasks.hovered = Some(id);
                } else if n.tasks.hovered == Some(id) {
                    n.tasks.hovered = None;
                }
                cx.notify();
            }))
            .drag_over::<CardDrag>(move |s, _, _, _| s.bg(rgb(p.selected)))
            .on_drop(cx.listener(move |n, drag: &CardDrag, _, cx| {
                n.tasks.change(cx, |data| data.reorder(drag.id, id));
            }))
            .child(line)
            .when(hovered, |d| {
                d.child(
                    div()
                        .pl(px(25.))
                        .pb(px(4.))
                        .w_full()
                        .overflow_hidden()
                        .whitespace_normal()
                        .line_height(px(15.))
                        .line_clamp(3)
                        .text_ellipsis()
                        .text_size(px(12.))
                        .text_color(rgb(p.muted()))
                        .child(if i.description.is_empty() {
                            "No description".to_string()
                        } else {
                            i.description.clone()
                        }),
                )
            })
    }

    pub(in crate::ui) fn select_calendar_date(
        &mut self,
        date: NaiveDate,
        today: NaiveDate,
        cx: &mut Context<Self>,
    ) {
        if let Some(calendar) = &mut self.calendar {
            calendar.select(date, today);
            self.tasks.hovered = None;
            self.tasks.agenda_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }
    }

    pub(super) fn calendar_panel(
        &self,
        calendar: Calendar,
        today: NaiveDate,
        body: Size<f32>,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette;
        let t = &self.tasks;
        let date = calendar.selected(today);
        let editing = t.composing && calendar.editing;
        let range = calendar.visible_range(today);
        let mut markers = Markers::new();
        let mut entries = Vec::new();
        for item in &t.data.items {
            if let Some(due) = item.due {
                if range.contains(&due) {
                    markers.entry(due).or_default().push(item.priority.color(p));
                }
                if due == date {
                    entries.push(item);
                }
            }
        }
        // Keep the order stable under the pointer when a checkbox changes.
        let list = div()
            .id("calendar-agenda")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&t.agenda_scroll)
            .when(entries.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(p.muted()))
                        .child("No tasks for this day"),
                )
            })
            .children(entries.into_iter().map(|item| self.agenda_row(item, cx)));
        div()
            .relative()
            .flex_none()
            .w(px(body.width))
            .h(px(body.height))
            .flex()
            .flex_col()
            .gap(px(5.))
            .pb(px(3.))
            .overflow_hidden()
            .text_size(px(13.))
            .text_color(rgb(p.ink()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(7.))
                    .h(px(24.))
                    .border_b_1()
                    .border_color(rgba(p.overlay(0x16)))
                    .text_color(rgb(p.muted()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(p, "calendar.svg").size(px(15.)))
                    .child("Calendar")
                    .when_some(t.error, |d, error| {
                        d.child(div().text_color(rgb(p.warning())).child(error))
                    }),
            )
            .child(calendar.grid(today, &markers, p, cx))
            .child(
                div()
                    .flex_none()
                    .pt(px(4.))
                    .border_t_1()
                    .border_color(rgba(p.accent() << 8 | 0x52))
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.muted()))
                    .child(date.format("%a, %b %-d").to_string().to_uppercase()),
            )
            .child(list)
            .child(
                div().flex().justify_start().child(
                    button("calendar-new", p, true)
                        .h(px(27.))
                        .border_1()
                        .border_color(rgb(p.accent()))
                        .rounded(px(9.))
                        .child(if t.composing {
                            "Resume draft"
                        } else {
                            "+  New task"
                        })
                        .on_press(cx.listener(move |n, _, window, cx| {
                            n.tasks.close();
                            if let Some(cal) = &mut n.calendar {
                                cal.editing = true;
                            }
                            if !n.tasks.composing {
                                n.tasks.composing = true;
                                n.tasks.due = Some(date);
                            }
                            n.tasks.title.update(cx, |t, cx| t.focus_field(window, cx));
                            cx.notify();
                        })),
                ),
            )
            .when(editing, |d| {
                d.child(self.task_popup(today, body.width, body.height, cx))
            })
    }

    fn agenda_row(&self, item: &Item, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let id = item.id;
        let done = item.stage == Stage::Done;
        let hovered = self.tasks.hovered == Some(id);
        div()
            .id(("agenda-row", id))
            .rounded(px(7.))
            .px(px(7.))
            .mb(px(3.))
            .bg(if hovered {
                rgb(p.hover)
            } else {
                task_surface(p)
            })
            .on_hover(cx.listener(move |n, over: &bool, _, cx| {
                if *over {
                    n.tasks.hovered = Some(id);
                } else if n.tasks.hovered == Some(id) {
                    n.tasks.hovered = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(29.))
                    .child(
                        button(("agenda-check", id), p, done)
                            .size(px(16.))
                            .px_0()
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(p.border))
                            .when(done, |d| {
                                d.bg(rgb(p.accent()))
                                    .child(icon(p, "task-done.svg").text_color(rgb(p.on_accent())))
                            })
                            .on_press(cx.listener(move |n, _, _, cx| {
                                n.tasks.change(cx, |data| {
                                    data.update(id, |i| {
                                        i.stage = if done { Stage::Todo } else { Stage::Done }
                                    })
                                });
                            })),
                    )
                    .child(
                        div()
                            .size(px(6.))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(item.priority.color(p))),
                    )
                    .child(
                        div()
                            .id(("agenda-title", id))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .when(done, |d| {
                                d.line_through().text_color(rgb(p.muted())).opacity(0.7)
                            })
                            .child(item.title.clone())
                            .on_click(cx.listener(move |n, _, window, cx| {
                                if let Some(cal) = &mut n.calendar {
                                    cal.editing = true;
                                }
                                n.tasks.edit(id, window, cx)
                            })),
                    )
                    .when(hovered, |d| {
                        d.child(
                            button(("agenda-delete", id), p, false)
                                .px(px(4.))
                                .child(icon(p, "trash.svg").text_color(rgb(p.muted())))
                                .on_press(cx.listener(move |n, _, _, cx| {
                                    if n.tasks.change(cx, |data| data.items.retain(|i| i.id != id))
                                        && n.tasks.editing == Some(id)
                                    {
                                        n.tasks.reset(cx);
                                    }
                                })),
                        )
                    }),
            )
            .when(hovered && !item.description.is_empty(), |d| {
                d.child(
                    div()
                        .pl(px(27.))
                        .pb(px(5.))
                        .w_full()
                        .overflow_hidden()
                        .whitespace_normal()
                        .line_height(px(15.))
                        .line_clamp(3)
                        .text_ellipsis()
                        .text_size(px(12.))
                        .text_color(rgb(p.muted()))
                        .child(item.description.clone()),
                )
            })
    }

    fn submit_task(&mut self, cx: &mut Context<Self>) {
        let due = self.tasks.due;
        if self.tasks.submit(cx)
            && let Some(calendar) = &mut self.calendar
        {
            calendar.editing = false;
            if let Some(date) = due {
                calendar.select(date, Local::now().date_naive());
            }
            self.tasks.agenda_scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    fn task_popup(&self, today: NaiveDate, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let picker = self.tasks.month;
        let popup_width = if picker.is_some() {
            width.min(440.)
        } else {
            width.min(390.)
        };
        let popup_height = (height - 12.).max(0.);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000055))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(popup_width))
                    .max_h(px(popup_height))
                    .overflow_hidden()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(p.border))
                    .bg(rgb(p.color()))
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(if picker.is_some() {
                                        "Choose due date"
                                    } else if self.tasks.editing.is_some() {
                                        "Edit task"
                                    } else {
                                        "New task"
                                    }),
                            )
                            .child(
                                button("close-task-popup", p, false)
                                    .size(px(25.))
                                    .px_0()
                                    .child(icon(p, "x.svg"))
                                    .on_press(cx.listener(|n, _, _, cx| {
                                        if n.tasks.month.is_some() {
                                            n.tasks.month = None;
                                            cx.notify();
                                        } else {
                                            n.tasks.reset(cx);
                                        }
                                    })),
                            ),
                    )
                    .when_some(picker, |d, month| {
                        d.child(self.task_dates(
                            month,
                            today,
                            popup_width - 26.,
                            (popup_height - 62.).max(0.),
                            cx,
                        ))
                    })
                    .when(picker.is_none(), |d| d.child(self.task_editor(today, cx))),
            )
    }

    fn task_editor(&self, today: NaiveDate, cx: &Context<Self>) -> Div {
        let t = &self.tasks;
        let p = self.palette;
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .flex_none()
            .on_key_down(cx.listener(|n, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => n.submit_task(cx),
                    "tab" => {
                        let next = if event.keystroke.modifiers.shift {
                            &n.tasks.title
                        } else {
                            &n.tasks.description
                        };
                        next.update(cx, |input, cx| input.focus_field(window, cx));
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted()))
                    .child("TITLE"),
            )
            .child(t.title.clone())
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted()))
                    .child("DESCRIPTION"),
            )
            .child(t.description.clone())
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .items_center()
                    .text_size(px(12.))
                    .text_color(rgb(p.muted()))
                    .child(
                        div()
                            .mr(px(3.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("PRIORITY"),
                    )
                    .children(
                        [
                            Priority::None,
                            Priority::Low,
                            Priority::Medium,
                            Priority::High,
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(j, priority)| {
                            button(("priority", j), p, t.priority == priority)
                                .size(px(18.))
                                .rounded(px(4.))
                                .px_0()
                                .when(t.priority != priority, |d| d.bg(rgba(0)))
                                .when(t.priority == priority, |d| {
                                    d.border_1().border_color(rgb(p.accent()))
                                })
                                .child(div().size(px(9.)).rounded_full().bg(rgb(priority.color(p))))
                                .on_press(cx.listener(move |n, _, _, cx| {
                                    n.tasks.priority = priority;
                                    cx.notify();
                                }))
                        }),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .mx(px(5.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("DUE DATE"),
                    )
                    .child(
                        button("task-date", p, t.month.is_some())
                            .w(px(115.))
                            .justify_between()
                            .text_size(px(12.))
                            .border_1()
                            .border_color(rgb(p.border))
                            .child(t.due.map_or_else(
                                || "mm/dd/yyyy".to_string(),
                                |d| d.format("%m/%d/%Y").to_string(),
                            ))
                            .child(icon(p, "calendar.svg"))
                            .on_press(cx.listener(move |n, _, _, cx| {
                                n.tasks.month_direction = 0;
                                n.tasks.month = Some(n.tasks.due.unwrap_or(today));
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(7.))
                    .pt(px(5.))
                    .child(
                        button("reset-task", p, false)
                            .child("Cancel")
                            .on_press(cx.listener(|n, _, _, cx| n.tasks.reset(cx))),
                    )
                    .child(
                        button("submit-task", p, true)
                            .h(px(29.))
                            .px(px(12.))
                            .bg(rgb(p.accent()))
                            .text_color(rgb(p.on_accent()))
                            .child(if t.editing.is_some() {
                                "Save changes"
                            } else {
                                "Add task"
                            })
                            .on_press(cx.listener(|n, _, _, cx| n.submit_task(cx))),
                    ),
            )
    }

    fn task_clear_preview(
        &self,
        ids: &[usize],
        today: NaiveDate,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette;
        let count = ids.len();
        let red = Priority::High.color(p);
        div()
            .w(px(width))
            .h(px(height))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.))
            .py(px(6.))
            .text_size(px(13.))
            .text_color(rgb(p.ink()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(p, "trash.svg").text_color(rgb(red)))
                    .child(format!(
                        "Clear {count} completed task{}?",
                        if count == 1 { "" } else { "s" }
                    )),
            )
            .child(
                div()
                    .id("clear-preview")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(self.tasks.ordered().filter(|i| i.stage == Stage::Done).map(
                        |item| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .mb(px(4.))
                                .p(px(8.))
                                .rounded(px(8.))
                                .bg(rgba(red << 8 | 0x18))
                                .border_1()
                                .border_color(rgba(red << 8 | 0x78))
                                .child(icon(p, "task-done.svg").text_color(rgb(red)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .child(item.title.clone()),
                                )
                                .when_some(item.due, |d, date| {
                                    d.child(date_label(item, date, today, p))
                                })
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(rgb(p.muted()))
                            .child("Only the highlighted tasks will be deleted."),
                    )
                    .child(
                        button("cancel-clear", p, false)
                            .h(px(29.))
                            .child("Cancel")
                            .on_press(cx.listener(|n, _, _, cx| {
                                n.tasks.clear_preview = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        button("confirm-clear", p, false)
                            .h(px(29.))
                            .bg(rgba(red << 8 | 0x26))
                            .text_color(rgb(p.warning()))
                            .child(format!("Delete {count}"))
                            .on_press(cx.listener(|n, _, _, cx| {
                                if let Some(ids) = n.tasks.clear_preview.take() {
                                    n.tasks.change(cx, |data| data.clear_done(&ids));
                                }
                            })),
                    ),
            )
    }

    fn task_dates(
        &self,
        month: NaiveDate,
        today: NaiveDate,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.palette;
        let first = month.with_day(1).unwrap();
        let offset = first.weekday().num_days_from_sunday();
        let selected = self.tasks.due;
        let compact = height < 310.;
        let cell = if height < 240. {
            21.
        } else if compact {
            26.
        } else {
            30.
        };
        let grid_width = 7. * (cell + 4.);
        let arrow = |next: bool| {
            let (id, path) = if next {
                ("next-month", "arrow-right.svg")
            } else {
                ("prev-month", "arrow-left.svg")
            };
            button(id, p, false)
                .size(px(27.))
                .child(icon(p, path))
                .on_press(cx.listener(move |n, _, _, cx| {
                    let target = if next {
                        first.checked_add_months(Months::new(1))
                    } else {
                        first.checked_sub_months(Months::new(1))
                    };
                    if target.is_some() {
                        n.tasks.month_direction = if next { 1 } else { -1 };
                        n.tasks.month = target;
                        cx.notify();
                    }
                }))
        };
        let days = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children((0..6).map(|week| {
                div().flex().children((0..7).map(|day| {
                    let date = first.with_day((week * 7 + day + 1u32).saturating_sub(offset));
                    div()
                        .w(px(cell + 4.))
                        .h(px(cell))
                        .flex()
                        .justify_center()
                        .when_some(date, |d, date| {
                            let active = Some(date) == selected;
                            d.child(
                                div()
                                    .id(("due-day", date.day() as usize))
                                    .size(px(cell))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .when(date == today, |d| {
                                        d.border_1()
                                            .border_color(rgb(p.accent()))
                                            .font_weight(FontWeight::BOLD)
                                    })
                                    .when(active, |d| {
                                        d.bg(rgb(p.accent()))
                                            .text_color(rgb(p.on_accent()))
                                            .font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .when(!active, |d| d.hover(move |s| s.bg(rgb(p.selected))))
                                    .child(date.day().to_string())
                                    .on_press(cx.listener(move |n, _, _, cx| {
                                        n.tasks.choose_date(Some(date), cx)
                                    })),
                            )
                        })
                }))
            }));
        let direction = self.tasks.month_direction as f32;
        let grid = div()
            .w(px(grid_width))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(arrow(false))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(first.format("%B %Y").to_string()),
                    )
                    .child(arrow(true)),
            )
            .child(
                div()
                    .flex()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted()))
                    .children(
                        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
                            .map(|label| div().w(px(cell + 4.)).text_center().child(label)),
                    ),
            )
            .child(if cx.reduce_motion() {
                days.into_any_element()
            } else {
                days.with_animation(
                    ("due-month", first.num_days_from_ce() as usize),
                    Animation::new(Duration::from_millis(175))
                        .with_easing(|t| 1. - (1. - t).powi(3)),
                    move |d, t| {
                        d.relative()
                            .left(px(direction * 14. * (1. - t)))
                            .top(px(if direction == 0. { 6. * (1. - t) } else { 0. }))
                            .opacity(0.35 + 0.65 * t)
                    },
                )
                .into_any_element()
            });
        let quick =
            div()
                .w(px(142.))
                .pl(px(16.))
                .border_l_1()
                .border_color(rgba(p.overlay(0x26)))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(p.muted()))
                        .child("DUE DATE"),
                )
                .child(div().mb(px(5.)).font_weight(FontWeight::SEMIBOLD).child(
                    selected.map_or_else(
                        || "Not set".to_owned(),
                        |d| d.format("%b %-d, %Y").to_string(),
                    ),
                ))
                .children(
                    [
                        ("Today", Some(today)),
                        ("Tomorrow", today.checked_add_days(Days::new(1))),
                        ("In a week", today.checked_add_days(Days::new(7))),
                        ("No date", None),
                    ]
                    .into_iter()
                    .map(|(label, date)| {
                        button(label, p, selected == date)
                            .h(px(if height < 240. { 23. } else { 29. }))
                            .justify_between()
                            .child(label)
                            .when(selected == date, |d| d.child(icon(p, "task-done.svg")))
                            .on_press(cx.listener(move |n, _, _, cx| n.tasks.choose_date(date, cx)))
                    }),
                )
                .child(
                    button("close-dates", p, false)
                        .mt(px(5.))
                        .bg(rgba(0))
                        .border_1()
                        .border_color(rgb(p.border))
                        .child("Cancel")
                        .on_press(cx.listener(|n, _, _, cx| {
                            n.tasks.month = None;
                            cx.notify();
                        })),
                );
        div()
            .w(px(width))
            .h(px(height))
            .flex_none()
            .flex()
            .justify_center()
            .items_center()
            .gap(px(18.))
            .text_size(px(13.))
            .text_color(rgb(p.ink()))
            .child(grid)
            .child(quick)
    }
}

impl TaskPanel {
    fn ordered(&self) -> impl Iterator<Item = &Item> + Clone {
        [false, true].into_iter().flat_map(move |done| {
            [true, false].into_iter().flat_map(move |pinned| {
                self.data
                    .items
                    .iter()
                    .filter(move |i| (i.stage == Stage::Done) == done && i.pinned == pinned)
            })
        })
    }
}

impl Item {
    fn drag(&self, palette: Palette) -> CardDrag {
        CardDrag {
            id: self.id,
            title: self.title.clone(),
            palette,
        }
    }
}

fn badge(p: Palette) -> Div {
    div()
        .flex_none()
        .text_size(px(12.))
        .line_height(px(17.))
        .rounded(px(4.))
        .px(px(5.))
        .bg(rgba(p.overlay(0x13)))
        .text_color(rgb(p.muted()))
}

fn date_label(i: &Item, date: NaiveDate, today: NaiveDate, p: Palette) -> Div {
    badge(p)
        .when(i.matches(Filter::Late, today), |d| {
            let red = Priority::High.color(p);
            d.text_color(rgb(red)).bg(rgba(red << 8 | 0x18))
        })
        .child(date.format("%b %-d").to_string())
}

fn empty(label: &'static str, p: Palette) -> Div {
    div()
        .mt(px(16.))
        .text_center()
        .text_color(rgb(p.muted()))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{Filter, Item, NaiveDate, Priority, Stage, Tasks, fs, io};

    #[test]
    fn invalid_legacy_calendar_does_not_overwrite_existing_tasks() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let existing = r#"{"board":true,"items":[]}"#;
        fs::write(dir.join("tasks.json"), existing)?;
        fs::write(dir.join("calendar-tasks.json"), "not JSON")?;
        assert!(Tasks::load(dir).is_err());
        assert!(Tasks::read(dir)?.board);
        assert_eq!(fs::read_to_string(dir.join("tasks.json"))?, existing);
        Ok(())
    }

    #[test]
    fn calendar_import_merges_once_and_preserves_existing_tasks() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let legacy =
            r#"{"2026-10-07":[{"text":"Legacy","done":true},{"text":"Second","done":false}]}"#;
        fs::write(dir.join("calendar-tasks.json"), legacy)?;
        fs::write(
            dir.join("tasks.json"),
            r#"{"board":true,"items":[{"id":9,"title":"Keep","priority":"High","description":"notes","stage":"Doing","pinned":true,"due":null}]}"#,
        )?;
        let mut data = Tasks::load(dir)?;
        assert!(data.board);
        assert_eq!(data.items.len(), 3);
        assert_eq!(data.items[0].stage, Stage::Doing);
        assert_eq!(data.items[0].due, None);
        assert_eq!(data.items[1].id, 10);
        assert_eq!(data.items[1].stage, Stage::Done);
        assert_eq!(data.items[2].stage, Stage::Todo);
        assert_eq!(data.items[2].due, NaiveDate::from_ymd_opt(2026, 10, 7));
        data.clear_done(&[10]);
        data.save(dir)?;
        assert_eq!(Tasks::load(dir)?.items.len(), 2);
        assert_eq!(fs::read_to_string(dir.join("calendar-tasks.json"))?, legacy);
        Ok(())
    }

    #[test]
    fn clear_only_removes_previewed_tasks_that_are_still_done() {
        let mut data = Tasks::default();
        for (id, stage) in [Stage::Done, Stage::Doing, Stage::Done]
            .into_iter()
            .enumerate()
        {
            data.items.push(Item {
                id,
                stage,
                ..Default::default()
            });
        }
        data.clear_done(&[0, 1]);
        assert_eq!(data.items.iter().map(|i| i.id).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn overdue_excludes_today_undated_and_done() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 7).unwrap();
        let mut item = Item::default();
        assert!(!item.matches(Filter::Late, today));
        item.due = Some(today);
        assert!(!item.matches(Filter::Late, today));
        item.due = today.pred_opt();
        item.stage = Stage::Doing;
        assert!(item.matches(Filter::Open, today));
        assert!(item.matches(Filter::Late, today));
        item.stage = Stage::Done;
        assert!(!item.matches(Filter::Late, today));
        assert!(!item.matches(Filter::Open, today));
        assert!(item.matches(Filter::Done, today));
    }

    #[test]
    fn ordering_and_board_changes_persist_without_modifying_the_legacy_file() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let calendar = dir.path().join("calendar-tasks.json");
        fs::write(&calendar, "{}")?;
        let mut data = Tasks::load(dir.path())?;
        assert!(data.items.is_empty());
        data.board = true;
        data.items = (1..=3)
            .map(|id| Item {
                id,
                ..Default::default()
            })
            .collect();
        data.reorder(1, 3);
        data.reorder(1, 1);
        data.update(1, |i| {
            i.stage = Stage::Doing;
            i.title = "Call Ana".into();
            i.description = "Check pricing".into();
            i.due = NaiveDate::from_ymd_opt(2026, 10, 7);
            i.priority = Priority::High;
            i.pinned = true;
        });
        data.save(dir.path())?;
        let saved = Tasks::load(dir.path())?;
        assert!(saved.board);
        assert_eq!(
            saved.items.iter().map(|i| i.id).collect::<Vec<_>>(),
            [2, 3, 1]
        );
        let item = &saved.items[2];
        assert!(item.pinned);
        assert_eq!(item.stage, Stage::Doing);
        assert_eq!(item.priority, Priority::High);
        assert_eq!(item.title, "Call Ana");
        assert_eq!(item.description, "Check pricing");
        assert_eq!(item.due, NaiveDate::from_ymd_opt(2026, 10, 7));
        assert_eq!(fs::read_to_string(calendar)?, "{}");
        Ok(())
    }
}
