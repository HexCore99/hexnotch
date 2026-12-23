mod markdown;
use super::{Notch, PAGE_ARROW_WIDTH};
use crate::ui::{
    button::PressFeedback,
    note_format::Format,
    palette::Palette,
    scrollbar::with_scroll_handle,
    settings::text_input::{History, NoteCursor, Styles, TextChanged, TextInput, Tool},
};
use gpui::{prelude::*, *};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
struct Note {
    title: String,
    body: String,
    #[serde(default, skip_serializing_if = "Styles::empty")]
    styles: Styles,
}

#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Debug)]
struct Book {
    items: Vec<Note>,
    selected: usize,
}

impl Book {
    fn read(path: &Path) -> io::Result<Self> {
        let mut book: Self = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e),
        };
        book.ensure_selection();
        Ok(book)
    }
    fn ensure_selection(&mut self) {
        if self.items.is_empty() {
            self.items.push(Note::default());
        }
        self.selected = self.selected.min(self.items.len() - 1);
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("Missing notes directory"))?;
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}

// Serialize background writes and the final shutdown flush. A delayed older
// snapshot must never replace a newer revision.
#[derive(Default)]
struct Writer(Mutex<u64>);
impl Writer {
    fn write(&self, path: &Path, revision: u64, book: &Book) -> io::Result<()> {
        let mut saved = self
            .0
            .lock()
            .map_err(|_| io::Error::other("Notes writer unavailable"))?;
        if revision > *saved {
            *saved = revision;
            book.save(path)?;
        }
        Ok(())
    }
}

pub(super) struct Notes {
    path: Option<PathBuf>,
    book: Book,
    histories: std::collections::VecDeque<(usize, History, History)>,
    title: Entity<TextInput>,
    body: Entity<TextInput>,
    preview: Option<Vec<markdown::Block>>,
    titles: ScrollHandle,
    reader: ScrollHandle,
    reveal: super::filters::Reveal,
    confirm: bool,
    load_failed: bool,
    save_failed: bool,
    revision: u64,
    dirty: bool,
    writer: Arc<Writer>,
    save_task: Option<Task<()>>,
}

impl Notes {
    pub(super) fn new(cx: &mut Context<Notch>) -> Self {
        let owner = cx.weak_entity();
        let title = cx.new(|cx| {
            TextInput::new("notes-title", "Untitled", cx)
                .note(false)
                .in_notch(owner.clone())
        });
        let body = cx.new(|cx| {
            TextInput::new("notes-body", "Write in Markdown…", cx)
                .note(true)
                .in_notch(owner)
        });
        cx.subscribe(&body, |_, _, _: &NoteCursor, cx| cx.notify())
            .detach();
        for field in [&title, &body] {
            cx.subscribe(field, |n, field, _: &TextChanged, cx| {
                let notes = &mut n.notes;
                if let Some(note) = notes.book.items.get_mut(notes.book.selected) {
                    if field == notes.title {
                        field.read(cx).value().clone_into(&mut note.title);
                    } else {
                        field.read(cx).value().clone_into(&mut note.body);
                        note.styles = field.read(cx).styles().clone();
                    }
                    notes.confirm = false;
                    notes.changed(cx);
                }
            })
            .detach();
        }
        Self {
            path: None,
            book: Book::default(),
            histories: Default::default(),
            title,
            body,
            preview: None,
            titles: ScrollHandle::new(),
            reader: ScrollHandle::new(),
            reveal: Default::default(),
            confirm: false,
            load_failed: false,
            save_failed: false,
            revision: 0,
            dirty: false,
            writer: Default::default(),
            save_task: None,
        }
    }

    pub(super) fn set_open(&mut self, open: bool, cx: &mut Context<Notch>) {
        self.confirm = false;
        if !open || self.path.is_some() {
            return;
        }
        let Some((path, book)) = crate::appearance::settings_directory().and_then(|dir| {
            let path = dir.join("notes.json");
            Book::read(&path).ok().map(|book| (path, book))
        }) else {
            self.load_failed = true;
            return;
        };
        self.load_failed = false;
        self.path = Some(path);
        self.book = book;
        self.load_fields(cx);
    }

    // Keep a bounded set of recently edited notes. Histories never go to disk.
    fn remember(&mut self, cx: &mut Context<Notch>) {
        let title = self
            .title
            .update(cx, |t, _| t.swap_history(History::default()));
        let body = self
            .body
            .update(cx, |t, _| t.swap_history(History::default()));
        self.histories.push_front((self.book.selected, title, body));
        self.histories.truncate(3);
    }
    fn load_fields(&mut self, cx: &mut Context<Notch>) {
        let note = &self.book.items[self.book.selected];
        self.title.update(cx, |t, cx| t.load_note(&note.title, cx));
        self.body.update(cx, |t, cx| {
            t.load_note(&note.body, cx);
            t.set_styles(note.styles.clone());
        });
        if let Some(i) = self
            .histories
            .iter()
            .position(|(id, ..)| *id == self.book.selected)
        {
            let (_, title, body) = self.histories.remove(i).unwrap();
            self.title.update(cx, |t, _| t.swap_history(title));
            self.body.update(cx, |t, _| t.swap_history(body));
        }
        self.confirm = false;
        self.reader.set_offset(point(px(0.), px(0.)));
        if note.styles.rich {
            self.preview = None;
        } else if self.preview.is_some() {
            self.preview = Some(markdown::parse(&note.body));
        }
        self.titles.scroll_to_item(self.book.selected);
    }

    fn changed(&mut self, cx: &mut Context<Notch>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.dirty = true;
        self.revision += 1;
        let revision = self.revision;
        let writer = self.writer.clone();
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let Ok(book) = this.read_with(cx, |n, _| n.notes.book.clone()) else {
                return;
            };
            let failed = cx
                .background_executor()
                .spawn(async move { writer.write(&path, revision, &book).is_err() })
                .await;
            let _ = this.update(cx, |n, cx| {
                if n.notes.revision == revision {
                    n.notes.dirty = failed;
                    n.notes.save_failed = failed;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn flush(&mut self) {
        if self.dirty
            && let Some(path) = &self.path
        {
            self.save_task = None;
            if let Err(e) = self.writer.write(path, self.revision + 1, &self.book) {
                crate::diagnostic_error!("Could not save notes: {e}");
            }
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Notch>) {
        self.confirm = false;
        if self.preview.take().is_some() {
            self.body
                .update(cx, |field, cx| field.focus_field(window, cx));
        } else {
            self.preview = Some(markdown::parse(self.body.read(cx).value()));
            self.reader.set_offset(point(px(0.), px(0.)));
            window.blur(cx);
        }
        self.reveal.start();
        cx.notify();
    }
}

fn action(theme: Palette, label: &'static str) -> Stateful<Div> {
    div()
        .id(label)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .rounded(px(9.))
        .h(px(30.))
        .px(px(10.))
        .bg(rgb(theme.control))
        .text_size(px(12.))
        .text_color(rgb(theme.ink()))
        .hover(|d| d.bg(rgb(theme.hover)))
        .child(label)
}

impl Notch {
    fn rich_toolbar(&self, theme: Palette, cx: &Context<Self>) -> Div {
        use Tool::*;
        let input = self.notes.body.read(cx);
        let face = input.face();
        let size = input.paragraph_size();
        let tools = [
            (Heading, "H", "Heading", input.heading()),
            (Bold, "B", "Bold · Ctrl+B", face.weight >= 700),
            (Italic, "I", "Italic · Ctrl+I", face.italic),
            (Strike, "S", "Strikethrough", face.strike),
            (Bullets, "list-bullets.svg", "Bulleted list", false),
            (Numbers, "1.", "Numbered list", false),
            (
                Check,
                "checklist.svg",
                "To-do list · Click a box to check it",
                false,
            ),
            (Smaller, "−", "Decrease paragraph size", false),
            (Larger, "+", "Increase paragraph size", false),
            (Weight, "", "Cycle font weight", false),
        ];
        div()
            .flex()
            .w_full()
            .flex_none()
            .items_center()
            .justify_between()
            .px(px(4.))
            .h(px(32.))
            .bg(rgb(theme.card))
            .rounded(px(10.))
            .children(tools.into_iter().map(|(tool, label, tip, active)| {
                let item = div()
                    .id(tip)
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(25.))
                    .w(px(if tool == Weight { 34. } else { 23. }))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .tooltip(crate::ui::settings::tip(tip))
                    .text_size(px(13.))
                    .when(active, |d| d.bg(rgb(theme.selected)))
                    .when(tool == Bold, |d| d.font_weight(FontWeight::EXTRA_BOLD))
                    .when(tool == Italic, |d| d.italic())
                    .when(tool == Strike, |d| d.line_through())
                    .when(tool == Weight, |d| {
                        d.bg(rgb(theme.control))
                            .text_size(px(11.))
                            .font_weight(FontWeight(face.weight as f32))
                    })
                    .hover(|d| d.bg(rgb(theme.hover)))
                    .child(if tool == Weight {
                        face.weight.to_string().into_any_element()
                    } else if label.ends_with(".svg") {
                        svg()
                            .path(label)
                            .size(px(15.))
                            .text_color(rgb(theme.ink()))
                            .into_any_element()
                    } else {
                        label.into_any_element()
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_press(cx.listener(move |n, _, window, cx| {
                        n.notes.body.update(cx, |field, cx| {
                            field.rich_tool(tool, cx);
                            field.focus_field(window, cx);
                        });
                    }));
                if tool == Smaller {
                    div()
                        .flex()
                        .items_center()
                        .child(item)
                        .child(div().text_size(px(11.)).child(size.to_string()))
                        .into_any_element()
                } else {
                    item.into_any_element()
                }
            }))
    }

    fn note_toolbar(&self, theme: Palette, cx: &Context<Self>) -> Div {
        use Format::*;
        let controls = [
            (Heading, "H", "Heading"),
            (Bold, "B", "Bold · Ctrl+B"),
            (Italic, "I", "Italic · Ctrl+I"),
            (Strike, "S", "Strikethrough"),
            (Bullets, "list-bullets.svg", "Bulleted list"),
            (Numbered, "1.", "Numbered list"),
            (Checklist, "checklist.svg", "Checklist"),
            (Quote, "quote.svg", "Quote"),
            (Code, "search-code.svg", "Code"),
            (Link, "link.svg", "Link · Ctrl+K"),
        ];
        div()
            .flex()
            .w_full()
            .flex_none()
            .items_center()
            .justify_between()
            .px(px(4.))
            .h(px(32.))
            .bg(rgb(theme.card))
            .rounded(px(10.))
            .children(controls.into_iter().map(|(format, label, tip)| {
                div()
                    .id(tip)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(25.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .tooltip(crate::ui::settings::tip(tip))
                    .text_size(px(13.))
                    .text_color(rgb(theme.ink()))
                    .when(format == Bold, |d| d.font_weight(FontWeight::EXTRA_BOLD))
                    .when(format == Italic, |d| d.italic())
                    .when(format == Strike, |d| d.line_through())
                    .hover(|d| d.bg(rgb(theme.selected)))
                    .child(if label.ends_with(".svg") {
                        svg()
                            .path(label)
                            .size(px(16.))
                            .text_color(rgb(theme.ink()))
                            .into_any_element()
                    } else {
                        label.into_any_element()
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_press(cx.listener(move |n, _, window, cx| {
                        n.notes.body.update(cx, |field, cx| {
                            field.format_note(format, cx);
                            field.focus_field(window, cx);
                        });
                    }))
            }))
    }

    pub(super) fn notes_panel(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.palette;
        let notes = &self.notes;
        let body_width = width - 2. * PAGE_ARROW_WIDTH;
        let rail = (body_width * 0.30).clamp(128., 205.);
        let root = div()
            .w(px(body_width))
            .h(px(height))
            .py(px(6.))
            .flex_none()
            .flex()
            .gap(px(9.))
            .text_color(rgb(theme.ink()))
            .text_size(px(12.))
            .overflow_hidden();
        if notes.load_failed || notes.path.is_none() {
            return root.child(super::filters::empty(
                theme,
                "notes.svg",
                "Couldn’t load notes. Reopen Notes to retry.",
            ));
        }
        let list = div()
            .id("note-titles")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&notes.titles)
            .children(notes.book.items.iter().enumerate().map(|(i, note)| {
                let active = i == notes.book.selected;
                let title = note.title.trim();
                div()
                    .id(("note", i))
                    .w_full()
                    .h(px(34.))
                    .flex_none()
                    .flex()
                    .gap(px(6.))
                    .items_center()
                    .rounded(px(9.))
                    .px(px(7.))
                    .when(active, |d| d.bg(rgb(theme.selected)))
                    .when(!active, |d| {
                        d.text_color(rgb(theme.muted()))
                            .hover(|d| d.bg(rgb(theme.hover)))
                    })
                    .cursor_pointer()
                    .child(
                        svg()
                            .path("notes.svg")
                            .flex_none()
                            .size(px(14.))
                            .text_color(rgb(if active {
                                theme.accent()
                            } else {
                                theme.muted()
                            })),
                    )
                    .child(div().min_w_0().truncate().child(if title.is_empty() {
                        "Untitled".to_owned()
                    } else {
                        title.to_owned()
                    }))
                    .on_press(cx.listener(move |n, _, window, cx| {
                        let notes = &mut n.notes;
                        if i >= notes.book.items.len() || i == notes.book.selected {
                            return;
                        }
                        notes.remember(cx);
                        notes.book.selected = i;
                        notes.load_fields(cx);
                        notes.reveal.start();
                        if notes.preview.is_none() {
                            notes
                                .body
                                .update(cx, |field, cx| field.focus_field(window, cx));
                        }
                        notes.changed(cx);
                    }))
            }));
        let rich = notes.body.read(cx).rich();
        let side = div()
            .w(px(rail))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(
                action(theme, "+  New note")
                    .bg(rgb(theme.selected))
                    .on_press(cx.listener(|n, _, window, cx| {
                        let notes = &mut n.notes;
                        let rich = notes.body.read(cx).rich();
                        notes.remember(cx);
                        for (id, ..) in &mut notes.histories {
                            *id += 1;
                        }
                        let mut note = Note::default();
                        note.styles.rich = rich;
                        notes.book.items.insert(0, note);
                        notes.book.selected = 0;
                        notes.preview = None;
                        notes.load_fields(cx);
                        notes.reveal.start();
                        notes
                            .title
                            .update(cx, |field, cx| field.focus_field(window, cx));
                        notes.changed(cx);
                    })),
            )
            .child(with_scroll_handle(
                theme,
                "notes-list-bar",
                list,
                &notes.titles,
            ))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .bg(rgb(theme.card))
                    .p(px(3.))
                    .children(
                        [
                            (false, "Markdown", "search-code.svg"),
                            (true, "Rich text", "notes.svg"),
                        ]
                        .map(|(target, label, icon)| {
                            let active = target == rich;
                            div()
                                .id(label)
                                .h(px(27.))
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .px(px(8.))
                                .rounded(px(8.))
                                .text_size(px(11.))
                                .cursor_pointer()
                                .text_color(rgb(if active { theme.ink() } else { theme.muted() }))
                                .when(active, |d| d.bg(rgb(theme.selected)))
                                .when(!active, |d| d.hover(|d| d.bg(rgb(theme.hover))))
                                .child(svg().path(icon).size(px(14.)).text_color(rgb(if active {
                                    theme.accent()
                                } else {
                                    theme.muted()
                                })))
                                .child(label)
                                .on_press(cx.listener(move |n, _, window, cx| {
                                    let notes = &mut n.notes;
                                    if notes.body.read(cx).rich() == target {
                                        return;
                                    }
                                    notes.preview = None;
                                    notes.confirm = false;
                                    notes.reveal.start();
                                    notes.body.update(cx, |field, cx| {
                                        field.switch_mode(cx);
                                        field.focus_field(window, cx);
                                    });
                                    cx.notify();
                                }))
                        }),
                    ),
            );
        let preview = notes.preview.is_some();
        let head = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .flex_none()
            .child(div().min_w_0().flex_1().child(notes.title.clone()))
            .when(!rich, |d| {
                d.child(
                    action(theme, if preview { "Edit" } else { "Preview" })
                        .w(px(68.))
                        .on_press(cx.listener(|n, _, window, cx| n.notes.toggle(window, cx))),
                )
            })
            .child(
                div()
                    .id("remove-note")
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(30.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .tooltip(crate::ui::settings::tip("Delete note"))
                    .bg(rgb(theme.card))
                    .hover(|d| d.bg(rgb(theme.hover)))
                    .child(
                        svg()
                            .path("trash.svg")
                            .size(px(15.))
                            .text_color(rgb(theme.muted())),
                    )
                    .on_press(cx.listener(|n, _, _, cx| {
                        n.notes.confirm = !n.notes.confirm;
                        cx.notify();
                    })),
            );
        let content = if let Some(blocks) = &notes.preview {
            let reader = div()
                .id("note-preview")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .track_scroll(&notes.reader)
                .px(px(11.))
                .py(px(9.))
                .text_size(px(13.))
                .font_weight(FontWeight::NORMAL)
                .children(blocks.iter().map(|b| b.render(theme)))
                .when(blocks.is_empty(), |d| {
                    d.text_color(rgb(theme.muted()))
                        .child("Nothing to preview yet")
                });
            with_scroll_handle(theme, "notes-reader-bar", reader, &notes.reader)
                .rounded(px(10.))
                .bg(rgb(theme.card))
                .overflow_hidden()
        } else {
            div().flex_1().min_h_0().child(notes.body.clone())
        };
        let main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(head)
            .when(!preview, |d| {
                d.child(if rich {
                    self.rich_toolbar(theme, cx)
                } else {
                    self.note_toolbar(theme, cx)
                })
            })
            .when(notes.confirm, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .flex_none()
                        .child(div().flex_1().child("Delete this note?"))
                        .child(action(theme, "Cancel").on_press(cx.listener(|n, _, _, cx| {
                            n.notes.confirm = false;
                            cx.notify();
                        })))
                        .child(
                            action(theme, "Delete")
                                .text_color(rgb(theme.warning()))
                                .on_press(cx.listener(|n, _, _, cx| {
                                    let notes = &mut n.notes;
                                    if !notes.confirm {
                                        return;
                                    }
                                    notes.book.items.remove(notes.book.selected);
                                    for (id, ..) in &mut notes.histories {
                                        if *id > notes.book.selected {
                                            *id -= 1;
                                        }
                                    }
                                    notes.book.ensure_selection();
                                    notes.preview = None;
                                    notes.load_fields(cx);
                                    notes.changed(cx);
                                })),
                        ),
                )
            })
            .child(notes.reveal.apply(content, window, cx))
            .when(notes.save_failed, |d| {
                d.child(
                    action(theme, "Save failed · Retry")
                        .text_color(rgb(theme.warning()))
                        .on_press(cx.listener(|n, _, _, cx| n.notes.changed(cx))),
                )
            });
        root.child(side)
            .child(main)
            .on_key_down(cx.listener(|n, e: &KeyDownEvent, window, cx| {
                if (e.keystroke.key == "enter"
                    || (e.keystroke.key == "tab"
                        && !e.keystroke.modifiers.control
                        && !e.keystroke.modifiers.alt))
                    && n.notes.preview.is_none()
                {
                    window.prevent_default();
                    n.notes
                        .body
                        .update(cx, |field, cx| field.focus_field(window, cx));
                    cx.stop_propagation();
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Book, Writer, fs};
    #[test]
    fn legacy_notes_open_in_markdown() {
        let json = r#"{"items":[{"title":"First","body":"**saved**"}],"selected":0}"#;
        let book: Book = serde_json::from_str(json).unwrap();
        assert!(book.items[0].styles.empty());
        assert_eq!(serde_json::to_string(&book).unwrap(), json);
    }
    #[test]
    fn saves_markdown_and_ignores_late_writes() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("notes.json");
        let mut book = Book::read(&path).unwrap();
        book.items[0].body = "# Title\n\n**Bold** 🚀".into();
        let writer = Writer::default();
        writer.write(&path, 2, &book).unwrap();
        writer.write(&path, 1, &Book::default()).unwrap();
        assert_eq!(Book::read(&path).unwrap(), book);
        fs::write(&path, b"broken").unwrap();
        assert!(Book::read(&path).is_err());
    }
}
