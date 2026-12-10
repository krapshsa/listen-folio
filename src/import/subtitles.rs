use listenfolio_transcription::transcript::{
    Segment, Transcript, Word, needs_joining_space, split_word_pieces,
};
use std::time::Duration;

const WINDOW_MARGIN_MS: u64 = 2_500;
const MAX_WINDOW_WORDS: usize = 240;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleCue {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

pub fn parse_subtitles(content: &str) -> Vec<SubtitleCue> {
    let cleaned = content
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut cues: Vec<SubtitleCue> = Vec::new();
    let mut block: Vec<&str> = Vec::new();

    for line in cleaned.split('\n').chain(std::iter::once("")) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            push_cue_block(&block, &mut cues);
            block.clear();
        } else {
            block.push(trimmed);
        }
    }
    cues
}

fn push_cue_block(lines: &[&str], cues: &mut Vec<SubtitleCue>) {
    if lines.is_empty() || is_vtt_metadata_block(lines[0]) {
        return;
    }
    let Some(time_line_index) = lines.iter().position(|line| line.contains("-->")) else {
        return;
    };
    let Some((start, end)) = parse_time_range(lines[time_line_index]) else {
        return;
    };
    let body = join_cue_lines(&lines[time_line_index + 1..]);
    if body.is_empty() {
        return;
    }
    let deduped = trim_rolling_duplicate(cues.last(), &body, start);
    if deduped.is_empty() {
        return;
    }
    cues.push(SubtitleCue {
        start,
        end: end.max(start),
        text: deduped,
    });
}

pub fn align_with_transcript(cues: &[SubtitleCue], whisper: &Transcript) -> Transcript {
    if cues.is_empty() {
        return whisper.clone();
    }
    let whisper_words: Vec<TimedWhisperWord> = whisper
        .segments
        .iter()
        .flat_map(|segment| segment.words.iter())
        .map(|word| TimedWhisperWord {
            norm: normalize_word(&word.text),
            start_ms: word.start.as_millis() as u64,
            end_ms: word.end.as_millis() as u64,
        })
        .collect();
    let duration_ms = whisper.duration.as_millis() as u64;
    let mut cursor = 0usize;
    let mut prev_end_ms = 0u64;
    let mut segments = Vec::with_capacity(cues.len());

    for cue in cues {
        let cue_words = split_cue_words(&cue.text);
        if cue_words.is_empty() {
            continue;
        }
        let cue_start_ms = (cue.start.as_millis() as u64).min(duration_ms);
        let cue_end_ms = (cue.end.as_millis() as u64)
            .max(cue_start_ms)
            .min(duration_ms);
        let (window_start_idx, window_end_idx) =
            find_window(&whisper_words, cursor, cue_start_ms, cue_end_ms);
        let (matched, last_matched_offset) =
            align_cue_to_window(&cue_words, &whisper_words[window_start_idx..window_end_idx]);
        if let Some(offset) = last_matched_offset {
            cursor = (window_start_idx + offset + 1).min(whisper_words.len());
        }
        let timed_words = build_timed_words(
            &cue_words,
            &matched,
            CueBounds {
                cue_start_ms,
                cue_end_ms,
                prev_end_ms,
                duration_ms,
            },
        );
        if let (Some(first), Some(last)) = (timed_words.first(), timed_words.last()) {
            prev_end_ms = last.end.as_millis() as u64;
            segments.push(Segment {
                start: first.start,
                end: last.end,
                words: timed_words,
            });
        }
    }

    if segments.is_empty() {
        return whisper.clone();
    }
    Transcript {
        duration: whisper.duration,
        segments,
    }
}

struct CueWord {
    text: String,
    norm: String,
    space_before: bool,
    weight: u64,
}

struct TimedWhisperWord {
    norm: String,
    start_ms: u64,
    end_ms: u64,
}

#[derive(Clone, Copy)]
struct CueBounds {
    cue_start_ms: u64,
    cue_end_ms: u64,
    prev_end_ms: u64,
    duration_ms: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    SkipCue,
    SkipWhisper,
    Match1To1,
    Match1To2,
    Match2To1,
}

fn find_window(
    words: &[TimedWhisperWord],
    cursor: usize,
    cue_start_ms: u64,
    cue_end_ms: u64,
) -> (usize, usize) {
    if cursor >= words.len() {
        return (words.len(), words.len());
    }
    let low_time = cue_start_ms.saturating_sub(WINDOW_MARGIN_MS);
    let high_time = cue_end_ms.saturating_add(WINDOW_MARGIN_MS);
    let start = words[cursor..]
        .partition_point(|word| word.end_ms < low_time)
        .saturating_add(cursor);
    let end = words[start..]
        .partition_point(|word| word.start_ms <= high_time)
        .saturating_add(start)
        .min(start.saturating_add(MAX_WINDOW_WORDS));
    (start, end)
}

const MAX_ALIGNMENT_CELLS: usize = 100_000;

fn align_cue_to_window(
    cue: &[CueWord],
    window: &[TimedWhisperWord],
) -> (Vec<Option<(u64, u64)>>, Option<usize>) {
    if cue.is_empty()
        || window.is_empty()
        || cue.len().saturating_mul(window.len()) > MAX_ALIGNMENT_CELLS
    {
        return (vec![None; cue.len()], None);
    }
    let (scores, trace) = fill_alignment_tables(cue, window);
    backtrack_alignment(cue, window, &scores, &trace)
}

fn fill_alignment_tables(
    cue: &[CueWord],
    window: &[TimedWhisperWord],
) -> (Vec<i32>, Vec<Step>) {
    let n = cue.len();
    let m = window.len();
    let width = m + 1;
    let mut scores = vec![i32::MIN / 4; (n + 1) * width];
    let mut trace = vec![Step::SkipCue; (n + 1) * width];
    scores[0] = 0;
    for i in 1..=n {
        scores[i * width] = (i as i32) * -2;
        trace[i * width] = Step::SkipCue;
    }
    for j in 1..=m {
        scores[j] = -(j as i32);
        trace[j] = Step::SkipWhisper;
    }

    for i in 1..=n {
        for j in 1..=m {
            let mut best = scores[(i - 1) * width + j] - 2;
            let mut step = Step::SkipCue;

            let skip_w = scores[i * width + (j - 1)] - 1;
            if skip_w > best {
                best = skip_w;
                step = Step::SkipWhisper;
            }
            if let Some(bonus) = match_score(&cue[i - 1].norm, &window[j - 1].norm) {
                let candidate = scores[(i - 1) * width + (j - 1)] + bonus;
                if candidate > best {
                    best = candidate;
                    step = Step::Match1To1;
                }
            }
            if j >= 2
                && joined_equals(&cue[i - 1].norm, &window[j - 2].norm, &window[j - 1].norm)
            {
                let candidate = scores[(i - 1) * width + (j - 2)] + 10;
                if candidate > best {
                    best = candidate;
                    step = Step::Match1To2;
                }
            }
            if i >= 2
                && joined_equals(&window[j - 1].norm, &cue[i - 2].norm, &cue[i - 1].norm)
            {
                let candidate = scores[(i - 2) * width + (j - 1)] + 10;
                if candidate > best {
                    best = candidate;
                    step = Step::Match2To1;
                }
            }

            scores[i * width + j] = best;
            trace[i * width + j] = step;
        }
    }
    (scores, trace)
}

fn backtrack_alignment(
    cue: &[CueWord],
    window: &[TimedWhisperWord],
    scores: &[i32],
    trace: &[Step],
) -> (Vec<Option<(u64, u64)>>, Option<usize>) {
    let n = cue.len();
    let m = window.len();
    let width = m + 1;
    // Semi-global end: allow trailing unmatched Whisper words without penalty.
    let best_j = (0..=m)
        .max_by_key(|&j| scores[n * width + j])
        .unwrap_or(0);
    let mut aligned = vec![None; n];
    let mut last_matched_j: Option<usize> = None;
    let mut i = n;
    let mut j = best_j;
    while i > 0 || j > 0 {
        match trace[i * width + j] {
            Step::Match1To1 => {
                let w = &window[j - 1];
                aligned[i - 1] = Some((w.start_ms, w.end_ms));
                last_matched_j = Some(last_matched_j.map_or(j - 1, |prev| prev.max(j - 1)));
                i -= 1;
                j -= 1;
            }
            Step::Match1To2 => {
                let first = &window[j - 2];
                let second = &window[j - 1];
                aligned[i - 1] = Some((first.start_ms, second.end_ms.max(first.start_ms)));
                last_matched_j = Some(last_matched_j.map_or(j - 1, |prev| prev.max(j - 1)));
                i -= 1;
                j -= 2;
            }
            Step::Match2To1 => {
                let w = &window[j - 1];
                let w1 = cue[i - 2].weight.max(1);
                let w2 = cue[i - 1].weight.max(1);
                let span = w.end_ms.saturating_sub(w.start_ms);
                let mid = w.start_ms + span * w1 / (w1 + w2);
                aligned[i - 2] = Some((w.start_ms, mid));
                aligned[i - 1] = Some((mid, w.end_ms.max(mid)));
                last_matched_j = Some(last_matched_j.map_or(j - 1, |prev| prev.max(j - 1)));
                i -= 2;
                j -= 1;
            }
            Step::SkipCue => i = i.saturating_sub(1),
            Step::SkipWhisper => j = j.saturating_sub(1),
        }
    }
    (aligned, last_matched_j)
}

fn build_timed_words(
    cue: &[CueWord],
    matched: &[Option<(u64, u64)>],
    bounds: CueBounds,
) -> Vec<Word> {
    let mut times = vec![(0u64, 0u64); cue.len()];
    let mut index = 0;
    while index < cue.len() {
        if let Some((start, end)) = matched[index] {
            times[index] = (start, end.max(start));
            index += 1;
            continue;
        }
        let run_start = index;
        while index < cue.len() && matched[index].is_none() {
            index += 1;
        }
        let run_end = index;
        let left_time = if run_start > 0 {
            times[run_start - 1].1
        } else {
            bounds.cue_start_ms.max(bounds.prev_end_ms)
        };
        let right_time = matched
            .get(run_end)
            .and_then(|entry| entry.map(|(start, _)| start))
            .unwrap_or(bounds.cue_end_ms)
            .max(left_time);
        let total_weight: u64 = cue[run_start..run_end]
            .iter()
            .map(|word| word.weight.max(1))
            .sum();
        let mut cursor_weight = 0u64;
        for pos in run_start..run_end {
            let start = left_time + (right_time - left_time) * cursor_weight / total_weight;
            cursor_weight += cue[pos].weight.max(1);
            let end = left_time + (right_time - left_time) * cursor_weight / total_weight;
            times[pos] = (start, end.max(start));
        }
    }

    let mut floor = bounds.prev_end_ms;
    cue.iter()
        .zip(times)
        .map(|(word, (raw_start, raw_end))| {
            let start = raw_start.clamp(floor, bounds.duration_ms);
            let end = raw_end.clamp(start, bounds.duration_ms);
            floor = end;
            Word {
                text: word.text.clone(),
                space_before: word.space_before,
                start: Duration::from_millis(start),
                end: Duration::from_millis(end),
                confidence: None,
                alternative: None,
            }
        })
        .collect()
}

fn match_score(left: &str, right: &str) -> Option<i32> {
    if left.is_empty() || right.is_empty() {
        return None;
    }
    if left == right {
        return Some(10);
    }
    if is_close_word(left, right) {
        return Some(5);
    }
    None
}

fn joined_equals(target: &str, first: &str, second: &str) -> bool {
    !target.is_empty()
        && !first.is_empty()
        && !second.is_empty()
        && target.len() == first.len() + second.len()
        && target.starts_with(first)
        && target.ends_with(second)
}

fn is_close_word(left: &str, right: &str) -> bool {
    let left_len = left.chars().count();
    let right_len = right.chars().count();
    if left_len.min(right_len) < 4 || left_len.abs_diff(right_len) > 1 {
        return false;
    }
    if left_len == right_len {
        return left
            .chars()
            .zip(right.chars())
            .filter(|(a, b)| a != b)
            .count()
            <= 1;
    }
    let (shorter, longer) = if left_len < right_len {
        (left, right)
    } else {
        (right, left)
    };
    let mut short_iter = shorter.chars();
    let mut long_iter = longer.chars();
    while let (Some(a), Some(b)) = (short_iter.next(), long_iter.next()) {
        if a != b {
            return std::iter::once(a).chain(short_iter).eq(long_iter);
        }
    }
    true
}

fn split_cue_words(text: &str) -> Vec<CueWord> {
    split_word_pieces(text)
        .into_iter()
        .map(|piece| {
            let norm = normalize_word(&piece.text);
            let weight = piece.text.chars().count().max(1) as u64;
            CueWord {
                text: piece.text,
                norm,
                space_before: piece.space_before,
                weight,
            }
        })
        .collect()
}

fn normalize_word(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_vtt_metadata_block(first_line: &str) -> bool {
    ["WEBVTT", "NOTE", "STYLE", "REGION"]
        .into_iter()
        .any(|keyword| {
            first_line
                .strip_prefix(keyword)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        })
}

fn parse_time_range(line: &str) -> Option<(Duration, Duration)> {
    let (raw_start, raw_end_part) = line.split_once("-->")?;
    let start = parse_timestamp(raw_start.trim())?;
    let end_token = raw_end_part.split_whitespace().next()?;
    let end = parse_timestamp(end_token)?;
    Some((start, end))
}

fn parse_timestamp(token: &str) -> Option<Duration> {
    let trimmed = token.trim();
    let (time_part, millis_part) = match trimmed.split_once(['.', ',']) {
        Some((t, m)) => (t, m),
        None => (trimmed, ""),
    };
    let mut parts = time_part.split(':');
    let first: u64 = parts.next()?.parse().ok()?;
    let second: u64 = parts.next()?.parse().ok()?;
    let (hours, minutes, seconds) = match (parts.next(), parts.next()) {
        (None, _) => (0, first, second),
        (Some(third), None) => (first, second, third.parse().ok()?),
        _ => return None,
    };
    if !millis_part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut millis = 0u64;
    let mut scale = 100u64;
    for byte in millis_part.bytes().take(3) {
        millis += u64::from(byte - b'0') * scale;
        scale /= 10;
    }
    let total_secs = hours
        .checked_mul(3600)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(seconds)?;
    let total_ms = total_secs.checked_mul(1000)?.checked_add(millis)?;
    Some(Duration::from_millis(total_ms))
}

fn join_cue_lines(lines: &[&str]) -> String {
    let mut joined = String::new();
    for line in lines {
        let cleaned = decode_entities(&strip_tags(line));
        let normalized = collapse_whitespace(&cleaned);
        if normalized.is_empty() {
            continue;
        }
        if !joined.is_empty() && needs_joining_space(&joined, &normalized) {
            joined.push(' ');
        }
        joined.push_str(&normalized);
    }
    joined
}

fn collapse_whitespace(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !output.is_empty() {
            output.push(' ');
        }
        output.push_str(word);
    }
    output
}

fn strip_tags(line: &str) -> String {
    let mut output = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('<') {
        output.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let is_tag_start = after_open
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'/');
        if is_tag_start
            && let Some(close) = after_open.find('>')
            && !after_open[..close].contains('<')
        {
            rest = &after_open[close + 1..];
            continue;
        }
        output.push('<');
        rest = after_open;
    }
    output.push_str(rest);
    output
}

fn decode_entities(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn trim_rolling_duplicate(previous: Option<&SubtitleCue>, current: &str, start: Duration) -> String {
    let Some(prev) = previous else {
        return current.to_owned();
    };
    if start <= prev.end + Duration::from_millis(50) {
        if current == prev.text {
            return String::new();
        }
        if let Some(rest) = current.strip_prefix(&prev.text) {
            let at_boundary =
                rest.starts_with(char::is_whitespace) || !needs_joining_space(&prev.text, rest);
            let trimmed = rest.trim();
            if at_boundary && !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    current.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whisper_word(text: &str, start_ms: u64, end_ms: u64, space_before: bool) -> Word {
        Word {
            text: text.into(),
            space_before,
            start: Duration::from_millis(start_ms),
            end: Duration::from_millis(end_ms),
            confidence: Some(0.5),
            alternative: None,
        }
    }

    #[test]
    fn parses_webvtt_and_srt_cues_with_tags_and_entities() {
        let vtt = "\u{feff}WEBVTT\nKind: captions\nLanguage: en\n\n00:00.500 --> 00:02.100 align:start\n<i>Hello &amp;</i> <00:01.000><c>world!</c>\n\n00:02.100 --> 00:04.000\nSecond\nline\n";
        let cues = parse_subtitles(vtt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start, Duration::from_millis(500));
        assert_eq!(cues[0].end, Duration::from_millis(2100));
        assert_eq!(cues[0].text, "Hello & world!");
        assert_eq!(cues[1].text, "Second line");

        let srt = "1\r\n00:00:01,250 --> 00:00:03,000\r\n你好\r\n世界\r\n";
        let srt_cues = parse_subtitles(srt);
        assert_eq!(srt_cues.len(), 1);
        assert_eq!(srt_cues[0].text, "你好世界");
    }

    #[test]
    fn aligns_official_subtitle_text_onto_whisper_dtw_timestamps() {
        let whisper = Transcript {
            duration: Duration::from_secs(5),
            segments: vec![Segment {
                start: Duration::from_millis(400),
                end: Duration::from_millis(3200),
                words: vec![
                    whisper_word("Welcome", 400, 900, false),
                    whisper_word("to", 950, 1100, true),
                    whisper_word("chat", 1200, 1600, true),
                    whisper_word("gpt", 1600, 2100, true),
                    whisper_word("demo", 2400, 3200, true),
                ],
            }],
        };
        let cues = vec![SubtitleCue {
            start: Duration::from_millis(300),
            end: Duration::from_millis(3400),
            text: "Welcome to ChatGPT demo!".into(),
        }];

        let aligned = align_with_transcript(&cues, &whisper);
        let words = &aligned.segments[0].words;
        assert_eq!(words.len(), 4);
        assert_eq!(words[0].text, "Welcome");
        assert_eq!(words[0].start, Duration::from_millis(400));
        assert_eq!(words[2].text, "ChatGPT");
        assert_eq!(words[2].start, Duration::from_millis(1200));
        assert_eq!(words[2].end, Duration::from_millis(2100));
        assert_eq!(words[3].text, "demo!");
        assert_eq!(words[3].start, Duration::from_millis(2400));
        assert_eq!(words[3].confidence, None);
    }

    #[test]
    fn interpolates_unmatched_words_monotonically_within_cue_bounds() {
        let whisper = Transcript {
            duration: Duration::from_secs(6),
            segments: vec![Segment {
                start: Duration::from_millis(500),
                end: Duration::from_millis(4500),
                words: vec![
                    whisper_word("Start", 500, 1000, false),
                    whisper_word("end", 4000, 4500, true),
                ],
            }],
        };
        let cues = vec![SubtitleCue {
            start: Duration::from_millis(400),
            end: Duration::from_millis(4600),
            text: "Start extra middle end".into(),
        }];

        let aligned = align_with_transcript(&cues, &whisper);
        let words = &aligned.segments[0].words;
        assert_eq!(words[0].start, Duration::from_millis(500));
        assert_eq!(words[3].start, Duration::from_millis(4000));
        assert!(words[1].start >= words[0].end);
        assert!(words[2].start >= words[1].end);
        assert!(words[2].end <= words[3].start);
    }

    #[test]
    fn handles_blank_line_spaces_cjk_punctuation_entities_and_unclosed_angle_brackets() {
        let vtt = "WEBVTT\n \nNOTE1\n00:00:01.000 --> 00:00:02.000\n「你好」\n世界\n\t\n00:00:02.500 --> 00:00:04.000\nx < 5 &amp;lt; <i>ok</i>\n";
        let cues = parse_subtitles(vtt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "「你好」世界");
        assert_eq!(cues[1].text, "x < 5 &lt; ok");
    }

    #[test]
    fn oversized_cue_alignment_falls_back_without_large_dp_allocation() {
        let cue: Vec<CueWord> = (0..1_000)
            .map(|i| CueWord {
                text: format!("w{i}"),
                space_before: i > 0,
                norm: format!("w{i}"),
                weight: 1,
            })
            .collect();
        let window: Vec<TimedWhisperWord> = (0..200)
            .map(|i| TimedWhisperWord {
                norm: format!("w{i}"),
                start_ms: i as u64 * 100,
                end_ms: i as u64 * 100 + 80,
            })
            .collect();
        let (matched, last_idx) = align_cue_to_window(&cue, &window);
        assert_eq!(matched.len(), 1_000);
        assert!(matched.iter().all(Option::is_none));
        assert!(last_idx.is_none());
    }

    #[test]
    fn rolling_duplicate_trimming_preserves_word_boundaries_while_deduping_rolling_cues() {
        let vtt = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> 00:00:02.000\nNo\n\n",
            "00:00:02.000 --> 00:00:04.000\nNothing happened\n\n",
            "00:00:05.000 --> 00:00:06.000\nHello\n\n",
            "00:00:06.000 --> 00:00:07.000\nHello world\n\n",
            "00:00:08.000 --> 00:00:09.000\n你好\n\n",
            "00:00:09.000 --> 00:00:10.000\n你好世界\n"
        );
        let cues = parse_subtitles(vtt);
        let texts: Vec<&str> = cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["No", "Nothing happened", "Hello", "world", "你好", "世界"]
        );
    }
}
