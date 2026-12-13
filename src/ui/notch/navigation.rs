use super::{Mode, Notch, Page};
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

impl Notch {
    pub(super) fn navigation(&self, cx: &Context<Self>) -> Div {
        let theme = self.appearance.read(cx).background;
        let active = if self.calendar.is_some() {
            Some(Destination::Calendar)
        } else {
            match self.mode {
                Mode::Expanded(page) => page.map(Destination::Page),
                Mode::Notifications => Some(Destination::Notifications),
                _ => None,
            }
        };
        let destinations = self
            .appearance
            .read(cx)
            .visible_pages()
            .map(Destination::Page)
            .chain([
                Destination::Calendar,
                Destination::Notifications,
                Destination::Settings,
            ]);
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
                        this.page_switch = None;
                        match dest {
                            Destination::Page(page) => {
                                this.page = Some(page);
                                if this.mode == Mode::Expanded(Some(page))
                                    && this.calendar.is_some()
                                {
                                    this.toggle_calendar(cx);
                                } else {
                                    this.set_mode(Mode::Expanded(Some(page)), cx);
                                }
                            }
                            Destination::Calendar => this.toggle_calendar(cx),
                            Destination::Notifications
                                if this.mode == Mode::Notifications && this.calendar.is_some() =>
                            {
                                this.toggle_calendar(cx)
                            }
                            Destination::Notifications => this.toggle_notifications(cx),
                            Destination::Settings => this.open_settings(cx),
                        }
                    }))
            }))
    }
}
