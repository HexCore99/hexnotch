use super::{MUTED_TEXT, save_error, setting_group, setting_row, setting_switch, update_settings};
use crate::appearance::{AppearanceSettings, Popups};
use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};

pub(super) struct PopupsPage {
    settings: Entity<AppearanceSettings>,
    save_failed: bool,
}
impl PopupsPage {
    pub fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            save_failed: false,
        }
    }
}

impl Render for PopupsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut current = self.settings.read(cx).popups;
        let mut row = |label: &'static str, field: fn(&mut Popups) -> &mut bool| {
            let enabled = *field(&mut current);
            let title = div()
                .flex()
                .flex_col()
                .child(label)
                .when(label == "Notifications", |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED_TEXT))
                            .child("Show new notifications in the notch"),
                    )
                });
            setting_row(
                title,
                setting_switch(label, enabled).on_press(cx.listener(move |this, _, _, cx| {
                    this.save_failed = update_settings(
                        &this.settings,
                        |s| {
                            let toggle = field(&mut s.popups);
                            *toggle = !*toggle;
                        },
                        cx,
                    )
                    .is_err();
                    cx.notify();
                })),
            )
            .h(px(54.))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(setting_group(
                "Show popups for",
                [
                    row("Volume", |p| &mut p.volume),
                    row("Microphone mute", |p| &mut p.microphone),
                    row("Caps Lock", |p| &mut p.caps_lock),
                    row("Brightness", |p| &mut p.brightness),
                    row("Bluetooth devices", |p| &mut p.bluetooth),
                    row("Notifications", |p| &mut p.notifications),
                ],
            ))
            .when(self.save_failed, |d| d.child(save_error()))
    }
}
