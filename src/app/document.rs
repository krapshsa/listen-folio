use gpui::SharedString;
use listenfolio_transcription::transcript::{Segment, Transcript, Word};
use std::{ops::Range, sync::Arc, time::Duration};

const CUE_MAX_DURATION: Duration = Duration::from_secs(6);
const CUE_PAUSE_GAP: Duration = Duration::from_millis(900);
const CUE_TRAIL_LINGER: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WordSpan {
    pub(super) row: usize,
    pub(super) start_column: usize,
    pub(super) end_column: usize,
}

impl WordSpan {
    pub(super) const fn single(row: usize, column: usize) -> Self {
        Self {
            row,
            start_column: column,
            end_column: column,
        }
    }

    pub(super) const fn is_merged(self) -> bool {
        self.end_column > self.start_column
    }

    pub(super) const fn is_phrase(self) -> bool {
        self.end_column > self.start_column
    }

    pub(super) const fn row_and_start(self) -> (usize, usize) {
        (self.row, self.start_column)
    }

    pub(super) const fn contains(self, row: usize, column: usize) -> bool {
        self.row == row && column >= self.start_column && column <= self.end_column
    }

    pub(super) const fn overlaps(self, other: Self) -> bool {
        self.row == other.row
            && self.start_column <= other.end_column
            && other.start_column <= self.end_column
    }

    pub(super) const fn word_count(self) -> usize {
        self.end_column.saturating_sub(self.start_column) + 1
    }

    pub(super) const fn removed_count(self) -> usize {
        self.end_column.saturating_sub(self.start_column)
    }
}

#[derive(Clone)]
pub(super) struct Paragraph {
    pub(super) text: SharedString,
    pub(super) word_ranges: Arc<[Range<usize>]>,
}

pub(super) fn column_at(
    word_ranges: &[Range<usize>],
    column_offset: usize,
    index: usize,
) -> Option<usize> {
    word_ranges
        .iter()
        .position(|range| range.contains(&index))
        .map(|local| column_offset + local)
}

/// Splits a word or merged span into `(leading_punct, core, trailing_punct)`.
///
/// Inner marks (`don't`, `red-headed`, or punctuation between merged words) stay
/// inside `core`. Pure-punctuation tokens keep the full text as `core`.
pub(super) fn split_outer_punctuation(text: &str) -> (&str, &str, &str) {
    let Some(first_alnum) = text.find(char::is_alphanumeric) else {
        return ("", text, "");
    };
    let last_alnum = text
        .rfind(char::is_alphanumeric)
        .map_or(first_alnum, |idx| {
            idx + text[idx..].chars().next().map_or(0, char::len_utf8)
        });
    (
        &text[..first_alnum],
        &text[first_alnum..last_alnum],
        &text[last_alnum..],
    )
}

/// Re-attaches preserved outer punctuation around `replacement` without
/// duplicating punctuation the user explicitly typed at the corresponding edge.
pub(super) fn apply_outer_punctuation(original: &str, replacement: &str) -> String {
    if !replacement.chars().any(char::is_alphanumeric) {
        return replacement.to_owned();
    }
    let (prefix, _, suffix) = split_outer_punctuation(original);
    let (rep_prefix, _, rep_suffix) = split_outer_punctuation(replacement);
    let mut out = String::with_capacity(prefix.len() + replacement.len() + suffix.len());
    if rep_prefix.is_empty() {
        out.push_str(prefix);
    }
    out.push_str(replacement);
    if rep_suffix.is_empty() {
        out.push_str(suffix);
    }
    out
}

impl Paragraph {
    fn new(segment: &Segment) -> Self {
        let mut text = String::new();
        let word_ranges = segment
            .words
            .iter()
            .map(|word| {
                if word.space_before {
                    text.push(' ');
                }
                let start = text.len();
                text.push_str(&word.text);
                start..text.len()
            })
            .collect();
        Self {
            text: text.into(),
            word_ranges,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SubtitleCue {
    pub(super) row: usize,
    pub(super) column_offset: usize,
    pub(super) start: Duration,
    pub(super) end: Duration,
    pub(super) text: SharedString,
    pub(super) word_ranges: Arc<[Range<usize>]>,
}

impl SubtitleCue {
    pub(super) fn range_for_column(&self, column: usize) -> Option<Range<usize>> {
        column
            .checked_sub(self.column_offset)
            .and_then(|local| self.word_ranges.get(local).cloned())
    }

    fn from_words(row: usize, column_offset: usize, words: &[Word]) -> Option<Self> {
        let first = words.first()?;
        let last = words.last()?;
        let mut text = String::new();
        let word_ranges = words
            .iter()
            .enumerate()
            .map(|(index, word)| {
                if index > 0 && word.space_before {
                    text.push(' ');
                }
                let start = text.len();
                text.push_str(&word.text);
                start..text.len()
            })
            .collect();
        Some(Self {
            row,
            column_offset,
            start: first.start,
            end: last.end.max(first.start.saturating_add(Duration::from_millis(1))),
            text: text.into(),
            word_ranges,
        })
    }
}

pub(super) fn next_cue_len(words: &[Word]) -> usize {
    let Some(first) = words.first() else {
        return 0;
    };
    words
        .windows(2)
        .position(|pair| {
            pair[1].start.saturating_sub(first.start) >= CUE_MAX_DURATION
                || pair[1].start.saturating_sub(pair[0].end) >= CUE_PAUSE_GAP
        })
        .map_or(words.len(), |index| index + 1)
}

fn build_cues(transcript: &Transcript) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    for (row, segment) in transcript.segments.iter().enumerate() {
        let mut offset = 0;
        let mut remaining = segment.words.as_slice();
        while !remaining.is_empty() {
            let count = next_cue_len(remaining);
            let (slice, rest) = remaining.split_at(count);
            if let Some(cue) = SubtitleCue::from_words(row, offset, slice) {
                cues.push(cue);
            }
            offset += count;
            remaining = rest;
        }
    }
    cues
}

#[derive(Clone)]
pub(super) struct Document {
    pub(super) transcript: Transcript,
    pub(super) paragraphs: Vec<Paragraph>,
    pub(super) cues: Vec<SubtitleCue>,
}

impl Document {
    pub(super) fn new(transcript: Transcript) -> Self {
        Self::from_paragraphs(transcript.into_readable_paragraphs())
    }

    pub(super) fn from_paragraphs(transcript: Transcript) -> Self {
        let paragraphs = transcript.segments.iter().map(Paragraph::new).collect();
        let cues = build_cues(&transcript);
        Self {
            transcript,
            paragraphs,
            cues,
        }
    }

    pub(super) fn cue_at(&self, position: Duration) -> Option<&SubtitleCue> {
        let index = self
            .cues
            .partition_point(|cue| cue.start <= position)
            .checked_sub(1)?;
        let cue = &self.cues[index];
        let linger_end = cue.end.saturating_add(CUE_TRAIL_LINGER);
        let visible_end = self
            .cues
            .get(index + 1)
            .map_or(linger_end, |next| linger_end.min(next.start));
        (position < visible_end).then_some(cue)
    }

    pub(super) fn cue_for_word(&self, row: usize, column: usize) -> Option<&SubtitleCue> {
        self.cues.iter().find(|cue| {
            cue.row == row
                && column >= cue.column_offset
                && column < cue.column_offset + cue.word_ranges.len()
        })
    }

    pub(super) fn plain_text(&self) -> String {
        let capacity = self
            .paragraphs
            .iter()
            .map(|paragraph| paragraph.text.len() + 2)
            .sum::<usize>()
            + 1;
        let mut out = String::with_capacity(capacity);
        for (index, paragraph) in self.paragraphs.iter().enumerate() {
            if index > 0 {
                out.push_str("\n\n");
            }
            out.push_str(&paragraph.text);
        }
        out.push('\n');
        out
    }

    pub(super) fn range_text(&self, span: WordSpan) -> Option<String> {
        let words = self
            .transcript
            .segments
            .get(span.row)?
            .words
            .get(span.start_column..=span.end_column)?;
        let mut text = String::new();
        for (index, word) in words.iter().enumerate() {
            if index > 0 && word.space_before {
                text.push(' ');
            }
            text.push_str(&word.text);
        }
        Some(text)
    }

    pub(super) fn editable_range_text(&self, span: WordSpan) -> Option<String> {
        let raw = self.range_text(span)?;
        Some(split_outer_punctuation(&raw).1.to_owned())
    }

    pub(super) fn disagreement_span(&self, row: usize, column: usize) -> Option<WordSpan> {
        let segment = self.transcript.segments.get(row)?;
        let alt = segment.words.get(column)?.alternative.as_ref()?;
        let start_column = column.checked_sub(alt.span_offset)?;
        let end_column = start_column
            .saturating_add(alt.span_len.max(1) - 1)
            .min(segment.words.len().checked_sub(1)?);
        (start_column <= end_column).then_some(WordSpan {
            row,
            start_column,
            end_column,
        })
    }

    pub(super) fn alternative_for(&self, span: WordSpan) -> Option<&str> {
        let words = self.transcript.segments.get(span.row)?.words.as_slice();
        let word = words.get(span.start_column)?;
        let alt = word.alternative.as_ref()?;
        let expected = self.disagreement_span(span.row, span.start_column)?;
        (expected == span).then(|| split_outer_punctuation(alt.text.as_str()).1)
    }

    pub(super) fn replace_word_range(&mut self, span: WordSpan, replacement: String) -> bool {
        let Some(segment) = self.transcript.segments.get_mut(span.row) else {
            return false;
        };
        if span.start_column > span.end_column || span.end_column >= segment.words.len() {
            return false;
        }
        let Some(paragraph) = self.paragraphs.get_mut(span.row) else {
            return false;
        };
        // Clear any multi-word disagreement metadata overlapping the edited range so no stale
        // sibling span_offset/span_len survives a partial edit.
        let mut clear_ranges = Vec::new();
        for col in span.start_column..=span.end_column {
            if let Some(alt) = &segment.words[col].alternative {
                let start = col.saturating_sub(alt.span_offset);
                let end = start
                    .saturating_add(alt.span_len.max(1) - 1)
                    .min(segment.words.len() - 1);
                clear_ranges.push(start..=end);
            }
        }
        for range in clear_ranges {
            for col in range {
                segment.words[col].alternative = None;
            }
        }
        let first_start = segment.words[span.start_column].start;
        let last_end = segment.words[span.end_column].end.max(first_start);
        let merged = &mut segment.words[span.start_column];
        merged.text = replacement;
        merged.end = last_end;
        merged.confidence = None;
        merged.alternative = None;
        if span.is_merged() {
            segment
                .words
                .drain((span.start_column + 1)..=span.end_column);
        }
        *paragraph = Paragraph::new(segment);
        self.cues = build_cues(&self.transcript);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use listenfolio_transcription::transcript::Word;
    use std::time::Duration;

    #[test]
    fn paragraphs_keep_distinct_text_and_seek_ranges() {
        let word = |text: &str, space_before, start, end| Word {
            text: text.to_owned(),
            space_before,
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            confidence: None,
            alternative: None,
        };
        let document = Document::new(Transcript {
            duration: Duration::from_secs(5),
            segments: vec![
                Segment {
                    start: Duration::ZERO,
                    end: Duration::from_secs(1),
                    words: vec![
                        word("語", false, 0, 200),
                        word("音", false, 200, 400),
                        word("test", true, 400, 1000),
                    ],
                },
                Segment {
                    start: Duration::from_secs(3),
                    end: Duration::from_secs(5),
                    words: vec![
                        word("Next", false, 3000, 3500),
                        word("paragraph.", true, 3500, 5000),
                    ],
                },
            ],
        });

        assert_eq!(document.plain_text(), "語音 test\n\nNext paragraph.\n");
        assert_eq!(document.paragraphs[0].text.as_ref(), "語音 test");
        assert_eq!(document.paragraphs[1].text.as_ref(), "Next paragraph.");
        assert_eq!(column_at(&document.paragraphs[0].word_ranges, 0, "語音".len()), None);
        for (row, column) in [(0, 1), (1, 0), (1, 1), (0, 2)] {
            let start = document.transcript.segments[row].words[column].start;
            assert_eq!(document.transcript.active_word(start), Some((row, column)));
            let paragraph = &document.paragraphs[row];
            assert_eq!(
                &paragraph.text.as_ref()[paragraph.word_ranges[column].clone()],
                document.transcript.segments[row].words[column].text
            );
            assert_eq!(
                column_at(&paragraph.word_ranges, 0, paragraph.word_ranges[column].start),
                Some(column)
            );
        }

        let mut editable = document;
        assert!(editable.replace_word_range(WordSpan::single(0, 2), "demo".to_owned()));
        assert_eq!(editable.paragraphs[0].text.as_ref(), "語音 demo");
        assert_eq!(editable.cues[0].text.as_ref(), "語音 demo");
        assert!(!editable.replace_word_range(WordSpan::single(99, 0), "noop".to_owned()));
        assert!(!editable.replace_word_range(WordSpan::single(0, 99), "noop".to_owned()));
    }

    #[test]
    fn subtitle_cues_span_word_gaps_and_hide_during_silence() {
        let word = |text: &str, space_before, start, end| Word {
            text: text.to_owned(),
            space_before,
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            confidence: None,
            alternative: None,
        };
        let document = Document::from_paragraphs(Transcript {
            duration: Duration::from_secs(6),
            segments: vec![Segment {
                start: Duration::from_millis(500),
                end: Duration::from_millis(4500),
                words: vec![
                    word("Hello", false, 500, 900),
                    word("world", true, 1050, 1500),
                    word("again", true, 3000, 3600),
                ],
            }],
        });

        assert_eq!(document.cues.len(), 2);
        assert_eq!(document.cue_at(Duration::from_millis(400)), None);
        let first = document.cue_at(Duration::from_millis(950)).unwrap();
        assert_eq!(first.text.as_ref(), "Hello world");
        assert_eq!(first.column_offset, 0);
        assert_eq!(first.range_for_column(1), Some(6..11));
        assert_eq!(document.cue_at(Duration::from_millis(2000)), None);
        let second = document.cue_at(Duration::from_millis(3100)).unwrap();
        assert_eq!(second.text.as_ref(), "again");
        assert_eq!(second.column_offset, 2);
        assert_eq!(second.range_for_column(2), Some(0..5));
        assert_eq!(
            document.cue_for_word(0, 2).map(|cue| cue.text.as_ref()),
            Some("again")
        );
    }

    #[test]
    fn merges_split_words_while_preserving_combined_audio_span() {
        let word = |text: &str, space_before, start, end, confidence| Word {
            text: text.to_owned(),
            space_before,
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            confidence,
            alternative: None,
        };
        let mut document = Document::from_paragraphs(Transcript {
            duration: Duration::from_secs(4),
            segments: vec![Segment {
                start: Duration::from_millis(100),
                end: Duration::from_millis(2600),
                words: vec![
                    word("We", false, 100, 300, Some(0.95)),
                    word("use", true, 300, 600, Some(0.92)),
                    word("ed", true, 650, 900, Some(0.4)),
                    word("vidia", true, 900, 1400, Some(0.5)),
                    word("chips.", true, 1500, 2600, Some(0.91)),
                ],
            }],
        });

        let span = WordSpan {
            row: 0,
            start_column: 2,
            end_column: 3,
        };
        assert_eq!(document.range_text(span).as_deref(), Some("ed vidia"));
        assert!(document.replace_word_range(span, "Nvidia".to_owned()));

        assert_eq!(document.paragraphs[0].text.as_ref(), "We use Nvidia chips.");
        assert_eq!(document.cues[0].text.as_ref(), "We use Nvidia chips.");
        let merged = &document.transcript.segments[0].words[2];
        assert_eq!(merged.text, "Nvidia");
        assert!(merged.space_before);
        assert_eq!(merged.start, Duration::from_millis(650));
        assert_eq!(merged.end, Duration::from_millis(1400));
        assert!(!merged.needs_review());
        assert_eq!(
            document.transcript.active_word(Duration::from_millis(700)),
            Some((0, 2))
        );
        assert_eq!(
            document.transcript.active_word(Duration::from_millis(1200)),
            Some((0, 2))
        );
        assert_eq!(
            document.transcript.active_word(Duration::from_millis(1600)),
            Some((0, 3))
        );

        assert!(!document.replace_word_range(
            WordSpan {
                row: 0,
                start_column: 3,
                end_column: 2,
            },
            "invalid".to_owned(),
        ));
        assert!(!document.replace_word_range(
            WordSpan {
                row: 0,
                start_column: 2,
                end_column: 9,
            },
            "invalid".to_owned(),
        ));
    }

    #[test]
    fn resolves_and_clears_multi_word_disagreement_alternatives() {
        use listenfolio_transcription::transcript::WordAlternative;
        let mut document = Document::from_paragraphs(Transcript {
            duration: Duration::from_secs(3),
            segments: vec![Segment {
                start: Duration::from_millis(100),
                end: Duration::from_millis(1500),
                words: vec![
                    Word {
                        text: "is".to_owned(),
                        space_before: false,
                        start: Duration::from_millis(100),
                        end: Duration::from_millis(400),
                        confidence: Some(1.0),
                        alternative: Some(WordAlternative {
                            text: "isn't formed".to_owned(),
                            span_len: 2,
                            span_offset: 0,
                        }),
                    },
                    Word {
                        text: "informed".to_owned(),
                        space_before: true,
                        start: Duration::from_millis(400),
                        end: Duration::from_millis(900),
                        confidence: Some(0.96),
                        alternative: Some(WordAlternative {
                            text: "isn't formed".to_owned(),
                            span_len: 2,
                            span_offset: 1,
                        }),
                    },
                ],
            }],
        });

        let expected = WordSpan {
            row: 0,
            start_column: 0,
            end_column: 1,
        };
        assert_eq!(document.disagreement_span(0, 0), Some(expected));
        assert_eq!(document.disagreement_span(0, 1), Some(expected));
        assert_eq!(document.alternative_for(expected), Some("isn't formed"));
        assert_eq!(document.alternative_for(WordSpan::single(0, 0)), None);

        assert!(document.replace_word_range(WordSpan::single(0, 0), "isn't".to_owned()));
        assert_eq!(document.disagreement_span(0, 1), None);
        assert!(!document.transcript.segments[0].words[1].needs_review());
    }

    #[test]
    fn splits_and_reattaches_outer_punctuation_without_duplicating_user_marks() {
        assert_eq!(split_outer_punctuation("birds."), ("", "birds", "."));
        assert_eq!(split_outer_punctuation("-You"), ("-", "You", ""));
        assert_eq!(split_outer_punctuation("\"don't!\""), ("\"", "don't", "!\""));
        assert_eq!(split_outer_punctuation("測試。"), ("", "測試", "。"));
        assert_eq!(split_outer_punctuation("..."), ("", "...", ""));

        assert_eq!(apply_outer_punctuation("birds.", "brothers"), "brothers.");
        assert_eq!(apply_outer_punctuation("birds.", "brothers?"), "brothers?");
        assert_eq!(apply_outer_punctuation("-You", "We"), "-We");
        assert_eq!(apply_outer_punctuation("\"don't!\"", "won't"), "\"won't!\"");
        assert_eq!(apply_outer_punctuation("birds.", "."), ".");
    }

    #[test]
    fn subtitle_cue_shares_word_ranges_and_saturates_extreme_timestamps() {
        let word = Word {
            text: "max".into(),
            space_before: false,
            start: Duration::MAX,
            end: Duration::MAX,
            confidence: None,
            alternative: None,
        };
        let cue = SubtitleCue::from_words(0, 0, &[word]).unwrap();
        let cloned = cue.clone();
        assert_eq!(cue.end, Duration::MAX);
        assert!(Arc::ptr_eq(&cue.word_ranges, &cloned.word_ranges));
    }
}
