use super::{document_width, timestamp, word_edit};
use crate::app::{
    Document, WordEdit, WordEditExpand, WordMenu, Workspace,
    document::{SubtitleCue, WordSpan, column_at},
    theme::Palette,
    vocabulary::Card as VocabularyCard,
};
use gpui::{prelude::*, *};
use std::{ops::Range, sync::Arc, time::Duration};

pub(super) struct TranscriptRow {
    pub document: Arc<Document>,
    pub workspace: WeakEntity<Workspace>,
    pub palette: Palette,
    pub row: usize,
}

pub(super) struct SubtitleOverlay {
    pub document: Arc<Document>,
    pub workspace: WeakEntity<Workspace>,
    pub cue: SubtitleCue,
}

#[derive(Clone, Copy)]
struct WordTextStyle {
    text_size: Pixels,
    line_height: Pixels,
    text_color: Option<u32>,
    highlight_ink: u32,
    highlight_bg: u32,
    search_match_bg: u32,
    search_active_bg: u32,
    search_active_ink: u32,
    review_color: u32,
    vocabulary_number: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SearchHighlight {
    range: Range<usize>,
    active: bool,
}

struct VocabularyMark {
    range: Range<usize>,
    number: usize,
    show_number: bool,
    underline: bool,
}

struct InteractiveWordText {
    id: ElementId,
    document: Arc<Document>,
    workspace: WeakEntity<Workspace>,
    row: usize,
    column_offset: usize,
    text: SharedString,
    word_ranges: Arc<[Range<usize>]>,
    marks: Vec<VocabularyMark>,
    search_highlights: Vec<SearchHighlight>,
    style: WordTextStyle,
}

impl TranscriptRow {
    pub fn render(
        self,
        active_column: Option<usize>,
        cx: &App,
        editing: Option<WordEdit>,
        phrase_preview: Option<WordSpan>,
        phrase_anchor_column: Option<usize>,
    ) -> impl IntoElement {
        let Some(segment) = self.document.transcript.segments.get(self.row) else {
            return document_width().id(("transcript-row", self.row));
        };
        let start = segment.start;
        document_width().id(("transcript-row", self.row)).child(
            div()
                .flex()
                .items_start()
                .gap_4()
                .py_3()
                .border_t_1()
                .border_color(rgb(self.palette.line))
                .child(self.timestamp_button(start))
                .child(self.paragraph(
                    active_column,
                    editing,
                    phrase_preview,
                    phrase_anchor_column,
                    cx,
                )),
        )
    }

    fn timestamp_button(&self, start: Duration) -> Stateful<Div> {
        let workspace = self.workspace.clone();
        let palette = self.palette;
        div()
            .id(("segment", self.row))
            .w(px(56.))
            .flex_shrink_0()
            .py_1()
            .rounded_md()
            .text_center()
            .text_size(px(12.))
            .text_color(rgb(palette.muted))
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(palette.hover)))
            .on_click(move |_, _, cx| {
                let _ = workspace.update(cx, |view, cx| view.play(Some(start), cx));
            })
            .child(timestamp(start))
    }

    fn paragraph(
        self,
        active_column: Option<usize>,
        editing: Option<WordEdit>,
        phrase_preview: Option<WordSpan>,
        phrase_anchor_column: Option<usize>,
        cx: &App,
    ) -> Stateful<Div> {
        let (text, word_ranges) = {
            let Some(paragraph) = self.document.paragraphs.get(self.row) else {
                return div().id(("paragraph", self.row));
            };
            (
                paragraph.text.clone(),
                Arc::clone(&paragraph.word_ranges),
            )
        };
        let (marks, search_highlights) = self
            .workspace
            .read_with(cx, |view, _| {
                let marks = lookup_marks_for(&view.vocabulary, self.row, 0, &word_ranges);
                let (base_index, row_matches) = view.transcript_search.row_matches(self.row);
                let active_index = view.transcript_search.active_index();
                let search_highlights = row_matches
                    .iter()
                    .enumerate()
                    .map(|(offset, matched)| SearchHighlight {
                        range: matched.range.clone(),
                        active: active_index == Some(base_index + offset),
                    })
                    .collect();
                (marks, search_highlights)
            })
            .unwrap_or_default();
        InteractiveWordText {
            id: ("paragraph", self.row).into(),
            document: self.document,
            workspace: self.workspace,
            row: self.row,
            column_offset: 0,
            text,
            word_ranges,
            marks,
            search_highlights,
            style: WordTextStyle {
                text_size: px(16.),
                line_height: px(26.),
                text_color: None,
                highlight_ink: self.palette.ink,
                highlight_bg: self.palette.highlight,
                search_match_bg: self.palette.search_match,
                search_active_bg: self.palette.search_active,
                search_active_ink: self.palette.search_active_ink,
                review_color: self.palette.review,
                vocabulary_number: self.palette.vocabulary_number,
            },
        }
        .render(active_column, editing, phrase_preview, phrase_anchor_column)
        .flex_1()
        .min_w_0()
    }
}

impl SubtitleOverlay {
    pub fn render(
        self,
        active_word: Option<(usize, usize)>,
        editing: Option<WordEdit>,
        phrase_preview: Option<WordSpan>,
        phrase_anchor_column: Option<usize>,
        vocabulary: &[VocabularyCard],
    ) -> Stateful<Div> {
        let active_column = active_word
            .filter(|(row, _)| *row == self.cue.row)
            .map(|(_, column)| column);
        let word_ranges = Arc::clone(&self.cue.word_ranges);
        let marks = lookup_marks_for(
            vocabulary,
            self.cue.row,
            self.cue.column_offset,
            &word_ranges,
        );
        InteractiveWordText {
            id: "subtitle-cue".into(),
            document: self.document,
            workspace: self.workspace,
            row: self.cue.row,
            column_offset: self.cue.column_offset,
            text: self.cue.text,
            word_ranges,
            marks,
            search_highlights: Vec::new(),
            style: WordTextStyle {
                text_size: px(18.),
                line_height: px(28.),
                text_color: Some(Palette::CAPTION_INK),
                highlight_ink: Palette::CAPTION_HIGHLIGHT_INK,
                highlight_bg: Palette::CAPTION_HIGHLIGHT_BG,
                search_match_bg: Palette::CAPTION_HIGHLIGHT_BG,
                search_active_bg: Palette::CAPTION_HIGHLIGHT_BG,
                search_active_ink: Palette::CAPTION_HIGHLIGHT_INK,
                review_color: Palette::CAPTION_REVIEW,
                vocabulary_number: Palette::CAPTION_VOCABULARY_NUMBER,
            },
        }
        .render(active_column, editing, phrase_preview, phrase_anchor_column)
    }
}

fn span_byte_range(
    span: WordSpan,
    row: usize,
    column_offset: usize,
    word_ranges: &[Range<usize>],
) -> Option<Range<usize>> {
    let block_end = column_offset + word_ranges.len().checked_sub(1)?;
    if span.row != row || span.end_column < column_offset || span.start_column > block_end {
        return None;
    }
    let local_start = span.start_column.saturating_sub(column_offset);
    let local_end = span.end_column.min(block_end) - column_offset;
    let byte_start = word_ranges.get(local_start)?.start;
    let byte_end = word_ranges.get(local_end)?.end;
    (byte_start < byte_end).then_some(byte_start..byte_end)
}

fn range_for_column(
    word_ranges: &[Range<usize>],
    column_offset: usize,
    column: usize,
) -> Option<Range<usize>> {
    column
        .checked_sub(column_offset)
        .and_then(|local| word_ranges.get(local).cloned())
}

fn lookup_mark_for_span(
    span: WordSpan,
    number: usize,
    row: usize,
    column_offset: usize,
    word_ranges: &[Range<usize>],
) -> Option<VocabularyMark> {
    let range = span_byte_range(span, row, column_offset, word_ranges)?;
    Some(VocabularyMark {
        range,
        number,
        show_number: span.start_column >= column_offset,
        underline: span.is_multi_word(),
    })
}

fn lookup_marks_for(
    vocabulary: &[VocabularyCard],
    row: usize,
    column_offset: usize,
    word_ranges: &[Range<usize>],
) -> Vec<VocabularyMark> {
    vocabulary
        .iter()
        .enumerate()
        .filter_map(|(index, card)| {
            lookup_mark_for_span(card.lookup.span(), index + 1, row, column_offset, word_ranges)
        })
        .collect()
}

fn phrase_preview_byte_range(
    text: &str,
    span: WordSpan,
    row: usize,
    column_offset: usize,
    word_ranges: &[Range<usize>],
) -> Option<Range<usize>> {
    span_byte_range(span, row, column_offset, word_ranges)
        .map(|range| core_byte_range(text, range))
}

impl InteractiveWordText {

    fn render(
        self,
        active_column: Option<usize>,
        editing: Option<WordEdit>,
        phrase_preview: Option<WordSpan>,
        phrase_anchor_column: Option<usize>,
    ) -> Stateful<Div> {
        let edit_range = editing.and_then(|edit| {
            let start = range_for_column(&self.word_ranges, self.column_offset, edit.span.start_column)?.start;
            let end = range_for_column(&self.word_ranges, self.column_offset, edit.span.end_column)?.end;
            (start < end).then(|| core_byte_range(&self.text, start..end))
        });
        let preview_range = if edit_range.is_none() {
            phrase_preview.and_then(|span| {
                phrase_preview_byte_range(
                    self.text.as_ref(),
                    span,
                    self.row,
                    self.column_offset,
                    &self.word_ranges,
                )
            })
        } else {
            None
        };
        let mut layered_highlights = Vec::new();
        let has_preview = preview_range.is_some();
        if let Some(range) = edit_range {
            layered_highlights.push((
                range,
                HighlightStyle {
                    background_color: Some(
                        Hsla::from(rgb(self.style.vocabulary_number)).opacity(0.22),
                    ),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.5),
                        color: Some(rgb(self.style.vocabulary_number).into()),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        } else if let Some(range) = preview_range {
            layered_highlights.push((
                range,
                HighlightStyle {
                    background_color: Some(
                        Hsla::from(rgb(self.style.vocabulary_number)).opacity(0.18),
                    ),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.5),
                        color: Some(rgb(self.style.vocabulary_number).into()),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        }
        for hit in &self.search_highlights {
            if hit.active {
                layered_highlights.push((
                    hit.range.clone(),
                    HighlightStyle {
                        color: Some(rgb(self.style.search_active_ink).into()),
                        background_color: Some(rgb(self.style.search_active_bg).into()),
                        ..Default::default()
                    },
                ));
            }
        }
        for hit in &self.search_highlights {
            if !hit.active {
                layered_highlights.push((
                    hit.range.clone(),
                    HighlightStyle {
                        background_color: Some(rgb(self.style.search_match_bg).into()),
                        ..Default::default()
                    },
                ));
            }
        }
        let active_covered = active_column.is_some_and(|column| {
            editing.is_some_and(|edit| {
                column >= edit.span.start_column && column <= edit.span.end_column
            }) || (has_preview
                && phrase_preview.is_some_and(|span| span.contains(self.row, column)))
        });
        if !active_covered
            && let Some(range) = active_column
                .and_then(|column| range_for_column(&self.word_ranges, self.column_offset, column))
                .map(|range| core_byte_range(&self.text, range))
        {
            layered_highlights.push((
                range,
                HighlightStyle {
                    color: Some(rgb(self.style.highlight_ink).into()),
                    background_color: Some(rgb(self.style.highlight_bg).into()),
                    ..Default::default()
                },
            ));
        }
        let highlights = merge_highlights(self.text.as_ref(), layered_highlights);
        let text = StyledText::new(self.text.clone()).with_highlights(highlights);
        let layout = text.layout().clone();
        let review = self.review_ranges();
        let phrase_anchor = phrase_anchor_column.and_then(|column| {
            let range = range_for_column(&self.word_ranges, self.column_offset, column)
                .map(|range| core_byte_range(self.text.as_ref(), range))?;
            Some(((self.row, column), range))
        });
        let marks: Vec<VocabularyMark> = self
            .marks
            .into_iter()
            .map(|mark| VocabularyMark {
                range: core_byte_range(&self.text, mark.range),
                ..mark
            })
            .collect();
        let style = self.style;
        let target = WordTarget {
            document: self.document,
            row: self.row,
            column_offset: self.column_offset,
            text: self.text,
            word_ranges: self.word_ranges,
            layout,
            workspace: self.workspace,
        };
        let left_target = target.clone();
        let right_target = target.clone();
        div()
            .id(self.id)
            .relative()
            .whitespace_normal()
            .text_size(style.text_size)
            .line_height(style.line_height)
            .when_some(style.text_color, |element, color| {
                element.text_color(rgb(color))
            })
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                left_target.begin_gesture(event, cx);
            })
            .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                right_target.begin_gesture(event, cx);
            })
            .child(text)
            .when(!review.is_empty(), |paragraph| {
                paragraph.child(review_marks(
                    target.layout.clone(),
                    target.text.clone(),
                    review,
                    style.review_color,
                ))
            })
            .when(!marks.is_empty(), |paragraph| {
                paragraph.child(vocabulary_marks(
                    target.layout.clone(),
                    target.text.clone(),
                    marks,
                    style.vocabulary_number,
                ))
            })
            .when_some(phrase_anchor, |paragraph, (card_position, range)| {
                paragraph.child(phrase_anchor_sync(
                    target.workspace.clone(),
                    Arc::clone(&target.document),
                    target.layout.clone(),
                    target.text.clone(),
                    card_position,
                    range,
                ))
            })
            .when_some(editing, |paragraph, edit| {
                paragraph.child(adjacent_word_click_events(target, edit))
            })
    }

    fn review_ranges(&self) -> Vec<Range<usize>> {
        let Some(segment) = self.document.transcript.segments.get(self.row) else {
            return Vec::new();
        };
        let Some(words) = segment.words.get(self.column_offset..) else {
            return Vec::new();
        };
        self.word_ranges
            .iter()
            .zip(words)
            .filter(|(_, word)| word.needs_review())
            .map(|(range, _)| core_byte_range(&self.text, range.clone()))
            .collect()
    }
}

#[derive(Clone)]
struct WordTarget {
    document: Arc<Document>,
    workspace: WeakEntity<Workspace>,
    row: usize,
    column_offset: usize,
    text: SharedString,
    word_ranges: Arc<[Range<usize>]>,
    layout: TextLayout,
}

impl WordTarget {
    fn column_at(&self, position: Point<Pixels>) -> Option<usize> {
        let index = self.layout.index_for_position(position).ok()?;
        column_at(&self.word_ranges, self.column_offset, index)
    }

    fn range_for_column(&self, column: usize) -> Option<Range<usize>> {
        range_for_column(&self.word_ranges, self.column_offset, column)
    }

    fn is_current(&self, view: &Workspace) -> bool {
        view.transcript
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &self.document))
    }

    fn begin_gesture(&self, event: &MouseDownEvent, cx: &mut App) {
        let position = event.position;
        let Some(column) = self.column_at(position) else {
            return;
        };
        let anchor = self.word_anchor(column, position);
        let Some(word) = self.edit_at(column, anchor) else {
            return;
        };
        let _ = self.workspace.update(cx, |view, cx| {
            if self.is_current(view) && view.editing_word.is_none() {
                view.begin_word_gesture(WordMenu { position, word }, event.button, cx);
            }
        });
    }

    fn word_anchor(&self, column: usize, fallback: Point<Pixels>) -> Point<Pixels> {
        let Some(range) = self
            .range_for_column(column)
            .map(|range| core_byte_range(self.text.as_ref(), range))
        else {
            return fallback;
        };
        let Some(first) = first_visual_segment(&self.layout, self.text.as_ref(), range) else {
            return fallback;
        };
        let x = if first.end_x > first.start.x {
            (first.start.x + first.end_x) / 2.
        } else {
            fallback.x
        };
        point(x.round(), first.start.y.round())
    }

    fn edit_at(&self, column: usize, anchor: Point<Pixels>) -> Option<WordEdit> {
        let len = self.word_ranges.len();
        if len == 0 {
            return None;
        }
        let max_column = self.column_offset + len - 1;
        if column < self.column_offset || column > max_column {
            return None;
        }
        Some(WordEdit {
            span: WordSpan::single(self.row, column),
            min_column: self.column_offset,
            max_column,
            anchor,
            line_height: self.layout.line_height(),
        })
    }
}

fn adjacent_word_click_events(target: WordTarget, edit: WordEdit) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let has_alternative = target.document.alternative_for(edit.span).is_some();
            let popover = word_edit::popover_bounds(
                edit.anchor,
                edit.line_height,
                has_alternative,
                window.viewport_size(),
            );
            let target = target.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture
                    || event.button != MouseButton::Left
                    || !bounds.contains(&event.position)
                    || popover.contains(&event.position)
                {
                    return;
                }
                let Some(column) = target.column_at(event.position) else {
                    return;
                };
                let direction = if edit.is_adjacent_left(target.row, column) {
                    Some(WordEditExpand::Previous)
                } else if edit.is_adjacent_right(target.row, column) {
                    Some(WordEditExpand::Next)
                } else {
                    None
                };
                let Some(direction) = direction else {
                    return;
                };
                let _ = target.workspace.update(cx, |view, cx| {
                    if target.is_current(view)
                        && view
                            .editing_word
                            .is_some_and(|current| current.span == edit.span)
                    {
                        view.expand_word_edit(direction, window, cx);
                        cx.stop_propagation();
                    }
                });
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct VisualSegment {
    start: Point<Pixels>,
    end_x: Pixels,
}

fn trim_range_whitespace(text: &str, range: Range<usize>) -> Range<usize> {
    let Some(slice) = text.get(range.clone()) else {
        return range;
    };
    let leading = slice.len() - slice.trim_start().len();
    let trimmed = slice[leading..].trim_end();
    (range.start + leading)..(range.start + leading + trimmed.len())
}

fn wrapped_line_intervals(boundaries: &[usize], line_len: usize) -> Vec<Range<usize>> {
    let mut intervals = Vec::with_capacity(boundaries.len() + 1);
    let mut start = 0;
    for &boundary in boundaries {
        intervals.push(start..boundary);
        start = boundary;
    }
    intervals.push(start..line_len);
    intervals
}

struct HardLineMetrics {
    hard_line_start: usize,
    line_origin: Point<Pixels>,
    wrapped: Arc<WrappedLineLayout>,
    intervals: Vec<Range<usize>>,
}

impl HardLineMetrics {
    fn for_index(layout: &TextLayout, text: &str, index: usize) -> Option<Self> {
        let hard_line_start = text
            .get(..index)
            .and_then(|prefix| prefix.rfind('\n'))
            .map_or(0, |pos| pos + 1);
        let line_origin = layout.position_for_index(hard_line_start)?;
        let wrapped = layout.line_layout_for_index(hard_line_start)?;
        let boundaries: Vec<usize> = wrapped
            .wrap_boundaries()
            .iter()
            .filter_map(|boundary| {
                wrapped
                    .unwrapped_layout
                    .runs
                    .get(boundary.run_ix)?
                    .glyphs
                    .get(boundary.glyph_ix)
                    .map(|glyph| glyph.index)
            })
            .collect();
        let intervals = wrapped_line_intervals(&boundaries, wrapped.len());
        Some(Self {
            hard_line_start,
            line_origin,
            wrapped,
            intervals,
        })
    }

    fn segments(&self, range: Range<usize>, line_height: Pixels) -> Vec<VisualSegment> {
        let local_start = range.start.saturating_sub(self.hard_line_start);
        let local_end = range
            .end
            .saturating_sub(self.hard_line_start)
            .min(self.wrapped.len());
        if local_start >= local_end {
            return Vec::new();
        }
        self.intervals
            .iter()
            .enumerate()
            .filter_map(|(ix, line)| {
                let seg_start = local_start.max(line.start);
                let seg_end = local_end.min(line.end);
                if seg_start >= seg_end {
                    return None;
                }
                let line_start_x = self.wrapped.unwrapped_layout.x_for_index(line.start);
                let start_x = self.line_origin.x
                    + self.wrapped.unwrapped_layout.x_for_index(seg_start)
                    - line_start_x;
                let end_x = self.line_origin.x
                    + self.wrapped.unwrapped_layout.x_for_index(seg_end)
                    - line_start_x;
                Some(VisualSegment {
                    start: point(start_x, self.line_origin.y + line_height * ix as f32),
                    end_x,
                })
            })
            .collect()
    }
}

fn first_visual_segment(
    layout: &TextLayout,
    text: &str,
    range: Range<usize>,
) -> Option<VisualSegment> {
    let mut cache = None;
    visual_segments_cached(layout, text, range, &mut cache)
        .into_iter()
        .next()
}

fn visual_segments_cached(
    layout: &TextLayout,
    text: &str,
    range: Range<usize>,
    cache: &mut Option<HardLineMetrics>,
) -> Vec<VisualSegment> {
    let range = trim_range_whitespace(text, range);
    if range.is_empty() {
        return Vec::new();
    }
    let hard_line_start = text
        .get(..range.start)
        .and_then(|prefix| prefix.rfind('\n'))
        .map_or(0, |index| index + 1);
    if cache
        .as_ref()
        .is_none_or(|metrics| metrics.hard_line_start != hard_line_start)
    {
        *cache = HardLineMetrics::for_index(layout, text, range.start);
    }
    let Some(metrics) = cache.as_ref() else {
        return Vec::new();
    };
    metrics.segments(range, layout.line_height())
}

fn review_marks(
    layout: TextLayout,
    text: SharedString,
    ranges: Vec<Range<usize>>,
    color: u32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let line_height = layout.line_height();
            let mut cache = None;
            for range in ranges {
                for segment in visual_segments_cached(&layout, text.as_ref(), range, &mut cache) {
                    paint_dashes(window, segment.start, segment.end_x, line_height, color);
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn paint_dashes(
    window: &mut Window,
    start: Point<Pixels>,
    end: Pixels,
    height: Pixels,
    color: u32,
) {
    let mut x = start.x;
    while x < end {
        window.paint_quad(fill(
            Bounds::new(
                point(x, start.y + height - px(4.)),
                size(px(3.).min(end - x), px(1.)),
            ),
            rgb(color),
        ));
        x += px(5.);
    }
}

struct ShapedVocabularyMark {
    range: Range<usize>,
    label: Option<ShapedLine>,
    underline: bool,
}

fn vocabulary_marks(
    layout: TextLayout,
    text: SharedString,
    marks: Vec<VocabularyMark>,
    color: u32,
) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            let font = window.text_style().font();
            marks
                .into_iter()
                .map(|mark| {
                    let label = mark.show_number.then(|| {
                        let label = mark.number.to_string();
                        let run = TextRun {
                            len: label.len(),
                            font: font.clone(),
                            color: rgb(color).into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        window
                            .text_system()
                            .shape_line(label.into(), px(9.), &[run], None)
                    });
                    ShapedVocabularyMark {
                        range: mark.range,
                        label,
                        underline: mark.underline,
                    }
                })
                .collect::<Vec<_>>()
        },
        move |_, marks, window, cx| {
            let line_height = layout.line_height();
            let underline_color = Hsla::from(rgb(color)).opacity(0.65);
            let mut cache = None;
            for mark in marks {
                let segments =
                    visual_segments_cached(&layout, text.as_ref(), mark.range, &mut cache);
                if let (Some(label), Some(first)) = (mark.label, segments.first()) {
                    let origin = point(first.start.x, first.start.y - px(6.));
                    let _ = label.paint(origin, px(10.), TextAlign::Left, None, window, cx);
                }
                if mark.underline {
                    for segment in segments {
                        let width = segment.end_x - segment.start.x;
                        if width > px(0.) {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(segment.start.x, segment.start.y + line_height - px(4.)),
                                    size(width, px(1.5)),
                                ),
                                underline_color,
                            ));
                        }
                    }
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn phrase_anchor_sync(
    workspace: WeakEntity<Workspace>,
    document: Arc<Document>,
    layout: TextLayout,
    text: SharedString,
    card_position: (usize, usize),
    range: Range<usize>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, _, cx| {
            let Some(first) = first_visual_segment(&layout, text.as_ref(), range) else {
                return;
            };
            if first.end_x <= first.start.x {
                return;
            }
            let anchor = point(
                ((first.start.x + first.end_x) / 2.).round(),
                first.start.y.round(),
            );
            let line_height = layout.line_height();
            let needs_sync = workspace
                .read_with(cx, |view, _| {
                    view.transcript
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &document))
                        && view.phrase_popover.is_some_and(|popover| {
                            popover.needs_anchor_sync(card_position, anchor, line_height)
                        })
                })
                .unwrap_or(false);
            if needs_sync {
                let workspace = workspace.clone();
                let document = Arc::clone(&document);
                cx.defer(move |cx| {
                    let _ = workspace.update(cx, |view, cx| {
                        if view
                            .transcript
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, &document))
                        {
                            view.sync_phrase_popover_anchor(
                                card_position,
                                anchor,
                                line_height,
                                cx,
                            );
                        }
                    });
                });
            }
        },
    )
    .absolute()
    .size_0()
}

/// Resolves prioritized highlight layers into sorted, non-overlapping ranges
/// on valid UTF-8 character boundaries for GPUI's `StyledText::with_highlights`.
fn merge_highlights(
    text: &str,
    layers: Vec<(Range<usize>, HighlightStyle)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut resolved: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for (range, style) in layers {
        if range.start >= range.end
            || range.end > text.len()
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            continue;
        }
        let mut cursor = range.start;
        let mut additions = Vec::new();
        for (claimed, _) in &resolved {
            if claimed.end <= cursor {
                continue;
            }
            if claimed.start >= range.end {
                break;
            }
            if cursor < claimed.start {
                additions.push((cursor..claimed.start, style));
            }
            cursor = claimed.end.min(range.end);
            if cursor >= range.end {
                break;
            }
        }
        if cursor < range.end {
            additions.push((cursor..range.end, style));
        }
        if !additions.is_empty() {
            resolved.extend(additions);
            resolved.sort_by_key(|(span, _)| span.start);
        }
    }
    resolved
}

fn core_byte_range(text: &str, range: Range<usize>) -> Range<usize> {
    let Some(slice) = text.get(range.clone()) else {
        return range;
    };
    let (prefix, core, _) = crate::app::document::split_outer_punctuation(slice);
    let start = range.start + prefix.len();
    let end = start + core.len();
    if start < end { start..end } else { range }
}

#[cfg(test)]
mod tests {
    use super::{
        WordSpan, core_byte_range, lookup_mark_for_span, merge_highlights,
        phrase_preview_byte_range, trim_range_whitespace, wrapped_line_intervals,
    };
    use gpui::{HighlightStyle, rgb};

    #[test]
    fn core_byte_range_excludes_outer_punctuation_and_keeps_inner_marks() {
        let text = "-You don't kill birds.";
        assert_eq!(&text[core_byte_range(text, 0..4)], "You");
        assert_eq!(&text[core_byte_range(text, 5..10)], "don't");
        assert_eq!(&text[core_byte_range(text, 16..22)], "birds");
    }

    #[test]
    fn trim_range_whitespace_excludes_leading_and_trailing_spaces() {
        let text = "adults or 14 and up,  which  does";
        assert_eq!(trim_range_whitespace(text, 21..29), 22..27);
        assert_eq!(trim_range_whitespace(text, 20..22), 22..22);
    }

    #[test]
    fn wrapped_line_intervals_assign_boundary_word_to_next_visual_line() {
        let intervals = wrapped_line_intervals(&[22, 48], 60);
        assert_eq!(intervals, vec![0..22, 22..48, 48..60]);
        let word = 22..27;
        let matching: Vec<_> = intervals
            .into_iter()
            .enumerate()
            .filter(|(_, line)| word.start.max(line.start) < word.end.min(line.end))
            .map(|(ix, _)| ix)
            .collect();
        assert_eq!(matching, vec![1]);
    }

    #[test]
    fn lookup_mark_for_span_covers_full_phrase_and_clamps_across_cues() {
        let phrase = WordSpan {
            row: 0,
            start_column: 1,
            end_column: 3,
        };
        let full_ranges = [0..3, 4..10, 11..13, 14..16];
        let full = lookup_mark_for_span(phrase, 2, 0, 0, &full_ranges).unwrap();
        assert_eq!(full.range, 4..16);
        assert_eq!(full.number, 2);
        assert!(full.show_number);
        assert!(full.underline);

        let cue1_ranges = [0..3, 4..10, 11..13];
        let cue1 = lookup_mark_for_span(phrase, 2, 0, 0, &cue1_ranges).unwrap();
        assert_eq!(cue1.range, 4..13);
        assert!(cue1.show_number);
        assert!(cue1.underline);

        let cue2_ranges = [0..2, 3..10];
        let cue2 = lookup_mark_for_span(phrase, 2, 0, 3, &cue2_ranges).unwrap();
        assert_eq!(cue2.range, 0..2);
        assert!(!cue2.show_number);
        assert!(cue2.underline);

        let single = lookup_mark_for_span(WordSpan::single(0, 1), 1, 0, 0, &full_ranges).unwrap();
        assert_eq!(single.range, 4..10);
        assert!(single.show_number);
        assert!(!single.underline);
    }

    #[test]
    fn phrase_preview_byte_range_strips_outer_punctuation_and_clamps_across_cues() {
        let paragraph = "We \"picked it up.\"";
        let ranges = [0..2, 3..10, 11..13, 14..18];
        let phrase = WordSpan {
            row: 0,
            start_column: 1,
            end_column: 3,
        };
        let full = phrase_preview_byte_range(paragraph, phrase, 0, 0, &ranges).unwrap();
        assert_eq!(&paragraph[full], "picked it up");

        let cue1_text = "We \"picked it";
        let cue1_ranges = [0..2, 3..10, 11..13];
        let cue1 = phrase_preview_byte_range(cue1_text, phrase, 0, 0, &cue1_ranges).unwrap();
        assert_eq!(&cue1_text[cue1], "picked it");

        let cue2_text = "up.\" now";
        let cue2_ranges = [0..4, 5..8];
        let cue2 = phrase_preview_byte_range(cue2_text, phrase, 0, 3, &cue2_ranges).unwrap();
        assert_eq!(&cue2_text[cue2], "up");

        assert!(phrase_preview_byte_range(paragraph, phrase, 1, 0, &ranges).is_none());
        assert!(phrase_preview_byte_range(cue2_text, phrase, 0, 4, &cue2_ranges).is_none());
    }

    #[test]
    fn merge_highlights_splits_lower_priority_layers_without_overlaps() {
        let text = "Hello wonderful world";
        let high = HighlightStyle {
            background_color: Some(rgb(0xf2a93b).into()),
            ..Default::default()
        };
        let low = HighlightStyle {
            background_color: Some(rgb(0xe5e5e5).into()),
            ..Default::default()
        };
        // High-priority search match "der" (9..12) inside low-priority active word "wonderful" (6..15).
        let merged = merge_highlights(text, vec![(9..12, high), (6..15, low)]);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].0, 6..9);
        assert_eq!(merged[0].1.background_color, low.background_color);
        assert_eq!(merged[1].0, 9..12);
        assert_eq!(merged[1].1.background_color, high.background_color);
        assert_eq!(merged[2].0, 12..15);
        assert_eq!(merged[2].1.background_color, low.background_color);

        // Drops out-of-bounds or inverted ranges defensively.
        let safe = merge_highlights(text, vec![(5..5, high), (0..999, high)]);
        assert!(safe.is_empty());
    }
}
