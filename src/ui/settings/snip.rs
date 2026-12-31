use super::shortcuts::Target;
use super::{
    ACCENT, CONTROL_BACKGROUND, MUTED_TEXT, PressFeedback, SettingsView, action, chip, page_stack,
    setting_group, setting_row, setting_switch,
    text_input::{TextChanged, TextInput},
};
use crate::windows::snip::{self, Preferences, Shortcut};
use gpui::{prelude::*, *};
use std::sync::Arc;

impl SettingsView {
    pub(super) fn snipping(&mut self, cx: &mut Context<Self>) -> Div {
        let tabs =
            div()
                .flex()
                .gap(px(6.))
                .children(
                    [("General", false), ("Shortcuts", true)].map(|(name, shortcuts)| {
                        chip(name, self.snip_shortcuts == shortcuts).on_press(cx.listener(
                            move |view, _, _, cx| {
                                view.scrolls.remove(&super::Page::Snip);
                                view.snip_shortcuts = shortcuts;
                                view.shortcuts.recording = None;
                                cx.notify();
                            },
                        ))
                    }),
                );
        let stack = page_stack().child(tabs);
        let page = self
            .snip_page
            .get_or_insert_with(|| cx.new(SnipPage::new))
            .clone();
        if self.snip_shortcuts {
            return stack
                .child(self.shortcuts_panel(cx))
                .child(self.capture_shortcuts(page.read(cx), cx));
        }
        stack.child(page)
    }

    pub(super) fn edit_snip_key(&mut self, index: usize, key: Option<u32>, cx: &mut Context<Self>) {
        let Some(page) = &self.snip_page else { return };
        self.shortcuts.recording = None;
        let globals = self.global_bindings(cx);
        page.update(cx, |page, cx| {
            page.status = None;
            page.conflict = match key {
                None => Some(
                    "Use a letter, number or special key, optionally with Ctrl, Alt or Shift."
                        .into(),
                ),
                Some(code)
                    if globals
                        .iter()
                        .flatten()
                        .any(|global| global.packed() == code) =>
                {
                    Some("Already assigned to a system-wide shortcut.".into())
                }
                Some(code) => {
                    if let Some(other) = page.conflict_for(index, code) {
                        let other = &page.actions[other];
                        Some(format!(
                            "Already used by {} › {}. Clear it first.",
                            other.group, other.title
                        ))
                    } else {
                        page.change(|prefs| prefs.keys[index] = code, cx);
                        None
                    }
                }
            }
            .map(|msg| (index, msg));
        });
        cx.notify();
    }

    fn capture_shortcuts(&self, page: &SnipPage, cx: &Context<Self>) -> Div {
        let defaults = page
            .actions
            .iter()
            .enumerate()
            .any(|(i, item)| page.prefs.keys[i] != item.default);
        let controls = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(note(
                "Click a shortcut and press new keys. Click × to clear it.",
            ))
            .child(action("Restore defaults", defaults).on_press_if(
                defaults,
                cx.listener(|view, _, _, cx| {
                    view.shortcuts.recording = None;
                    if let Some(page) = &view.snip_page {
                        page.update(cx, |page, cx| {
                            page.conflict = None;
                            let mut keys = page.prefs.keys;
                            for (key, action) in keys.iter_mut().zip(&page.actions) {
                                *key = action.default;
                            }
                            page.change(|prefs| prefs.keys = keys, cx);
                        });
                    }
                    cx.notify();
                }),
            ));
        let mut list = page_stack()
            .child(controls)
            .when_some(page.status, |d, err| {
                d.child(note(err).text_color(rgb(0xffafa6)))
            });
        let mut groups = vec!["Capture", "Export"];
        for key in &page.actions {
            if !groups.contains(&key.group.as_str()) {
                groups.push(key.group.as_str());
            }
        }
        for group in groups {
            let rows = page
                .actions
                .iter()
                .enumerate()
                .filter(|(_, item)| item.group == group)
                .map(|(i, item)| {
                    let editing = self.shortcuts.recording == Some(Target::Snip(i));
                    let set = page.prefs.keys[i] != 0;
                    let label = if editing {
                        "Press keys…".to_string()
                    } else if set {
                        item.label.clone()
                    } else {
                        "Set shortcut".to_owned()
                    };
                    let key = div()
                        .id(("snip-key", i))
                        .rounded_md()
                        .px(px(10.))
                        .py(px(5.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .bg(rgb(if editing {
                            0x505691
                        } else {
                            CONTROL_BACKGROUND
                        }))
                        .when(!set && !editing, |d| d.text_color(rgb(MUTED_TEXT)))
                        .hover(|d| d.bg(rgb(super::CONTROL_HOVER)))
                        .when(editing, |button| {
                            button.tooltip(super::tip("Click again to cancel recording."))
                        })
                        .child(label)
                        .on_press(cx.listener(move |view, _, window, cx| {
                            view.shortcuts.focus.focus(window, cx);
                            view.shortcuts.recording = (!editing).then_some(Target::Snip(i));
                            if let Some(page) = &view.snip_page {
                                page.update(cx, |page, _| page.conflict = None);
                            }
                            cx.notify();
                        }));
                    let clear = div()
                        .id(("snip-unbind", i))
                        .size(px(24.))
                        .text_center()
                        .text_size(px(16.))
                        .rounded_md()
                        .when(set, |button| {
                            button
                                .child("×")
                                .cursor_pointer()
                                .tooltip(super::tip("Clear this shortcut."))
                                .text_color(rgb(crate::icons::red(false)))
                                .hover(|d| d.bg(rgb(super::CONTROL_HOVER)))
                        })
                        .on_press_if(
                            set,
                            cx.listener(move |view, _, _, cx| view.edit_snip_key(i, Some(0), cx)),
                        );
                    let issue = page
                        .conflict
                        .as_ref()
                        .filter(|(index, _)| *index == i)
                        .map(|(_, error)| error.clone());
                    let title = div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(item.title.clone())
                        .when_some(issue, |d, msg| d.child(note(msg).text_color(rgb(0xffafa6))));
                    setting_row(
                        title,
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(key)
                            .child(clear),
                    )
                });
            list = list.child(setting_group(group.to_owned(), rows));
        }
        list
    }
}

struct ToolbarIcon {
    name: String,
    icon: Arc<RenderImage>,
}

pub(super) struct SnipPage {
    prefs: Preferences,
    pattern: Entity<TextInput>,
    tools: Vec<ToolbarIcon>,
    actions: Vec<Shortcut>,
    conflict: Option<(usize, String)>,
    status: Option<&'static str>,
    dirty: bool,
}

impl SnipPage {
    fn new(cx: &mut Context<Self>) -> Self {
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
        Self {
            actions: prefs.shortcuts(),
            conflict: None,
            prefs,
            pattern,
            tools: snip::tools()
                .into_iter()
                .map(|tool| {
                    let pixels = image::RgbaImage::from_raw(40, 40, tool.pixels.to_vec())
                        .expect("40x40 BGRA toolbar icon");
                    ToolbarIcon {
                        name: tool.name(),
                        icon: Arc::new(RenderImage::new([image::Frame::new(pixels)])),
                    }
                })
                .collect(),
            status: None,
            dirty: false,
        }
    }

    fn conflict_for(&self, index: usize, code: u32) -> Option<usize> {
        if code == 0 {
            return None;
        }
        self.actions.iter().enumerate().position(|(i, other)| {
            i != index
                && self.prefs.keys[i] == code
                && self.actions[index].context & other.context != 0
        })
    }

    fn change(&mut self, edit: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        let mut next = self.prefs.clone();
        edit(&mut next);
        self.status = next.save().err();
        if self.status.is_none() {
            if self.prefs.keys != next.keys {
                self.actions = next.shortcuts();
            }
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
        let toolbar = self.tools.iter().enumerate().map(|(i, tool)| {
            let bit = 1 << i;
            let visible = self.prefs.hidden & bit == 0;
            div()
                .id(("snip-tool", i))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .size(px(38.))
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
                .hover(|style| style.border_color(rgb(ACCENT)))
                .tooltip({
                    let label = &self.actions[i].label;
                    let name = if label.is_empty() {
                        tool.name.clone()
                    } else {
                        format!("{} · {label}", tool.name)
                    };
                    move |_, cx| cx.new(|_| super::Tip(name.clone().into())).into()
                })
                .child(
                    img(tool.icon.clone())
                        .size(px(20.))
                        .when(!visible, |icon| icon.opacity(0.38)),
                )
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
            .child(setting_group(
                "PNG screenshots",
                [
                    setting_row(folder, browse),
                    setting_row("Save without asking", direct),
                    naming,
                ],
            ))
            .when_some(self.status, |d, msg| {
                d.child(note(msg).text_color(rgb(0xffa59c)))
            })
            .child(setting_group(
                "Capture toolbar",
                [
                    setting_row(
                        note("Hidden tools keep their shortcuts."),
                        action("Show all", all).on_press_if(
                            all,
                            cx.listener(|page, _, _, cx| page.change(|p| p.hidden = 0, cx)),
                        ),
                    ),
                    tools,
                ],
            ))
            .child(note(
                "Add to Shelf saves a PNG in your screenshot folder and places it on File Shelf.",
            ))
    }
}
