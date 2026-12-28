use super::{button::PressFeedback, notch::Notch, palette::Palette};
use chrono::{Datelike, Days, Months, NaiveDate};
use gpui::{prelude::*, *};
use std::{collections::BTreeMap, time::Duration};

pub(super) type Markers = BTreeMap<NaiveDate, Vec<u32>>;

#[derive(Clone, Copy, Default)]
pub(super) struct Calendar {
    selected: Option<NaiveDate>,
    // Browsing doesn't change the agenda until a day is selected.
    browsing: Option<NaiveDate>,
    week: bool,
    pub(super) editing: bool,
    direction: i8,
}

impl Calendar {
    pub(super) fn selected(self, today: NaiveDate) -> NaiveDate {
        self.selected.unwrap_or(today)
    }

    pub(super) fn select(&mut self, date: NaiveDate, today: NaiveDate) {
        self.selected = (date != today).then_some(date);
        self.browsing = None;
        self.direction = 0;
    }

    fn visible(self, today: NaiveDate) -> NaiveDate {
        self.browsing.unwrap_or_else(|| self.selected(today))
    }

    pub(super) fn visible_range(self, today: NaiveDate) -> std::ops::RangeInclusive<NaiveDate> {
        if self.week {
            let days = self.week_days(today);
            days[0].unwrap_or(NaiveDate::MIN)..=days[6].unwrap_or(NaiveDate::MAX)
        } else {
            let first = first_of_month(self.visible(today));
            first
                ..=first
                    .checked_add_months(Months::new(1))
                    .and_then(|d| d.pred_opt())
                    .unwrap_or(NaiveDate::MAX)
        }
    }

    fn adjacent(self, today: NaiveDate, next: bool) -> Option<NaiveDate> {
        let date = self.visible(today);
        if self.week {
            if next {
                date.checked_add_days(Days::new(7))
            } else {
                date.checked_sub_days(Days::new(7))
            }
        } else {
            let (previous, following) = adjacent_months(first_of_month(date));
            if next { following } else { previous }
        }
    }

    fn week_days(self, today: NaiveDate) -> [Option<NaiveDate>; 7] {
        let date = self.visible(today);
        let weekday = date.weekday().num_days_from_sunday() as i64;
        std::array::from_fn(|i| date.checked_add_signed(chrono::Duration::days(i as i64 - weekday)))
    }

    pub(super) fn grid(
        self,
        today: NaiveDate,
        markers: &Markers,
        p: Palette,
        cx: &Context<Notch>,
    ) -> Div {
        let visible = self.visible(today);
        let month = first_of_month(visible);
        let arrow = |next: bool| {
            let (id, path) = if next {
                ("calendar-next", "arrow-right.svg")
            } else {
                ("calendar-prev", "arrow-left.svg")
            };
            control(id, p)
                .size(px(26.))
                .px_0()
                .child(p.icon(path, 15.))
                .when_some(self.adjacent(today, next), |d, date| {
                    d.on_press(cx.listener(move |n, _, _, cx| {
                        if let Some(cal) = &mut n.calendar {
                            cal.browsing = Some(date);
                            cal.direction = if next { 1 } else { -1 };
                            cx.notify();
                        }
                    }))
                })
        };
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .flex_none()
            .child(
                div()
                    .flex_1()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(visible.format("%B %Y").to_string()),
            )
            .child(
                control("calendar-today", p)
                    .px(px(10.))
                    .border_1()
                    .border_color(rgb(p.border))
                    .child("Today")
                    .on_press(
                        cx.listener(move |n, _, _, cx| n.select_calendar_date(today, today, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .rounded(px(8.))
                    .p(px(2.))
                    .border_1()
                    .border_color(rgb(p.border))
                    .children([(false, "calendar.svg"), (true, "calendar-week.svg")].map(
                        |(week, path)| {
                            let active = week == self.week;
                            control(("calendar-mode", week as usize), p)
                                .w(px(29.))
                                .h(px(23.))
                                .px_0()
                                .bg(if active {
                                    rgba(p.accent() << 8 | 0x30)
                                } else {
                                    rgba(0)
                                })
                                .child(p.icon(path, 15.))
                                .on_press(cx.listener(move |n, _, _, cx| {
                                    if let Some(cal) = &mut n.calendar
                                        && cal.week != week
                                    {
                                        cal.week = week;
                                        cal.direction = 0;
                                        cal.browsing = None;
                                        cx.notify();
                                    }
                                }))
                        },
                    )),
            )
            .child(arrow(false))
            .child(arrow(true));

        let dates = if self.week {
            div()
                .flex()
                .gap(px(5.))
                .children(self.week_days(today).into_iter().map(|date| {
                    match date {
                        Some(date) => self
                            .day(date, today, markers, p, 58., cx)
                            .into_any_element(),
                        None => div().flex_1().into_any_element(),
                    }
                }))
        } else {
            let days = month_grid(month);
            let rows = if days[35].is_some() { 6 } else { 5 };
            let height = if rows == 6 { 25. } else { 29. };
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .h(px(21.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.muted()))
                        .children(
                            ["SU", "MO", "TU", "WE", "TH", "FR", "SA"]
                                .map(|s| div().flex_1().text_center().child(s)),
                        ),
                )
                .children(days.as_chunks::<7>().0.iter().take(rows).map(|row| {
                    div().flex().h(px(height)).children(row.iter().map(|date| {
                        match date {
                            Some(date) => self
                                .day(*date, today, markers, p, height, cx)
                                .into_any_element(),
                            None => div().flex_1().into_any_element(),
                        }
                    }))
                }))
        };
        let direction = self.direction as f32;
        let first = if self.week {
            self.week_days(today)[0].unwrap_or(visible)
        } else {
            month
        };
        let id = if self.week {
            "calendar-week"
        } else {
            "calendar-month"
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(7.))
            .child(toolbar)
            .child(if cx.reduce_motion() {
                dates.into_any_element()
            } else {
                dates
                    .with_animation(
                        (id, first.num_days_from_ce() as usize),
                        Animation::new(Duration::from_millis(165))
                            .with_easing(|t| 1. - (1. - t).powi(3)),
                        move |d, t| {
                            d.relative()
                                .left(px(direction * 12. * (1. - t)))
                                .opacity(0.45 + 0.55 * t)
                        },
                    )
                    .into_any_element()
            })
    }

    fn day(
        self,
        date: NaiveDate,
        today: NaiveDate,
        markers: &Markers,
        p: Palette,
        height: f32,
        cx: &Context<Notch>,
    ) -> Stateful<Div> {
        let selected = self.selected(today) == date;
        let current = date == today;
        let colors = markers.get(&date).map(Vec::as_slice).unwrap_or_default();
        let diameter = if height < 28. { 16. } else { 20. };
        div()
            .id(("calendar-day", date.num_days_from_ce() as usize))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(height))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .cursor_pointer()
            .when(self.week, |d| {
                d.bg(rgb(p.card))
                    .border_1()
                    .border_color(rgba(0))
                    .gap(px(2.))
            })
            .when(selected, |d| {
                d.bg(rgba(p.accent() << 8 | 0x26))
                    .when(self.week, |d| d.border_color(rgb(p.accent())))
            })
            .hover(move |s| s.bg(rgb(p.hover)))
            .when(self.week, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(10.))
                        .line_height(px(13.))
                        .text_color(rgb(p.muted()))
                        .child(date.format("%a").to_string().to_uppercase()),
                )
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .when(!self.week, |d| {
                        d.size(px(diameter))
                            .line_height(px(diameter))
                            .text_size(px(12.))
                            .when(current, |d| {
                                d.bg(rgb(p.accent()))
                                    .text_color(rgb(p.on_accent()))
                                    .font_weight(FontWeight::BOLD)
                            })
                    })
                    .when(self.week, |d| {
                        d.text_size(px(16.))
                            .line_height(px(21.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(current || selected, |d| d.text_color(rgb(p.accent())))
                    })
                    .child(date.day().to_string()),
            )
            // Month numbers stay centered regardless of the task count.
            .when(self.week || !colors.is_empty(), |d| {
                d.child(marker_strip(colors, p, self.week))
            })
            .on_press(cx.listener(move |n, _, _, cx| n.select_calendar_date(date, today, cx)))
    }
}

const MAX_VISIBLE_MARKERS: usize = 5;

fn split_markers(colors: &[u32]) -> (&[u32], usize) {
    let visible = colors.len().min(MAX_VISIBLE_MARKERS);
    (&colors[..visible], colors.len() - visible)
}

fn marker_strip(colors: &[u32], p: Palette, week: bool) -> Div {
    let (visible, extra) = split_markers(colors);
    let dot = if week { 4. } else { 3. };
    div()
        .w_full()
        .h(px(9.))
        .flex_none()
        .flex()
        .when(week, |d| d.items_center())
        .when(!week, |d| d.absolute().bottom(px(1.)).items_end())
        .justify_center()
        .gap(px(2.))
        .children(visible.iter().map(|&color| {
            div()
                .flex_none()
                .size(px(dot))
                .rounded_full()
                .bg(rgb(color))
        }))
        .when(extra > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(px(9.))
                    .line_height(px(9.))
                    .text_color(rgb(p.muted()))
                    .child(format!("+{extra}")),
            )
        })
}

fn control(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(26.))
        .rounded(px(7.))
        .bg(rgb(p.card))
        .text_size(px(12.))
        .text_color(rgb(p.muted()))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(p.hover)))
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
    use super::{Calendar, NaiveDate, first_of_month, month_grid, split_markers};
    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn marker_strip_keeps_each_task_color_and_counts_overflow() {
        let colors = [
            0xff0000, 0x888888, 0xff0000, 0x888888, 0x888888, 0x00ff00, 0xffbf55,
        ];
        assert_eq!(split_markers(&colors[..0]), (&colors[..0], 0));
        assert_eq!(split_markers(&colors[..2]), (&colors[..2], 0));
        assert_eq!(split_markers(&colors[..5]), (&colors[..5], 0));
        assert_eq!(split_markers(&colors), (&colors[..5], 2));
    }

    #[test]
    fn sunday_first_month_handles_leap_dates_and_six_rows() {
        let feb = month_grid(date(2024, 2, 1));
        assert_eq!(feb[..4], [None; 4]);
        assert_eq!(feb[4], Some(date(2024, 2, 1)));
        assert_eq!(feb[32], Some(date(2024, 2, 29)));
        assert!(feb[33..].iter().all(Option::is_none));
        let may = month_grid(date(2026, 5, 1));
        assert_eq!(may[35], Some(date(2026, 5, 31)));
        assert_eq!(may[36], None);
    }

    #[test]
    fn week_browsing_crosses_years_without_changing_agenda() {
        let today = date(2026, 12, 30);
        let mut c = Calendar {
            week: true,
            ..Default::default()
        };
        assert_eq!(c.week_days(today)[0], Some(date(2026, 12, 27)));
        assert_eq!(c.week_days(today)[6], Some(date(2027, 1, 2)));
        c.browsing = c.adjacent(today, true);
        assert_eq!(c.week_days(today)[0], Some(date(2027, 1, 3)));
        assert_eq!(c.selected(today), today);
        assert_eq!(c.adjacent(today, false), Some(today));
        c.select(date(2027, 1, 4), today);
        assert_eq!(c.selected(today), date(2027, 1, 4));
        c.select(today, today);
        assert_eq!(c.selected(date(2026, 12, 31)), date(2026, 12, 31));
    }

    #[test]
    fn month_navigation_does_not_change_the_selected_day() {
        let today = date(2026, 12, 31);
        let mut c = Calendar::default();
        c.browsing = c.adjacent(today, true);
        assert_eq!(c.visible(today), date(2027, 1, 1));
        assert_eq!(c.adjacent(today, false), Some(first_of_month(today)));
        assert_eq!(c.selected(today), today);
    }
}
