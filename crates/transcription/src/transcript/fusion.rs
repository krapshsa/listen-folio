use super::{
    Segment, Transcript, TranscriptionHints, Word, WordAlternative, needs_joining_space,
    ngram::{
        CollocationQuery, MIN_COLLOCATION_LOG10_GAIN, MIN_COLLOCATION_TOTAL_DELTA, NgramScorer,
        match_word_casing, ngram_token, sentence_context_tokens, split_word_affixes,
    },
    refine::{levenshtein, normalized_similarity, phonetic_code},
};
use std::{collections::HashSet, time::Duration};

const MAX_AUTO_INSERT_WORDS: usize = 6;
const MIN_AUTO_INSERT_CONFIDENCE: f32 = 0.85;
const MIN_RELAXED_INSERT_AVG_CONFIDENCE: f32 = 0.55;
const MIN_RELAXED_INSERT_PEAK_CONFIDENCE: f32 = 0.80;
const MIN_STRETCHED_DTW_MS: u64 = 450;
const MAX_STRETCHED_DTW_CONFIDENCE: f32 = 0.50;
const MIN_AUTO_INSERT_SPAN_MS: u64 = 200;
const MAX_TIMING_OVERLAP_MS: u64 = 150;
const MAX_ALTERNATIVE_PRIMARY_WORDS: usize = 4;
const MAX_ALTERNATIVE_SECONDARY_WORDS: usize = 5;
const ALIGNMENT_WINDOW_SECS: f64 = 35.0;
const MAX_NGRAM_TIEBREAK_WORDS: usize = 2;
const MIN_DUAL_NGRAM_LOG10_MARGIN: f32 = 1.2;
const MAX_NEAR_PHONETIC_PRIMARY_CONF: f32 = 0.90;
const MAX_EXACT_HOMOPHONE_PRIMARY_CONF: f32 = 0.98;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FusionChange {
    pub original: String,
    pub replacement: String,
    pub reason: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FusionReport {
    pub auto_resolved: Vec<FusionChange>,
    pub alternatives_marked: usize,
}

/// Returns `true` when the transcript is predominantly English (ASCII Latin letters).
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

#[derive(Clone)]
struct FlatWord {
    seg: usize,
    col: usize,
    word: Word,
    norm: String,
}

#[derive(Clone)]
struct SecWord {
    word: Word,
    norm: String,
}

struct AlignedContext<'a> {
    primary: &'a [FlatWord],
    secondary: &'a [SecWord],
}

enum EditAction {
    ReplaceSpan {
        seg: usize,
        start_col: usize,
        end_col: usize,
        replacement: Vec<Word>,
        change: FusionChange,
    },
    InsertBefore {
        seg: usize,
        col: usize,
        inserted: Vec<Word>,
        change: FusionChange,
    },
    MarkAlternative {
        seg: usize,
        start_col: usize,
        end_col: usize,
        alternative: String,
    },
}

/// Align a primary (Whisper) transcript with a secondary (Parakeet) transcript.
///
/// High-confidence deterministic resolutions (metadata votes and clear timeline omissions)
/// are applied automatically; remaining substantive disagreements are attached as
/// `WordAlternative` suggestions on the primary words.
pub fn fuse_secondary(
    primary: &mut Transcript,
    secondary: &Transcript,
    hints: &TranscriptionHints,
    ngram: Option<&NgramScorer>,
) -> FusionReport {
    let mut report = FusionReport::default();
    let flat_primary = flatten_primary(primary);
    let flat_secondary = flatten_secondary(secondary);
    if flat_primary.is_empty() || flat_secondary.is_empty() {
        return report;
    }

    let hint_terms = collect_hint_terms(hints);
    let hunks = align_windowed(&flat_primary, &flat_secondary);
    let aligned = AlignedContext {
        primary: &flat_primary,
        secondary: &flat_secondary,
    };
    let mut actions = Vec::new();

    for (p_range, s_range) in hunks {
        let p_slice = &flat_primary[p_range.clone()];
        let s_slice = &flat_secondary[s_range.clone()];
        if is_equivalent_span(p_slice, s_slice) {
            continue;
        }

        if p_slice.is_empty() {
            if let Some(action) = maybe_recover_omission(&aligned, p_range.start, s_range) {
                actions.push(action);
            }
            continue;
        }

        // Parakeet VAD boundaries can occasionally trim a leading word; keep primary quietly.
        if s_slice.is_empty() {
            continue;
        }

        let first_seg = p_slice[0].seg;
        if p_slice.iter().any(|item| item.seg != first_seg) {
            continue;
        }
        let start_col = p_slice[0].col;
        let end_col = p_slice[p_slice.len() - 1].col;
        let p_text = join_words(p_slice.iter().map(|item| &item.word));
        let s_text = join_words(s_slice.iter().map(|item| &item.word));

        if !hint_terms.is_empty() {
            let p_hits = matches_hint(&p_text, &hint_terms);
            let s_hits = matches_hint(&s_text, &hint_terms);
            if s_hits && !p_hits {
                let replacement = build_replacement_words(p_slice, s_slice);
                actions.push(EditAction::ReplaceSpan {
                    seg: first_seg,
                    start_col,
                    end_col,
                    replacement,
                    change: FusionChange {
                        original: p_text,
                        replacement: s_text,
                        reason: "dual-metadata",
                    },
                });
                continue;
            }
            if p_hits && !s_hits {
                continue;
            }
        }

        // Skip pure filler/stutter substitutions (e.g. "it" vs "uh, it").
        if is_pure_filler_diff(p_slice, s_slice) {
            continue;
        }

        if let Some(scorer) = ngram
            && let Some(action) = maybe_resolve_with_ngram(
                &primary.segments[first_seg],
                p_slice,
                s_slice,
                scorer,
            )
        {
            actions.push(action);
            continue;
        }

        if p_slice.len() <= MAX_ALTERNATIVE_PRIMARY_WORDS
            && s_slice.len() <= MAX_ALTERNATIVE_SECONDARY_WORDS
        {
            actions.push(EditAction::MarkAlternative {
                seg: first_seg,
                start_col,
                end_col,
                alternative: s_text,
            });
        }
    }

    apply_actions(primary, actions, &mut report);
    report
}

fn flatten_primary(transcript: &Transcript) -> Vec<FlatWord> {
    let mut out = Vec::new();
    for (seg, segment) in transcript.segments.iter().enumerate() {
        for (col, word) in segment.words.iter().enumerate() {
            out.push(FlatWord {
                seg,
                col,
                word: word.clone(),
                norm: normalize_word(&word.text),
            });
        }
    }
    out
}

fn flatten_secondary(transcript: &Transcript) -> Vec<SecWord> {
    let mut out = Vec::new();
    for segment in &transcript.segments {
        for word in &segment.words {
            out.push(SecWord {
                word: word.clone(),
                norm: normalize_word(&word.text),
            });
        }
    }
    out
}

const MAX_LCS_CELLS: usize = 400_000;
const MAX_WINDOW_WORDS: usize = 600;

/// Align two word sequences in time-bounded windows while carrying boundary disagreements
/// across adjacent windows so multi-hour transcripts stay synchronized and O(N).
fn align_windowed(
    primary: &[FlatWord],
    secondary: &[SecWord],
) -> Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let total_p = primary.len();
    let total_s = secondary.len();
    if total_p.saturating_mul(total_s) <= MAX_LCS_CELLS {
        return lcs_diff_hunks(primary, 0..total_p, secondary, 0..total_s);
    }

    let mut hunks: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> = Vec::new();
    let mut p_cursor = 0;
    let mut s_cursor = 0;

    while p_cursor < total_p || s_cursor < total_s {
        let next_time = match (primary.get(p_cursor), secondary.get(s_cursor)) {
            (Some(p), Some(s)) => p.word.start.as_secs_f64().min(s.word.start.as_secs_f64()),
            (Some(p), None) => p.word.start.as_secs_f64(),
            (None, Some(s)) => s.word.start.as_secs_f64(),
            (None, None) => break,
        };
        let window_end = next_time + ALIGNMENT_WINDOW_SECS;

        let mut p_end = primary[p_cursor..]
            .partition_point(|w| w.word.start.as_secs_f64() < window_end)
            + p_cursor;
        let mut s_end = secondary[s_cursor..]
            .partition_point(|w| w.word.start.as_secs_f64() < window_end)
            + s_cursor;

        if p_end == p_cursor && s_end == s_cursor {
            if p_cursor < total_p {
                p_end = (p_cursor + MAX_WINDOW_WORDS).min(total_p);
            }
            if s_cursor < total_s {
                s_end = (s_cursor + MAX_WINDOW_WORDS).min(total_s);
            }
        }

        if (p_end - p_cursor).saturating_mul(s_end - s_cursor) > MAX_LCS_CELLS {
            p_end = p_end.min(p_cursor + MAX_WINDOW_WORDS);
            s_end = s_end.min(s_cursor + MAX_WINDOW_WORDS);
        }

        let mut window_hunks = lcs_diff_hunks(primary, p_cursor..p_end, secondary, s_cursor..s_end);
        let has_more = p_end < total_p || s_end < total_s;
        let carry = has_more
            .then(|| {
                window_hunks.pop_if(|last| {
                    (last.0.end == p_end || last.1.end == s_end)
                        && last.0.start > p_cursor
                        && last.1.start > s_cursor
                })
            })
            .flatten();
        for hunk in window_hunks {
            if let Some(prev) = hunks.last_mut()
                && prev.0.end == hunk.0.start
                && prev.1.end == hunk.1.start
            {
                prev.0.end = hunk.0.end;
                prev.1.end = hunk.1.end;
            } else {
                hunks.push(hunk);
            }
        }
        if let Some(carry) = carry {
            p_cursor = carry.0.start;
            s_cursor = carry.1.start;
        } else {
            p_cursor = p_end;
            s_cursor = s_end;
        }
    }
    hunks
}

fn lcs_diff_hunks(
    primary: &[FlatWord],
    p_range: std::ops::Range<usize>,
    secondary: &[SecWord],
    s_range: std::ops::Range<usize>,
) -> Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let n = p_range.len();
    let m = s_range.len();
    if n == 0 && m == 0 {
        return Vec::new();
    }
    if n == 0 || m == 0 {
        return vec![(p_range, s_range)];
    }

    let cols = m + 1;
    let mut dp = vec![0u32; (n + 1) * cols];
    for i in (0..n).rev() {
        let p_norm = &primary[p_range.start + i].norm;
        for j in (0..m).rev() {
            dp[i * cols + j] = if !p_norm.is_empty() && p_norm == &secondary[s_range.start + j].norm
            {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut hunks: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> = Vec::new();
    let mut i = 0;
    let mut j = 0;
    while i < n || j < m {
        if i < n
            && j < m
            && !primary[p_range.start + i].norm.is_empty()
            && primary[p_range.start + i].norm == secondary[s_range.start + j].norm
        {
            i += 1;
            j += 1;
            continue;
        }
        let i0 = i;
        let j0 = j;
        while (i < n || j < m)
            && !(i < n
                && j < m
                && !primary[p_range.start + i].norm.is_empty()
                && primary[p_range.start + i].norm == secondary[s_range.start + j].norm)
        {
            if i < n && (j == m || dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)]) {
                i += 1;
            } else {
                j += 1;
            }
        }
        hunks.push((
            (p_range.start + i0)..(p_range.start + i),
            (s_range.start + j0)..(s_range.start + j),
        ));
    }
    hunks
}

fn maybe_recover_omission(
    aligned: &AlignedContext<'_>,
    insert_idx: usize,
    s_range: std::ops::Range<usize>,
) -> Option<EditAction> {
    let s_slice = &aligned.secondary[s_range.clone()];
    if s_slice.is_empty() || s_slice.len() > MAX_AUTO_INSERT_WORDS {
        return None;
    }
    if is_stutter_or_filler_insertion(aligned, insert_idx, s_range) {
        return None;
    }

    let conf_sum: f32 = s_slice
        .iter()
        .map(|w| w.word.confidence.unwrap_or(0.0))
        .sum();
    let max_conf: f32 = s_slice
        .iter()
        .map(|w| w.word.confidence.unwrap_or(0.0))
        .fold(0.0, f32::max);
    let avg_conf = conf_sum / s_slice.len() as f32;

    let prev_word = insert_idx
        .checked_sub(1)
        .and_then(|i| aligned.primary.get(i));
    let next_word = aligned.primary.get(insert_idx);
    let next_stretched = next_word.is_some_and(|w| is_stretched_low_conf_word(&w.word));
    let prev_dangling = prev_word.is_some_and(|w| is_dangling_phrase_word(&w.norm));

    let confident_enough = avg_conf >= MIN_AUTO_INSERT_CONFIDENCE
        || ((next_stretched || prev_dangling)
            && avg_conf >= MIN_RELAXED_INSERT_AVG_CONFIDENCE
            && max_conf >= MIN_RELAXED_INSERT_PEAK_CONFIDENCE);
    if !confident_enough {
        return None;
    }

    let first_start = s_slice[0].word.start;
    let last_end = s_slice[s_slice.len() - 1].word.end;
    if last_end.saturating_sub(first_start) < Duration::from_millis(MIN_AUTO_INSERT_SPAN_MS) {
        return None;
    }

    // Verify that the secondary span fits into a genuine gap in primary's timeline.
    // When Whisper drops words before `next`, DTW often stretches `next.start` backward to
    // absorb the missing audio; allow checking against `next.end` in that case.
    if let Some(prev) = prev_word
        && prev.word.end > first_start + Duration::from_millis(MAX_TIMING_OVERLAP_MS)
    {
        return None;
    }
    if let Some(next) = next_word {
        let upper_bound = if next_stretched {
            next.word.end
        } else {
            next.word.start
        };
        if last_end > upper_bound + Duration::from_millis(MAX_TIMING_OVERLAP_MS) {
            return None;
        }
    }

    let (seg, col) = if let Some(next) = next_word {
        (next.seg, next.col)
    } else {
        let prev = prev_word?;
        (prev.seg, prev.col + 1)
    };

    let inserted: Vec<Word> = s_slice
        .iter()
        .map(|item| Word {
            alternative: None,
            ..item.word.clone()
        })
        .collect();
    let replacement = join_words(inserted.iter());
    Some(EditAction::InsertBefore {
        seg,
        col,
        inserted,
        change: FusionChange {
            original: String::new(),
            replacement,
            reason: "dual-omission",
        },
    })
}

fn is_stretched_low_conf_word(word: &Word) -> bool {
    word.end.saturating_sub(word.start) >= Duration::from_millis(MIN_STRETCHED_DTW_MS)
        && word
            .confidence
            .is_some_and(|score| score < MAX_STRETCHED_DTW_CONFIDENCE)
}

fn is_dangling_phrase_word(norm: &str) -> bool {
    matches!(
        norm,
        "a" | "an"
            | "the"
            | "my"
            | "your"
            | "his"
            | "her"
            | "our"
            | "their"
            | "this"
            | "that"
            | "to"
            | "of"
            | "in"
            | "on"
            | "for"
            | "with"
            | "at"
            | "was"
            | "is"
            | "are"
            | "were"
    )
}

fn is_stutter_or_filler_insertion(
    aligned: &AlignedContext<'_>,
    insert_idx: usize,
    s_range: std::ops::Range<usize>,
) -> bool {
    const FILLERS: &[&str] = &["uh", "um", "ah", "oh", "hmm", "er", "mm", "yeah", "uhh"];
    let s_slice = &aligned.secondary[s_range.clone()];
    let s_start = s_range.start;
    if s_slice
        .iter()
        .all(|w| w.norm.is_empty() || FILLERS.contains(&w.norm.as_str()))
    {
        return true;
    }

    // Single-word or two-word immediate stutter (e.g. "one [one]", "and [and]", "[one of] I think one of").
    let prev_norm = insert_idx
        .checked_sub(1)
        .and_then(|i| aligned.primary.get(i))
        .map(|w| w.norm.as_str());
    let next_norm = aligned.primary.get(insert_idx).map(|w| w.norm.as_str());
    if s_slice.len() == 1 {
        let cur = s_slice[0].norm.as_str();
        if Some(cur) == prev_norm || Some(cur) == next_norm {
            return true;
        }
    }

    // Check if the inserted phrase is an immediate echo of the preceding or following words in secondary.
    if s_slice.len() <= 2 {
        let norms: Vec<&str> = s_slice.iter().map(|w| w.norm.as_str()).collect();
        if s_start >= norms.len() {
            let before: Vec<&str> = aligned.secondary[(s_start - norms.len())..s_start]
                .iter()
                .map(|w| w.norm.as_str())
                .collect();
            if before == norms {
                return true;
            }
        }
        let after_start = s_start + s_slice.len();
        if after_start + norms.len() <= aligned.secondary.len() {
            let after: Vec<&str> = aligned.secondary[after_start..(after_start + norms.len())]
                .iter()
                .map(|w| w.norm.as_str())
                .collect();
            if after == norms {
                return true;
            }
        }
    }

    // Reject single short stop-words like "it." at the end of a clip or stray articles.
    s_slice.len() == 1 && s_slice[0].norm.len() <= 2
}

fn is_pure_filler_diff(p_slice: &[FlatWord], s_slice: &[SecWord]) -> bool {
    const FILLERS: &[&str] = &["uh", "um", "ah", "oh", "hmm", "er", "mm"];
    let p_core: Vec<&str> = p_slice
        .iter()
        .map(|w| w.norm.as_str())
        .filter(|w| !w.is_empty() && !FILLERS.contains(w))
        .collect();
    let s_core: Vec<&str> = s_slice
        .iter()
        .map(|w| w.norm.as_str())
        .filter(|w| !w.is_empty() && !FILLERS.contains(w))
        .collect();
    p_core == s_core
}

fn is_equivalent_span(p_slice: &[FlatWord], s_slice: &[SecWord]) -> bool {
    if p_slice.is_empty() && s_slice.is_empty() {
        return true;
    }
    if p_slice.is_empty() || s_slice.is_empty() {
        return false;
    }
    let p_joined = join_alnum(p_slice.iter().map(|w| w.norm.as_str()));
    let s_joined = join_alnum(s_slice.iter().map(|w| w.norm.as_str()));
    if p_joined == s_joined {
        return true;
    }
    let p_num = canonicalize_spoken_numbers(p_slice.iter().map(|w| w.norm.as_str()));
    let s_num = canonicalize_spoken_numbers(s_slice.iter().map(|w| w.norm.as_str()));
    p_num == s_num
}

fn join_alnum<'a>(tokens: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for token in tokens {
        for ch in token.chars() {
            if ch.is_alphanumeric() {
                out.push(ch);
            }
        }
    }
    out
}

/// Converts spoken English numbers into compact canonical digits so `"19"` matches `"nineteen"`,
/// `"2023"` matches `"twenty twenty three"`, `"MI6"` matches `"MI six"`, and `"16s"` matches `"sixteens"`.
fn canonicalize_spoken_numbers<'a>(tokens: impl Iterator<Item = &'a str>) -> String {
    let raw: Vec<String> = tokens
        .map(|t| t.replace('\'', ""))
        .filter(|t| !t.is_empty())
        .collect();
    let mut out = Vec::new();
    let mut idx = 0;

    while idx < raw.len() {
        if let Some((num_str, consumed)) = parse_number_run(&raw[idx..]) {
            out.push(num_str);
            idx += consumed;
        } else {
            out.push(raw[idx].clone());
            idx += 1;
        }
    }
    out.concat()
}

fn parse_number_run(tokens: &[String]) -> Option<(String, usize)> {
    // Handle year patterns like "twenty twenty three" -> "2023" or "twenty fourteen" -> "2014".
    if tokens.len() >= 2 && matches!(tokens[0].as_str(), "nineteen" | "twenty") {
        let century = if tokens[0] == "twenty" { 20 } else { 19 };
        if let Some((tens_or_teen, used)) = parse_small_number(&tokens[1..])
            && (10..100).contains(&tens_or_teen)
        {
            return Some((format!("{}{:02}", century, tens_or_teen), 1 + used));
        }
    }

    // Handle pluralized age/decade forms like "sixteens" -> "16s".
    if let Some(stem) = tokens[0].strip_suffix('s')
        && let Some((val, 1)) = parse_small_number(&[stem.to_owned()])
    {
        return Some((format!("{val}s"), 1));
    }

    if let Some((val, used)) = parse_small_number(tokens) {
        return Some((val.to_string(), used));
    }
    None
}

fn parse_small_number(tokens: &[String]) -> Option<(u32, usize)> {
    let first = tokens.first()?.as_str();
    if let Some(tens) = tens_value(first) {
        if let Some(second) = tokens.get(1)
            && let Some(ones) = ones_value(second)
            && ones < 10
        {
            return Some((tens + ones, 2));
        }
        return Some((tens, 1));
    }
    if let Some(ones) = ones_value(first) {
        return Some((ones, 1));
    }
    None
}

fn ones_value(token: &str) -> Option<u32> {
    Some(match token {
        "zero" => 0,
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        "thirteen" => 13,
        "fourteen" => 14,
        "fifteen" => 15,
        "sixteen" => 16,
        "seventeen" => 17,
        "eighteen" => 18,
        "nineteen" => 19,
        _ => return None,
    })
}

fn tens_value(token: &str) -> Option<u32> {
    Some(match token {
        "twenty" => 20,
        "thirty" => 30,
        "forty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "seventy" => 70,
        "eighty" => 80,
        "ninety" => 90,
        _ => return None,
    })
}

fn collect_hint_terms(hints: &TranscriptionHints) -> HashSet<String> {
    let mut set = HashSet::new();
    for term in &hints.terms {
        let normalized = normalize_phrase(term);
        if !normalized.is_empty() {
            set.insert(normalized);
        }
        for part in term.split_whitespace() {
            let norm_part = normalize_word(part);
            if norm_part.len() >= 3 && !is_hint_stop_word(&norm_part) {
                set.insert(norm_part);
            }
        }
    }
    for phrase in &hints.phrases {
        let normalized = normalize_phrase(phrase);
        if !normalized.is_empty() {
            set.insert(normalized);
        }
    }
    set
}

fn is_hint_stop_word(word: &str) -> bool {
    matches!(
        word,
        "the"
            | "and"
            | "for"
            | "from"
            | "with"
            | "that"
            | "this"
            | "these"
            | "those"
            | "not"
            | "but"
            | "are"
            | "was"
            | "were"
            | "has"
            | "have"
            | "had"
            | "you"
            | "your"
            | "our"
            | "their"
            | "its"
            | "it's"
            | "all"
            | "can"
            | "will"
            | "just"
            | "about"
            | "into"
            | "over"
            | "after"
            | "before"
    )
}

fn matches_hint(text: &str, hint_terms: &HashSet<String>) -> bool {
    let phrase = normalize_phrase(text);
    if !phrase.is_empty() && hint_terms.contains(&phrase) {
        return true;
    }
    let words: Vec<String> = text
        .split_whitespace()
        .map(normalize_word)
        .filter(|w| !w.is_empty())
        .collect();
    !words.is_empty() && words.iter().all(|w| hint_terms.contains(w))
}

struct NgramPairTokens {
    primary: Vec<String>,
    secondary: Vec<String>,
}

fn extract_ngram_pair_tokens(
    segment: &Segment,
    p_slice: &[FlatWord],
    s_slice: &[SecWord],
) -> Option<NgramPairTokens> {
    if p_slice.len() != s_slice.len()
        || p_slice.is_empty()
        || p_slice.len() > MAX_NGRAM_TIEBREAK_WORDS
    {
        return None;
    }

    let mut primary = Vec::with_capacity(p_slice.len());
    let mut secondary = Vec::with_capacity(s_slice.len());
    let mut all_exact_homophones = true;
    let mut min_primary_conf = 1.0f32;

    for (pw, sw) in p_slice.iter().zip(s_slice) {
        let p_tok = ngram_token(&pw.word.text);
        let s_tok = ngram_token(&sw.word.text);
        if p_tok.is_empty()
            || s_tok.is_empty()
            || is_mid_sentence_capitalized(segment, pw.col, &pw.word.text)
            || is_mid_sentence_capitalized(segment, pw.col, &sw.word.text)
        {
            return None;
        }
        if p_tok != s_tok {
            if phonetic_relation(&p_tok, &s_tok)? != PhoneticRelation::Exact {
                all_exact_homophones = false;
            }
            if let Some(conf) = pw.word.confidence {
                min_primary_conf = min_primary_conf.min(conf);
            }
        }
        primary.push(p_tok);
        secondary.push(s_tok);
    }

    let max_conf = if all_exact_homophones {
        MAX_EXACT_HOMOPHONE_PRIMARY_CONF
    } else {
        MAX_NEAR_PHONETIC_PRIMARY_CONF
    };
    (min_primary_conf < max_conf).then_some(NgramPairTokens { primary, secondary })
}

fn maybe_resolve_with_ngram(
    segment: &Segment,
    p_slice: &[FlatWord],
    s_slice: &[SecWord],
    scorer: &NgramScorer,
) -> Option<EditAction> {
    let tokens = extract_ngram_pair_tokens(segment, p_slice, s_slice)?;
    let start_col = p_slice[0].col;
    let end_col = p_slice[p_slice.len() - 1].col;
    let (left_owned, right_owned) = sentence_context_tokens(&segment.words, start_col, end_col + 1);
    let left: Vec<&str> = left_owned.iter().map(String::as_str).collect();
    let right: Vec<&str> = right_owned.iter().map(String::as_str).collect();
    let p_refs: Vec<&str> = tokens.primary.iter().map(String::as_str).collect();
    let s_refs: Vec<&str> = tokens.secondary.iter().map(String::as_str).collect();

    let p_score = scorer.score_candidate(&left, &p_refs, &right);
    let s_score = scorer.score_candidate(&left, &s_refs, &right);
    if !p_score.all_in_vocab || !s_score.all_in_vocab || s_score.context_hits == 0 {
        return None;
    }

    let delta = s_score.log10_prob - p_score.log10_prob;
    let colloc_gain = if p_refs.len() == 1 {
        scorer.content_collocation_gain(CollocationQuery {
            left: left.last().copied(),
            orig: p_refs[0],
            cand: s_refs[0],
            right: right.first().copied(),
        })
    } else {
        0.0
    };
    let passes = delta >= MIN_DUAL_NGRAM_LOG10_MARGIN
        || (colloc_gain >= MIN_COLLOCATION_LOG10_GAIN && delta >= MIN_COLLOCATION_TOTAL_DELTA);
    if !passes {
        return None;
    }

    let replacement = build_ngram_replacement_words(p_slice, &tokens.secondary);
    let original = join_words(p_slice.iter().map(|item| &item.word));
    let replacement_text = join_words(replacement.iter());
    Some(EditAction::ReplaceSpan {
        seg: p_slice[0].seg,
        start_col,
        end_col,
        replacement,
        change: FusionChange {
            original,
            replacement: replacement_text,
            reason: "dual-ngram",
        },
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PhoneticRelation {
    Exact,
    Close,
}

fn phonetic_relation(a: &str, b: &str) -> Option<PhoneticRelation> {
    let code_a = phonetic_code(a);
    let code_b = phonetic_code(b);
    if code_a.is_empty() || code_b.is_empty() {
        return None;
    }
    if code_a == code_b {
        return Some(PhoneticRelation::Exact);
    }
    if code_a.len() >= 3
        && code_b.len() >= 3
        && levenshtein(&code_a, &code_b) <= 1
        && normalized_similarity(a, b) >= 0.65
    {
        return Some(PhoneticRelation::Close);
    }
    None
}

fn is_mid_sentence_capitalized(segment: &Segment, col: usize, text: &str) -> bool {
    let (_, core, _) = split_word_affixes(text);
    if !core.chars().next().is_some_and(char::is_uppercase) {
        return false;
    }
    let lower = core.to_ascii_lowercase();
    if matches!(lower.as_str(), "i" | "i'm" | "i'll" | "i've" | "i'd") {
        return false;
    }
    if col == 0 || text.starts_with(['-', '—', '–']) {
        return false;
    }
    !super::ngram::ends_sentence(&segment.words[col - 1].text)
}

fn build_ngram_replacement_words(p_slice: &[FlatWord], s_tokens: &[String]) -> Vec<Word> {
    p_slice
        .iter()
        .zip(s_tokens)
        .map(|(pw, s_tok)| {
            let (prefix, core, suffix) = split_word_affixes(&pw.word.text);
            let styled = match_word_casing(core, s_tok);
            let mut word = pw.word.clone();
            word.text = format!("{prefix}{styled}{suffix}");
            word.alternative = None;
            word
        })
        .collect()
}

fn build_replacement_words(p_slice: &[FlatWord], s_slice: &[SecWord]) -> Vec<Word> {
    let first_space = p_slice[0].word.space_before;
    let span_start = p_slice[0].word.start;
    let span_end = p_slice[p_slice.len() - 1].word.end.max(span_start);
    let count = s_slice.len();
    let mut out = Vec::with_capacity(count);
    for (idx, sec) in s_slice.iter().enumerate() {
        let start = if idx == 0 {
            span_start
        } else {
            sec.word.start.clamp(span_start, span_end)
        };
        let end = if idx + 1 == count {
            span_end
        } else {
            sec.word.end.clamp(start, span_end)
        };
        out.push(Word {
            text: sec.word.text.clone(),
            space_before: if idx == 0 {
                first_space
            } else {
                needs_joining_space(&s_slice[idx - 1].word.text, &sec.word.text)
            },
            start,
            end,
            confidence: sec.word.confidence,
            alternative: None,
        });
    }
    out
}

fn apply_actions(transcript: &mut Transcript, actions: Vec<EditAction>, report: &mut FusionReport) {
    // Apply back to front so earlier segment/column indices remain valid. At the same
    // coordinate, apply MarkAlternative/ReplaceSpan before InsertBefore so insertions
    // cannot shift the target span, and apply multiple InsertBefore actions in reverse
    // original order so splicing at `col` preserves chronological order.
    let mut indexed: Vec<(usize, EditAction)> = actions.into_iter().enumerate().collect();
    indexed.sort_by(|(idx_a, a), (idx_b, b)| {
        let key = |action: &EditAction| match action {
            EditAction::MarkAlternative { seg, start_col, .. } => (*seg, *start_col, 0u8),
            EditAction::ReplaceSpan { seg, start_col, .. } => (*seg, *start_col, 1u8),
            EditAction::InsertBefore { seg, col, .. } => (*seg, *col, 2u8),
        };
        let (seg_a, col_a, prio_a) = key(a);
        let (seg_b, col_b, prio_b) = key(b);
        (seg_b, col_b)
            .cmp(&(seg_a, col_a))
            .then_with(|| prio_a.cmp(&prio_b))
            .then_with(|| idx_b.cmp(idx_a))
    });

    for (_, action) in indexed {
        match action {
            EditAction::MarkAlternative {
                seg,
                start_col,
                end_col,
                alternative,
            } => {
                let Some(segment) = transcript.segments.get_mut(seg) else {
                    continue;
                };
                if end_col >= segment.words.len() || start_col > end_col {
                    continue;
                }
                let span_len = end_col - start_col + 1;
                for (offset, col) in (start_col..=end_col).enumerate() {
                    segment.words[col].alternative = Some(WordAlternative {
                        text: alternative.clone(),
                        span_len,
                        span_offset: offset,
                    });
                }
                report.alternatives_marked += 1;
            }
            EditAction::ReplaceSpan {
                seg,
                start_col,
                end_col,
                replacement,
                change,
            } => {
                let Some(segment) = transcript.segments.get_mut(seg) else {
                    continue;
                };
                if end_col >= segment.words.len() || start_col > end_col {
                    continue;
                }
                segment
                    .words
                    .splice(start_col..=end_col, replacement);
                refresh_segment_bounds(segment);
                report.auto_resolved.push(change);
            }
            EditAction::InsertBefore {
                seg,
                col,
                mut inserted,
                change,
            } => {
                let prev_segment_floor = seg
                    .checked_sub(1)
                    .and_then(|prev| transcript.segments.get(prev))
                    .map(|prev| prev.end);
                let Some(segment) = transcript.segments.get_mut(seg) else {
                    continue;
                };
                if col > segment.words.len() || inserted.is_empty() {
                    continue;
                }
                if col == 0 {
                    inserted[0].space_before = false;
                } else {
                    let prev_text = &segment.words[col - 1].text;
                    inserted[0].space_before = needs_joining_space(prev_text, &inserted[0].text);
                }
                for i in 1..inserted.len() {
                    inserted[i].space_before =
                        needs_joining_space(&inserted[i - 1].text, &inserted[i].text);
                }
                let mut floor = if col > 0 {
                    segment.words[col - 1].start
                } else {
                    prev_segment_floor.unwrap_or(Duration::ZERO)
                };
                for word in &mut inserted {
                    if word.start < floor {
                        word.start = floor;
                    }
                    if word.end < word.start {
                        word.end = word.start;
                    }
                    floor = word.start;
                }
                if let Some(next_word) = segment.words.get_mut(col) {
                    let last_inserted = &inserted[inserted.len() - 1];
                    next_word.space_before =
                        needs_joining_space(&last_inserted.text, &next_word.text);
                    if next_word.start < last_inserted.end {
                        next_word.start =
                            last_inserted.end.min(next_word.end).max(last_inserted.start);
                        next_word.end = next_word.end.max(next_word.start);
                    }
                }
                let mut trailing_floor = inserted[inserted.len() - 1].start;
                for word in &mut segment.words[col..] {
                    if word.start < trailing_floor {
                        word.start = trailing_floor;
                        word.end = word.end.max(trailing_floor);
                    }
                    trailing_floor = word.start;
                }
                segment.words.splice(col..col, inserted);
                refresh_segment_bounds(segment);
                report.auto_resolved.push(change);
            }
        }
    }
    for seg in 1..transcript.segments.len() {
        let prev_end = transcript.segments[seg - 1].end;
        let segment = &mut transcript.segments[seg];
        if segment.start < prev_end {
            let mut floor = prev_end;
            for word in &mut segment.words {
                if word.start < floor {
                    word.start = floor;
                    word.end = word.end.max(floor);
                }
                floor = word.start;
            }
            refresh_segment_bounds(segment);
        }
    }
    report.auto_resolved.reverse();
}

fn refresh_segment_bounds(segment: &mut Segment) {
    if let (Some(first), Some(last)) = (segment.words.first(), segment.words.last()) {
        segment.start = first.start;
        segment.end = last.end.max(first.start);
    }
}

fn normalize_word(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric() || *ch == '\'')
        .flat_map(char::to_lowercase)
        .collect()
}

fn normalize_phrase(text: &str) -> String {
    text.split_whitespace()
        .map(normalize_word)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn join_words<'a>(words: impl Iterator<Item = &'a Word>) -> String {
    let mut out = String::new();
    for (idx, word) in words.enumerate() {
        if idx > 0 && word.space_before {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_word(text: &str, start_ms: u64, end_ms: u64, conf: Option<f32>) -> Word {
        Word {
            text: text.to_owned(),
            space_before: true,
            start: Duration::from_millis(start_ms),
            end: Duration::from_millis(end_ms),
            confidence: conf,
            alternative: None,
        }
    }

    fn mk_transcript(mut words: Vec<Word>) -> Transcript {
        if let Some(first) = words.first_mut() {
            first.space_before = false;
        }
        let start = words.first().map_or(Duration::ZERO, |w| w.start);
        let end = words.last().map_or(Duration::ZERO, |w| w.end);
        Transcript {
            duration: end.max(Duration::from_secs(10)),
            segments: vec![Segment { start, end, words }],
        }
    }

    #[test]
    fn detects_english_vs_cjk_transcripts() {
        let en = mk_transcript(vec![
            mk_word("Character", 0, 500, Some(1.0)),
            mk_word("comes", 500, 900, Some(1.0)),
            mk_word("from", 900, 1200, Some(1.0)),
        ]);
        assert!(is_likely_english(&en));

        let zh = mk_transcript(vec![
            mk_word("今天", 0, 500, Some(1.0)),
            mk_word("我們", 500, 900, Some(1.0)),
            mk_word("測試", 900, 1200, Some(1.0)),
            mk_word("語音", 1200, 1600, Some(1.0)),
        ]);
        assert!(!is_likely_english(&zh));
    }

    #[test]
    fn ignores_number_spelling_differences() {
        let mut primary = mk_transcript(vec![
            mk_word("included", 0, 400, Some(1.0)),
            mk_word("19", 400, 800, Some(1.0)),
            mk_word("million", 800, 1200, Some(1.0)),
            mk_word("in", 1200, 1400, Some(1.0)),
            mk_word("2023.", 1400, 2000, Some(1.0)),
            mk_word("MI6", 2000, 2500, Some(1.0)),
            mk_word("under-16s", 2500, 3100, Some(1.0)),
        ]);
        let secondary = mk_transcript(vec![
            mk_word("included", 0, 400, Some(1.0)),
            mk_word("nineteen", 400, 800, Some(1.0)),
            mk_word("million", 800, 1200, Some(1.0)),
            mk_word("in", 1200, 1400, Some(1.0)),
            mk_word("twenty", 1400, 1600, Some(1.0)),
            mk_word("twenty", 1600, 1800, Some(1.0)),
            mk_word("three.", 1800, 2000, Some(1.0)),
            mk_word("MI", 2000, 2200, Some(1.0)),
            mk_word("Six", 2200, 2500, Some(1.0)),
            mk_word("under", 2500, 2800, Some(1.0)),
            mk_word("sixteens", 2800, 3100, Some(1.0)),
        ]);
        let report = fuse_secondary(&mut primary, &secondary, &TranscriptionHints::default(), None);
        assert!(report.auto_resolved.is_empty());
        assert_eq!(report.alternatives_marked, 0);
    }

    #[test]
    fn marks_semantic_disagreement_as_multi_word_alternative() {
        let mut primary = mk_transcript(vec![
            mk_word("character", 83000, 83600, Some(1.0)),
            mk_word("is", 83600, 83900, Some(1.0)),
            mk_word("informed", 83900, 84500, Some(0.96)),
            mk_word("out", 84500, 84800, Some(0.80)),
        ]);
        let secondary = mk_transcript(vec![
            mk_word("character", 83000, 83600, Some(1.0)),
            mk_word("isn't", 83600, 83950, Some(1.0)),
            mk_word("formed", 83950, 84500, Some(1.0)),
            mk_word("out", 84500, 84800, Some(1.0)),
        ]);
        let report = fuse_secondary(&mut primary, &secondary, &TranscriptionHints::default(), None);
        assert_eq!(report.alternatives_marked, 1);
        let words = &primary.segments[0].words;
        assert!(words[1].needs_review());
        assert!(words[2].needs_review());
        assert_eq!(
            words[1].alternative.as_ref(),
            Some(&WordAlternative {
                text: "isn't formed".to_owned(),
                span_len: 2,
                span_offset: 0,
            })
        );
        assert_eq!(
            words[2].alternative.as_ref(),
            Some(&WordAlternative {
                text: "isn't formed".to_owned(),
                span_len: 2,
                span_offset: 1,
            })
        );
    }

    #[test]
    fn auto_recovers_timeline_omission_and_ignores_stutters() {
        let mut primary = mk_transcript(vec![
            mk_word("One", 300, 600, Some(1.0)),
            mk_word("of", 1000, 1200, Some(1.0)),
            mk_word("you", 74000, 74200, Some(1.0)),
            mk_word("want", 74200, 74500, Some(1.0)),
            mk_word("to", 74500, 74700, Some(1.0)),
            mk_word("refine", 76200, 76700, Some(0.71)),
        ]);
        let secondary = mk_transcript(vec![
            mk_word("One", 300, 600, Some(0.96)),
            mk_word("one", 640, 800, Some(0.99)), // stutter -> must be ignored
            mk_word("of", 1000, 1200, Some(0.96)),
            mk_word("you", 74000, 74200, Some(0.90)),
            mk_word("want", 74200, 74500, Some(0.92)),
            mk_word("to", 74500, 74700, Some(1.0)),
            mk_word("train,", 74800, 75200, Some(0.93)),
            mk_word("you", 75300, 75500, Some(1.0)),
            mk_word("want", 75500, 75800, Some(0.98)),
            mk_word("to", 75800, 76000, Some(1.0)),
            mk_word("refine", 76200, 76700, Some(1.0)),
        ]);
        let report = fuse_secondary(&mut primary, &secondary, &TranscriptionHints::default(), None);
        assert_eq!(report.auto_resolved.len(), 1);
        assert_eq!(report.auto_resolved[0].replacement, "train, you want to");
        let text = join_words(primary.segments[0].words.iter());
        assert_eq!(text, "One of you want to train, you want to refine");
    }

    #[test]
    fn resolves_disagreement_using_metadata_vote() {
        let mut primary = mk_transcript(vec![
            mk_word("Bowen", 1000, 1400, Some(0.94)),
            mk_word("Yang", 1400, 1800, Some(0.59)),
            mk_word("and", 1800, 2000, Some(1.0)),
            mk_word("Mr.", 2000, 2200, Some(1.0)),
            mk_word("Wong.", 2200, 2600, Some(0.90)),
        ]);
        let secondary = mk_transcript(vec![
            mk_word("Bowen", 1000, 1400, Some(0.94)),
            mk_word("Ying", 1400, 1800, Some(0.76)),
            mk_word("and", 1800, 2000, Some(1.0)),
            mk_word("Mr.", 2000, 2200, Some(1.0)),
            mk_word("Huang.", 2200, 2600, Some(0.78)),
        ]);
        let hints = TranscriptionHints {
            terms: vec!["Bowen Yang".into(), "Jensen Huang".into()],
            phrases: vec![],
        };
        let report = fuse_secondary(&mut primary, &secondary, &hints, None);
        assert_eq!(report.auto_resolved.len(), 1);
        assert_eq!(report.alternatives_marked, 0);
        let text = join_words(primary.segments[0].words.iter());
        assert_eq!(text, "Bowen Yang and Mr. Huang.");
    }

    #[test]
    fn recovers_omission_before_stretched_low_confidence_dtw_word() {
        let mut primary = mk_transcript(vec![
            mk_word("scar", 52820, 53180, Some(1.0)),
            mk_word("you", 53180, 53360, Some(0.97)),
            mk_word("said", 53360, 53500, Some(1.0)),
            mk_word("that", 53500, 53620, Some(1.0)),
            mk_word("was", 53620, 53720, Some(1.0)),
            mk_word("a", 53720, 53830, Some(1.0)),
            // Whisper stretched `It` backward across the missing speech with low confidence.
            mk_word("It", 53840, 54520, Some(0.19)),
            mk_word("was.", 54520, 54720, Some(0.92)),
        ]);
        let secondary = mk_transcript(vec![
            mk_word("scar?", 52700, 52860, Some(0.93)),
            mk_word("You", 53260, 53340, Some(0.99)),
            mk_word("said", 53340, 53500, Some(1.0)),
            mk_word("that", 53500, 53580, Some(1.0)),
            mk_word("was", 53580, 53660, Some(1.0)),
            mk_word("a", 53660, 53740, Some(0.97)),
            mk_word("Viking", 53740, 54060, Some(0.95)),
            mk_word("accident.", 54060, 54220, Some(0.32)),
            mk_word("It", 54620, 54700, Some(0.99)),
            mk_word("was.", 54700, 54780, Some(0.60)),
        ]);
        let report = fuse_secondary(&mut primary, &secondary, &TranscriptionHints::default(), None);
        assert_eq!(report.auto_resolved.len(), 1);
        assert_eq!(report.auto_resolved[0].replacement, "Viking accident.");
        let words = &primary.segments[0].words;
        assert_eq!(
            join_words(words.iter()),
            "scar you said that was a Viking accident. It was."
        );
        // Verify timestamps remain strictly monotonic for `active_word` lookup.
        for pair in words.windows(2) {
            assert!(pair[0].start <= pair[1].start);
        }
        // Low-confidence recovered word remains marked for user review.
        assert!(words[7].needs_review());
    }

    #[test]
    fn resolves_phonetic_disagreement_with_ngram_context_and_protects_opposite_context() {
        let mini_arpa = r#"
\data\
ngram 1=9
ngram 2=4
ngram 3=2

\1-grams:
-99	<s>	-0.5
-1.1	</s>
-1.6	a	-0.4
-4.2	accident	-0.1
-5.3	biking	-0.3
-3.0	fought	-0.2
-3.0	like	-0.2
-5.8	viking	-0.15
-2.0	was	-0.25

\2-grams:
-1.2	was a	-0.1
-2.75	biking accident
-1.5	like a	-0.2
-4.5	a viking

\3-grams:
-2.1	like a viking
-2.0	was a biking

\end\
"#;
        let dir = std::env::temp_dir().join("listenfolio-fusion-ngram-test");
        let _ = std::fs::create_dir_all(&dir);
        let index = dir.join("fusion-3gram.bin");
        crate::transcript::ngram::compile_arpa(std::io::Cursor::new(mini_arpa.as_bytes()), &index)
            .unwrap();
        let scorer = NgramScorer::open(&index).unwrap();

        let mut primary = mk_transcript(vec![
            mk_word("was", 0, 200, Some(1.0)),
            mk_word("a", 200, 300, Some(1.0)),
            mk_word("viking", 300, 700, Some(0.77)),
            mk_word("accident.", 700, 1200, Some(0.95)),
        ]);
        let secondary = mk_transcript(vec![
            mk_word("was", 0, 200, Some(1.0)),
            mk_word("a", 200, 300, Some(1.0)),
            mk_word("biking", 300, 700, Some(0.94)),
            mk_word("accident.", 700, 1200, Some(0.95)),
        ]);
        let report = fuse_secondary(
            &mut primary,
            &secondary,
            &TranscriptionHints::default(),
            Some(&scorer),
        );
        assert_eq!(report.auto_resolved.len(), 1);
        assert_eq!(report.auto_resolved[0].reason, "dual-ngram");
        assert_eq!(join_words(primary.segments[0].words.iter()), "was a biking accident.");

        // Opposite context (`like a viking`) must NOT be overwritten to `biking`.
        let mut viking_ctx = mk_transcript(vec![
            mk_word("fought", 0, 300, Some(1.0)),
            mk_word("like", 300, 500, Some(1.0)),
            mk_word("a", 500, 600, Some(1.0)),
            mk_word("viking.", 600, 1000, Some(0.77)),
        ]);
        let wrong_secondary = mk_transcript(vec![
            mk_word("fought", 0, 300, Some(1.0)),
            mk_word("like", 300, 500, Some(1.0)),
            mk_word("a", 500, 600, Some(1.0)),
            mk_word("biking.", 600, 1000, Some(0.90)),
        ]);
        let report2 = fuse_secondary(
            &mut viking_ctx,
            &wrong_secondary,
            &TranscriptionHints::default(),
            Some(&scorer),
        );
        assert!(report2.auto_resolved.is_empty());
        assert_eq!(join_words(viking_ctx.segments[0].words.iter()), "fought like a viking.");

        // Single-engine minimal-pair refinement also fixes `viking accident.` -> `biking accident.`
        let mut solo = mk_transcript(vec![
            mk_word("was", 0, 200, Some(1.0)),
            mk_word("a", 200, 300, Some(1.0)),
            mk_word("viking", 300, 700, Some(0.77)),
            mk_word("accident.", 700, 1200, Some(0.95)),
        ]);
        let changes = crate::transcript::ngram::refine_minimal_pairs(
            &mut solo,
            &TranscriptionHints::default(),
            &scorer,
        );
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].replacement, "biking");
        assert_eq!(join_words(solo.segments[0].words.iter()), "was a biking accident.");

        let _ = std::fs::remove_file(&index);
    }

    #[test]
    fn align_windowed_stays_synchronized_across_long_silence_and_dropout() {
        // Exceed the 400_000 cell threshold (700 * 650 > 400_000) to exercise align_windowed.
        let mut primary_words = Vec::new();
        let mut secondary_words = Vec::new();
        // Start after 50s of intro music, then drop secondary words between indices 150..250 (35s+ gap).
        for idx in 0..700u64 {
            let start = 50_000 + idx * 400;
            let text = format!("tok{idx}");
            primary_words.push(mk_word(&text, start, start + 300, Some(0.95)));
            if !(150..250).contains(&idx) {
                // Slight 250ms clock drift across the 35s window boundaries.
                secondary_words.push(mk_word(&text, start + 250, start + 500, Some(0.95)));
            }
        }
        let primary = flatten_primary(&mk_transcript(primary_words));
        let secondary = flatten_secondary(&mk_transcript(secondary_words));

        let hunks = align_windowed(&primary, &secondary);
        // Only the dropped 150..250 span should appear as a diff hunk; the trailing 450 words stay aligned.
        assert_eq!(hunks.len(), 1, "unexpected desync hunks: {hunks:?}");
        assert_eq!(hunks[0].0, 150..250);
        assert_eq!(hunks[0].1, 150..150);
    }

    #[test]
    fn align_windowed_handles_clustered_zero_timestamps_without_unbounded_dp() {
        let mut primary_words = Vec::new();
        let mut secondary_words = Vec::new();
        for idx in 0..700usize {
            let text = format!("word{idx}");
            primary_words.push(mk_word(&text, 0, 10, Some(0.95)));
            secondary_words.push(mk_word(&text, 0, 10, Some(0.95)));
        }
        let primary = flatten_primary(&mk_transcript(primary_words));
        let secondary = flatten_secondary(&mk_transcript(secondary_words));

        let hunks = align_windowed(&primary, &secondary);
        assert!(hunks.is_empty(), "identical words should produce no diff hunks: {hunks:?}");
    }

    #[test]
    fn apply_actions_keeps_same_coordinate_alternative_on_original_word_and_preserves_monotonic_starts() {
        let mut transcript = Transcript {
            duration: Duration::from_secs(5),
            segments: vec![
                Segment {
                    start: Duration::from_millis(500),
                    end: Duration::from_millis(800),
                    words: vec![mk_word("Intro", 500, 800, Some(0.95))],
                },
                Segment {
                    start: Duration::from_millis(1000),
                    end: Duration::from_millis(1500),
                    words: vec![
                        mk_word("head", 1000, 1040, Some(0.90)),
                        mk_word("target", 1100, 1140, Some(0.60)),
                    ],
                },
            ],
        };
        let actions = vec![
            EditAction::InsertBefore {
                seg: 1,
                col: 0,
                inserted: vec![mk_word("early", 350, 450, Some(0.90))],
                change: FusionChange {
                    original: String::new(),
                    replacement: "early".into(),
                    reason: "dual-omission",
                },
            },
            EditAction::InsertBefore {
                seg: 1,
                col: 1,
                inserted: vec![mk_word("first", 1050, 1080, Some(0.90))],
                change: FusionChange {
                    original: String::new(),
                    replacement: "first".into(),
                    reason: "dual-omission",
                },
            },
            EditAction::InsertBefore {
                seg: 1,
                col: 1,
                inserted: vec![mk_word("second", 1160, 1250, Some(0.90))],
                change: FusionChange {
                    original: String::new(),
                    replacement: "second".into(),
                    reason: "dual-omission",
                },
            },
            EditAction::MarkAlternative {
                seg: 1,
                start_col: 1,
                end_col: 1,
                alternative: "corrected".into(),
            },
        ];

        let mut report = FusionReport::default();
        apply_actions(&mut transcript, actions, &mut report);

        let words = &transcript.segments[1].words;
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, vec!["early", "head", "first", "second", "target"]);
        assert!(words[2].alternative.is_none());
        assert!(words[3].alternative.is_none());
        assert!(
            words[4].alternative.as_ref().map(|alt| alt.text.as_str()) == Some("corrected")
        );
        assert!(transcript.segments[0].start <= transcript.segments[1].start);
        for pair in words.windows(2) {
            assert!(
                pair[0].start <= pair[1].start,
                "non-monotonic starts: {:?} > {:?}",
                pair[0].start,
                pair[1].start
            );
        }
    }

    #[test]
    fn collect_hint_terms_does_not_promote_phrase_stop_words_to_standalone_voters() {
        let hints = TranscriptionHints {
            terms: vec!["Saturday Night Live".into()],
            phrases: vec!["Live from New York it's Saturday Night".into()],
        };
        let terms = collect_hint_terms(&hints);
        assert!(terms.contains("saturday night live"));
        assert!(terms.contains("live from new york it's saturday night"));
        assert!(!terms.contains("from"));
        assert!(!terms.contains("it's"));
    }

    #[test]
    fn apply_actions_keeps_previous_segment_reachable_in_active_word() {
        let mut transcript = Transcript {
            duration: Duration::from_secs(3),
            segments: vec![
                Segment {
                    start: Duration::from_millis(500),
                    end: Duration::from_millis(800),
                    words: vec![mk_word("prior", 500, 800, Some(0.95))],
                },
                Segment {
                    start: Duration::from_millis(1000),
                    end: Duration::from_millis(1500),
                    words: vec![mk_word("next", 1000, 1500, Some(0.95))],
                },
            ],
        };
        let actions = vec![EditAction::InsertBefore {
            seg: 1,
            col: 0,
            inserted: vec![mk_word("early", 350, 450, Some(0.90))],
            change: FusionChange {
                original: String::new(),
                replacement: "early".into(),
                reason: "dual-omission",
            },
        }];

        let mut report = FusionReport::default();
        apply_actions(&mut transcript, actions, &mut report);

        assert!(transcript.segments[0].end <= transcript.segments[1].start);
        assert_eq!(
            transcript.active_word(Duration::from_millis(600)),
            Some((0, 0))
        );
    }

    #[test]
    fn is_mid_sentence_capitalized_protects_surnames_after_honorifics() {
        let honorific = Segment {
            start: Duration::ZERO,
            end: Duration::from_secs(2),
            words: vec![
                mk_word("Dr.", 0, 400, Some(0.95)),
                mk_word("Wright", 400, 900, Some(0.80)),
            ],
        };
        assert!(is_mid_sentence_capitalized(&honorific, 1, "Wright"));

        let new_sentence = Segment {
            start: Duration::ZERO,
            end: Duration::from_secs(2),
            words: vec![
                mk_word("Hello.", 0, 400, Some(0.95)),
                mk_word("World", 400, 900, Some(0.80)),
            ],
        };
        assert!(!is_mid_sentence_capitalized(&new_sentence, 1, "World"));
    }
}
