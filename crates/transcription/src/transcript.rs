use icu_segmenter::{WordSegmenter, options::WordBreakInvariantOptions};
use serde::{Deserialize, Serialize};
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
    time::Duration,
};

mod hints;
pub mod ngram;
mod paragraphs;
mod reference;
mod refine;
pub use hints::{MediaMetadata, TranscriptionHints};
pub use ngram::NgramScorer;
pub use paragraphs::{SegmentSplitMap, needs_joining_space};
pub use reference::{UserContextMode, UserContextReport, apply_user_context_with_ngram};
pub use refine::{RefineChange, RefineReport, refine_with_ngram};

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordPiece {
    pub text: String,
    pub byte_range: Range<usize>,
    pub space_before: bool,
}

fn is_hyphen_joiner(piece: &str) -> bool {
    matches!(piece, "-" | "‐" | "‑")
}

fn is_opening_punctuation(piece: &str) -> bool {
    let mut chars = piece.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    chars.all(|ch| ch == first)
        && matches!(
            first,
            '(' | '[' | '{' | '“' | '‘' | '「' | '『' | '（' | '【' | '《' | '〈' | '〔'
        )
}

/// Splits text into displayable word pieces across space-delimited scripts and
/// unspaced CJK/Japanese runs using ICU4X's dictionary-backed word segmenter.
///
/// Preserves hyphenated ASCII compounds (e.g. `mixed-language`), attaches
/// opening brackets/quotes to the following word, and attaches closing/trailing
/// punctuation to the preceding word.
pub fn split_word_pieces(text: &str) -> Vec<WordPiece> {
    let segmenter = WordSegmenter::new_auto(WordBreakInvariantOptions::default());
    let mut raw: Vec<(usize, usize)> = Vec::new();
    let mut iter = segmenter.segment_str(text).peekable();
    while let Some(start) = iter.next() {
        let Some(&end) = iter.peek() else {
            break;
        };
        if start < end {
            raw.push((start, end));
        }
    }

    // Keep hyphenated ASCII compounds (e.g. "mixed-language", "co-op", "3-gram") together.
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let (start, mut end) = raw[i];
        while i + 2 < raw.len() {
            let (sep_start, sep_end) = raw[i + 1];
            let (next_start, next_end) = raw[i + 2];
            if is_hyphen_joiner(&text[sep_start..sep_end])
                && text[start..end]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric())
                && text[next_start..next_end]
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric())
            {
                end = next_end;
                i += 2;
            } else {
                break;
            }
        }
        merged.push((start, end));
        i += 1;
    }

    let mut words: Vec<WordPiece> = Vec::new();
    let mut prefix = String::new();
    let mut prefix_start: Option<usize> = None;
    let mut prefix_end = 0usize;
    let mut prefix_space_before = false;
    let mut space_before = false;

    for (start, end) in merged {
        let piece = &text[start..end];
        if piece.chars().all(char::is_whitespace) {
            if !prefix.is_empty() {
                let p_start = prefix_start.take().unwrap_or(start);
                words.push(WordPiece {
                    text: std::mem::take(&mut prefix),
                    byte_range: p_start..prefix_end,
                    space_before: prefix_space_before,
                });
                prefix_space_before = false;
            }
            space_before = !words.is_empty();
        } else if piece.chars().any(char::is_alphanumeric) {
            let (word_start, word_space_before) = match prefix_start.take() {
                Some(p_start) => (p_start, prefix_space_before),
                None => (start, space_before),
            };
            prefix.push_str(piece);
            words.push(WordPiece {
                text: std::mem::take(&mut prefix),
                byte_range: word_start..end,
                space_before: word_space_before,
            });
            prefix_space_before = false;
            space_before = false;
        } else if !space_before
            && prefix.is_empty()
            && !is_opening_punctuation(piece)
            && let Some(word) = words.last_mut()
        {
            word.text.push_str(piece);
            word.byte_range.end = end;
        } else {
            if prefix_start.is_none() {
                prefix_start = Some(start);
                prefix_space_before = space_before;
            }
            prefix.push_str(piece);
            prefix_end = end;
            space_before = false;
        }
    }

    if !prefix.is_empty() {
        let p_start = prefix_start.unwrap_or(0);
        if !prefix_space_before
            && !words.is_empty()
            && !is_opening_punctuation(&prefix)
            && let Some(word) = words.last_mut()
        {
            word.text.push_str(&prefix);
            word.byte_range.end = prefix_end;
        } else {
            words.push(WordPiece {
                text: prefix,
                byte_range: p_start..prefix_end,
                space_before: prefix_space_before,
            });
        }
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

pub(crate) fn split_word_affixes(text: &str) -> (&str, &str, &str) {
    let start = text
        .find(|ch: char| ch.is_alphanumeric())
        .unwrap_or(text.len());
    let rest = &text[start..];
    let end_rel = rest
        .rfind(|ch: char| ch.is_alphanumeric())
        .map_or(0, |idx| {
            idx + rest[idx..].chars().next().map_or(0, char::len_utf8)
        });
    let end = start + end_rel;
    (&text[..start], &text[start..end], &text[end..])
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

    #[test]
    fn split_word_pieces_segments_mixed_english_japanese_and_chinese_losslessly() {
        let cases = [
            (
                "bit. ちょっと久しぶりって感じかな。とにかくね、Are you",
                vec![
                    ("bit.", false),
                    ("ちょっと", true),
                    ("久しぶり", false),
                    ("って", false),
                    ("感じ", false),
                    ("かな。", false),
                    ("とにかく", false),
                    ("ね、", false),
                    ("Are", false),
                    ("you", true),
                ],
            ),
            (
                "我今天用Rust寫了一個mixed-language的分詞測試。",
                vec![
                    ("我", false),
                    ("今天", false),
                    ("用", false),
                    ("Rust", false),
                    ("寫了", false),
                    ("一個", false),
                    ("mixed-language", false),
                    ("的", false),
                    ("分詞", false),
                    ("測試。", false),
                ],
            ),
            (
                "彼は「こんにちは」と言った。アイリス（IRyS）です。",
                vec![
                    ("彼", false),
                    ("は", false),
                    ("「こんにちは」", false),
                    ("と", false),
                    ("言", false),
                    ("った。", false),
                    ("アイリス", false),
                    ("（IRyS）", false),
                    ("です。", false),
                ],
            ),
            (
                "Hello & world! why?why?",
                vec![
                    ("Hello", false),
                    ("&", true),
                    ("world!", true),
                    ("why?", true),
                    ("why?", false),
                ],
            ),
        ];

        for (input, expected) in cases {
            let pieces = split_word_pieces(input);
            let actual: Vec<(&str, bool)> = pieces
                .iter()
                .map(|p| (p.text.as_str(), p.space_before))
                .collect();
            assert_eq!(actual, expected, "input: {input}");
            let reconstructed: String = pieces
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if i > 0 && p.space_before {
                        format!(" {}", p.text)
                    } else {
                        p.text.clone()
                    }
                })
                .collect();
            assert_eq!(reconstructed, input);
        }
    }
}
