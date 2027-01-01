mod alt_tab;
mod animation;
mod appearance;
mod changelog;
mod clipboard;
mod color;
mod display;
mod feedback;
mod general;
mod gifs;
mod meter;
mod music;
mod notifications;
mod pages;
mod permissions;
pub(super) mod pomodoro;
mod popups;
mod prayer;
mod search;
mod shortcuts;
mod sidebar;
mod slider;
mod snip;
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
use crate::windows::window::remove_window_border;

const SURFACE: u32 = 0x22252e;
const DIVIDER: u32 = 0x323641;
const ACCENT: u32 = 0x94ccff;
const CONTROL_BACKGROUND: u32 = 0x363b48;
const CONTROL_HOVER: u32 = 0x454c5d;
const MUTED_TEXT: u32 = 0xaab2c3;

fn settings_icon(path: &'static str, size: f32) -> Svg {
    crate::icons::colored(path, size, false)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Page {
    General,
    Shortcuts,
    AltTab,
    Update,
    Appearance,
    Pages,
    Display,
    Animation,
    Popups,
    Music,
    Clipboard,
    Snip,
    Gifs,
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
            Self::AltTab => "Better Alt+Tab",
            Self::Appearance => "Appearance",
            Self::Animation => "Animation",
            Self::Popups => "Popups",
            Self::Pages => "Pages",
            Self::Display => "Display",
            Self::Notifications => "Sounds",
            Self::Music => "Music",
            Self::Clipboard => "Clipboard",
            Self::Snip => "HexSnip",
            Self::Gifs => "GIFs",
            Self::PrayerTimes => "Prayer Times",
            Self::Pomodoro => "Pomodoro",
            Self::Shortcuts => "Shortcuts",
            Self::Search => "Search",
            Self::Meter => "FPS meter",
            Self::Update => "Updates",
            Self::Feedback => "Feedback",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::General => "Set startup, idle behavior and music playback preferences.",
            Self::AltTab => "Find, focus and arrange your open windows.",
            Self::Appearance => "Choose a screen edge and adjust the notch theme, shape and size.",
            Self::Pages => "Drag a page to reorder it. Use its switch to show or hide it.",
            Self::Display => "Choose a monitor or let the notch follow your pointer.",
            Self::Animation => "Choose how the notch moves and when it opens or closes.",
            Self::Popups => "Choose which events briefly appear in the notch.",
            Self::Notifications => "Preview each alert or choose a custom WAV file.",
            Self::Music => "Choose how album art and playback controls appear in the notch.",
            Self::Gifs => "Connect KLIPY to search for GIFs and browse trending reactions.",
            Self::Snip => {
                "Choose where screenshots go, name your files and customize the capture toolbar."
            }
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
    sidebar: sidebar::Sidebar,
    wallpaper_preview: Option<std::rc::Rc<Task<()>>>,
    scrolls: std::collections::HashMap<Page, ScrollHandle>,
    transition: Option<(std::time::Instant, f32)>,
    general_page: Entity<GeneralPage>,
    alt_tab_page: Entity<alt_tab::AltTabPage>,
    appearance_page: Entity<AppearancePage>,
    animation_page: Entity<AnimationPage>,
    popups_page: Entity<popups::PopupsPage>,
    pages: Entity<pages::Pages>,
    display_page: Entity<DisplayPage>,
    notifications_page: Entity<NotificationsPage>,
    music_page: Entity<music::MusicPage>,
    gifs_page: Entity<gifs::GifsPage>,
    clipboard_page: Entity<clipboard::ClipboardPage>,
    snip_page: Option<Entity<snip::SnipPage>>,
    snip_shortcuts: bool,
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
        let mut dimensions = size(px(904.), px(742.));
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
                        if matches!(view.page, Page::Meter | Page::Shortcuts | Page::Snip) {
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
                        sidebar: Default::default(),
                        wallpaper_preview: None,
                        scrolls: Default::default(),
                        transition: None,
                        shortcuts: shortcuts::Shortcuts::new(appearance.clone(), hotkeys, cx),
                        general_page: cx.new(|cx| GeneralPage::new(appearance.clone(), cx)),
                        alt_tab_page: cx.new(|_| alt_tab::AltTabPage::new(appearance.clone())),
                        appearance_page: cx.new(|cx| AppearancePage::new(appearance.clone(), cx)),
                        pages: cx
                            .new(|cx| pages::Pages::new(appearance.clone(), notch.clone(), cx)),
                        popups_page: cx.new(|_| popups::PopupsPage::new(appearance.clone())),
                        animation_page: cx.new(|_| AnimationPage::new(appearance.clone())),
                        display_page: cx.new(|_| DisplayPage::new(appearance.clone())),
                        notifications_page: cx.new(|_| NotificationsPage::new(appearance.clone())),
                        music_page: cx.new(|_| music::MusicPage::new(appearance.clone())),
                        gifs_page: cx.new(|cx| gifs::GifsPage::new(notch.clone(), cx)),
                        snip_page: None,
                        snip_shortcuts: false,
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
        if page != Page::Snip {
            self.snip_page = None;
        }
        if self.snip_shortcuts {
            self.scrolls.remove(&Page::Snip);
            self.snip_shortcuts = false;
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
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = window.viewport_size().width < px(800.);
        if self.page == Page::Appearance {
            self.wallpaper_preview
                .get_or_insert_with(|| super::watch_wallpaper(cx));
        } else {
            self.wallpaper_preview = None;
        }
        let sidebar = self.sidebar(window, cx);
        let scroll = self.scrolls.entry(self.page).or_default().clone();
        let mut offset = 0.;
        let mut opacity = 1.;
        if let Some((start, direction)) = self.transition {
            let t = start.elapsed().as_secs_f32() / 0.215;
            if t < 1. && !cx.reduce_motion() {
                let rest = (1. - t).powi(3);
                offset = direction * 12. * rest;
                opacity = 1. - 0.48 * rest;
                window.request_animation_frame();
            } else {
                self.transition = None;
            }
        }
        let content = match self.page {
            Page::General => self.general_page.clone().into_any_element(),
            Page::AltTab => self.alt_tab_page.clone().into_any_element(),
            Page::Appearance => self.appearance_page.clone().into_any_element(),
            Page::Pages => self.pages.clone().into_any_element(),
            Page::Popups => self.popups_page.clone().into_any_element(),
            Page::Animation => self.animation_page.clone().into_any_element(),
            Page::Display => self.display_page.clone().into_any_element(),
            Page::Notifications => self.notifications_page.clone().into_any_element(),
            Page::Music => self.music_page.clone().into_any_element(),
            Page::Gifs => self.gifs_page.clone().into_any_element(),
            Page::Clipboard => self.clipboard_page.clone().into_any_element(),
            Page::Snip => self.snipping(cx).into_any_element(),
            Page::PrayerTimes => self.prayer_page.clone().into_any_element(),
            Page::Pomodoro => self.pomodoro_page.clone().into_any_element(),
            Page::Shortcuts => self.shortcuts_panel(cx).into_any_element(),
            Page::Meter => page_stack()
                .child(self.meter_page.clone())
                .child(self.shortcuts_panel(cx))
                .child(self.administrator.clone())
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
            .bg(rgb(0x15171e))
            .text_color(rgb(0xf2f5fb))
            .text_size(px(13.0))
            .child(sidebar)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .pl(px(if narrow { 16. } else { 26. }))
                    .pr(px(if narrow { 7. } else { 17. }))
                    .child(
                        div()
                            .h(px(66.0))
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
                                    .text_size(px(25.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .relative()
                                    .top(px(offset * 0.4))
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
                                    .text_color(rgb(crate::icons::red(false)))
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
                            .mt(px(-14.))
                            .pb(px(14.))
                            .flex_none()
                            .relative()
                            .top(px(offset * 0.65))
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
                    .child(super::scrollbar::with_scroll_handle(
                        Default::default(),
                        "settings-scrollbar",
                        div()
                            .id(("settings-content", self.page as usize))
                            .track_scroll(&scroll)
                            .min_w_0()
                            .h_full()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .overflow_x_hidden()
                            .child(
                                div()
                                    .relative()
                                    .top(px(offset))
                                    .opacity(opacity)
                                    .pb(px(20.))
                                    .child(content),
                            ),
                        &scroll,
                    )),
            )
    }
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

fn section_title(title: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xc8d3e6))
        .child(title.into())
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::tooltip::bounded(
            div()
                .max_w(px(260.))
                .px(px(10.))
                .py(px(7.))
                .rounded_md()
                .shadow_md()
                .bg(rgb(0x414147))
                .text_size(px(12.))
                .text_color(rgb(0xffffff))
                .child(self.0.clone()),
            window,
            cx,
        )
    }
}

pub(super) fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |_, cx| cx.new(|_| Tip(text.into())).into()
}

fn setting_group(title: impl Into<SharedString>, rows: impl IntoIterator<Item = Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_title(title).pl(px(3.)))
        .child(
            div()
                .flex()
                .flex_col()
                .rounded_xl()
                .overflow_hidden()
                .bg(rgb(SURFACE))
                .children(rows.into_iter().enumerate().map(|(index, row)| {
                    row.when(index > 0, |row| row.border_t_1().border_color(rgb(DIVIDER)))
                })),
        )
}

fn setting_row(label: impl IntoElement, control: impl IntoElement) -> Div {
    div()
        .min_h(px(48.0))
        .gap(px(10.))
        .px(px(14.0))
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
        .text_color(rgb(ACCENT))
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
        .border_color(rgb(if on { 0x587da7 } else { CONTROL_BACKGROUND }))
        .when(on, |d| d.bg(rgb(0x243b54)).text_color(rgb(ACCENT)))
}
