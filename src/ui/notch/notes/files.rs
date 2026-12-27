use super::{Notch, Note, Styles, export};
use gpui::{prelude::*, *};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

// A note is rendered as a single editable document. Bound the read before
// parsing or laying out a file picked from the unrestricted Windows dialog.
const LIMIT: u64 = 2 * 1024 * 1024;
const BOM: &str = "\u{feff}";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Source {
    pub path: PathBuf,
    digest: [u8; 32],
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    let f = fs::File::open(path)?;
    if !f.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut data = Vec::new();
    f.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(data)
}
fn markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("md") || s.eq_ignore_ascii_case("markdown"))
}

fn open(path: PathBuf, store: &Path) -> io::Result<Note> {
    if path == store
        || fs::canonicalize(store)
            .ok()
            .is_some_and(|p| fs::canonicalize(&path).ok() == Some(p))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let data = read(&path)?;
    let raw = std::str::from_utf8(&data).map_err(|_| io::ErrorKind::InvalidData)?;
    if raw
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let body = raw
        .strip_prefix(BOM)
        .unwrap_or(raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut styles = Styles::default();
    styles.rich = !markdown(&path);
    let title = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(Note {
        title,
        body,
        styles,
        file: Some(Source {
            path,
            digest: Sha256::digest(&data).into(),
        }),
    })
}

impl Source {
    fn save(&self, body: &str, styles: &Styles) -> io::Result<Self> {
        let current = read(&self.path)?;
        if self.digest != <[u8; 32]>::from(Sha256::digest(&current)) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let original = std::str::from_utf8(&current).map_err(|_| io::ErrorKind::InvalidData)?;
        let mut text = if markdown(&self.path) {
            styles.markdown_text(body)
        } else {
            styles.plain_text(body)
        };
        // Avoid rewriting an unchanged file, even if line endings are mixed.
        let plain = original.strip_prefix(BOM).unwrap_or(original);
        if plain.replace("\r\n", "\n").replace('\r', "\n") == text {
            return Ok(self.clone());
        }
        if original.starts_with(BOM) {
            text.insert(0, '\u{feff}');
        }
        if original.contains("\r\n") {
            text = text.replace('\n', "\r\n");
        } else if original.contains('\r') && !original.contains('\n') {
            text = text.replace('\n', "\r");
        }
        if text.len() as u64 > LIMIT {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        if text.as_bytes() != current {
            export::write(&self.path, &text, false)?;
        }
        Ok(Self {
            path: self.path.clone(),
            digest: Sha256::digest(text.as_bytes()).into(),
        })
    }
}

impl Notch {
    pub(super) fn open_note_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notes.exporting {
            return;
        }
        let Some(store) = self.notes.path.clone() else {
            return;
        };
        let host = window.window_handle();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open in Notes".into()),
        });
        self.notes.exporting = true;
        self.notes.choosing_format = false;
        self.notes.export_status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        Some(
                            cx.background_executor()
                                .spawn(async move { open(path, &store) })
                                .await,
                        )
                    } else {
                        None
                    }
                }
                Ok(Ok(None)) => None,
                _ => Some(Err(io::ErrorKind::Other.into())),
            };
            let _ = this.update(cx, |n, cx| {
                let notes = &mut n.notes;
                notes.exporting = false;
                cx.notify();
                let Some(result) = result else {
                    return;
                };
                let note = match result {
                    Ok(note) => note,
                    Err(err) => {
                        let message = match err.kind() {
                            io::ErrorKind::FileTooLarge => "Open a text file up to 2 MB.",
                            io::ErrorKind::InvalidData => {
                                "Choose a UTF-8 text file, such as .md or .txt."
                            }
                            _ => "Could not open this file. Check its location and permissions.",
                        };
                        notes.export_status = Some((false, message.into()));
                        return;
                    }
                };
                notes.preview = None;
                let previous = notes.book.items.iter().position(|item| {
                    item.file
                        .as_ref()
                        .is_some_and(|f| Some(&f.path) == note.file.as_ref().map(|f| &f.path))
                });
                // Opening an unchanged closed file restores its local draft,
                // rather than replacing unsaved edits with the disk contents.
                let note = if previous.is_none() {
                    notes
                        .book
                        .closed
                        .iter()
                        .rposition(|item| item.file == note.file)
                        .map(|i| notes.book.closed.remove(i))
                        .unwrap_or(note)
                } else {
                    note
                };
                if let Some(i) = previous
                    && notes.book.items[i].file == note.file
                {
                    if notes.book.selected != i {
                        notes.remember(cx);
                        notes.book.selected = i;
                        notes.load_fields(cx);
                    }
                } else {
                    // Reopening an externally changed file leaves the old draft local.
                    if let Some(i) = previous {
                        notes.book.items[i].file = None;
                    }
                    notes.insert_note(note, cx);
                }
                notes.reveal.start();
                notes.changed(cx);
                let body = notes.body.clone();
                App::defer(cx, move |cx| {
                    let _ = host.update(cx, |_, window, cx| {
                        body.update(cx, |field, cx| field.focus_field(window, cx))
                    });
                });
            });
        })
        .detach();
    }

    pub(super) fn save_original(&mut self, cx: &mut Context<Self>) {
        let notes = &mut self.notes;
        if notes.exporting {
            return;
        }
        let Some(note) = notes.book.items.get(notes.book.selected) else {
            return;
        };
        let Some(file) = note.file.clone() else {
            notes.choosing_format = true;
            notes.confirm = false;
            cx.notify();
            return;
        };
        let input = notes.body.read(cx);
        let body = input.value().to_owned();
        let styles = input.styles().clone();
        notes.exporting = true;
        notes.choosing_format = false;
        notes.export_status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let source = file.clone();
            let result = cx
                .background_executor()
                .spawn(async move { source.save(&body, &styles) })
                .await;
            let _ = this.update(cx, |n, cx| {
                let notes = &mut n.notes;
                notes.exporting = false;
                cx.notify();
                let Some(i) = notes
                    .book
                    .items
                    .iter()
                    .position(|item| item.file.as_ref() == Some(&file))
                else {
                    return;
                };
                let status = match result {
                    Ok(saved) => {
                        notes.book.items[i].file = Some(saved);
                        notes.changed(cx);
                        (
                            true,
                            format!(
                                "Saved {}",
                                file.path.file_name().unwrap_or_default().to_string_lossy()
                            ),
                        )
                    }
                    Err(err) => {
                        let message = match err.kind() {
                            io::ErrorKind::AlreadyExists => {
                                "File changed elsewhere. Use Save as or reopen it."
                            }
                            io::ErrorKind::NotFound => "File moved or deleted. Use Save as.",
                            io::ErrorKind::FileTooLarge => "File exceeds 2 MB. Use Save as.",
                            _ => "Could not save the original. Use Save as.",
                        };
                        (false, message.to_owned())
                    }
                };
                if notes.book.selected == i {
                    notes.export_status = Some(status);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Note, fs, io, open};
    #[test]
    fn original_round_trip_and_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Café.MD");
        let store = dir.path().join("notes.json");
        fs::write(&path, "\u{feff}# Hi\r\n\t**test**").unwrap();
        let note = open(path.clone(), &store).unwrap();
        assert!(!note.styles.rich);
        assert_eq!(note.body, "# Hi\n\t**test**");
        let saved: Note = serde_json::from_str(&serde_json::to_string(&note).unwrap()).unwrap();
        let link = saved
            .file
            .unwrap()
            .save("# Hi\n\t**new**", &note.styles)
            .unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "\u{feff}# Hi\r\n\t**new**"
        );
        fs::write(&path, "external edit").unwrap();
        assert_eq!(
            link.save("draft", &note.styles).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "external edit");
        fs::remove_file(&path).unwrap();
        assert!(link.save("draft", &note.styles).is_err());
        assert!(!path.exists());
    }
    #[test]
    fn plain_files_preserve_literals_and_reject_binary() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("notes.json");
        for ext in ["txt", "log"] {
            let path = dir.path().join(format!("draft.{ext}"));
            fs::write(&path, "**literal**").unwrap();
            let note = open(path.clone(), &store).unwrap();
            assert!(note.styles.rich);
            note.file
                .unwrap()
                .save("**literal** ✓", &note.styles)
                .unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "**literal** ✓");
            fs::write(&path, b"a\0b").unwrap();
            assert!(open(path, &store).is_err());
        }
    }
}
