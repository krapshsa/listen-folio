use super::{
    NgramScorer, RefineReport, Segment, Transcript, TranscriptionHints, Word, joined_equals,
    levenshtein_slice, needs_joining_space, normalize_word, refine_with_ngram, split_word_pieces,
};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    time::Duration,
};

const MAX_USER_CONTEXT_BYTES: usize = 512 * 1024;
const MAX_ANCHOR_OCCURRENCES: usize = 4;
const MAX_GAP_ASR_WORDS: usize = 80;
const MAX_GAP_REF_WORDS: usize = 100;
const MAX_GAP_DP_CELLS: usize = 8_000;
const MAX_EDGE_REF_EXTRA: usize = 14;
const MIN_MATCHED_WORDS_FOR_ALIGN: usize = 6;
const FULL_TRANSCRIPT_COVERAGE: f32 = 0.55;
const PARTIAL_TRANSCRIPT_COVERAGE: f32 = 0.20;
const MIN_CONTIGUOUS_PARTIAL_WORDS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserContextMode {
    NotesOnly,
    PartialReference,
    ReferenceTranscript,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserContextReport {
    pub mode: Option<UserContextMode>,
    pub matched_asr_words: usize,
    pub total_asr_words: usize,
    pub refine_report: RefineReport,
}

impl UserContextReport {
    pub fn coverage(&self) -> f32 {
        if self.total_asr_words == 0 {
            0.0
        } else {
            self.matched_asr_words as f32 / self.total_asr_words as f32
        }
    }
}

/// Applies arbitrary user-supplied pre-transcription text (notes, show notes,
/// partial excerpts, or a full transcript mixed with extra info) to a recognized
/// transcript without asking the user to declare which kind of text it is.
///
/// - When the text contains substantial monotonic verbatim overlap with the spoken
///   audio, aligned spoken regions adopt the user's exact spelling, casing,
///   punctuation, and paragraph breaks while inheriting the speech model's 10 ms
///   word timestamps. Leading/trailing/inserted non-spoken notes are ignored, and
///   spoken audio omitted from the pasted text is preserved from ASR.
/// - Otherwise, the transcript keeps the speech model's words and paragraphs and
///   runs `refine()` using all terms extracted from the user text plus metadata/OCR.
pub fn apply_user_context(
    transcript: &mut Transcript,
    raw_context: &str,
    hints: &TranscriptionHints,
) -> UserContextReport {
    apply_user_context_with_ngram(transcript, raw_context, hints, None)
}

/// Applies arbitrary user-supplied pre-transcription text, passing an optional English
/// 3-gram scorer to `refine_with_ngram` for `NotesOnly` and unaligned `AsrFallback` spans.
pub fn apply_user_context_with_ngram(
    transcript: &mut Transcript,
    raw_context: &str,
    hints: &TranscriptionHints,
    ngram: Option<&NgramScorer>,
) -> UserContextReport {
    let trimmed = raw_context.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        let (total_asr_words, refine_report) =
            finish_without_alignment(transcript, hints, ngram);
        return UserContextReport {
            mode: None,
            matched_asr_words: 0,
            total_asr_words,
            refine_report,
        };
    }

    let asr_words = flatten_asr_words(transcript);
    let total_asr_words = asr_words.len();
    if total_asr_words == 0 {
        return UserContextReport {
            mode: Some(UserContextMode::NotesOnly),
            matched_asr_words: 0,
            total_asr_words: 0,
            refine_report: RefineReport::default(),
        };
    }

    let ref_tokens = tokenize_reference_text(trimmed);
    if ref_tokens.len() < MIN_MATCHED_WORDS_FOR_ALIGN {
        let (_, refine_report) = finish_without_alignment(transcript, hints, ngram);
        return UserContextReport {
            mode: Some(UserContextMode::NotesOnly),
            matched_asr_words: 0,
            total_asr_words,
            refine_report,
        };
    }

    let anchors = find_monotonic_anchors(&asr_words, &ref_tokens);
    let plan = build_alignment_plan(&asr_words, &ref_tokens, &anchors, transcript.duration);
    let coverage = plan.matched_asr_words as f32 / total_asr_words as f32;

    let mode = if plan.matched_asr_words >= MIN_MATCHED_WORDS_FOR_ALIGN
        && coverage >= FULL_TRANSCRIPT_COVERAGE
    {
        UserContextMode::ReferenceTranscript
    } else if plan.matched_asr_words >= MIN_MATCHED_WORDS_FOR_ALIGN
        && coverage >= PARTIAL_TRANSCRIPT_COVERAGE
        && plan.longest_aligned_run >= MIN_CONTIGUOUS_PARTIAL_WORDS
    {
        UserContextMode::PartialReference
    } else {
        UserContextMode::NotesOnly
    };

    if mode == UserContextMode::NotesOnly {
        let (_, refine_report) = finish_without_alignment(transcript, hints, ngram);
        return UserContextReport {
            mode: Some(mode),
            matched_asr_words: plan.matched_asr_words,
            total_asr_words,
            refine_report,
        };
    }

    let (aligned, refine_report) =
        materialize_aligned_transcript(plan.blocks, transcript.duration, hints, ngram);
    *transcript = aligned;
    UserContextReport {
        mode: Some(mode),
        matched_asr_words: plan.matched_asr_words,
        total_asr_words,
        refine_report,
    }
}

fn finish_without_alignment(
    transcript: &mut Transcript,
    hints: &TranscriptionHints,
    ngram: Option<&NgramScorer>,
) -> (usize, RefineReport) {
    let owned = Transcript {
        duration: transcript.duration,
        segments: std::mem::take(&mut transcript.segments),
    };
    let mut readable = owned.into_readable_paragraphs();
    let refine_report = refine_with_ngram(&mut readable, hints, ngram);
    let total_asr_words = count_words(&readable);
    *transcript = readable;
    (total_asr_words, refine_report)
}

#[derive(Clone)]
struct AsrToken {
    word: Word,
    norm: String,
    start_ms: u64,
    end_ms: u64,
}

#[derive(Clone)]
struct RefToken {
    text: String,
    norm: String,
    space_before: bool,
    paragraph_break_before: bool,
    weight: u64,
}

#[derive(Clone, Copy, Debug)]
struct Anchor {
    asr_start: usize,
    ref_start: usize,
    len: usize,
}

enum OutputBlock {
    Aligned(Vec<(Word, bool)>),
    AsrFallback(Vec<Word>),
}

struct AlignmentPlan {
    blocks: Vec<OutputBlock>,
    matched_asr_words: usize,
    longest_aligned_run: usize,
}

fn count_words(transcript: &Transcript) -> usize {
    transcript.segments.iter().map(|seg| seg.words.len()).sum()
}

fn flatten_asr_words(transcript: &Transcript) -> Vec<AsrToken> {
    let mut out = Vec::new();
    for segment in &transcript.segments {
        for word in &segment.words {
            out.push(AsrToken {
                norm: normalize_word(&word.text),
                start_ms: word.start.as_millis() as u64,
                end_ms: word.end.as_millis() as u64,
                word: word.clone(),
            });
        }
    }
    out
}

fn tokenize_reference_text(raw: &str) -> Vec<RefToken> {
    let bounded = truncate_utf8_bytes(raw, MAX_USER_CONTEXT_BYTES);
    let cleaned: Cow<'_, str> = if bounded.contains('\r') {
        Cow::Owned(bounded.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(bounded)
    };
    let mut tokens: Vec<RefToken> = Vec::new();
    let mut pending_paragraph_break = false;

    for raw_line in cleaned.split('\n') {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            if !tokens.is_empty() {
                pending_paragraph_break = true;
            }
            continue;
        }
        let line = strip_non_spoken_line_prefixes(trimmed);
        if line.is_empty() {
            continue;
        }
        let filtered = strip_inline_urls_and_timestamps(&line);
        if filtered.is_empty() {
            continue;
        }

        let pieces = split_word_pieces(&filtered);
        if pieces.is_empty() {
            continue;
        }
        let mut first_in_line = true;
        for piece in pieces {
            let norm = normalize_word(&piece.text);
            if norm.is_empty() {
                continue;
            }
            let space_before = if tokens.is_empty() {
                false
            } else if first_in_line {
                needs_joining_space(&tokens.last().unwrap().text, &piece.text)
            } else {
                piece.space_before
            };
            let weight = norm.chars().count().max(1) as u64;
            tokens.push(RefToken {
                text: piece.text,
                norm,
                space_before,
                paragraph_break_before: first_in_line && pending_paragraph_break,
                weight,
            });
            first_in_line = false;
            pending_paragraph_break = false;
        }
    }

    tokens
}

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn strip_non_spoken_line_prefixes(line: &str) -> String {
    let mut current = line.trim();
    // Strip markdown heading markers, blockquotes, and bullet prefixes.
    loop {
        if let Some(rest) = current.strip_prefix('#') {
            current = rest.trim_start_matches('#').trim_start();
            continue;
        }
        if let Some(rest) = current.strip_prefix('>') {
            current = rest.trim_start();
            continue;
        }
        if let Some(rest) = current
            .strip_prefix("- ")
            .or_else(|| current.strip_prefix("* "))
            .or_else(|| current.strip_prefix("• "))
            .or_else(|| current.strip_prefix("– "))
            .or_else(|| current.strip_prefix("— "))
        {
            current = rest.trim_start();
            continue;
        }
        if let Some(rest) = strip_leading_timestamp_token(current) {
            current = rest;
            continue;
        }
        break;
    }

    // Strip short speaker prefixes like "Host:", "Speaker 1:", "Sarah Lane:"
    // while keeping lines like "source: 9to5Mac" or normal sentences intact.
    if let Some(rest) = strip_speaker_prefix(current) {
        current = rest;
    }

    current.trim().to_owned()
}

fn strip_leading_timestamp_token(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let (inner, after) = if let Some(rest) = trimmed.strip_prefix('[') {
        let close = rest.find(']')?;
        (&rest[..close], &rest[close + 1..])
    } else if let Some(rest) = trimmed.strip_prefix('(') {
        let close = rest.find(')')?;
        (&rest[..close], &rest[close + 1..])
    } else {
        let token_end = trimmed.find(char::is_whitespace)?;
        (&trimmed[..token_end], &trimmed[token_end..])
    };
    if is_timestamp_like(inner.trim()) {
        Some(after.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '-' || ch == '–' || ch == ':'))
    } else {
        None
    }
}

fn is_timestamp_like(token: &str) -> bool {
    let parts: Vec<&str> = token.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return false;
    }
    parts.iter().enumerate().all(|(idx, part)| {
        let clean = if idx + 1 == parts.len() {
            part.split(['.', ',']).next().unwrap_or(part)
        } else {
            part
        };
        !clean.is_empty() && clean.len() <= 2 && clean.bytes().all(|b| b.is_ascii_digit())
    })
}

fn strip_speaker_prefix(line: &str) -> Option<&str> {
    let colon_idx = line.find([':', '：'])?;
    if colon_idx == 0 || colon_idx > 32 {
        return None;
    }
    let prefix = line[..colon_idx].trim();
    let rest = line[colon_idx + line[colon_idx..].chars().next()?.len_utf8()..].trim();
    if rest.is_empty() {
        return None;
    }
    let lower = prefix.to_ascii_lowercase();
    if matches!(lower.as_str(), "http" | "https" | "source" | "note" | "notes") {
        return None;
    }
    let words: Vec<&str> = prefix.split_whitespace().collect();
    if words.is_empty() || words.len() > 3 {
        return None;
    }
    let looks_like_label = words.iter().all(|word| {
        word.chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '-' | '\'' | '_'))
            && word
                .chars()
                .next()
                .is_some_and(|ch| ch.is_uppercase() || ch.is_ascii_digit() || !ch.is_ascii())
    });
    looks_like_label.then_some(rest)
}

fn strip_inline_urls_and_timestamps(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for word in line.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("www.")
        {
            continue;
        }
        let unbracketed = word.trim_matches(|ch: char| matches!(ch, '[' | ']' | '(' | ')'));
        if is_timestamp_like(unbracketed) {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn find_monotonic_anchors(asr: &[AsrToken], reference: &[RefToken]) -> Vec<Anchor> {
    let mut candidates = collect_ngram_anchors::<3>(asr, reference, MAX_ANCHOR_OCCURRENCES);
    if candidates.len() < 4 || asr.len() < 40 {
        let bigrams = collect_ngram_anchors::<2>(asr, reference, 2);
        candidates.extend(bigrams);
    }
    if candidates.is_empty() {
        return Vec::new();
    }

    // Sort by (asr_start ASC, ref_start DESC) so equal asr_start anchors don't chain onto each other.
    candidates.sort_by(|a, b| {
        a.asr_start
            .cmp(&b.asr_start)
            .then_with(|| a.ref_start.cmp(&b.ref_start))
            .then_with(|| b.len.cmp(&a.len))
    });
    candidates.dedup_by(|a, b| a.asr_start == b.asr_start && a.ref_start == b.ref_start);

    let chain = weighted_monotonic_chain(&candidates);
    merge_overlapping_anchors(chain)
}

fn collect_ngram_anchors<const N: usize>(
    asr: &[AsrToken],
    reference: &[RefToken],
    max_occ: usize,
) -> Vec<Anchor> {
    if asr.len() < N || reference.len() < N {
        return Vec::new();
    }

    let mut asr_map: HashMap<[&str; N], Vec<usize>> = HashMap::new();
    for i in 0..=asr.len() - N {
        let key: [&str; N] = std::array::from_fn(|k| asr[i + k].norm.as_str());
        if key.iter().any(|part| part.is_empty()) {
            continue;
        }
        let entry = asr_map.entry(key).or_default();
        if entry.len() <= max_occ {
            entry.push(i);
        }
    }

    let mut ref_map: HashMap<[&str; N], Vec<usize>> = HashMap::new();
    for j in 0..=reference.len() - N {
        let key: [&str; N] = std::array::from_fn(|k| reference[j + k].norm.as_str());
        if !asr_map.contains_key(&key) {
            continue;
        }
        let entry = ref_map.entry(key).or_default();
        if entry.len() <= max_occ {
            entry.push(j);
        }
    }

    let mut anchors = Vec::new();
    for (key, asr_positions) in &asr_map {
        if asr_positions.len() > max_occ {
            continue;
        }
        let Some(ref_positions) = ref_map.get(key) else {
            continue;
        };
        if ref_positions.len() > max_occ {
            continue;
        }
        for &a in asr_positions {
            for &r in ref_positions {
                anchors.push(Anchor {
                    asr_start: a,
                    ref_start: r,
                    len: N,
                });
            }
        }
    }
    anchors
}

/// Finds a high-weight non-overlapping strictly monotonic chain of anchors in O(K log K)
/// using a Fenwick tree over compressed `ref_start` coordinates, with a diagonal-continuity
/// bonus so coherent contiguous spans beat scattered coincidence matches.
fn weighted_monotonic_chain(candidates: &[Anchor]) -> Vec<Anchor> {
    if candidates.is_empty() {
        return Vec::new();
    }

    // Coordinate-compress all ref positions (starts and ends).
    let mut ref_coords: Vec<usize> = candidates
        .iter()
        .flat_map(|a| [a.ref_start, a.ref_start + a.len])
        .collect();
    ref_coords.sort_unstable();
    ref_coords.dedup();
    let coord_index = |val: usize| -> usize { ref_coords.binary_search(&val).unwrap_or(0) + 1 };

    // Fenwick tree storing best (score, candidate_index) for prefix of ref_end <= ref_start.
    let tree_len = ref_coords.len() + 2;
    let mut bit: Vec<(i64, Option<usize>)> = vec![(0, None); tree_len];
    let mut dp_score = vec![0i64; candidates.len()];
    let mut dp_prev: Vec<Option<usize>> = vec![None; candidates.len()];

    // Pending updates indexed by asr_end so we only insert an anchor into the BIT once
    // current asr_start >= prev.asr_end (strictly non-overlapping in ASR).
    let mut pending: BinaryHeap<Reverse<(usize, usize)>> = BinaryHeap::with_capacity(candidates.len());

    // Also allow consecutive overlapping anchors on the exact same diagonal (a+1, r+1)
    // to extend seamlessly by looking up exact previous diagonal match.
    let mut diag_last: HashMap<(usize, usize), usize> = HashMap::with_capacity(candidates.len());

    let mut best_overall: (i64, Option<usize>) = (0, None);

    for (idx, anchor) in candidates.iter().enumerate() {
        // Flush all anchors whose asr_end <= anchor.asr_start.
        while let Some(&Reverse((asr_end, prev_idx))) = pending.peek() {
            if asr_end > anchor.asr_start {
                break;
            }
            pending.pop();
            let end_pos = coord_index(candidates[prev_idx].ref_start + candidates[prev_idx].len);
            bit_update(&mut bit, end_pos, (dp_score[prev_idx], Some(prev_idx)));
        }

        let start_pos = coord_index(anchor.ref_start);
        let (mut best_prev_score, best_prev_idx) = bit_query(&bit, start_pos);

        // Prefer seamless 1-step diagonal extension (sliding n-gram window).
        if anchor.asr_start > 0
            && anchor.ref_start > 0
            && let Some(&prev_idx) = diag_last.get(&(anchor.asr_start - 1, anchor.ref_start - 1))
        {
            let diag_score = dp_score[prev_idx] + 2;
            if diag_score > best_prev_score + (anchor.len as i64 * 2) {
                dp_score[idx] = diag_score;
                dp_prev[idx] = Some(prev_idx);
                diag_last.insert((anchor.asr_start, anchor.ref_start), idx);
                pending.push(Reverse((anchor.asr_start + anchor.len, idx)));
                if dp_score[idx] > best_overall.0 {
                    best_overall = (dp_score[idx], Some(idx));
                }
                continue;
            }
        }

        // Small proximity bonus when ref gap closely tracks asr gap.
        if let Some(prev_idx) = best_prev_idx {
            let prev = candidates[prev_idx];
            let da = anchor.asr_start.saturating_sub(prev.asr_start + prev.len);
            let dr = anchor.ref_start.saturating_sub(prev.ref_start + prev.len);
            if da.abs_diff(dr) <= 4 && da <= 24 {
                best_prev_score += 1;
            }
        }

        let score = best_prev_score + (anchor.len as i64 * 2);
        dp_score[idx] = score;
        dp_prev[idx] = best_prev_idx;
        diag_last.insert((anchor.asr_start, anchor.ref_start), idx);
        pending.push(Reverse((anchor.asr_start + anchor.len, idx)));

        if score > best_overall.0 {
            best_overall = (score, Some(idx));
        }
    }

    let mut chain = Vec::new();
    let mut cur = best_overall.1;
    while let Some(idx) = cur {
        chain.push(candidates[idx]);
        cur = dp_prev[idx];
    }
    chain.reverse();
    chain
}

type MatchedSpans = Vec<Option<(u64, u64)>>;

fn bit_update(bit: &mut [(i64, Option<usize>)], mut pos: usize, value: (i64, Option<usize>)) {
    while pos < bit.len() {
        if value.0 > bit[pos].0 {
            bit[pos] = value;
        }
        pos += pos.isolate_lowest_one();
    }
}

fn bit_query(bit: &[(i64, Option<usize>)], mut pos: usize) -> (i64, Option<usize>) {
    let mut best = (0i64, None);
    while pos > 0 {
        if bit[pos].0 > best.0 {
            best = bit[pos];
        }
        pos -= pos.isolate_lowest_one();
    }
    best
}

fn merge_overlapping_anchors(anchors: Vec<Anchor>) -> Vec<Anchor> {
    let mut merged: Vec<Anchor> = Vec::new();
    for anchor in anchors {
        if let Some(last) = merged.last_mut() {
            let last_asr_end = last.asr_start + last.len;
            let last_ref_end = last.ref_start + last.len;
            let same_diag = anchor.asr_start + last.ref_start == anchor.ref_start + last.asr_start;
            if same_diag && anchor.asr_start <= last_asr_end && anchor.ref_start <= last_ref_end {
                let new_end = (anchor.asr_start + anchor.len).max(last_asr_end);
                last.len = new_end - last.asr_start;
                continue;
            }
            if anchor.asr_start < last_asr_end || anchor.ref_start < last_ref_end {
                // Trim overlap from the incoming anchor.
                let skip_a = last_asr_end.saturating_sub(anchor.asr_start);
                let skip_r = last_ref_end.saturating_sub(anchor.ref_start);
                let skip = skip_a.max(skip_r);
                if skip >= anchor.len {
                    continue;
                }
                merged.push(Anchor {
                    asr_start: anchor.asr_start + skip,
                    ref_start: anchor.ref_start + skip,
                    len: anchor.len - skip,
                });
                continue;
            }
        }
        merged.push(anchor);
    }
    merged
}

struct PlanBuilder {
    blocks: Vec<OutputBlock>,
    matched_asr_words: usize,
    current_aligned_run: usize,
    longest_aligned_run: usize,
    prev_end_ms: u64,
}

impl PlanBuilder {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            matched_asr_words: 0,
            current_aligned_run: 0,
            longest_aligned_run: 0,
            prev_end_ms: 0,
        }
    }

    fn push_aligned(&mut self, items: Vec<(Word, bool)>, matched_count: usize) {
        if let Some((last, _)) = items.last() {
            self.prev_end_ms = self.prev_end_ms.max(last.end.as_millis() as u64);
        }
        self.matched_asr_words += matched_count;
        self.current_aligned_run += matched_count;
        self.longest_aligned_run = self.longest_aligned_run.max(self.current_aligned_run);
        if let Some(OutputBlock::Aligned(existing)) = self.blocks.last_mut() {
            existing.extend(items);
        } else {
            self.blocks.push(OutputBlock::Aligned(items));
        }
    }

    fn push_fallback(&mut self, slice: &[AsrToken]) {
        if slice.is_empty() {
            return;
        }
        if let Some(last) = slice.last() {
            self.prev_end_ms = self.prev_end_ms.max(last.end_ms);
        }
        self.current_aligned_run = 0;
        let words: Vec<Word> = slice.iter().map(|t| t.word.clone()).collect();
        if let Some(OutputBlock::AsrFallback(existing)) = self.blocks.last_mut() {
            existing.extend(words);
        } else {
            self.blocks.push(OutputBlock::AsrFallback(words));
        }
    }

    fn finish(self) -> AlignmentPlan {
        AlignmentPlan {
            blocks: self.blocks,
            matched_asr_words: self.matched_asr_words,
            longest_aligned_run: self.longest_aligned_run,
        }
    }
}

fn build_alignment_plan(
    asr: &[AsrToken],
    reference: &[RefToken],
    anchors: &[Anchor],
    duration: Duration,
) -> AlignmentPlan {
    let duration_ms = duration.as_millis() as u64;
    if anchors.is_empty() {
        return AlignmentPlan {
            blocks: vec![OutputBlock::AsrFallback(
                asr.iter().map(|t| t.word.clone()).collect(),
            )],
            matched_asr_words: 0,
            longest_aligned_run: 0,
        };
    }

    let mut builder = PlanBuilder::new();

    // Leading edge before first anchor: try aligning a bounded window immediately before first_ref.
    let first = anchors[0];
    if first.asr_start > 0 {
        let asr_slice = &asr[..first.asr_start];
        let ref_window_start = first
            .ref_start
            .saturating_sub(first.asr_start.saturating_add(MAX_EDGE_REF_EXTRA));
        let ref_slice = &reference[ref_window_start..first.ref_start];
        let end_bound = asr[first.asr_start].start_ms.min(duration_ms);
        if let Some((words, matched)) = align_edge_gap(
            asr_slice,
            ref_slice,
            EdgeSide::Leading,
            0,
            end_bound,
            duration_ms,
        ) {
            builder.push_aligned(words, matched);
        } else {
            builder.push_fallback(asr_slice);
        }
    }

    for (idx, &anchor) in anchors.iter().enumerate() {
        // Emit exact anchor words with ASR timestamps.
        let mut anchor_words = Vec::with_capacity(anchor.len);
        let mut cursor_ms = builder.prev_end_ms;
        for k in 0..anchor.len {
            let a = &asr[anchor.asr_start + k];
            let r = &reference[anchor.ref_start + k];
            let start = a.start_ms.max(cursor_ms).min(duration_ms);
            let end = a.end_ms.max(start).min(duration_ms);
            cursor_ms = end;
            anchor_words.push((
                Word {
                    text: r.text.clone(),
                    space_before: r.space_before,
                    start: Duration::from_millis(start),
                    end: Duration::from_millis(end),
                    confidence: Some(1.0),
                    alternative: None,
                },
                r.paragraph_break_before,
            ));
        }
        builder.push_aligned(anchor_words, anchor.len);

        // Handle internal gap before the next anchor.
        let Some(&next) = anchors.get(idx + 1) else {
            continue;
        };
        let asr_gap_start = anchor.asr_start + anchor.len;
        let asr_gap_end = next.asr_start;
        let ref_gap_start = anchor.ref_start + anchor.len;
        let ref_gap_end = next.ref_start;

        if asr_gap_start == asr_gap_end {
            // ASR has 0 words between anchors; ignore inserted editorial notes in reference text.
            continue;
        }
        let asr_slice = &asr[asr_gap_start..asr_gap_end];
        let ref_slice = &reference[ref_gap_start..ref_gap_end];
        let next_start_ms = asr[asr_gap_end].start_ms.min(duration_ms);

        if let Some((words, matched)) = align_internal_gap(
            asr_slice,
            ref_slice,
            builder.prev_end_ms,
            next_start_ms,
            duration_ms,
        ) {
            builder.push_aligned(words, matched);
        } else {
            builder.push_fallback(asr_slice);
        }
    }

    // Trailing edge after last anchor.
    let last = *anchors.last().unwrap();
    let tail_asr_start = last.asr_start + last.len;
    let tail_ref_start = last.ref_start + last.len;
    if tail_asr_start < asr.len() {
        let asr_slice = &asr[tail_asr_start..];
        let ref_window_end = tail_ref_start
            .saturating_add(asr_slice.len().saturating_add(MAX_EDGE_REF_EXTRA))
            .min(reference.len());
        let ref_slice = &reference[tail_ref_start..ref_window_end];
        if let Some((words, matched)) = align_edge_gap(
            asr_slice,
            ref_slice,
            EdgeSide::Trailing,
            builder.prev_end_ms,
            duration_ms,
            duration_ms,
        ) {
            builder.push_aligned(words, matched);
        } else {
            builder.push_fallback(asr_slice);
        }
    }

    builder.finish()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeSide {
    Leading,
    Trailing,
}

fn align_edge_gap(
    asr: &[AsrToken],
    reference: &[RefToken],
    side: EdgeSide,
    min_ms: u64,
    max_ms: u64,
    duration_ms: u64,
) -> Option<(Vec<(Word, bool)>, usize)> {
    if asr.is_empty()
        || reference.is_empty()
        || asr.len() > MAX_GAP_ASR_WORDS
        || reference.len() > MAX_GAP_REF_WORDS
        || asr.len().saturating_mul(reference.len()) > MAX_GAP_DP_CELLS
    {
        return None;
    }

    let accepts_edge = |matched_count: usize, used_ref_prefix: usize| {
        let quality = matched_count as f32 / asr.len() as f32;
        let short_fix =
            asr.len() <= 3 && used_ref_prefix <= 4 && used_ref_prefix > 0 && matched_count >= 1;
        quality >= 0.45 || short_fix
    };

    // For leading edge, align reversed so trailing unmatched reference header notes are free to skip.
    // For trailing edge, align forward so trailing unmatched reference footer notes are free to skip.
    if side == EdgeSide::Leading {
        let rev_asr: Vec<AsrToken> = asr.iter().rev().cloned().collect();
        let rev_ref: Vec<RefToken> = reference.iter().rev().cloned().collect();
        let (matched_ref_for_asr, matched_count, used_ref_prefix) =
            semi_global_dp(&rev_asr, &rev_ref)?;
        if !accepts_edge(matched_count, used_ref_prefix) {
            return None;
        }
        // Map back to forward order over the exact suffix of `reference` used.
        let ref_start = reference.len() - used_ref_prefix;
        let used_ref = &reference[ref_start..];
        let mut ref_spans: Vec<Option<(u64, u64)>> = vec![None; used_ref.len()];
        for (rev_r_idx, span) in matched_ref_for_asr.into_iter().take(used_ref.len()).enumerate() {
            let fwd_idx = used_ref.len() - 1 - rev_r_idx;
            ref_spans[fwd_idx] = span;
        }
        let words = interpolate_ref_words(used_ref, &ref_spans, min_ms, max_ms, duration_ms);
        Some((words, matched_count))
    } else {
        let (ref_spans, matched_count, used_ref_prefix) = semi_global_dp(asr, reference)?;
        if !accepts_edge(matched_count, used_ref_prefix) {
            return None;
        }
        let used_ref = &reference[..used_ref_prefix];
        let words =
            interpolate_ref_words(used_ref, &ref_spans[..used_ref_prefix], min_ms, max_ms, duration_ms);
        Some((words, matched_count))
    }
}

fn align_internal_gap(
    asr: &[AsrToken],
    reference: &[RefToken],
    min_ms: u64,
    max_ms: u64,
    duration_ms: u64,
) -> Option<(Vec<(Word, bool)>, usize)> {
    if asr.is_empty()
        || reference.is_empty()
        || asr.len() > MAX_GAP_ASR_WORDS
        || reference.len() > MAX_GAP_REF_WORDS
        || reference.len() > asr.len().saturating_mul(2).saturating_add(12)
        || asr.len().saturating_mul(reference.len()) > MAX_GAP_DP_CELLS
    {
        return None;
    }

    let alignment = global_gap_dp(asr, reference);
    let matched_count = alignment.matched_asr_words;
    let asr_ratio = matched_count as f32 / asr.len() as f32;
    let ref_ratio = matched_count as f32 / reference.len() as f32;

    // Accept either:
    // 1. Short local substitution between exact anchors (e.g. ASR "Massimo" vs ref "Masimo",
    //    or ASR "SOC Radar" vs ref "SOCRadar", or 1-4 mismatched words).
    // 2. Longer gap with solid bidirectional word overlap.
    let short_local_repair = asr.len() <= 4 && reference.len() <= 4;
    let solid_overlap = asr_ratio >= 0.40 && ref_ratio >= 0.35;
    if !short_local_repair && !solid_overlap {
        return None;
    }

    let words = interpolate_ref_words(reference, &alignment.spans, min_ms, max_ms, duration_ms);
    Some((words, matched_count))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    SkipRef,
    SkipAsr,
    Match1To1,
    Match1To2,
    Match2To1,
}

fn build_gap_dp(asr: &[AsrToken], reference: &[RefToken]) -> (Vec<i32>, Vec<Step>) {
    let n = reference.len();
    let m = asr.len();
    let width = m + 1;
    let mut scores = vec![i32::MIN / 4; (n + 1) * width];
    let mut trace = vec![Step::SkipRef; (n + 1) * width];
    scores[0] = 0;
    for i in 1..=n {
        scores[i * width] = (i as i32) * -3;
        trace[i * width] = Step::SkipRef;
    }
    for j in 1..=m {
        scores[j] = (j as i32) * -3;
        trace[j] = Step::SkipAsr;
    }
    fill_dp_body(asr, reference, &mut scores, &mut trace);
    (scores, trace)
}

struct GapAlignment {
    spans: MatchedSpans,
    matched_asr_words: usize,
}

fn global_gap_dp(asr: &[AsrToken], reference: &[RefToken]) -> GapAlignment {
    let (_, trace) = build_gap_dp(asr, reference);
    backtrack_dp(asr, reference, &trace, reference.len(), asr.len())
}

/// Semi-global alignment where `asr` (cols 1..=m) must be consumed completely,
/// while trailing extra `reference` words (after row `best_i`) are free to skip.
fn semi_global_dp(
    asr: &[AsrToken],
    reference: &[RefToken],
) -> Option<(MatchedSpans, usize, usize)> {
    let (scores, trace) = build_gap_dp(asr, reference);
    let m = asr.len();
    let width = m + 1;
    let best_i = (1..=reference.len()).max_by_key(|&i| scores[i * width + m])?;
    let alignment = backtrack_dp(asr, reference, &trace, best_i, m);
    Some((alignment.spans, alignment.matched_asr_words, best_i))
}

fn fill_dp_body(
    asr: &[AsrToken],
    reference: &[RefToken],
    scores: &mut [i32],
    trace: &mut [Step],
) {
    let n = reference.len();
    let m = asr.len();
    let width = m + 1;

    for i in 1..=n {
        for j in 1..=m {
            let mut best = scores[(i - 1) * width + j] - 3;
            let mut step = Step::SkipRef;

            let skip_a = scores[i * width + (j - 1)] - 3;
            if skip_a > best {
                best = skip_a;
                step = Step::SkipAsr;
            }
            if let Some(bonus) = token_match_score(&reference[i - 1].norm, &asr[j - 1].norm) {
                let candidate = scores[(i - 1) * width + (j - 1)] + bonus;
                if candidate > best {
                    best = candidate;
                    step = Step::Match1To1;
                }
            }
            if j >= 2
                && joined_equals(&reference[i - 1].norm, &asr[j - 2].norm, &asr[j - 1].norm)
            {
                let candidate = scores[(i - 1) * width + (j - 2)] + 11;
                if candidate > best {
                    best = candidate;
                    step = Step::Match1To2;
                }
            }
            if i >= 2
                && joined_equals(&asr[j - 1].norm, &reference[i - 2].norm, &reference[i - 1].norm)
            {
                let candidate = scores[(i - 2) * width + (j - 1)] + 11;
                if candidate > best {
                    best = candidate;
                    step = Step::Match2To1;
                }
            }

            scores[i * width + j] = best;
            trace[i * width + j] = step;
        }
    }
}

fn backtrack_dp(
    asr: &[AsrToken],
    reference: &[RefToken],
    trace: &[Step],
    end_i: usize,
    end_j: usize,
) -> GapAlignment {
    let width = asr.len() + 1;
    let mut aligned = vec![None; end_i];
    let mut matched_asr = 0usize;
    let mut i = end_i;
    let mut j = end_j;
    while i > 0 || j > 0 {
        match trace[i * width + j] {
            Step::Match1To1 => {
                let a = &asr[j - 1];
                aligned[i - 1] = Some((a.start_ms, a.end_ms));
                matched_asr += 1;
                i -= 1;
                j -= 1;
            }
            Step::Match1To2 => {
                let first = &asr[j - 2];
                let second = &asr[j - 1];
                aligned[i - 1] = Some((first.start_ms, second.end_ms.max(first.start_ms)));
                matched_asr += 2;
                i -= 1;
                j -= 2;
            }
            Step::Match2To1 => {
                let a = &asr[j - 1];
                let w1 = reference[i - 2].weight.max(1);
                let w2 = reference[i - 1].weight.max(1);
                let span = a.end_ms.saturating_sub(a.start_ms);
                let mid = a.start_ms + span * w1 / (w1 + w2);
                aligned[i - 2] = Some((a.start_ms, mid));
                aligned[i - 1] = Some((mid, a.end_ms.max(mid)));
                matched_asr += 1;
                i -= 2;
                j -= 1;
            }
            Step::SkipRef => i = i.saturating_sub(1),
            Step::SkipAsr => j = j.saturating_sub(1),
        }
    }
    GapAlignment {
        spans: aligned,
        matched_asr_words: matched_asr,
    }
}

fn interpolate_ref_words(
    reference: &[RefToken],
    matched: &[Option<(u64, u64)>],
    min_ms: u64,
    max_ms: u64,
    duration_ms: u64,
) -> Vec<(Word, bool)> {
    let mut out = Vec::with_capacity(reference.len());
    let mut cursor_ms = min_ms.min(duration_ms);
    let max_bound = max_ms.max(cursor_ms).min(duration_ms);
    let mut i = 0;

    while i < reference.len() {
        if let Some((start_ms, end_ms)) = matched[i] {
            let start = start_ms.max(cursor_ms).min(duration_ms);
            let end = end_ms.max(start).min(duration_ms);
            cursor_ms = end;
            out.push((
                Word {
                    text: reference[i].text.clone(),
                    space_before: reference[i].space_before,
                    start: Duration::from_millis(start),
                    end: Duration::from_millis(end),
                    confidence: Some(1.0),
                    alternative: None,
                },
                reference[i].paragraph_break_before,
            ));
            i += 1;
            continue;
        }

        let run_start = i;
        while i < reference.len() && matched[i].is_none() {
            i += 1;
        }
        let span_start = cursor_ms;
        let span_end = matched
            .get(i)
            .and_then(|entry| *entry)
            .map(|(next_start, _)| next_start.max(span_start).min(duration_ms))
            .unwrap_or(max_bound)
            .max(span_start);
        let span_len = span_end.saturating_sub(span_start);
        let total_weight: u64 = reference[run_start..i]
            .iter()
            .map(|tok| tok.weight.max(1))
            .sum::<u64>()
            .max(1);
        let mut acc = 0u64;
        for token in &reference[run_start..i] {
            let w_start = span_start + span_len * acc / total_weight;
            acc += token.weight.max(1);
            let w_end = (span_start + span_len * acc / total_weight).max(w_start);
            cursor_ms = w_end;
            out.push((
                Word {
                    text: token.text.clone(),
                    space_before: token.space_before,
                    start: Duration::from_millis(w_start),
                    end: Duration::from_millis(w_end),
                    confidence: Some(1.0),
                    alternative: None,
                },
                token.paragraph_break_before,
            ));
        }
    }

    out
}

fn materialize_aligned_transcript(
    blocks: Vec<OutputBlock>,
    duration: Duration,
    hints: &TranscriptionHints,
    ngram: Option<&NgramScorer>,
) -> (Transcript, RefineReport) {
    let mut segments: Vec<Segment> = Vec::new();
    let mut refine_report = RefineReport::default();

    for block in blocks {
        match block {
            OutputBlock::Aligned(items) => {
                // Group by explicit paragraph breaks from the reference text; if a single
                // paragraph is very long, let `into_readable_paragraphs` balance it cleanly.
                let mut current: Vec<Word> = Vec::new();
                for (mut word, break_before) in items {
                    if break_before && !current.is_empty() {
                        push_aligned_paragraph(&mut segments, std::mem::take(&mut current), duration);
                    }
                    if current.is_empty() {
                        word.space_before = false;
                    } else if !word.space_before {
                        word.space_before = needs_joining_space(&current.last().unwrap().text, &word.text);
                    }
                    current.push(word);
                }
                if !current.is_empty() {
                    push_aligned_paragraph(&mut segments, current, duration);
                }
            }
            OutputBlock::AsrFallback(words) => {
                if words.is_empty() {
                    continue;
                }
                let start = words.first().unwrap().start;
                let end = words.last().unwrap().end;
                let mut sub = Transcript {
                    duration,
                    segments: vec![Segment { start, end, words }],
                }
                .into_readable_paragraphs();
                let sub_report = refine_with_ngram(&mut sub, hints, ngram);
                refine_report.changes.extend(sub_report.changes);
                segments.extend(sub.segments);
            }
        }
    }

    // Ensure every segment's first word has `space_before = false` and valid start/end bounds.
    for segment in &mut segments {
        if let Some(first) = segment.words.first_mut() {
            first.space_before = false;
            segment.start = first.start;
        }
        if let Some(last) = segment.words.last() {
            segment.end = last.end.max(segment.start);
        }
    }

    (Transcript { duration, segments }, refine_report)
}

fn push_aligned_paragraph(segments: &mut Vec<Segment>, words: Vec<Word>, duration: Duration) {
    if words.is_empty() {
        return;
    }
    let start = words.first().unwrap().start;
    let end = words.last().unwrap().end;
    let seg = Segment { start, end, words };
    // Keep short/medium user paragraphs intact; only auto-split giant unparagraphed walls (> 120 words).
    if seg.words.len() > 120 {
        let split = Transcript {
            duration,
            segments: vec![seg],
        }
        .into_readable_paragraphs();
        segments.extend(split.segments);
    } else {
        segments.push(seg);
    }
}

fn token_match_score(a: &str, b: &str) -> Option<i32> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    if a == b {
        return Some(10);
    }
    let a_len = a.chars().count();
    let b_len = b.chars().count();
    let max_len = a_len.max(b_len);
    if max_len >= 4 {
        let a_chars: Vec<char> = a.chars().collect();
        let b_chars: Vec<char> = b.chars().collect();
        let dist = levenshtein_slice(&a_chars, &b_chars);
        if dist == 1 {
            return Some(7);
        }
        if max_len >= 6 && dist == 2 {
            return Some(4);
        }
    }
    if a.is_ascii() && b.is_ascii() && max_len >= 4 {
        let pa = super::refine::phonetic_code(a);
        let pb = super::refine::phonetic_code(b);
        if pa.len() >= 3 && pa == pb {
            return Some(6);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_asr_transcript(words: &[&str]) -> Transcript {
        let mut timed = Vec::with_capacity(words.len());
        let mut t = 0u64;
        for (idx, &text) in words.iter().enumerate() {
            let start = Duration::from_millis(t);
            let end = Duration::from_millis(t + 300);
            t += 350;
            timed.push(Word {
                text: text.to_owned(),
                space_before: idx > 0,
                start,
                end,
                confidence: Some(0.92),
                alternative: None,
            });
        }
        Transcript {
            duration: Duration::from_millis(t),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_millis(t),
                words: timed,
            }],
        }
    }

    fn joined_text(transcript: &Transcript) -> String {
        transcript
            .segments
            .iter()
            .map(|seg| {
                let mut line = String::new();
                for word in &seg.words {
                    if word.space_before && !line.is_empty() {
                        line.push(' ');
                    }
                    line.push_str(&word.text);
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    #[test]
    fn treats_paraphrased_show_notes_as_notes_only_and_fixes_entities() {
        let show_notes = "\
Show Notes
Apple Watch workaround stays
The Supreme Court declined Apple’s appeal of an import ban involving Masimo’s blood oxygen patents.
source: 9to5Mac
NemesIIS attacks add ransomware
Unit 42 saw Sorry ransomware exploit NemesIIS on an unpatched Exchange honeypot. SOCRadar says attacker logs suggest compromises across 96 organizations.
source: The Register
Amodei calls for AI speed limits
Anthropic CEO Dario Amodei says developers still don’t fully understand their models.
source: The Next Web";

        let mut hints = TranscriptionHints::default();
        hints.merge_user_context(show_notes);

        let mut transcript = make_asr_transcript(&[
            "Want", "to", "get", "this", "show", "ad", "free?", "These", "are", "the", "Daily",
            "Tech", "Headlines.", "The", "U.S.", "Supreme", "Court", "declined", "to", "hear",
            "Apple's", "appeal", "tied", "to", "Massimo's", "blood", "oxygen", "patents.",
            "Microsoft's", "Nemesis", "flaw", "continues", "to", "wreak", "havoc.", "SOC",
            "Radar", "says", "logs", "point", "to", "compromises.", "Anthropic", "CEO", "Dario",
            "Amode", "told", "CBS", "News", "more", "details", "today.",
        ]);

        let report = apply_user_context(&mut transcript, show_notes, &hints);
        assert_eq!(report.mode, Some(UserContextMode::NotesOnly));
        let text = joined_text(&transcript);
        assert!(text.contains("Masimo's"), "expected Masimo's in: {text}");
        assert!(text.contains("NemesIIS"), "expected NemesIIS in: {text}");
        assert!(text.contains("SOCRadar"), "expected SOCRadar in: {text}");
        assert!(text.contains("Dario Amodei"), "expected Dario Amodei in: {text}");
        assert!(text.contains("Want to get this show ad free?"), "must preserve spoken intro");
        assert!(!text.contains("9to5Mac"), "must not inject show notes source lines");
    }

    #[test]
    fn aligns_full_transcript_surrounded_by_extra_notes_and_speaker_labels() {
        let user_input = "\
Episode 42 — Notes
Topics: Anthropic, Dario Amodei, Masimo, NemesIIS
Link: https://example.com/episode-42

[00:00] Host: Welcome back everyone! Today Anthropic CEO Dario Amodei spoke about safety.

[00:05] Host: Meanwhile, Microsoft's NemesIIS flaw and Masimo's patents stayed in the headlines.

Show Notes & Takeaways:
- Remember to check the PDF later
- Subscribe at https://example.com";

        let mut hints = TranscriptionHints::default();
        hints.merge_user_context(user_input);

        let mut transcript = make_asr_transcript(&[
            "Welcome", "back", "everyone.", "Today", "Entropic", "CEO", "Dario", "Amode",
            "spoke", "about", "safety.", "Meanwhile", "Microsoft's", "Nemesis", "flaw", "and",
            "Massimo's", "patents", "stayed", "in", "the", "headlines.",
        ]);

        let report = apply_user_context(&mut transcript, user_input, &hints);
        assert_eq!(report.mode, Some(UserContextMode::ReferenceTranscript));
        assert_eq!(transcript.segments.len(), 2, "should preserve paragraph break");
        let text = joined_text(&transcript);
        assert!(text.contains("Welcome back everyone!"), "text: {text}");
        assert!(text.contains("Anthropic CEO Dario Amodei"), "text: {text}");
        assert!(text.contains("NemesIIS flaw and Masimo's patents"), "text: {text}");
        assert!(!text.contains("Episode 42"), "leading notes must be excluded: {text}");
        assert!(!text.contains("Host:"), "speaker label must be stripped: {text}");
        assert!(!text.contains("Takeaways"), "trailing notes must be excluded: {text}");

        // Timestamps remain strictly monotonic.
        let mut prev_start = Duration::ZERO;
        for seg in &transcript.segments {
            for word in &seg.words {
                assert!(word.start >= prev_start);
                assert!(word.end >= word.start);
                prev_start = word.start;
            }
        }
    }

    #[test]
    fn skips_inserted_editorial_notes_and_preserves_unlisted_spoken_sponsor_read() {
        let user_input = "\
Welcome back to our weekly engineering deep dive on distributed consensus protocols.

NOTE TO SELF: remember to double check Raft leader election timers and read the TLA+ paper before Friday's architecture meeting with the infrastructure group.

Now let us examine how Paxos handles network partitions and message delays cleanly.";

        let mut hints = TranscriptionHints::default();
        hints.merge_user_context(user_input);

        let mut transcript = make_asr_transcript(&[
            "Welcome", "back", "to", "our", "weekly", "engineering", "deep", "dive", "on",
            "distributed", "consensus", "protocols.",
            "Before", "we", "begin,", "this", "episode", "is", "sponsored", "by", "Acme",
            "Cloud", "Hosting", "for", "fast", "deployments.",
            "Now", "let", "us", "examine", "how", "Paxos", "handles", "network", "partitions",
            "and", "message", "delays", "cleanly.",
        ]);

        let report = apply_user_context(&mut transcript, user_input, &hints);
        assert!(matches!(
            report.mode,
            Some(UserContextMode::ReferenceTranscript | UserContextMode::PartialReference)
        ));
        let text = joined_text(&transcript);
        assert!(text.contains("distributed consensus protocols."));
        assert!(text.contains("sponsored by Acme Cloud Hosting"), "spoken sponsor read must be preserved");
        assert!(text.contains("Paxos handles network partitions"));
        assert!(!text.contains("NOTE TO SELF"), "inserted editorial note must not be injected");
        assert!(!text.contains("Friday's architecture meeting"));
    }

    #[test]
    fn aligns_cjk_reference_transcript_with_extra_notes() {
        let user_input = "\
筆記：今天討論量子計算與超導位元
連結：https://example.com

歡迎收聽今天的科技新聞節目，我們先來看看超導量子電腦的最新進展。

備註：稍後補上參考論文";

        let mut hints = TranscriptionHints::default();
        hints.merge_user_context(user_input);

        let asr_pieces = split_word_pieces("歡迎收聽今天的科技新聞節目我們先來看看超導量子電腦的最新進展");
        let words: Vec<&str> = asr_pieces.iter().map(|p| p.text.as_str()).collect();
        let mut transcript = make_asr_transcript(&words);

        let report = apply_user_context(&mut transcript, user_input, &hints);
        assert_eq!(report.mode, Some(UserContextMode::ReferenceTranscript));
        let text = joined_text(&transcript);
        assert!(text.contains("歡迎收聽今天的科技新聞節目，"), "punctuation preserved: {text}");
        assert!(!text.contains("筆記"), "leading notes excluded: {text}");
        assert!(!text.contains("備註"), "trailing notes excluded: {text}");
    }

    #[test]
    fn apply_user_context_with_ngram_refines_minimal_pairs_in_notes_only_mode() {
        let arpa = "\
\\data\\
ngram 1=9
ngram 2=3
ngram 3=1

\\1-grams:
-99\t<s>\t-0.5
-1.1\t</s>
-1.6\ta\t-0.4
-4.2\taccident\t-0.1
-5.3\tbiking\t-0.3
-2.8\tsaid\t-0.2
-2.1\tthat\t-0.2
-5.8\tviking\t-0.15
-2.0\twas\t-0.25

\\2-grams:
-1.2\twas a\t-0.1
-2.75\tbiking accident
-1.8\tthat was

\\3-grams:
-2.0\twas a biking

\\end\\
";
        let dir = std::env::temp_dir().join(format!(
            "listenfolio-reference-ngram-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let index = dir.join("mini-3gram.bin");
        super::super::ngram::compile_arpa(std::io::Cursor::new(arpa.as_bytes()), &index).unwrap();
        let scorer = NgramScorer::open(&index).unwrap();

        let mut transcript = make_asr_transcript(&[
            "You", "said", "that", "was", "a", "Viking", "accident.",
        ]);
        transcript.segments[0].words[5].confidence = Some(0.95);
        transcript.segments[0].words[6].confidence = Some(0.45);

        let report = apply_user_context_with_ngram(
            &mut transcript,
            "Episode notes: cycling safety discussion.",
            &TranscriptionHints::default(),
            Some(&scorer),
        );
        assert_eq!(report.mode, Some(UserContextMode::NotesOnly));
        assert_eq!(
            joined_text(&transcript),
            "You said that was a biking accident."
        );
        assert_eq!(report.refine_report.changes.len(), 1);
        assert_eq!(report.refine_report.changes[0].reason, "ngram_minimal_pair");

        drop(scorer);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
