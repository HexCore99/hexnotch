mod notes;
mod scroll;
pub(in crate::ui) use notes::{History, Styles, Tool};
pub(in crate::ui) struct NoteCursor;
impl EventEmitter<NoteCursor> for TextInput {}
use crate::ui::{
    note_format::{Format, syntax},
    palette::Palette,
};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{prelude::*, *};

pub(in crate::ui) struct TextChanged;

pub(in crate::ui) struct TextInput {
    notch: Option<WeakEntity<crate::ui::notch::Notch>>,
    id: &'static str,
    placeholder: &'static str,
    focus: FocusHandle,
    search_field: bool,
    password: bool,
    vertical_padding: f32,
    value: String,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    select_words: bool,
    drag_start: Option<(Point<Pixels>, usize)>,
    caret_visible: bool,
    blink: Option<Task<()>>,
    layout: Option<(ShapedLine, Bounds<Pixels>)>,
    wrap: bool,
    editor: Option<Box<notes::Editor>>,
    highlights: Option<(Palette, Rc<Vec<TextRun>>)>,
    wrapped_layout: Option<(Document, Bounds<Pixels>)>,
    scroll_y: Pixels,
    scrollbar: Option<scroll::Bar>,
    scroll_drag: Option<f32>,
    follow_caret: bool,
}

fn previous_word_start(prefix: &str) -> usize {
    let trimmed = prefix.trim_end();
    let Some(last) = trimmed.chars().next_back() else {
        return 0;
    };
    let separator = |ch: char| ch.is_ascii_punctuation() && ch != '_';
    trimmed
        .trim_end_matches(|ch: char| !ch.is_whitespace() && separator(ch) == separator(last))
        .len()
}

fn word_at(text: &str, index: usize) -> Option<Range<usize>> {
    let word_char = |ch: char| !ch.is_whitespace() && (!ch.is_ascii_punctuation() || ch == '_');
    let suffix = text.get(index..)?;
    if !word_char(suffix.chars().next()?) {
        return None;
    }
    let start = text[..index].trim_end_matches(word_char).len();
    let end = text.len() - suffix.trim_start_matches(word_char).len();
    Some(start..end)
}

impl EventEmitter<TextChanged> for TextInput {}

const ROW: f32 = 17.;

// GPUI shapes each newline-delimited paragraph independently. Keep byte
// indices in document coordinates for selection, mouse hits and IME ranges.
struct Paragraph {
    start: usize,
    top: Pixels,
    line: WrappedLine,
    row: Pixels,
}
struct Document {
    paragraphs: Vec<Paragraph>,
    height: Pixels,
}
impl Document {
    fn new(lines: impl IntoIterator<Item = (WrappedLine, Pixels)>) -> Self {
        let mut start = 0;
        let mut height = px(0.);
        let paragraphs = lines
            .into_iter()
            .map(|(line, row)| {
                let p = Paragraph {
                    row,
                    start,
                    top: height,
                    line,
                };
                start += p.line.len() + 1;
                height += p.line.size(row).height.max(row);
                p
            })
            .collect();
        Self { paragraphs, height }
    }

    fn row_for(&self, index: usize) -> Pixels {
        self.paragraphs
            .get(
                self.paragraphs
                    .partition_point(|p| p.start <= index)
                    .saturating_sub(1),
            )
            .map_or(px(ROW), |p| p.row)
    }
    fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        let i = self
            .paragraphs
            .partition_point(|p| p.start <= index)
            .checked_sub(1)?;
        let p = &self.paragraphs[i];
        let local = if p.line.text.is_empty() {
            point(px(0.), px(0.))
        } else {
            p.line.position_for_index(index - p.start, p.row)?
        };
        Some(local + point(px(0.), p.top))
    }
    fn index(&self, local: Point<Pixels>) -> usize {
        let i = self
            .paragraphs
            .partition_point(|p| p.top <= local.y)
            .saturating_sub(1);
        let Some(p) = self.paragraphs.get(i) else {
            return 0;
        };
        if local.y >= self.height {
            return p.start + p.line.len();
        }
        let pos = local - point(px(0.), p.top);
        p.start
            + p.line
                .closest_index_for_position(pos, p.row)
                .unwrap_or_else(|i| i)
    }
}

pub(in crate::ui) fn paint_note_box(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    checked: bool,
    theme: Palette,
) {
    let side = bounds.size.width;
    let radius = side * 0.27;
    if !checked {
        window.paint_quad(
            outline(bounds, rgb(theme.muted()), BorderStyle::default())
                .corner_radii(radius)
                .border_widths(px(1.25)),
        );
        return;
    }
    window.paint_quad(fill(bounds, rgb(theme.accent())).corner_radii(radius));
    let at = |x: f32, y: f32| bounds.origin + point(side * x, side * y);
    let mut tick = PathBuilder::stroke(side * 0.135);
    tick.move_to(at(0.22, 0.51));
    tick.line_to(at(0.43, 0.72));
    tick.line_to(at(0.79, 0.30));
    if let Ok(path) = tick.build() {
        window.paint_path(path, rgb(theme.on_accent()));
    }
}

fn input_text(text: &str, multiline: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' if multiline => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' if multiline => out.push(ch),
            '\t' if multiline => out.push_str("    "),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

impl TextInput {
    pub(in crate::ui) fn note(mut self, multiline: bool) -> Self {
        self.editor = Some(Default::default());
        self.wrap = multiline;
        self.vertical_padding = if multiline { 8. } else { 5. };
        self
    }
    // Loading another note must not emit an edit or retain the previous selection.
    pub(in crate::ui) fn load_note(&mut self, value: &str, cx: &mut Context<Self>) {
        self.highlights = None;
        self.editor = Some(Default::default());
        // Imported files can contain literal tabs that must survive Ctrl+S.
        self.value = if self.wrap {
            value.to_owned()
        } else {
            input_text(value, false)
        };
        self.marked = None;
        self.drag_start = None;
        self.layout = None;
        self.wrapped_layout = None;
        self.scroll_y = px(0.);
        self.scrollbar = None;
        self.scroll_drag = None;
        self.move_to(0, false);
        cx.notify();
    }

    pub(in crate::ui) fn tab_stop(mut self) -> Self {
        self.focus = self.focus.tab_stop(true).tab_index(0);
        self
    }

    pub(in crate::ui) fn wrapped(mut self) -> Self {
        self.wrap = true;
        self.vertical_padding = 3.;
        self
    }

    pub(in crate::ui) fn new(
        id: &'static str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            notch: None,
            id,
            placeholder,
            focus: cx.focus_handle(),
            search_field: false,
            password: false,
            vertical_padding: 8.,
            value: String::new(),
            anchor: 0,
            cursor: 0,
            marked: None,
            select_words: false,
            drag_start: None,
            caret_visible: true,
            blink: None,
            layout: None,
            wrap: false,
            editor: None,
            highlights: None,
            wrapped_layout: None,
            scroll_y: px(0.),
            scrollbar: None,
            scroll_drag: None,
            follow_caret: true,
        }
    }

    pub(in crate::ui) fn in_notch(mut self, notch: WeakEntity<crate::ui::notch::Notch>) -> Self {
        self.notch = Some(notch);
        self
    }
    pub(in crate::ui) fn vertical_padding(mut self, padding: f32) -> Self {
        self.vertical_padding = padding;
        self
    }

    pub(in crate::ui) fn search_field(mut self) -> Self {
        self.search_field = true;
        self.vertical_padding = 5.;
        self
    }

    pub(in crate::ui) fn password(mut self) -> Self {
        self.password = true;
        self
    }
    pub(in crate::ui) fn select_words_on_click(mut self) -> Self {
        self.select_words = true;
        self
    }

    fn reset_caret(&mut self) {
        self.blink = None;
        self.caret_visible = true;
    }

    pub(in crate::ui) fn value(&self) -> &str {
        &self.value
    }

    pub(in crate::ui) fn focus_field(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub(in crate::ui) fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub(in crate::ui) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.reset_caret();
        self.marked = None;
        self.anchor = 0;
        self.cursor = self.value.len();
        cx.notify();
    }

    pub(in crate::ui) fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        self.replace(0..self.value.len(), value, cx);
    }

    pub(in crate::ui) fn clear(&mut self, cx: &mut Context<Self>) {
        self.replace(0..self.value.len(), "", cx);
    }

    fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    fn move_to(&mut self, index: usize, select: bool) {
        self.reset_caret();
        self.follow_caret = true;
        self.cursor = index;
        if !select {
            self.anchor = index;
        }
    }

    fn select_from_pointer(&mut self, index: usize, select: bool, cx: &mut Context<Self>) {
        let changed = self.cursor != index || (!select && self.anchor != index);
        if changed && let Some(editor) = &mut self.editor {
            editor.stop_typing();
        }
        self.move_to(index, select);
        if self.editor.is_some() {
            cx.emit(NoteCursor);
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        if let Some((line, bounds)) = &self.wrapped_layout {
            let index = line.index(position - bounds.origin);
            return self.value.floor_char_boundary(index.min(self.value.len()));
        }
        let x = position.x;
        self.layout
            .as_ref()
            .map_or(self.value.len(), |(line, bounds)| {
                let index = line.closest_index_for_x(x - bounds.left());
                self.value.floor_char_boundary(index.min(self.value.len()))
            })
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) -> Range<usize> {
        let text = input_text(text, self.editor.is_some() && self.wrap);
        let end = range.start + text.len();
        self.drag_start = None;
        self.highlights = None;
        if !range.is_empty() || !text.is_empty() {
            self.record_edit(range.clone(), &text);
        }
        self.value.replace_range(range.clone(), &text);
        self.marked = None;
        self.move_to(end, false);
        cx.emit(TextChanged);
        cx.notify();
        range.start..end
    }

    pub(in crate::ui) fn format_note(&mut self, format: Format, cx: &mut Context<Self>) {
        if self.rich()
            && (format == Format::Outdent
                || (format == Format::Indent && self.anchor != self.cursor))
        {
            self.indent_lines(format == Format::Outdent, cx);
            return;
        }
        let edit = format.edit(&self.value, self.selection());
        let backwards = self.cursor < self.anchor;
        self.replace(edit.range, &edit.text, cx);
        let Range { start, end } = edit.selection;
        (self.anchor, self.cursor) = if backwards {
            (end, start)
        } else {
            (start, end)
        };
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.editor.is_some()
            && key.modifiers.control
            && !key.modifiers.alt
            && matches!(key.key.as_str(), "z" | "y")
        {
            self.restore(key.key == "y" || key.modifiers.shift, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.rich()
            && key.modifiers.control
            && !key.modifiers.alt
            && matches!(key.key.as_str(), "b" | "i" | "k")
        {
            if key.key != "k" {
                self.rich_tool(
                    if key.key == "b" {
                        Tool::Bold
                    } else {
                        Tool::Italic
                    },
                    cx,
                );
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if (matches!(
            key.key.as_str(),
            "left" | "right" | "home" | "end" | "up" | "down"
        ) || (key.modifiers.control && key.key == "a"))
            && let Some(e) = &mut self.editor
        {
            e.stop_typing();
            cx.emit(NoteCursor);
        }
        if self.editor.is_some() && self.wrap && !key.modifiers.alt && !key.modifiers.platform {
            let format = match (key.modifiers.control, key.key.as_str()) {
                (false, "tab") => Some(if key.modifiers.shift {
                    Format::Outdent
                } else {
                    Format::Indent
                }),
                (true, "b") => Some(Format::Bold),
                (true, "i") => Some(Format::Italic),
                (true, "k") => Some(Format::Link),
                _ => None,
            };
            if let Some(format) = format {
                window.prevent_default();
                cx.stop_propagation();
                self.format_note(format, cx);
                return;
            }
        }
        let previous = self.value[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.cursor
            + self.value[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        let selection = self.selection();
        match (key.modifiers.control, key.key.as_str()) {
            (false, "enter") if self.editor.is_some() && self.wrap => {
                if !self.rich_enter(cx) {
                    self.replace(selection, "\n", cx);
                }
            }
            (false, "escape") if self.editor.is_some() => return,
            (false, "home") if self.editor.is_some() && self.wrap => self.move_to(
                self.value[..self.cursor].rfind('\n').map_or(0, |i| i + 1),
                key.modifiers.shift,
            ),
            (false, "end") if self.editor.is_some() && self.wrap => self.move_to(
                self.cursor
                    + self.value[self.cursor..]
                        .find('\n')
                        .unwrap_or(self.value.len() - self.cursor),
                key.modifiers.shift,
            ),
            (true, "a") => {
                self.anchor = 0;
                self.cursor = self.value.len();
            }
            (true, "c" | "x") => {
                if !self.password && !selection.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.value[selection.clone()].to_owned(),
                    ));
                    if key.key == "x" {
                        self.replace(selection, "", cx);
                    }
                }
            }
            (true, "v") => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace(selection, &text, cx);
                }
            }
            (control, "backspace") => {
                let range = if !selection.is_empty() {
                    selection
                } else if control {
                    previous_word_start(&self.value[..self.cursor])..self.cursor
                } else {
                    previous..self.cursor
                };
                self.replace(range, "", cx);
            }
            (false, "delete") => {
                let range = if selection.is_empty() {
                    self.cursor..next
                } else {
                    selection
                };
                self.replace(range, "", cx);
            }
            (false, "left") => {
                let target = if selection.is_empty() || key.modifiers.shift {
                    previous
                } else {
                    selection.start
                };
                self.move_to(target, key.modifiers.shift);
            }
            (false, "right") => {
                let target = if selection.is_empty() || key.modifiers.shift {
                    next
                } else {
                    selection.end
                };
                self.move_to(target, key.modifiers.shift);
            }
            (false, "up" | "down") if self.wrap => {
                if let Some((line, bounds)) = &self.wrapped_layout
                    && let Some(offset) = line.position_for_index(self.cursor)
                {
                    let step = if key.key.as_str() == "up" {
                        -px(1.)
                    } else {
                        line.row_for(self.cursor) + px(1.)
                    };
                    let target = bounds.origin + offset + point(px(0.), step);
                    self.move_to(
                        if target.y < bounds.top() {
                            0
                        } else {
                            self.index_at(target)
                        },
                        key.modifiers.shift,
                    );
                }
            }
            (false, "home") => self.move_to(0, key.modifiers.shift),
            (false, "end") => self.move_to(self.value.len(), key.modifiers.shift),
            (false, "escape") => {
                self.clear(cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn utf16_range(&self, range: Range<usize>) -> Range<usize> {
        self.value[..range.start].encode_utf16().count()
            ..self.value[..range.end].encode_utf16().count()
    }

    fn replacement_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|range| byte_range(&self.value, range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection())
    }
}

fn byte_range(text: &str, range: Range<usize>) -> Range<usize> {
    fn offset(text: &str, target: usize) -> usize {
        let mut units = 0;
        for (index, ch) in text.char_indices() {
            if units >= target {
                return index;
            }
            units += ch.len_utf16();
        }
        text.len()
    }
    offset(text, range.start)..offset(text, range.end)
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = byte_range(&self.value, range);
        *actual = Some(self.utf16_range(range.clone()));
        if self.password {
            None
        } else {
            Some(self.value[range].to_owned())
        }
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16_range(self.selection()),
            reversed: self.cursor < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.utf16_range(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(self.replacement_range(range), text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.replace(self.replacement_range(range), text, cx);
        if let Some(selection) = selection {
            let selection = byte_range(&self.value[inserted.clone()], selection);
            self.anchor = inserted.start + selection.start;
            self.cursor = inserted.start + selection.end;
        }
        self.marked = (!inserted.is_empty()).then_some(inserted);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = byte_range(&self.value, range);
        if let Some((line, bounds)) = &self.wrapped_layout {
            let start = bounds.origin + line.position_for_index(range.start)?;
            let end = bounds.origin + line.position_for_index(range.end)?;
            return Some(Bounds::new(
                start,
                size((end.x - start.x).max(px(1.)), line.row_for(range.start)),
            ));
        }
        let (line, bounds) = self.layout.as_ref()?;
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start), bounds.top()),
            point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.value[..self.index_at(point)].encode_utf16().count())
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self
            .notch
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .map(|n| n.read(cx).palette);
        let accent = palette.map_or(0xba9cff, |p| p.accent());
        let ink = palette.map_or(0xf4f4f5, |p| p.ink());
        let muted = palette.map_or(0xa8a8aa, |p| p.muted());
        let focused = self.focus.is_focused(window);
        let focus = self.focus.clone();
        let entity = cx.entity();
        let selection = self.selection();
        if !focused || !selection.is_empty() {
            self.reset_caret();
        } else if self.blink.is_none() {
            // Schedule only one tick so a hidden input stops waking the window.
            self.blink = Some(cx.spawn(async move |input, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let _ = input.update(cx, |input, cx| {
                    input.blink = None;
                    input.caret_visible = !input.caret_visible;
                    cx.notify();
                });
            }));
        }
        let show_caret = focused && selection.is_empty() && self.caret_visible;
        let cursor = self.cursor;
        let placeholder = self.value.is_empty();
        let checkboxes = self.checkbox_ranges();
        let display: SharedString = if placeholder {
            if self.rich() {
                "Start writing…".into()
            } else {
                self.placeholder.into()
            }
        } else if self.password {
            "*".repeat(self.value.len()).into()
        } else {
            let mut display = self.value.clone();
            // The em space reserves a square and has the same UTF-8 length
            // as either box, preserving every selection and IME offset.
            for (range, _) in &checkboxes {
                display.replace_range(range.clone(), "\u{2003}");
            }
            display.into()
        };
        let field = div()
            .id(self.id)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .rounded_md()
            .border_1()
            .border_color(rgb(if focused {
                accent
            } else {
                palette.map_or(0x48484c, |p| p.border)
            }))
            .bg(rgb(palette.map_or(super::SURFACE, |p| p.card)))
            .text_color(rgb(ink))
            .overflow_hidden()
            .px(px(8.))
            .py(px(self.vertical_padding))
            .when(self.editor.is_some(), |d| {
                // Notes shares one sheet between the title, toolbar and writing area.
                d.rounded(px(8.))
                    .px(px(if self.wrap { 10. } else { 8. }))
                    .when(self.wrap, |d| d.h_full())
                    .when(!self.wrap, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .border_color(rgba(if focused { accent << 8 | 0x90 } else { 0 }))
            })
            .when(self.search_field, |d| {
                d.relative()
                    .rounded(px(11.))
                    .pl(px(32.))
                    .when(!focused, |d| d.border_color(rgba(ink << 8 | 0x1a)))
                    .child(
                        palette
                            .unwrap_or_default()
                            .icon("search.svg", 15.)
                            .absolute()
                            .left(px(10.))
                            .top(px(8.)),
                    )
                    .when(!placeholder, |d| {
                        d.pr(px(30.)).child(
                            div()
                                .id("clear-query")
                                .tooltip(super::tip("Clear search"))
                                .absolute()
                                .right(px(5.))
                                .top(px(5.))
                                .size(px(20.))
                                .rounded_full()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgba(ink << 8 | 0x10))
                                .hover(|d| d.bg(rgba(ink << 8 | 0x22)))
                                .child(palette.unwrap_or_default().icon("x.svg", 11.))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|input, _, window, cx| {
                                    input.clear(cx);
                                    input.focus_field(window, cx);
                                    cx.stop_propagation();
                                })),
                        )
                    })
            })
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if let Some(bar) = this.scrollbar
                        && let Some(grab) = bar.grab(event.position)
                    {
                        this.scroll_drag = Some(grab);
                        this.drag_start = None;
                        this.scroll_y = bar.seek(event.position.y, grab);
                        this.follow_caret = false;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    this.focus.focus(window, cx);
                    let x = event.position.x;
                    let index = this.index_at(event.position);
                    if this.editor.is_some() && this.toggle_box(index, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    this.select_from_pointer(index, event.modifiers.shift, cx);
                    this.drag_start = Some((event.position, this.anchor));
                    if this.select_words
                        && !event.modifiers.shift
                        && let Some((line, bounds)) = &this.layout
                        && x >= bounds.left()
                        && let Some(hit) = line.index_for_x(x - bounds.left())
                        && let Some(word) = word_at(&this.value, hit)
                    {
                        this.anchor = word.start;
                        this.cursor = word.end;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    this.drag_start = None;
                } else if this.focus.is_focused(window)
                    && let Some((start, anchor)) = this.drag_start
                    && ((event.position.x - start.x).abs() >= px(3.)
                        || (event.position.y - start.y).abs() >= px(3.))
                {
                    this.anchor = anchor;
                    this.select_from_pointer(this.index_at(event.position), true, cx);
                    cx.notify();
                }
            }));
        if self.wrap {
            let full_height = self.editor.is_some();
            let make_run = || TextRun {
                len: display.len(),
                font: window.text_style().font(),
                color: rgb(if placeholder { muted } else { ink }).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            // Caret blinks and scrolling reuse the parsed runs.
            let rich = self.rich().then(|| self.styles().for_render());

            let runs = if rich.is_none()
                && self.editor.is_some()
                && !placeholder
                && let Some(theme) = palette
            {
                if let Some((cached, runs)) = &self.highlights
                    && *cached == theme
                {
                    runs.clone()
                } else {
                    let runs = Rc::new(syntax::runs(&display, make_run(), theme));
                    self.highlights = Some((theme, runs.clone()));
                    runs
                }
            } else {
                Rc::new(vec![make_run()])
            };
            let scroll = self.scroll_y;
            let follow_caret = self.follow_caret;
            return field
                .on_scroll(cx.listener(|input, event: &ScrollEvent, _, cx| {
                    if let Some((line, bounds)) = &input.wrapped_layout {
                        let max_scroll = (line.height - bounds.size.height).max(px(0.));
                        let offset = (input.scroll_y - event.delta.pixel_delta(px(ROW)).y)
                            .clamp(px(0.), max_scroll);
                        if offset != input.scroll_y {
                            input.scroll_y = offset;
                            input.follow_caret = false;
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }
                }))
                .child(
                    canvas(
                        move |bounds, window, _| {
                            let gutter = if full_height {
                                crate::ui::scrollbar::GUTTER
                            } else {
                                0.
                            };
                            let width = Some((bounds.size.width - px(3. + gutter)).max(px(1.)));
                            let line = if let Some(style) = rich {
                                let mut start = 0;
                                let mut shaped = Vec::new();
                                for (i, text) in display.split('\n').enumerate() {
                                    let size = style.size(i);
                                    let mut spans = style.runs(&runs[0], start, text);
                                    if style.heading(i) {
                                        for span in &mut spans {
                                            if span.font.weight == FontWeight::NORMAL {
                                                span.font.weight = FontWeight::BOLD;
                                            }
                                        }
                                    }
                                    let paragraph = window
                                        .text_system()
                                        .shape_text(
                                            SharedString::new(text),
                                            px(f32::from(size)),
                                            &spans,
                                            width,
                                            None,
                                        )
                                        .ok()?
                                        .into_iter()
                                        .next()?;
                                    shaped.push((paragraph, px(f32::from(size) + 5.)));
                                    start += text.len() + 1;
                                }
                                Document::new(shaped)
                            } else {
                                let lines = window
                                    .text_system()
                                    .shape_text(display, px(13.), &runs, width, None)
                                    .ok()?;
                                Document::new(lines.into_iter().map(|line| (line, px(ROW))))
                            };
                            let row = line.row_for(cursor);
                            let caret = line.position_for_index(cursor)?;
                            let max_scroll = (line.height - bounds.size.height).max(px(0.));
                            let offset = if follow_caret {
                                scroll.min(caret.y).max(caret.y + row - bounds.size.height)
                            } else {
                                scroll
                            }
                            .clamp(px(0.), max_scroll);
                            let boxes = checkboxes
                                .iter()
                                .filter_map(|(range, checked)| {
                                    let start = line.position_for_index(range.start)?;
                                    let end = line.position_for_index(range.end)?;
                                    let top = (bounds.top() + start.y - offset).max(bounds.top());
                                    let bottom = (bounds.top() + start.y - offset
                                        + line.row_for(range.start))
                                    .min(bounds.bottom());
                                    let left = (bounds.left() + start.x).max(bounds.left());
                                    let right = (bounds.left() + end.x).min(bounds.right());
                                    (bottom > top && right > left).then(|| {
                                        let row = line.row_for(range.start);
                                        let side = (row - px(5.)).min(end.x - start.x);
                                        let pos = bounds.origin
                                            + start
                                            + point(
                                                (end.x - start.x - side) * 0.5,
                                                (row - side) * 0.5 - offset,
                                            );
                                        let hit = window.insert_hitbox(
                                            Bounds::new(
                                                point(left, top),
                                                size(right - left, bottom - top),
                                            ),
                                            HitboxBehavior::Normal,
                                        );
                                        (hit, Bounds::new(pos, size(side, side)), *checked)
                                    })
                                })
                                .collect::<Vec<_>>();
                            let bar = full_height
                                .then(|| scroll::Bar::new(bounds, line.height, offset))
                                .flatten();
                            let bar_hitbox = bar
                                .map(|bar| window.insert_hitbox(bar.track, HitboxBehavior::Normal));
                            Some((line, caret, offset, boxes, bar, bar_hitbox))
                        },
                        move |bounds, shaped, window, cx| {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, entity.clone()),
                                cx,
                            );
                            let Some((line, caret, offset, boxes, bar, bar_hitbox)) = shaped else {
                                return;
                            };
                            for (hitbox, _, _) in &boxes {
                                window.set_cursor_style(CursorStyle::PointingHand, hitbox);
                            }
                            let row = line.row_for(cursor);
                            let origin = bounds.origin - point(px(0.), offset);
                            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                                if focused
                                    && !selection.is_empty()
                                    && let Some(start) = line.position_for_index(selection.start)
                                    && let Some(end) = line.position_for_index(selection.end)
                                {
                                    let mut y = start.y;
                                    while y <= end.y && y < offset + bounds.size.height {
                                        let index = line
                                            .paragraphs
                                            .partition_point(|p| p.top <= y)
                                            .saturating_sub(1);
                                        let row = line.paragraphs[index].row;
                                        if y + row < offset {
                                            y += row;
                                            continue;
                                        }
                                        let left = if y == start.y { start.x } else { px(0.) };
                                        let right =
                                            if y == end.y { end.x } else { bounds.size.width };
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                origin + point(left.min(right), y),
                                                size((right - left).abs(), row),
                                            ),
                                            rgba(accent << 8 | 0x55),
                                        ));
                                        y += row;
                                    }
                                }
                                let first = line
                                    .paragraphs
                                    .partition_point(|p| p.top <= offset)
                                    .saturating_sub(1);
                                for p in &line.paragraphs[first..] {
                                    if p.top >= offset + bounds.size.height {
                                        break;
                                    }
                                    let _ = p.line.paint(
                                        origin + point(px(0.), p.top),
                                        p.row,
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                                if let Some(theme) = palette {
                                    for (_, square, checked) in &boxes {
                                        paint_note_box(window, *square, *checked, theme);
                                    }
                                }
                                if show_caret {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            origin + caret + point(px(0.), px(1.)),
                                            size(px(1.), row - px(2.)),
                                        ),
                                        rgb(accent),
                                    ));
                                }
                            });
                            if let Some(bar) = bar {
                                bar.paint(entity.clone(), palette, window, cx);
                                if let Some(hitbox) = &bar_hitbox {
                                    window.set_cursor_style(CursorStyle::PointingHand, hitbox);
                                }
                            }
                            entity.update(cx, |input, _| {
                                input.scroll_y = offset;
                                input.scrollbar = bar;
                                if bar.is_none() {
                                    input.scroll_drag = None;
                                }
                                input.wrapped_layout =
                                    Some((line, Bounds::new(origin, bounds.size)));
                            });
                        },
                    )
                    .w_full()
                    .map(|c| {
                        if full_height {
                            c.h_full()
                        } else {
                            c.h(px(ROW * 2.))
                        }
                    }),
                );
        }
        let font_size = if self.editor.is_some() { 15. } else { 13. };
        field.child(
            canvas(
                move |bounds, window, _| {
                    let run = TextRun {
                        len: display.len(),
                        font: window.text_style().font(),
                        color: rgb(if placeholder { muted } else { ink }).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line =
                        window
                            .text_system()
                            .shape_line(display, px(font_size), &[run], None);
                    let offset =
                        (line.x_for_index(cursor) - bounds.size.width + px(2.0)).max(px(0.0));
                    let origin = point(bounds.left() - offset, bounds.top());
                    (line, Bounds::new(origin, bounds.size))
                },
                move |bounds, (line, layout), window, cx| {
                    window.handle_input(
                        &focus,
                        ElementInputHandler::new(bounds, entity.clone()),
                        cx,
                    );
                    if focused && !selection.is_empty() {
                        let left = line.x_for_index(selection.start);
                        let right = line.x_for_index(selection.end);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(layout.left() + left.min(right), layout.top()),
                                size((right - left).abs(), layout.size.height),
                            ),
                            rgba((accent << 8) | 0x55),
                        ));
                    }
                    let _ = line.paint(
                        layout.origin,
                        layout.size.height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                    if show_caret {
                        let x = layout.left() + line.x_for_index(cursor);
                        window.paint_quad(fill(
                            Bounds::new(point(x, layout.top() + px(2.0)), size(px(1.0), px(16.0))),
                            rgb(accent),
                        ));
                    }
                    entity.update(cx, |input, _| input.layout = Some((line, layout)));
                },
            )
            .w_full()
            .h(px(20.0)),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn clicking_any_character_selects_the_word_only() {
        let text = "test_1 বাংলা.txt";
        for word in ["test_1", "বাংলা", "txt"] {
            let start = text.find(word).unwrap();
            for (i, _) in word.char_indices() {
                let range = super::word_at(text, start + i).unwrap();
                assert_eq!(&text[range], word);
            }
        }
        for i in [6, text.find('.').unwrap(), text.len()] {
            assert_eq!(super::word_at(text, i), None);
        }
        assert_eq!(super::word_at("", 0), None);
    }

    #[test]
    fn ctrl_backspace_skips_spaces_and_preserves_utf8_boundaries() {
        for (value, remaining) in [
            ("", ""),
            ("   ", ""),
            ("foo bar", "foo "),
            ("foo bar   ", "foo "),
            ("hello বাংলা", "hello "),
            (r"C:\Users\music", r"C:\Users\"),
            ("file.txt", "file."),
        ] {
            assert_eq!(&value[..super::previous_word_start(value)], remaining);
        }
    }
}

#[cfg(test)]
mod note_tests {
    #[test]
    fn keeps_markdown_paragraphs_and_indentation() {
        assert_eq!(
            super::input_text("# A\r\n\r\n\tcode\n", true),
            "# A\n\n    code\n"
        );
        assert_eq!(super::input_text("a\nb", false), "a b");
    }
}
