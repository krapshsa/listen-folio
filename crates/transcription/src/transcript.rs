use serde::{Deserialize, Serialize};
use std::{
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
    time::Duration,
};
use unicode_segmentation::UnicodeSegmentation;

mod hints;
pub mod ngram;
mod paragraphs;
mod reference;
mod refine;
pub use hints::{MediaMetadata, TranscriptionHints};
pub use ngram::NgramScorer;
pub use paragraphs::{SegmentSplitMap, needs_joining_space};
pub use reference::{
    UserContextMode, UserContextReport, apply_user_context, apply_user_context_with_ngram,
};
pub use refine::{RefineChange, RefineReport, refine, refine_with_ngram};

#[derive(Clone, Serialize, Deserialize)]
pub struct Transcript {
    pub duration: Duration,
    pub segments: Vec<Segment>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Segment {
    pub start: Duration,
    pub end: Duration,
    pub words: Vec<Word>,
}

fn default_span_len() -> usize {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordAlternative {
    pub text: String,
    #[serde(default = "default_span_len")]
    pub span_len: usize,
    #[serde(default)]
    pub span_offset: usize,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub space_before: bool,
    pub start: Duration,
    pub end: Duration,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<WordAlternative>,
}

impl Word {
    pub fn needs_review(&self) -> bool {
        self.alternative.is_some() || self.confidence.is_some_and(|score| score < 0.65)
    }
}

impl Transcript {
    pub fn active_word(&self, position: Duration) -> Option<(usize, usize)> {
        let row = self
            .segments
            .partition_point(|segment| segment.start <= position)
            .checked_sub(1)?;
        let segment = &self.segments[row];
        if position >= segment.end {
            return None;
        }
        let column = segment
            .words
            .partition_point(|word| word.start <= position)
            .checked_sub(1)?;
        (position < segment.words[column].end).then_some((row, column))
    }
}

#[derive(Default)]
pub struct TranscriptionControl {
    cancelled: AtomicBool,
    progress: AtomicU8,
}

impl TranscriptionControl {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn progress(&self) -> u8 {
        self.progress.load(Ordering::Relaxed)
    }

    pub fn set_progress(&self, progress: u8) {
        self.progress.store(progress.min(100), Ordering::Relaxed);
    }
}

pub struct WordPiece {
    pub text: String,
    pub space_before: bool,
}

pub fn split_word_pieces(text: &str) -> Vec<WordPiece> {
    let mut words: Vec<WordPiece> = Vec::new();
    let mut prefix = String::new();
    let mut space_before = false;
    for piece in text.split_word_bounds() {
        if piece.chars().all(char::is_whitespace) {
            space_before = !words.is_empty();
        } else if piece.chars().any(char::is_alphanumeric) {
            prefix.push_str(piece);
            words.push(WordPiece {
                text: std::mem::take(&mut prefix),
                space_before,
            });
            space_before = false;
        } else if !space_before && let Some(word) = words.last_mut() {
            word.text.push_str(piece);
        } else {
            prefix.push_str(piece);
        }
    }
    if let Some(word) = words.last_mut() {
        word.text.push_str(&prefix);
    }
    words
}

pub fn is_likely_english(transcript: &Transcript) -> bool {
    let mut alpha = 0usize;
    let mut ascii_latin = 0usize;
    for segment in &transcript.segments {
        for word in &segment.words {
            for ch in word.text.chars() {
                if ch.is_alphabetic() {
                    alpha += 1;
                    if ch.is_ascii_alphabetic() {
                        ascii_latin += 1;
                    }
                }
            }
        }
    }
    alpha >= 8 && ascii_latin * 100 >= alpha * 85
}

pub fn normalize_word(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn joined_equals(target: &str, left: &str, right: &str) -> bool {
    !target.is_empty()
        && !left.is_empty()
        && !right.is_empty()
        && target.len() == left.len() + right.len()
        && target.starts_with(left)
        && target.ends_with(right)
}

pub(crate) fn strip_possessive(word: &str) -> &str {
    for suffix in ["'s", "’s", "'S", "’S"] {
        if let Some(stem) = word.strip_suffix(suffix) {
            return stem;
        }
    }
    word
}

pub(crate) fn levenshtein_slice<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, ac) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, bc) in b.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_needs_review_checks_confidence_and_legacy_alternative() {
        let low = Word {
            text: "hardware".into(),
            space_before: false,
            start: Duration::ZERO,
            end: Duration::from_secs(1),
            confidence: Some(0.6),
            alternative: None,
        };
        assert!(low.needs_review());

        let legacy = serde_json::json!({
            "text": "hardware",
            "space_before": false,
            "start": {"secs": 0, "nanos": 0},
            "end": {"secs": 1, "nanos": 0}
        });
        let word: Word = serde_json::from_value(legacy).unwrap();
        assert!(!word.needs_review());
    }

    #[test]
    fn is_likely_english_distinguishes_english_from_cjk_japanese_and_empty() {
        let mk_transcript = |texts: &[&str]| Transcript {
            duration: Duration::from_secs(2),
            segments: if texts.is_empty() {
                Vec::new()
            } else {
                vec![Segment {
                    start: Duration::ZERO,
                    end: Duration::from_secs(2),
                    words: texts
                        .iter()
                        .enumerate()
                        .map(|(i, text)| Word {
                            text: (*text).to_owned(),
                            space_before: i > 0,
                            start: Duration::ZERO,
                            end: Duration::from_millis(200),
                            confidence: Some(0.95),
                            alternative: None,
                        })
                        .collect(),
                }]
            },
        };

        assert!(is_likely_english(&mk_transcript(&[
            "You",
            "said",
            "that",
            "was",
            "a",
            "biking",
            "accident."
        ])));
        assert!(!is_likely_english(&mk_transcript(&[
            "今天", "我們", "測試", "語音"
        ])));
        assert!(!is_likely_english(&mk_transcript(&[
            "今日は", "いい", "天気", "ですね"
        ])));
        assert!(!is_likely_english(&mk_transcript(&[])));
    }
}
