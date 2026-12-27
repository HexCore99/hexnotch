use super::{
    ACCENT, MUTED_TEXT, PressFeedback, action, chip, page_stack, setting_group, setting_row,
    text_input::{TextChanged, TextInput},
};
use crate::ui::{klipy_key, notch::Notch};
use gpui::{prelude::*, *};

pub(super) struct GifsPage {
    notch: WeakEntity<Notch>,
    input: Entity<TextInput>,
    saved: bool,
    error: Option<&'static str>,
}

impl GifsPage {
    pub(super) fn new(notch: WeakEntity<Notch>, cx: &mut Context<Self>) -> Self {
        let input =
            cx.new(|cx| TextInput::new("klipy-key", "Paste your KLIPY API key", cx).password());
        cx.subscribe(&input, |page, _, _: &TextChanged, cx| {
            page.error = None;
            cx.notify();
        })
        .detach();
        Self {
            notch,
            input,
            saved: klipy_key::saved().is_some(),
            error: None,
        }
    }

    fn change(&mut self, save: bool, cx: &mut Context<Self>) {
        let key = save.then(|| self.input.read(cx).value());
        match klipy_key::store(key) {
            Ok(()) => {
                self.saved = save;
                self.error = None;
                self.input.update(cx, |input, cx| input.clear(cx));
                let _ = self.notch.update(cx, |n, cx| n.gif_key_changed(cx));
            }
            Err(e) => {
                self.error = Some(if e.kind() == std::io::ErrorKind::InvalidInput {
                    "Enter a single key without spaces."
                } else {
                    "Couldn’t update the key. Check the settings folder permissions."
                })
            }
        }
        cx.notify();
    }
}

impl Render for GifsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = !self.input.read(cx).value().trim().is_empty();
        let status = if self.saved {
            "Key saved on this PC"
        } else {
            "No saved key"
        };
        let label = if self.saved {
            "Replace key"
        } else {
            "Save key"
        };
        let override_active = klipy_key::environment().is_some();
        let info = if override_active {
            "KLIPY_API_KEY takes priority. Remove the environment variable and restart HexNotch to use the saved key."
        } else {
            "Saved locally in klipy.key in your settings folder. Changes apply immediately."
        };
        let header = setting_row(
            div()
                .text_color(rgb(if self.saved { ACCENT } else { MUTED_TEXT }))
                .child(status),
            action("Get API key", true)
                .on_press(|_, _, cx| cx.open_url("https://docs.klipy.com/getting-started")),
        );
        let buttons = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .when(self.saved, |row| {
                row.child(
                    action("Remove key", true)
                        .on_press(cx.listener(|page, _, _, cx| page.change(false, cx))),
                )
            })
            .child(
                chip(label, true)
                    .when(!ready, |d| d.opacity(0.45))
                    .on_press_if(ready, cx.listener(|page, _, _, cx| page.change(true, cx))),
            );
        let form = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .child(self.input.clone())
            .child(buttons)
            .when_some(self.error, |d, e| {
                d.child(div().text_size(px(12.)).text_color(rgb(0xffa59c)).child(e))
            });
        page_stack()
            .child(setting_group("KLIPY API key", [header, form]))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED_TEXT))
                    .child(info),
            )
    }
}
