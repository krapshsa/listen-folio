use gpui::{prelude::*, *};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct Submitted;
pub(super) struct SubmittedReverse;
pub(super) struct Cancelled;
pub(super) struct Changed;

#[derive(Default)]
pub(super) struct TextBuffer {
    pub(super) text: String,
    pub(super) anchor: usize,
    pub(super) cursor: usize,
    pub(super) marked: Option<Range<usize>>,
}

impl TextBuffer {
    pub(super) fn clear(&mut self) {
        self.text.clear();
        self.anchor = 0;
        self.cursor = 0;
        self.marked = None;
    }

    pub(super) fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    pub(super) fn selected(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    pub(super) fn replace_range(&mut self, range: Range<usize>, insert: &str) -> Range<usize> {
        let start = range.start;
        self.text.replace_range(range, insert);
        let end = start + insert.len();
        self.anchor = end;
        self.cursor = end;
        self.marked = None;
        start..end
    }

    pub(super) fn apply_marked(&mut self, marked: Range<usize>, selected: Option<Range<usize>>) {
        if let Some(selection) = selected {
            let inserted = &self.text[marked.clone()];
            self.anchor = marked.start + Self::byte_offset(inserted, selection.start);
            self.cursor = marked.start + Self::byte_offset(inserted, selection.end);
        }
        self.marked = (!marked.is_empty()).then_some(marked);
    }

    pub(super) fn prev_grapheme(&self, offset: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    pub(super) fn next_grapheme(&self, offset: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.text.len())
    }

    pub(super) fn utf16(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }

    pub(super) fn byte_offset(text: &str, units: usize) -> usize {
        let mut count = 0;
        for (index, ch) in text.char_indices() {
            if count >= units {
                return index;
            }
            count += ch.len_utf16();
        }
        text.len()
    }

    pub(super) fn clamp_char_boundary(text: &str, index: usize) -> usize {
        let mut bounded = index.min(text.len());
        while bounded > 0 && !text.is_char_boundary(bounded) {
            bounded -= 1;
        }
        bounded
    }

    pub(super) fn bytes_in(text: &str, range: Range<usize>) -> Range<usize> {
        let (start, end) = if range.start <= range.end {
            (range.start, range.end)
        } else {
            (range.end, range.start)
        };
        Self::byte_offset(text, start)..Self::byte_offset(text, end)
    }

    pub(super) fn bytes(&self, range: Range<usize>) -> Range<usize> {
        Self::bytes_in(&self.text, range)
    }

    pub(super) fn edit_range(&self, utf16: Option<Range<usize>>) -> Range<usize> {
        utf16
            .map(|range| self.bytes(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selected())
    }

    pub(super) fn text_for_range(
        &self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
    ) -> Option<String> {
        let bytes = self.bytes(range);
        *actual = Some(self.utf16(bytes.start)..self.utf16(bytes.end));
        Some(self.text[bytes].to_owned())
    }

    pub(super) fn selected_text_range(&self) -> Option<UTF16Selection> {
        let range = self.selected();
        Some(UTF16Selection {
            range: self.utf16(range.start)..self.utf16(range.end),
            reversed: self.cursor < self.anchor,
        })
    }

    pub(super) fn marked_text_range(&self) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|range| self.utf16(range.start)..self.utf16(range.end))
    }
}

pub(super) struct TextInput {
    focus: FocusHandle,
    buf: TextBuffer,
    placeholder: &'static str,
    read_only: bool,
    layout: Option<(ShapedLine, Bounds<Pixels>)>,
    last_bounds: Option<Bounds<Pixels>>,
    ink: u32,
    muted: u32,
    selection: u32,
    height: Pixels,
}

impl EventEmitter<Submitted> for TextInput {}
impl EventEmitter<SubmittedReverse> for TextInput {}
impl EventEmitter<Cancelled> for TextInput {}
impl EventEmitter<Changed> for TextInput {}

impl TextInput {
    pub(super) fn set_placeholder(&mut self, placeholder: &'static str, cx: &mut Context<Self>) {
        self.placeholder = placeholder;
        cx.notify();
    }

    pub(super) fn with_placeholder(
        placeholder: &'static str,
        palette: super::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            buf: TextBuffer::default(),
            placeholder,
            read_only: false,
            layout: None,
            last_bounds: None,
            ink: palette.ink,
            muted: palette.muted,
            selection: palette.highlight,
            height: px(22.),
        }
    }

    pub(super) fn set_height(&mut self, height: Pixels) {
        self.height = height;
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub(super) fn with_tab_stop(mut self) -> Self {
        self.focus = self.focus.tab_index(0).tab_stop(true);
        self
    }

    pub(super) fn select_all(&mut self) {
        self.buf.select_all();
    }

    pub(super) fn set_palette(&mut self, palette: super::theme::Palette, cx: &mut Context<Self>) {
        if self.ink != palette.ink
            || self.muted != palette.muted
            || self.selection != palette.highlight
        {
            self.ink = palette.ink;
            self.muted = palette.muted;
            self.selection = palette.highlight;
            cx.notify();
        }
    }

    pub(super) fn text(&self) -> &str {
        &self.buf.text
    }

    pub(super) fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.buf.clear();
        self.layout = None;
        cx.notify();
    }

    pub(super) fn edit_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.clear(cx);
        self.buf.text.push_str(&Self::sanitize_single_line(text));
        self.buf.cursor = self.buf.text.len();
        self.buf.anchor = self.buf.cursor;
    }

    fn sanitize_single_line(text: &str) -> String {
        text.replace(['\r', '\n'], " ")
    }

    fn edit(&mut self, range: Range<usize>, text: &str) -> Range<usize> {
        let text = Self::sanitize_single_line(text);
        let inserted = self.buf.replace_range(range, &text);
        self.layout = None;
        inserted
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let key = &event.keystroke;
        let ctrl_or_cmd = key.modifiers.control || key.modifiers.platform;
        if self.buf.marked.is_some() && key_blocked_during_ime(ctrl_or_cmd, key.key.as_str()) {
            cx.stop_propagation();
            return;
        }
        let selection = self.buf.selected();
        let mut changed = false;
        match (ctrl_or_cmd, key.key.as_str()) {
            (true, "a") => self.buf.select_all(),
            (true, "v") => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let sanitized = Self::sanitize_single_line(&text);
                    if !selection.is_empty() || !sanitized.is_empty() {
                        self.edit(selection, &sanitized);
                        changed = true;
                    }
                }
            }
            (true, "c" | "x") => {
                if !selection.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.buf.text[selection.clone()].to_owned(),
                    ));
                    if key.key == "x" {
                        self.edit(selection, "");
                        changed = true;
                    }
                }
            }
            (_, "enter") if key.modifiers.shift => cx.emit(SubmittedReverse),
            (_, "enter") => cx.emit(Submitted),
            (_, "escape") => cx.emit(Cancelled),
            (_, "backspace") => {
                let range = if selection.is_empty() {
                    self.buf.prev_grapheme(self.buf.cursor)..self.buf.cursor
                } else {
                    selection
                };
                if !range.is_empty() {
                    self.edit(range, "");
                    changed = true;
                }
            }
            (_, "delete") => {
                let range = if selection.is_empty() {
                    self.buf.cursor..self.buf.next_grapheme(self.buf.cursor)
                } else {
                    selection
                };
                if !range.is_empty() {
                    self.edit(range, "");
                    changed = true;
                }
            }
            (_, "left" | "right" | "home" | "end") if !key.modifiers.alt => {
                self.buf.cursor = match key.key.as_str() {
                    "left" if !key.modifiers.shift && !selection.is_empty() => selection.start,
                    "right" if !key.modifiers.shift && !selection.is_empty() => selection.end,
                    "left" => self.buf.prev_grapheme(self.buf.cursor),
                    "right" => self.buf.next_grapheme(self.buf.cursor),
                    "home" => 0,
                    _ => self.buf.text.len(),
                };
                if !key.modifiers.shift {
                    self.buf.anchor = self.buf.cursor;
                }
            }
            _ => return,
        }
        if changed {
            cx.emit(Changed);
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        self.buf.text_for_range(range, actual)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        self.buf.selected_text_range()
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buf.marked_text_range()
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.buf.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        self.edit(self.buf.edit_range(range), text);
        cx.emit(Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let marked = self.edit(self.buf.edit_range(range), text);
        self.buf.apply_marked(marked, selected);
        cx.emit(Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some((line, bounds)) = self.layout.as_ref() {
            let range = self.buf.bytes(range);
            return Some(Bounds::from_corners(
                point(bounds.left() + line.x_for_index(range.start), bounds.top()),
                point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
            ));
        }
        self.last_bounds.map(|bounds| {
            Bounds::from_corners(
                point(bounds.left(), bounds.top()),
                point(bounds.left() + px(1.), bounds.bottom()),
            )
        })
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, bounds) = self.layout.as_ref()?;
        if self.buf.text.is_empty() {
            return Some(0);
        }
        let byte_index = TextBuffer::clamp_char_boundary(
            &self.buf.text,
            line.closest_index_for_x(position.x - bounds.left()),
        );
        Some(self.buf.utf16(byte_index))
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let text: SharedString = if self.buf.text.is_empty() {
            self.placeholder.into()
        } else {
            self.buf.text.clone().into()
        };
        let color = rgb(if self.buf.text.is_empty() {
            self.muted
        } else {
            self.ink
        });
        let cursor = self.buf.cursor;
        let selected = self.buf.selected();
        let marked = (!self.buf.text.is_empty())
            .then(|| self.buf.marked.clone())
            .flatten();
        let focus = self.focus.clone();
        let selection_color = rgb(self.selection);
        let ink = rgb(self.ink);
        div()
            .id("text-input")
            .w_full()
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|input, event: &MouseDownEvent, window, cx| {
                    input.focus(window, cx);
                    input.buf.marked = None;
                    if let Some((line, bounds)) = &input.layout {
                        input.buf.cursor = if input.buf.text.is_empty() {
                            0
                        } else {
                            TextBuffer::clamp_char_boundary(
                                &input.buf.text,
                                line.closest_index_for_x(event.position.x - bounds.left()),
                            )
                        };
                        if !event.modifiers.shift {
                            input.buf.anchor = input.buf.cursor;
                        }
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        let style = window.text_style();
                        let runs = text_runs(text.len(), marked.clone(), &style.font(), color.into());
                        let line = window.text_system().shape_line(
                            text,
                            style.font_size.to_pixels(window.rem_size()),
                            &runs,
                            None,
                        );
                        let offset =
                            (line.x_for_index(cursor) - bounds.size.width + px(3.)).max(px(0.));
                        (line, offset)
                    },
                    move |bounds, (line, offset), window, cx| {
                        let origin = point(bounds.left() - offset, bounds.top());
                        let text_bounds = Bounds::new(origin, bounds.size);
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(text_bounds, entity.clone()),
                            cx,
                        );
                        let focused = focus.is_focused(window);
                        if focused && !selected.is_empty() {
                            let left = line.x_for_index(selected.start);
                            let right = line.x_for_index(selected.end);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(origin.x + left, origin.y),
                                    size(right - left, bounds.size.height),
                                ),
                                selection_color,
                            ));
                        }
                        let _ = line.paint(
                            origin,
                            bounds.size.height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                        if focused && selected.is_empty() {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(origin.x + line.x_for_index(cursor), origin.y + px(3.)),
                                    size(px(1.), bounds.size.height - px(6.)),
                                ),
                                ink,
                            ));
                        }
                        entity.update(cx, |input, _| {
                            input.layout = Some((line, text_bounds));
                            input.last_bounds = Some(text_bounds);
                        });
                    },
                )
                .w_full()
                .h(self.height),
            )
    }
}

pub(super) fn key_blocked_during_ime(ctrl_or_cmd: bool, key: &str) -> bool {
    matches!(
        key,
        "enter" | "escape" | "backspace" | "delete" | "left" | "right" | "up" | "down" | "home" | "end"
    ) || (ctrl_or_cmd && matches!(key, "a" | "c" | "x" | "v"))
}

pub(super) fn text_runs(
    text_len: usize,
    marked: Option<Range<usize>>,
    font: &Font,
    color: Hsla,
) -> Vec<TextRun> {
    let make_run = |len: usize, underlined: bool| TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: underlined.then_some(UnderlineStyle {
            color: Some(color),
            thickness: px(1.),
            wavy: false,
        }),
        strikethrough: None,
    };
    let Some(range) = marked else {
        return vec![make_run(text_len, false)];
    };
    let start = range.start.min(text_len);
    let end = range.end.clamp(start, text_len);
    if start == end {
        return vec![make_run(text_len, false)];
    }
    let mut runs = Vec::with_capacity(3);
    if start > 0 {
        runs.push(make_run(start, false));
    }
    runs.push(make_run(end - start, true));
    if end < text_len {
        runs.push(make_run(text_len - end, false));
    }
    runs
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::{TextBuffer, TextInput, key_blocked_during_ime, text_runs};

    #[test]
    fn normalizes_inverted_and_out_of_bounds_utf16_ranges() {
        let text = "a中😀b";
        let reversed = TextBuffer::bytes_in(text, Range { start: 4, end: 1 });
        assert_eq!(&text[reversed], "中😀");
        let past_end = TextBuffer::bytes_in(text, Range { start: 99, end: 2 });
        assert_eq!(&text[past_end], "😀b");
    }

    #[test]
    fn clamps_indices_to_valid_utf8_boundaries() {
        let text = "中a";
        assert_eq!(TextBuffer::clamp_char_boundary(text, 0), 0);
        assert_eq!(TextBuffer::clamp_char_boundary(text, 1), 0);
        assert_eq!(TextBuffer::clamp_char_boundary(text, 2), 0);
        assert_eq!(TextBuffer::clamp_char_boundary(text, 3), 3);
        assert_eq!(TextBuffer::clamp_char_boundary(text, 99), 4);
    }

    #[test]
    fn sanitize_single_line_replaces_newlines_with_spaces() {
        assert_eq!(TextInput::sanitize_single_line("a\r\nb\nc"), "a  b c");
    }

    #[test]
    fn text_runs_underlines_only_marked_ime_span() {
        let font = gpui::font("Segoe UI");
        let color = gpui::black();
        let runs = text_runs(10, Some(2..7), &font, color);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].len, 2);
        assert!(runs[0].underline.is_none());
        assert_eq!(runs[1].len, 5);
        assert!(runs[1].underline.is_some());
        assert_eq!(runs[2].len, 3);
        assert!(runs[2].underline.is_none());
    }

    #[test]
    fn key_blocked_during_ime_guards_editing_and_navigation() {
        for key in ["enter", "escape", "backspace", "delete", "left", "right", "home", "end"] {
            assert!(key_blocked_during_ime(false, key));
        }
        assert!(key_blocked_during_ime(true, "a"));
        assert!(key_blocked_during_ime(true, "v"));
        assert!(!key_blocked_during_ime(false, "a"));
    }
}
