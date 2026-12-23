use crate::ui::palette::Palette;
use gpui::{FontStyle, FontWeight, StrikethroughStyle, TextRun, UnderlineStyle, px, rgb};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

// Parser offsets address the original source, including Markdown punctuation.
// Partition it into non-overlapping runs so shaping and cursor indices agree.
pub(in crate::ui) fn runs(text: &str, base: TextRun, theme: Palette) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    let mut current = base;
    let mut cursor = 0;
    let mut emit = |end: usize, style: &TextRun| {
        if cursor < end {
            out.push(TextRun {
                len: end - cursor,
                ..style.clone()
            });
            cursor = end;
        }
    };
    let tint = |dark, light| rgb(if theme.light() { light } else { dark }).into();
    let mut in_code = false;
    for (event, span) in Parser::new_ext(
        text,
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    )
    .into_offset_iter()
    {
        match event {
            Event::Start(tag) => {
                emit(span.start, &current);
                stack.push(current.clone());
                match tag {
                    Tag::Heading { .. } => {
                        current.color = tint(0xb2a6ff, 0x593495);
                        current.font.weight = FontWeight::BOLD;
                    }
                    Tag::Strong => {
                        current.font.weight = FontWeight::BOLD;
                        current.color = tint(0xffcd89, 0x934613);
                    }
                    Tag::Emphasis => {
                        current.font.style = FontStyle::Italic;
                        current.color = tint(0xf0abe2, 0x8a286c);
                    }
                    Tag::Strikethrough => {
                        current.strikethrough = Some(StrikethroughStyle {
                            thickness: px(1.),
                            ..Default::default()
                        })
                    }
                    Tag::Link { .. } | Tag::Image { .. } => {
                        current.color = tint(0x8bcaff, 0x125695);
                        current.underline = Some(UnderlineStyle {
                            thickness: px(1.),
                            ..Default::default()
                        });
                    }
                    Tag::BlockQuote(_) => current.color = tint(0x93cbec, 0x235979),
                    Tag::CodeBlock(_) => {
                        in_code = true;
                        current.color = tint(0x8fe2c0, 0x00694b);
                    }
                    Tag::Item => {
                        let marker = text[span.clone()].split_whitespace().next().unwrap_or("");
                        emit(
                            span.start + marker.len(),
                            &TextRun {
                                color: tint(0xb2a6ff, 0x593495),
                                ..current.clone()
                            },
                        );
                    }
                    _ => {}
                }
            }
            Event::End(tag) => {
                emit(span.end, &current);
                if matches!(tag, pulldown_cmark::TagEnd::CodeBlock) {
                    in_code = false;
                }
                current = stack.pop().unwrap();
            }
            Event::TaskListMarker(_) | Event::Code(_) | Event::Rule => {
                emit(span.start, &current);
                emit(
                    span.end,
                    &TextRun {
                        color: tint(0x7ee3c2, 0x00694b),
                        ..current.clone()
                    },
                );
            }
            Event::Text(_) if in_code => {
                for (token, kind) in code_tokens(&text[span.clone()]) {
                    emit(span.start + token.start, &current);
                    emit(
                        span.start + token.end,
                        &TextRun {
                            color: rgb(kind.color(theme)).into(),
                            ..current.clone()
                        },
                    );
                }
            }
            _ => {}
        }
    }
    emit(text.len(), &current);
    out
}

// Lightweight lexical accents for common code fragments. No grammar data
// or runtime is loaded when the user opens a note.
#[derive(Clone, Copy)]
pub(in crate::ui) enum Token {
    Keyword,
    Literal,
    Number,
    Comment,
}
impl Token {
    pub(in crate::ui) fn color(self, theme: Palette) -> u32 {
        let (dark, light) = match self {
            Self::Keyword => (0xc2a3ff, 0x6536ad),
            Self::Literal => (0x8fe2c0, 0x00684b),
            Self::Number => (0xffbe86, 0x994717),
            Self::Comment => (0x9ca7be, 0x616678),
        };
        if theme.light() { light } else { dark }
    }
}
pub(in crate::ui) fn code_tokens(text: &str) -> Vec<(Range<usize>, Token)> {
    use Token::*;
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let kind = match ch {
            '"' | '\'' | '`' => {
                while let Some((_, next)) = chars.next() {
                    if next == '\\' {
                        chars.next();
                    } else if next == ch || next == '\n' {
                        break;
                    }
                }
                Literal
            }
            '#' | '/' if ch == '#' || text[start..].starts_with("//") => {
                while chars.next_if(|(_, c)| *c != '\n').is_some() {}
                Comment
            }
            '0'..='9' => {
                while chars
                    .next_if(|(_, c)| c.is_ascii_digit() || *c == '.' || *c == '_')
                    .is_some()
                {}
                Number
            }
            c if c.is_alphabetic() || c == '_' => {
                while chars
                    .next_if(|(_, c)| c.is_alphanumeric() || *c == '_')
                    .is_some()
                {}
                let end = chars.peek().map_or(text.len(), |p| p.0);
                match &text[start..end] {
                    "let" | "var" | "const" | "mut" | "fn" | "def" | "function" | "if" | "else"
                    | "return" | "for" | "while" | "in" | "match" | "import" | "from" | "use"
                    | "pub" | "class" | "struct" | "enum" | "impl" | "async" | "await"
                    | "export" | "new" | "try" | "catch" | "break" | "continue" => Keyword,
                    "true" | "false" | "null" | "True" | "False" | "None" => Number,
                    _ => continue,
                }
            }
            _ => continue,
        };
        tokens.push((start..chars.peek().map_or(text.len(), |p| p.0), kind));
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::{Palette, TextRun, runs};
    #[test]
    fn highlighting_preserves_source_offsets_and_nested_styles() {
        let text = "# Résumé\n\n- [x] **Hello _世界_**\n\n~~~rs\nlet label = \"🎵\"; // 42\n~~~\n";
        let theme = Palette::default();
        let base = TextRun {
            len: text.len(),
            font: gpui::font("Segoe UI"),
            color: gpui::rgb(theme.ink()).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let spans = runs(text, base, theme);
        let mut pos = 0;
        for run in &spans {
            let chunk = &text[pos..pos + run.len];
            assert!(!chunk.is_empty());
            if chunk.contains("世界") {
                assert_eq!(run.font.style, gpui::FontStyle::Italic);
                assert_eq!(run.font.weight, gpui::FontWeight::BOLD);
            }
            pos += run.len;
        }
        assert_eq!(pos, text.len());
        assert!(spans.len() > 6);
    }
}
