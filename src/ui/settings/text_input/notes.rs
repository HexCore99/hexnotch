mod convert;
use super::{TextChanged, TextInput};

use gpui::{Context, FontStyle, FontWeight, StrikethroughStyle, TextRun, px};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(in crate::ui) struct Face {
    pub weight: u16,
    pub italic: bool,
    pub strike: bool,
}
impl Default for Face {
    fn default() -> Self {
        Self {
            weight: 400,
            italic: false,
            strike: false,
        }
    }
}
impl Face {
    pub(super) fn run(self, base: &TextRun, len: usize) -> TextRun {
        let mut run = base.clone();
        run.len = len;
        run.font.weight = FontWeight(self.weight.clamp(100, 900) as f32);
        run.font.style = if self.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        run.strikethrough = self.strike.then(|| StrikethroughStyle {
            thickness: px(1.),
            ..Default::default()
        });
        run
    }
}

// Inline runs use byte offsets. Font size belongs to the paragraph because
// GPUI shapes a wrapped line at a single font size.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(in crate::ui) struct Styles {
    pub rich: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    alternate: Option<Box<convert::Alternate>>,
    faces: BTreeMap<usize, Face>,
    paragraphs: BTreeMap<usize, Paragraph>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Paragraph {
    size: u8,
    heading: bool,
    #[serde(default)]
    level: u8,
}
impl Styles {
    pub(in crate::ui) fn markdown_text(&self, source: &str) -> String {
        self.export_text(source, false)
    }

    pub(in crate::ui) fn plain_text(&self, source: &str) -> String {
        self.export_text(source, true)
    }

    fn export_text(&self, source: &str, plain: bool) -> String {
        let mut text = source.to_owned();
        if self.rich != plain {
            let mut styles = self.clone();
            let (mut anchor, mut cursor) = (0, text.len());
            styles.convert(&mut text, &mut anchor, &mut cursor);
        }
        text
    }

    // The alternate source is only used on a mode switch. Avoid copying it
    // into the canvas on every redraw.
    pub(super) fn for_render(&self) -> Self {
        Self {
            rich: self.rich,
            faces: self.faces.clone(),
            paragraphs: self.paragraphs.clone(),
            alternate: None,
        }
    }
    pub(super) fn heading(&self, line: usize) -> bool {
        self.paragraphs.get(&line).is_some_and(|p| p.heading)
    }
    pub(in crate::ui) fn empty(&self) -> bool {
        !self.rich
            && self.alternate.is_none()
            && self.faces.is_empty()
            && self.paragraphs.is_empty()
    }
    fn face(&self, pos: usize) -> Face {
        self.faces
            .range(..=pos)
            .next_back()
            .map(|(_, f)| *f)
            .unwrap_or_default()
    }
    fn selection_face(&self, range: Range<usize>) -> Face {
        let mut face = self.face(range.start);
        for (_, next) in self.faces.range(range) {
            face.weight = face.weight.min(next.weight);
            face.italic &= next.italic;
            face.strike &= next.strike;
        }
        face
    }
    pub(super) fn size(&self, line: usize) -> u8 {
        self.paragraphs
            .get(&line)
            .map_or(13, |p| p.size)
            .clamp(10, 32)
    }
    fn compact(&mut self) {
        let mut last = Face::default();
        self.faces.retain(|_, face| {
            let keep = *face != last;
            last = *face;
            keep
        });
    }
    fn replace(&mut self, original: &str, range: Range<usize>, text: &str, typing: Option<Face>) {
        self.alternate = None;
        if !self.faces.is_empty() || typing.is_some() {
            let before = typing
                .or_else(|| range.start.checked_sub(1).map(|pos| self.face(pos)))
                .unwrap_or_default();
            let after = self.face(range.end);
            let tail = self.faces.split_off(&range.end);
            self.faces.split_off(&range.start);
            if !text.is_empty() {
                self.faces.insert(range.start, before);
            }
            let end = range.start + text.len();
            self.faces.insert(end, after);
            self.faces
                .extend(tail.into_iter().map(|(i, f)| (end + (i - range.end), f)));
            self.compact();
        }
        if !self.paragraphs.is_empty() {
            let removed = original[range.clone()].matches('\n').count();
            let added = text.matches('\n').count();
            if removed != added {
                let line = original[..range.start].matches('\n').count();
                let rest = self.paragraphs.split_off(&(line + 1));
                for (i, size) in rest {
                    if i > line + removed {
                        self.paragraphs.insert(i - removed + added, size);
                    }
                }
                // A split keeps the original style on the text pushed down.
                if added > 0
                    && range.end < original.len()
                    && !original[range.end..].starts_with('\n')
                {
                    if let Some(&style) = self.paragraphs.get(&line) {
                        self.paragraphs.insert(line + added, style);
                    }
                    if range.start == 0 || original[..range.start].ends_with('\n') {
                        self.paragraphs.remove(&line);
                    }
                }
            }
        }
    }

    pub(super) fn runs(&self, base: &TextRun, start: usize, text: &str) -> Vec<TextRun> {
        let end = start + text.len();
        let mut cursor = start;
        let mut out = Vec::new();
        for next in self.faces.range(start..end).map(|(&i, _)| i).chain([end]) {
            if next > cursor {
                let mut face = self.face(cursor);
                let len = next - cursor;
                // Old notes and pasted selections may already contain struck
                // padding. Exclude that padding without changing the document.
                if face.strike && (next == end || !self.face(next).strike) {
                    let marked = text[cursor - start..next - start].trim_end().len();
                    if marked > 0 {
                        out.push(face.run(base, marked));
                    }
                    if marked < len {
                        face.strike = false;
                        out.push(face.run(base, len - marked));
                    }
                } else {
                    out.push(face.run(base, len));
                }
            }
            cursor = next;
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::ui) enum Tool {
    Bold,
    Italic,
    Strike,
    Heading,
    Smaller,
    Larger,
    Weight,
    Bullets,
    Numbers,
    Check,
}
impl Tool {
    fn change(self, f: &mut Face) {
        match self {
            Self::Bold => f.weight = if f.weight >= 700 { 400 } else { 700 },
            Self::Italic => f.italic = !f.italic,
            Self::Strike => f.strike = !f.strike,
            Self::Weight => {
                f.weight = match f.weight {
                    300 => 400,
                    400 => 500,
                    500 => 600,
                    600 => 700,
                    700 => 800,
                    _ => 300,
                }
            }
            _ => {}
        }
    }
}

struct Snapshot {
    text: String,
    styles: Styles,
    anchor: usize,
    cursor: usize,
    typing: Option<Face>,
}
impl Snapshot {
    fn bytes(&self) -> usize {
        self.text.len()
            + self.styles.alternate.as_ref().map_or(0, |a| a.bytes())
            + 64 * (self.styles.paragraphs.len() + self.styles.faces.len() + 1)
    }
}

#[derive(Default)]
struct Stack(VecDeque<Snapshot>, usize);
impl Stack {
    fn push(&mut self, item: Snapshot) {
        self.1 += item.bytes();
        self.0.push_back(item);
        while self.0.len() > 1 && (self.0.len() > 80 || self.1 > 1024 * 1024) {
            self.1 -= self.0.pop_front().unwrap().bytes();
        }
    }
    fn pop(&mut self) -> Option<Snapshot> {
        let s = self.0.pop_back()?;
        self.1 -= s.bytes();
        Some(s)
    }
}
#[derive(Default)]
pub(in crate::ui) struct History {
    undo: Stack,
    redo: Stack,
}

#[derive(Default)]
pub(super) struct Editor {
    pub styles: Styles,
    pub typing: Option<Face>,
    history: History,
    group: Option<(usize, Instant)>,
}

impl Editor {
    fn change_text(&mut self, original: &str, range: Range<usize>, text: &str) {
        let mut face = self.typing.or_else(|| {
            (!range.is_empty() && !text.is_empty()).then(|| self.styles.face(range.start))
        });
        // A space at the end of crossed-out text starts normal text. Keep
        // internal spaces struck and leave independent emphasis intact.
        if self.styles.rich
            && range.is_empty()
            && text.starts_with(char::is_whitespace)
            && !self.styles.face(range.start).strike
        {
            let mut inherited =
                face.unwrap_or_else(|| self.styles.face(range.start.saturating_sub(1)));
            if inherited.strike {
                inherited.strike = false;
                face = Some(inherited);
                self.typing = self.typing.map(|_| inherited);
            }
        }
        self.styles.replace(original, range, text, face);
    }
    pub(super) fn stop_typing(&mut self) {
        self.typing = None;
        self.group = None;
    }
}
impl TextInput {
    pub(in crate::ui) fn swap_history(&mut self, history: History) -> History {
        let editor = self.editor.as_mut().unwrap();
        editor.group = None;
        std::mem::replace(&mut editor.history, history)
    }
    pub(in crate::ui) fn styles(&self) -> &Styles {
        &self.editor.as_ref().unwrap().styles
    }
    pub(in crate::ui) fn set_styles(&mut self, mut styles: Styles) {
        styles.faces.retain(|i, _| self.value.is_char_boundary(*i));
        styles.paragraphs.retain(|i, _| *i <= self.value.len());
        self.editor.as_mut().unwrap().styles = styles;
    }
    pub(in crate::ui) fn rich(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.styles.rich)
    }
    pub(in crate::ui) fn face(&self) -> Face {
        let editor = self.editor.as_ref().unwrap();
        if self.cursor != self.anchor {
            return editor.styles.selection_face(self.selection());
        }
        editor.typing.unwrap_or_else(|| {
            editor.styles.face(if self.cursor == self.anchor {
                self.cursor.saturating_sub(1)
            } else {
                self.selection().start
            })
        })
    }
    pub(in crate::ui) fn paragraph_size(&self) -> u8 {
        self.styles()
            .size(self.value[..self.selection().start].matches('\n').count())
    }

    pub(in crate::ui) fn heading(&self) -> bool {
        self.styles()
            .heading(self.value[..self.selection().start].matches('\n').count())
    }

    fn snapshot(&self) -> Snapshot {
        let editor = self.editor.as_ref().unwrap();
        Snapshot {
            text: self.value.clone(),
            styles: editor.styles.clone(),
            anchor: self.anchor,
            cursor: self.cursor,
            typing: editor.typing,
        }
    }
    fn checkpoint(&mut self, adjacent: Option<(usize, usize)>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let now = Instant::now();
        let group = editor.group.take();
        editor.group = adjacent.map(|(_, end)| (end, now));
        editor.history.redo = Stack::default();
        if let (Some((pos, time)), Some((start, _))) = (group, adjacent)
            && pos == start
            && now.duration_since(time) < Duration::from_millis(650)
        {
            return;
        }
        let old = self.snapshot();
        self.editor.as_mut().unwrap().history.undo.push(old);
    }
    pub(super) fn record_edit(&mut self, range: Range<usize>, text: &str) {
        if self.editor.is_none() {
            return;
        }
        let typing = range.is_empty()
            && self.anchor == self.cursor
            && self.cursor == range.start
            && text.chars().count() == 1
            && text != "\n";
        self.checkpoint(typing.then_some((range.start, range.start + text.len())));
        let editor = self.editor.as_mut().unwrap();
        editor.change_text(&self.value, range, text);
    }

    pub(super) fn restore(&mut self, redo: bool, cx: &mut Context<Self>) {
        let editor = self.editor.as_mut().unwrap();
        editor.group = None;
        let stack = if redo {
            &mut editor.history.redo
        } else {
            &mut editor.history.undo
        };
        let Some(state) = stack.pop() else {
            return;
        };
        let current = self.snapshot();
        let editor = self.editor.as_mut().unwrap();
        if redo {
            editor.history.undo.push(current);
        } else {
            editor.history.redo.push(current);
        }
        editor.styles = state.styles;
        editor.typing = state.typing;
        self.value = state.text;
        self.anchor = state.anchor;
        self.cursor = state.cursor;
        self.marked = None;
        self.drag_start = None;
        self.wrapped_layout = None;
        self.layout = None;
        self.edited(cx);
    }
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.highlights = None;
        self.reset_caret();
        self.follow_caret = true;
        cx.emit(TextChanged);
        cx.notify();
    }

    pub(in crate::ui) fn switch_mode(&mut self, cx: &mut Context<Self>) {
        self.checkpoint(None);
        let e = self.editor.as_mut().unwrap();
        e.styles
            .convert(&mut self.value, &mut self.anchor, &mut self.cursor);
        self.marked = None;
        self.drag_start = None;
        self.wrapped_layout = None;
        e.typing = None;
        self.edited(cx);
    }

    pub(in crate::ui) fn rich_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        use Tool::*;
        let sel = self.selection();
        let first = self.value[..sel.start].matches('\n').count();
        let last = first
            + self.value[sel.clone()]
                .trim_end_matches('\n')
                .matches('\n')
                .count();
        self.checkpoint(None);
        self.editor.as_mut().unwrap().styles.alternate = None;
        match tool {
            Heading | Smaller | Larger => {
                let styles = &mut self.editor.as_mut().unwrap().styles;
                let heading = !styles.heading(first);
                for i in first..=last {
                    let size = match tool {
                        Heading => {
                            if heading {
                                21
                            } else {
                                13
                            }
                        }
                        Smaller => styles.size(i).saturating_sub(1).max(10),
                        _ => (styles.size(i) + 1).min(32),
                    };
                    let heading = if tool == Heading {
                        heading
                    } else {
                        styles.heading(i)
                    };
                    if size == 13 && !heading {
                        styles.paragraphs.remove(&i);
                    } else {
                        styles.paragraphs.insert(
                            i,
                            Paragraph {
                                size,
                                heading,
                                level: if heading {
                                    styles.paragraphs.get(&i).map_or(1, |p| p.level.max(1))
                                } else {
                                    0
                                },
                            },
                        );
                    }
                }
            }
            Bullets | Numbers | Check => self.list(tool, first, last),
            _ => {
                let mut face = self.face();
                tool.change(&mut face);
                let e = self.editor.as_mut().unwrap();
                if sel.is_empty() {
                    e.typing = Some(face);
                } else {
                    let after = e.styles.face(sel.end);
                    let initial = e.styles.face(sel.start);
                    e.styles.faces.insert(sel.start, initial);
                    e.styles.faces.insert(sel.end, after);
                    for (_, f) in e.styles.faces.range_mut(sel) {
                        match tool {
                            Italic => f.italic = face.italic,
                            Strike => f.strike = face.strike,
                            _ => f.weight = face.weight,
                        }
                    }
                    e.styles.compact();
                    e.typing = None;
                }
            }
        }
        self.edited(cx);
    }

    fn list(&mut self, tool: Tool, first: usize, last: usize) {
        let mut changes = Vec::new();
        let mut start = 0;
        for (i, line) in self.value.split('\n').enumerate().take(last + 1) {
            if i >= first {
                let body = line.trim_start_matches(' ');
                let pos = start + line.len() - body.len();
                let (len, kind) = prefix(body).unwrap_or((0, Tool::Bullets));
                changes.push((pos, len, kind));
            }
            start += line.len() + 1;
        }
        let clear = changes.iter().all(|(_, len, k)| *len > 0 && *k == tool);
        for (i, (pos, len, kind)) in changes.into_iter().enumerate().rev() {
            let label = if clear {
                String::new()
            } else {
                match tool {
                    Tool::Numbers => format!("{}. ", i + 1),
                    Tool::Check if kind == tool => continue,
                    Tool::Check => "☐ ".into(),
                    _ => "• ".into(),
                }
            };
            self.replace_prefix(pos, len, &label);
        }
    }

    pub(super) fn indent_lines(&mut self, outdent: bool, cx: &mut Context<Self>) {
        let sel = self.selection();
        let start = self.value[..sel.start].rfind('\n').map_or(0, |p| p + 1);
        let mut positions = vec![start];
        positions.extend(
            self.value[sel.clone()]
                .match_indices('\n')
                .map(|(i, _)| sel.start + i + 1)
                .filter(|p| *p < sel.end),
        );
        let mut changed = false;
        for pos in positions.into_iter().rev() {
            let spaces = self.value[pos..]
                .bytes()
                .take(4)
                .take_while(|&b| b == b' ')
                .count();
            if outdent && spaces == 0 {
                continue;
            }
            if !changed {
                self.checkpoint(None);
                changed = true;
            }
            if outdent {
                self.replace_prefix(pos, spaces, "");
            } else {
                self.replace_prefix(pos, 0, "    ");
            }
        }
        if changed {
            self.edited(cx);
        }
    }

    fn replace_prefix(&mut self, pos: usize, len: usize, label: &str) {
        self.editor
            .as_mut()
            .unwrap()
            .styles
            .replace(&self.value, pos..pos + len, label, None);
        self.value.replace_range(pos..pos + len, label);
        for index in [&mut self.anchor, &mut self.cursor] {
            if *index >= pos {
                *index = pos + label.len() + (*index - pos).saturating_sub(len);
            }
        }
    }

    pub(super) fn toggle_box(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        if !self.rich() {
            return false;
        }
        let start = self.value[..index].rfind('\n').map_or(0, |i| i + 1);
        let line = &self.value[start..];
        let body = line.trim_start_matches(' ');
        let pos = start + line.len() - body.len();
        let Some((len, Tool::Check)) = prefix(body) else {
            return false;
        };
        if index != pos && index != pos + len - 1 {
            return false;
        }
        let symbol = if body.starts_with('☐') {
            "☑"
        } else {
            "☐"
        };
        self.checkpoint(None);
        self.editor.as_mut().unwrap().styles.alternate = None;
        self.value.replace_range(pos..pos + len - 1, symbol);
        self.edited(cx);
        true
    }

    pub(super) fn checkbox_ranges(&self) -> Vec<(Range<usize>, bool)> {
        if !self.rich() {
            return Vec::new();
        }
        let mut start = 0;
        self.value
            .split('\n')
            .filter_map(|line| {
                let body = line.trim_start_matches(' ');
                let pos = start + line.len() - body.len();
                start += line.len() + 1;
                let (len, Tool::Check) = prefix(body)? else {
                    return None;
                };
                Some((pos..pos + len - 1, body.starts_with('☑')))
            })
            .collect()
    }

    pub(super) fn rich_enter(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.rich() || self.anchor != self.cursor {
            return false;
        }
        let start = self.value[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        let line = &self.value[start..self.cursor];
        let body = line.trim_start_matches(' ');
        let Some((len, kind)) = prefix(body) else {
            return false;
        };
        if body.len() == len
            && (self.cursor == self.value.len() || self.value[self.cursor..].starts_with('\n'))
        {
            self.replace(start..self.cursor, "", cx);
        } else {
            let next = match kind {
                Tool::Check => "☐ ".to_string(),
                Tool::Numbers => format!(
                    "{}. ",
                    body[..len - 2]
                        .parse::<usize>()
                        .unwrap_or(0)
                        .saturating_add(1)
                ),
                _ => "• ".into(),
            };
            self.replace(
                self.selection(),
                &format!("\n{}{next}", &line[..line.len() - body.len()]),
                cx,
            );
        }
        true
    }
}
fn prefix(line: &str) -> Option<(usize, Tool)> {
    if line.starts_with("• ") {
        return Some(("• ".len(), Tool::Bullets));
    }
    if line.starts_with("☐ ") || line.starts_with("☑ ") {
        return Some(("☐ ".len(), Tool::Check));
    }
    let n = line.bytes().take_while(u8::is_ascii_digit).count();
    (n > 0 && line[n..].starts_with(". ")).then_some((n + 2, Tool::Numbers))
}

#[cfg(test)]
mod tests {
    use super::{Face, Paragraph, Snapshot, Stack, Styles, Tool, prefix};

    #[test]
    fn spaces_exit_strike_only_at_the_end_of_a_run() {
        let face = Face {
            strike: true,
            italic: true,
            weight: 700,
        };
        for explicit in [false, true] {
            let mut editor = super::Editor::default();
            editor.styles.rich = true;
            editor.styles.replace("", 0..0, "ab", Some(face));
            editor.typing = explicit.then_some(face);
            editor.change_text("ab", 1..1, " ");
            assert_eq!(editor.styles.face(1), face);
            editor.change_text("a b", 3..3, " ");
            editor.change_text("a b ", 4..4, " more");
            assert_eq!(editor.styles.face(2), face);
            for pos in 3..9 {
                assert_eq!(
                    editor.styles.face(pos),
                    Face {
                        strike: false,
                        ..face
                    }
                );
            }
        }
    }
    #[test]
    fn bold_and_italic_combine_and_turn_off_independently() {
        let mut face = Face::default();
        Tool::Bold.change(&mut face);
        Tool::Italic.change(&mut face);
        let mut styles = Styles {
            rich: true,
            ..Default::default()
        };
        styles.replace("", 0..0, "Café", Some(face));
        assert_eq!(styles.face(0).weight, 700);
        assert!(styles.face(0).italic);
        Tool::Bold.change(&mut face);
        styles.replace("Café", 5..5, " italic", Some(face));
        assert_eq!(styles.face(5).weight, 400);
        assert!(styles.face(5).italic);
        Tool::Italic.change(&mut face);
        styles.replace("Café italic", 12..12, " plain", Some(face));
        assert_eq!(styles.face(12), Face::default());
        assert_eq!(styles.face(0).weight, 700);
        assert!(styles.face(0).italic);
    }

    #[test]
    fn mixed_selections_do_not_inherit_only_the_first_characters_formatting() {
        let mut styles = Styles::default();
        styles.faces.insert(
            0,
            Face {
                weight: 700,
                italic: true,
                strike: true,
            },
        );
        styles.faces.insert(5, Face::default());
        let face = styles.selection_face(0..10);
        assert_eq!(face, Face::default());
        let mut bold = face;
        Tool::Bold.change(&mut bold);
        assert_eq!(bold.weight, 700);
        assert_eq!(styles.selection_face(0..5).weight, 700);
        assert!(styles.selection_face(0..5).italic);
    }

    #[test]
    fn markdown_export_preserves_editor_content_and_styles() {
        let original = "## Café\n\n**Bold** 🚀\n- [ ] Task";
        let mut text = original.to_owned();
        let mut style = Styles::default();
        assert_eq!(style.plain_text(&text), "Café\n\nBold 🚀\n☐ Task");
        assert_eq!(style.markdown_text(&text), original);
        let (mut anchor, mut cursor) = (0, text.len());
        style.convert(&mut text, &mut anchor, &mut cursor);
        let before = style.clone();
        let body = text.clone();
        assert_eq!(style.plain_text(&text), body);
        assert_eq!(style.markdown_text(&text), original);
        assert_eq!(text, body);
        assert_eq!(style, before);
    }

    #[test]
    fn rich_text_survives_unicode_edits_and_json() {
        let bold = Face {
            weight: 700,
            ..Default::default()
        };
        let mut style = Styles {
            rich: true,
            ..Default::default()
        };
        style.replace("", 0..0, "β", Some(bold));
        style.paragraphs.insert(
            0,
            Paragraph {
                size: 21,
                heading: true,
                level: 1,
            },
        );
        style.replace("β", 0..0, "🚀\n", None);
        assert_eq!(style.face(0), Face::default());
        assert_eq!(style.face(5), bold);
        assert_eq!(style.face(7), Face::default());
        assert_eq!(style.size(0), 13);
        assert!(style.heading(1));
        let json = serde_json::to_string(&style).unwrap();
        assert_eq!(serde_json::from_str::<Styles>(&json).unwrap(), style);
        style.replace("🚀\nβ", 5..7, "", None);
        assert!(style.faces.is_empty());
    }

    #[test]
    fn history_evicts_old_steps_and_limits_large_snapshots() {
        let mut stack = Stack::default();
        for i in 0..90 {
            stack.push(Snapshot {
                text: i.to_string(),
                styles: Styles::default(),
                anchor: 0,
                cursor: 0,
                typing: None,
            });
        }
        assert_eq!(stack.0.len(), 80);
        let mut latest = stack.pop().unwrap();
        assert_eq!(latest.text, "89");
        latest.text = "a".repeat(1024 * 1024);
        stack.push(latest);
        assert_eq!(stack.0.len(), 1);
    }

    #[test]
    fn list_prefixes_only_match_complete_markers() {
        assert_eq!(prefix("☑ done"), Some((4, Tool::Check)));
        assert_eq!(prefix("☐ buy"), Some((4, Tool::Check)));
        assert_eq!(prefix("123. task"), Some((5, Tool::Numbers)));
        assert_eq!(prefix("3.14"), None);
    }
}
