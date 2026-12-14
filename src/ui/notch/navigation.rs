use super::{AppearanceSettings, Mode, Notch, Page, PageDirection};
use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Page(Page),
    Calendar,
    Notifications,
    Settings,
}

impl Destination {
    fn icon(self) -> &'static str {
        match self {
            Self::Page(page) => crate::icons::page_icon(page),
            Self::Calendar => "calendar.svg",
            Self::Notifications => "bell.svg",
            Self::Settings => "settings.svg",
        }
    }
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

    pub(super) fn navigate_shortcut(&mut self, direction: PageDirection, cx: &mut Context<Self>) {
        if !matches!(self.mode, Mode::Expanded(_) | Mode::Notifications) {
            self.set_mode(Mode::Expanded(self.page), cx);
        }
        let current = self.active_destination();
        let next = neighbor(self.appearance.read(cx), current, direction);
        if matches!(
            (current, next),
            (Some(Destination::Page(_)), Destination::Page(_))
        ) {
            self.switch_page(direction, cx);
        } else {
            self.select_destination(next, cx);
        }
    }

    pub(super) fn navigation(&self, cx: &Context<Self>) -> Div {
        let theme = self.appearance.read(cx).background;
        let active = self.active_destination();
        let destinations = destinations(self.appearance.read(cx)).chain([Destination::Settings]);
        div()
            .flex()
            .items_center()
            .children(destinations.map(|dest| {
                let selected = active == Some(dest);
                div()
                    .id(dest.icon())
                    .relative()
                    .w(px(28.))
                    .h(px(31.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(0xffffff20)))
                    .child(
                        svg()
                            .path(dest.icon())
                            .size(px(16.))
                            .text_color(rgb(if selected { theme.ink() } else { theme.muted() })),
                    )
                    .when(selected, |button| {
                        button.child(
                            div()
                                .absolute()
                                .bottom(px(1.))
                                .size(px(4.))
                                .rounded_full()
                                .bg(rgb(theme.accent())),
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
                    .on_press(cx.listener(move |this, _, _, cx| {
                        this.select_destination(dest, cx);
                    }))
            }))
    }

    fn select_destination(&mut self, dest: Destination, cx: &mut Context<Self>) {
        self.page_switch = None;
        match dest {
            Destination::Page(page) => {
                self.page = Some(page);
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
            Destination::Settings => self.open_settings(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppearanceSettings, Destination, Page, PageDirection, neighbor};

    #[test]
    fn shortcuts_follow_visible_tabs_in_both_directions_and_skip_settings() {
        let mut settings = AppearanceSettings::default();
        settings.toggle_page_visibility(Page::Clipboard);
        let mut expected: Vec<_> = settings.visible_pages().map(Destination::Page).collect();
        expected.extend([Destination::Calendar, Destination::Notifications]);
        for (i, &current) in expected.iter().enumerate() {
            let next = expected[(i + 1) % expected.len()];
            assert!(neighbor(&settings, Some(current), PageDirection::Right) == next);
            assert!(neighbor(&settings, Some(next), PageDirection::Left) == current);
        }
    }
}
