pub(super) struct TimedToken {
    pub(super) bytes: std::ops::Range<usize>,
    pub(super) start: u64,
    pub(super) end: u64,
}

pub(super) struct DtwToken {
    pub(super) bytes: std::ops::Range<usize>,
    pub(super) start: Option<u64>,
    pub(super) estimated_duration: u64,
}

pub(super) fn dtw_intervals(
    text: &str,
    tokens: &[DtwToken],
    chunk_offset: u64,
    earliest: u64,
    duration: u64,
) -> Option<Vec<TimedToken>> {
    let mut starts = tokens.iter().map(|token| token.start);
    let first = starts.next()??;
    // A missing or regressing alignment uses the original timestamps for this segment.
    starts.try_fold(first, |previous, start| {
        start.filter(|start| *start >= previous && *start <= duration)
    })?;
    let last = tokens.last()?.start?;
    if first >= duration || last < earliest || (first == chunk_offset && last == chunk_offset) {
        return None;
    }

    let mut result = Vec::with_capacity(tokens.len());
    for (index, token) in tokens.iter().enumerate() {
        let start = token.start?.max(earliest);
        let next = tokens.get(index + 1).and_then(|token| token.start);
        let estimated_end = start.saturating_add(token.estimated_duration.clamp(80, 600));
        let end = match next {
            Some(next) if next.saturating_sub(start) <= 750 => next.max(start),
            Some(_) | None => estimated_end.min(duration),
        };
        // Leading spaces are tokenization artifacts and do not delay the start of a word.
        let byte_start = text
            .get(token.bytes.clone())
            .map_or(token.bytes.start, |piece| {
                token.bytes.end - piece.trim_start().len()
            });
        if byte_start < token.bytes.end {
            result.push(TimedToken {
                bytes: byte_start..token.bytes.end,
                start,
                end,
            });
        }
    }
    Some(result)
}

pub(super) fn boundary_time(
    offset: usize,
    is_end: bool,
    length: usize,
    tokens: &[TimedToken],
    start: u64,
    end: u64,
) -> u64 {
    let index = tokens.partition_point(|token| {
        token.bytes.end < offset || (!is_end && token.bytes.end == offset)
    });
    let left = index.checked_sub(1).map(|i| &tokens[i]);
    let right = tokens.get(index);
    if let Some(token) = right
        && offset >= token.bytes.start
        && (offset > token.bytes.start || !is_end)
    {
        return interpolate(
            offset,
            token.bytes.start,
            token.bytes.end,
            token.start,
            token.end,
        );
    }
    let (left_byte, left_time) = left.map_or((0, start), |token| (token.bytes.end, token.end));
    let (right_byte, right_time) =
        right.map_or((length, end), |token| (token.bytes.start, token.start));
    interpolate(offset, left_byte, right_byte, left_time, right_time)
}

fn interpolate(offset: usize, left: usize, right: usize, start: u64, end: u64) -> u64 {
    if right <= left || offset <= left {
        return start;
    }
    if offset >= right {
        return end;
    }
    let span = u128::from(end.saturating_sub(start));
    let numerator = span * (offset - left) as u128;
    let delta = (numerator / (right - left) as u128) as u64;
    start.saturating_add(delta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dtw_places_words_after_music_without_extending_the_previous_word() {
        let text = " how. These are";
        let anchors = [
            DtwToken {
                bytes: 0..4,
                start: Some(6960),
                estimated_duration: 130,
            },
            DtwToken {
                bytes: 4..5,
                start: Some(7380),
                estimated_duration: 90,
            },
            DtwToken {
                bytes: 5..11,
                start: Some(13400),
                estimated_duration: 650,
            },
            DtwToken {
                bytes: 11..15,
                start: Some(13620),
                estimated_duration: 420,
            },
        ];
        let tokens = dtw_intervals(text, &anchors, 0, 6500, 20000).unwrap();
        let words = super::super::split_words(text, &tokens, 6960, 14040, &[]);
        assert_eq!(words[0].end.as_millis(), 7380);
        assert_eq!(words[1].start.as_millis(), 13400);
        assert_eq!(words[1].end.as_millis(), 13620);
        assert!(tokens[1].end < tokens[2].start);
    }

    #[test]
    fn rejects_missing_or_regressing_dtw_points() {
        for next in [None, Some(100)] {
            let anchors = [
                DtwToken {
                    bytes: 0..1,
                    start: Some(200),
                    estimated_duration: 80,
                },
                DtwToken {
                    bytes: 1..2,
                    start: next,
                    estimated_duration: 80,
                },
            ];
            assert!(dtw_intervals("ab", &anchors, 0, 0, 300).is_none());
        }

        // All-zero raw DTW points on a non-zero VAD chunk arrive shifted by chunk_offset.
        let shifted_zero = [
            DtwToken {
                bytes: 0..1,
                start: Some(30_000),
                estimated_duration: 80,
            },
            DtwToken {
                bytes: 1..2,
                start: Some(30_000),
                estimated_duration: 80,
            },
        ];
        assert!(dtw_intervals("ab", &shifted_zero, 30_000, 30_000, 40_000).is_none());
    }

    #[test]
    fn preserves_silence_between_adjacent_tokens() {
        let tokens = [
            TimedToken {
                bytes: 0..4,
                start: 100,
                end: 400,
            },
            TimedToken {
                bytes: 4..8,
                start: 600,
                end: 900,
            },
        ];
        assert_eq!(boundary_time(4, true, 8, &tokens, 0, 1_000), 400);
        assert_eq!(boundary_time(4, false, 8, &tokens, 0, 1_000), 600);
    }

    #[test]
    fn interpolates_missing_times_using_nearby_anchors() {
        let tokens = [
            TimedToken {
                bytes: 0..2,
                start: 100,
                end: 300,
            },
            TimedToken {
                bytes: 6..8,
                start: 700,
                end: 900,
            },
        ];
        assert_eq!(boundary_time(4, false, 8, &tokens, 0, 1_000), 500);
        assert_eq!(boundary_time(2, false, 8, &tokens, 0, 1_000), 300);
        assert_eq!(boundary_time(6, true, 8, &tokens, 0, 1_000), 700);
    }

    #[test]
    fn keeps_character_boundaries_when_tokens_split_utf8() {
        let tokens = [
            TimedToken {
                bytes: 0..2,
                start: 100,
                end: 200,
            },
            TimedToken {
                bytes: 2..6,
                start: 200,
                end: 600,
            },
        ];
        assert_eq!(
            boundary_time("你".len(), true, "你好".len(), &tokens, 0, 700),
            300
        );
    }

    #[test]
    fn falls_back_to_segment_time_without_tokens() {
        assert_eq!(boundary_time(0, false, 10, &[], 100, 1_100), 100);
        assert_eq!(boundary_time(5, false, 10, &[], 100, 1_100), 600);
        assert_eq!(boundary_time(10, true, 10, &[], 100, 1_100), 1_100);
        let words = super::super::split_words("final word", &[], 5_000, 5_000, &[]);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "final");
        assert_eq!(words[1].text, "word");
    }
}
