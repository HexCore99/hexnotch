use super::{
    ACCENT, CONTROL_BACKGROUND, MUTED_TEXT, PressFeedback, action, chip, page_stack, setting_group,
    setting_row, setting_switch,
    text_input::{TextChanged, TextInput},
};
use crate::windows::snip::{self, Preferences};
use gpui::{prelude::*, *};

pub(super) struct SnipPage {
    prefs: Preferences,
    pattern: Entity<TextInput>,
    tools: Vec<String>,
    status: Option<&'static str>,
    dirty: bool,
}

impl SnipPage {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = Preferences::load();
        let pattern = cx.new(|cx| {
            let mut field = TextInput::new("snip-name", "Snip_{date}_{time}", cx);
            field.set_value(&prefs.pattern, cx);
            field
        });
        cx.subscribe(&pattern, |this, field, _: &TextChanged, cx| {
            this.dirty = field.read(cx).value() != this.prefs.pattern;
            this.status = None;
            cx.notify();
        })
        .detach();
        // Reload after a change via the capture gear, preserving an unfinished name.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let next = Preferences::load();
                if next != this.prefs {
                    if !this.dirty {
                        this.pattern
                            .update(cx, |field, cx| field.set_value(&next.pattern, cx));
                    }
                    this.prefs = next;
                    this.status = None;
                    cx.notify();
                }
            }
        })
        .detach();
        Self {
            prefs,
            pattern,
            tools: snip::tools(),
            status: None,
            dirty: false,
        }
    }

    fn change(&mut self, edit: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        let mut next = self.prefs.clone();
        edit(&mut next);
        self.status = next.save().err();
        if self.status.is_none() {
            self.prefs = next;
            self.dirty = self.pattern.read(cx).value() != self.prefs.pattern;
        }
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            directories: true,
            files: false,
            multiple: false,
            prompt: Some("Choose screenshot folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = selection.await;
            let _ = this.update(cx, |page, cx| match result {
                Ok(Ok(Some(mut paths))) => {
                    if let Some(path) = paths.pop() {
                        page.change(|p| p.folder = path, cx);
                    }
                }
                Ok(Ok(None)) => {}
                _ => {
                    page.status = Some("Couldn’t open the folder picker.");
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

fn note(value: impl IntoElement) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(MUTED_TEXT))
        .child(value)
}

impl Render for SnipPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = snip::preview(self.pattern.read(cx).value());
        let apply = self.dirty && !preview.is_empty();
        let browse =
            action("Browse…", true).on_press(cx.listener(|page, _, _, cx| page.browse(cx)));
        let folder = div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child("Save folder")
            .child(note(self.prefs.folder.display().to_string()).truncate());
        let direct = setting_switch("snip-direct", self.prefs.direct)
            .on_press(cx.listener(|page, _, _, cx| page.change(|p| p.direct = !p.direct, cx)));
        let naming = div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .p(px(14.))
            .child("File name")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(self.pattern.clone()))
                    .child(
                        chip("Apply", true)
                            .when(!apply, |button| button.opacity(0.45))
                            .on_press_if(
                                apply,
                                cx.listener(|page, _, _, cx| {
                                    let pattern = page.pattern.read(cx).value().to_owned();
                                    page.change(|p| p.pattern = pattern, cx);
                                }),
                            ),
                    ),
            )
            .child(note(
                "Use {date}, {time}, {width}, {height} or {n} for a sequence.",
            ))
            .child(if preview.is_empty() {
                note("Check the file name and tokens.").text_color(rgb(0xffa59c))
            } else {
                note(format!("Example   {preview}"))
                    .truncate()
                    .text_color(rgb(ACCENT))
            });
        let toolbar = self.tools.iter().enumerate().map(|(i, name)| {
            let bit = 1 << i;
            let visible = self.prefs.hidden & bit == 0;
            div()
                .id(("snip-tool", i))
                .flex()
                .items_center()
                .gap(px(7.))
                .cursor_pointer()
                .min_h(px(30.))
                .px(px(9.))
                .rounded_md()
                .border_1()
                .border_color(rgb(if visible {
                    0x466484
                } else {
                    CONTROL_BACKGROUND
                }))
                .bg(rgb(if visible {
                    0x243b54
                } else {
                    CONTROL_BACKGROUND
                }))
                .hover(|style| style.opacity(0.83))
                .child(
                    div()
                        .text_color(rgb(if visible { ACCENT } else { MUTED_TEXT }))
                        .child(if visible { "✓" } else { "+" }),
                )
                .child(name.clone())
                .on_press(cx.listener(move |page, _, _, cx| page.change(|p| p.hidden ^= bit, cx)))
        });
        let tools = div()
            .p(px(14.))
            .flex()
            .flex_wrap()
            .gap(px(7.))
            .children(toolbar);
        let all = self.prefs.hidden != 0;
        page_stack()
            .child(setting_group("PNG screenshots", [
                setting_row(folder, browse),
                setting_row("Save without asking", direct),
                naming,
            ]))
            .when_some(self.status, |d, msg| d.child(note(msg).text_color(rgb(0xffa59c))))
            .child(setting_group("Capture toolbar", [
                setting_row(note("Hidden tools keep their shortcuts."), action("Show all",all)
                    .on_press_if(all,cx.listener(|page,_,_,cx|page.change(|p|p.hidden=0,cx)))),
                tools,
            ]))
            .child(note("F2   Choose a display      ·      Ctrl+A   All displays      ·      Ctrl+Shift+S   Save As"))
    }
}
