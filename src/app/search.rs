use super::{Workspace, document::Document};
use gpui::{Context, FocusHandle, Window};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchMatch {
    pub(super) row: usize,
    pub(super) range: Range<usize>,
}

#[derive(Default)]
pub(super) struct TranscriptSearch {
    open: bool,
    query: String,
    matches: Vec<SearchMatch>,
    active: Option<usize>,
    return_focus: Option<FocusHandle>,
}

impl TranscriptSearch {
    pub(super) const fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn query(&self) -> &str {
        &self.query
    }

    pub(super) fn matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    pub(super) const fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub(super) fn active_match(&self) -> Option<&SearchMatch> {
        self.active.and_then(|index| self.matches.get(index))
    }

    pub(super) fn open_with_return_focus(&mut self, return_focus: FocusHandle) {
        if !self.open {
            self.return_focus = Some(return_focus);
        }
        self.open = true;
    }

    pub(super) fn close(&mut self) -> Option<FocusHandle> {
        self.open = false;
        self.matches.clear();
        self.active = None;
        self.return_focus.take()
    }

    pub(super) fn reset(&mut self) {
        self.open = false;
        self.query.clear();
        self.matches.clear();
        self.active = None;
        self.return_focus = None;
    }

    /// Recomputes matches for `query` against `document`, returning the row of
    /// the selected active match (if any) so the list can scroll to reveal it.
    pub(super) fn update_query(
        &mut self,
        query: &str,
        document: &Document,
        preferred_row: usize,
    ) -> Option<usize> {
        let previous = self
            .active_match()
            .map(|matched| (matched.row, matched.range.start));
        self.query.clear();
        self.query.push_str(query);
        self.recompute_matches(document, previous, preferred_row);
        self.active_match().map(|matched| matched.row)
    }

    /// Re-evaluates the current query after the document text has changed
    /// (for example after committing a word correction).
    pub(super) fn refresh_document(&mut self, document: &Document, preferred_row: usize) {
        if !self.open {
            return;
        }
        let previous = self
            .active_match()
            .map(|matched| (matched.row, matched.range.start));
        self.recompute_matches(document, previous, preferred_row);
    }

    pub(super) fn step(&mut self, forward: bool) -> Option<usize> {
        let len = self.matches.len();
        if len == 0 {
            self.active = None;
            return None;
        }
        let next = match (self.active, forward) {
            (Some(index), true) => (index + 1) % len,
            (Some(0), false) => len - 1,
            (Some(index), false) => index - 1,
            (None, true) => 0,
            (None, false) => len - 1,
        };
        self.active = Some(next);
        self.matches.get(next).map(|matched| matched.row)
    }

    /// Returns `(first_global_index, matches_slice)` for all matches in `row`.
    pub(super) fn row_matches(&self, row: usize) -> (usize, &[SearchMatch]) {
        if !self.open || self.matches.is_empty() {
            return (0, &[]);
        }
        let start = self.matches.partition_point(|matched| matched.row < row);
        let end = self.matches[start..].partition_point(|matched| matched.row == row) + start;
        (start, &self.matches[start..end])
    }

    /// Collects distinct matched rows paired with whether each row holds the active match.
    pub(super) fn scrollbar_markers(&self) -> Vec<(usize, bool)> {
        if !self.open || self.matches.is_empty() {
            return Vec::new();
        }
        let active_row = self.active_match().map(|matched| matched.row);
        let mut markers: Vec<(usize, bool)> = Vec::new();
        for matched in &self.matches {
            if markers.last().is_none_or(|&(row, _)| row != matched.row) {
                markers.push((matched.row, active_row == Some(matched.row)));
            }
        }
        markers
    }

    fn recompute_matches(
        &mut self,
        document: &Document,
        previous: Option<(usize, usize)>,
        preferred_row: usize,
    ) {
        self.matches.clear();
        if self.query.is_empty() {
            self.active = None;
            return;
        }
        for (row, paragraph) in document.paragraphs.iter().enumerate() {
            for range in find_matches_in_text(paragraph.text.as_ref(), &self.query) {
                self.matches.push(SearchMatch { row, range });
            }
        }
        if self.matches.is_empty() {
            self.active = None;
            return;
        }
        let index = match previous {
            Some((prev_row, prev_start)) => self
                .matches
                .iter()
                .position(|matched| (matched.row, matched.range.start) >= (prev_row, prev_start))
                .unwrap_or(0),
            None => self
                .matches
                .iter()
                .position(|matched| matched.row >= preferred_row)
                .unwrap_or(0),
        };
        self.active = Some(index);
    }
}

impl Workspace {
    pub(super) fn can_open_transcript_search(&self) -> bool {
        !self.shows_import_page()
            && !self.is_fullscreen_video()
            && self.active_modal_focus().is_none()
            && !self.is_confirming_history_delete()
            && !self.is_retranscribe_confirming()
            && self.editing_word.is_none()
            && self.history_rename.is_none()
    }

    pub(super) fn open_transcript_search(
        &mut self,
        return_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open_transcript_search() {
            return;
        }
        self.export_menu_open = false;
        self.document_menu_open = false;
        self.speed_menu_open = false;
        self.speed_slider_dragging = false;
        self.history_menu = None;
        self.phrase_popover = None;
        self.dismiss_word_radial(window, cx);

        let was_open = self.transcript_search.is_open();
        self.transcript_search.open_with_return_focus(return_focus);
        if !was_open
            && let Some(document) = self.transcript.as_ref()
        {
            let query = self.search_input.read(cx).text().to_owned();
            let preferred_row = self.list.logical_scroll_top().item_ix;
            if let Some(row) = self
                .transcript_search
                .update_query(&query, document, preferred_row)
            {
                self.list.scroll_to_reveal_item(row);
            }
        }
        self.search_input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all();
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn toggle_transcript_search(
        &mut self,
        return_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.transcript_search.is_open() {
            self.close_transcript_search(window, cx);
        } else {
            self.open_transcript_search(return_focus, window, cx);
        }
    }

    pub(super) fn close_transcript_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.transcript_search.is_open() {
            return;
        }
        let return_focus = self.transcript_search.close();
        let target = return_focus.as_ref().unwrap_or(&self.focus);
        window.focus(target, cx);
        cx.notify();
    }

    pub(super) fn on_transcript_search_changed(&mut self, cx: &mut Context<Self>) {
        if !self.transcript_search.is_open() {
            return;
        }
        let Some(document) = self.transcript.as_ref() else {
            return;
        };
        let query = self.search_input.read(cx).text().to_owned();
        let preferred_row = self.list.logical_scroll_top().item_ix;
        if let Some(row) = self
            .transcript_search
            .update_query(&query, document, preferred_row)
        {
            self.list.scroll_to_reveal_item(row);
        }
        cx.notify();
    }

    pub(super) fn step_transcript_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.transcript_search.is_open() {
            return;
        }
        if let Some(row) = self.transcript_search.step(forward) {
            self.list.scroll_to_reveal_item(row);
        }
        cx.notify();
    }

    pub(super) fn refresh_transcript_search(&mut self) {
        if let Some(document) = self.transcript.as_ref() {
            let preferred_row = self.list.logical_scroll_top().item_ix;
            self.transcript_search
                .refresh_document(document, preferred_row);
        }
    }
}

/// Finds all non-overlapping, case-insensitive occurrences of `query` in `text`,
/// returning exact UTF-8 char-boundary byte ranges in `text`.
pub(super) fn find_matches_in_text(text: &str, query: &str) -> Vec<Range<usize>> {
    if text.is_empty() || query.is_empty() {
        return Vec::new();
    }
    if text.is_ascii() && query.is_ascii() {
        let haystack = text.to_ascii_lowercase();
        let needle = query.to_ascii_lowercase();
        return haystack
            .match_indices(&needle)
            .map(|(start, matched)| start..(start + matched.len()))
            .collect();
    }

    let needle = query.to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }

    let mut folded = String::with_capacity(text.len());
    let mut start_map = Vec::with_capacity(text.len());
    let mut end_map = Vec::with_capacity(text.len());
    let mut utf8_buf = [0u8; 4];

    for (orig_start, ch) in text.char_indices() {
        let orig_end = orig_start + ch.len_utf8();
        for lower_ch in ch.to_lowercase() {
            let encoded = lower_ch.encode_utf8(&mut utf8_buf);
            folded.push_str(encoded);
            for _ in 0..encoded.len() {
                start_map.push(orig_start);
                end_map.push(orig_end);
            }
        }
    }

    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (match_start, matched) in folded.match_indices(&needle) {
        if matched.is_empty() {
            continue;
        }
        let match_end = match_start + matched.len();
        let Some(&orig_start) = start_map.get(match_start) else {
            continue;
        };
        let Some(&orig_end) = end_map.get(match_end - 1) else {
            continue;
        };
        if orig_start < orig_end
            && ranges.last().is_none_or(|prev| orig_start >= prev.end)
        {
            ranges.push(orig_start..orig_end);
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::{SearchMatch, TranscriptSearch, find_matches_in_text};
    use crate::app::document::Document;
    use listenfolio_transcription::transcript::{Segment, Transcript, Word};
    use std::time::Duration;

    fn sample_document(paragraphs: &[&[&str]]) -> Document {
        let segments = paragraphs
            .iter()
            .enumerate()
            .map(|(row, words)| {
                let start = Duration::from_secs(row as u64 * 5);
                let built: Vec<Word> = words
                    .iter()
                    .enumerate()
                    .map(|(col, text)| Word {
                        text: (*text).to_owned(),
                        space_before: col > 0,
                        start: start + Duration::from_millis(col as u64 * 300),
                        end: start + Duration::from_millis((col as u64 + 1) * 300),
                        confidence: None,
                        alternative: None,
                    })
                    .collect();
                Segment {
                    start,
                    end: start + Duration::from_secs(4),
                    words: built,
                }
            })
            .collect();
        Document::from_paragraphs(Transcript {
            duration: Duration::from_secs(paragraphs.len() as u64 * 5),
            segments,
        })
    }

    #[test]
    fn find_matches_in_text_is_case_insensitive_and_non_overlapping() {
        assert_eq!(find_matches_in_text("Hello world, HELLO!", "hello"), vec![0..5, 13..18]);
        assert_eq!(find_matches_in_text("aaaa", "aa"), vec![0..2, 2..4]);
        assert_eq!(find_matches_in_text("Hello world", ""), Vec::<std::ops::Range<usize>>::new());
        assert_eq!(find_matches_in_text("", "hello"), Vec::<std::ops::Range<usize>>::new());
    }

    #[test]
    fn find_matches_in_text_preserves_unicode_and_cjk_char_boundaries() {
        let text = "Café 逐字稿 café İstanbul";
        let cafe = find_matches_in_text(text, "café");
        assert_eq!(cafe.len(), 2);
        assert_eq!(&text[cafe[0].clone()], "Café");
        assert_eq!(&text[cafe[1].clone()], "café");

        let cjk = find_matches_in_text(text, "逐字");
        assert_eq!(cjk.len(), 1);
        assert_eq!(&text[cjk[0].clone()], "逐字");

        // Turkish dotted capital I expands from 2 bytes to 3 bytes on to_lowercase().
        let istanbul = find_matches_in_text(text, "i");
        assert_eq!(istanbul.len(), 1);
        assert!(text.is_char_boundary(istanbul[0].start));
        assert!(text.is_char_boundary(istanbul[0].end));
        assert_eq!(&text[istanbul[0].clone()], "İ");
    }

    #[test]
    fn search_tracks_preferred_row_and_wraps_on_step() {
        let doc = sample_document(&[
            &["First", "audio", "clip."],
            &["Second", "line."],
            &["Third", "audio", "and", "AUDIO", "sample."],
        ]);
        let mut search = TranscriptSearch {
            open: true,
            ..Default::default()
        };

        // Fresh search starting at scrolled row 1 jumps straight to row 2.
        let jumped = search.update_query("audio", &doc, 1);
        assert_eq!(jumped, Some(2));
        assert_eq!(search.matches().len(), 3);
        assert_eq!(search.active_index(), Some(1));

        // Next moves to second match in row 2, then wraps to row 0.
        assert_eq!(search.step(true), Some(2));
        assert_eq!(search.active_index(), Some(2));
        assert_eq!(search.step(true), Some(0));
        assert_eq!(search.active_index(), Some(0));

        // Previous wraps back to the last match.
        assert_eq!(search.step(false), Some(2));
        assert_eq!(search.active_index(), Some(2));

        // Row slice lookup returns exact slice and global index offset.
        assert_eq!(
            search.row_matches(2),
            (
                1,
                &[
                    SearchMatch { row: 2, range: 6..11 },
                    SearchMatch { row: 2, range: 16..21 },
                ][..]
            )
        );
        assert_eq!(search.row_matches(1), (1, &[][..]));
        assert_eq!(search.scrollbar_markers(), vec![(0, false), (2, true)]);
    }

    #[test]
    fn incremental_query_refinement_keeps_current_match_stable() {
        let doc = sample_document(&[&["world", "word", "wonderful"]]);
        let mut search = TranscriptSearch {
            open: true,
            ..Default::default()
        };

        search.update_query("w", &doc, 0);
        // Move active match to "wonderful" (index 2).
        search.step(true);
        search.step(true);
        assert_eq!(search.active_index(), Some(2));

        // Refining to "won" should stay anchored on "wonderful" (now index 0).
        search.update_query("won", &doc, 0);
        assert_eq!(search.active_index(), Some(0));
        assert_eq!(
            &doc.paragraphs[0].text.as_ref()[search.active_match().unwrap().range.clone()],
            "won"
        );
    }
}
