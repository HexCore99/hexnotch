//! Render Markdown locally. HTML remains inert and images use their alt text.
use crate::ui::palette::Palette;
use gpui::{prelude::*, *};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Copy, Default)]
struct Inline {
    strong: usize,
    emphasis: usize,
    strike: usize,
    link: bool,
    code: bool,
}

#[derive(Default)]
pub(super) struct Block {
    text: String,
    spans: Vec<(Range<usize>, Inline)>,
    tokens: Vec<(Range<usize>, crate::ui::note_format::syntax::Token)>,
    heading: u8,
    indent: usize,
    quoted: bool,
    code: bool,
    rule: bool,
    task: Option<bool>,
}

impl Block {
    fn push(&mut self, text: &str, style: Inline) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.spans.push((start..self.text.len(), style));
    }

    fn finish(&mut self, out: &mut Vec<Self>) {
        if !self.text.is_empty() || self.rule {
            if self.code {
                self.tokens = crate::ui::note_format::syntax::code_tokens(&self.text);
            }
            out.push(std::mem::take(self));
        }
    }

    pub(super) fn render(&self, theme: Palette) -> Div {
        if self.rule {
            return div().h(px(1.)).my(px(8.)).bg(rgb(theme.border));
        }
        let size = match self.heading {
            1 => 21.,
            2 => 18.,
            3.. => 15.,
            _ => 13.,
        };
        let text = if self.code {
            StyledText::new(self.text.clone()).with_highlights(self.tokens.iter().map(
                |(range, token)| {
                    (
                        range.clone(),
                        HighlightStyle {
                            color: Some(rgb(token.color(theme)).into()),
                            ..Default::default()
                        },
                    )
                },
            ))
        } else {
            StyledText::new(self.text.clone()).with_highlights(self.spans.iter().map(
                |(range, style)| {
                    let highlight = HighlightStyle {
                        font_weight: (style.strong > 0 || self.heading > 0)
                            .then_some(FontWeight::BOLD),
                        font_style: (style.emphasis > 0).then_some(FontStyle::Italic),
                        color: style.link.then(|| rgb(theme.accent()).into()),
                        background_color: style.code.then(|| rgb(theme.control).into()),
                        underline: style.link.then(|| UnderlineStyle {
                            thickness: px(1.),
                            ..Default::default()
                        }),
                        strikethrough: (style.strike > 0).then(|| StrikethroughStyle {
                            thickness: px(1.),
                            ..Default::default()
                        }),
                        ..Default::default()
                    };
                    (range.clone(), highlight)
                },
            ))
        };
        div()
            .mb(px(if self.indent > 0 { 3. } else { 8. }))
            .ml(px(self.indent.saturating_sub(1).min(6) as f32 * 13.))
            .text_size(px(size))
            .line_height(px(size + 6.))
            .whitespace_normal()
            .when(self.quoted, |d| {
                d.border_l_2()
                    .border_color(rgb(theme.accent()))
                    .pl(px(9.))
                    .text_color(rgb(theme.muted()))
            })
            .when(self.code, |d| {
                d.font_family("Consolas")
                    .rounded(px(7.))
                    .p(px(8.))
                    .bg(rgb(theme.control))
            })
            .relative()
            .child(text)
            .when_some(self.task, |d, checked| {
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            crate::ui::settings::text_input::paint_note_box(
                                window, bounds, checked, theme,
                            );
                        },
                    )
                    .absolute()
                    .left(px(0.))
                    .top(px(3.))
                    .size(px(13.)),
                )
            })
    }
}

pub(super) fn parse(source: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut block = Block::default();
    let mut style = Inline::default();
    let mut lists: Vec<Option<u64>> = vec![];
    let mut quote = 0usize;
    let mut marker = None;
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(source, options) {
        match event {
            Event::Start(Tag::List(first)) => {
                block.finish(&mut out);
                lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                block.finish(&mut out);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                block.finish(&mut out);
                marker = Some(if let Some(Some(n)) = lists.last_mut() {
                    let prefix = format!("{n}.  ");
                    *n += 1;
                    prefix
                } else {
                    "•  ".to_owned()
                });
            }
            Event::TaskListMarker(checked) => {
                block.task = Some(checked);
                marker = Some("\u{2003}  ".to_owned())
            }
            Event::Start(Tag::BlockQuote(_)) => {
                block.finish(&mut out);
                quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                block.finish(&mut out);
                quote -= 1;
            }
            Event::Start(Tag::Heading { level, .. }) => {
                block.finish(&mut out);
                block.heading = level as u8;
            }
            Event::Start(Tag::CodeBlock(_)) => {
                block.finish(&mut out);
                block.code = true;
            }
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::Item,
            ) => {
                block.finish(&mut out);
                marker = None;
            }
            Event::Start(Tag::Strong) => style.strong += 1,
            Event::End(TagEnd::Strong) => style.strong -= 1,
            Event::Start(Tag::Emphasis) => style.emphasis += 1,
            Event::End(TagEnd::Emphasis) => style.emphasis -= 1,
            Event::Start(Tag::Strikethrough) => style.strike += 1,
            Event::End(TagEnd::Strikethrough) => style.strike -= 1,
            Event::Start(Tag::Link { .. }) => style.link = true,
            Event::End(TagEnd::Link) => style.link = false,
            Event::Rule => {
                block.finish(&mut out);
                block.rule = true;
                block.finish(&mut out);
            }
            Event::SoftBreak | Event::HardBreak => block.push("\n", style),
            Event::Text(_) | Event::Code(_) | Event::Html(_) | Event::InlineHtml(_) => {
                block.indent = lists.len();
                block.quoted = quote > 0;
                if let Some(prefix) = marker.take() {
                    block.push(&prefix, Inline::default());
                }
                match event {
                    Event::Code(s) => block.push(
                        &s,
                        Inline {
                            code: true,
                            ..style
                        },
                    ),
                    Event::Text(s) | Event::Html(s) | Event::InlineHtml(s) => block.push(&s, style),
                    _ => unreachable!(),
                }
            }
            _ => {}
        }
    }
    block.finish(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::parse;
    #[test]
    fn markdown_blocks_and_nested_styles() {
        let b = parse(
            "# Plan\n\n- [x] **Ship**\n- _Review_\n\n> Hello `世界`\n\n```rs\nlet x = 1;\n```",
        );
        assert_eq!(b[0].heading, 1);
        assert_eq!(b[1].text.trim_start(), "Ship");
        assert_eq!(b[1].task, Some(true));
        assert_eq!(b[1].spans.last().unwrap().1.strong, 1);
        assert_eq!(b[2].spans.last().unwrap().1.emphasis, 1);
        assert!(b[3].quoted && b[3].spans.last().unwrap().1.code);
        assert!(b[4].code && b[4].text.contains("let x"));
    }
}
