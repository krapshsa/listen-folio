use gpui::SharedString;
use listenfolio_transcription::transcript::{Segment, Transcript, Word};
use std::{ops::Range, time::Duration};

const CUE_MAX_DURATION: Duration = Duration::from_secs(6);
const CUE_PAUSE_GAP: Duration = Duration::from_millis(900);
const CUE_TRAIL_LINGER: Duration = Duration::from_millis(250);

#[derive(Clone)]
pub(super) struct Paragraph {
    pub(super) text: SharedString,
    pub(super) word_ranges: Vec<Range<usize>>,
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
    pub(super) word_ranges: Vec<Range<usize>>,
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
            end: last.end.max(first.start + Duration::from_millis(1)),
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
        self.paragraphs
            .iter()
            .map(|paragraph| paragraph.text.as_ref())
            .collect::<Vec<_>>()
            .join("\n\n")
            + "\n"
    }

    pub(super) fn replace_word(&mut self, row: usize, column: usize, replacement: String) -> bool {
        let Some(segment) = self.transcript.segments.get_mut(row) else {
            return false;
        };
        let Some(word) = segment.words.get_mut(column) else {
            return false;
        };
        let Some(paragraph) = self.paragraphs.get_mut(row) else {
            return false;
        };
        word.text = replacement;
        word.confidence = None;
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
        assert!(editable.replace_word(0, 2, "demo".to_owned()));
        assert_eq!(editable.paragraphs[0].text.as_ref(), "語音 demo");
        assert_eq!(editable.cues[0].text.as_ref(), "語音 demo");
        assert!(!editable.replace_word(99, 0, "noop".to_owned()));
        assert!(!editable.replace_word(0, 99, "noop".to_owned()));
    }

    #[test]
    fn subtitle_cues_span_word_gaps_and_hide_during_silence() {
        let word = |text: &str, space_before, start, end| Word {
            text: text.to_owned(),
            space_before,
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            confidence: None,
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
}
