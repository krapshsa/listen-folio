use super::{
    Document, Workspace, dictionary,
    document::{self, WordSpan},
};
use gpui::{Context, Window};
use listenfolio_transcription::transcript::{SegmentSplitMap, Word};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct SyncState {
    generation: u64,
    pub(super) in_flight: bool,
    in_flight_removal: Option<(usize, usize)>,
    pending_removals: Vec<(usize, usize)>,
}

impl SyncState {
    pub(super) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = false;
        self.in_flight_removal = None;
        self.pending_removals.clear();
    }

    fn queue_removal(&mut self, position: (usize, usize)) -> bool {
        if self.in_flight_removal == Some(position) || self.pending_removals.contains(&position) {
            return false;
        }
        self.pending_removals.push(position);
        true
    }

    fn requeue_failed_removal(&mut self, position: (usize, usize)) {
        if self.in_flight_removal != Some(position) && !self.pending_removals.contains(&position) {
            self.pending_removals.insert(0, position);
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct Lookup {
    row: usize,
    column: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_column: Option<usize>,
    text: String,
}

impl Lookup {
    pub(super) fn single(row: usize, column: usize, text: String) -> Self {
        Self {
            row,
            column,
            end_column: None,
            text,
        }
    }

    pub(super) fn from_span(span: WordSpan, text: String) -> Self {
        Self {
            row: span.row,
            column: span.start_column,
            end_column: (span.end_column > span.start_column).then_some(span.end_column),
            text,
        }
    }

    pub(super) fn position(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    pub(super) fn span(&self) -> WordSpan {
        WordSpan {
            row: self.row,
            start_column: self.column,
            end_column: self.end_column.unwrap_or(self.column).max(self.column),
        }
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }
}

pub(super) struct Card {
    pub(super) lookup: Lookup,
    pub(super) entry: dictionary::Entry,
    pub(super) suggestions: Vec<dictionary::PhraseSuggestion>,
    persisted: bool,
}

#[derive(Clone, Copy)]
pub(super) enum StorageError {
    Load,
    Save,
    Delete,
}

impl StorageError {
    pub(super) fn message(self) -> crate::i18n::Text {
        match self {
            Self::Load => crate::i18n::Text::VocabularyLoadFailed,
            Self::Save => crate::i18n::Text::VocabularySaveFailed,
            Self::Delete => crate::i18n::Text::VocabularyDeleteFailed,
        }
    }
}

pub(super) fn remap_position_after_merge(
    position: (usize, usize),
    span: WordSpan,
) -> Option<(usize, usize)> {
    if !span.is_merged() || position.0 != span.row || position.1 < span.start_column {
        return Some(position);
    }
    if position.1 <= span.end_column {
        return None;
    }
    Some((position.0, position.1 - span.removed_count()))
}

pub(super) fn remap_span_after_merge(target: WordSpan, merge_span: WordSpan) -> Option<WordSpan> {
    if !merge_span.is_merged()
        || target.row != merge_span.row
        || target.end_column < merge_span.start_column
    {
        return Some(target);
    }
    if target.overlaps(merge_span) {
        return None;
    }
    let shift = merge_span.removed_count();
    Some(WordSpan {
        row: target.row,
        start_column: target.start_column - shift,
        end_column: target.end_column - shift,
    })
}

pub(super) fn adjust_lookups_after_merge(lookups: &mut Vec<Lookup>, span: WordSpan) -> bool {
    if !span.is_merged() {
        return false;
    }
    let mut changed = false;
    lookups.retain_mut(|lookup| {
        let before = lookup.span();
        match remap_span_after_merge(before, span) {
            Some(next) => {
                if next != before {
                    lookup.row = next.row;
                    lookup.column = next.start_column;
                    lookup.end_column =
                        (next.end_column > next.start_column).then_some(next.end_column);
                    changed = true;
                }
                true
            }
            None => {
                changed = true;
                false
            }
        }
    });
    changed
}

pub(super) fn remap_lookups_after_split(
    lookups: &mut Vec<Lookup>,
    split_map: &SegmentSplitMap,
) -> bool {
    if !split_map.changed() {
        return false;
    }
    let mut changed = false;
    lookups.retain_mut(|lookup| {
        let before = lookup.span();
        let Some((start_row, start_col)) = split_map.remap(before.row, before.start_column) else {
            changed = true;
            return false;
        };
        let Some((end_row, end_col)) = split_map.remap(before.row, before.end_column) else {
            changed = true;
            return false;
        };
        if start_row != end_row || end_col < start_col {
            changed = true;
            return false;
        }
        let next = WordSpan {
            row: start_row,
            start_column: start_col,
            end_column: end_col,
        };
        if next != before {
            lookup.row = next.row;
            lookup.column = next.start_column;
            lookup.end_column = (next.end_column > next.start_column).then_some(next.end_column);
            changed = true;
        }
        true
    });
    changed
}

impl Document {
    pub(super) fn word_at(&self, row: usize, column: usize) -> Option<&Word> {
        self.transcript.segments.get(row)?.words.get(column)
    }
}

struct SyncRequest {
    entry: super::history::Entry,
    pending: Vec<Lookup>,
    removed: Option<(usize, usize)>,
    failure: StorageError,
}

struct SyncOutcome {
    generation: u64,
    saved: anyhow::Result<Vec<Lookup>>,
    failure: StorageError,
    removed: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VocabularySyncGate {
    in_flight: bool,
    saving_document: bool,
    renaming_history: bool,
    deleting_history: bool,
}

impl VocabularySyncGate {
    fn allows_io(self) -> bool {
        !self.in_flight
            && !self.saving_document
            && !self.renaming_history
            && !self.deleting_history
    }
}

fn suggestions_for_document(
    document: Option<&Document>,
    span: WordSpan,
    language: dictionary::DictionaryLanguage,
    indices: &[Option<Arc<dictionary::PackIndex>>; dictionary::DictionaryPack::ALL.len()],
) -> Vec<dictionary::PhraseSuggestion> {
    let Some(words) = document
        .and_then(|doc| doc.transcript.segments.get(span.row))
        .map(|segment| segment.words.as_slice())
    else {
        return Vec::new();
    };
    dictionary::suggest_phrases(words, span.row, span, language, indices)
}

fn merge_saved_with_unsaved(
    saved: Vec<Lookup>,
    still_unsaved: Vec<Card>,
    document: &Document,
    language: dictionary::DictionaryLanguage,
    indices: &[Option<Arc<dictionary::PackIndex>>; dictionary::DictionaryPack::ALL.len()],
) -> Vec<Card> {
    let mut pending_unsaved: Vec<Option<Card>> = still_unsaved.into_iter().map(Some).collect();
    let mut merged = Vec::with_capacity(saved.len() + pending_unsaved.len());

    for lookup in saved {
        let span = lookup.span();
        if let Some(unsaved_slot) = pending_unsaved
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|card| card.lookup.span().overlaps(span)))
        {
            if let Some(card) = pending_unsaved[unsaved_slot].take() {
                merged.push(card);
            }
            continue;
        }
        if merged
            .iter()
            .any(|card: &Card| !card.persisted && card.lookup.span().overlaps(span))
        {
            continue;
        }
        if document.word_at(span.row, span.start_column).is_none()
            || document.word_at(span.row, span.end_column).is_none()
        {
            continue;
        }
        let Some(entry) = dictionary::Entry::from_transcript(&lookup.text, language, indices)
        else {
            continue;
        };
        let suggestions = suggestions_for_document(Some(document), span, language, indices);
        merged.push(Card {
            lookup,
            entry,
            suggestions,
            persisted: true,
        });
    }

    for card in pending_unsaved.into_iter().flatten() {
        merged.push(card);
    }
    merged
}

impl Workspace {
    fn suggestions_for_span(&self, span: WordSpan) -> Vec<dictionary::PhraseSuggestion> {
        suggestions_for_document(
            self.transcript.as_deref(),
            span,
            self.dictionary_language,
            &self.dictionary_indices,
        )
    }

    pub(super) fn dictionary_word(&self, row: usize, column: usize) -> Option<&str> {
        let text = &self.transcript.as_ref()?.word_at(row, column)?.text;
        dictionary::normalize_term(text).is_some().then_some(text)
    }

    pub(super) fn lookup_word(
        &mut self,
        row: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_dictionaries_loaded(cx);
        let position = (row, column);
        self.vocabulary_sync.pending_removals.retain(|&queued| queued != position);
        if let Some(index) = self.card_index_covering(row, column) {
            let card_position = self.vocabulary[index].lookup.position();
            self.vocabulary_sync.pending_removals.retain(|&queued| queued != card_position);
            self.vocabulary_selection = Some(card_position);
            self.vocabulary_scroll.scroll_to_top_of_item(index);
            self.open_vocabulary_panel(window, cx);
            return;
        }
        let Some(text) = self.dictionary_word(row, column) else {
            return;
        };
        let text = text.to_owned();
        let Some(entry) = dictionary::Entry::from_transcript(
            &text,
            self.dictionary_language,
            &self.dictionary_indices,
        ) else {
            return;
        };
        let span = WordSpan::single(row, column);
        let suggestions = self.suggestions_for_span(span);
        self.vocabulary.push(Card {
            lookup: Lookup::single(row, column, text),
            entry,
            suggestions,
            persisted: false,
        });
        self.save_vocabulary(cx);
        if let Some(index) = self.card_index(position) {
            self.vocabulary_selection = Some(position);
            self.vocabulary_scroll.scroll_to_top_of_item(index);
            self.open_vocabulary_panel(window, cx);
        }
    }

    pub(super) fn upgrade_vocabulary_to_phrase(
        &mut self,
        card_position: (usize, usize),
        span: WordSpan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_import() || self.saving_document {
            return;
        }
        if self
            .vocabulary_sync
            .in_flight_removal
            .is_some_and(|(row, col)| span.contains(row, col))
        {
            return;
        }
        let Some(raw_text) = self
            .transcript
            .as_ref()
            .and_then(|document| document.range_text(span))
        else {
            return;
        };
        let phrase_text = document::split_outer_punctuation(&raw_text).1.to_owned();
        let Some(entry) = dictionary::Entry::from_transcript(
            &phrase_text,
            self.dictionary_language,
            &self.dictionary_indices,
        ) else {
            return;
        };
        self.vocabulary_sync
            .pending_removals
            .retain(|&(row, col)| !span.contains(row, col));

        let mut insert_at = self.card_index(card_position);
        let mut index = 0;
        while index < self.vocabulary.len() {
            if self.vocabulary[index].lookup.span().overlaps(span) {
                insert_at = Some(insert_at.map_or(index, |slot| slot.min(index)));
                self.vocabulary.remove(index);
            } else {
                index += 1;
            }
        }
        let slot = insert_at
            .unwrap_or(self.vocabulary.len())
            .min(self.vocabulary.len());
        let suggestions = self.suggestions_for_span(span);
        let target_position = span.row_and_start();
        self.vocabulary.insert(
            slot,
            Card {
                lookup: Lookup::from_span(span, phrase_text),
                entry,
                suggestions,
                persisted: false,
            },
        );
        self.phrase_popover = None;
        self.vocabulary_selection = Some(target_position);
        self.vocabulary_scroll.scroll_to_top_of_item(slot);
        self.open_vocabulary_panel(window, cx);
        self.save_vocabulary(cx);
    }

    pub(super) fn refresh_vocabulary_definitions(&mut self) {
        let language = self.dictionary_language;
        let indices = &self.dictionary_indices;
        let transcript = self.transcript.as_deref();
        for card in &mut self.vocabulary {
            if let Some(entry) =
                dictionary::Entry::from_transcript(&card.lookup.text, language, indices)
            {
                card.entry = entry;
            }
            card.suggestions =
                suggestions_for_document(transcript, card.lookup.span(), language, indices);
        }
        self.prune_phrase_popover();
    }

    fn refresh_vocabulary_suggestions(&mut self) {
        let language = self.dictionary_language;
        let indices = &self.dictionary_indices;
        let transcript = self.transcript.as_deref();
        for card in &mut self.vocabulary {
            card.suggestions =
                suggestions_for_document(transcript, card.lookup.span(), language, indices);
        }
        self.prune_phrase_popover();
    }

    fn prune_phrase_popover(&mut self) {
        self.phrase_popover = self.phrase_popover.filter(|popover| {
            self.card_index(popover.card_position)
                .is_some_and(|index| !self.vocabulary[index].suggestions.is_empty())
        });
    }

    pub(super) fn play_vocabulary_word(
        &mut self,
        position: (usize, usize),
        cx: &mut Context<Self>,
    ) {
        let (row, column) = position;
        if self.history_media_in_use() || self.audio.is_none() {
            return;
        }
        if let Some(word) = self
            .transcript
            .as_ref()
            .and_then(|doc| doc.word_at(row, column))
        {
            self.list.scroll_to_reveal_item(row);
            self.play(Some(word.start), cx);
        }
    }

    pub(super) fn apply_loaded_vocabulary(&mut self, saved: anyhow::Result<Vec<Lookup>>) {
        self.vocabulary_sync.reset();
        self.update_vocabulary(saved, StorageError::Load, None);
    }

    fn vocabulary_sync_gate(&self) -> VocabularySyncGate {
        VocabularySyncGate {
            in_flight: self.vocabulary_sync.in_flight,
            saving_document: self.saving_document,
            renaming_history: self.history_rename.is_some(),
            deleting_history: self.history_deletion.is_some(),
        }
    }

    pub(super) fn load_vocabulary(&mut self, cx: &mut Context<Self>) {
        if !self.vocabulary_sync_gate().allows_io() {
            return;
        }
        let Some(entry) = self.active_entry.clone() else {
            return;
        };
        self.vocabulary_sync.in_flight = true;
        self.vocabulary_sync.in_flight_removal = None;
        let generation = self.vocabulary_sync.generation;
        let task = cx
            .background_executor()
            .spawn(async move { entry.load_vocabulary() });
        cx.spawn(async move |view, cx| {
            let saved = task.await;
            let _ = view.update(cx, |view, cx| {
                view.finish_vocabulary_sync(
                    SyncOutcome {
                        generation,
                        saved,
                        failure: StorageError::Load,
                        removed: None,
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn apply_vocabulary_after_merge(
        &mut self,
        span: WordSpan,
        saved_vocabulary: Option<Vec<Lookup>>,
    ) {
        self.phrase_popover = None;
        if !span.is_merged() {
            self.refresh_vocabulary_suggestions();
            return;
        }
        self.vocabulary.retain_mut(|card| {
            let Some(next) = remap_span_after_merge(card.lookup.span(), span) else {
                return false;
            };
            card.lookup.row = next.row;
            card.lookup.column = next.start_column;
            card.lookup.end_column =
                (next.end_column > next.start_column).then_some(next.end_column);
            true
        });
        self.vocabulary_selection = self
            .vocabulary_selection
            .and_then(|position| remap_position_after_merge(position, span));
        self.vocabulary_sync.pending_removals.retain_mut(|position| {
            let Some(next) = remap_position_after_merge(*position, span) else {
                return false;
            };
            *position = next;
            true
        });
        self.vocabulary_sync.generation = self.vocabulary_sync.generation.wrapping_add(1);
        self.vocabulary_sync.in_flight = false;
        self.vocabulary_sync.in_flight_removal = None;
        if let Some(saved) = saved_vocabulary {
            self.update_vocabulary(Ok(saved), StorageError::Save, None);
        }
        self.refresh_vocabulary_suggestions();
    }

    pub(super) fn save_vocabulary(&mut self, cx: &mut Context<Self>) {
        self.flush_vocabulary_sync(None, cx);
    }

    pub(super) fn delete_vocabulary(
        &mut self,
        position: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.phrase_popover = None;
        if self.active_entry.is_some() {
            if self.vocabulary_sync.in_flight_removal != Some(position) {
                self.vocabulary_sync.queue_removal(position);
            }
            self.flush_vocabulary_sync(Some(window), cx);
        } else if let Some(index) = self.card_index(position) {
            self.vocabulary.remove(index);
            if self.vocabulary_selection == Some(position) {
                self.vocabulary_selection = None;
            }
            window.focus(&self.vocabulary_toggle_focus, cx);
        }
    }

    fn next_vocabulary_sync(&mut self) -> Option<SyncRequest> {
        if self.saving_document || !self.vocabulary_sync_gate().allows_io() {
            return None;
        }
        let entry = self.active_entry.clone()?;
        let removed = if self.vocabulary_sync.pending_removals.is_empty() {
            None
        } else {
            Some(self.vocabulary_sync.pending_removals.remove(0))
        };
        let pending: Vec<Lookup> = self.unsaved_lookups().cloned().collect();
        if removed.is_none() && pending.is_empty() {
            return None;
        }
        let failure = if removed.is_some() {
            StorageError::Delete
        } else {
            StorageError::Save
        };
        Some(SyncRequest {
            entry,
            pending,
            removed,
            failure,
        })
    }

    fn flush_vocabulary_sync(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.next_vocabulary_sync() else {
            return;
        };
        self.vocabulary_sync.in_flight = true;
        self.vocabulary_sync.in_flight_removal = request.removed;
        let generation = self.vocabulary_sync.generation;
        let SyncRequest {
            entry,
            pending,
            removed,
            failure,
        } = request;
        let task = cx
            .background_executor()
            .spawn(async move { entry.update_vocabulary(pending.iter(), removed) });
        if let Some(window) = window {
            cx.spawn_in(window, async move |view, cx| {
                let saved = task.await;
                let _ = view.update_in(cx, |view, window, cx| {
                    let succeeded = saved.is_ok();
                    view.finish_vocabulary_sync(
                        SyncOutcome {
                            generation,
                            saved,
                            failure,
                            removed,
                        },
                        cx,
                    );
                    if succeeded {
                        window.focus(&view.vocabulary_toggle_focus, cx);
                    }
                });
            })
            .detach();
        } else {
            cx.spawn(async move |view, cx| {
                let saved = task.await;
                let _ = view.update(cx, |view, cx| {
                    view.finish_vocabulary_sync(
                        SyncOutcome {
                            generation,
                            saved,
                            failure,
                            removed,
                        },
                        cx,
                    );
                });
            })
            .detach();
        }
    }

    fn finish_vocabulary_sync(&mut self, outcome: SyncOutcome, cx: &mut Context<Self>) {
        if outcome.generation != self.vocabulary_sync.generation {
            return;
        }
        self.vocabulary_sync.in_flight = false;
        self.vocabulary_sync.in_flight_removal = None;
        let succeeded = outcome.saved.is_ok();
        if !succeeded
            && let Some(removed) = outcome.removed
        {
            self.vocabulary_sync.requeue_failed_removal(removed);
        }
        self.update_vocabulary(outcome.saved, outcome.failure, outcome.removed);
        if succeeded {
            self.flush_vocabulary_sync(None, cx);
        }
        cx.notify();
    }

    fn unsaved_lookups(&self) -> impl Iterator<Item = &Lookup> {
        self.vocabulary
            .iter()
            .filter(|card| !card.persisted)
            .map(|card| &card.lookup)
    }

    fn card_index(&self, position: (usize, usize)) -> Option<usize> {
        self.vocabulary
            .iter()
            .position(|card| card.lookup.position() == position)
    }

    fn card_index_covering(&self, row: usize, column: usize) -> Option<usize> {
        self.vocabulary
            .iter()
            .position(|card| card.lookup.span().contains(row, column))
    }

    fn update_vocabulary(
        &mut self,
        saved: anyhow::Result<Vec<Lookup>>,
        failure: StorageError,
        removed: Option<(usize, usize)>,
    ) {
        let saved = match saved {
            Ok(saved) => saved,
            Err(error) => {
                log::warn!(target: "Vocabulary", "{} {error:#}", failure.message());
                self.vocabulary_error = Some(failure);
                return;
            }
        };
        self.vocabulary_error = None;
        if saved
            .iter()
            .eq(self.vocabulary.iter().map(|card| &card.lookup))
        {
            for card in &mut self.vocabulary {
                card.persisted = true;
            }
            return;
        }
        let Some(document) = &self.transcript else {
            return;
        };
        let still_unsaved: Vec<Card> = std::mem::take(&mut self.vocabulary)
            .into_iter()
            .filter(|card| {
                let position = card.lookup.position();
                !card.persisted
                    && Some(position) != removed
                    && !saved.iter().any(|item| item == &card.lookup)
            })
            .collect();
        self.vocabulary = merge_saved_with_unsaved(
            saved,
            still_unsaved,
            document,
            self.dictionary_language,
            &self.dictionary_indices,
        );
        self.vocabulary_selection = self
            .vocabulary_selection
            .filter(|&position| self.card_index(position).is_some());
        self.prune_phrase_popover();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Card, Document, Lookup, SyncState, VocabularySyncGate, WordSpan,
        adjust_lookups_after_merge, dictionary, merge_saved_with_unsaved,
        remap_lookups_after_split, remap_position_after_merge, remap_span_after_merge,
    };
    use listenfolio_transcription::transcript::{Segment, Transcript, Word};
    use std::time::Duration;

    fn make_word(text: &str, space_before: bool, ms: u64) -> Word {
        Word {
            text: text.to_owned(),
            space_before,
            start: Duration::from_millis(ms),
            end: Duration::from_millis(ms + 200),
            confidence: None,
            alternative: None,
        }
    }

    #[test]
    fn sync_state_reset_advances_generation_and_clears_inflight_queue() {
        let mut sync = SyncState {
            in_flight: true,
            in_flight_removal: Some((0, 2)),
            pending_removals: vec![(0, 1)],
            ..SyncState::default()
        };
        let previous = sync.generation;

        sync.reset();

        assert_ne!(sync.generation, previous);
        assert!(!sync.in_flight);
        assert!(sync.in_flight_removal.is_none());
        assert!(sync.pending_removals.is_empty());
    }

    #[test]
    fn sync_state_deduplicates_inflight_removal_and_requeues_failed_removal_once() {
        let mut sync = SyncState {
            in_flight: true,
            in_flight_removal: Some((0, 2)),
            pending_removals: vec![(0, 3)],
            ..SyncState::default()
        };

        assert!(!sync.queue_removal((0, 2)));
        assert!(!sync.queue_removal((0, 3)));
        assert!(sync.queue_removal((0, 4)));
        assert_eq!(sync.pending_removals, vec![(0, 3), (0, 4)]);

        sync.in_flight = false;
        sync.in_flight_removal = None;
        sync.requeue_failed_removal((0, 2));
        sync.requeue_failed_removal((0, 2));
        assert_eq!(sync.pending_removals, vec![(0, 2), (0, 3), (0, 4)]);
    }

    #[test]
    fn merge_removes_cards_inside_span_and_shifts_trailing_cards_in_same_row() {
        let span = WordSpan {
            row: 0,
            start_column: 2,
            end_column: 4,
        };
        let mut lookups = vec![
            Lookup::single(0, 1, "use".into()),
            Lookup::single(0, 2, "in".into()),
            Lookup::single(0, 4, "dia".into()),
            Lookup::single(0, 5, "chips".into()),
            Lookup::single(1, 3, "other".into()),
        ];

        assert!(adjust_lookups_after_merge(&mut lookups, span));
        assert_eq!(
            lookups,
            vec![
                Lookup::single(0, 1, "use".into()),
                Lookup::single(0, 3, "chips".into()),
                Lookup::single(1, 3, "other".into()),
            ]
        );
        assert_eq!(
            remap_position_after_merge((0, 2), WordSpan::single(0, 2)),
            Some((0, 2))
        );
    }

    #[test]
    fn vocabulary_sync_gate_blocks_all_concurrent_mutations() {
        let idle = VocabularySyncGate {
            in_flight: false,
            saving_document: false,
            renaming_history: false,
            deleting_history: false,
        };
        assert!(idle.allows_io());
        assert!(!VocabularySyncGate { in_flight: true, ..idle }.allows_io());
        assert!(!VocabularySyncGate { saving_document: true, ..idle }.allows_io());
        assert!(!VocabularySyncGate { renaming_history: true, ..idle }.allows_io());
        assert!(!VocabularySyncGate { deleting_history: true, ..idle }.allows_io());
    }

    #[test]
    fn lookup_json_is_backward_compatible_for_single_words_and_phrases() {
        let legacy: Lookup = serde_json::from_value(serde_json::json!({
            "row": 1,
            "column": 4,
            "text": "resilient"
        }))
        .unwrap();
        assert_eq!(legacy.span(), WordSpan::single(1, 4));
        let serialized_single = serde_json::to_value(&legacy).unwrap();
        assert!(serialized_single.get("end_column").is_none());

        let phrase = Lookup::from_span(
            WordSpan {
                row: 0,
                start_column: 1,
                end_column: 3,
            },
            "picked it up".into(),
        );
        let serialized_phrase = serde_json::to_value(&phrase).unwrap();
        assert_eq!(serialized_phrase["end_column"], 3);
        let round_trip: Lookup = serde_json::from_value(serialized_phrase).unwrap();
        assert_eq!(round_trip, phrase);
        assert_eq!(
            round_trip.span(),
            WordSpan {
                row: 0,
                start_column: 1,
                end_column: 3,
            }
        );
    }

    #[test]
    fn remap_span_after_merge_handles_before_overlapping_and_after_phrases() {
        let merge_span = WordSpan {
            row: 0,
            start_column: 3,
            end_column: 4,
        };
        let before = WordSpan {
            row: 0,
            start_column: 0,
            end_column: 2,
        };
        assert_eq!(remap_span_after_merge(before, merge_span), Some(before));

        let partial_left = WordSpan {
            row: 0,
            start_column: 2,
            end_column: 3,
        };
        assert_eq!(remap_span_after_merge(partial_left, merge_span), None);

        let enclosing = WordSpan {
            row: 0,
            start_column: 2,
            end_column: 5,
        };
        assert_eq!(remap_span_after_merge(enclosing, merge_span), None);

        let after = WordSpan {
            row: 0,
            start_column: 5,
            end_column: 7,
        };
        assert_eq!(
            remap_span_after_merge(after, merge_span),
            Some(WordSpan {
                row: 0,
                start_column: 4,
                end_column: 6,
            })
        );

        let mut lookups = vec![
            Lookup::from_span(before, "give it up".into()),
            Lookup::from_span(partial_left, "put up".into()),
            Lookup::from_span(after, "figure it out".into()),
        ];
        assert!(adjust_lookups_after_merge(&mut lookups, merge_span));
        assert_eq!(lookups.len(), 2);
        assert_eq!(lookups[0].span(), before);
        assert_eq!(
            lookups[1].span(),
            WordSpan {
                row: 0,
                start_column: 4,
                end_column: 6,
            }
        );
    }

    #[test]
    fn remap_lookups_after_split_keeps_intact_phrases_and_drops_split_phrases() {
        let words: Vec<Word> = (0..140)
            .map(|i| {
                let text = if i == 10 {
                    "give"
                } else if i == 11 {
                    "up"
                } else if i % 20 == 19 {
                    "end."
                } else {
                    "word"
                };
                make_word(text, i != 0, i as u64 * 250)
            })
            .collect();
        let transcript = Transcript {
            duration: Duration::from_secs(40),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(40),
                words,
            }],
        };
        let (split_transcript, split_map) = transcript.split_long_paragraphs();
        assert!(split_map.changed());

        let first_split_col = split_transcript.segments[0].words.len();
        assert!(first_split_col > 12 && first_split_col < 139);

        let intact_span = WordSpan {
            row: 0,
            start_column: 10,
            end_column: 11,
        };
        let straddling_span = WordSpan {
            row: 0,
            start_column: first_split_col - 1,
            end_column: first_split_col,
        };
        let trailing_span = WordSpan {
            row: 0,
            start_column: first_split_col + 2,
            end_column: first_split_col + 4,
        };
        let mut lookups = vec![
            Lookup::from_span(intact_span, "give up".into()),
            Lookup::from_span(straddling_span, "end word".into()),
            Lookup::from_span(trailing_span, "word word word".into()),
        ];

        assert!(remap_lookups_after_split(&mut lookups, &split_map));
        assert_eq!(lookups.len(), 2);
        assert_eq!(lookups[0].span(), intact_span);
        assert_eq!(
            lookups[1].span(),
            WordSpan {
                row: 1,
                start_column: 2,
                end_column: 4,
            }
        );
    }

    #[test]
    fn reconciliation_preserves_unsaved_phrase_upgrade_over_stale_single_word_save() {
        let document = Document::from_paragraphs(Transcript {
            duration: Duration::from_secs(3),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(3),
                words: vec![
                    make_word("She", false, 0),
                    make_word("picked", true, 300),
                    make_word("it", true, 600),
                    make_word("up", true, 900),
                    make_word("quickly.", true, 1200),
                ],
            }],
        });
        let indices = [None, None, None];
        let language = dictionary::DictionaryLanguage::English;

        let upgraded_span = WordSpan {
            row: 0,
            start_column: 1,
            end_column: 3,
        };
        let upgraded_lookup = Lookup::from_span(upgraded_span, "picked it up".into());
        let upgraded_entry =
            dictionary::Entry::from_transcript("picked it up", language, &indices).unwrap();

        let current_cards = vec![
            Card {
                lookup: upgraded_lookup.clone(),
                entry: upgraded_entry,
                suggestions: Vec::new(),
                persisted: false,
            },
            Card {
                lookup: Lookup::single(0, 4, "quickly.".into()),
                entry: dictionary::Entry::from_transcript("quickly.", language, &indices).unwrap(),
                suggestions: Vec::new(),
                persisted: true,
            },
        ];

        let stale_saved = vec![
            Lookup::single(0, 1, "picked".into()),
            Lookup::single(0, 3, "up".into()),
            Lookup::single(0, 4, "quickly.".into()),
        ];
        let removed: Option<(usize, usize)> = None;

        let still_unsaved: Vec<Card> = current_cards
            .into_iter()
            .filter(|card| {
                let position = card.lookup.position();
                !card.persisted
                    && Some(position) != removed
                    && !stale_saved.iter().any(|item| item == &card.lookup)
            })
            .collect();
        assert_eq!(still_unsaved.len(), 1);

        let merged = merge_saved_with_unsaved(stale_saved, still_unsaved, &document, language, &indices);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].lookup, upgraded_lookup);
        assert!(!merged[0].persisted);
        assert_eq!(merged[1].lookup, Lookup::single(0, 4, "quickly.".into()));
        assert!(merged[1].persisted);
    }
}
