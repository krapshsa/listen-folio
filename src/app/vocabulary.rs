use super::{Document, Workspace, dictionary, document::WordSpan};
use gpui::{Context, Window};
use listenfolio_transcription::transcript::{SegmentSplitMap, Word};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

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
    text: String,
}

impl Lookup {
    pub(super) fn position(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }
}

pub(super) struct Card {
    pub(super) lookup: Lookup,
    pub(super) entry: dictionary::Entry,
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

pub(super) fn adjust_lookups_after_merge(lookups: &mut Vec<Lookup>, span: WordSpan) -> bool {
    if !span.is_merged() {
        return false;
    }
    let mut changed = false;
    lookups.retain_mut(|lookup| {
        let before = lookup.position();
        match remap_position_after_merge(before, span) {
            Some((row, column)) => {
                if (row, column) != before {
                    lookup.row = row;
                    lookup.column = column;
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
    lookups: &mut [Lookup],
    split_map: &SegmentSplitMap,
) -> bool {
    if !split_map.changed() {
        return false;
    }
    let mut changed = false;
    for lookup in lookups {
        let before = lookup.position();
        if let Some((row, column)) = split_map.remap(before.0, before.1)
            && (row, column) != before
        {
            lookup.row = row;
            lookup.column = column;
            changed = true;
        }
    }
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

impl Workspace {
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
        if self.card_index(position).is_none() {
            let Some(text) = self.dictionary_word(row, column) else {
                return;
            };
            let Some(entry) = dictionary::Entry::from_transcript(
                text,
                self.dictionary_language,
                &self.dictionary_indices,
            ) else {
                return;
            };
            self.vocabulary.push(Card {
                lookup: Lookup {
                    row,
                    column,
                    text: text.to_owned(),
                },
                entry,
                persisted: false,
            });
            self.save_vocabulary(cx);
        }
        if let Some(index) = self.card_index(position) {
            self.vocabulary_selection = Some(position);
            self.vocabulary_scroll.scroll_to_top_of_item(index);
            self.open_vocabulary_panel(window, cx);
        }
    }

    pub(super) fn refresh_vocabulary_definitions(&mut self) {
        for card in &mut self.vocabulary {
            if let Some(entry) = dictionary::Entry::from_transcript(
                &card.lookup.text,
                self.dictionary_language,
                &self.dictionary_indices,
            ) {
                card.entry = entry;
            }
        }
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
        if !span.is_merged() {
            return;
        }
        self.vocabulary.retain_mut(|card| {
            let Some((row, column)) = remap_position_after_merge(card.lookup.position(), span)
            else {
                return false;
            };
            card.lookup.row = row;
            card.lookup.column = column;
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
        let saved_positions: HashSet<(usize, usize)> =
            saved.iter().map(Lookup::position).collect();
        let still_unsaved: Vec<Card> = std::mem::take(&mut self.vocabulary)
            .into_iter()
            .filter(|card| {
                let position = card.lookup.position();
                !card.persisted
                    && Some(position) != removed
                    && !saved_positions.contains(&position)
            })
            .collect();
        self.vocabulary = saved
            .into_iter()
            .filter_map(|lookup| {
                document.word_at(lookup.row, lookup.column)?;
                let entry = dictionary::Entry::from_transcript(
                    &lookup.text,
                    self.dictionary_language,
                    &self.dictionary_indices,
                )?;
                Some(Card {
                    lookup,
                    entry,
                    persisted: true,
                })
            })
            .chain(still_unsaved)
            .collect();
        self.vocabulary_selection = self
            .vocabulary_selection
            .filter(|&position| self.card_index(position).is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Lookup, SyncState, VocabularySyncGate, WordSpan, adjust_lookups_after_merge,
        remap_position_after_merge,
    };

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
            Lookup {
                row: 0,
                column: 1,
                text: "use".into(),
            },
            Lookup {
                row: 0,
                column: 2,
                text: "in".into(),
            },
            Lookup {
                row: 0,
                column: 4,
                text: "dia".into(),
            },
            Lookup {
                row: 0,
                column: 5,
                text: "chips".into(),
            },
            Lookup {
                row: 1,
                column: 3,
                text: "other".into(),
            },
        ];

        assert!(adjust_lookups_after_merge(&mut lookups, span));
        assert_eq!(
            lookups,
            vec![
                Lookup {
                    row: 0,
                    column: 1,
                    text: "use".into(),
                },
                Lookup {
                    row: 0,
                    column: 3,
                    text: "chips".into(),
                },
                Lookup {
                    row: 1,
                    column: 3,
                    text: "other".into(),
                },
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
}
