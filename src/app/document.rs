use gpui::SharedString;
use listenfolio_transcription::transcript::{Segment, Transcript};
use std::ops::Range;

#[derive(Clone)]
pub(super) struct Paragraph {
    pub(super) text: SharedString,
    pub(super) word_ranges: Vec<Range<usize>>,
}

impl Paragraph {
    pub(super) fn column_at(&self, index: usize) -> Option<usize> {
        self.word_ranges
            .iter()
            .position(|range| range.contains(&index))
    }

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

#[derive(Clone)]
pub(super) struct Document {
    pub(super) transcript: Transcript,
    pub(super) paragraphs: Vec<Paragraph>,
}

impl Document {
    pub(super) fn new(transcript: Transcript) -> Self {
        Self::from_paragraphs(transcript.into_readable_paragraphs())
    }

    pub(super) fn from_paragraphs(transcript: Transcript) -> Self {
        let paragraphs = transcript.segments.iter().map(Paragraph::new).collect();
        Self {
            transcript,
            paragraphs,
        }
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
        assert_eq!(document.paragraphs[0].column_at("語音".len()), None);
        for (row, column) in [(0, 1), (1, 0), (1, 1), (0, 2)] {
            let start = document.transcript.segments[row].words[column].start;
            assert_eq!(document.transcript.active_word(start), Some((row, column)));
            let paragraph = &document.paragraphs[row];
            assert_eq!(
                &paragraph.text.as_ref()[paragraph.word_ranges[column].clone()],
                document.transcript.segments[row].words[column].text
            );
            assert_eq!(
                paragraph.column_at(paragraph.word_ranges[column].start),
                Some(column)
            );
        }

        let mut editable = document;
        assert!(editable.replace_word(0, 2, "demo".to_owned()));
        assert_eq!(editable.paragraphs[0].text.as_ref(), "語音 demo");
        assert!(!editable.replace_word(99, 0, "noop".to_owned()));
        assert!(!editable.replace_word(0, 99, "noop".to_owned()));
    }
}
