use gpui::{prelude::*, *};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct Submitted;
pub(super) struct Cancelled;

pub(super) struct TextInput {
    focus: FocusHandle,
    text: String,
    placeholder: &'static str,
    read_only: bool,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    layout: Option<(ShapedLine, Bounds<Pixels>)>,
    ink: u32,
    muted: u32,
    selection: u32,
    height: Pixels,
}

impl EventEmitter<Submitted> for TextInput {}
impl EventEmitter<Cancelled> for TextInput {}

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
            text: String::new(),
            placeholder,
            read_only: false,
            anchor: 0,
            cursor: 0,
            marked: None,
            layout: None,
            ink: palette.ink,
            muted: palette.muted,
            selection: palette.highlight,
            height: px(22.),
        }
    }

    pub(super) fn set_height(&mut self, height: Pixels) {
        self.height = height;
    }

    pub(super) fn focus(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    pub(super) fn with_tab_stop(mut self) -> Self {
        self.focus = self.focus.tab_index(0).tab_stop(true);
        self
    }

    pub(super) fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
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
        &self.text
    }

    pub(super) fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.text.clear();
        self.anchor = 0;
        self.cursor = 0;
        self.marked = None;
        self.layout = None;
        cx.notify();
    }

    pub(super) fn edit_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.clear(cx);
        self.text.push_str(&Self::sanitize_single_line(text));
        self.cursor = self.text.len();
        self.anchor = self.cursor;
    }

    fn sanitize_single_line(text: &str) -> String {
        text.replace(['\r', '\n'], " ")
    }

    fn selected(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn edit(&mut self, range: Range<usize>, text: &str) -> Range<usize> {
        let text = Self::sanitize_single_line(text);
        let start = range.start;
        self.text.replace_range(range, &text);
        let end = start + text.len();
        self.anchor = end;
        self.cursor = end;
        self.marked = None;
        self.layout = None;
        start..end
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let key = &event.keystroke;
        let selection = self.selected();
        let before = || {
            self.text
                .grapheme_indices(true)
                .rev()
                .find_map(|(index, _)| (index < self.cursor).then_some(index))
                .unwrap_or(0)
        };
        let after = || {
            self.text
                .grapheme_indices(true)
                .find_map(|(index, _)| (index > self.cursor).then_some(index))
                .unwrap_or(self.text.len())
        };
        match (
            key.modifiers.control || key.modifiers.platform,
            key.key.as_str(),
        ) {
            (true, "a") => self.select_all(),
            (true, "v") => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.edit(selection, &text);
                }
            }
            (true, "c" | "x") => {
                if !selection.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.text[selection.clone()].to_owned(),
                    ));
                    if key.key == "x" {
                        self.edit(selection, "");
                    }
                }
            }
            (_, "enter") => {
                if self.marked.is_some() {
                    cx.stop_propagation();
                    return;
                }
                cx.emit(Submitted);
            }
            (_, "escape") => {
                if self.marked.is_some() {
                    cx.stop_propagation();
                    return;
                }
                cx.emit(Cancelled);
            }
            (_, "backspace") => {
                let range = if selection.is_empty() {
                    before()..self.cursor
                } else {
                    selection
                };
                self.edit(range, "");
            }
            (_, "delete") => {
                let range = if selection.is_empty() {
                    self.cursor..after()
                } else {
                    selection
                };
                self.edit(range, "");
            }
            (_, "left" | "right" | "home" | "end") if !key.modifiers.alt => {
                self.cursor = match key.key.as_str() {
                    "left" if !key.modifiers.shift && !selection.is_empty() => selection.start,
                    "right" if !key.modifiers.shift && !selection.is_empty() => selection.end,
                    "left" => before(),
                    "right" => after(),
                    "home" => 0,
                    _ => self.text.len(),
                };
                if !key.modifiers.shift {
                    self.anchor = self.cursor;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn utf16(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }

    fn byte_offset(text: &str, units: usize) -> usize {
        let mut count = 0;
        for (index, ch) in text.char_indices() {
            if count >= units {
                return index;
            }
            count += ch.len_utf16();
        }
        text.len()
    }

    fn clamp_char_boundary(text: &str, index: usize) -> usize {
        let mut bounded = index.min(text.len());
        while bounded > 0 && !text.is_char_boundary(bounded) {
            bounded -= 1;
        }
        bounded
    }

    fn bytes_in(text: &str, range: Range<usize>) -> Range<usize> {
        let (start, end) = if range.start <= range.end {
            (range.start, range.end)
        } else {
            (range.end, range.start)
        };
        Self::byte_offset(text, start)..Self::byte_offset(text, end)
    }

    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        Self::bytes_in(&self.text, range)
    }

    fn edit_range(&self, utf16: Option<Range<usize>>) -> Range<usize> {
        utf16
            .map(|range| self.bytes(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selected())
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
        let bytes = self.bytes(range);
        *actual = Some(self.utf16(bytes.start)..self.utf16(bytes.end));
        Some(self.text[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.selected();
        Some(UTF16Selection {
            range: self.utf16(range.start)..self.utf16(range.end),
            reversed: self.cursor < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|range| self.utf16(range.start)..self.utf16(range.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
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
        self.edit(self.edit_range(range), text);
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
        let marked = self.edit(self.edit_range(range), text);
        if let Some(selection) = selected {
            let inserted = &self.text[marked.clone()];
            self.anchor = marked.start + Self::byte_offset(inserted, selection.start);
            self.cursor = marked.start + Self::byte_offset(inserted, selection.end);
        }
        self.marked = (!marked.is_empty()).then_some(marked);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, bounds) = self.layout.as_ref()?;
        let range = self.bytes(range);
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start), bounds.top()),
            point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, bounds) = self.layout.as_ref()?;
        if self.text.is_empty() {
            return Some(0);
        }
        let byte_index =
            Self::clamp_char_boundary(&self.text, line.closest_index_for_x(position.x - bounds.left()));
        Some(self.utf16(byte_index))
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let text: SharedString = if self.text.is_empty() {
            self.placeholder.into()
        } else {
            self.text.clone().into()
        };
        let color = rgb(if self.text.is_empty() {
            self.muted
        } else {
            self.ink
        });
        let cursor = self.cursor;
        let selected = self.selected();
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
                    input.focus(window);
                    input.marked = None;
                    if let Some((line, bounds)) = &input.layout {
                        input.cursor = if input.text.is_empty() {
                            0
                        } else {
                            Self::clamp_char_boundary(
                                &input.text,
                                line.closest_index_for_x(event.position.x - bounds.left()),
                            )
                        };
                        if !event.modifiers.shift {
                            input.anchor = input.cursor;
                        }
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        let style = window.text_style();
                        let runs = [TextRun {
                            len: text.len(),
                            font: style.font(),
                            color: color.into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }];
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
                        let _ = line.paint(origin, bounds.size.height, window, cx);
                        if focused && selected.is_empty() {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(origin.x + line.x_for_index(cursor), origin.y + px(3.)),
                                    size(px(1.), bounds.size.height - px(6.)),
                                ),
                                ink,
                            ));
                        }
                        entity.update(cx, |input, _| input.layout = Some((line, text_bounds)));
                    },
                )
                .w_full()
                .h(self.height),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::TextInput;

    #[test]
    fn normalizes_inverted_and_out_of_bounds_utf16_ranges() {
        let text = "a中😀b";
        let reversed = TextInput::bytes_in(text, Range { start: 4, end: 1 });
        assert_eq!(&text[reversed], "中😀");
        let past_end = TextInput::bytes_in(text, Range { start: 99, end: 2 });
        assert_eq!(&text[past_end], "😀b");
    }

    #[test]
    fn clamps_indices_to_valid_utf8_boundaries() {
        let text = "中a";
        assert_eq!(TextInput::clamp_char_boundary(text, 0), 0);
        assert_eq!(TextInput::clamp_char_boundary(text, 1), 0);
        assert_eq!(TextInput::clamp_char_boundary(text, 2), 0);
        assert_eq!(TextInput::clamp_char_boundary(text, 3), 3);
        assert_eq!(TextInput::clamp_char_boundary(text, 99), 4);
    }

    #[test]
    fn sanitize_single_line_replaces_newlines_with_spaces() {
        assert_eq!(TextInput::sanitize_single_line("a\r\nb\nc"), "a  b c");
    }
}
