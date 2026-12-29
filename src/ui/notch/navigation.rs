use super::{AppearanceSettings, Edge, Mode, Notch, Page, PageDirection};
use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Page(Page),
    Calendar,
    Notifications,
    Windows,
    Settings,
}

impl Destination {
    fn icon(self) -> &'static str {
        match self {
            Self::Page(page) => crate::icons::page_icon(page),
            Self::Calendar => "calendar.svg",
            Self::Notifications => "bell.svg",
            Self::Windows => "tiles.svg",
            Self::Settings => "settings.svg",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Page(page) => page.label(),
            Self::Calendar => "Calendar",
            Self::Notifications => "Notifications",
            Self::Windows => "Window Manager",
            Self::Settings => "Settings",
        }
    }
}

/// Wait before the first label appears, so passing over the row stays quiet.
const HINT_DELAY: std::time::Duration = std::time::Duration::from_millis(450);

/// The name label under a hovered navigation icon. Once one has shown,
/// moving along the row shows the next label at once, as native tooltips do.
#[derive(Default)]
pub(super) struct Hint {
    target: Option<Destination>,
    shown: bool,
    _reveal: Option<Task<()>>,
}

fn hint_label(theme: crate::ui::palette::Palette, label: &'static str) -> Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(theme.border))
        .bg(rgb(theme.card))
        .shadow_md()
        .text_size(px(11.5))
        .text_color(rgb(theme.ink()))
        .child(label)
}

fn destinations(settings: &AppearanceSettings) -> impl Iterator<Item = Destination> + '_ {
    settings
        .visible_pages()
        .map(Destination::Page)
        .chain([Destination::Calendar, Destination::Notifications])
}

fn neighbor(
    settings: &AppearanceSettings,
    current: Option<Destination>,
    direction: PageDirection,
) -> Destination {
    let order: Vec<_> = destinations(settings).collect();
    let len = order.len();
    let index = order.iter().position(|item| Some(*item) == current);
    match direction {
        PageDirection::Right => order[index.map_or(0, |i| (i + 1) % len)],
        PageDirection::Left => order[(index.unwrap_or(0) + len - 1) % len],
    }
}

impl Notch {
    fn active_destination(&self) -> Option<Destination> {
        if self.calendar.is_some() {
            return Some(Destination::Calendar);
        }
        match self.mode {
            Mode::Expanded(page) => page.map(Destination::Page),
            Mode::Notifications => Some(Destination::Notifications),
            _ => None,
        }
    }

    pub(super) fn switch_page(&mut self, direction: PageDirection, cx: &mut Context<Self>) {
        if !matches!(self.mode, Mode::Expanded(_) | Mode::Notifications) {
            self.set_mode(self.hover_mode(), cx);
        }
        let current = self.active_destination();
        let next = neighbor(self.appearance.read(cx), current, direction);
        if let (Some(Destination::Page(previous)), Destination::Page(page)) = (current, next) {
            self.transition_to(previous, page, direction, cx);
        } else {
            self.select_destination(next, cx);
        }
    }

    fn transition_to(
        &mut self,
        previous: Page,
        page: Page,
        direction: PageDirection,
        cx: &mut Context<Self>,
    ) {
        if previous == page {
            return;
        }
        self.page_switch = if cx.reduce_motion() {
            None
        } else {
            Some(super::PageSwitch::redirect(
                self.page_switch.take(),
                previous,
                page,
                direction,
                std::time::Instant::now(),
            ))
        };
        self.selection.select_page(page);
        self.set_mode(Mode::Expanded(Some(page)), cx);
    }

    pub(super) fn navigation(&self, cx: &Context<Self>) -> Stateful<Div> {
        let theme = self.palette;
        let active = self.active_destination();
        let hinted = self.nav_hint.target.filter(|_| self.nav_hint.shown);
        let reduce_motion = cx.reduce_motion();
        let settings = self.appearance.read(cx);
        // With the dock at the bottom edge, a label below the icons would fall
        // outside the notch, so it opens upwards instead.
        let dock = settings.dock_edge();
        let above = dock == Edge::Bottom;
        let vertical = dock.vertical();
        let destinations = destinations(settings)
            .chain(settings.arranger.enabled.then_some(Destination::Windows))
            .chain([Destination::Settings]);
        let count = settings.visible_pages().count() + 3 + usize::from(settings.arranger.enabled);
        // Fill each column from top to bottom, keeping all destinations visible
        // even at the minimum panel height.
        let columns = if vertical && count > 9 { 2 } else { 1 };
        let rows = count.div_ceil(columns);
        let button_height = if vertical {
            ((self.height - 16.) / rows as f32).clamp(1., 29.)
        } else {
            31.
        };
        let button_width = if vertical {
            26.
        } else {
            ((settings.layout.open_width as f32 - 104.) / count as f32).min(28.)
        };
        div()
            .id("navigation")
            .when(vertical, |d| {
                d.relative()
                    .w(px(button_width * columns as f32))
                    .h(px(button_height * rows as f32))
            })
            .flex()
            .items_center()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.nav_hint = Hint::default();
                    cx.notify();
                }
            }))
            .children(destinations.enumerate().map(|(index, dest)| {
                let selected = active == Some(dest);
                let path = dest.icon();
                div()
                    .id(path)
                    .when(dest == Destination::Page(Page::Gifs), |button| {
                        button.child(self.gif_hit_area(crate::windows::clipboard::GifArea::Icon))
                    })
                    .relative()
                    .w(px(button_width))
                    .h(px(button_height))
                    .when(vertical, |d| {
                        d.absolute()
                            .top(px((index % rows) as f32 * button_height))
                            .left(px((index / rows) as f32 * button_width))
                    })
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme.overlay(0x20))))
                    .child(theme.icon(path, if selected { 18. } else { 16. }))
                    .when(selected, |button| {
                        button.child(
                            div()
                                .absolute()
                                .when(!vertical, |d| d.bottom(px(1.)))
                                .when(vertical, |d| d.left_0())
                                .size(px(4.))
                                .rounded_full()
                                .bg(rgb(crate::icons::color(path, theme.light()))),
                        )
                    })
                    .when(
                        dest == Destination::Notifications && self.notifications.has_unread(),
                        |button| {
                            button.child(
                                div()
                                    .absolute()
                                    .right(px(4.))
                                    .top(px(5.))
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(rgb(0xff574d)),
                            )
                        },
                    )
                    .when(hinted == Some(dest), |button| {
                        let label = hint_label(theme, dest.label());
                        if vertical {
                            let offset = px(6.
                                + button_width
                                    * if dock == Edge::Left {
                                        (columns - index / rows) as f32
                                    } else {
                                        (index / rows + 1) as f32
                                    });
                            return button.child(
                                div()
                                    .absolute()
                                    .when(dock == Edge::Left, |d| d.left(offset))
                                    .when(dock == Edge::Right, |d| d.right(offset))
                                    .child(deferred(label).with_priority(1)),
                            );
                        }
                        let label = if reduce_motion {
                            label.into_any_element()
                        } else {
                            label
                                .with_animation(
                                    "navigation-hint",
                                    Animation::new(std::time::Duration::from_millis(120))
                                        .with_easing(|t| 1. - (1. - t).powi(3)),
                                    move |label, t| {
                                        let rise = px(3. * (1. - t));
                                        let label = label.opacity(t);
                                        if above {
                                            label.mb(rise)
                                        } else {
                                            label.mt(rise)
                                        }
                                    },
                                )
                                .into_any_element()
                        };
                        // A strip wider than any label, centred on the icon,
                        // so the label stays centred whatever its width.
                        let strip = div().absolute();
                        let strip = if above {
                            strip.bottom(px(33.)).items_end()
                        } else {
                            strip.top(px(33.))
                        };
                        button.child(
                            strip
                                .left(px((button_width - 140.) / 2.))
                                .w(px(140.))
                                .flex()
                                .justify_center()
                                .child(deferred(label).with_priority(1)),
                        )
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.hover_destination(dest, *hovered, cx);
                    }))
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.nav_hint = Hint::default();
                        this.select_destination(dest, cx);
                    }))
            }))
    }

    fn hover_destination(&mut self, dest: Destination, hovered: bool, cx: &mut Context<Self>) {
        let hint = &mut self.nav_hint;
        if !hovered {
            if hint.target == Some(dest) {
                hint.target = None;
                cx.notify();
            }
            return;
        }
        if self.reposition.is_some() {
            return;
        }
        hint.target = Some(dest);
        if hint.shown {
            cx.notify();
            return;
        }
        hint._reveal = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HINT_DELAY).await;
            let _ = this.update(cx, |notch, cx| {
                if notch.nav_hint.target == Some(dest) {
                    notch.nav_hint.shown = true;
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn select_notch_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.select_destination(Destination::Page(page), cx);
    }

    fn select_destination(&mut self, dest: Destination, cx: &mut Context<Self>) {
        if let (Some(Destination::Page(previous)), Destination::Page(page)) =
            (self.active_destination(), dest)
        {
            let settings = self.appearance.read(cx);
            let index = |p| {
                settings
                    .visible_pages()
                    .position(|candidate| candidate == p)
            };
            let direction = if index(page) < index(previous) {
                PageDirection::Left
            } else {
                PageDirection::Right
            };
            self.transition_to(previous, page, direction, cx);
            return;
        }
        self.page_switch = None;
        match dest {
            Destination::Page(page) => {
                self.selection.select_page(page);
                if self.mode == Mode::Expanded(Some(page)) && self.calendar.is_some() {
                    self.toggle_calendar(cx);
                } else {
                    self.set_mode(Mode::Expanded(Some(page)), cx);
                }
            }
            Destination::Calendar => self.toggle_calendar(cx),
            Destination::Notifications
                if self.mode == Mode::Notifications && self.calendar.is_some() =>
            {
                self.toggle_calendar(cx)
            }
            Destination::Notifications => self.toggle_notifications(cx),
            Destination::Windows => {
                self.keyboard_open = false;
                self.suppress_hover = true;
                self.set_mode(Mode::Compact, cx);
                self.arranger.update(cx, |m, cx| m.dashboard(cx));
            }
            Destination::Settings => self.open_settings(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppearanceSettings, Destination, Page, PageDirection, neighbor};

    fn check_cycle(settings: &AppearanceSettings, pages: &[Page]) {
        let mut expected: Vec<_> = pages.iter().copied().map(Destination::Page).collect();
        expected.extend([Destination::Calendar, Destination::Notifications]);
        for (i, &current) in expected.iter().enumerate() {
            let next = expected[(i + 1) % expected.len()];
            assert!(neighbor(settings, Some(current), PageDirection::Right) == next);
            assert!(neighbor(settings, Some(next), PageDirection::Left) == current);
        }
    }

    #[test]
    fn page_arrows_follow_the_configured_order_and_wrap() {
        let mut settings = AppearanceSettings::default();
        settings.toggle_page_visibility(Page::Pomodoro);
        settings.toggle_page_visibility(Page::PrayerTimes);
        settings.page_order = [
            Page::PrayerTimes,
            Page::Music,
            Page::Pomodoro,
            Page::FileShelf,
            Page::Clipboard,
            Page::ScreenTime,
            Page::TaskManager,
            Page::Search,
            Page::Controls,
            Page::Tasks,
            Page::Timer,
            Page::Notes,
            Page::Gifs,
        ];
        check_cycle(&settings, &settings.page_order);
    }

    #[test]
    fn page_arrows_skip_hidden_pages_in_both_directions() {
        let mut settings = AppearanceSettings::default();
        settings.toggle_page_visibility(Page::FileShelf);
        settings.toggle_page_visibility(Page::Clipboard);
        settings.toggle_page_visibility(Page::ScreenTime);
        settings.toggle_page_visibility(Page::TaskManager);
        settings.toggle_page_visibility(Page::Search);
        settings.toggle_page_visibility(Page::Controls);
        settings.toggle_page_visibility(Page::Tasks);
        settings.toggle_page_visibility(Page::Pomodoro);
        check_cycle(
            &settings,
            &[
                Page::Music,
                Page::Pomodoro,
                Page::Timer,
                Page::Notes,
                Page::Gifs,
            ],
        );
    }

    #[test]
    fn arrows_reach_calendar_and_notifications_with_one_or_no_regular_pages() {
        let mut settings = AppearanceSettings::default();
        for page in settings.page_order {
            if page != Page::Music && settings.page_visible(page) {
                settings.toggle_page_visibility(page);
            }
        }
        check_cycle(&settings, &[Page::Music]);
        settings.toggle_page_visibility(Page::Music);
        check_cycle(&settings, &[]);
    }
}
