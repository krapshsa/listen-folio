use super::text_input::{TextBuffer, key_blocked_during_ime, text_runs};
use gpui::{prelude::*, *};
use std::ops::Range;

const MAX_TEXT_AREA_BYTES: usize = 512 * 1024;
const LINE_HEIGHT: Pixels = px(20.);
const TEXT_AREA_HEIGHT: Pixels = px(140.);
const WHEEL_LINE_PX: f32 = 24.;

pub(super) struct Cancelled;

struct ShapedParagraph {
    byte_start: usize,
    byte_len: usize,
    y_top: Pixels,
    height: Pixels,
    line: WrappedLine,
}

struct TextAreaLayout {
    paragraphs: Vec<ShapedParagraph>,
    content_height: Pixels,
    viewport_bounds: Bounds<Pixels>,
    scroll_y: Pixels,
}

pub(super) struct TextArea {
    focus: FocusHandle,
    buf: TextBuffer,
    placeholder: &'static str,
    dragging: bool,
    scroll_y: Pixels,
    ensure_cursor_visible: bool,
    layout: Option<TextAreaLayout>,
    last_bounds: Option<Bounds<Pixels>>,
    ink: u32,
    muted: u32,
    selection: u32,
}

impl EventEmitter<Cancelled> for TextArea {}

impl TextArea {
    pub(super) fn with_placeholder(
        placeholder: &'static str,
        palette: super::theme::Palette,
        cx: &gpui::App,
    ) -> Self {
        Self {
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            buf: TextBuffer::default(),
            placeholder,
            dragging: false,
            scroll_y: px(0.),
            ensure_cursor_visible: false,
            layout: None,
            last_bounds: None,
            ink: palette.ink,
            muted: palette.muted,
            selection: palette.highlight,
        }
    }

    pub(super) fn set_placeholder(&mut self, placeholder: &'static str, cx: &mut Context<Self>) {
        self.placeholder = placeholder;
        cx.notify();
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

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub(super) fn text(&self) -> &str {
        &self.buf.text
    }

    pub(super) fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buf.clear();
        let normalized = normalize_multiline(text);
        let bounded = truncate_to_char_boundary(&normalized, MAX_TEXT_AREA_BYTES);
        self.buf.text.push_str(bounded);
        self.buf.cursor = self.buf.text.len();
        self.buf.anchor = self.buf.cursor;
        self.scroll_y = px(0.);
        self.ensure_cursor_visible = false;
        self.layout = None;
        cx.notify();
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.buf.clear();
        self.dragging = false;
        self.scroll_y = px(0.);
        self.ensure_cursor_visible = false;
        self.layout = None;
        cx.notify();
    }

    fn edit(&mut self, range: Range<usize>, raw_insert: &str) -> Range<usize> {
        let normalized = normalize_multiline(raw_insert);
        let kept_len = self.buf.text.len().saturating_sub(range.len());
        let allowed = MAX_TEXT_AREA_BYTES.saturating_sub(kept_len);
        let insert = truncate_to_char_boundary(&normalized, allowed);
        let inserted = self.buf.replace_range(range, insert);
        self.layout = None;
        self.ensure_cursor_visible = true;
        inserted
    }

    fn line_start(&self, offset: usize) -> usize {
        self.buf.text[..offset].rfind('\n').map_or(0, |pos| pos + 1)
    }

    fn line_end(&self, offset: usize) -> usize {
        self.buf.text[offset..]
            .find('\n')
            .map_or(self.buf.text.len(), |rel| offset + rel)
    }

    fn move_vertical(&self, delta_lines: isize) -> usize {
        let Some(layout) = &self.layout else {
            return self.buf.cursor;
        };
        if self.buf.text.is_empty() {
            return 0;
        }
        let Some(pos) = position_for_byte_index(&layout.paragraphs, self.buf.cursor) else {
            return self.buf.cursor;
        };
        let target_y = (pos.y + LINE_HEIGHT * (delta_lines as f32) + LINE_HEIGHT * 0.5)
            .clamp(px(0.), (layout.content_height - px(1.)).max(px(0.)));
        index_for_content_point(&self.buf.text, &layout.paragraphs, point(pos.x, target_y))
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let ctrl_or_cmd = key.modifiers.control || key.modifiers.platform;
        if self.buf.marked.is_some() && key_blocked_during_ime(ctrl_or_cmd, key.key.as_str()) {
            cx.stop_propagation();
            return;
        }
        let selection = self.buf.selected();
        match (ctrl_or_cmd, key.key.as_str()) {
            (true, "a") => self.buf.select_all(),
            (true, "v") => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.edit(selection, &text);
                }
            }
            (true, "c" | "x") => {
                if !selection.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.buf.text[selection.clone()].to_owned(),
                    ));
                    if key.key == "x" {
                        self.edit(selection, "");
                    }
                }
            }
            (_, "enter") => {
                self.edit(selection, "\n");
            }
            (_, "escape") => cx.emit(Cancelled),
            (_, "backspace") => {
                let range = if selection.is_empty() {
                    self.buf.prev_grapheme(self.buf.cursor)..self.buf.cursor
                } else {
                    selection
                };
                self.edit(range, "");
            }
            (_, "delete") => {
                let range = if selection.is_empty() {
                    self.buf.cursor..self.buf.next_grapheme(self.buf.cursor)
                } else {
                    selection
                };
                self.edit(range, "");
            }
            (_, "left" | "right" | "up" | "down" | "home" | "end") if !key.modifiers.alt => {
                self.buf.cursor = match key.key.as_str() {
                    "left" if !key.modifiers.shift && !selection.is_empty() => selection.start,
                    "right" if !key.modifiers.shift && !selection.is_empty() => selection.end,
                    "left" => self.buf.prev_grapheme(self.buf.cursor),
                    "right" => self.buf.next_grapheme(self.buf.cursor),
                    "up" => self.move_vertical(-1),
                    "down" => self.move_vertical(1),
                    "home" => self.line_start(self.buf.cursor),
                    _ => self.line_end(self.buf.cursor),
                };
                if !key.modifiers.shift {
                    self.buf.anchor = self.buf.cursor;
                }
                self.ensure_cursor_visible = true;
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn index_for_window_point(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        if self.buf.text.is_empty() {
            return Some(0);
        }
        let local = point(
            position.x - layout.viewport_bounds.left(),
            position.y - layout.viewport_bounds.top() + layout.scroll_y,
        );
        Some(index_for_content_point(&self.buf.text, &layout.paragraphs, local))
    }
}

impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        Some(self.buf.text_for_range(range, actual))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(self.buf.selected_text_range())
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
        self.edit(self.buf.edit_range(range), text);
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
        let marked = self.edit(self.buf.edit_range(range), text);
        self.buf.apply_marked(marked, selected);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(layout) = self.layout.as_ref() {
            let bytes = self.buf.bytes(range);
            if let Some(pos) = position_for_byte_index(&layout.paragraphs, bytes.start) {
                let top_left = point(
                    layout.viewport_bounds.left() + pos.x,
                    layout.viewport_bounds.top() + pos.y - layout.scroll_y,
                );
                return Some(Bounds::new(top_left, size(px(1.), LINE_HEIGHT)));
            }
        }
        self.last_bounds.map(|bounds| {
            Bounds::new(
                point(bounds.left(), bounds.top()),
                size(px(1.), LINE_HEIGHT),
            )
        })
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let byte_index = self.index_for_window_point(position)?;
        Some(self.buf.utf16(byte_index))
    }
}

impl Render for TextArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let is_empty = self.buf.text.is_empty();
        let display_text: SharedString = if is_empty {
            self.placeholder.into()
        } else {
            self.buf.text.clone().into()
        };
        let color = rgb(if is_empty { self.muted } else { self.ink });
        let cursor = self.buf.cursor;
        let selected = self.buf.selected();
        let marked = (!is_empty).then(|| self.buf.marked.clone()).flatten();
        let focus = self.focus.clone();
        let selection_color = rgb(self.selection);
        let ink = rgb(self.ink);
        let scroll_y = self.scroll_y;
        let ensure_cursor_visible = self.ensure_cursor_visible;

        div()
            .id("text-area")
            .w_full()
            .h(TEXT_AREA_HEIGHT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key))
            .on_scroll(cx.listener(|area, event: &ScrollEvent, _, cx| {
                let Some(layout) = &area.layout else {
                    return;
                };
                let max_scroll =
                    (layout.content_height - layout.viewport_bounds.size.height).max(px(0.));
                if max_scroll <= px(0.) {
                    return;
                }
                let delta_y = match event.delta {
                    ScrollDelta::Pixels(delta) => delta.y,
                    ScrollDelta::Lines(delta) => px(delta.y * WHEEL_LINE_PX),
                };
                let next = (area.scroll_y - delta_y).clamp(px(0.), max_scroll);
                if next != area.scroll_y {
                    area.scroll_y = next;
                    area.ensure_cursor_visible = false;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|area, event: &MouseDownEvent, window, cx| {
                    area.focus(window, cx);
                    area.buf.marked = None;
                    area.dragging = true;
                    if let Some(index) = area.index_for_window_point(event.position) {
                        area.buf.cursor = index;
                        if !event.modifiers.shift {
                            area.buf.anchor = index;
                        }
                        area.ensure_cursor_visible = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|area, event: &MouseMoveEvent, _, cx| {
                if !area.dragging {
                    return;
                }
                if !event.dragging() {
                    area.dragging = false;
                    return;
                }
                if let Some(index) = area.index_for_window_point(event.position)
                    && index != area.buf.cursor
                {
                    area.buf.cursor = index;
                    area.ensure_cursor_visible = true;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|area, _: &MouseUpEvent, _, _| {
                    area.dragging = false;
                }),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        let style = window.text_style();
                        let font_size = style.font_size.to_pixels(window.rem_size());
                        let wrap_width = (bounds.size.width - px(4.)).max(px(40.));
                        let runs = text_runs(
                            display_text.len(),
                            marked.clone(),
                            &style.font(),
                            color.into(),
                        );
                        let shaped = window
                            .text_system()
                            .shape_text(
                                display_text,
                                font_size,
                                &runs,
                                Some(wrap_width),
                                None,
                            )
                            .unwrap_or_default();

                        let mut paragraphs = Vec::with_capacity(shaped.len());
                        let mut byte_offset = 0usize;
                        let mut y = px(0.);
                        for line in shaped {
                            let byte_len = line.len();
                            let h = line.size(LINE_HEIGHT).height.max(LINE_HEIGHT);
                            paragraphs.push(ShapedParagraph {
                                byte_start: byte_offset,
                                byte_len,
                                y_top: y,
                                height: h,
                                line,
                            });
                            // Advance past the `\n` separator between logical lines.
                            byte_offset = byte_offset.saturating_add(byte_len).saturating_add(1);
                            y += h;
                        }
                        let content_height = y.max(LINE_HEIGHT);
                        (paragraphs, content_height)
                    },
                    move |bounds, (paragraphs, content_height), window, cx| {
                        let max_scroll = (content_height - bounds.size.height).max(px(0.));
                        let mut active_scroll = scroll_y.clamp(px(0.), max_scroll);
                        if ensure_cursor_visible
                            && !is_empty
                            && let Some(caret) = position_for_byte_index(&paragraphs, cursor)
                        {
                            if caret.y < active_scroll {
                                active_scroll = caret.y;
                            } else if caret.y + LINE_HEIGHT > active_scroll + bounds.size.height {
                                active_scroll = (caret.y + LINE_HEIGHT - bounds.size.height)
                                    .clamp(px(0.), max_scroll);
                            }
                        }

                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );

                        let focused = focus.is_focused(window);
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            if focused && !is_empty && !selected.is_empty() {
                                paint_selection(
                                    &paragraphs,
                                    &selected,
                                    bounds,
                                    active_scroll,
                                    selection_color,
                                    window,
                                );
                            }

                            for para in &paragraphs {
                                let top = bounds.top() + para.y_top - active_scroll;
                                if top + para.height < bounds.top() || top > bounds.bottom() {
                                    continue;
                                }
                                let _ = para.line.paint(
                                    point(bounds.left(), top),
                                    LINE_HEIGHT,
                                    TextAlign::Left,
                                    Some(Bounds::new(
                                        point(bounds.left(), top),
                                        size(bounds.size.width, para.height),
                                    )),
                                    window,
                                    cx,
                                );
                            }

                            if focused && selected.is_empty() {
                                let caret = if is_empty {
                                    point(px(0.), px(0.))
                                } else {
                                    position_for_byte_index(&paragraphs, cursor)
                                        .unwrap_or_else(|| point(px(0.), px(0.)))
                                };
                                let caret_top = bounds.top() + caret.y - active_scroll + px(2.);
                                if caret_top + LINE_HEIGHT >= bounds.top()
                                    && caret_top <= bounds.bottom()
                                {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(bounds.left() + caret.x, caret_top),
                                            size(px(1.25), LINE_HEIGHT - px(4.)),
                                        ),
                                        ink,
                                    ));
                                }
                            }
                        });

                        entity.update(cx, |area, _| {
                            area.scroll_y = active_scroll;
                            area.ensure_cursor_visible = false;
                            area.last_bounds = Some(bounds);
                            area.layout = Some(TextAreaLayout {
                                paragraphs,
                                content_height,
                                viewport_bounds: bounds,
                                scroll_y: active_scroll,
                            });
                        });
                    },
                )
                .w_full()
                .h_full(),
            )
    }
}

fn normalize_multiline(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn truncate_to_char_boundary(text: &str, max_bytes: usize) -> &str {
    &text[..TextBuffer::clamp_char_boundary(text, max_bytes)]
}

fn position_for_byte_index(paragraphs: &[ShapedParagraph], index: usize) -> Option<Point<Pixels>> {
    for para in paragraphs {
        let para_end = para.byte_start + para.byte_len;
        if index <= para_end {
            let local = index.saturating_sub(para.byte_start).min(para.byte_len);
            let rel = para
                .line
                .position_for_index(local, LINE_HEIGHT)
                .unwrap_or_else(|| point(px(0.), px(0.)));
            return Some(point(rel.x, para.y_top + rel.y));
        }
    }
    let last = paragraphs.last()?;
    let rel = last
        .line
        .position_for_index(last.byte_len, LINE_HEIGHT)
        .unwrap_or_else(|| point(px(0.), px(0.)));
    Some(point(rel.x, last.y_top + rel.y))
}

fn index_for_content_point(
    text: &str,
    paragraphs: &[ShapedParagraph],
    local: Point<Pixels>,
) -> usize {
    if text.is_empty() {
        return 0;
    }
    let Some(last) = paragraphs.last() else {
        return 0;
    };
    let para = paragraphs
        .iter()
        .find(|p| local.y < p.y_top + p.height)
        .unwrap_or(last);
    let rel_pos = point(
        local.x.max(px(0.)),
        (local.y - para.y_top).clamp(px(0.), (para.height - px(1.)).max(px(0.))),
    );
    let local_ix = match para.line.closest_index_for_position(rel_pos, LINE_HEIGHT) {
        Ok(ix) | Err(ix) => ix,
    };
    TextBuffer::clamp_char_boundary(text, para.byte_start.saturating_add(local_ix))
}

fn paint_selection(
    paragraphs: &[ShapedParagraph],
    selected: &Range<usize>,
    bounds: Bounds<Pixels>,
    scroll_y: Pixels,
    color: Rgba,
    window: &mut Window,
) {
    for para in paragraphs {
        let para_start = para.byte_start;
        let para_end = para.byte_start + para.byte_len;
        if selected.end < para_start || selected.start > para_end {
            continue;
        }
        let sel_start = selected.start.saturating_sub(para_start).min(para.byte_len);
        let sel_end = selected.end.saturating_sub(para_start).min(para.byte_len);
        let p_start = para
            .line
            .position_for_index(sel_start, LINE_HEIGHT)
            .unwrap_or_else(|| point(px(0.), px(0.)));
        let p_end = para
            .line
            .position_for_index(sel_end, LINE_HEIGHT)
            .unwrap_or_else(|| point(px(0.), px(0.)));
        let start_row = (p_start.y / LINE_HEIGHT).floor().max(0.) as usize;
        let end_row = (p_end.y / LINE_HEIGHT).floor().max(0.) as usize;
        for row in start_row..=end_row {
            let row_y = bounds.top() + para.y_top + LINE_HEIGHT * (row as f32) - scroll_y;
            if row_y + LINE_HEIGHT < bounds.top() || row_y > bounds.bottom() {
                continue;
            }
            let left = if row == start_row { p_start.x } else { px(0.) };
            let right = if row == end_row {
                if selected.end > para_end && sel_end == para.byte_len {
                    (p_end.x + px(6.)).min(bounds.size.width)
                } else {
                    p_end.x
                }
            } else {
                bounds.size.width
            };
            if right > left {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.left() + left, row_y),
                        size(right - left, LINE_HEIGHT),
                    ),
                    color,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_multiline, truncate_to_char_boundary};

    #[test]
    fn normalizes_line_endings_and_truncates_on_utf8_boundaries() {
        assert_eq!(normalize_multiline("a\r\nb\rc\n"), "a\nb\nc\n");
        let text = "中文測試";
        assert_eq!(truncate_to_char_boundary(text, 7), "中文");
        assert_eq!(truncate_to_char_boundary(text, 6), "中文");
    }
}
