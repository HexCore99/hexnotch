use std::ops::Range;
use std::time::Duration;

use gpui::{prelude::*, *};

pub(in crate::ui) struct TextChanged;

pub(in crate::ui) struct TextInput {
    notch: Option<WeakEntity<crate::ui::notch::Notch>>,
    id: &'static str,
    placeholder: &'static str,
    focus: FocusHandle,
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
    wrapped_layout: Option<(WrappedLine, Bounds<Pixels>)>,
    scroll_y: Pixels,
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

impl TextInput {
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
            wrapped_layout: None,
            scroll_y: px(0.),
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

    fn index_at(&self, position: Point<Pixels>) -> usize {
        if let Some((line, bounds)) = &self.wrapped_layout {
            let local = position - bounds.origin;
            let index = if local.y >= line.size(px(ROW)).height {
                line.len()
            } else {
                line.closest_index_for_position(local, px(ROW))
                    .unwrap_or_else(|i| i)
            };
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
        let text: String = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let end = range.start + text.len();
        self.drag_start = None;
        self.value.replace_range(range.clone(), &text);
        self.marked = None;
        self.move_to(end, false);
        cx.emit(TextChanged);
        cx.notify();
        range.start..end
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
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
                    && let Some(offset) = line.position_for_index(self.cursor, px(ROW))
                {
                    let direction = if key.key.as_str() == "up" { -1. } else { 1. };
                    let target =
                        bounds.origin + offset + point(px(0.), px(ROW * (direction + 0.5)));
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
            let start = bounds.origin + line.position_for_index(range.start, px(ROW))?;
            let end = bounds.origin + line.position_for_index(range.end, px(ROW))?;
            return Some(Bounds::new(
                start,
                size((end.x - start.x).max(px(1.)), px(ROW)),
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
        let display: SharedString = if placeholder {
            self.placeholder.into()
        } else if self.password {
            "*".repeat(self.value.len()).into()
        } else {
            self.value.clone().into()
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
            .bg(rgb(palette.map_or(0x28282a, |p| p.card)))
            .text_color(rgb(ink))
            .overflow_hidden()
            .px(px(8.))
            .py(px(self.vertical_padding))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    let x = event.position.x;
                    let index = this.index_at(event.position);
                    this.move_to(index, event.modifiers.shift);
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
                    this.move_to(this.index_at(event.position), true);
                    cx.notify();
                }
            }));
        if self.wrap {
            let scroll = self.scroll_y;
            let follow_caret = self.follow_caret;
            return field
                .on_scroll(cx.listener(|input, event: &ScrollEvent, _, cx| {
                    if let Some((line, bounds)) = &input.wrapped_layout {
                        let max_scroll =
                            (line.size(px(ROW)).height - bounds.size.height).max(px(0.));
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
                            let run = TextRun {
                                len: display.len(),
                                font: window.text_style().font(),
                                color: rgb(if placeholder { muted } else { ink }).into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let line = window
                                .text_system()
                                .shape_text(
                                    display,
                                    px(13.),
                                    &[run],
                                    Some((bounds.size.width - px(3.)).max(px(1.))),
                                    None,
                                )
                                .ok()?
                                .into_iter()
                                .next()?;
                            let row = px(ROW);
                            let caret = line.position_for_index(cursor, row)?;
                            let max_scroll =
                                (line.size(row).height - bounds.size.height).max(px(0.));
                            let offset = if follow_caret {
                                scroll.min(caret.y).max(caret.y + row - bounds.size.height)
                            } else {
                                scroll
                            }
                            .clamp(px(0.), max_scroll);
                            Some((line, caret, offset))
                        },
                        move |bounds, shaped, window, cx| {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, entity.clone()),
                                cx,
                            );
                            let Some((line, caret, offset)) = shaped else {
                                return;
                            };
                            let row = px(ROW);
                            let origin = bounds.origin - point(px(0.), offset);
                            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                                if focused
                                    && !selection.is_empty()
                                    && let Some(start) =
                                        line.position_for_index(selection.start, row)
                                    && let Some(end) = line.position_for_index(selection.end, row)
                                {
                                    let mut y = start.y.max(row * (offset / row).floor());
                                    while y <= end.y && y < offset + bounds.size.height {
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
                                let _ = line.paint(origin, row, TextAlign::Left, None, window, cx);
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
                            entity.update(cx, |input, _| {
                                input.scroll_y = offset;
                                input.wrapped_layout =
                                    Some((line, Bounds::new(origin, bounds.size)));
                            });
                        },
                    )
                    .w_full()
                    .h(px(ROW * 2.)),
                );
        }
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
                    let line = window
                        .text_system()
                        .shape_line(display, px(13.0), &[run], None);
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
