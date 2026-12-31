use adhan::Prayer;
use chrono::{DateTime, TimeDelta, Utc};
use gpui::{prelude::*, *};

use crate::prayer::{
    DaySchedule, PRAYER_NAMES, PRAYERS, PrayerReminder, Schedule, ScheduledPrayer, Waqt,
};

use super::palette::Palette;

const GOLD: u32 = 0xffcf82;
const DOT_RADIUS: f32 = 4.;
const ICONS: [&str; PRAYERS.len()] = [
    "prayer/fajr.svg",
    "brightness.svg",
    "prayer/asr.svg",
    "prayer/maghrib.svg",
    "moon.svg",
];

pub(super) fn reminder_banner(theme: Palette, reminder: PrayerReminder) -> Div {
    div()
        .max_w(px(248.0))
        .truncate()
        .text_size(px(14.0))
        .text_color(rgb(if theme.light() { 0x895400 } else { GOLD }))
        .child(reminder.message())
}

// The skyline is one embedded full-color image. Only the sky and light source
// change with the schedule, so resizing the notch reuses the same artwork.
pub(super) fn panorama(prayer: Prayer, height: f32, art_height: f32) -> Div {
    let (zenith, horizon, shade, sun_y) = match prayer {
        Prayer::Fajr => (0x4559a2, 0xffc4b3, 0x242342, 0.60),
        Prayer::Dhuhr => (0x2782bc, 0xabe5dd, 0x102e4b, 0.28),
        Prayer::Asr => (0x557eb5, 0xffc578, 0x222d49, 0.48),
        Prayer::Maghrib => (0x753e90, 0xff8442, 0x30203f, 0.70),
        _ => (0x151c50, 0x6666b6, 0x161937, 0.),
    };
    let radius = px(14.);
    let art_width = art_height * 340. / 112.;
    let sun = art_height * 0.23;
    div()
        .relative()
        .w_full()
        .flex_none()
        .h(px(height))
        .rounded(radius)
        .bg(linear_gradient(
            180.,
            linear_color_stop(rgb(zenith), 0.),
            linear_color_stop(rgb(horizon), 0.87),
        ))
        .child(
            div()
                .absolute()
                .right_0()
                .bottom_0()
                .w(px(art_width))
                .h(px(art_height))
                .overflow_hidden()
                .when(prayer == Prayer::Isha, |sky| {
                    sky.child(
                        svg()
                            .path("prayer/night.svg")
                            .size_full()
                            .text_color(rgb(0xfff1c7)),
                    )
                })
                .when(sun_y > 0., |sky| {
                    sky.child(
                        div()
                            .absolute()
                            .left(px(art_width * 0.42 - sun / 2.))
                            .top(px(art_height * sun_y - sun / 2.))
                            .size(px(sun))
                            .rounded_full()
                            .bg(rgb(0xfff5c8))
                            .shadow(vec![BoxShadow {
                                color: rgba(0xffde8590).into(),
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(sun),
                                spread_radius: px(sun * 0.25),
                                inset: false,
                            }]),
                    )
                })
                .child(
                    img("prayer/skyline.svg")
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_br(radius),
                ),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(rgba(shade << 8 | 255), 0.22),
                    linear_color_stop(rgba(shade << 8), 0.56),
                )),
        )
}

pub(super) fn panel(
    schedule: &Schedule,
    now: DateTime<Utc>,
    theme: Palette,
    bounds: Size<f32>,
) -> Div {
    let local_date = now.with_timezone(&schedule.city.zone).date_naive();
    let active = schedule.active_waqt(now);
    let next = schedule.next(now);
    let shown = active.as_ref().map(|waqt| waqt.prayer).or(next);
    let day = shown.map(|prayer| prayer.day).or_else(|| schedule.today());
    let name = shown.map_or("Unavailable", |prayer| PRAYER_NAMES[prayer.index]);
    let phase = shown.map_or(Prayer::Isha, |prayer| PRAYERS[prayer.index]);
    let label = if active.is_some() {
        "CURRENT PRAYER"
    } else if day.is_some_and(|day| day.date > local_date) {
        "TOMORROW"
    } else if next.is_some() {
        "UP NEXT"
    } else {
        "PRAYER TIMES"
    };
    let countdown = active
        .as_ref()
        .map(|waqt| waqt.end)
        .or_else(|| next.map(|p| p.time));
    let compact = bounds.height < 177.;
    let row_height = if compact {
        60.
    } else {
        (bounds.height * 0.39).clamp(73., 96.)
    };
    let height = (bounds.height - row_height - 10.).min(bounds.width * 0.41);
    let title_size = (height * 0.34).clamp(24., 42.);
    // Limit the skyline on narrow pages so it stays clear of the text.
    let hero = panorama(phase, height, height.min(bounds.width * 0.27))
        .flex()
        .flex_col()
        .justify_center()
        .px(px(if compact { 15. } else { 20. }))
        .text_color(rgb(0xffffff))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(rgb(GOLD))
                .text_size(px(if compact { 10. } else { 11. }))
                .line_height(px(14.))
                .child(div().size(px(6.)).rounded_full().bg(rgb(GOLD)))
                .child(label),
        )
        .child(
            div()
                .text_size(px(if shown.is_some() { title_size } else { 21. }))
                .line_height(px(title_size * 1.24))
                .child(name),
        )
        .when_some(countdown, |hero, end| {
            let remaining = format_countdown(end - now);
            hero.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(if compact { 12. } else { 14. }))
                    .line_height(px(18.))
                    .mt(px(if compact { 1. } else { 4. }))
                    .child(svg().path("clock.svg").size(px(14.)).text_color(rgb(GOLD)))
                    .child(if active.is_some() {
                        format!("{remaining} left")
                    } else {
                        format!("Starts in {remaining}")
                    }),
            )
        });

    div()
        .w(px(bounds.width))
        .h(px(bounds.height))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(7.))
        .child(hero)
        .child(timeline(
            schedule,
            day,
            active.as_ref(),
            next,
            now,
            theme,
            row_height,
        ))
}

fn timeline(
    schedule: &Schedule,
    day: Option<&DaySchedule>,
    active: Option<&Waqt<'_>>,
    next: Option<ScheduledPrayer<'_>>,
    now: DateTime<Utc>,
    theme: Palette,
    height: f32,
) -> Div {
    let gold = if theme.light() { 0x895400 } else { GOLD };
    let reached = reached_checkpoints(day, now);
    let position = active
        .map(|waqt| waqt.prayer)
        .or_else(|| schedule.previous(now))
        .filter(|prayer| day.is_some_and(|day| day.date == prayer.day.date))
        .map(|prayer| progress_position(prayer, next, now));
    let compact = height < 70.;
    div()
        .w_full()
        .h(px(height))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(if compact { 3. } else { 5. }))
        .child(progress_track(theme, gold, reached, position))
        .child(
            div()
                .flex()
                .flex_1()
                .w_full()
                .children(PRAYER_NAMES.into_iter().enumerate().map(|(index, name)| {
                    let lit = active.is_some_and(|waqt| waqt.prayer.index == index);
                    let time = day
                        .and_then(|day| {
                            day.times[index].map(|time| {
                                let local = time.with_timezone(&schedule.city.zone);
                                let suffix = if local.date_naive() > day.date {
                                    " +1"
                                } else {
                                    ""
                                };
                                format!("{}{suffix}", local.format("%H:%M"))
                            })
                        })
                        .unwrap_or_else(|| "—".to_owned());
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .items_center()
                        .gap(px(if compact { 0. } else { 2. }))
                        .rounded(px(11.))
                        .when(lit, |tile| tile.bg(rgba(gold << 8 | 32)))
                        .child(
                            svg()
                                .path(ICONS[index])
                                .size(px(if compact { 15. } else { 19. }))
                                .text_color(rgb(if lit { gold } else { theme.ink() })),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(12.))
                                .line_height(px(15.))
                                .text_color(rgb(if lit { gold } else { theme.muted() }))
                                .child(name),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(if compact { 14. } else { 16. }))
                                .line_height(px(18.))
                                .text_color(rgb(if lit { gold } else { theme.ink() }))
                                .child(time),
                        )
                })),
        )
}

fn progress_track(
    theme: Palette,
    gold: u32,
    reached: [bool; PRAYERS.len()],
    position: Option<f32>,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let width = f32::from(bounds.size.width);
            let start = width * prayer_position(0);
            let end = width - DOT_RADIUS;
            let marker = position.map(|p| marker_x(p, width));
            let filled = marker.or_else(|| {
                reached
                    .iter()
                    .rposition(|&lit| lit)
                    .map(|i| width * prayer_position(i))
            });
            let diameter = 2. * DOT_RADIUS;
            let mut paint = |x, y, w, h, color| {
                let rect = Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)));
                window.paint_quad(fill(rect, rgb(color)).corner_radii(px(h / 2.)));
            };
            paint(start, 3., end - start, 2., theme.border);
            if let Some(x) = filled {
                paint(start, 3., x - start, 2., gold);
            }
            for (index, lit) in reached.into_iter().enumerate() {
                let x = width * prayer_position(index);
                paint(
                    x - DOT_RADIUS,
                    0.,
                    diameter,
                    diameter,
                    if lit { gold } else { theme.border },
                );
                if !lit {
                    paint(x - 3., 1., 6., 6., theme.color());
                }
            }
            if let Some(x) = marker {
                paint(
                    x - DOT_RADIUS,
                    0.,
                    diameter,
                    diameter,
                    if theme.light() { 0x007367 } else { 0x79ead8 },
                );
            }
        },
    )
    .flex_none()
    .w_full()
    .h(px(DOT_RADIUS * 2.))
}

fn prayer_position(index: usize) -> f32 {
    (index as f32 + 0.5) / PRAYER_NAMES.len() as f32
}

fn marker_x(position: f32, width: f32) -> f32 {
    // Reserve the dot's radius gradually after Isha so it keeps moving
    // until Fajr without shifting any of the five checkpoints.
    let isha = prayer_position(PRAYERS.len() - 1);
    let overnight = ((position - isha) / (1. - isha)).clamp(0., 1.);
    position * width - DOT_RADIUS * overnight
}

fn progress_position(
    prayer: ScheduledPrayer<'_>,
    next: Option<ScheduledPrayer<'_>>,
    now: DateTime<Utc>,
) -> f32 {
    let start = prayer_position(prayer.index);
    let Some(next) = next else { return start };
    let end = if next.day.date == prayer.day.date {
        prayer_position(next.index).max(start)
    } else if PRAYERS[prayer.index] == Prayer::Isha && PRAYERS[next.index] == Prayer::Fajr {
        1.0
    } else {
        start
    };

    let elapsed = (now - prayer.time).as_seconds_f64();
    let duration = (next.time - prayer.time).as_seconds_f64();
    start + (end - start) * (elapsed / duration) as f32
}

fn reached_checkpoints(day: Option<&DaySchedule>, now: DateTime<Utc>) -> [bool; PRAYERS.len()] {
    day.map_or([false; PRAYERS.len()], |day| {
        day.times.map(|time| time.is_some_and(|start| start <= now))
    })
}

fn format_countdown(remaining: TimeDelta) -> String {
    let seconds = remaining.num_seconds() + i64::from(remaining.subsec_nanos() > 0);
    let minutes = (seconds + 59) / 60;
    if seconds < 60 {
        format!("{seconds}s")
    } else if minutes < 60 {
        format!("{minutes}m")
    } else {
        format!("{}h {:02}m", minutes / 60, minutes % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DOT_RADIUS, Schedule, format_countdown, marker_x, prayer_position, progress_position,
        reached_checkpoints,
    };
    use crate::prayer::{DHAKA_ID, city};
    use chrono::{TimeDelta, TimeZone, Utc};

    #[test]
    fn marker_stays_centered_and_moves_through_the_end_of_the_night() {
        for width in [432., 457., 792.] {
            for index in 0..5 {
                let p = prayer_position(index);
                assert_eq!(marker_x(p, width), width * p);
            }
            assert!(marker_x(0.999, width) < marker_x(1., width));
            assert_eq!(marker_x(1., width), width - DOT_RADIUS);
        }
    }

    #[test]
    fn checkpoints_fill_at_their_start_times_and_stay_filled() {
        let noon = Utc.with_ymd_and_hms(2026, 11, 23, 6, 0, 0).unwrap();
        let schedule = Schedule::new(city(DHAKA_ID), Default::default(), noon);
        let today = schedule.today().unwrap();
        for (index, start) in today.times.map(Option::unwrap).into_iter().enumerate() {
            let before = reached_checkpoints(Some(today), start - TimeDelta::seconds(1));
            assert!(!before[index]);
            let reached = reached_checkpoints(Some(today), start);
            assert!(reached[..=index].iter().all(|&filled| filled));
            assert!(reached[index + 1..].iter().all(|&filled| !filled));
        }
    }

    #[test]
    fn marker_moves_between_prayers_and_restarts_at_the_next_fajr() {
        let noon = Utc.with_ymd_and_hms(2026, 11, 23, 6, 0, 0).unwrap();
        let city = city(DHAKA_ID);
        let schedule = Schedule::new(city, Default::default(), noon);
        let times = schedule.today().unwrap().times.map(Option::unwrap);
        let position_at = |schedule: &Schedule, now| {
            progress_position(schedule.previous(now).unwrap(), schedule.next(now), now)
        };
        for (index, pair) in times.windows(2).enumerate() {
            let [time, next] = [pair[0], pair[1]];
            let halfway = time + (next - time) / 2;
            let start = prayer_position(index);
            assert_eq!(position_at(&schedule, time), start);
            assert_eq!(
                position_at(&schedule, halfway),
                start + (prayer_position(index + 1) - start) / 2.0
            );
        }

        let isha = times[4];
        let next_fajr = schedule.active_waqt(isha).unwrap().end;
        let halfway = isha + (next_fajr - isha) / 2;
        let start = prayer_position(4);
        assert_eq!(position_at(&schedule, isha), start);
        assert_eq!(position_at(&schedule, halfway), start + (1.0 - start) / 2.0);

        let before_fajr = next_fajr - TimeDelta::seconds(1);
        let schedule = Schedule::new(city, Default::default(), before_fajr);
        let isha_waqt = schedule.active_waqt(before_fajr).unwrap();
        let fajr_waqt = schedule.active_waqt(next_fajr).unwrap();
        let before_end = position_at(&schedule, before_fajr);
        assert!(before_end > 1.0 - 0.01 && before_end <= 1.0);
        assert_eq!(position_at(&schedule, next_fajr), prayer_position(0));

        assert_eq!(
            reached_checkpoints(Some(isha_waqt.prayer.day), before_fajr),
            [true; 5]
        );
        assert_eq!(
            reached_checkpoints(Some(fajr_waqt.prayer.day), next_fajr),
            [true, false, false, false, false]
        );
    }

    #[test]
    fn countdown_displays_hours_minutes_and_the_final_seconds() {
        assert_eq!(format_countdown(TimeDelta::minutes(62)), "1h 02m");
        assert_eq!(format_countdown(TimeDelta::seconds(61)), "2m");
        assert_eq!(format_countdown(TimeDelta::milliseconds(100)), "1s");
    }
}
