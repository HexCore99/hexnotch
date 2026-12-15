use crate::ui::button::PressFeedback;
use chrono::{Datelike, Days, Months, NaiveDate};
use gpui::{prelude::*, *};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path};

use super::{notch::Notch, settings::text_input::TextInput};

const COLUMN_GAP: f32 = 12.;
const PADDING: f32 = 4.;

struct CalendarLayout {
    agenda: f32,
    title: f32,
    weekdays: f32,
    footer: f32,
    row: f32,
    day: f32,
}

impl CalendarLayout {
    fn new(body: Size<f32>) -> Self {
        let available = (body.width - 2. * COLUMN_GAP - 1.).max(0.);
        let agenda = (available * 0.44).round();
        let height = (body.height - 2. * PADDING).max(0.);
        let scale = (height / 212.).min(1.);
        let title = (28. * scale).round();
        let weekdays = (20. * scale).round();
        let footer = (18. * scale).round();
        let row = ((height - title - weekdays - footer) / 6.).max(0.);
        let day = row.min((available - agenda) / 7.).min(32.).floor();
        Self {
            agenda,
            title,
            weekdays,
            footer,
            row,
            day,
        }
    }
}
const WEEKDAYS: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

#[derive(Clone, Serialize, Deserialize)]
struct Item {
    text: String,
    done: bool,
}

type Tasks = BTreeMap<NaiveDate, Vec<Item>>;

fn load(directory: &Path) -> io::Result<Tasks> {
    match fs::read(directory.join("calendar-tasks.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Tasks::new()),
        Err(e) => Err(e),
    }
}

fn save(directory: &Path, tasks: &Tasks) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let temp = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(temp.as_file(), tasks)?;
    temp.persist(directory.join("calendar-tasks.json"))?;
    Ok(())
}

pub(super) struct Agenda {
    pub(super) input: Entity<TextInput>,
    tasks: Tasks,
    error: Option<&'static str>,
    scroll: ScrollHandle,
}

impl Agenda {
    pub(super) fn new(cx: &mut Context<Notch>) -> Self {
        let owner = cx.weak_entity();
        let tasks = crate::appearance::settings_directory().and_then(|dir| load(&dir).ok());
        Self {
            input: cx.new(|cx| TextInput::new("calendar-entry", "Add a task", cx).in_notch(owner)),
            error: tasks.is_none().then_some("Can’t load tasks"),
            tasks: tasks.unwrap_or_default(),
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn reset(&self, cx: &mut Context<Notch>) {
        self.input.update(cx, |input, cx| input.clear(cx));
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn change(
        &mut self,
        date: NaiveDate,
        change: impl FnOnce(&mut Vec<Item>),
        cx: &mut Context<Notch>,
    ) -> bool {
        let result = (|| -> io::Result<Tasks> {
            let dir = crate::appearance::settings_directory()
                .ok_or_else(|| io::Error::other("Missing settings folder"))?;
            let mut tasks = load(&dir)?;
            let list = tasks.entry(date).or_default();
            change(list);
            if list.is_empty() {
                tasks.remove(&date);
            }
            save(&dir, &tasks)?;
            Ok(tasks)
        })();
        cx.notify();
        match result {
            Ok(tasks) => {
                self.tasks = tasks;
                self.error = None;
                true
            }
            Err(_) => {
                self.error = Some("Couldn’t save tasks");
                false
            }
        }
    }

    fn add(&mut self, date: NaiveDate, cx: &mut Context<Notch>) {
        let text = self.input.read(cx).value().trim().to_owned();
        if !text.is_empty()
            && self.change(date, |list| list.insert(0, Item { text, done: false }), cx)
        {
            self.reset(cx);
        }
    }

    fn panel(
        &self,
        date: NaiveDate,
        today: NaiveDate,
        theme: super::palette::Palette,
        width: f32,
        cx: &Context<Notch>,
    ) -> Div {
        let muted = theme.muted();
        let items = self.tasks.get(&date).map_or(&[][..], Vec::as_slice);
        let count = items.iter().filter(|t| !t.done).count();
        let status = self.error.map(str::to_owned).unwrap_or_else(|| {
            if items.is_empty() {
                date.format("%B %Y").to_string()
            } else {
                format!("{} of {} done", items.len() - count, items.len())
            }
        });
        let header = div()
            .flex()
            .gap(px(8.))
            .items_center()
            .child(
                div()
                    .text_size(px(32.))
                    .font_weight(FontWeight::BOLD)
                    .child(date.day().to_string()),
            )
            .child(
                div()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(theme.accent()))
                            .child(date.format("%A").to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(if self.error.is_some() {
                                theme.warning()
                            } else {
                                muted
                            }))
                            .child(status),
                    ),
            );
        let list = div()
            .id("calendar-tasks")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .when(items.is_empty(), |d| {
                d.flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(muted))
                    .text_size(px(12.))
                    .child(if date == today {
                        "No tasks today"
                    } else {
                        "No tasks on this day"
                    })
            })
            .children(items.iter().enumerate().map(|(index, item)| {
                div()
                    .id(("task", index))
                    .flex()
                    .py(px(5.))
                    .gap(px(4.))
                    .items_center()
                    .child(
                        div()
                            .id("toggle")
                            .size(px(16.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(if item.done { theme.accent() } else { 0x777783 }))
                            .cursor_pointer()
                            .hover(|d| d.border_color(rgb(theme.accent())))
                            .when(item.done, |d| {
                                d.bg(rgb(theme.accent()))
                                    .text_color(rgb(theme.on_accent()))
                                    .text_size(px(12.))
                                    .child("✓")
                            })
                            .on_press(cx.listener(move |n, _, _, cx| {
                                n.agenda.change(
                                    date,
                                    |tasks| {
                                        if let Some(t) = tasks.get_mut(index) {
                                            t.done = !t.done
                                        }
                                    },
                                    cx,
                                );
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .when(item.done, |d| d.text_color(rgb(muted)).line_through())
                            .child(item.text.clone()),
                    )
                    .child(
                        div()
                            .id("delete")
                            .text_size(px(15.))
                            .text_color(rgb(muted))
                            .px(px(3.))
                            .cursor_pointer()
                            .hover(|d| d.text_color(rgb(theme.warning())))
                            .child("×")
                            .on_press(cx.listener(move |n, _, _, cx| {
                                n.agenda.change(
                                    date,
                                    |tasks| {
                                        if index < tasks.len() {
                                            tasks.remove(index);
                                        }
                                    },
                                    cx,
                                );
                            })),
                    )
            }));
        div()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(header)
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .on_key_down(cx.listener(move |n, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "enter" {
                            n.agenda.add(date, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(div().flex_1().min_w_0().child(self.input.clone()))
                    .child(
                        div()
                            .id("add-task")
                            .size(px(26.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(theme.selected))
                            .text_color(rgb(theme.accent()))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(theme.hover)))
                            .text_size(px(19.))
                            .child("+")
                            .on_press(cx.listener(move |n, _, _, cx| n.agenda.add(date, cx))),
                    ),
            )
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Calendar {
    selected: Option<NaiveDate>,
}

impl Calendar {
    fn month(self, today: NaiveDate) -> NaiveDate {
        first_of_month(self.selected.unwrap_or(today))
    }

    pub fn show_month(&mut self, month: NaiveDate, today: NaiveDate) {
        self.selected = (month != first_of_month(today)).then_some(month);
    }

    fn select(notch: &mut Notch, date: NaiveDate, today: NaiveDate, cx: &mut Context<Notch>) {
        if let Some(cal) = &mut notch.calendar {
            if cal.selected.unwrap_or(today) != date {
                notch.agenda.reset(cx);
            }
            cal.selected = (date != today).then_some(date);
            cx.notify();
        }
    }

    pub(super) fn panel(
        self,
        today: NaiveDate,
        agenda: &Agenda,
        theme: super::palette::Palette,
        body: Size<f32>,
        cx: &Context<Notch>,
    ) -> Div {
        let layout = CalendarLayout::new(body);
        let muted = theme.muted();
        let selected = self.selected.unwrap_or(today);
        let month = self.month(today);
        let (previous, next) = adjacent_months(month);
        let days = month_grid(month);
        let grid = div()
            .flex_1()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(layout.title))
                    .flex_none()
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_size(px(13.))
                    .child(month_arrow(
                        theme,
                        "previous-month",
                        "‹",
                        previous,
                        today,
                        layout.title,
                        cx,
                    ))
                    .child(month.format("%B %Y").to_string())
                    .child(month_arrow(
                        theme,
                        "next-month",
                        "›",
                        next,
                        today,
                        layout.title,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .h(px(layout.weekdays))
                    .flex_none()
                    .items_center()
                    .text_size(px(10.))
                    .text_color(rgb(muted))
                    .children(WEEKDAYS.map(|day| cell().child(day))),
            )
            .children(days.as_chunks::<7>().0.iter().map(|week| {
                div()
                    .flex()
                    .h(px(layout.row))
                    .flex_none()
                    .children(week.iter().map(|&day| {
                        cell().when_some(day, |cell, date| {
                            let marked = agenda.tasks.contains_key(&date);
                            cell.child(
                                div()
                                    .id(("day", date.day()))
                                    .relative()
                                    .size(px(layout.day))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .text_size(px(if layout.day < 20. { 10. } else { 12. }))
                                    .cursor_pointer()
                                    .when(date == today, |d| {
                                        d.text_color(rgb(theme.accent()))
                                            .border_1()
                                            .border_color(rgb(theme.accent()))
                                    })
                                    .when(date == selected, |d| {
                                        d.bg(rgb(theme.accent())).text_color(rgb(theme.on_accent()))
                                    })
                                    .when(date != selected, |d| {
                                        d.hover(|d| d.bg(rgba(theme.overlay(0x22))))
                                    })
                                    .child(date.day().to_string())
                                    .when(marked, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .bottom(px(0.))
                                                .size(px(if layout.day < 20. { 2. } else { 3. }))
                                                .rounded_full()
                                                .bg(rgb(if date == selected {
                                                    theme.on_accent()
                                                } else {
                                                    theme.accent()
                                                })),
                                        )
                                    })
                                    .on_press(cx.listener(move |n, _, _, cx| {
                                        Self::select(n, date, today, cx)
                                    })),
                            )
                        })
                    }))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(10.))
                    .text_color(rgb(muted))
                    .h(px(layout.footer))
                    .flex_none()
                    .child(format!("Week {}", selected.iso_week().week()))
                    .child(
                        div()
                            .id("today")
                            .cursor_pointer()
                            .text_color(rgb(theme.accent()))
                            .child("Today")
                            .on_press(
                                cx.listener(move |n, _, _, cx| Self::select(n, today, today, cx)),
                            ),
                    ),
            );
        div()
            .w(px(body.width))
            .h(px(body.height))
            .flex_none()
            .flex()
            .py(px(PADDING))
            .gap(px(COLUMN_GAP))
            .child(agenda.panel(selected, today, theme, layout.agenda, cx))
            .child(div().w(px(1.)).flex_none().bg(rgba(theme.overlay(0x20))))
            .child(grid)
    }
}

fn cell() -> Div {
    div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .justify_center()
}

fn month_arrow(
    theme: super::palette::Palette,
    id: &'static str,
    icon: &'static str,
    month: Option<NaiveDate>,
    today: NaiveDate,
    height: f32,
    cx: &Context<Notch>,
) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(30.))
        .h(px(height))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_size(px(height.min(26.)))
        .child(icon)
        .when(month.is_none(), |arrow| arrow.opacity(0.4))
        .when_some(month, |arrow, month| {
            arrow
                .cursor_pointer()
                .hover(|style| style.bg(rgba(theme.overlay(0x20))))
                .on_press(cx.listener(move |notch, _, _, cx| {
                    notch.show_calendar_month(month, today, cx);
                }))
        })
}

fn first_of_month(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("every month has a first day")
}

fn adjacent_months(month: NaiveDate) -> (Option<NaiveDate>, Option<NaiveDate>) {
    let one_month = Months::new(1);
    (
        month.checked_sub_months(one_month),
        month.checked_add_months(one_month),
    )
}

fn month_grid(month: NaiveDate) -> [Option<NaiveDate>; 42] {
    let start = month.weekday().num_days_from_sunday() as usize;
    std::array::from_fn(|slot: usize| {
        let offset = slot.checked_sub(start)?;
        month
            .checked_add_days(Days::new(offset as u64))
            .filter(|day| day.month() == month.month())
    })
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{Calendar, adjacent_months, month_grid};

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn calendar_fits_six_weeks_at_all_open_sizes() {
        use crate::notch_geometry::{CHROME_HEIGHT, MAX_OPEN_HEIGHT, MAX_OPEN_WIDTH};
        for width in [480, 620, MAX_OPEN_WIDTH] {
            for height in 211..=MAX_OPEN_HEIGHT {
                let body = gpui::size(width as f32 - 48., height as f32 - CHROME_HEIGHT);
                let layout = super::CalendarLayout::new(body);
                let grid = body.width - layout.agenda - 2. * super::COLUMN_GAP - 1.;
                assert!(layout.agenda >= 175. && grid >= 7. * layout.day);
                assert!(layout.day >= 15. && layout.day <= layout.row);
                let used = layout.title
                    + layout.weekdays
                    + layout.footer
                    + 6. * layout.row
                    + 2. * super::PADDING;
                assert!((used - body.height).abs() < 0.01);
            }
        }
    }

    #[test]
    fn tasks_survive_reopening_and_removing_another_date() {
        let dir = tempfile::tempdir().unwrap();
        let first = date(2026, 12, 31);
        let second = date(2027, 1, 1);
        let mut tasks = super::load(dir.path()).unwrap();
        for day in [first, second] {
            tasks.insert(
                day,
                vec![super::Item {
                    text: "Review notes".into(),
                    done: day == second,
                }],
            );
        }
        super::save(dir.path(), &tasks).unwrap();
        let mut restored = super::load(dir.path()).unwrap();
        assert!(!restored[&first][0].done);
        restored.remove(&first);
        super::save(dir.path(), &restored).unwrap();
        let saved = super::load(dir.path()).unwrap();
        assert!(!saved.contains_key(&first));
        assert!(saved[&second][0].done);
        assert_eq!(saved[&second][0].text, "Review notes");
    }

    #[test]
    fn sunday_first_grid_handles_leap_february_and_six_row_months() {
        let leap_february = month_grid(date(2024, 2, 1));
        assert_eq!(leap_february[..4], [None; 4]);
        assert_eq!(leap_february[4], Some(date(2024, 2, 1)));
        assert_eq!(leap_february[32], Some(date(2024, 2, 29)));
        assert!(leap_february[33..].iter().all(Option::is_none));

        let may = month_grid(date(2026, 5, 1));
        assert_eq!(may[35], Some(date(2026, 5, 31)));
        assert_eq!(may[36], None);
    }

    #[test]
    fn navigation_crosses_years_and_current_month_follows_today() {
        let december = date(2026, 12, 1);
        let january = date(2027, 1, 1);
        assert_eq!(adjacent_months(december).1, Some(january));
        assert_eq!(adjacent_months(january).0, Some(december));

        let mut calendar = Calendar::default();
        assert_eq!(calendar.month(date(2026, 12, 31)), december);
        assert_eq!(calendar.month(january), january);
        calendar.show_month(december, january);
        assert_eq!(calendar.month(date(2027, 2, 1)), december);
        calendar.show_month(january, january);
        assert_eq!(calendar.month(date(2027, 2, 1)), date(2027, 2, 1));
    }
}
