use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};

use super::text_input::{TextChanged, TextInput};
use super::{
    CONTROL_BACKGROUND, CONTROL_HOVER, MUTED_TEXT, save_error, setting_group, setting_row,
    setting_switch, update_settings,
};
use crate::appearance::AppearanceSettings;
use crate::prayer::{AsrMadhab, CalculationMethod, City, HighLatitude, city, search_cities};

pub(super) struct PrayerPage {
    settings: Entity<AppearanceSettings>,
    search: Entity<TextInput>,
    results: Vec<City>,
    results_scroll: ScrollHandle,
    save_failed: bool,
}

impl PrayerPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("search-prayer-cities", "Search for a city…", cx));
        cx.subscribe(&search, |page, search, _: &TextChanged, cx| {
            page.results = search_cities(search.read(cx).value(), 30);
            page.results_scroll.set_offset(point(px(0.0), px(0.0)));
            cx.notify();
        })
        .detach();
        Self {
            settings,
            search,
            results: Vec::new(),
            results_scroll: ScrollHandle::new(),
            save_failed: false,
        }
    }

    fn select(&mut self, city: City, cx: &mut Context<Self>) {
        self.update(|settings| settings.prayer_city_id = city.id, cx);
    }

    fn update(&mut self, change: impl FnOnce(&mut AppearanceSettings), cx: &mut Context<Self>) {
        self.save_failed = update_settings(&self.settings, change, cx).is_err();
        cx.notify();
    }

    /// A compact "‹ value ›" picker that cycles through a short list of choices.
    fn stepper(
        id: &'static str,
        value: &'static str,
        step: fn(&mut AppearanceSettings, isize),
        cx: &mut Context<Self>,
    ) -> Div {
        let arrow = move |direction: isize, glyph: &'static str, cx: &mut Context<Self>| {
            div()
                .id((
                    id,
                    direction.unsigned_abs() * 2 + usize::from(direction > 0),
                ))
                .size(px(24.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_size(px(15.0))
                .text_color(rgb(MUTED_TEXT))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(CONTROL_HOVER)).text_color(rgb(0xffffff)))
                .child(glyph)
                .on_press(cx.listener(move |page, _, _, cx| {
                    page.update(|settings| step(settings, direction), cx);
                }))
        };
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(arrow(-1, "‹", cx))
            .child(
                div()
                    .w(px(150.0))
                    .truncate()
                    .text_center()
                    .text_color(rgb(0xba9cff))
                    .child(value),
            )
            .child(arrow(1, "›", cx))
    }

    fn asr_picker(selected: AsrMadhab, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .rounded_lg()
            .bg(rgb(CONTROL_BACKGROUND))
            .p(px(3.0))
            .gap(px(2.0))
            .children(AsrMadhab::ALL.map(|asr| {
                let active = asr == selected;
                div()
                    .id(("prayer-asr", asr as usize))
                    .px(px(12.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(rgb(if active { 0xffffff } else { MUTED_TEXT }))
                    .when(active, |pill| pill.bg(rgb(0x5a5a5e)))
                    .when(!active, |pill| {
                        pill.hover(|style| style.bg(rgb(CONTROL_HOVER)))
                    })
                    .child(asr.label())
                    .on_press(cx.listener(move |page, _, _, cx| {
                        page.update(|settings| settings.prayer_calculation.asr = asr, cx);
                    }))
            }))
    }
}

fn cycle<T: Copy + PartialEq>(options: &[T], current: T, step: isize) -> T {
    let index = options
        .iter()
        .position(|&option| option == current)
        .unwrap_or(0);
    options[(index as isize + step).rem_euclid(options.len() as isize) as usize]
}

fn step_method(settings: &mut AppearanceSettings, step: isize) {
    let calculation = &mut settings.prayer_calculation;
    calculation.method = cycle(&CalculationMethod::ALL, calculation.method, step);
}

fn step_high_latitude(settings: &mut AppearanceSettings, step: isize) {
    let calculation = &mut settings.prayer_calculation;
    calculation.high_latitude = cycle(&HighLatitude::ALL, calculation.high_latitude, step);
}

impl Render for PrayerPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.read(cx);
        let selected = city(settings.prayer_city_id);
        let reminders = settings.prayer_reminders;
        let calculation = settings.prayer_calculation;
        let city_label = format!("{}, {}", selected.name, selected.country);
        let empty_query = self.search.read(cx).value().trim().is_empty();
        let popular;
        let results = if empty_query {
            popular = search_cities("", 12);
            &popular
        } else {
            &self.results
        };
        let first = if empty_query {
            None
        } else {
            results.first().copied()
        };

        super::page_stack()
            .on_key_down(cx.listener(move |page, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter"
                    && let Some(city) = first
                {
                    page.select(city, cx);
                    cx.stop_propagation();
                }
            }))
            .child(setting_group(
                "Prayer schedule",
                [
                    setting_row(
                        "City",
                        div()
                            .max_w(px(275.0))
                            .truncate()
                            .text_color(rgb(0xba9cff))
                            .child(city_label),
                    ),
                    setting_row(
                        "Method",
                        Self::stepper("prayer-method", calculation.method.label(), step_method, cx),
                    ),
                    setting_row("Asr", Self::asr_picker(calculation.asr, cx)),
                    setting_row(
                        "High latitudes",
                        Self::stepper(
                            "prayer-high-latitude",
                            calculation.high_latitude.label(),
                            step_high_latitude,
                            cx,
                        ),
                    ),
                ],
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(super::section_title("Change city"))
                    .child(self.search.clone())
                    .child(
                        div()
                            .id("prayer-city-results")
                            .h(px(180.))
                            .overflow_y_scroll()
                            .track_scroll(&self.results_scroll)
                            .rounded_xl()
                            .bg(rgb(0x28282a))
                            .when(results.is_empty(), |list| {
                                list.child(
                                    div()
                                        .p(px(12.0))
                                        .text_color(rgb(MUTED_TEXT))
                                        .child("No cities found"),
                                )
                            })
                            .children(results.iter().copied().map(|city| {
                                let location = match city.region {
                                    "" => city.country.to_owned(),
                                    region => format!("{region}, {}", city.country),
                                };
                                div()
                                    .id(city.id as usize)
                                    .px(px(12.0))
                                    .py(px(5.0))
                                    .min_h(px(42.0))
                                    .cursor_pointer()
                                    .rounded_md()
                                    .when(city.id == selected.id, |row| {
                                        row.bg(rgb(CONTROL_BACKGROUND))
                                    })
                                    .hover(|style| style.bg(rgb(CONTROL_HOVER)))
                                    .child(div().truncate().child(city.name))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.0))
                                            .text_color(rgb(MUTED_TEXT))
                                            .child(location),
                                    )
                                    .on_press(
                                        cx.listener(move |page, _, _, cx| page.select(city, cx)),
                                    )
                            })),
                    ),
            )
            .child(setting_group(
                "Reminders",
                [
                    setting_row(
                        "10 minutes before",
                        setting_switch("prayer-reminder-before", reminders.before).on_press(
                            cx.listener(|page, _, _, cx| {
                                page.update(
                                    |settings| {
                                        settings.prayer_reminders.before =
                                            !settings.prayer_reminders.before;
                                    },
                                    cx,
                                );
                            }),
                        ),
                    ),
                    setting_row(
                        "When prayer starts",
                        setting_switch("prayer-reminder-start", reminders.at_start).on_press(
                            cx.listener(|page, _, _, cx| {
                                page.update(
                                    |settings| {
                                        settings.prayer_reminders.at_start =
                                            !settings.prayer_reminders.at_start;
                                    },
                                    cx,
                                );
                            }),
                        ),
                    ),
                ],
            ))
            .when(self.save_failed, |page| page.child(save_error()))
    }
}

#[cfg(test)]
mod tests {
    use super::cycle;

    #[test]
    fn pickers_wrap_in_both_directions() {
        let options = [1, 2, 3];
        assert_eq!(cycle(&options, 3, 1), 1);
        assert_eq!(cycle(&options, 1, -1), 3);
        assert_eq!(cycle(&options, 2, 1), 3);
        assert_eq!(cycle(&options, 9, 1), 2);
    }
}
