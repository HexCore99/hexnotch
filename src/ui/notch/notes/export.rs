use super::Styles;
use std::{
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Format {
    Markdown,
    Text,
}
impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Markdown => ".md",
            Self::Text => ".txt",
        }
    }
    fn for_path(self, path: &Path) -> Self {
        match path.extension().and_then(|s| s.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("txt") => Self::Text,
            Some(ext) if ext.eq_ignore_ascii_case("md") => Self::Markdown,
            _ => self,
        }
    }
}

pub(super) fn filename(title: &str, format: Format) -> String {
    let name: String = title
        .trim()
        .chars()
        .take(80)
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim_end_matches(['.', ' ']);
    let ext = format.extension();
    let lower = name.to_ascii_lowercase();
    let name = if !lower.ends_with(ext) && (lower.ends_with(".md") || lower.ends_with(".txt")) {
        name.rsplit_once('.')
            .unwrap()
            .0
            .trim_end_matches(['.', ' '])
    } else {
        name
    };
    let name = if name.is_empty() { "Untitled" } else { name };
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
        });
    format!(
        "{}{}{}",
        if reserved { "_" } else { "" },
        name,
        if name.to_ascii_lowercase().ends_with(ext) {
            ""
        } else {
            ext
        }
    )
}

pub(super) fn save_copy(
    mut path: std::path::PathBuf,
    format: Format,
    source: &str,
    styles: &Styles,
) -> io::Result<std::path::PathBuf> {
    let format = format.for_path(&path);
    let inferred = path.extension().is_none_or(|ext| ext.is_empty());
    if inferred {
        path.set_extension(&format.extension()[1..]);
    }
    let text = match format {
        Format::Markdown => styles.markdown_text(source),
        Format::Text => styles.plain_text(source),
    };
    write(&path, &text, inferred)?;
    Ok(path)
}

pub(super) fn write(path: &Path, text: &str, inferred: bool) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing output directory"))?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    // The native picker only confirms overwrites for the exact path it returns.
    if inferred {
        file.persist_noclobber(path)?;
    } else {
        file.persist(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn suggested_names_stay_in_the_selected_directory() {
        for (title, expected) in [
            ("", "Untitled.md"),
            (" .. ", "Untitled.md"),
            ("My note", "My note.md"),
            ("notes.MD", "notes.MD"),
            ("CON", "_CON.md"),
            ("LPT1.md", "_LPT1.md"),
            ("../folder\\note: draft?", ".._folder_note_ draft_.md"),
            ("Café 🚀", "Café 🚀.md"),
        ] {
            assert_eq!(filename(title, Format::Markdown), expected);
        }
    }

    #[test]
    fn text_names_and_explicit_extensions() {
        assert_eq!(filename("draft.md", Format::Text), "draft.txt");
        assert_eq!(filename("draft.TXT", Format::Markdown), "draft.md");
        assert_eq!(filename("NUL", Format::Text), "_NUL.txt");
        assert_eq!(filename("", Format::Text), "Untitled.txt");
        assert_eq!(
            Format::Markdown.for_path(Path::new("draft.TXT")),
            Format::Text
        );
        assert_eq!(
            Format::Text.for_path(Path::new("draft.md")),
            Format::Markdown
        );
    }
    #[test]
    fn plain_copy_preserves_unicode_and_inferred_names_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let name = dir.path().join("draft");
        let source = "# Café\n\n**Hello** 🚀\n- [x] Test";
        let path = save_copy(name.clone(), Format::Text, source, &Styles::default()).unwrap();
        assert_eq!(path, dir.path().join("draft.txt"));
        assert!(save_copy(name, Format::Text, "different", &Styles::default()).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "Café\n\nHello 🚀\n☑ Test"
        );
        let md = save_copy(
            path.with_extension("md"),
            Format::Text,
            source,
            &Styles::default(),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(md).unwrap(), source);
    }
    #[test]
    fn saves_utf8_copy_and_replaces_only_the_chosen_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Café.md");
        let original = directory.path().join("notes.json");
        fs::write(&original, "local note storage").unwrap();
        fs::write(&path, "previous export").unwrap();
        let text = "# Notes\n\n**Café** 🚀\n- [ ] Task\n";
        write(&path, text, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert_eq!(fs::read_to_string(&original).unwrap(), "local note storage");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
        assert!(write(&directory.path().join("missing/note.md"), text, false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
}
