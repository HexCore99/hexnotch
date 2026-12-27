mod detached;
mod export;
mod files;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<files::Source>,
    #[serde(default, skip_serializing_if = "Styles::empty")]
    styles: Styles,
}

#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Debug)]
struct Book {
    items: Vec<Note>,
    selected: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    closed: Vec<Note>,
}

impl Book {
    fn read(path: &Path) -> io::Result<Self> {
        let mut book: Self = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self {
                items: vec![Note::default()],
                ..Self::default()
            },
            Err(e) => return Err(e),
        };
        book.ensure_selection();
        Ok(book)
    }
    fn ensure_selection(&mut self) {
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
    }

    fn remove(&mut self, index: usize) -> Option<Note> {
        if index >= self.items.len() {
            return None;
        }
        let note = self.items.remove(index);
        if index < self.selected {
            self.selected -= 1;
        }
        self.ensure_selection();
        Some(note)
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
    detached: Option<WindowHandle<detached::EditorWindow>>,
    choosing_format: bool,
    exporting: bool,
    export_status: Option<(bool, String)>,
    export_directory: Option<PathBuf>,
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
                        notes.export_status = None;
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
            detached: None,
            choosing_format: false,
            exporting: false,
            export_status: None,
            export_directory: None,
        }
    }

    pub(super) fn set_open(&mut self, open: bool, cx: &mut Context<Notch>) {
        if self.detached.is_none() {
            self.confirm = false;
            self.choosing_format = false;
        }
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
        if self.book.items.is_empty() {
            return;
        }
        let title = self
            .title
            .update(cx, |t, _| t.swap_history(History::default()));
        let body = self
            .body
            .update(cx, |t, _| t.swap_history(History::default()));
        self.histories.push_front((self.book.selected, title, body));
        self.histories.truncate(3);
    }
    fn insert_note(&mut self, note: Note, cx: &mut Context<Notch>) {
        self.remember(cx);
        for (id, ..) in &mut self.histories {
            *id += 1;
        }
        self.book.items.insert(0, note);
        self.book.selected = 0;
        self.preview = None;
        self.load_fields(cx);
    }

    fn remove_note(&mut self, index: usize, cx: &mut Context<Notch>) -> Option<Note> {
        let selected = self.book.selected == index;
        let note = self.book.remove(index)?;
        // Drop the removed note's undo history so it cannot reappear in its neighbor.
        self.histories.retain(|(id, ..)| *id != index);
        for (id, ..) in &mut self.histories {
            if *id > index {
                *id -= 1;
            }
        }
        self.confirm = false;
        if selected {
            self.preview = None;
            self.load_fields(cx);
        }
        Some(note)
    }

    fn close_note(&mut self, index: usize, cx: &mut Context<Notch>) {
        if let Some(note) = self.remove_note(index, cx) {
            self.book.closed.push(note);
            self.changed(cx);
        }
    }

    fn reopen_note(&mut self, cx: &mut Context<Notch>) {
        if let Some(note) = self.book.closed.pop() {
            self.insert_note(note, cx);
            self.changed(cx);
        }
    }

    fn load_fields(&mut self, cx: &mut Context<Notch>) {
        self.export_status = None;
        self.choosing_format = false;
        let empty = Note::default();
        let note = self.book.items.get(self.book.selected).unwrap_or(&empty);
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
    fn save_note_as(&mut self, format: export::Format, cx: &mut Context<Self>) {
        if self.notes.exporting {
            return;
        }
        let body = self.notes.body.read(cx);
        let source = body.value().to_owned();
        let styles = body.styles().clone();
        self.notes.choosing_format = false;
        let filename = export::filename(self.notes.title.read(cx).value(), format);
        let directory = self
            .notes
            .export_directory
            .clone()
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(PathBuf::from)
                    .map(|p| p.join("Documents"))
                    .filter(|p| p.is_dir())
            })
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let picker = cx.prompt_for_new_path(&directory, Some(&filename));
        self.notes.exporting = true;
        self.notes.export_status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(path))) => {
                    let directory = path.parent().map(Path::to_path_buf);
                    let saved = cx.background_executor().spawn(async move {
                        export::save_copy(path,format,&source,&styles)
                    }).await;
                    Some((directory, saved.map(|p| format!("Saved copy: {}",p.display()))
                        .map_err(|error|match error.kind(){
                            io::ErrorKind::AlreadyExists=>"That file already exists. Choose a new name or select the existing file.",
                            _=>"Couldn’t save the file. Check the folder permissions and try again."
                        })))
                }
                Ok(Ok(None)) => None,
                _ => Some((None, Err("Couldn’t open the Save as dialog. Try again."))),
            };
            let _ = this.update(cx, |n, cx| {
                n.notes.exporting = false;
                if let Some((directory, result)) = result {
                    n.notes.export_directory = directory.or(n.notes.export_directory.take());
                    n.notes.export_status = Some(match result {
                        Ok(message) => (true, message),
                        Err(message) => (false, message.to_owned()),
                    });
                }
                cx.notify();
            });
        }).detach();
    }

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
        let body_width = width - 2. * PAGE_ARROW_WIDTH;
        if let Some(handle) = self.notes.detached {
            return self.detached_placeholder(handle, body_width, height, cx);
        }
        self.editor_panel(body_width, height, false, window, cx)
    }

    fn editor_panel(
        &self,
        body_width: f32,
        height: f32,
        detached: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.palette;
        let notes = &self.notes;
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
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(if title.is_empty() {
                                "Untitled".to_owned()
                            } else {
                                title.to_owned()
                            }),
                    )
                    .child(
                        div()
                            .id(("close-note", i))
                            .size(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .text_size(px(16.))
                            .text_color(rgb(theme.muted()))
                            .hover(|d| d.bg(rgb(theme.hover)).text_color(rgb(theme.ink())))
                            .tooltip(crate::ui::settings::tip(
                                "Close note · keep its contents and original file",
                            ))
                            .child("×")
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_press(cx.listener(move |n, _, _, cx| {
                                cx.stop_propagation();
                                n.notes.close_note(i, cx);
                            })),
                    )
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
                div()
                    .flex()
                    .gap(px(5.))
                    .child(
                        action(theme, "+  New note")
                            .flex_1()
                            .px(px(4.))
                            .bg(rgb(theme.selected))
                            .on_press(cx.listener(|n, _, window, cx| {
                                let notes = &mut n.notes;
                                let rich = notes.body.read(cx).rich();
                                let mut note = Note::default();
                                note.styles.rich = rich;
                                notes.insert_note(note, cx);
                                notes.reveal.start();
                                notes
                                    .title
                                    .update(cx, |field, cx| field.focus_field(window, cx));
                                notes.changed(cx);
                            })),
                    )
                    .when(!detached, |d| {
                        d.child(
                            div()
                                .id("detach-notes")
                                .size(px(30.))
                                .flex_none()
                                .rounded(px(9.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(theme.control))
                                .hover(|d| d.bg(rgb(theme.hover)))
                                .cursor_pointer()
                                .tooltip(crate::ui::settings::tip(
                                    "Detach notes into a resizable window",
                                ))
                                .child(
                                    svg()
                                        .path("open-external.svg")
                                        .size(px(15.))
                                        .text_color(rgb(theme.ink())),
                                )
                                .on_press(
                                    cx.listener(|n, _, window, cx| n.detach_notes(window, cx)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(5.))
                    .child(
                        action(theme, "Open")
                            .px(px(3.))
                            .flex_1()
                            .gap(px(5.))
                            .tooltip(crate::ui::settings::tip("Open a text file · Ctrl+O"))
                            .child(
                                svg()
                                    .path("search-folder.svg")
                                    .size(px(14.))
                                    .text_color(rgb(theme.muted())),
                            )
                            .on_press(cx.listener(|n, _, w, cx| n.open_note_file(w, cx))),
                    )
                    .when(
                        notes
                            .book
                            .items
                            .get(notes.book.selected)
                            .is_some_and(|note| note.file.is_some()),
                        |d| {
                            d.child(
                                action(theme, "Save")
                                    .px(px(8.))
                                    .tooltip(crate::ui::settings::tip(
                                        "Save to the original file · Ctrl+S",
                                    ))
                                    .on_press(cx.listener(|n, _, _, cx| n.save_original(cx))),
                            )
                        },
                    ),
            )
            .child(with_scroll_handle(
                theme,
                "notes-list-bar",
                list,
                &notes.titles,
            ))
            .when(!notes.book.closed.is_empty(), |d| {
                d.child(
                    action(theme, "Reopen closed")
                        .tooltip(crate::ui::settings::tip(
                            "Reopen the most recently closed note, including unsaved content",
                        ))
                        .on_press(cx.listener(|n, _, _, cx| n.notes.reopen_note(cx))),
                )
            })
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
        if notes.book.items.is_empty() {
            return root.child(side).child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .text_color(rgb(theme.muted()))
                    .child("No notes open")
                    .child(
                        div()
                            .text_size(px(11.))
                            .child("Create a new note, open a file, or reopen a closed note."),
                    ),
            );
        }
        let preview = notes.preview.is_some();
        let head = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .flex_none()
            .child(div().min_w_0().flex_1().child(notes.title.clone()))
            .child(
                action(
                    theme,
                    if notes.exporting {
                        "Working…"
                    } else {
                        "Save as…"
                    },
                )
                .tooltip(crate::ui::settings::tip(
                    "Save a Markdown (.md) or plain text (.txt) copy.",
                ))
                .when(notes.exporting, |d| d.opacity(0.5))
                .when(!notes.exporting, |d| {
                    d.on_press(cx.listener(|n, _, _, cx| {
                        n.notes.choosing_format = !n.notes.choosing_format;
                        n.notes.confirm = false;
                        n.notes.export_status = None;
                        cx.notify();
                    }))
                }),
            )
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
                    .tooltip(crate::ui::settings::tip(
                        "Permanently delete this note from HexNotch",
                    ))
                    .bg(rgb(theme.card))
                    .hover(|d| d.bg(rgb(theme.hover)))
                    .child(
                        svg()
                            .path("trash.svg")
                            .size(px(15.))
                            .text_color(rgb(theme.muted())),
                    )
                    .on_press(cx.listener(|n, _, _, cx| {
                        n.notes.choosing_format = false;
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
            .when_some(notes.export_status.as_ref(), |d, (saved, message)| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .truncate()
                        .text_color(rgb(if *saved {
                            theme.muted()
                        } else {
                            theme.warning()
                        }))
                        .child(message.clone()),
                )
            })
            .when(notes.choosing_format, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(5.))
                        .children(
                            [
                                ("Markdown .md", export::Format::Markdown),
                                ("Text .txt", export::Format::Text),
                            ]
                            .map(|(label, format)| {
                                action(theme, label).flex_1().px(px(4.)).on_press(
                                    cx.listener(move |n, _, _, cx| n.save_note_as(format, cx)),
                                )
                            }),
                        )
                        .child(action(theme, "Cancel").on_press(cx.listener(|n, _, _, cx| {
                            n.notes.choosing_format = false;
                            cx.notify();
                        }))),
                )
            })
            .when(!preview && !notes.choosing_format, |d| {
                d.child(if rich {
                    self.rich_toolbar(theme, cx)
                } else {
                    self.note_toolbar(theme, cx)
                })
            })
            .when(notes.confirm, |d| {
                d.child(
                    div()
                        .flex().flex_col()
                        .gap(px(6.))
                        .flex_none()
                        .p(px(10.)).rounded(px(9.)).bg(rgb(theme.card))
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(theme.warning())).child("Permanently delete this note?"))
                        .child(div().text_size(px(11.)).text_color(rgb(theme.muted()))
                            .child("This removes the stored note from HexNotch and cannot be undone. Original files on disk are kept."))
                        .child(div().flex().justify_end().gap(px(6.))
                        .child(action(theme, "Cancel").on_press(cx.listener(|n, _, _, cx| {
                            n.notes.confirm = false;
                            cx.notify();
                        })))
                        .child(
                            action(theme, "Delete permanently")
                                .text_color(rgb(theme.warning()))
                                .on_press(cx.listener(|n, _, _, cx| {
                                    let notes = &mut n.notes;
                                    if !notes.confirm {
                                        return;
                                    }
                                    notes.remove_note(notes.book.selected, cx);
                                    notes.changed(cx);
                                })),
                        )),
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
                let key = &e.keystroke;
                if key.modifiers.control
                    && !key.modifiers.alt
                    && matches!(key.key.as_str(), "o" | "s")
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if key.key == "o" {
                        n.open_note_file(window, cx);
                    } else if key.modifiers.shift {
                        n.notes.choosing_format = true;
                        cx.notify();
                    } else {
                        n.save_original(cx);
                    }
                    return;
                }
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
    use super::{Book, Note, Writer, fs};

    #[test]
    fn closing_preserves_content_across_restart_and_keeps_selection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.json");
        let mut book = Book {
            items: ["First", "Second", "Third"]
                .map(|title| Note {
                    title: title.into(),
                    body: format!("**Unsaved {title}** 🚀"),
                    ..Default::default()
                })
                .to_vec(),
            selected: 2,
            ..Default::default()
        };
        let closed = book.remove(0).unwrap();
        book.closed.push(closed);
        assert_eq!(book.items[book.selected].title, "Third");
        book.save(&path).unwrap();
        let mut loaded = Book::read(&path).unwrap();
        assert_eq!(loaded, book);
        let restored = loaded.closed.pop().unwrap();
        assert_eq!(restored.title, "First");
        assert_eq!(restored.body, "**Unsaved First** 🚀");
    }

    #[test]
    fn deleting_or_closing_the_last_note_keeps_original_files() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.md");
        let store = dir.path().join("notes.json");
        fs::write(&original, "Original content").unwrap();
        let note: Note = serde_json::from_value(serde_json::json!({
            "title":"original.md", "body":"Local unsaved draft",
            "file":{"path":original,"digest":vec![0u8;32]}
        }))
        .unwrap();
        let mut book = Book {
            items: vec![note.clone()],
            ..Default::default()
        };
        let closed = book.remove(0).unwrap();
        book.closed.push(closed);
        assert!(book.items.is_empty());
        book.save(&store).unwrap();
        let loaded = Book::read(&store).unwrap();
        assert!(loaded.items.is_empty());
        assert_eq!(loaded.closed[0], note);
        assert_eq!(fs::read_to_string(&original).unwrap(), "Original content");
        book.items.push(book.closed.pop().unwrap());
        book.remove(0).unwrap();
        book.save(&store).unwrap();
        assert!(Book::read(&store).unwrap().items.is_empty());
        assert!(book.closed.is_empty());
        assert_eq!(fs::read_to_string(&original).unwrap(), "Original content");
    }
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
