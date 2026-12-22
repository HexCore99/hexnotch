mod animation;
mod appearance;
mod changelog;
mod clipboard;
mod color;
mod display;
mod feedback;
mod general;
mod meter;
mod notifications;
mod pages;
mod permissions;
mod pomodoro;
mod popups;
mod prayer;
mod search;
mod shortcuts;
mod slider;
pub(super) mod text_input;
mod update;

mod motion;
use animation::AnimationPage;
use appearance::AppearancePage;
use display::DisplayPage;
use general::GeneralPage;
use gpui::{prelude::*, *};
use motion::{Button, PressFeedback};
use notifications::NotificationsPage;
use pomodoro::PomodoroPage;
use prayer::PrayerPage;
use update::UpdatePage;

use super::updates::Updates;
use crate::appearance::AppearanceSettings;
use crate::icons::tomato;
use crate::windows::window::remove_window_border;

const CONTROL_BACKGROUND: u32 = 0x3a3a3c;
const CONTROL_HOVER: u32 = 0x4a4a4d;
const MUTED_TEXT: u32 = 0xa8a8aa;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    General,
    Shortcuts,
    Update,
    Appearance,
    Pages,
    Display,
    Animation,
    Popups,
    Clipboard,
    Search,
    Meter,
    Pomodoro,
    PrayerTimes,
    Notifications,
    Feedback,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Animation => "Timing",
            Self::Popups => "Popups",
            Self::Pages => "Pages",
            Self::Display => "Display",
            Self::Notifications => "Sounds",
            Self::Clipboard => "Clipboard",
            Self::PrayerTimes => "Prayer Times",
            Self::Pomodoro => "Pomodoro",
            Self::Shortcuts => "Shortcuts",
            Self::Search => "Search",
            Self::Meter => "FPS meter",
            Self::Update => "Updates",
            Self::Feedback => "Send feedback",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::General => "Set startup, idle behavior and music playback preferences.",
            Self::Appearance => "Preview the notch and adjust its theme, shape and size.",
            Self::Pages => "Drag a page to reorder it. Use its switch to show or hide it.",
            Self::Display => "Choose a monitor or let the notch follow your pointer.",
            Self::Animation => "Set how long the notch waits to open, close or dismiss a popup.",
            Self::Popups => "Choose which events briefly appear in the notch.",
            Self::Notifications => "Preview each alert or choose a custom WAV file.",
            Self::Clipboard => "Choose how many items to keep and whether to save them on this PC.",
            Self::Meter => "Missing FPS or GPU readings? Try running HexNotch as administrator.",
            Self::Search => "Search includes subfolders. Installed apps are always searchable.",
            Self::PrayerTimes => "Choose your city and when to receive prayer reminders.",
            Self::Pomodoro => "Name your focus sessions and customize break reminders.",
            Self::Shortcuts => {
                "Select a shortcut and press a key combination. Press Esc to cancel."
            }
            Self::Update => "Check for new versions and see what changed in each release.",
            Self::Feedback => "Ask a question, report a bug, or request a feature.",
        }
    }
}

pub struct SettingsView {
    _icon: Option<crate::windows::tray::SettingsIcon>,
    page: Page,
    transition: Option<(std::time::Instant, f32)>,
    general_page: Entity<GeneralPage>,
    appearance_page: Entity<AppearancePage>,
    animation_page: Entity<AnimationPage>,
    popups_page: Entity<popups::PopupsPage>,
    pages: Entity<pages::Pages>,
    display_page: Entity<DisplayPage>,
    notifications_page: Entity<NotificationsPage>,
    clipboard_page: Entity<clipboard::ClipboardPage>,
    prayer_page: Entity<PrayerPage>,
    pomodoro_page: Entity<PomodoroPage>,
    shortcuts: shortcuts::Shortcuts,
    meter_page: Entity<meter::MeterPage>,
    administrator: Entity<permissions::Administrator>,
    search_page: Entity<search::SearchPage>,
    update_page: Entity<UpdatePage>,
    feedback_page: Entity<feedback::FeedbackForm>,
    updates: Entity<Updates>,
}

impl SettingsView {
    pub fn open(
        notch: WeakEntity<super::notch::Notch>,
        appearance: Entity<AppearanceSettings>,
        updates: Entity<Updates>,
        hotkeys: std::rc::Rc<crate::windows::hotkeys::Hotkeys>,
        fps_unavailable: Entity<bool>,
        page: Page,
        cx: &mut App,
    ) -> Result<WindowHandle<Self>> {
        let mut dimensions = size(px(864.), px(724.));
        if let Some(display) = cx.primary_display() {
            let screen = display.bounds().size;
            dimensions.width = dimensions.width.min((screen.width - px(32.)).max(px(652.)));
            dimensions.height = dimensions
                .height
                .min((screen.height - px(64.)).max(px(556.)));
        }
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, dimensions, cx)),
                titlebar: Some(TitlebarOptions {
                    title: Some("HexNotch".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            |window, cx| {
                if let Err(error) = remove_window_border(window) {
                    crate::diagnostic_error!(
                        "Failed to remove the Settings window border: {error}"
                    );
                }
                let icon = crate::windows::tray::SettingsIcon::install(window)
                    .inspect_err(|err| {
                        crate::diagnostic_error!("Failed to set Settings icon: {err}")
                    })
                    .ok();
                cx.new(|cx| {
                    cx.observe(&updates, |_, _, cx| cx.notify()).detach();
                    cx.observe(&appearance, |view: &mut Self, settings, cx| {
                        if matches!(view.page, Page::Meter | Page::Shortcuts) {
                            view.shortcuts
                                .sync_visibility(settings.read(cx).meter.games);
                            cx.notify();
                        }
                    })
                    .detach();
                    let administrator =
                        cx.new(|cx| permissions::Administrator::new(appearance.clone(), cx));
                    Self {
                        _icon: icon,
                        page,
                        transition: None,
                        shortcuts: shortcuts::Shortcuts::new(appearance.clone(), hotkeys, cx),
                        general_page: cx.new(|cx| GeneralPage::new(appearance.clone(), cx)),
                        appearance_page: cx.new(|cx| AppearancePage::new(appearance.clone(), cx)),
                        pages: cx
                            .new(|cx| pages::Pages::new(appearance.clone(), notch.clone(), cx)),
                        popups_page: cx.new(|_| popups::PopupsPage::new(appearance.clone())),
                        animation_page: cx.new(|_| AnimationPage::new(appearance.clone())),
                        display_page: cx.new(|_| DisplayPage::new(appearance.clone())),
                        notifications_page: cx.new(|_| NotificationsPage::new(appearance.clone())),
                        clipboard_page: cx
                            .new(|_| clipboard::ClipboardPage::new(appearance.clone())),
                        prayer_page: cx.new(|cx| PrayerPage::new(appearance.clone(), cx)),
                        meter_page: cx.new(|cx| {
                            meter::MeterPage::new(
                                appearance.clone(),
                                notch.clone(),
                                fps_unavailable,
                                cx,
                            )
                        }),
                        administrator: administrator.clone(),
                        search_page: cx.new(|_| {
                            search::SearchPage::new(appearance.clone(), notch, administrator)
                        }),
                        pomodoro_page: cx.new(|cx| PomodoroPage::new(appearance, cx)),
                        update_page: cx.new(|cx| UpdatePage::new(updates.clone(), cx)),
                        feedback_page: cx.new(feedback::FeedbackForm::new),
                        updates,
                    }
                })
            },
        )
    }

    pub(super) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if page != Page::Pages {
            self.pages.update(cx, |pages, cx| pages.end_preview(cx));
        }
        self.shortcuts.recording = None;
        if self.page != page {
            self.transition = (!cx.reduce_motion()).then(|| {
                (
                    std::time::Instant::now(),
                    if (page as usize) > (self.page as usize) {
                        1.
                    } else {
                        -1.
                    },
                )
            });
        }
        self.page = page;
        cx.notify();
    }

    fn sidebar_item(&self, page: Page, compact: bool, cx: &Context<Self>) -> Button {
        let selected = self.page == page;
        let update_available =
            page == Page::Update && self.updates.read(cx).available_version.is_some();
        let (icon, badge_color) = match page {
            Page::General => (
                div()
                    .font_family("Segoe UI Symbol")
                    .text_size(px(14.0))
                    .text_color(rgb(0xffffff))
                    .child("⚙")
                    .into_any_element(),
                rgb(0x4f7eca),
            ),
            Page::Appearance => (sidebar_icon("circle-half.svg"), rgb(0x56627a)),
            Page::Pages => (sidebar_icon("list-bullets.svg"), rgb(0x6960af)),
            Page::Popups => (sidebar_icon("bell.svg"), rgb(0xab617d)),
            Page::Animation => (sidebar_icon("easing-curve.svg"), rgb(0x316e68)),
            Page::Display => (sidebar_icon("display-fill.svg"), rgb(0x5454d4)),
            Page::Notifications => (
                div()
                    .font_family("Segoe UI Symbol")
                    .text_size(px(12.0))
                    .child("🔔")
                    .into_any_element(),
                rgb(0x785534),
            ),
            Page::PrayerTimes => (
                div()
                    .font_family("Segoe UI Symbol")
                    .text_size(px(14.0))
                    .child("☾")
                    .into_any_element(),
                rgb(0x6b49a6),
            ),
            Page::Pomodoro => (tomato(14.0).into_any_element(), rgb(0x4e2d4d)),
            Page::Shortcuts => (
                div().text_size(px(14.)).child("⌨").into_any_element(),
                rgb(0x53528b),
            ),
            Page::Meter => (sidebar_icon("focus-chart.svg"), rgb(0x227e71)),
            Page::Search => (sidebar_icon("search.svg"), rgb(0x326476)),
            Page::Clipboard => (sidebar_icon("clipboard.svg"), rgb(0x386b60)),
            Page::Update => (sidebar_icon("chevrons-up.svg"), rgb(0x345d83)),
            Page::Feedback => (sidebar_icon("menu-info.svg"), rgb(0x386b60)),
        };
        div()
            .id(page.title())
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .h(px(if compact { 29. } else { 34. }))
            .flex_none()
            .rounded_md()
            .cursor_pointer()
            .when(selected && !update_available, |item| {
                item.bg(rgb(0x323238)).font_weight(FontWeight::MEDIUM)
            })
            .when(!selected && !update_available, |item| {
                item.hover(|style| style.bg(rgb(0x1e1e20)))
            })
            .when(update_available, |item| {
                item.bg(rgb(if selected { 0xeeb942 } else { 0xf6c854 }))
                    .text_color(rgb(0x211a0a))
                    .font_weight(FontWeight::MEDIUM)
                    .hover(|style| style.bg(rgb(0xffd568)))
            })
            .child(
                div()
                    .size(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .bg(if update_available {
                        rgb(0x76550e)
                    } else {
                        badge_color
                    })
                    .child(icon),
            )
            .child(page.title())
            .on_press(cx.listener(move |this, _, _, cx| {
                this.show_page(page, cx);
            }))
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = window.viewport_size().height < px(644.);
        let mut offset = 0.;
        let mut opacity = 1.;
        if let Some((start, direction)) = self.transition {
            let t = start.elapsed().as_secs_f32() / 0.235;
            if t < 1. && !cx.reduce_motion() {
                let rest = (1. - t).powi(3);
                offset = direction * 26. * rest;
                opacity = 1. - 0.68 * rest;
                window.request_animation_frame();
            } else {
                self.transition = None;
            }
        }
        let content = match self.page {
            Page::General => self.general_page.clone().into_any_element(),
            Page::Appearance => self.appearance_page.clone().into_any_element(),
            Page::Pages => self.pages.clone().into_any_element(),
            Page::Popups => self.popups_page.clone().into_any_element(),
            Page::Animation => self.animation_page.clone().into_any_element(),
            Page::Display => self.display_page.clone().into_any_element(),
            Page::Notifications => self.notifications_page.clone().into_any_element(),
            Page::Clipboard => self.clipboard_page.clone().into_any_element(),
            Page::PrayerTimes => self.prayer_page.clone().into_any_element(),
            Page::Pomodoro => self.pomodoro_page.clone().into_any_element(),
            Page::Shortcuts => self.shortcuts_panel(cx).into_any_element(),
            Page::Meter => page_stack()
                .child(self.administrator.clone())
                .child(self.shortcuts_panel(cx))
                .child(self.meter_page.clone())
                .into_any_element(),
            Page::Search => self.search_page.clone().into_any_element(),
            Page::Update => self.update_page.clone().into_any_element(),
            Page::Feedback => self.feedback_page.clone().into_any_element(),
        };
        div()
            .size_full()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                if key.key == "tab"
                    && !key.modifiers.control
                    && !key.modifiers.alt
                    && this.shortcuts.recording.is_none()
                {
                    if key.modifiers.shift {
                        w.focus_prev(cx);
                    } else {
                        w.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .flex()
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(0x1c1c1e))
            .text_color(rgb(0xf4f4f5))
            .text_size(px(13.0))
            .child(
                div()
                    .w(px(192.0))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(10.0))
                    .rounded_l_xl()
                    .bg(rgb(0x151517))
                    .child(
                        div()
                            .h(px(60.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(12.0))
                            .window_control_area(WindowControlArea::Drag)
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(img("hexnotch-window.png").size(px(24.0)).flex_none())
                            .child("Settings"),
                    )
                    .child(
                        div()
                            .id("settings-navigation")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .children(
                                [
                                    ("App", &[Page::General, Page::Shortcuts, Page::Update][..]),
                                    (
                                        "Notch",
                                        &[
                                            Page::Appearance,
                                            Page::Pages,
                                            Page::Display,
                                            Page::Animation,
                                            Page::Popups,
                                        ][..],
                                    ),
                                    (
                                        "Features",
                                        &[
                                            Page::Clipboard,
                                            Page::Search,
                                            Page::Meter,
                                            Page::Pomodoro,
                                            Page::PrayerTimes,
                                            Page::Notifications,
                                        ][..],
                                    ),
                                ]
                                .map(|(label, pages)| {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(if compact { 1. } else { 2. }))
                                        .pb(px(if compact { 6. } else { 12. }))
                                        .child(section_title(label).pl(px(10.)).pb(px(3.)))
                                        .children(
                                            pages
                                                .iter()
                                                .map(|&page| self.sidebar_item(page, compact, cx)),
                                        )
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .border_t_1()
                            .border_color(rgb(0x303032))
                            .pt(px(6.))
                            .pb(px(10.))
                            .child(self.sidebar_item(Page::Feedback, compact, cx)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .px(px(22.0))
                    .child(
                        div()
                            .h(px(60.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .window_control_area(WindowControlArea::Drag)
                                    .text_size(px(22.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .left(px(offset * 0.5))
                                    .opacity(opacity)
                                    .child(self.page.title()),
                            )
                            .child(
                                div()
                                    .id("close-settings")
                                    .tooltip(tip("Close settings"))
                                    .size(px(32.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .text_color(rgb(MUTED_TEXT))
                                    .text_size(px(22.0))
                                    .cursor_pointer()
                                    .hover(|style| {
                                        style.bg(rgb(0x70343d)).text_color(rgb(0xffffff))
                                    })
                                    .child("×")
                                    .on_press(|_, window, _| window.remove_window()),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(-10.))
                            .pb(px(10.))
                            .flex_none()
                            .left(px(offset * 0.7))
                            .opacity(opacity)
                            .child(if self.page == Page::Meter {
                                meter::tip_callout("menu-shield.svg", self.page.description())
                            } else {
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED_TEXT))
                                    .child(self.page.description())
                            }),
                    )
                    .child(
                        div()
                            .id(("settings-content", self.page as usize))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .overflow_x_hidden()
                            .child(
                                div()
                                    .left(px(offset))
                                    .opacity(opacity)
                                    .pb(px(20.))
                                    .child(content),
                            ),
                    ),
            )
    }
}

fn sidebar_icon(path: &'static str) -> AnyElement {
    svg()
        .path(path)
        .size(px(12.0))
        .text_color(rgb(0xffffff))
        .into_any_element()
}

pub(super) fn update_settings(
    appearance: &Entity<AppearanceSettings>,
    change: impl FnOnce(&mut AppearanceSettings),
    cx: &mut App,
) -> std::io::Result<()> {
    appearance.update(cx, |settings, cx| {
        let previous = settings.clone();
        change(settings);
        if *settings != previous {
            cx.notify();
        }
        settings.save().inspect_err(|error| {
            crate::diagnostic_error!("Failed to save settings: {error}");
        })
    })
}

fn section_title(title: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xc1c1c8))
        .child(title)
}

fn page_stack() -> Div {
    div().flex().flex_col().gap(px(16.))
}

fn action_base(label: &'static str) -> Stateful<Div> {
    div()
        .id(label)
        .flex_none()
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_size(px(12.))
        .bg(rgb(CONTROL_BACKGROUND))
        .child(label)
}

fn action(label: &'static str, enabled: bool) -> Stateful<Div> {
    action_base(label)
        .when(!enabled, |d| d.opacity(0.45))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|style| style.bg(rgb(CONTROL_HOVER)))
        })
}

struct Tip(SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(260.))
            .px(px(10.))
            .py(px(7.))
            .rounded_md()
            .shadow_md()
            .bg(rgb(0x414147))
            .text_size(px(12.))
            .text_color(rgb(0xffffff))
            .child(self.0.clone())
    }
}

fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |_, cx| cx.new(|_| Tip(text.into())).into()
}

fn setting_group(title: &'static str, rows: impl IntoIterator<Item = Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(section_title(title))
        .child(
            div()
                .flex()
                .flex_col()
                .rounded_xl()
                .overflow_hidden()
                .bg(rgb(0x28282a))
                .children(rows.into_iter().enumerate().map(|(index, row)| {
                    row.when(index > 0, |row| {
                        row.border_t_1().border_color(rgb(0x303032))
                    })
                })),
        )
}

fn setting_row(label: impl IntoElement, control: impl IntoElement) -> Div {
    div()
        .min_h(px(46.0))
        .gap(px(10.))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_between()
        .child(label)
        .child(control)
}

fn setting_switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(34.0))
        .h(px(20.0))
        .cursor_pointer()
        .child(motion::switch_track(on))
}

fn step_button(
    increase: bool,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let label = if increase { "+" } else { "−" };
    setting_button(label, enabled, on_click)
}

fn setting_button(
    label: &'static str,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    div()
        .id(label)
        .size(px(26.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(rgb(CONTROL_BACKGROUND))
        .text_size(px(17.0))
        .child(label)
        .when(!enabled, |button| button.opacity(0.4))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(CONTROL_HOVER)))
        })
        .on_press_if(enabled, on_click)
}

fn save_error() -> Div {
    div()
        .text_size(px(12.0))
        .text_color(rgb(0xffa59c))
        .child("Couldn’t save settings. Changes apply for this session.")
}

fn chip(label: &'static str, on: bool) -> Stateful<Div> {
    action_base(label)
        .cursor_pointer()
        .hover(|style| style.opacity(0.88))
        .border_1()
        .border_color(rgb(if on { 0x558982 } else { CONTROL_BACKGROUND }))
        .when(on, |d| d.bg(rgb(0x1b403d)).text_color(rgb(0x98f7df)))
}
