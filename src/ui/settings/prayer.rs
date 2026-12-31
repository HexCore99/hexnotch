use std::time::{Duration, Instant};

use super::motion::PressFeedback;
use gpui::{prelude::*, *};

use super::text_input::{TextChanged, TextInput};
use super::{
    CONTROL_BACKGROUND, CONTROL_HOVER, MUTED_TEXT, save_error, setting_group, setting_row,
    setting_switch, update_settings,
};
use crate::appearance::AppearanceSettings;
use crate::prayer::{AsrMadhab, CalculationMethod, City, HighLatitude, city, search_cities};
use crate::ui::prayer_times::panorama;

pub(super) struct PrayerPage {
    settings: Entity<AppearanceSettings>,
    search: Entity<TextInput>,
    results: Vec<City>,
    results_scroll: ScrollHandle,
    save_failed: bool,
    open_picker: Option<Picker>,
    // The press that closes a menu from outside also lands on its trigger.
    closed_at: Option<(Picker, Instant)>,
    menu_scroll: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Method,
    HighLatitude,
}

const MENU_WIDTH: f32 = 252.0;
const MENU_ROW_HEIGHT: f32 = 42.0;
const MENU_VISIBLE_ROWS: f32 = 5.0;
const MENU_PADDING: f32 = 4.0;
const ACCENT: u32 = 0xba9cff;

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
            open_picker: None,
            closed_at: None,
            menu_scroll: ScrollHandle::new(),
        }
    }

    fn select(&mut self, city: City, cx: &mut Context<Self>) {
        self.update(|settings| settings.prayer_city_id = city.id, cx);
    }

    fn update(&mut self, change: impl FnOnce(&mut AppearanceSettings), cx: &mut Context<Self>) {
        self.save_failed = update_settings(&self.settings, change, cx).is_err();
        cx.notify();
    }

    fn toggle_picker(
        &mut self,
        picker: Picker,
        selected: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        let just_closed = self.closed_at.take().is_some_and(|(closed, at)| {
            closed == picker && at.elapsed() < Duration::from_millis(300)
        });
        if just_closed || self.open_picker == Some(picker) {
            self.open_picker = None;
        } else {
            self.open_picker = Some(picker);
            self.menu_scroll
                .set_offset(point(px(0.), -px(menu_offset(selected, count))));
        }
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = self.open_picker.take() {
            self.closed_at = Some((picker, Instant::now()));
            cx.notify();
        }
    }

    /// The selected value with a chevron. Pressing it opens a scrollable menu
    /// that floats over the rows below.
    fn dropdown(
        &self,
        picker: Picker,
        options: &[(&'static str, &'static str)],
        selected: usize,
        select: fn(&mut AppearanceSettings, usize),
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.open_picker == Some(picker);
        let count = options.len();
        let trigger = div()
            .id(("prayer-picker", picker as usize))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .h(px(28.0))
            .max_w(px(260.0))
            .rounded_md()
            .cursor_pointer()
            .when(open, |trigger| trigger.bg(rgb(CONTROL_BACKGROUND)))
            .hover(|style| style.bg(rgb(CONTROL_HOVER)))
            .child(
                div()
                    .truncate()
                    .text_color(rgb(ACCENT))
                    .child(options[selected].0),
            )
            .child(super::settings_icon("chevron-down.svg", 12.0).flex_none())
            .on_press(cx.listener(move |page, _, _, cx| {
                page.toggle_picker(picker, selected, count, cx);
            }));
        div()
            .relative()
            .flex_none()
            .child(trigger)
            .when(open, |wrapper| {
                wrapper.child(
                    // A point under the trigger's right edge. The menu hangs from it.
                    div().absolute().top(relative(1.)).right(px(0.)).child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .offset(point(px(0.), px(4.)))
                                .snap_to_window_with_margin(px(8.))
                                .child(self.menu(picker, options, selected, select, cx)),
                        )
                        .with_priority(1),
                    ),
                )
            })
    }

    fn menu(
        &self,
        picker: Picker,
        options: &[(&'static str, &'static str)],
        selected: usize,
        select: fn(&mut AppearanceSettings, usize),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rows = options
            .iter()
            .copied()
            .enumerate()
            .map(|(index, (label, detail))| {
                let active = index == selected;
                div()
                    .id(("prayer-picker-option", picker as usize * 100 + index))
                    .h(px(MENU_ROW_HEIGHT))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .rounded_md()
                    .cursor_pointer()
                    .when(active, |row| row.bg(rgb(CONTROL_BACKGROUND)))
                    .when(!active, |row| {
                        row.hover(|style| style.bg(rgb(CONTROL_HOVER)))
                    })
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(if active { ACCENT } else { 0xf4f4f5 }))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .text_color(rgb(MUTED_TEXT))
                                    .child(detail),
                            ),
                    )
                    .when(active, |row| {
                        row.child(div().flex_none().text_color(rgb(ACCENT)).child("✓"))
                    })
                    .on_press(cx.listener(move |page, _, _, cx| {
                        page.open_picker = None;
                        page.update(|settings| select(settings, index), cx);
                    }))
            });
        div()
            .id(("prayer-picker-menu", picker as usize))
            .w(px(MENU_WIDTH))
            .max_h(px(MENU_ROW_HEIGHT * MENU_VISIBLE_ROWS + MENU_PADDING * 2.0))
            .overflow_y_scroll()
            .track_scroll(&self.menu_scroll)
            .p(px(MENU_PADDING))
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(rgb(0x323234))
            .border_1()
            .border_color(rgb(0x48484c))
            .shadow_lg()
            .occlude()
            .text_size(px(13.0))
            .on_mouse_down_out(cx.listener(|page, _, _, cx| page.close_picker(cx)))
            .children(rows)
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
                super::chip(asr.label(), active).on_press(cx.listener(move |page, _, _, cx| {
                    page.update(|settings| settings.prayer_calculation.asr = asr, cx);
                }))
            }))
    }
}

fn method_options() -> [(&'static str, &'static str); CalculationMethod::ALL.len()] {
    CalculationMethod::ALL.map(|method| (method.label(), method.region()))
}

fn high_latitude_options() -> [(&'static str, &'static str); HighLatitude::ALL.len()] {
    HighLatitude::ALL.map(|rule| (rule.label(), rule.detail()))
}

/// How far to scroll a menu so the selected row sits near its middle.
fn menu_offset(selected: usize, count: usize) -> f32 {
    let centered = selected as f32 - (MENU_VISIBLE_ROWS / 2.0).floor();
    let last = (count as f32 - MENU_VISIBLE_ROWS).max(0.0);
    centered.clamp(0.0, last) * MENU_ROW_HEIGHT
}

fn position<T: PartialEq>(options: &[T], current: &T) -> usize {
    options
        .iter()
        .position(|option| option == current)
        .unwrap_or(0)
}

fn select_method(settings: &mut AppearanceSettings, index: usize) {
    settings.prayer_calculation.method = CalculationMethod::ALL[index];
}

fn select_high_latitude(settings: &mut AppearanceSettings, index: usize) {
    settings.prayer_calculation.high_latitude = HighLatitude::ALL[index];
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
            .gap(px(12.))
            .on_key_down(cx.listener(move |page, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && page.open_picker.is_some() {
                    page.open_picker = None;
                    cx.notify();
                    cx.stop_propagation();
                } else if event.keystroke.key == "enter"
                    && let Some(city) = first
                {
                    page.select(city, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                panorama(adhan::Prayer::Isha, 78., 78.)
                    .flex()
                    .flex_col()
                    .justify_center()
                    .pl(px(18.))
                    .pr(px(204.))
                    .gap(px(3.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(21.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child(city_label),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .text_color(rgb(0xd6d9f4))
                            .child(
                                svg()
                                    .path("clock.svg")
                                    .size(px(13.))
                                    .text_color(rgb(0xffcf82)),
                            )
                            .child(selected.zone.name()),
                    ),
            )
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
                            .h(px(144.))
                            .overflow_y_scroll()
                            .track_scroll(&self.results_scroll)
                            .rounded_xl()
                            .bg(rgb(super::SURFACE))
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
                "Calculation",
                [
                    setting_row(
                        "Method",
                        self.dropdown(
                            Picker::Method,
                            &method_options(),
                            position(&CalculationMethod::ALL, &calculation.method),
                            select_method,
                            cx,
                        ),
                    ),
                    setting_row("Asr", Self::asr_picker(calculation.asr, cx)),
                    setting_row(
                        "High latitudes",
                        self.dropdown(
                            Picker::HighLatitude,
                            &high_latitude_options(),
                            position(&HighLatitude::ALL, &calculation.high_latitude),
                            select_high_latitude,
                            cx,
                        ),
                    ),
                ],
            ))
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
    use super::{
        AppearanceSettings, CalculationMethod, HighLatitude, MENU_ROW_HEIGHT,
        high_latitude_options, menu_offset, method_options, position, select_high_latitude,
        select_method,
    };

    #[test]
    fn menu_rows_match_the_saved_choices() {
        let mut settings = AppearanceSettings::default();
        let methods = method_options();
        assert_eq!(methods.len(), CalculationMethod::ALL.len());
        let karachi = position(&CalculationMethod::ALL, &settings.prayer_calculation.method);
        assert_eq!(methods[karachi].0, "Karachi");
        for (index, method) in CalculationMethod::ALL.into_iter().enumerate() {
            select_method(&mut settings, index);
            assert_eq!(settings.prayer_calculation.method, method);
        }
        select_high_latitude(&mut settings, 2);
        assert_eq!(
            settings.prayer_calculation.high_latitude,
            HighLatitude::TwilightAngle
        );
        assert!(
            high_latitude_options()
                .iter()
                .all(|(_, detail)| !detail.is_empty())
        );
    }

    #[test]
    fn opening_a_menu_scrolls_the_selection_into_view() {
        let row = MENU_ROW_HEIGHT;
        assert_eq!(menu_offset(0, 12), 0.0);
        assert_eq!(menu_offset(2, 12), 0.0);
        assert_eq!(menu_offset(6, 12), 4.0 * row);
        assert_eq!(menu_offset(11, 12), 7.0 * row);
        assert_eq!(menu_offset(2, 3), 0.0);
    }
}
