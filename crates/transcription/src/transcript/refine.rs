use super::{
    Segment, Transcript, TranscriptionHints, Word, levenshtein_slice,
    ngram::{self, NgramScorer},
    split_word_affixes, strip_possessive,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// Single automatic text correction applied to a transcript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RefineChange {
    pub original: String,
    pub replacement: String,
    pub reason: &'static str,
}

/// Summary of automatic post-ASR corrections applied to a transcript.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RefineReport {
    pub changes: Vec<RefineChange>,
}

#[cfg(test)]
fn refine(transcript: &mut Transcript, hints: &TranscriptionHints) -> RefineReport {
    refine_with_ngram(transcript, hints, None)
}

/// Refines a transcript offline, optionally using a disk-backed English 3-gram scorer
/// to guard fused compound splits and repair phonetic minimal pairs.
pub fn refine_with_ngram(
    transcript: &mut Transcript,
    hints: &TranscriptionHints,
    ngram: Option<&NgramScorer>,
) -> RefineReport {
    let mut report = RefineReport::default();
    let pool = CandidatePool::build(transcript, hints);
    if !pool.is_empty() {
        for segment in &mut transcript.segments {
            refine_phrase_anchors(segment, &pool, &mut report);
            refine_multi_word_entities(segment, &pool, &mut report);
            refine_single_and_split_entities(segment, &pool, &mut report);
            refine_honorific_surnames(segment, &pool, &mut report);
            refine_person_given_names(segment, &pool, &mut report);
            refine_exact_casing(segment, &pool, ngram, &mut report);
        }
    }

    refine_repeated_phrases(transcript, ngram, &mut report);
    if let Some(scorer) = ngram {
        report
            .changes
            .extend(ngram::refine_minimal_pairs(transcript, hints, scorer));
    }
    report
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CandidateSource {
    Metadata,
    SelfConsistency,
}

impl CandidateSource {
    fn is_metadata(self) -> bool {
        self == Self::Metadata
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Possessive {
    PreserveExisting,
    RestoreApostropheS,
}

#[derive(Clone, Copy)]
struct SpanReplacement<'a> {
    start: usize,
    end: usize,
    words: &'a [String],
    possessive: Possessive,
}

#[derive(Clone, Debug)]
struct EntityCandidate {
    display: String,
    words: Vec<String>,
    norm_words: Vec<String>,
    phonetic_words: Vec<String>,
    joined_norm: String,
    joined_phonetic: String,
    source: CandidateSource,
    has_uppercase: bool,
    is_distinctive_case: bool,
    is_all_caps: bool,
}

impl EntityCandidate {
    fn new(raw_display: String, source: CandidateSource) -> Option<Self> {
        let words: Vec<String> = raw_display
            .split_whitespace()
            .map(|token| split_word_affixes(token).1)
            .filter(|core| !core.is_empty())
            .map(str::to_owned)
            .collect();
        if words.is_empty() || words.len() > 4 {
            return None;
        }
        let display = words.join(" ");
        let norm_words: Vec<String> = words.iter().map(|word| normalized_letters(word)).collect();
        if norm_words.iter().any(String::is_empty) {
            return None;
        }
        let phonetic_words: Vec<String> = norm_words.iter().map(|word| phonetic_code(word)).collect();
        let joined_norm = norm_words.concat();
        let joined_phonetic = phonetic_code(&joined_norm);
        let has_uppercase = display.chars().any(char::is_uppercase);
        let is_distinctive_case = words.len() == 1 && has_internal_uppercase(&display);
        let alpha_count = display.chars().filter(|ch| ch.is_alphabetic()).count();
        let is_all_caps = alpha_count > 0
            && display
                .chars()
                .filter(|ch| ch.is_alphabetic())
                .all(char::is_uppercase);
        Some(Self {
            display,
            words,
            norm_words,
            phonetic_words,
            joined_norm,
            joined_phonetic,
            source,
            has_uppercase,
            is_distinctive_case,
            is_all_caps,
        })
    }

    fn is_likely_person_name(&self) -> bool {
        self.words.len() == 2
            && self
                .words
                .iter()
                .all(|word| word.chars().next().is_some_and(char::is_uppercase))
            && self
                .words
                .iter()
                .all(|word| word.chars().any(char::is_lowercase))
            && self.norm_words[0].len() >= 2
            && self.norm_words[1].len() >= 4
    }
}

#[derive(Clone, Debug)]
struct PhraseCandidate {
    words: Vec<String>,
    norm_words: Vec<String>,
}

impl PhraseCandidate {
    fn new(phrase: &str) -> Option<Self> {
        let words: Vec<String> = phrase.split_whitespace().map(str::to_owned).collect();
        if words.len() < 4 {
            return None;
        }
        let norm_words: Vec<String> = words.iter().map(|word| normalized_letters(word)).collect();
        if norm_words.iter().any(String::is_empty) {
            return None;
        }
        Some(Self { words, norm_words })
    }
}

#[derive(Clone, Debug)]
struct SurnameCandidate {
    surname: String,
    norm: String,
    phonetic: String,
    source: CandidateSource,
}

#[derive(Clone, Debug)]
struct GivenNameCandidate {
    display: String,
    norm: String,
    phonetic: String,
    surname_norm: String,
}

#[derive(Default)]
struct CandidatePool {
    entities: Vec<EntityCandidate>,
    phrases: Vec<PhraseCandidate>,
    surnames: Vec<SurnameCandidate>,
    given_names: Vec<GivenNameCandidate>,
}

impl CandidatePool {
    fn is_empty(&self) -> bool {
        self.entities.is_empty()
            && self.phrases.is_empty()
            && self.surnames.is_empty()
            && self.given_names.is_empty()
    }

    fn build(transcript: &Transcript, hints: &TranscriptionHints) -> Self {
        let mut pool = Self::default();
        let mut seen_entities = HashSet::new();

        for term in &hints.terms {
            pool.insert_entity(term.clone(), CandidateSource::Metadata, &mut seen_entities);
        }
        for phrase in &hints.phrases {
            if let Some(candidate) = PhraseCandidate::new(phrase) {
                pool.phrases.push(candidate);
            }
        }
        // High-confidence proper nouns repeated in the same transcript repair mumbled occurrences.
        for term in extract_self_consistent_entities(transcript) {
            pool.insert_entity(term, CandidateSource::SelfConsistency, &mut seen_entities);
        }

        pool.entities.sort_by(|a, b| {
            b.words
                .len()
                .cmp(&a.words.len())
                .then_with(|| b.source.is_metadata().cmp(&a.source.is_metadata()))
                .then_with(|| b.joined_norm.len().cmp(&a.joined_norm.len()))
                .then_with(|| a.display.cmp(&b.display))
        });

        let mut seen_surnames = HashSet::new();
        let mut raw_given_names = Vec::new();
        let mut given_phonetic_counts: HashMap<String, usize> = HashMap::new();
        for entity in &pool.entities {
            if entity.is_likely_person_name() {
                let norm = entity.norm_words[1].clone();
                if !is_common_english_word(&norm) && seen_surnames.insert(norm.clone()) {
                    pool.surnames.push(SurnameCandidate {
                        surname: entity.words[1].clone(),
                        phonetic: entity.phonetic_words[1].clone(),
                        norm,
                        source: entity.source,
                    });
                }
                if entity.source.is_metadata() {
                    let given_norm = entity.norm_words[0].clone();
                    let given_phonetic = entity.phonetic_words[0].clone();
                    if given_norm.len() >= 4
                        && given_phonetic.len() >= 3
                        && !is_common_english_word(&given_norm)
                    {
                        *given_phonetic_counts
                            .entry(given_phonetic.clone())
                            .or_default() += 1;
                        raw_given_names.push(GivenNameCandidate {
                            display: entity.words[0].clone(),
                            norm: given_norm,
                            phonetic: given_phonetic,
                            surname_norm: entity.norm_words[1].clone(),
                        });
                    }
                }
            }
        }
        pool.given_names = raw_given_names
            .into_iter()
            .filter(|cand| given_phonetic_counts.get(&cand.phonetic) == Some(&1))
            .collect();

        pool
    }

    fn insert_entity(
        &mut self,
        term: String,
        source: CandidateSource,
        seen: &mut HashSet<String>,
    ) {
        if let Some(candidate) = EntityCandidate::new(term, source) {
            if !source.is_metadata()
                && self
                    .entities
                    .iter()
                    .any(|existing| collides_with_metadata_entity(&candidate, existing))
            {
                return;
            }
            let key = candidate.display.to_ascii_lowercase();
            if seen.insert(key) {
                self.entities.push(candidate);
            }
        }
    }
}

fn collides_with_metadata_entity(cand: &EntityCandidate, meta: &EntityCandidate) -> bool {
    if !meta.source.is_metadata() || cand.words.len() != 1 || meta.words.len() != 1 {
        return false;
    }
    if cand.joined_norm == meta.joined_norm {
        return true;
    }
    if cand.joined_phonetic.len() < 3 || meta.joined_phonetic.len() < 3 {
        return false;
    }
    let dist = levenshtein(&cand.joined_phonetic, &meta.joined_phonetic);
    let sim = normalized_similarity(&cand.joined_norm, &meta.joined_norm);
    (dist == 0 && sim >= 0.55) || (dist == 1 && meta.joined_phonetic.len() >= 4 && sim >= 0.68)
}

fn extract_self_consistent_entities(transcript: &Transcript) -> Vec<String> {
    let mut single_counts: HashMap<String, (String, usize)> = HashMap::new();
    let mut pair_counts: HashMap<String, (String, usize)> = HashMap::new();

    for segment in &transcript.segments {
        for (idx, word) in segment.words.iter().enumerate() {
            if word.confidence.unwrap_or(1.0) < 0.85 {
                continue;
            }
            let (_, core, _) = split_word_affixes(&word.text);
            let core = strip_possessive(core);
            let norm = normalized_letters(core);
            if norm.len() >= 3
                && is_self_consistent_word_shape(core, idx == 0)
                && !is_common_english_word(&norm)
            {
                if let Some((_, count)) = single_counts.get_mut(&norm) {
                    *count += 1;
                } else {
                    single_counts.insert(norm.clone(), (core.to_owned(), 1));
                }
            }
            if let Some(next) = segment.words.get(idx + 1)
                && !ends_sentence(&word.text)
            {
                record_self_consistent_pair(core, &norm, next, &mut pair_counts);
            }
        }
    }

    let mut items: Vec<(String, usize)> = pair_counts
        .into_values()
        .chain(single_counts.into_values())
        .filter(|(_, count)| *count >= 2)
        .collect();
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    items.into_iter().map(|(display, _)| display).collect()
}

fn record_self_consistent_pair(
    core: &str,
    norm: &str,
    next: &Word,
    pair_counts: &mut HashMap<String, (String, usize)>,
) {
    if next.confidence.unwrap_or(1.0) < 0.85 {
        return;
    }
    let (_, next_core, _) = split_word_affixes(&next.text);
    let next_core = strip_possessive(next_core);
    let next_norm = normalized_letters(next_core);
    if core.chars().next().is_some_and(char::is_uppercase)
        && next_core.chars().next().is_some_and(char::is_uppercase)
        && norm.len() >= 2
        && next_norm.len() >= 3
        && (!is_common_english_word(norm) || !is_common_english_word(&next_norm))
    {
        let key = format!("{norm} {next_norm}");
        pair_counts
            .entry(key)
            .and_modify(|(_, count)| *count += 1)
            .or_insert_with(|| (format!("{core} {next_core}"), 1));
    }
}

fn is_self_consistent_word_shape(core: &str, at_segment_start: bool) -> bool {
    if !core.chars().any(char::is_uppercase) {
        return false;
    }
    let letter_count = core.chars().filter(|ch| ch.is_alphabetic()).count();
    let is_acronym = letter_count >= 3
        && core
            .chars()
            .filter(|ch| ch.is_alphabetic())
            .all(char::is_uppercase);
    if is_acronym || has_internal_uppercase(core) {
        return true;
    }
    !at_segment_start && core.chars().next().is_some_and(char::is_uppercase)
}

fn refine_phrase_anchors(segment: &mut Segment, pool: &CandidatePool, report: &mut RefineReport) {
    if pool.phrases.is_empty() || segment.words.len() < 4 {
        return;
    }
    let mut idx = 0;
    while idx < segment.words.len() {
        let matched = pool.phrases.iter().find_map(|phrase| {
            let len = phrase.words.len();
            let window = segment.words.get(idx..idx + len)?;
            let matched_prefix = window
                .iter()
                .zip(&phrase.norm_words)
                .take_while(|(word, target)| normalized_letters(&word.text) == **target)
                .count();
            let tail_len = len - matched_prefix;
            if matched_prefix < 3 || !(1..=3).contains(&tail_len) {
                return None;
            }
            let tail_conf = average_confidence(&window[matched_prefix..])?;
            (tail_conf < 0.50).then_some((
                idx + matched_prefix,
                idx + len,
                &phrase.words[matched_prefix..],
            ))
        });
        if let Some((start, end, replacement_words)) = matched {
            if let Some(change) = apply_span_replacement(
                segment,
                SpanReplacement {
                    start,
                    end,
                    words: replacement_words,
                    possessive: Possessive::PreserveExisting,
                },
                "phrase_anchor",
            ) {
                report.changes.push(change);
            }
            idx = start + replacement_words.len();
        } else {
            idx += 1;
        }
    }
}

fn refine_multi_word_entities(
    segment: &mut Segment,
    pool: &CandidatePool,
    report: &mut RefineReport,
) {
    let mut idx = 0;
    while idx < segment.words.len() {
        let best = pool.entities.iter().find_map(|entity| {
            let len = entity.words.len();
            if len < 2 || idx + len > segment.words.len() {
                return None;
            }
            let span = &segment.words[idx..idx + len];
            if span[..len - 1].iter().any(|word| ends_sentence(&word.text)) {
                return None;
            }
            let possessive =
                matches_multi_word_entity(span, entity, segment.words.get(idx + len))?;
            Some((len, entity, possessive))
        });
        if let Some((len, entity, possessive)) = best {
            if let Some(change) = apply_span_replacement(
                segment,
                SpanReplacement {
                    start: idx,
                    end: idx + len,
                    words: &entity.words,
                    possessive,
                },
                "multi_word_entity",
            ) {
                report.changes.push(change);
            }
            idx += entity.words.len();
        } else {
            idx += 1;
        }
    }
}

fn matches_multi_word_entity(
    span: &[Word],
    entity: &EntityCandidate,
    next_word: Option<&Word>,
) -> Option<Possessive> {
    let mut exact_matches = 0usize;
    let mut any_diff = false;
    let mut possessive = Possessive::PreserveExisting;

    for (i, (word, target_norm)) in span.iter().zip(&entity.norm_words).enumerate() {
        let is_last = i + 1 == span.len();
        let (_, core, _) = split_word_affixes(&word.text);
        if !is_last && has_possessive_suffix(core) {
            return None;
        }
        let had_apostrophe_s = has_possessive_suffix(core);
        let base_core = if is_last {
            strip_possessive(core)
        } else {
            core
        };
        let norm = normalized_letters(base_core);
        if norm.is_empty() {
            return None;
        }

        let (effective_norm, dropped_s) = if is_last
            && !had_apostrophe_s
            && !target_norm.ends_with('s')
            && norm.len() > target_norm.len().saturating_sub(1)
            && norm.ends_with('s')
            && norm != *target_norm
        {
            (&norm[..norm.len() - 1], true)
        } else {
            (norm.as_str(), false)
        };

        if effective_norm == *target_norm {
            exact_matches += 1;
            if base_core != entity.words[i] {
                any_diff = true;
            }
        } else if is_phonetic_word_match(effective_norm, target_norm, &entity.phonetic_words[i]) {
            any_diff = true;
        } else {
            return None;
        }

        if dropped_s && should_restore_possessive(entity, next_word) {
            possessive = Possessive::RestoreApostropheS;
            any_diff = true;
        }
    }

    if !any_diff {
        return None;
    }

    let min_conf = min_confidence(span).unwrap_or(1.0);
    let all_capitalized = span.iter().all(|word| {
        let (_, core, _) = split_word_affixes(&word.text);
        core.chars().next().is_some_and(char::is_uppercase)
    });
    if exact_matches >= 1 && (min_conf < 0.90 || all_capitalized || entity.source.is_metadata()) {
        return Some(possessive);
    }
    if all_capitalized && (min_conf < 0.85 || entity.source.is_metadata()) {
        return Some(possessive);
    }
    None
}

fn is_phonetic_word_match(effective_norm: &str, target_norm: &str, target_code: &str) -> bool {
    let code = phonetic_code(effective_norm);
    if code.is_empty() {
        return false;
    }
    if code == target_code {
        return true;
    }
    target_code.len() >= 3
        && levenshtein(&code, target_code) <= 1
        && normalized_similarity(effective_norm, target_norm) >= 0.65
}

fn should_restore_possessive(entity: &EntityCandidate, next_word: Option<&Word>) -> bool {
    if !entity.is_likely_person_name() {
        return false;
    }
    let Some(next) = next_word else {
        return false;
    };
    let (_, core, _) = split_word_affixes(&next.text);
    core.chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit() || ch.is_lowercase())
}

fn refine_single_and_split_entities(
    segment: &mut Segment,
    pool: &CandidatePool,
    report: &mut RefineReport,
) {
    let mut idx = 0;
    while idx < segment.words.len() {
        let matched = [2usize, 1usize].into_iter().find_map(|span_len| {
            let span = segment.words.get(idx..idx + span_len)?;
            if span_len == 2 && ends_sentence(&span[0].text) {
                return None;
            }
            let single_norm = (span_len == 1).then(|| {
                let (_, core, _) = split_word_affixes(&span[0].text);
                normalized_letters(strip_possessive(core))
            });
            for entity in &pool.entities {
                if entity.words.len() != 1 {
                    continue;
                }
                if single_norm.as_deref() == Some(entity.joined_norm.as_str()) {
                    return None;
                }
                let eligible_len = entity.joined_norm.len() >= 5
                    || (span_len == 1
                        && entity.source.is_metadata()
                        && entity.is_distinctive_case
                        && entity.joined_norm.len() == 4);
                if eligible_len && matches_single_or_split_entity(span, entity) {
                    return Some((span_len, entity));
                }
            }
            None
        });

        if let Some((span_len, entity)) = matched {
            let reason = if span_len > 1 {
                "split_word_entity"
            } else {
                "phonetic_entity"
            };
            if let Some(change) = apply_span_replacement(
                segment,
                SpanReplacement {
                    start: idx,
                    end: idx + span_len,
                    words: &entity.words,
                    possessive: Possessive::PreserveExisting,
                },
                reason,
            ) {
                report.changes.push(change);
            }
        }
        idx += 1;
    }
}

fn matches_single_or_split_entity(span: &[Word], entity: &EntityCandidate) -> bool {
    let mut joined = String::new();
    let mut all_common = true;
    let mut any_capitalized = false;
    let mut word_norms: Vec<String> = Vec::with_capacity(span.len());
    for word in span {
        let (_, core, _) = split_word_affixes(&word.text);
        let base = strip_possessive(core);
        let norm = normalized_letters(base);
        if norm.is_empty() {
            return false;
        }
        if !is_common_english_word(&norm) {
            all_common = false;
        }
        if base.chars().next().is_some_and(char::is_uppercase) {
            any_capitalized = true;
        }
        joined.push_str(&norm);
        word_norms.push(norm);
    }

    // Never swallow an adjacent word when one of the words already matches the entity itself
    // (e.g. "the Stanford" -> "Stanford", "an American" -> "American").
    if span.len() > 1 && word_norms.iter().any(|norm| norm == &entity.joined_norm) {
        return false;
    }
    // Never merge a leading lowercase common function word ("the", "an", "you") into a following entity.
    if span.len() > 1
        && is_common_english_word(&word_norms[0])
        && !span[0]
            .text
            .chars()
            .find(|ch| ch.is_alphanumeric())
            .is_some_and(char::is_uppercase)
    {
        return false;
    }

    if span.len() > 1 && joined == entity.joined_norm {
        return any_capitalized || !all_common;
    }
    if joined == entity.joined_norm
        || joined.len() < 4
        || joined.len().abs_diff(entity.joined_norm.len()) > 3
    {
        return false;
    }
    let min_conf = min_confidence(span).unwrap_or(1.0);
    if (all_common && min_conf >= 0.70) || (!any_capitalized && min_conf >= 0.75) {
        return false;
    }

    let span_code = phonetic_code(&joined);
    if span_code.len() < 3 || entity.joined_phonetic.len() < 3 {
        return false;
    }
    let phonetic_dist = levenshtein(&span_code, &entity.joined_phonetic);
    let char_sim = normalized_similarity(&joined, &entity.joined_norm);

    if phonetic_dist == 0 {
        if entity.joined_norm.len() < 5 {
            return any_capitalized && !all_common && char_sim >= 0.75;
        }
        return char_sim >= 0.55 && (min_conf < 0.85 || !all_common);
    }
    if entity.joined_norm.len() < 5 {
        return false;
    }
    phonetic_dist == 1
        && entity.joined_phonetic.len() >= 4
        && char_sim >= 0.68
        && (min_conf < 0.75 || (!all_common && any_capitalized))
}

fn refine_honorific_surnames(
    segment: &mut Segment,
    pool: &CandidatePool,
    report: &mut RefineReport,
) {
    if pool.surnames.is_empty() || segment.words.len() < 2 {
        return;
    }
    for idx in 0..segment.words.len() - 1 {
        let (_, honorific_core, _) = split_word_affixes(&segment.words[idx].text);
        if !is_honorific(honorific_core) {
            continue;
        }
        let (_, core, _) = split_word_affixes(&segment.words[idx + 1].text);
        let base = strip_possessive(core);
        if !base.chars().next().is_some_and(char::is_uppercase) {
            continue;
        }
        let norm = normalized_letters(base);
        if norm.len() < 3 {
            continue;
        }
        let code = phonetic_code(&norm);
        let pair_min_conf = min_confidence(&segment.words[idx..=idx + 1]).unwrap_or(1.0);

        // Require exact phonetic match so unrelated surnames like "Mr. Long" are never altered.
        let Some(candidate) = pool.surnames.iter().find(|candidate| {
            candidate.norm != norm
                && candidate.phonetic == code
                && (candidate.source.is_metadata() || pair_min_conf < 0.80)
        }) else {
            continue;
        };
        if let Some(change) = apply_span_replacement(
            segment,
            SpanReplacement {
                start: idx + 1,
                end: idx + 2,
                words: std::slice::from_ref(&candidate.surname),
                possessive: Possessive::PreserveExisting,
            },
            "honorific_surname",
        ) {
            report.changes.push(change);
        }
    }
}

const MIN_GIVEN_NAME_SIMILARITY: f32 = 0.42;

fn refine_person_given_names(
    segment: &mut Segment,
    pool: &CandidatePool,
    report: &mut RefineReport,
) {
    if pool.given_names.is_empty() {
        return;
    }
    for idx in 0..segment.words.len() {
        if idx > 0 {
            let (_, prev_core, _) = split_word_affixes(&segment.words[idx - 1].text);
            if is_honorific(prev_core) {
                continue;
            }
        }
        let (_, core, trailing) = split_word_affixes(&segment.words[idx].text);
        let base = strip_possessive(core);
        if !base.chars().next().is_some_and(char::is_uppercase)
            || !base.chars().any(char::is_lowercase)
        {
            continue;
        }
        let norm = normalized_letters(base);
        if norm.len() < 4 || is_common_english_word(&norm) {
            continue;
        }
        let code = phonetic_code(&norm);
        let Some(candidate) = pool.given_names.iter().find(|cand| {
            cand.norm != norm
                && cand.phonetic == code
                && normalized_similarity(&norm, &cand.norm) >= MIN_GIVEN_NAME_SIMILARITY
        }) else {
            continue;
        };
        let followed_by_other_surname = !has_clause_break(trailing)
            && segment.words.get(idx + 1).is_some_and(|next| {
                let (_, next_core, _) = split_word_affixes(&next.text);
                let next_base = strip_possessive(next_core);
                next_base.chars().next().is_some_and(char::is_uppercase)
                    && !matches!(
                        next_base.to_ascii_lowercase().as_str(),
                        "i" | "i'm" | "i'll" | "i've" | "i'd"
                    )
                    && normalized_letters(next_base) != candidate.surname_norm
            });
        if followed_by_other_surname {
            continue;
        }
        if let Some(change) = apply_span_replacement(
            segment,
            SpanReplacement {
                start: idx,
                end: idx + 1,
                words: std::slice::from_ref(&candidate.display),
                possessive: Possessive::PreserveExisting,
            },
            "metadata_given_name",
        ) {
            report.changes.push(change);
        }
    }
}

fn has_clause_break(trailing: &str) -> bool {
    trailing
        .chars()
        .any(|ch| matches!(ch, '.' | '!' | '?' | ',' | ';' | ':'))
}

fn refine_exact_casing(
    segment: &mut Segment,
    pool: &CandidatePool,
    ngram: Option<&NgramScorer>,
    report: &mut RefineReport,
) {
    for entity in &pool.entities {
        if !entity.source.is_metadata() || !entity.has_uppercase {
            continue;
        }
        let is_all_caps_dict_word = entity.words.len() == 1
            && entity.is_all_caps
            && (is_common_english_word(&entity.joined_norm)
                || (entity.joined_norm.len() >= 4
                    && ngram.is_some_and(|scorer| scorer.contains_word(&entity.joined_norm))));
        let len = entity.words.len();
        if len > segment.words.len() {
            continue;
        }
        for idx in 0..=segment.words.len() - len {
            let span = &segment.words[idx..idx + len];
            if is_all_caps_dict_word
                && !span[0].text.chars().any(char::is_uppercase)
            {
                continue;
            }
            let all_exact = span
                .iter()
                .enumerate()
                .zip(&entity.norm_words)
                .all(|((offset, word), target)| {
                    let (_, core, _) = split_word_affixes(&word.text);
                    let candidate = if offset + 1 == len {
                        strip_possessive(core)
                    } else {
                        core
                    };
                    normalized_letters(candidate) == *target
                });
            let needs_casing = all_exact
                && span.iter().enumerate().zip(&entity.words).any(|((offset, word), target)| {
                    let (_, core, _) = split_word_affixes(&word.text);
                    let candidate = if offset + 1 == len {
                        strip_possessive(core)
                    } else {
                        core
                    };
                    candidate != target
                });
            if !needs_casing {
                continue;
            }
            if let Some(change) = apply_span_replacement(
                segment,
                SpanReplacement {
                    start: idx,
                    end: idx + len,
                    words: &entity.words,
                    possessive: Possessive::PreserveExisting,
                },
                "canonical_casing",
            ) {
                report.changes.push(change);
            }
        }
    }
}

const MIN_REPEATED_PHRASE_COUNT: usize = 2;
const MIN_PHRASE_ANCHOR_CONFIDENCE: f32 = 0.50;
const MIN_PHRASE_TARGET_CONFIDENCE: f32 = 0.85;
const MIN_REPAIR_ANCHOR_CONFIDENCE: f32 = 0.70;
const MAX_REPAIR_TARGET_CONFIDENCE: f32 = 0.72;

struct RepeatedPhraseTarget {
    display: String,
    phonetic: String,
}

#[derive(Default)]
struct AnchorPhrases {
    targets: Vec<RepeatedPhraseTarget>,
    high_conf_norms: HashSet<String>,
}

struct RepeatedPhraseIndex {
    by_anchor: HashMap<String, AnchorPhrases>,
}

fn refine_repeated_phrases(
    transcript: &mut Transcript,
    ngram: Option<&NgramScorer>,
    report: &mut RefineReport,
) {
    let index = collect_repeated_content_phrases(transcript);
    if index.by_anchor.is_empty() {
        return;
    }

    for segment in &mut transcript.segments {
        let mut idx = 0;
        while idx < segment.words.len() {
            if idx + 1 < segment.words.len()
                && let Some(change) = repair_repeated_phrase_at(segment, idx, &index)
            {
                report.changes.push(change);
                idx += 1;
                continue;
            }
            if let Some(change) = repair_fused_repeated_phrase_at(segment, idx, &index, ngram) {
                report.changes.push(change);
                idx += 2;
                continue;
            }
            idx += 1;
        }
    }
}

fn repair_fused_repeated_phrase_at(
    segment: &mut Segment,
    idx: usize,
    index: &RepeatedPhraseIndex,
    ngram: Option<&NgramScorer>,
) -> Option<RefineChange> {
    let conf = segment.words[idx].confidence?;
    if conf >= MAX_REPAIR_TARGET_CONFIDENCE {
        return None;
    }
    let (_, core, _) = split_word_affixes(&segment.words[idx].text);
    if core.is_empty() || core.chars().next().is_some_and(char::is_uppercase) {
        return None;
    }
    let norm = normalized_letters(core);
    if norm.len() < 7
        || is_common_english_word(&norm)
        || ngram.is_some_and(|scorer| scorer.contains_word(&norm))
    {
        return None;
    }

    let mut matched: Option<(&str, &RepeatedPhraseTarget)> = None;
    for (anchor, group) in &index.by_anchor {
        if norm.len() < anchor.len() + 3 {
            continue;
        }
        let Some(tail) = norm.strip_prefix(anchor.as_str()) else {
            continue;
        };
        if group.high_conf_norms.contains(tail) {
            continue;
        }
        let Some(winner) = unique_compressed_phonetic_match(tail, &group.targets) else {
            continue;
        };
        if matched.is_some() {
            return None;
        }
        matched = Some((anchor.as_str(), winner));
    }

    let (anchor, winner) = matched?;
    let replacement_words = [anchor.to_owned(), winner.display.clone()];
    apply_span_replacement(
        segment,
        SpanReplacement {
            start: idx,
            end: idx + 1,
            words: &replacement_words,
            possessive: Possessive::PreserveExisting,
        },
        "repeated_phrase_split",
    )
}

fn repair_repeated_phrase_at(
    segment: &mut Segment,
    idx: usize,
    index: &RepeatedPhraseIndex,
) -> Option<RefineChange> {
    if ends_sentence(&segment.words[idx].text)
        || segment.words[idx + 1].text.starts_with(['-', '—', '–'])
        || segment.words[idx].confidence.unwrap_or(1.0) < MIN_REPAIR_ANCHOR_CONFIDENCE
    {
        return None;
    }
    let target_conf = segment.words[idx + 1].confidence?;
    if target_conf >= MAX_REPAIR_TARGET_CONFIDENCE {
        return None;
    }

    let anchor_norm = content_phrase_norm(&segment.words[idx].text);
    let group = index.by_anchor.get(&anchor_norm)?;
    let (_, cand_core, _) = split_word_affixes(&segment.words[idx + 1].text);
    if cand_core.chars().next().is_some_and(char::is_uppercase) {
        return None;
    }
    let cand_norm = normalized_letters(cand_core);
    if cand_norm.len() < 3 || group.high_conf_norms.contains(&cand_norm) {
        return None;
    }

    let winner = unique_compressed_phonetic_match(&cand_norm, &group.targets)?;
    apply_span_replacement(
        segment,
        SpanReplacement {
            start: idx + 1,
            end: idx + 2,
            words: std::slice::from_ref(&winner.display),
            possessive: Possessive::PreserveExisting,
        },
        "repeated_phrase",
    )
}

fn apply_span_replacement(
    segment: &mut Segment,
    replacement: SpanReplacement<'_>,
    reason: &'static str,
) -> Option<RefineChange> {
    let original = join_words(&segment.words[replacement.start..replacement.end]);
    replace_span(segment, replacement);
    let updated = join_words(
        &segment.words[replacement.start..replacement.start + replacement.words.len()],
    );
    (original != updated).then_some(RefineChange {
        original,
        replacement: updated,
        reason,
    })
}

fn collect_repeated_content_phrases(transcript: &Transcript) -> RepeatedPhraseIndex {
    let mut counts_by_anchor: HashMap<String, HashMap<String, (String, usize)>> = HashMap::new();

    for segment in &transcript.segments {
        for idx in 0..segment.words.len().saturating_sub(1) {
            let anchor_word = &segment.words[idx];
            let target_word = &segment.words[idx + 1];
            if ends_sentence(&anchor_word.text) || target_word.text.starts_with(['-', '—', '–']) {
                continue;
            }
            if anchor_word.confidence.unwrap_or(1.0) < MIN_PHRASE_ANCHOR_CONFIDENCE
                || target_word.confidence.unwrap_or(1.0) < MIN_PHRASE_TARGET_CONFIDENCE
            {
                continue;
            }
            let anchor_norm = content_phrase_norm(&anchor_word.text);
            let (_, target_core, _) = split_word_affixes(&target_word.text);
            let target_norm = normalized_letters(target_core);
            if !is_phrase_content_word(&anchor_norm) || !is_phrase_content_word(&target_norm) {
                continue;
            }
            counts_by_anchor
                .entry(anchor_norm)
                .or_default()
                .entry(target_norm)
                .and_modify(|(_, count)| *count += 1)
                .or_insert_with(|| (target_core.to_ascii_lowercase(), 1));
        }
    }

    let mut by_anchor: HashMap<String, AnchorPhrases> = HashMap::new();
    for (anchor, target_counts) in counts_by_anchor {
        let mut group = AnchorPhrases::default();
        for (target_norm, (display, count)) in target_counts {
            if count >= MIN_REPEATED_PHRASE_COUNT {
                let phonetic = phonetic_code(&target_norm);
                if phonetic.len() >= 3 {
                    group.targets.push(RepeatedPhraseTarget {
                        display,
                        phonetic,
                    });
                }
            }
            group.high_conf_norms.insert(target_norm);
        }
        if !group.targets.is_empty() {
            by_anchor.insert(anchor, group);
        }
    }
    RepeatedPhraseIndex { by_anchor }
}

fn content_phrase_norm(text: &str) -> String {
    let (_, core, _) = split_word_affixes(text);
    normalized_letters(core)
}

fn is_phrase_content_word(norm: &str) -> bool {
    norm.len() >= 4
        && norm.bytes().all(|byte| byte.is_ascii_lowercase())
        && !is_common_english_word(norm)
        && !matches!(
            norm,
            "very"
                | "high"
                | "great"
                | "good"
                | "well"
                | "really"
                | "actually"
                | "still"
                | "never"
                | "every"
                | "other"
                | "others"
                | "people"
                | "going"
                | "want"
                | "know"
                | "think"
                | "mean"
                | "said"
                | "make"
                | "take"
                | "come"
                | "give"
                | "look"
                | "time"
                | "year"
                | "years"
                | "show"
                | "part"
                | "something"
                | "anything"
                | "nothing"
                | "everything"
                | "someone"
                | "everyone"
                | "remember"
        )
}

fn unique_compressed_phonetic_match<'a>(
    cand_norm: &str,
    targets: &'a [RepeatedPhraseTarget],
) -> Option<&'a RepeatedPhraseTarget> {
    let cand_phonetic = phonetic_code(cand_norm);
    if cand_phonetic.len() < 2 {
        return None;
    }
    let mut matched: Option<&RepeatedPhraseTarget> = None;
    for target in targets {
        if !matches_compressed_phonetic(&cand_phonetic, &target.phonetic) {
            continue;
        }
        if matched.is_some() {
            return None;
        }
        matched = Some(target);
    }
    matched
}

fn matches_compressed_phonetic(cand: &str, target: &str) -> bool {
    let cand_bytes = cand.as_bytes();
    let target_bytes = target.as_bytes();
    if cand_bytes.is_empty()
        || target_bytes.len() < 3
        || cand_bytes[0] != target_bytes[0]
        || cand_bytes.last() != target_bytes.last()
    {
        return false;
    }
    let dist = levenshtein(cand, target);
    let max_dist = if target_bytes.len() >= 5 { 2 } else { 1 };
    if dist > max_dist {
        return false;
    }
    if dist == 2 {
        return cand_bytes.len() >= 3 && common_subsequence_len(cand_bytes, target_bytes) * 5 >= cand_bytes.len() * 3;
    }
    true
}

fn common_subsequence_len(a: &[u8], b: &[u8]) -> usize {
    let mut prev = vec![0usize; b.len() + 1];
    let mut curr = vec![0usize; b.len() + 1];
    for &ca in a {
        for (j, &cb) in b.iter().enumerate() {
            curr[j + 1] = if ca == cb {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

fn replace_span(segment: &mut Segment, replacement: SpanReplacement<'_>) {
    let SpanReplacement {
        start,
        end,
        words: replacement_words,
        possessive,
    } = replacement;
    debug_assert!(start < end && end <= segment.words.len() && !replacement_words.is_empty());
    let first = &segment.words[start];
    let last = &segment.words[end - 1];
    let (leading_punct, _, _) = split_word_affixes(&first.text);
    let (_, last_core, trailing_punct) = split_word_affixes(&last.text);
    let add_possessive = has_possessive_suffix(last_core)
        || possessive == Possessive::RestoreApostropheS;

    let first_space = first.space_before;
    let span_start = first.start;
    let span_end = last.end;
    let count = replacement_words.len();

    let built: Vec<Word> = replacement_words
        .iter()
        .enumerate()
        .map(|(offset, word_text)| {
            let mut text = String::new();
            if offset == 0 {
                text.push_str(leading_punct);
            }
            text.push_str(word_text);
            if offset + 1 == count {
                if add_possessive && !has_possessive_suffix(word_text) {
                    text.push_str("'s");
                }
                text.push_str(trailing_punct);
            }
            let (word_start, word_end, space_before) = if count == end - start {
                let existing = &segment.words[start + offset];
                (existing.start, existing.end, existing.space_before)
            } else if count == 1 {
                (span_start, span_end, first_space)
            } else {
                let total_ms = span_end.saturating_sub(span_start).as_millis() as u64;
                let from =
                    span_start + Duration::from_millis(total_ms * offset as u64 / count as u64);
                let to = span_start
                    + Duration::from_millis(total_ms * (offset as u64 + 1) / count as u64);
                (from, to.max(from), if offset == 0 { first_space } else { true })
            };
            Word {
                text,
                space_before,
                start: word_start,
                end: word_end,
                confidence: None,
                alternative: None,
            }
        })
        .collect();

    clear_overlapping_alternatives(&mut segment.words, start, end);
    segment.words.splice(start..end, built);
}

fn clear_overlapping_alternatives(words: &mut [Word], start: usize, end: usize) {
    let mut ranges = Vec::new();
    for (col, word) in words.iter().enumerate().take(end).skip(start) {
        if let Some(alt) = &word.alternative {
            let span_start = col.saturating_sub(alt.span_offset);
            let span_end = (span_start + alt.span_len.max(1)).min(words.len());
            ranges.push(span_start..span_end);
        }
    }
    for range in ranges {
        for word in &mut words[range] {
            word.alternative = None;
        }
    }
}

/// English ASR-oriented Metaphone-like phonetic encoder.
///
/// Maps phonetically confusable spellings to comparable consonant skeletons:
/// - `Huang` / `Wong` -> `WNK`
/// - `Darrell` / `Daryl` -> `TRL`
/// - `Nvidia` (`ANFT`) vs `Ed Vidia` (`ATFT`) -> edit distance 1
pub(super) fn phonetic_code(word: &str) -> String {
    let mut s = normalized_letters(word);
    if s.is_empty() {
        return String::new();
    }
    // Spoken letter-N prefix before consonant ("Nvidia" = "en-vidia", "NFL" = "en-ef-el").
    if s.starts_with('n') && s.as_bytes().get(1).is_some_and(|b| !is_vowel(*b)) {
        s.insert(0, 'e');
    }

    let bytes = s.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = if is_vowel(bytes[0]) {
        out.push('A');
        1
    } else if bytes.len() >= 2
        && matches!(&bytes[0..2], b"kn" | b"gn" | b"pn" | b"wr" | b"ps")
    {
        1
    } else {
        0
    };

    while i < bytes.len() {
        if is_vowel(bytes[i]) {
            i += 1;
        } else {
            i += encode_consonant(bytes, i, &mut out);
        }
    }
    out
}

fn push_phonetic(out: &mut String, ch: char) {
    if !out.ends_with(ch) {
        out.push(ch);
    }
}

fn encode_consonant(bytes: &[u8], i: usize, out: &mut String) -> usize {
    let cur = bytes[i];
    let next = bytes.get(i + 1).copied();
    let next2 = bytes.get(i + 2).copied();
    match cur {
        b'h' if next == Some(b'u') && next2.is_some_and(is_vowel) => {
            push_phonetic(out, 'W');
            2
        }
        b'h' => {
            if i == 0 && next.is_some_and(is_vowel) {
                push_phonetic(out, 'H');
            }
            1
        }
        b'w' if next == Some(b'h') => {
            push_phonetic(out, if next2 == Some(b'o') { 'H' } else { 'W' });
            2
        }
        b'w' => {
            if next.is_some_and(is_vowel) {
                push_phonetic(out, 'W');
            }
            1
        }
        b'p' if next == Some(b'h') => {
            push_phonetic(out, 'F');
            2
        }
        b'p' => {
            push_phonetic(out, 'P');
            1
        }
        b'b' => {
            if !(i + 1 == bytes.len() && i > 0 && bytes[i - 1] == b'm') {
                push_phonetic(out, 'P');
            }
            1
        }
        b'f' | b'v' => {
            push_phonetic(out, 'F');
            1
        }
        b'c' if next == Some(b'k') => {
            push_phonetic(out, 'K');
            2
        }
        b'c' if next == Some(b'h') => {
            push_phonetic(out, 'X');
            2
        }
        b'c' => {
            push_phonetic(out, if matches!(next, Some(b'e' | b'i' | b'y')) { 'S' } else { 'K' });
            1
        }
        b'd' if next == Some(b'g') && matches!(next2, Some(b'e' | b'i' | b'y')) => {
            push_phonetic(out, 'J');
            2
        }
        b'd' => {
            push_phonetic(out, 'T');
            1
        }
        b't' if next == Some(b'h') => {
            push_phonetic(out, '0');
            2
        }
        b't' if next == Some(b'i') && matches!(next2, Some(b'o' | b'a')) => {
            push_phonetic(out, 'X');
            2
        }
        b't' => {
            push_phonetic(out, 'T');
            1
        }
        b'g' if next == Some(b'h') => {
            if !(i > 0 && is_vowel(bytes[i - 1])) {
                push_phonetic(out, 'K');
            }
            2
        }
        b'g' => {
            push_phonetic(out, if matches!(next, Some(b'e' | b'i' | b'y')) { 'J' } else { 'K' });
            1
        }
        b'k' | b'q' => {
            push_phonetic(out, 'K');
            1
        }
        b's' if next == Some(b'h') => {
            push_phonetic(out, 'X');
            2
        }
        b's' | b'z' => {
            push_phonetic(out, 'S');
            1
        }
        b'x' => {
            push_phonetic(out, 'K');
            push_phonetic(out, 'S');
            1
        }
        b'j' => {
            push_phonetic(out, 'J');
            1
        }
        b'l' => {
            push_phonetic(out, 'L');
            1
        }
        b'm' => {
            push_phonetic(out, 'M');
            1
        }
        b'n' => {
            push_phonetic(out, 'N');
            1
        }
        b'r' => {
            push_phonetic(out, 'R');
            1
        }
        b'y' => {
            if i == 0 && next.is_some_and(is_vowel) {
                push_phonetic(out, 'Y');
            }
            1
        }
        b'0'..=b'9' => {
            out.push(cur as char);
            1
        }
        _ => 1,
    }
}

fn is_vowel(b: u8) -> bool {
    matches!(b, b'a' | b'e' | b'i' | b'o' | b'u')
}

fn levenshtein(a: &str, b: &str) -> usize {
    levenshtein_slice(a.as_bytes(), b.as_bytes())
}

fn normalized_similarity(a: &str, b: &str) -> f32 {
    let max_len = a.len().max(b.len());
    if max_len == 0 {
        return 1.0;
    }
    1.0 - (levenshtein(a, b) as f32 / max_len as f32)
}

fn has_possessive_suffix(word: &str) -> bool {
    strip_possessive(word).len() != word.len()
}

fn normalized_letters(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn ends_sentence(text: &str) -> bool {
    let trimmed = text.trim_end_matches(['"', '\'', '”', '’', ')', ']']);
    trimmed.ends_with(['.', '!', '?']) && !is_honorific(trimmed)
}

fn has_internal_uppercase(text: &str) -> bool {
    let mut saw_lower = false;
    for ch in text.chars() {
        if ch.is_lowercase() {
            saw_lower = true;
        } else if ch.is_uppercase() && saw_lower {
            return true;
        }
    }
    false
}

fn average_confidence(words: &[Word]) -> Option<f32> {
    let mut sum = 0.0f32;
    let mut count = 0usize;
    for word in words {
        if let Some(score) = word.confidence {
            sum += score;
            count += 1;
        }
    }
    (count > 0).then(|| sum / count as f32)
}

fn min_confidence(words: &[Word]) -> Option<f32> {
    words
        .iter()
        .filter_map(|word| word.confidence)
        .reduce(f32::min)
}

fn join_words(words: &[Word]) -> String {
    let mut out = String::new();
    for (i, word) in words.iter().enumerate() {
        if i > 0 && word.space_before {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
    out
}

fn is_honorific(word: &str) -> bool {
    let cleaned = word.trim_end_matches('.').to_ascii_lowercase();
    matches!(
        cleaned.as_str(),
        "mr" | "mrs"
            | "ms"
            | "miss"
            | "dr"
            | "prof"
            | "professor"
            | "senator"
            | "sen"
            | "president"
            | "governor"
            | "gov"
            | "ceo"
            | "director"
            | "chairman"
            | "secretary"
            | "minister"
            | "judge"
            | "mayor"
            | "rep"
    )
}

fn is_common_english_word(word: &str) -> bool {
    matches!(
        word,
        "the"
            | "be"
            | "to"
            | "of"
            | "and"
            | "a"
            | "in"
            | "that"
            | "have"
            | "i"
            | "it"
            | "for"
            | "not"
            | "on"
            | "with"
            | "he"
            | "as"
            | "you"
            | "do"
            | "at"
            | "this"
            | "but"
            | "his"
            | "by"
            | "from"
            | "they"
            | "we"
            | "say"
            | "her"
            | "she"
            | "or"
            | "an"
            | "will"
            | "my"
            | "one"
            | "all"
            | "would"
            | "there"
            | "their"
            | "what"
            | "so"
            | "up"
            | "out"
            | "if"
            | "about"
            | "who"
            | "get"
            | "which"
            | "go"
            | "me"
            | "when"
            | "make"
            | "can"
            | "like"
            | "time"
            | "no"
            | "just"
            | "him"
            | "know"
            | "take"
            | "people"
            | "into"
            | "year"
            | "your"
            | "good"
            | "some"
            | "could"
            | "them"
            | "see"
            | "other"
            | "than"
            | "then"
            | "now"
            | "look"
            | "only"
            | "come"
            | "its"
            | "over"
            | "think"
            | "also"
            | "back"
            | "after"
            | "use"
            | "two"
            | "how"
            | "our"
            | "work"
            | "first"
            | "well"
            | "way"
            | "even"
            | "new"
            | "want"
            | "because"
            | "any"
            | "these"
            | "give"
            | "day"
            | "most"
            | "us"
            | "went"
            | "were"
            | "was"
            | "are"
            | "been"
            | "had"
            | "has"
            | "did"
            | "more"
            | "very"
            | "here"
            | "where"
            | "why"
            | "right"
            | "still"
            | "find"
            | "world"
            | "show"
            | "live"
            | "night"
            | "great"
            | "high"
            | "low"
            | "long"
            | "short"
            | "big"
            | "small"
            | "company"
            | "video"
            | "today"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::MediaMetadata;

    fn make_word(text: &str, start_ms: u64, end_ms: u64, confidence: Option<f32>) -> Word {
        Word {
            text: text.to_owned(),
            space_before: start_ms > 0,
            start: Duration::from_millis(start_ms),
            end: Duration::from_millis(end_ms),
            confidence,
            alternative: None,
        }
    }

    fn segment_from(words: Vec<Word>) -> Segment {
        Segment {
            start: words.first().map_or(Duration::ZERO, |w| w.start),
            end: words.last().map_or(Duration::ZERO, |w| w.end),
            words,
        }
    }

    #[test]
    fn phonetic_code_aligns_huang_wong_and_nvidia_ed_vidia() {
        assert_eq!(phonetic_code("Huang"), phonetic_code("Wong"));
        assert_eq!(phonetic_code("Darrell"), phonetic_code("Daryl"));
        assert_eq!(
            levenshtein(&phonetic_code("edvidia"), &phonetic_code("nvidia")),
            1
        );
    }

    #[test]
    fn refines_snl_transcript_errors_automatically_from_metadata() {
        let hints = TranscriptionHints::from_metadata(&MediaMetadata {
            title: Some("SNL: Kate McKinnon Makes Surprise Return With Bowen Yang"),
            description: Some(
                "Kate McKinnon and Bowen Yang make surprise returns to 'Saturday Night Live,' \
                with the actress reprising her memorable role as US Senator Elizabeth Warren, \
                to grill Bowen as Nvidia CEO Jensen Huang. During her appearance, Kate also \
                breaks the 'SNL' record for the most times opening the show with the signature \
                line, 'Live from New York it's Saturday Night,' which was previously held by \
                former cast member and current announcer Darrell Hammond.",
            ),
            ..Default::default()
        });

        let mut transcript = Transcript {
            duration: Duration::from_secs(100),
            segments: vec![
                segment_from(vec![
                    make_word("grill", 0, 200, Some(0.95)),
                    make_word("Bowen's", 200, 500, Some(0.90)),
                    make_word("nVidia", 500, 900, Some(0.88)),
                    make_word("CEO", 900, 1200, Some(0.95)),
                    make_word("Jensen", 1200, 1500, Some(0.92)),
                    make_word("Wong", 1500, 1800, Some(0.62)),
                ]),
                segment_from(vec![
                    make_word("explanation", 0, 400, Some(0.95)),
                    make_word("Mr.", 400, 700, Some(0.54)),
                    make_word("Wong.", 700, 1100, Some(0.85)),
                ]),
                segment_from(vec![
                    make_word("Live", 0, 200, Some(0.50)),
                    make_word("from", 200, 400, Some(0.95)),
                    make_word("New", 400, 600, Some(0.95)),
                    make_word("York,", 600, 900, Some(0.95)),
                    make_word("it's", 900, 1100, Some(0.90)),
                    make_word("Sam", 1100, 1400, Some(0.09)),
                    make_word("Hinton!", 1400, 1800, Some(0.32)),
                ]),
                segment_from(vec![
                    make_word("announcer", 0, 400, Some(0.95)),
                    make_word("Daryl", 400, 700, Some(0.90)),
                    make_word("Hammonds", 700, 1100, Some(0.69)),
                    make_word("75", 1100, 1400, Some(0.95)),
                    make_word("times.", 1400, 1800, Some(0.95)),
                ]),
            ],
        };

        let report = refine(&mut transcript, &hints);
        assert!(!report.changes.is_empty());
        assert_eq!(
            join_words(&transcript.segments[0].words),
            "grill Bowen's Nvidia CEO Jensen Huang"
        );
        assert_eq!(
            join_words(&transcript.segments[1].words),
            "explanation Mr. Huang."
        );
        assert_eq!(
            join_words(&transcript.segments[2].words),
            "Live from New York, it's Saturday Night!"
        );
        assert_eq!(
            join_words(&transcript.segments[3].words),
            "announcer Darrell Hammond's 75 times."
        );
    }

    #[test]
    fn merges_ed_vidia_into_nvidia_and_preserves_combined_timing() {
        let hints = TranscriptionHints {
            terms: vec!["NVIDIA".into(), "Jensen Huang".into()],
            phrases: vec![],
        };
        let mut transcript = Transcript {
            duration: Duration::from_secs(10),
            segments: vec![segment_from(vec![
                make_word("at", 0, 100, Some(0.98)),
                make_word("Ed", 100, 300, Some(0.55)),
                make_word("Vidia,", 300, 700, Some(0.45)),
                make_word("today.", 700, 1000, Some(0.96)),
            ])],
        };

        refine(&mut transcript, &hints);
        assert_eq!(
            join_words(&transcript.segments[0].words),
            "at NVIDIA, today."
        );
        assert_eq!(transcript.segments[0].words[1].start, Duration::from_millis(100));
        assert_eq!(transcript.segments[0].words[1].end, Duration::from_millis(700));
    }

    #[test]
    fn does_not_corrupt_unrelated_surnames_or_common_words() {
        let hints = TranscriptionHints {
            terms: vec!["Jensen Huang".into(), "NVIDIA".into()],
            phrases: vec![],
        };
        let mut transcript = Transcript {
            duration: Duration::from_secs(10),
            segments: vec![segment_from(vec![
                make_word("Mr.", 0, 200, Some(0.95)),
                make_word("Long", 200, 500, Some(0.95)),
                make_word("went", 500, 800, Some(0.95)),
                make_word("home.", 800, 1100, Some(0.95)),
            ])],
        };

        let report = refine(&mut transcript, &hints);
        assert!(report.changes.is_empty());
        assert_eq!(
            join_words(&transcript.segments[0].words),
            "Mr. Long went home."
        );
    }

    #[test]
    fn does_not_swallow_articles_or_pronouns_before_matching_entities() {
        let hints = TranscriptionHints {
            terms: vec!["Stanford".into(), "American".into()],
            phrases: vec![],
        };
        let mut transcript = Transcript {
            duration: Duration::from_secs(10),
            segments: vec![segment_from(vec![
                make_word("the", 0, 100, Some(0.95)),
                make_word("Stanford", 100, 400, Some(0.95)),
                make_word("and", 400, 500, Some(0.95)),
                make_word("an", 500, 600, Some(0.95)),
                make_word("American", 600, 900, Some(0.95)),
                make_word("you", 900, 1000, Some(0.95)),
                make_word("Stanford", 1000, 1300, Some(0.95)),
            ])],
        };

        let report = refine(&mut transcript, &hints);
        assert!(report.changes.is_empty());
        assert_eq!(
            join_words(&transcript.segments[0].words),
            "the Stanford and an American you Stanford"
        );
    }

    #[test]
    fn uses_document_self_consistency_when_metadata_is_empty() {
        let mut transcript = Transcript {
            duration: Duration::from_secs(30),
            segments: vec![
                segment_from(vec![
                    make_word("using", 0, 200, Some(0.95)),
                    make_word("NVIDIA", 200, 600, Some(0.96)),
                    make_word("hardware.", 600, 1000, Some(0.95)),
                ]),
                segment_from(vec![
                    make_word("built", 0, 200, Some(0.95)),
                    make_word("by", 200, 400, Some(0.95)),
                    make_word("NVIDIA", 400, 800, Some(0.94)),
                    make_word("engineers.", 800, 1200, Some(0.95)),
                ]),
                segment_from(vec![
                    make_word("for", 0, 200, Some(0.95)),
                    make_word("Ed", 200, 400, Some(0.50)),
                    make_word("Vidia", 400, 800, Some(0.45)),
                    make_word("chips.", 800, 1200, Some(0.95)),
                ]),
            ],
        };

        refine(&mut transcript, &TranscriptionHints::default());
        assert_eq!(
            join_words(&transcript.segments[2].words),
            "for NVIDIA chips."
        );
    }

    #[test]
    fn repairs_low_confidence_slurred_word_in_repeated_in_document_phrase() {
        let mut transcript = Transcript {
            duration: Duration::from_secs(90),
            segments: vec![
                segment_from(vec![
                    make_word("We", 0, 100, Some(0.99)),
                    make_word("were", 100, 200, Some(0.99)),
                    make_word("fuck", 200, 480, Some(0.83)),
                    make_word("brothers", 480, 740, Some(0.97)),
                ]),
                segment_from(vec![
                    make_word("What's", 1000, 1300, Some(0.95)),
                    make_word("fuck", 1300, 1800, Some(0.55)),
                    make_word("brothers?", 1800, 2000, Some(0.97)),
                ]),
                segment_from(vec![
                    make_word("You", 8000, 8100, Some(0.95)),
                    make_word("don't", 8100, 8300, Some(0.97)),
                    make_word("kill", 8300, 8500, Some(0.99)),
                    make_word("fuck", 8500, 8640, Some(0.88)),
                    make_word("birds.", 8640, 8840, Some(0.45)),
                    make_word("And", 8900, 9000, Some(0.95)),
                    make_word("fuck", 9000, 9200, Some(0.84)),
                    make_word("bars,", 9200, 9400, Some(0.18)),
                    make_word("not", 9400, 9600, Some(0.95)),
                    make_word("fuck", 9600, 9800, Some(0.95)),
                    make_word("boys.", 9800, 10000, Some(0.50)),
                ]),
            ],
        };

        let report = refine(&mut transcript, &TranscriptionHints::default());
        assert_eq!(report.changes.len(), 2);
        assert_eq!(report.changes[0].reason, "repeated_phrase");
        assert_eq!(
            join_words(&transcript.segments[2].words),
            "You don't kill fuck brothers. And fuck brothers, not fuck boys."
        );
    }

    #[test]
    fn skips_repeated_phrase_repair_when_confidence_is_high_or_pair_already_clear() {
        let mut transcript = Transcript {
            duration: Duration::from_secs(30),
            segments: vec![
                segment_from(vec![
                    make_word("fuck", 0, 200, Some(0.90)),
                    make_word("brothers", 200, 500, Some(0.97)),
                    make_word("and", 500, 600, Some(0.99)),
                    make_word("fuck", 600, 800, Some(0.90)),
                    make_word("brothers", 800, 1100, Some(0.97)),
                ]),
                segment_from(vec![
                    make_word("clear", 2000, 2200, Some(0.95)),
                    make_word("fuck", 2200, 2400, Some(0.90)),
                    make_word("birds", 2400, 2700, Some(0.92)),
                    make_word("then", 2700, 2900, Some(0.95)),
                    make_word("fuck", 2900, 3100, Some(0.90)),
                    make_word("birds.", 3100, 3400, Some(0.40)),
                ]),
            ],
        };

        let report = refine(&mut transcript, &TranscriptionHints::default());
        assert!(report.changes.is_empty());
        assert_eq!(
            join_words(&transcript.segments[1].words),
            "clear fuck birds then fuck birds."
        );
    }

    #[test]
    fn phonetic_code_distinguishes_version_digits_and_replace_span_keeps_all_caps_possessive() {
        assert_ne!(phonetic_code("GPT4"), phonetic_code("GPT5"));
        assert_ne!(phonetic_code("M3"), phonetic_code("M4"));

        let mut transcript = Transcript {
            duration: Duration::from_secs(5),
            segments: vec![segment_from(vec![
                make_word("NVIDIA'S", 0, 400, Some(0.95)),
                make_word("chips", 400, 800, Some(0.95)),
            ])],
        };
        let hints = TranscriptionHints {
            terms: vec!["Nvidia".into()],
            phrases: Vec::new(),
        };
        let _ = refine(&mut transcript, &hints);
        assert_eq!(join_words(&transcript.segments[0].words), "Nvidia's chips");
    }

    #[test]
    fn replace_span_clears_overlapping_multi_word_alternatives_on_siblings() {
        let mut segment = segment_from(vec![
            make_word("about", 0, 200, Some(0.95)),
            make_word("ed", 200, 400, Some(0.55)),
            make_word("vidia", 400, 600, Some(0.55)),
            make_word("chips", 600, 900, Some(0.95)),
        ]);
        for (offset, word) in segment.words.iter_mut().enumerate().take(3) {
            word.alternative = Some(crate::transcript::WordAlternative {
                text: "about Nvidia".into(),
                span_offset: offset,
                span_len: 3,
            });
        }
        let mut transcript = Transcript {
            duration: Duration::from_secs(2),
            segments: vec![segment],
        };
        let hints = TranscriptionHints {
            terms: vec!["Nvidia".into()],
            phrases: Vec::new(),
        };

        let _ = refine(&mut transcript, &hints);
        let words = &transcript.segments[0].words;
        assert_eq!(join_words(words), "about Nvidia chips");
        assert!(words.iter().all(|w| w.alternative.is_none()));
    }

    #[test]
    fn refine_exact_casing_does_not_strip_non_final_possessive() {
        let mut transcript = Transcript {
            duration: Duration::from_secs(3),
            segments: vec![segment_from(vec![
                make_word("Jensen's", 0, 400, Some(0.95)),
                make_word("huang", 400, 800, Some(0.95)),
            ])],
        };
        let hints = TranscriptionHints {
            terms: vec!["Jensen Huang".into()],
            phrases: Vec::new(),
        };

        let _ = refine(&mut transcript, &hints);
        assert_eq!(join_words(&transcript.segments[0].words), "Jensen's huang");
    }

    #[test]
    fn splits_fused_single_word_repeated_phrase_and_preserves_punctuation_and_timing() {
        let mut transcript = Transcript {
            duration: Duration::from_secs(90),
            segments: vec![
                segment_from(vec![
                    make_word("We", 0, 100, Some(0.99)),
                    make_word("were", 100, 200, Some(0.99)),
                    make_word("fuck", 200, 480, Some(0.83)),
                    make_word("brothers", 480, 740, Some(0.97)),
                ]),
                segment_from(vec![
                    make_word("What's", 1000, 1300, Some(0.95)),
                    make_word("fuck,", 1300, 1800, Some(0.55)),
                    make_word("brothers?", 1800, 2000, Some(0.97)),
                ]),
                segment_from(vec![
                    make_word("You", 8000, 8100, Some(0.95)),
                    make_word("don't", 8100, 8300, Some(0.97)),
                    make_word("kill", 8300, 8500, Some(0.99)),
                    make_word("fuckbirds.", 8500, 8900, Some(0.48)),
                ]),
            ],
        };

        let report = refine(&mut transcript, &TranscriptionHints::default());
        assert_eq!(
            report.changes,
            vec![RefineChange {
                original: "fuckbirds.".into(),
                replacement: "fuck brothers.".into(),
                reason: "repeated_phrase_split",
            }]
        );
        assert_eq!(
            join_words(&transcript.segments[2].words),
            "You don't kill fuck brothers."
        );
        let split = &transcript.segments[2].words[3..5];
        assert_eq!(split[0].start, Duration::from_millis(8500));
        assert_eq!(split[0].end, Duration::from_millis(8700));
        assert_eq!(split[1].start, Duration::from_millis(8700));
        assert_eq!(split[1].end, Duration::from_millis(8900));
    }

    #[test]
    fn fused_repeated_phrase_oov_guard_does_not_split_valid_dictionary_word() {
        let arpa = "\
\\data\\
ngram 1=5

\\1-grams:
-99\t<s>\t-0.5
-1.1\t</s>
-3.5\tblack\t-0.2
-3.8\tbird\t-0.2
-4.5\tblackboard\t-0.2

\\end\\
";
        let dir = std::env::temp_dir().join(format!(
            "listenfolio-refine-oov-guard-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let index = dir.join("oov-3gram.bin");
        ngram::compile_arpa(std::io::Cursor::new(arpa.as_bytes()), &index).unwrap();
        let scorer = NgramScorer::open(&index).unwrap();

        let mut transcript = Transcript {
            duration: Duration::from_secs(20),
            segments: vec![
                segment_from(vec![
                    make_word("A", 0, 100, Some(0.99)),
                    make_word("black", 100, 300, Some(0.92)),
                    make_word("bird", 300, 500, Some(0.95)),
                    make_word("and", 500, 600, Some(0.99)),
                    make_word("black", 600, 800, Some(0.91)),
                    make_word("bird", 800, 1000, Some(0.96)),
                ]),
                segment_from(vec![
                    make_word("the", 2000, 2100, Some(0.99)),
                    make_word("blackboard.", 2100, 2500, Some(0.45)),
                ]),
            ],
        };

        let report = refine_with_ngram(
            &mut transcript,
            &TranscriptionHints::default(),
            Some(&scorer),
        );
        assert!(report.changes.is_empty());
        assert_eq!(
            join_words(&transcript.segments[1].words),
            "the blackboard."
        );

        drop(scorer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn metadata_given_name_fixes_standalone_caitlin_but_skips_different_surname() {
        let hints = TranscriptionHints {
            terms: vec!["Katelyn Lesse".into()],
            phrases: Vec::new(),
        };
        let mut transcript = Transcript {
            duration: Duration::from_secs(10),
            segments: vec![segment_from(vec![
                make_word("Caitlin", 0, 300, Some(0.92)),
                make_word("called,", 300, 600, Some(0.95)),
                make_word("then", 600, 800, Some(0.95)),
                make_word("Caitlin,", 800, 1100, Some(0.90)),
                make_word("I", 1100, 1200, Some(0.99)),
                make_word("think,", 1200, 1400, Some(0.95)),
                make_word("met", 1400, 1600, Some(0.95)),
                make_word("Caitlin", 1600, 1900, Some(0.95)),
                make_word("Clark", 1900, 2200, Some(0.95)),
                make_word("and", 2200, 2400, Some(0.95)),
                make_word("Dr.", 2400, 2600, Some(0.95)),
                make_word("Caitlin.", 2600, 2900, Some(0.95)),
            ])],
        };

        let report = refine(&mut transcript, &hints);
        assert_eq!(
            report.changes,
            vec![
                RefineChange {
                    original: "Caitlin".into(),
                    replacement: "Katelyn".into(),
                    reason: "metadata_given_name",
                },
                RefineChange {
                    original: "Caitlin,".into(),
                    replacement: "Katelyn,".into(),
                    reason: "metadata_given_name",
                },
            ]
        );
        assert_eq!(
            join_words(&transcript.segments[0].words),
            "Katelyn called, then Katelyn, I think, met Caitlin Clark and Dr. Caitlin."
        );
    }

    #[test]
    fn repairs_whole_life_to_hololive_and_iris_to_irys_without_corrupting_lowercase_whole_life() {
        let hints = TranscriptionHints {
            terms: vec!["FancyRyS".into(), "IRyS".into(), "hololive".into()],
            phrases: Vec::new(),
        };
        let mut transcript = Transcript {
            duration: Duration::from_secs(20),
            segments: vec![
                segment_from(vec![
                    make_word("Hi", 0, 200, Some(0.87)),
                    make_word("Iris,", 200, 500, Some(0.26)),
                    make_word("it's", 500, 700, Some(1.0)),
                    make_word("Iris", 700, 1000, Some(1.0)),
                    make_word("from", 1000, 1200, Some(1.0)),
                    make_word("Whole", 1200, 1500, Some(0.99)),
                    make_word("Life", 1500, 1800, Some(1.0)),
                    make_word("Promise.", 1800, 2200, Some(1.0)),
                ]),
                segment_from(vec![
                    make_word("I", 3000, 3100, Some(1.0)),
                    make_word("waited", 3100, 3400, Some(1.0)),
                    make_word("my", 3400, 3600, Some(1.0)),
                    make_word("whole", 3600, 3900, Some(0.99)),
                    make_word("life", 3900, 4200, Some(1.0)),
                    make_word("for", 4200, 4400, Some(1.0)),
                    make_word("whole", 4400, 4700, Some(0.52)),
                    make_word("live.", 4700, 5000, Some(0.60)),
                ]),
            ],
        };

        let report = refine(&mut transcript, &hints);
        assert!(!report.changes.is_empty());
        assert_eq!(
            join_words(&transcript.segments[0].words),
            "Hi IRyS, it's IRyS from hololive Promise."
        );
        assert_eq!(
            join_words(&transcript.segments[1].words),
            "I waited my whole life for hololive."
        );
    }

    #[test]
    fn refine_exact_casing_does_not_shout_ordinary_lowercase_dictionary_words() {
        let arpa = "\
\\data\\
ngram 1=4

\\1-grams:
-99\t<s>\t-0.5
-1.1\t</s>
-3.5\tball\t-0.2
-3.8\toutfit\t-0.2

\\end\\
";
        let dir = std::env::temp_dir().join(format!(
            "listenfolio-refine-allcaps-guard-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let index = dir.join("allcaps-3gram.bin");
        ngram::compile_arpa(std::io::Cursor::new(arpa.as_bytes()), &index).unwrap();
        let scorer = NgramScorer::open(&index).unwrap();

        let hints = TranscriptionHints {
            terms: vec!["BALL".into(), "OUTFIT".into(), "SNL".into()],
            phrases: Vec::new(),
        };
        let mut transcript = Transcript {
            duration: Duration::from_secs(10),
            segments: vec![segment_from(vec![
                make_word("new", 0, 200, Some(0.99)),
                make_word("outfit", 200, 500, Some(0.99)),
                make_word("at", 500, 700, Some(0.99)),
                make_word("the", 700, 900, Some(0.99)),
                make_word("ball", 900, 1200, Some(0.99)),
                make_word("on", 1200, 1400, Some(0.99)),
                make_word("snl.", 1400, 1700, Some(0.99)),
            ])],
        };

        let _ = refine_with_ngram(&mut transcript, &hints, Some(&scorer));
        assert_eq!(
            join_words(&transcript.segments[0].words),
            "new outfit at the ball on SNL."
        );

        drop(scorer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn metadata_entity_beats_self_consistent_misrecognition_and_refine_is_idempotent() {
        let hints = TranscriptionHints {
            terms: vec!["Anthropic".into(), "【NEW".into()],
            phrases: Vec::new(),
        };
        let mut transcript = Transcript {
            duration: Duration::from_secs(12),
            segments: vec![segment_from(vec![
                make_word("【NEW", 0, 300, Some(0.95)),
                make_word("new", 300, 550, Some(0.95)),
                make_word("Anthropic", 600, 1000, Some(0.55)),
                make_word("Anthropic's", 1050, 1500, Some(0.60)),
                make_word("Entropic", 1550, 1950, Some(0.95)),
                make_word("Entropic", 2000, 2400, Some(0.95)),
                make_word("Entropic", 2450, 2850, Some(0.65)),
            ])],
        };

        let first = refine_with_ngram(&mut transcript, &hints, None);
        assert_eq!(
            join_words(&transcript.segments[0].words),
            "【NEW new Anthropic Anthropic's Anthropic Anthropic Anthropic"
        );
        assert!(
            !first
                .changes
                .iter()
                .any(|c| c.replacement.contains("Entropic") || c.replacement.contains("【【")),
            "unexpected changes: {:?}",
            first.changes
        );

        let second = refine_with_ngram(&mut transcript, &hints, None);
        assert!(second.changes.is_empty(), "refine was not idempotent: {:?}", second.changes);
    }
}
