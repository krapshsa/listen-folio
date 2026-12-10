use super::{Segment, Transcript, Word};
use std::time::Duration;

const LONG_GAP: Duration = Duration::from_secs(2);
const SENTENCE_GAP: Duration = Duration::from_millis(900);
const PARAGRAPH_DURATION: Duration = Duration::from_secs(28);
const PARAGRAPH_CHARACTERS: usize = 220;
const PARAGRAPH_SENTENCES: usize = 3;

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
                paragraph_characters += word.text.chars().count() + usize::from(word.space_before);
                paragraph.push(word);
            }
        }
        push_paragraph(&mut segments, &mut paragraph);

        Self {
            duration: self.duration,
            segments,
        }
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

fn ends_sentence(text: &str) -> bool {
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
}
