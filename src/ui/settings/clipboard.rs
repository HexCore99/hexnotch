use super::slider::{Drag, SliderPage};
use super::{MUTED_TEXT, save_error, setting_group, setting_row, setting_switch, update_settings};
use crate::appearance::{AppearanceSettings, MAX_CLIPBOARD_ITEMS, MIN_CLIPBOARD_ITEMS};
use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};

pub(super) struct ClipboardPage {
    settings: Entity<AppearanceSettings>,
    drag: Option<Drag>,
    save_failed: bool,
}

impl ClipboardPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            drag: None,
            save_failed: false,
        }
    }
}

impl SliderPage for ClipboardPage {
    const ROWS: &'static [(&'static str, u32, u32)] =
        &[("History limit", MIN_CLIPBOARD_ITEMS, MAX_CLIPBOARD_ITEMS)];
    const UNIT: &'static str = "";

    fn drag(&mut self) -> &mut Option<Drag> {
        &mut self.drag
    }

    fn commit(&mut self, _: usize, value: u32, cx: &mut Context<Self>) {
        self.save_failed =
            update_settings(&self.settings, |s| s.clipboard.history_limit = value, cx).is_err();
        cx.notify();
    }
}

impl Render for ClipboardPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.read(cx);
        let history = settings.clipboard;
        let limit = self.drag.map_or(history.limit(), |drag| drag.value);
        let toggle = setting_switch("persistent-clipboard", history.persistent).on_press(
            cx.listener(|page, _, _, cx| {
                page.save_failed = update_settings(
                    &page.settings,
                    |s| {
                        s.clipboard.persistent = !s.clipboard.persistent;
                    },
                    cx,
                )
                .is_err();
                cx.notify();
            }),
        );
        div()
            .child(Self::track_drag(cx))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(setting_group(
                "History",
                [
                    setting_row(
                        div()
                            .flex()
                            .flex_col()
                            .child("Keep history between restarts")
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED_TEXT))
                                    .child("Saves clipboard history on this PC."),
                            ),
                        toggle,
                    )
                    .h(px(54.)),
                    Self::slider(0, limit, true, settings.background.accent(), cx),
                ],
            ))
            .when(self.save_failed, |page| page.child(save_error()))
    }
}
