use gpui::{prelude::*, *};

use super::{MUTED_TEXT, action, motion::PressFeedback, section_title};
use crate::update::changelog::{self, HISTORY_URL, ReleaseNotes};

struct Entry {
    release: ReleaseNotes,
    blocks: Vec<NoteBlock>,
}

#[derive(Debug, PartialEq, Eq)]
enum NoteBlock {
    Heading(String),
    Bullet(String),
    Text(String),
    Code(String),
    Comparison(String),
}

/// Small native text presentation for release headings, lists and paragraphs.
/// Unsupported Markdown remains readable text; nothing is evaluated or embedded.
fn note_blocks(body: &str) -> Vec<NoteBlock> {
    let mut blocks = Vec::new();
    let mut paragraph = String::new();
    let mut code = None::<String>;
    let flush = |paragraph: &mut String, blocks: &mut Vec<NoteBlock>| {
        if !paragraph.is_empty() {
            blocks.push(NoteBlock::Text(std::mem::take(paragraph)));
        }
    };
    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            flush(&mut paragraph, &mut blocks);
            if let Some(text) = code.take() {
                blocks.push(NoteBlock::Code(text));
            } else {
                code = Some(String::new());
            }
            continue;
        }
        if let Some(code) = &mut code {
            if !code.is_empty() {
                code.push('\n');
            }
            code.push_str(raw_line);
            continue;
        }
        if line.is_empty() {
            flush(&mut paragraph, &mut blocks);
            continue;
        }
        let plain = inline_text(line);
        if let Some(url) = plain.strip_prefix("Full Changelog: ").filter(|url| {
            url.starts_with("https://github.com/HexCore99/hexnotch/compare/")
                && !url.chars().any(char::is_whitespace)
        }) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(NoteBlock::Comparison(url.to_owned()));
            continue;
        }
        let heading = line.trim_start_matches('#');
        let bullet = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("+ "));
        if heading.len() != line.len() && heading.starts_with(' ') {
            flush(&mut paragraph, &mut blocks);
            blocks.push(NoteBlock::Heading(inline_text(heading.trim())));
        } else if let Some(bullet) = bullet {
            flush(&mut paragraph, &mut blocks);
            blocks.push(NoteBlock::Bullet(inline_text(bullet)));
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(&inline_text(line));
        }
    }
    flush(&mut paragraph, &mut blocks);
    if let Some(code) = code {
        blocks.push(NoteBlock::Code(code));
    }
    blocks
}

fn inline_text(text: &str) -> String {
    text.replace("**", "").replace("__", "").replace('`', "")
}

pub(super) struct ChangeLog {
    entries: Vec<Entry>,
    expanded: Option<u64>,
    next_page: Option<u32>,
    requested: bool,
    loading: bool,
    error: Option<String>,
    failed_page: u32,
}

impl ChangeLog {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            expanded: None,
            next_page: Some(1),
            requested: false,
            loading: false,
            error: None,
            failed_page: 1,
        }
    }

    fn load(&mut self, page: u32, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.requested = true;
        self.loading = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { changelog::fetch(page) })
                .await;
            let _ = this.update(cx, |log, cx| {
                log.loading = false;
                match result {
                    Ok(result) => {
                        log.apply_page(page, result);
                    }
                    Err(error) => {
                        log.error = Some(error);
                        log.failed_page = page;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_page(&mut self, page: u32, result: changelog::Page) {
        if page == 1 {
            self.entries.clear();
        }
        for release in result.releases {
            if self
                .entries
                .iter()
                .any(|entry| entry.release.id == release.id)
            {
                continue;
            }
            let blocks = note_blocks(release.body.as_deref().unwrap_or_default());
            self.entries.push(Entry { release, blocks });
        }
        if page == 1
            && !self
                .entries
                .iter()
                .any(|entry| Some(entry.release.id) == self.expanded)
        {
            self.expanded = self.entries.first().map(|entry| entry.release.id);
        }
        self.next_page = result.has_more.then(|| page.saturating_add(1));
    }

    fn release_card(&self, entry: &Entry, cx: &Context<Self>) -> Div {
        let note = &entry.release;
        let id = note.id;
        let expanded = self.expanded == Some(id);
        let url = note.url();
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .rounded_xl()
            .bg(rgb(super::SURFACE))
            .overflow_hidden()
            .child(
                div()
                    .id(("changelog-release", id))
                    .w_full()
                    .min_h(px(62.))
                    .px(px(12.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x303034)))
                    .child(
                        div()
                            .w(px(12.))
                            .flex_none()
                            .text_color(rgb(MUTED_TEXT))
                            .child(if expanded { "⌄" } else { "›" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(note.tag.clone()),
                                    )
                                    .when(note.installed(), |row| {
                                        row.child(badge("Installed", 0x98f7df))
                                    })
                                    .when(note.prerelease, |row| {
                                        row.child(badge("Pre-release", 0xeac77a))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED_TEXT))
                                    .child(note.date()),
                            ),
                    )
                    .on_press(cx.listener(move |log, _, _, cx| {
                        log.expanded = if expanded { None } else { Some(id) };
                        cx.notify();
                    })),
            )
            .when(expanded, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .p(px(12.))
                        .border_t_1()
                        .border_color(rgb(0x353538))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .when(entry.blocks.is_empty(), |body| {
                            body.child(
                                div()
                                    .text_color(rgb(MUTED_TEXT))
                                    .child("No release notes were published for this version."),
                            )
                        })
                        .children(entry.blocks.iter().map(render_block))
                        .child(
                            div().flex().justify_end().pt(px(2.)).child(
                                action("View release on GitHub", true)
                                    .on_press(move |_, _, cx| cx.open_url(&url)),
                            ),
                        ),
                )
            })
    }
}

fn badge(label: &'static str, color: u32) -> Div {
    div()
        .px(px(6.))
        .py(px(2.))
        .rounded_md()
        .bg(rgb(0x343438))
        .text_size(px(10.))
        .text_color(rgb(color))
        .child(label)
}

fn render_block(block: &NoteBlock) -> Div {
    match block {
        NoteBlock::Heading(text) => div()
            .pt(px(4.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(0xe4e4e8))
            .child(text.clone()),
        NoteBlock::Bullet(text) => div()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(div().flex_none().text_color(rgb(MUTED_TEXT)).child("•"))
            .child(div().flex_1().min_w_0().child(text.clone())),
        NoteBlock::Text(text) => div().min_w_0().child(text.clone()),
        NoteBlock::Comparison(url) => {
            let url = url.clone();
            div().flex().child(
                action("Compare changes on GitHub", true)
                    .on_press(move |_, _, cx| cx.open_url(&url)),
            )
        }
        NoteBlock::Code(text) => div()
            .min_w_0()
            .p(px(8.))
            .rounded_md()
            .bg(rgb(0x202022))
            .font_family("Consolas")
            .text_size(px(11.))
            .child(text.clone()),
    }
}

impl Render for ChangeLog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.requested {
            self.load(1, cx);
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(section_title("Change log"))
                    .child(
                        action("Refresh", !self.loading).on_press_if(
                            !self.loading,
                            cx.listener(|log, _, _, cx| log.load(1, cx)),
                        ),
                    ),
            )
            .children(
                self.entries
                    .iter()
                    .map(|entry| self.release_card(entry, cx)),
            )
            .when(self.loading, |log| {
                log.child(
                    div()
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(rgb(MUTED_TEXT))
                        .child("Loading release notes…"),
                )
            })
            .when(
                !self.loading && self.entries.is_empty() && self.error.is_none(),
                |log| {
                    log.child(
                        div()
                            .py(px(8.))
                            .text_color(rgb(MUTED_TEXT))
                            .child("No published releases yet."),
                    )
                },
            )
            .when_some(self.error.clone(), |log, error| {
                log.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(0xffa59c))
                                .child(error),
                        )
                        .child(div().flex().justify_start().child(
                            action("Try again", !self.loading).on_press_if(
                                !self.loading,
                                cx.listener(|log, _, _, cx| log.load(log.failed_page, cx)),
                            ),
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .pt(px(4.))
                    .child(
                        action("All releases on GitHub", true)
                            .on_press(|_, _, cx| cx.open_url(HISTORY_URL)),
                    )
                    .when(self.error.is_none() && !self.entries.is_empty(), |row| {
                        row.when_some(self.next_page, |row, page| {
                            row.child(action("Load older releases", !self.loading).on_press_if(
                                !self.loading,
                                cx.listener(move |log, _, _, cx| log.load(page, cx)),
                            ))
                        })
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{ChangeLog, NoteBlock, note_blocks};
    use crate::update::changelog::{Page, ReleaseNotes};

    fn note(id: u64) -> ReleaseNotes {
        serde_json::from_value(serde_json::json!({
            "id": id, "tag_name": format!("v1.0.{id}"), "body": "Notes", "published_at": null,
            "prerelease": false, "draft": false,
        }))
        .unwrap()
    }

    #[test]
    fn older_pages_append_without_duplicates_and_refresh_replaces_history() {
        let mut log = ChangeLog::new();
        log.apply_page(
            1,
            Page {
                releases: vec![note(3), note(2)],
                has_more: true,
            },
        );
        assert_eq!(log.expanded, Some(3));
        assert_eq!(log.next_page, Some(2));
        log.expanded = Some(2);
        log.apply_page(
            2,
            Page {
                releases: vec![note(2), note(1)],
                has_more: false,
            },
        );
        assert_eq!(
            log.entries
                .iter()
                .map(|entry| entry.release.id)
                .collect::<Vec<_>>(),
            [3, 2, 1]
        );
        assert_eq!(log.expanded, Some(2));
        assert_eq!(log.next_page, None);
        log.apply_page(
            1,
            Page {
                releases: vec![note(4)],
                has_more: false,
            },
        );
        assert_eq!(log.entries.len(), 1);
        assert_eq!(log.expanded, Some(4));
    }

    #[test]
    fn github_comparison_links_become_actions_and_code_keeps_indentation() {
        assert_eq!(
            note_blocks(
                "**Full Changelog**: https://github.com/HexCore99/hexnotch/compare/v1.5.1...v1.7.0"
            ),
            vec![NoteBlock::Comparison(
                "https://github.com/HexCore99/hexnotch/compare/v1.5.1...v1.7.0".into()
            )]
        );
        assert_eq!(
            note_blocks("```rust\n  let x = 1;\n```"),
            vec![NoteBlock::Code("  let x = 1;".into())]
        );
    }

    #[test]
    fn formats_headings_lists_paragraphs_and_code_without_executing_markup() {
        assert_eq!(
            note_blocks(
                "Intro **text**.\nContinued.\n\n### Fixed\n- Unicode café and `code`\n* Another fix\n\n```rust\nlet x = 1;\n```"
            ),
            vec![
                NoteBlock::Text("Intro text. Continued.".into()),
                NoteBlock::Heading("Fixed".into()),
                NoteBlock::Bullet("Unicode café and code".into()),
                NoteBlock::Bullet("Another fix".into()),
                NoteBlock::Code("let x = 1;".into()),
            ]
        );
        assert!(note_blocks(" \n\r\n").is_empty());
        assert_eq!(
            note_blocks("<script>never executed</script>"),
            vec![NoteBlock::Text("<script>never executed</script>".into())]
        );
    }
}
