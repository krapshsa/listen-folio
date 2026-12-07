use super::{Document, Workspace, dictionary};
use gpui::Context;
use listenfolio_transcription::transcript::Word;
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, PartialEq, Serialize)]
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

impl Document {
    pub(super) fn word_at(&self, row: usize, column: usize) -> Option<&Word> {
        self.transcript.segments.get(row)?.words.get(column)
    }
}

impl Workspace {
    pub(super) fn dictionary_word(&self, row: usize, column: usize) -> Option<&str> {
        let text = &self.transcript.as_ref()?.word_at(row, column)?.text;
        text.bytes()
            .any(|byte| byte.is_ascii_alphabetic())
            .then_some(text)
    }

    pub(super) fn lookup_word(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        self.ensure_dictionaries_loaded(cx);
        let position = (row, column);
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
            self.save_vocabulary();
        }
        if let Some(index) = self.card_index(position) {
            self.vocabulary_open = true;
            self.vocabulary_selection = Some(position);
            self.vocabulary_scroll.scroll_to_top_of_item(index);
            cx.notify();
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
        self.update_vocabulary(saved, StorageError::Load);
    }

    pub(super) fn load_vocabulary(&mut self) {
        if let Some(entry) = &self.active_entry {
            self.apply_loaded_vocabulary(entry.load_vocabulary());
        }
    }

    pub(super) fn save_vocabulary(&mut self) {
        if let Some(entry) = &self.active_entry
            && self.vocabulary.iter().any(|card| !card.persisted)
        {
            let saved = entry.update_vocabulary(self.unsaved_lookups(), None);
            self.update_vocabulary(saved, StorageError::Save);
        }
    }

    pub(super) fn delete_vocabulary(&mut self, position: (usize, usize)) {
        if let Some(entry) = &self.active_entry {
            let saved = entry.update_vocabulary(self.unsaved_lookups(), Some(position));
            self.update_vocabulary(saved, StorageError::Delete);
        } else if let Some(index) = self.card_index(position) {
            self.vocabulary.remove(index);
            if self.vocabulary_selection == Some(position) {
                self.vocabulary_selection = None;
            }
        }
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

    fn update_vocabulary(&mut self, saved: anyhow::Result<Vec<Lookup>>, failure: StorageError) {
        let saved = match saved {
            Ok(saved) => saved,
            Err(error) => {
                log::warn!(target: "單字卡", "{} {error:#}", failure.message());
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
            .collect();
        self.vocabulary_selection = self
            .vocabulary_selection
            .filter(|&position| self.card_index(position).is_some());
    }
}
