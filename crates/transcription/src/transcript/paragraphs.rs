use super::{Segment, Transcript, Word};
use std::{ops::Range, time::Duration};

const LONG_GAP: Duration = Duration::from_secs(2);
const SENTENCE_GAP: Duration = Duration::from_millis(900);
const PARAGRAPH_DURATION: Duration = Duration::from_secs(28);
const PARAGRAPH_CHARACTERS: usize = 220;
const PARAGRAPH_SENTENCES: usize = 3;

const MAX_PARAGRAPH_UNITS: usize = 460;
const MAX_PARAGRAPH_DURATION: Duration = Duration::from_secs(40);
const TARGET_SPLIT_UNITS: usize = 320;
const TARGET_SPLIT_DURATION: Duration = Duration::from_secs(28);
const MIN_SPLIT_UNITS: usize = 160;
const MIN_CHUNK_UNITS: usize = 140;
const MIN_SENTENCE_CHUNK_UNITS: usize = 80;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RowSplit {
    original_len: usize,
    chunks: Vec<(usize, usize)>,
}

/// Maps word coordinates `(row, column)` from an input transcript to the
/// corresponding coordinates after [`Transcript::split_long_paragraphs`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SegmentSplitMap {
    changed: bool,
    row_chunks: Vec<RowSplit>,
}

impl SegmentSplitMap {
    /// Returns `true` when at least one segment was split into multiple paragraphs.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Remaps a word `(row, column)` from the original transcript to its new position.
    pub fn remap(&self, row: usize, column: usize) -> Option<(usize, usize)> {
        let split = self.row_chunks.get(row)?;
        if column >= split.original_len {
            return None;
        }
        let idx = split
            .chunks
            .partition_point(|&(_, start_col)| start_col <= column)
            .checked_sub(1)?;
        let (new_row, start_col) = split.chunks[idx];
        Some((new_row, column - start_col))
    }
}

impl Transcript {
    /// Group recognized words for reading while retaining their audio coordinates.
    pub fn into_readable_paragraphs(self) -> Self {
        let mut segments = Vec::new();
        let mut paragraph = Vec::<Word>::new();
        let mut paragraph_characters = 0;
        let mut sentences = 0;

        for segment in self.segments {
            for (index, mut word) in segment.words.into_iter().enumerate() {
                if let Some(previous) = paragraph.last() {
                    let pause = word.start.saturating_sub(previous.end);
                    let sentence_ended = ends_sentence(&previous.text);
                    sentences += usize::from(sentence_ended);
                    let over_target = paragraph_characters >= PARAGRAPH_CHARACTERS
                        || previous.end.saturating_sub(paragraph[0].start) >= PARAGRAPH_DURATION
                        || sentences >= PARAGRAPH_SENTENCES;

                    if pause >= LONG_GAP
                        || (sentence_ended && (pause >= SENTENCE_GAP || over_target))
                    {
                        push_paragraph(&mut segments, &mut paragraph);
                        paragraph_characters = 0;
                        sentences = 0;
                    } else if index == 0 {
                        // The recognition fragment drops its leading separator.
                        word.space_before = needs_joining_space(&previous.text, &word.text);
                    }
                }
                if paragraph.is_empty() {
                    word.space_before = false;
                }
                paragraph_characters += word_visual_units(&word, true);
                paragraph.push(word);
            }
        }
        push_paragraph(&mut segments, &mut paragraph);

        Self {
            duration: self.duration,
            segments,
        }
        .split_long_paragraphs()
        .0
    }

    /// Splits any overlong paragraphs (for example unpunctuated speech runs) into
    /// balanced, readable chunks without merging existing segments or tearing apart
    /// multi-word disagreement spans.
    pub fn split_long_paragraphs(self) -> (Self, SegmentSplitMap) {
        let mut segments = Vec::with_capacity(self.segments.len());
        let mut row_chunks = Vec::with_capacity(self.segments.len());
        let mut changed = false;

        for segment in self.segments {
            let original_len = segment.words.len();
            let Some(ranges) = split_segment_ranges(&segment.words) else {
                let new_row = segments.len();
                row_chunks.push(RowSplit {
                    original_len,
                    chunks: vec![(new_row, 0)],
                });
                segments.push(segment);
                continue;
            };
            changed = true;
            let mut chunks = Vec::with_capacity(ranges.len());
            let mut words = segment.words.into_iter();
            let mut consumed = 0usize;
            for range in ranges {
                let len = range.end - range.start;
                let mut slice: Vec<Word> = words.by_ref().take(len).collect();
                if let Some(first) = slice.first_mut() {
                    first.space_before = false;
                }
                if let (Some(first), Some(last)) = (slice.first(), slice.last()) {
                    let new_row = segments.len();
                    chunks.push((new_row, consumed));
                    segments.push(Segment {
                        start: first.start,
                        end: last.end,
                        words: slice,
                    });
                }
                consumed += len;
            }
            row_chunks.push(RowSplit {
                original_len,
                chunks,
            });
        }

        (
            Self {
                duration: self.duration,
                segments,
            },
            SegmentSplitMap {
                changed,
                row_chunks,
            },
        )
    }
}

fn push_paragraph(segments: &mut Vec<Segment>, words: &mut Vec<Word>) {
    if let (Some(first), Some(last)) = (words.first(), words.last()) {
        segments.push(Segment {
            start: first.start,
            end: last.end,
            words: std::mem::take(words),
        });
    }
}

fn needs_split(visual_units: usize, duration: Duration) -> bool {
    visual_units > MAX_PARAGRAPH_UNITS
        || (duration > MAX_PARAGRAPH_DURATION && visual_units > MIN_SPLIT_UNITS)
}

fn split_segment_ranges(words: &[Word]) -> Option<Vec<Range<usize>>> {
    let n = words.len();
    if n <= 1 {
        return None;
    }

    let mut prefix = Vec::with_capacity(n + 1);
    prefix.push(0usize);
    for (index, word) in words.iter().enumerate() {
        let prev = prefix[index];
        prefix.push(prev + word_visual_units(word, index > 0));
    }

    let chunk_units = |start: usize, end: usize| -> usize {
        let raw = prefix[end].saturating_sub(prefix[start]);
        if start > 0 && words[start].space_before {
            raw.saturating_sub(1)
        } else {
            raw
        }
    };

    let total_units = chunk_units(0, n);
    let total_duration = words[n - 1].end.saturating_sub(words[0].start);
    if !needs_split(total_units, total_duration) {
        return None;
    }

    let mut ranges = Vec::new();
    let mut start = 0usize;
    while start < n {
        let rem_units = chunk_units(start, n);
        let rem_duration = words[n - 1].end.saturating_sub(words[start].start);
        if !needs_split(rem_units, rem_duration) {
            ranges.push(start..n);
            break;
        }

        let by_units = rem_units.div_ceil(TARGET_SPLIT_UNITS);
        let by_duration = if rem_units > MIN_SPLIT_UNITS {
            (rem_duration.as_secs_f32() / TARGET_SPLIT_DURATION.as_secs_f32()).ceil() as usize
        } else {
            1
        };
        let pieces = by_units.max(by_duration).max(2);
        let target_units = (rem_units / pieces).clamp(MIN_CHUNK_UNITS, 360);
        let target_secs = (rem_duration.as_secs_f32() / pieces as f32).clamp(10.0, 28.0);
        let min_units = (target_units * 55 / 100).max(MIN_CHUNK_UNITS);
        let max_units = MAX_PARAGRAPH_UNITS.min((target_units * 145 / 100).max(380));

        let mut best: Option<(i32, usize)> = None;
        for i in (start + 1)..n {
            if is_inside_alternative(words, i) {
                continue;
            }
            let left_units = chunk_units(start, i);
            let right_units = chunk_units(i, n);
            let left_duration = words[i - 1].end.saturating_sub(words[start].start);
            let sentence_end = ends_sentence(&words[i - 1].text);

            if left_units < MIN_SENTENCE_CHUNK_UNITS || (!sentence_end && left_units < min_units) {
                continue;
            }
            if (left_units > max_units || left_duration > MAX_PARAGRAPH_DURATION) && best.is_some()
            {
                break;
            }
            if right_units < MIN_SENTENCE_CHUNK_UNITS && best.is_some() {
                continue;
            }

            let score = boundary_score(
                words,
                i,
                left_units,
                target_units,
                left_duration,
                target_secs,
                rem_duration > MAX_PARAGRAPH_DURATION,
            );
            if best.is_none_or(|(best_score, _)| score > best_score) {
                best = Some((score, i));
            }
        }

        let split_at = best.map(|(_, idx)| idx).or_else(|| {
            ((start + 1)..n)
                .find(|&i| !is_inside_alternative(words, i) && chunk_units(start, i) >= MIN_SENTENCE_CHUNK_UNITS)
                .or_else(|| ((start + 1)..n).find(|&i| !is_inside_alternative(words, i)))
        });

        let Some(split_at) = split_at else {
            ranges.push(start..n);
            break;
        };
        ranges.push(start..split_at);
        start = split_at;
    }

    (ranges.len() > 1).then_some(ranges)
}

fn boundary_score(
    words: &[Word],
    index: usize,
    left_units: usize,
    target_units: usize,
    left_duration: Duration,
    target_secs: f32,
    duration_constrained: bool,
) -> i32 {
    let prev = &words[index - 1];
    let cur = &words[index];
    let pause = cur.start.saturating_sub(prev.end);
    let sentence_end = ends_sentence(&prev.text);

    let mut score = 0i32;
    if sentence_end {
        score += 1000;
    } else if ends_clause(&prev.text) {
        score += 260;
    }

    if pause >= Duration::from_millis(700) {
        score += 500;
    } else if pause >= Duration::from_millis(400) {
        score += 320;
    } else if pause >= Duration::from_millis(220) {
        score += 180;
    } else if pause >= Duration::from_millis(100) {
        score += 80;
    }

    if !sentence_end {
        if starts_sentence_capital(&prev.text, &cur.text) {
            score += 90;
        }
        let prev_lower = normalized_token(&prev.text);
        let cur_lower = normalized_token(&cur.text);

        if is_turn_end_marker(&prev_lower) {
            score += 110;
        }
        if is_clause_starter(&cur_lower) {
            score += 120;
        } else if cur_lower == "and"
            && let Some(next) = words.get(index + 1)
            && is_and_clause_starter(&normalized_token(&next.text))
        {
            score += 150;
        }
        if is_non_breaking_prev(&prev_lower) {
            score -= 220;
        }
    }

    score -= (left_units.abs_diff(target_units) / 3) as i32;
    if duration_constrained {
        score -= ((left_duration.as_secs_f32() - target_secs).abs() * 4.0) as i32;
    }
    score
}

fn is_inside_alternative(words: &[Word], index: usize) -> bool {
    words[index]
        .alternative
        .as_ref()
        .is_some_and(|alt| alt.span_offset > 0)
}

fn word_visual_units(word: &Word, include_leading_space: bool) -> usize {
    let text_units: usize = word
        .text
        .chars()
        .map(|ch| if is_wide_char(ch) { 2 } else { 1 })
        .sum();
    text_units + usize::from(include_leading_space && word.space_before)
}

fn is_wide_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{115f}'
            | '\u{2e80}'..='\u{a4cf}'
            | '\u{ac00}'..='\u{d7a3}'
            | '\u{f900}'..='\u{faff}'
            | '\u{fe10}'..='\u{fe6f}'
            | '\u{ff00}'..='\u{ff60}'
            | '\u{ffe0}'..='\u{ffe6}'
            | '\u{20000}'..='\u{323af}'
    )
}

fn ends_clause(text: &str) -> bool {
    let text = text.trim_end_matches(['"', '\'', '”', '’', '」', '』', ')', '）', ']', '】']);
    text.ends_with([',', ';', ':', '—', '–', '，', '、', '；', '：'])
}

fn starts_sentence_capital(prev: &str, cur: &str) -> bool {
    let Some(cur_first) = cur.chars().find(|ch| ch.is_alphabetic()) else {
        return false;
    };
    let Some(prev_first) = prev.chars().find(|ch| ch.is_alphabetic()) else {
        return false;
    };
    cur_first.is_ascii_uppercase()
        && prev_first.is_ascii_lowercase()
        && cur != "I"
        && !cur.starts_with("I'")
        && !cur.starts_with("I’")
}

fn normalized_token(text: &str) -> std::borrow::Cow<'_, str> {
    let trimmed = text.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '\'');
    if trimmed.bytes().any(|byte| byte.is_ascii_uppercase()) {
        std::borrow::Cow::Owned(trimmed.to_ascii_lowercase())
    } else {
        std::borrow::Cow::Borrowed(trimmed)
    }
}

fn is_turn_end_marker(token: &str) -> bool {
    matches!(token, "right" | "yeah" | "okay" | "sure" | "too" | "anymore")
}

fn is_clause_starter(token: &str) -> bool {
    matches!(
        token,
        "yeah"
            | "so"
            | "but"
            | "however"
            | "actually"
            | "basically"
            | "thank"
            | "well"
            | "now"
            | "because"
    )
}

fn is_and_clause_starter(token: &str) -> bool {
    matches!(
        token,
        "so" | "then"
            | "i"
            | "we"
            | "you"
            | "they"
            | "it"
            | "again"
            | "maybe"
            | "what's"
            | "what"
            | "that's"
            | "that"
            | "also"
            | "now"
    )
}

fn is_non_breaking_prev(token: &str) -> bool {
    matches!(
        token,
        "a" | "an"
            | "the"
            | "to"
            | "of"
            | "in"
            | "on"
            | "for"
            | "with"
            | "at"
            | "by"
            | "from"
            | "into"
            | "about"
            | "that"
            | "which"
            | "who"
            | "this"
            | "these"
            | "those"
            | "my"
            | "your"
            | "our"
            | "their"
            | "his"
            | "her"
            | "its"
            | "i"
            | "you"
            | "we"
            | "they"
            | "he"
            | "she"
            | "it"
            | "is"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "have"
            | "has"
            | "had"
            | "do"
            | "does"
            | "did"
            | "can"
            | "could"
            | "will"
            | "would"
            | "should"
            | "may"
            | "might"
            | "not"
            | "very"
            | "more"
            | "most"
            | "like"
            | "just"
            | "really"
            | "kind"
            | "sort"
            | "lot"
            | "going"
            | "want"
            | "need"
            | "trying"
            | "able"
            | "and"
            | "or"
            | "but"
            | "so"
            | "if"
            | "as"
            | "when"
            | "where"
            | "while"
            | "because"
            | "than"
            | "then"
            | "some"
            | "any"
            | "all"
            | "many"
            | "much"
            | "other"
            | "another"
            | "every"
            | "each"
            | "uh"
            | "um"
            | "there"
            | "here"
    )
}

pub(super) fn ends_sentence(text: &str) -> bool {
    let text = text.trim_end_matches(['"', '\'', '”', '’', '」', '』', ')', '）', ']', '】']);
    if text.ends_with(['?', '!', '。', '！', '？']) {
        return true;
    }
    let Some(stem) = text.strip_suffix('.') else {
        return false;
    };
    if stem.ends_with('.') {
        return false;
    }
    let stem = stem.trim_start_matches(|ch: char| !ch.is_alphanumeric());
    !matches!(
        stem.to_ascii_lowercase().as_str(),
        "mr" | "mrs"
            | "ms"
            | "dr"
            | "prof"
            | "sen"
            | "gov"
            | "rep"
            | "sr"
            | "jr"
            | "st"
            | "vs"
            | "etc"
            | "e.g"
            | "i.e"
            | "no"
    ) && !stem.is_empty()
        && !stem
            .split('.')
            .all(|part| part.len() == 1 && part.as_bytes()[0].is_ascii_alphabetic())
}

pub fn needs_joining_space(left: &str, right: &str) -> bool {
    let Some(first) = right.chars().find(|ch| ch.is_alphanumeric()) else {
        return false;
    };
    let Some(last) = left.chars().rev().find(|ch| ch.is_alphanumeric()) else {
        return false;
    };
    ![last, first].into_iter().all(|ch| matches!(ch,
        '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}'
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(words: &[(&str, u64, u64)]) -> Segment {
        Segment {
            start: Duration::from_millis(words[0].1),
            end: Duration::from_millis(words.last().unwrap().2),
            words: words
                .iter()
                .enumerate()
                .map(|(index, &(text, start, end))| Word {
                    text: text.into(),
                    space_before: index != 0 && text.is_ascii(),
                    start: Duration::from_millis(start),
                    end: Duration::from_millis(end),
                    confidence: None,
                    alternative: None,
                })
                .collect(),
        }
    }

    #[test]
    fn joins_recognition_fragments_and_splits_inside_one_at_a_pause() {
        let document = Transcript {
            duration: Duration::from_secs(8),
            segments: vec![
                segment(&[("You", 0, 250), ("can", 300, 500)]),
                segment(&[
                    ("subscribe.", 600, 950),
                    ("These", 5000, 5300),
                    ("are", 5300, 5500),
                ]),
                segment(&[("today's", 5500, 5900), ("headlines.", 5950, 6500)]),
            ],
        }
        .into_readable_paragraphs();
        assert_eq!(document.segments.len(), 2);
        assert_eq!(document.segments[0].words[2].text, "subscribe.");
        assert!(document.segments[0].words[2].space_before);
        assert_eq!(document.segments[1].start, Duration::from_secs(5));
        assert!(!document.segments[1].words[0].space_before);
        assert_eq!(document.active_word(Duration::from_secs(3)), None);
        assert_eq!(
            document.active_word(Duration::from_millis(5100)),
            Some((1, 0))
        );
        assert_eq!(
            document.active_word(Duration::from_millis(5550)),
            Some((1, 2))
        );
    }

    #[test]
    fn joins_chinese_fragments_and_ignores_abbreviation_periods() {
        let document = Transcript {
            duration: Duration::from_secs(5),
            segments: vec![
                segment(&[("今天", 0, 200)]),
                segment(&[("繼續。", 300, 500), ("Dr.", 600, 800)]),
                segment(&[("Chen", 1800, 2000), ("will", 2000, 2200)]),
            ],
        }
        .into_readable_paragraphs();
        assert_eq!(document.segments.len(), 1);
        assert!(!document.segments[0].words[1].space_before);
        assert!(document.segments[0].words[3].space_before);
    }

    #[test]
    fn splits_long_unpunctuated_run_into_balanced_idempotent_paragraphs() {
        let phrase = [
            "you", "can", "wrap", "your", "head", "around", "these", "things", "and", "see",
            "ahead", "right", "and", "so", "we", "keep", "building", "better", "systems", "today",
        ];
        let mut words = Vec::new();
        for repeat in 0..10 {
            for (idx, token) in phrase.iter().enumerate() {
                let n = (repeat * phrase.len() + idx) as u64;
                words.push(Word {
                    text: (*token).to_owned(),
                    space_before: n != 0,
                    start: Duration::from_millis(n * 250),
                    end: Duration::from_millis(n * 250 + 240),
                    confidence: Some(0.95),
                    alternative: None,
                });
            }
        }
        let original = Transcript {
            duration: Duration::from_secs(60),
            segments: vec![Segment {
                start: words[0].start,
                end: words.last().unwrap().end,
                words: words.clone(),
            }],
        };

        let (split, map) = original.split_long_paragraphs();
        assert!(map.changed());
        assert!(split.segments.len() >= 3);
        for seg in &split.segments {
            assert!(!seg.words[0].space_before);
            let chars: usize = seg
                .words
                .iter()
                .enumerate()
                .map(|(i, w)| word_visual_units(w, i > 0))
                .sum();
            assert!(chars <= MAX_PARAGRAPH_UNITS, "chunk too long: {chars}");
        }
        for (old_col, expected) in words.iter().enumerate() {
            let (new_row, new_col) = map.remap(0, old_col).expect("word should remap");
            assert_eq!(split.segments[new_row].words[new_col].text, expected.text);
        }

        let (resplit, second_map) = split.split_long_paragraphs();
        assert!(!second_map.changed());
        assert_eq!(resplit.segments.len(), map.row_chunks[0].chunks.len());
    }

    #[test]
    fn split_never_tears_apart_multi_word_disagreement_span() {
        use super::super::WordAlternative;
        let mut words: Vec<Word> = (0..120)
            .map(|i| Word {
                text: "example".to_owned(),
                space_before: i != 0,
                start: Duration::from_millis(i as u64 * 250),
                end: Duration::from_millis(i as u64 * 250 + 240),
                confidence: Some(0.9),
                alternative: None,
            })
            .collect();
        // Place a 4-word disagreement span right around the midpoint where a split wants to land.
        for offset in 0..4 {
            words[42 + offset].alternative = Some(WordAlternative {
                text: "other words".to_owned(),
                span_len: 4,
                span_offset: offset,
            });
        }
        let transcript = Transcript {
            duration: Duration::from_secs(35),
            segments: vec![Segment {
                start: words[0].start,
                end: words.last().unwrap().end,
                words,
            }],
        };

        let (split, _) = transcript.split_long_paragraphs();
        assert!(split.segments.len() >= 2);
        for seg in &split.segments {
            assert!(
                seg.words[0]
                    .alternative
                    .as_ref()
                    .is_none_or(|alt| alt.span_offset == 0),
                "segment started mid-alternative"
            );
        }
    }

    #[test]
    fn split_prefers_pause_and_clause_over_non_breaking_words() {
        let mut words = Vec::new();
        let mut t = 0u64;
        for i in 0..90 {
            let text = if i == 44 {
                "problem,"
            } else if i == 45 {
                "because"
            } else {
                "wording"
            };
            let gap = if i == 45 { 500 } else { 10 };
            let start = t + gap;
            let end = start + 220;
            t = end;
            words.push(Word {
                text: text.to_owned(),
                space_before: i != 0,
                start: Duration::from_millis(start),
                end: Duration::from_millis(end),
                confidence: None,
                alternative: None,
            });
        }
        let transcript = Transcript {
            duration: Duration::from_millis(t),
            segments: vec![Segment {
                start: words[0].start,
                end: words.last().unwrap().end,
                words,
            }],
        };

        let (split, _) = transcript.split_long_paragraphs();
        assert_eq!(split.segments.len(), 2);
        assert_eq!(split.segments[0].words.last().unwrap().text, "problem,");
        assert_eq!(split.segments[1].words[0].text, "because");
    }

    #[test]
    fn split_accounts_for_wide_cjk_characters() {
        let words: Vec<Word> = (0..160)
            .map(|i| Word {
                text: "測試".to_owned(),
                space_before: false,
                start: Duration::from_millis(i as u64 * 200),
                end: Duration::from_millis(i as u64 * 200 + 180),
                confidence: None,
                alternative: None,
            })
            .collect();
        let transcript = Transcript {
            duration: Duration::from_secs(35),
            segments: vec![Segment {
                start: words[0].start,
                end: words.last().unwrap().end,
                words,
            }],
        };

        let (split, map) = transcript.split_long_paragraphs();
        assert!(map.changed());
        assert!(split.segments.len() >= 2);
        assert!(map.remap(0, 159).is_some());
        assert_eq!(map.remap(0, 160), None);
        assert_eq!(map.remap(1, 0), None);
    }

    #[test]
    fn ends_sentence_handles_quoted_abbreviations_initialisms_and_ellipses() {
        for non_terminal in [
            "Dr.", "\"Dr.", "(vs.", "U.S.", "\"U.S.", "Jr.", "Sr.", "St.", "Sen.", "Gov.",
            "Rep.", "e.g.", "wait...", ".",
        ] {
            assert!(
                !ends_sentence(non_terminal),
                "expected {non_terminal:?} not to end a sentence"
            );
        }
        for terminal in ["world.", "\"Hello.\"", "(done.)", "really?", "stop!", "結束。"] {
            assert!(
                ends_sentence(terminal),
                "expected {terminal:?} to end a sentence"
            );
        }
    }
}
