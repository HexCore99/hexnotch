pub(super) mod syntax;
// Markdown source edits use UTF-8 byte offsets, just like the GPUI editor.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Bold,
    Italic,
    Strike,
    Heading,
    Bullets,
    Numbered,
    Checklist,
    Quote,
    Code,
    Link,
    Indent,
    Outdent,
}

pub(super) struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

impl Format {
    pub fn edit(self, source: &str, sel: Range<usize>) -> Edit {
        use Format::*;
        let selected = &source[sel.clone()];
        let (mark, hint) = match self {
            Bold => ("**", "bold text"),
            Italic => ("_", "italic text"),
            Strike => ("~~", "strikethrough"),
            Code if selected.contains('\n') => ("```\n", ""),
            Code => ("`", "code"),
            Link => {
                let label = if selected.is_empty() {
                    "link text"
                } else {
                    selected
                };
                let url = "https://";
                let start = sel.start + label.len() + 3;
                return Edit {
                    range: sel,
                    text: format!("[{label}]({url})"),
                    selection: start..start + url.len(),
                };
            }
            Indent if sel.is_empty() => {
                let end = sel.start + 4;
                return Edit {
                    range: sel,
                    text: "    ".into(),
                    selection: end..end,
                };
            }
            _ => return self.lines(source, sel),
        };
        let close = if mark.ends_with('\n') { "\n```" } else { mark };
        let (mut start, mut end) = (sel.start, sel.end);
        if !selected.is_empty() && self != Code {
            start += selected.len() - selected.trim_start().len();
            end = sel.start + selected.trim_end().len();
            if start >= end {
                start = sel.start;
                end = sel.end;
            }
        }
        let text = &source[start..end];
        let (range, inner, open, close) =
            if source[..start].ends_with(mark) && source[end..].starts_with(close) {
                (start - mark.len()..end + close.len(), text, "", "")
            } else if text.len() >= mark.len() + close.len()
                && text.starts_with(mark)
                && text.ends_with(close)
            {
                (
                    start..end,
                    &text[mark.len()..text.len() - close.len()],
                    "",
                    "",
                )
            } else {
                (
                    start..end,
                    if text.is_empty() { hint } else { text },
                    mark,
                    close,
                )
            };
        let cursor = range.start + open.len();
        Edit {
            range,
            text: format!("{open}{inner}{close}"),
            selection: cursor..cursor + inner.len(),
        }
    }

    fn lines(self, source: &str, sel: Range<usize>) -> Edit {
        use Format::*;
        let start = source[..sel.start].rfind('\n').map_or(0, |i| i + 1);
        // A selection ending at column zero excludes the following line.
        let last = if source[sel.clone()].ends_with('\n') {
            sel.end - 1
        } else {
            sel.end
        };
        let end = source[last..].find('\n').map_or(source.len(), |i| last + i);
        let lines = &source[start..end];
        let remove = lines
            .split('\n')
            .all(|line| self.prefix_len(line.trim_start_matches(' ')) > 0);
        let mut text = String::new();
        let mut caret = sel.start;
        for (i, line) in lines.split('\n').enumerate() {
            if i > 0 {
                text.push('\n');
            }
            let content = line.trim_start_matches(' ');
            let spaces = line.len() - content.len();
            let mut skip = 0;
            let mut prefix = String::new();
            match self {
                Indent => prefix.push_str("    "),
                Outdent => skip = spaces.min(4),
                _ => {
                    text.push_str(&line[..spaces]);
                    skip = spaces;
                    if remove {
                        skip += self.prefix_len(content);
                    } else {
                        match self {
                            Heading => prefix.push_str("## "),
                            Bullets => prefix.push_str("- "),
                            Numbered => prefix = format!("{}. ", i + 1),
                            Checklist => prefix.push_str("- [ ] "),
                            Quote => prefix.push_str("> "),
                            _ => unreachable!(),
                        }
                        if matches!(self, Bullets | Numbered | Checklist | Heading) {
                            skip += [Checklist, Bullets, Numbered, Heading]
                                .into_iter()
                                .map(|f| f.prefix_len(content))
                                .max()
                                .unwrap_or(0);
                        }
                    }
                }
            }
            text.push_str(&prefix);
            if i == 0 {
                caret = start + text.len() + (sel.start - start).saturating_sub(skip);
            }
            text.push_str(&line[skip..]);
        }
        let selection = if sel.is_empty() {
            caret..caret
        } else {
            start..start + text.len()
        };
        Edit {
            range: start..end,
            text,
            selection,
        }
    }

    fn prefix_len(self, line: &str) -> usize {
        match self {
            Self::Heading => {
                let n = line.bytes().take_while(|&b| b == b'#').count();
                if (1..=6).contains(&n) && line[n..].starts_with(' ') {
                    n + 1
                } else {
                    0
                }
            }
            Self::Bullets if line.starts_with("- ") && Self::Checklist.prefix_len(line) == 0 => 2,
            Self::Checklist
                if ["- [ ] ", "- [x] ", "- [X] "]
                    .iter()
                    .any(|p| line.starts_with(p)) =>
            {
                6
            }
            Self::Numbered => {
                let n = line.bytes().take_while(u8::is_ascii_digit).count();
                if n > 0 && line[n..].starts_with(". ") {
                    n + 2
                } else {
                    0
                }
            }
            Self::Quote if line.starts_with("> ") => 2,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Format::*;
    #[test]
    fn inline_toggle_preserves_unicode_selection() {
        let s = "Hi 世界 ";
        let e = Bold.edit(s, 3..s.len());
        let mut s = s.to_owned();
        s.replace_range(e.range, &e.text);
        assert_eq!(s, "Hi **世界** ");
        let off = Bold.edit(&s, e.selection);
        assert_eq!(off.text, "世界");
        assert_eq!(off.selection, 3..9);
        let hint = Italic.edit("", 0..0);
        assert_eq!(&hint.text[hint.selection], "italic text");
    }
    #[test]
    fn code_and_links_preserve_content() {
        let code = "    fn main() {\n        run();\n    }";
        let e = Code.edit(code, 0..code.len());
        assert_eq!(&e.text[e.selection.clone()], code);
        let unwrapped = Code.edit(&e.text, e.selection);
        assert_eq!(unwrapped.text, code);
        let link = Link.edit("café", 0..5);
        assert_eq!(&link.text[link.selection], "https://");
        let heading = Heading.edit("Title", 0..0);
        assert_eq!(heading.text, "## Title");
        assert_eq!(Heading.edit(&heading.text, heading.selection).text, "Title");
    }

    #[test]
    fn multiline_edits_and_indentation() {
        let src = "a\nβ\nc";
        let e = Indent.edit(src, 0..5);
        assert_eq!(e.text, "    a\n    β");
        assert_eq!(Outdent.edit(&e.text, e.selection).text, "a\nβ");
        let numbered = Numbered.edit(src, 0..5);
        assert_eq!(numbered.text, "1. a\n2. β");
        assert_eq!(
            Checklist.edit(&numbered.text, numbered.selection).text,
            "- [ ] a\n- [ ] β"
        );
        assert_eq!(Outdent.edit("  β", 4..4).selection, 2..2);
        assert_eq!(Indent.edit("β", 2..2).selection, 6..6);
    }
}
