use super::strip_possessive;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_HINTS_TERMS: usize = 32;
const MAX_USER_CONTEXT_TERMS: usize = 96;
const MAX_USER_CONTEXT_SCAN_TERMS: usize = 256;
const MAX_USER_CONTEXT_CHARS: usize = 200_000;
const MAX_HINTS_PHRASES: usize = 4;
const MAX_DESCRIPTION_CHARS: usize = 1200;
const MAX_TERM_WORDS: usize = 4;

/// Structured topic hints extracted automatically from media metadata (title,
/// channel, tags, chapters, description lead paragraph, or local filename).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptionHints {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phrases: Vec<String>,
}

/// Raw metadata collected from remote platforms (`yt-dlp`) or local media files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaMetadata<'a> {
    pub title: Option<&'a str>,
    pub channel: Option<&'a str>,
    pub tags: &'a [String],
    pub chapters: &'a [String],
    pub description: Option<&'a str>,
    pub filename: Option<&'a str>,
}

#[derive(Clone, Copy)]
enum ProseStyle {
    Title,
    Body,
}

impl TranscriptionHints {
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.phrases.is_empty()
    }

    /// Extracts prioritized proper-noun terms and quoted signature phrases from media metadata.
    pub fn from_metadata(meta: &MediaMetadata<'_>) -> Self {
        let mut collector = HintCollector::default();

        if let Some(title) = meta.title {
            collector.collect_prose(title, ProseStyle::Title);
        }
        if let Some(description) = meta.description {
            let lead = clean_description_lead(description);
            if !lead.is_empty() {
                collector.collect_prose(&lead, ProseStyle::Body);
            }
        }
        for chapter in meta.chapters {
            collector.collect_prose(chapter, ProseStyle::Title);
        }
        if let Some(channel) = meta.channel {
            collector.collect_label(channel);
        }
        for tag in meta.tags {
            collector.collect_tag(tag);
        }
        if let Some(filename) = meta.filename {
            let cleaned = normalize_filename(filename);
            if !cleaned.is_empty() {
                collector.collect_prose(&cleaned, ProseStyle::Title);
            }
        }

        collector.finish()
    }

    /// Merges proper-noun terms extracted from on-screen video OCR lines without
    /// overriding higher-priority metadata terms. Returns the newly added terms.
    pub fn merge_ocr_lines(&mut self, lines: &[String]) -> Vec<String> {
        let mut collector = HintCollector::from_existing(std::mem::take(self));
        let before = collector.terms.len();

        for line in lines {
            for segment in split_ocr_segments(line) {
                if looks_like_ocr_noise(&segment) {
                    continue;
                }
                let cleaned = clean_ocr_segment(&segment);
                if cleaned.is_empty() || looks_like_ocr_noise(&cleaned) {
                    continue;
                }
                let normalized = normalize_ocr_all_caps(&cleaned);
                collector.collect_ocr_segment(&normalized);
            }
        }

        let merged = collector.finish();
        let added = merged.terms[before..].to_vec();
        *self = merged;
        added
    }

    /// Merges high-signal terms and phrases from arbitrary user-provided notes or
    /// reference text, placing them ahead of automatic metadata/OCR hints so they
    /// receive top priority for ASR hotwords and post-pass refinement.
    pub fn merge_user_context(&mut self, raw: &str) -> Vec<String> {
        let trimmed = raw.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let bounded = match trimmed.char_indices().nth(MAX_USER_CONTEXT_CHARS) {
            Some((end, _)) => &trimmed[..end],
            None => trimmed,
        };
        let mut scratch = HintCollector::with_max_terms(MAX_USER_CONTEXT_SCAN_TERMS);

        for raw_line in bounded.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            let cleaned = strip_user_context_line_noise(line);
            if cleaned.is_empty() {
                continue;
            }
            if looks_like_glossary_line(&cleaned) {
                for item in split_glossary_items(&cleaned) {
                    scratch.collect_user_glossary_item(item);
                }
            } else {
                scratch.collect_prose(&cleaned, ProseStyle::Body);
            }
        }

        let mut ranked: Vec<(i32, usize, String)> = scratch
            .terms
            .into_iter()
            .enumerate()
            .map(|(order, term)| {
                let count = scratch
                    .term_counts
                    .get(&term.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(1);
                let score = user_term_priority(&term, count);
                (score, order, term)
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

        let existing_keys: std::collections::HashSet<String> = self
            .terms
            .iter()
            .map(|term| term.to_ascii_lowercase())
            .collect();
        let mut combined_terms: Vec<String> = Vec::with_capacity(MAX_USER_CONTEXT_TERMS);
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut added = Vec::new();

        for (_, _, term) in ranked {
            if combined_terms.len() >= MAX_USER_CONTEXT_TERMS {
                break;
            }
            let key = term.to_ascii_lowercase();
            let is_new = !existing_keys.contains(&key);
            if seen.insert(key) {
                if is_new {
                    added.push(term.clone());
                }
                combined_terms.push(term);
            }
        }
        for term in std::mem::take(&mut self.terms) {
            if combined_terms.len() >= MAX_USER_CONTEXT_TERMS {
                break;
            }
            let key = term.to_ascii_lowercase();
            if seen.insert(key) {
                combined_terms.push(term);
            }
        }

        let mut combined_phrases = scratch.phrases;
        let mut phrase_seen: std::collections::HashSet<String> = combined_phrases
            .iter()
            .map(|phrase| phrase.to_ascii_lowercase())
            .collect();
        for phrase in std::mem::take(&mut self.phrases) {
            if combined_phrases.len() >= MAX_HINTS_PHRASES {
                break;
            }
            let key = phrase.to_ascii_lowercase();
            if phrase_seen.insert(key) {
                combined_phrases.push(phrase);
            }
        }

        self.terms = combined_terms;
        self.phrases = combined_phrases;
        added
    }
}

struct HintCollector {
    terms: Vec<String>,
    term_index: HashMap<String, usize>,
    term_counts: HashMap<String, usize>,
    max_terms: usize,
    phrases: Vec<String>,
    phrase_seen: std::collections::HashSet<String>,
}

impl Default for HintCollector {
    fn default() -> Self {
        Self::with_max_terms(MAX_HINTS_TERMS)
    }
}

impl HintCollector {
    fn with_max_terms(max_terms: usize) -> Self {
        Self {
            terms: Vec::new(),
            term_index: HashMap::new(),
            term_counts: HashMap::new(),
            max_terms,
            phrases: Vec::new(),
            phrase_seen: std::collections::HashSet::new(),
        }
    }

    fn from_existing(hints: TranscriptionHints) -> Self {
        let mut collector = Self::with_max_terms(hints.terms.len().max(MAX_HINTS_TERMS));
        for term in hints.terms {
            let key = term.to_ascii_lowercase();
            if !collector.term_index.contains_key(&key) {
                collector.term_index.insert(key.clone(), collector.terms.len());
                collector.term_counts.insert(key, 1);
                collector.terms.push(term);
            }
        }
        for phrase in hints.phrases {
            if collector.phrase_seen.insert(phrase.to_ascii_lowercase()) {
                collector.phrases.push(phrase);
            }
        }
        collector
    }

    fn collect_user_glossary_item(&mut self, raw: &str) {
        let trimmed = clean_entity_edges(raw);
        if trimmed.is_empty() || looks_like_url_or_noise(&trimmed) {
            return;
        }
        let words: Vec<&str> = trimmed.split_whitespace().collect();
        if words.len() <= MAX_TERM_WORDS
            && (has_uppercase(&trimmed)
                || contains_cjk(&trimmed)
                || trimmed.contains('.')
                || trimmed.contains('-')
                || (words.len() == 1 && is_standalone_lowercase_term(&trimmed)))
        {
            self.add_user_term(&trimmed);
        } else {
            self.collect_prose(&trimmed, ProseStyle::Title);
        }
    }

    fn add_user_term(&mut self, raw: &str) {
        self.insert_term(raw, Some(48), false);
    }

    fn collect_ocr_segment(&mut self, text: &str) {
        let mut scratch = HintCollector::default();
        scratch.collect_prose(text, ProseStyle::Title);
        for term in scratch.terms {
            if !is_clean_ocr_term(&term) {
                continue;
            }
            let key = term.to_ascii_lowercase();
            if self.term_index.contains_key(&key) {
                continue;
            }
            self.add_term(&term);
        }
        for phrase in scratch.phrases {
            if phrase
                .split_whitespace()
                .all(|word| word.len() <= 1 || is_clean_ocr_term(word))
            {
                self.add_phrase(&phrase);
            }
        }
    }

    fn add_term(&mut self, raw: &str) {
        self.insert_term(raw, None, true);
    }

    fn insert_term(&mut self, raw: &str, max_chars: Option<usize>, require_worthy_single: bool) {
        let cleaned = clean_entity_edges(raw);
        let char_count = cleaned.chars().count();
        if char_count < 2
            || max_chars.is_some_and(|max| char_count > max)
            || looks_like_url_or_noise(&cleaned)
        {
            return;
        }
        let words: Vec<&str> = cleaned.split_whitespace().collect();
        if words.is_empty() || words.len() > MAX_TERM_WORDS {
            return;
        }
        if require_worthy_single && words.len() == 1 && !is_worthy_single_word(words[0]) {
            return;
        }
        if words.iter().all(|word| is_stop_word(word) || is_role_word(word)) {
            return;
        }
        let key = cleaned.to_ascii_lowercase();
        *self.term_counts.entry(key.clone()).or_insert(0) += 1;
        if let Some(&existing) = self.term_index.get(&key) {
            if casing_score(&cleaned) > casing_score(&self.terms[existing]) {
                self.terms[existing] = cleaned;
            }
            return;
        }
        if self.terms.len() < self.max_terms {
            self.term_index.insert(key, self.terms.len());
            self.terms.push(cleaned);
        }
    }

    fn add_phrase(&mut self, raw: &str) {
        let cleaned = clean_phrase_edges(raw);
        let word_count = cleaned.split_whitespace().count();
        if !(4..=10).contains(&word_count) || looks_like_url_or_noise(&cleaned) {
            return;
        }
        let key = cleaned.to_ascii_lowercase();
        if self.phrases.len() >= MAX_HINTS_PHRASES || !self.phrase_seen.insert(key) {
            return;
        }
        self.phrases.push(cleaned);
    }

    fn collect_label(&mut self, label: &str) {
        let trimmed = clean_entity_edges(label);
        if trimmed.is_empty() || looks_like_url_or_noise(&trimmed) {
            return;
        }
        let segments = split_channel_label(&trimmed);
        if segments.len() > 1 {
            for segment in segments {
                self.collect_channel_segment(&segment);
            }
            return;
        }
        let words: Vec<&str> = trimmed.split_whitespace().collect();
        if words.len() <= MAX_TERM_WORDS && has_uppercase(&trimmed) {
            self.add_term(&trimmed);
            if words.len() == 1 {
                self.collect_hyphenated_brand_parts(words[0]);
            }
        } else if words.len() == 1 && is_standalone_lowercase_term(&trimmed) {
            self.insert_term(&trimmed, None, false);
        } else {
            self.collect_prose(&trimmed, ProseStyle::Title);
        }
    }

    fn collect_channel_segment(&mut self, segment: &str) {
        let cleaned = clean_entity_edges(segment);
        if cleaned.is_empty() || looks_like_url_or_noise(&cleaned) {
            return;
        }
        let words: Vec<&str> = cleaned.split_whitespace().collect();
        if words.is_empty() || words.len() > MAX_TERM_WORDS {
            self.collect_prose(&cleaned, ProseStyle::Title);
            return;
        }
        if words.len() == 1 {
            let word = words[0];
            if is_stop_word(word) || is_role_word(word) || is_common_headline_word(word) {
                return;
            }
            if has_uppercase(word) || word.chars().count() >= 3 {
                self.insert_term(word, None, false);
            }
            self.collect_hyphenated_brand_parts(word);
        } else if has_uppercase(&cleaned) {
            self.add_term(&cleaned);
        }
    }

    fn collect_hyphenated_brand_parts(&mut self, word: &str) {
        if !word.contains('-') {
            return;
        }
        for part in word.split('-') {
            let trimmed = part.trim();
            if trimmed.chars().all(char::is_alphabetic) && is_standalone_lowercase_term(trimmed) {
                self.insert_term(trimmed, None, false);
            }
        }
    }

    fn collect_tag(&mut self, tag: &str) {
        let trimmed = clean_entity_edges(tag);
        if trimmed.is_empty() || looks_like_url_or_noise(&trimmed) {
            return;
        }
        let words: Vec<&str> = trimmed.split_whitespace().collect();
        if words.is_empty() || words.len() > MAX_TERM_WORDS {
            return;
        }
        // Only keep tags that explicitly carry proper-noun capitalization or acronyms,
        // skipping generic lowercase SEO tags like "news", "trending", "hollywood".
        let has_entity_casing = words.iter().all(|word| {
            starts_with_uppercase(word)
                || is_acronym(word)
                || is_camel_case(word)
                || is_connector_word(word)
        }) && words.iter().any(|word| !is_connector_word(word));
        if has_entity_casing {
            self.add_term(&trimmed);
            return;
        }
        if words.len() == 2
            && is_region_or_language_marker(words[1])
            && is_lowercase_brand_word(words[0])
        {
            self.insert_term(words[0], None, false);
            self.insert_term(&trimmed, None, false);
        }
    }

    fn collect_prose(&mut self, text: &str, style: ProseStyle) {
        for quoted in extract_quoted_spans(text) {
            let word_count = quoted.split_whitespace().count();
            if (1..=MAX_TERM_WORDS).contains(&word_count) {
                self.add_term(&quoted);
            } else if word_count > MAX_TERM_WORDS {
                self.add_phrase(&quoted);
            }
            self.collect_entities_from_sentences(&quoted, ProseStyle::Title);
        }
        self.collect_entities_from_sentences(text, style);
    }

    fn collect_entities_from_sentences(&mut self, text: &str, style: ProseStyle) {
        for clause in split_clauses(text) {
            let tokens: Vec<ClauseToken<'_>> = clause
                .split_whitespace()
                .filter_map(ClauseToken::parse)
                .collect();
            if tokens.is_empty() {
                continue;
            }
            let title_case_heavy = matches!(style, ProseStyle::Title) && looks_title_cased(&tokens);
            let all_caps_heavy = looks_all_caps_clause(&tokens);
            let mut run: Vec<&ClauseToken<'_>> = Vec::new();
            let mut run_started_at_clause_start = false;
            for (index, token) in tokens.iter().enumerate() {
                let at_start = index == 0;
                if token.is_entity_candidate(at_start, title_case_heavy, all_caps_heavy) {
                    if run.is_empty() {
                        run_started_at_clause_start = at_start;
                    }
                    run.push(token);
                } else {
                    self.flush_run(&mut run, run_started_at_clause_start);
                    run_started_at_clause_start = false;
                }
                if token.ends_phrase {
                    self.flush_run(&mut run, run_started_at_clause_start);
                    run_started_at_clause_start = false;
                }
            }
            self.flush_run(&mut run, run_started_at_clause_start);
        }
    }

    fn flush_run(&mut self, run: &mut Vec<&ClauseToken<'_>>, started_at_clause_start: bool) {
        if run.is_empty() {
            return;
        }
        let lone_clause_start = started_at_clause_start && run.len() == 1;
        // Split capitalized runs around role/title tokens ("Nvidia CEO Jensen Huang") and
        // Title-Case <-> ALL-CAPS transitions ("Jensen Huang NVIDIA GTC") so each entity stays clean.
        let mut sub_run: Vec<&ClauseToken<'_>> = Vec::new();
        for token in run.iter() {
            if is_role_word(token.core) {
                self.emit_sub_run(&sub_run, lone_clause_start);
                sub_run.clear();
                continue;
            }
            if let Some(prev) = sub_run.last()
                && is_acronym(prev.core) != is_acronym(token.core)
            {
                self.emit_sub_run(&sub_run, lone_clause_start);
                sub_run.clear();
            }
            sub_run.push(token);
        }
        self.emit_sub_run(&sub_run, lone_clause_start);
        run.clear();
    }

    fn emit_sub_run(&mut self, tokens: &[&ClauseToken<'_>], at_clause_start: bool) {
        if tokens.is_empty() {
            return;
        }
        // Trim leading/trailing stop words that only got capitalized in Title Case headlines.
        let mut start = 0;
        let mut end = tokens.len();
        while start < end && is_stop_word(tokens[start].core) {
            start += 1;
        }
        while end > start && is_stop_word(tokens[end - 1].core) {
            end -= 1;
        }
        let slice = &tokens[start..end];
        if slice.is_empty() {
            return;
        }
        if slice.len() == 1 {
            let word = slice[0].core;
            if at_clause_start && !is_acronym(word) && !is_camel_case(word) && !has_digit(word) {
                return;
            }
            self.add_term(word);
            return;
        }
        if slice.len() == 2 && slice.iter().all(|token| is_acronym(token.core)) {
            for token in slice {
                self.add_term(token.core);
            }
            return;
        }
        let joined = slice
            .iter()
            .map(|token| token.core)
            .collect::<Vec<_>>()
            .join(" ");
        self.add_term(&joined);
    }

    fn finish(self) -> TranscriptionHints {
        TranscriptionHints {
            terms: self.terms,
            phrases: self.phrases,
        }
    }
}

struct ClauseToken<'a> {
    core: &'a str,
    ends_phrase: bool,
}

impl<'a> ClauseToken<'a> {
    fn parse(raw: &'a str) -> Option<Self> {
        if looks_like_url_or_noise(raw) {
            return None;
        }
        let trimmed = raw.trim_matches(|ch: char| {
            matches!(
                ch,
                '"' | '\'' | '‘' | '’' | '“' | '”' | '(' | ')' | '[' | ']' | '{' | '}' | '«' | '»'
            )
        });
        let ends_phrase = trimmed.ends_with([',', ';', ':', '.', '!', '?']);
        let core = trimmed
            .trim_end_matches([',', ';', ':', '.', '!', '?', '\'', '’'])
            .trim_start_matches(['#', '@']);
        let core = strip_possessive(core);
        if core.is_empty() || !core.chars().any(char::is_alphanumeric) {
            return None;
        }
        Some(Self { core, ends_phrase })
    }

    fn is_entity_candidate(
        &self,
        at_start: bool,
        title_case_heavy: bool,
        all_caps_heavy: bool,
    ) -> bool {
        if is_camel_case(self.core) {
            return !is_stop_word(self.core);
        }
        if is_acronym(self.core) {
            return !all_caps_heavy && !is_stop_word(self.core);
        }
        if has_digit(self.core) && has_uppercase(self.core) {
            return true;
        }
        if !starts_with_uppercase(self.core) {
            return false;
        }
        if all_caps_heavy && is_all_caps_word(self.core) {
            return false;
        }
        if is_role_word(self.core) {
            return true;
        }
        if is_stop_word(self.core) {
            return false;
        }
        if title_case_heavy && is_common_headline_word(self.core) {
            return false;
        }
        if at_start && is_common_headline_word(self.core) {
            return false;
        }
        true
    }
}

fn clean_description_lead(description: &str) -> String {
    let mut out = String::new();
    let mut out_chars = 0usize;
    for line in description.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !out.is_empty() {
                if out_chars >= MAX_DESCRIPTION_CHARS {
                    break;
                }
                out.push('\n');
                out_chars += 1;
            }
            continue;
        }
        if is_boilerplate_line(trimmed) {
            if !out.is_empty() {
                break;
            }
            continue;
        }
        let cleaned = strip_leading_timestamp(trimmed);
        if cleaned.is_empty() || looks_like_url_or_noise(cleaned) {
            continue;
        }
        if !out.is_empty() && !out.ends_with('\n') {
            if out_chars >= MAX_DESCRIPTION_CHARS {
                break;
            }
            out.push(' ');
            out_chars += 1;
        }
        let remaining = MAX_DESCRIPTION_CHARS.saturating_sub(out_chars);
        if remaining == 0 {
            break;
        }
        let cleaned_chars = cleaned.chars().count();
        if cleaned_chars <= remaining {
            out.push_str(cleaned);
            out_chars += cleaned_chars;
        } else {
            out.extend(cleaned.chars().take(remaining));
            break;
        }
    }
    out.trim().to_owned()
}

fn is_boilerplate_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.contains("http://") || lower.contains("https://") || lower.contains("www.") {
        return true;
    }
    if lower.starts_with('#') {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "more from ",
        "exclusives from",
        "subscribe",
        "follow us",
        "follow ",
        "watch more",
        "connect with",
        "check out",
        "sponsored by",
        "use code",
        "link in ",
        "join us",
        "copyright",
        "disclaimer",
        "credits:",
        "music:",
    ];
    PREFIXES.iter().any(|prefix| lower.starts_with(prefix))
}

fn strip_leading_timestamp(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut colons = 0;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b':') {
        if bytes[i] == b':' {
            colons += 1;
        }
        i += 1;
    }
    if colons > 0 && i < bytes.len() && bytes[i].is_ascii_whitespace() {
        line[i..].trim_start_matches(|ch: char| ch.is_whitespace() || ch == '-' || ch == '–')
    } else {
        line
    }
}

fn extract_quoted_spans(text: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut results = Vec::new();
    let mut idx = 0;
    while idx < chars.len() {
        let (byte_pos, ch) = chars[idx];
        let closing = match ch {
            '"' => Some('"'),
            '“' => Some('”'),
            '‘' => Some('’'),
            '\'' if is_opening_single_quote(&chars, idx) => Some('\''),
            _ => None,
        };
        let Some(close_ch) = closing else {
            idx += 1;
            continue;
        };
        let start_byte = byte_pos + ch.len_utf8();
        let mut end = idx + 1;
        let mut found = None;
        while end < chars.len() {
            let (end_byte, candidate) = chars[end];
            if candidate == close_ch
                && (!matches!(close_ch, '\'' | '’') || is_closing_single_quote(&chars, end))
            {
                found = Some((end, end_byte));
                break;
            }
            if candidate == '\n' {
                break;
            }
            end += 1;
        }
        if let Some((close_idx, end_byte)) = found {
            let snippet = clean_phrase_edges(&text[start_byte..end_byte]);
            if !snippet.is_empty() && !looks_like_url_or_noise(&snippet) {
                results.push(snippet);
            }
            idx = close_idx + 1;
        } else {
            idx += 1;
        }
    }
    results
}

fn is_opening_single_quote(chars: &[(usize, char)], idx: usize) -> bool {
    let prev_ok = idx == 0 || !chars[idx - 1].1.is_alphanumeric();
    let next_ok = chars.get(idx + 1).is_some_and(|(_, ch)| ch.is_alphanumeric());
    prev_ok && next_ok
}

fn is_closing_single_quote(chars: &[(usize, char)], idx: usize) -> bool {
    let prev_ok = idx > 0 && !chars[idx - 1].1.is_whitespace();
    let next_ok = chars
        .get(idx + 1)
        .is_none_or(|(_, ch)| !ch.is_alphanumeric());
    prev_ok && next_ok
}

fn is_clause_separator(ch: char) -> bool {
    matches!(
        ch,
        '\n' | '|'
            | '?'
            | '!'
            | '\u{3010}'
            | '\u{3011}'
            | '\u{300C}'
            | '\u{300D}'
            | '\u{300E}'
            | '\u{300F}'
            | '\u{3014}'
            | '\u{3015}'
            | '\u{300A}'
            | '\u{300B}'
            | '\u{3008}'
            | '\u{3009}'
            | '\u{FF08}'
            | '\u{FF09}'
            | '\u{FF3B}'
            | '\u{FF3D}'
            | '\u{FF01}'
            | '\u{FF1F}'
            | '\u{3002}'
            | '\u{FF5C}'
            | '\u{FF0F}'
            | '\u{25BC}'
    )
}

fn split_clauses(text: &str) -> Vec<&str> {
    let mut clauses = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    for (i, ch) in text.char_indices() {
        let is_split = is_clause_separator(ch)
            || (ch == ':'
                && bytes
                    .get(i + 1)
                    .is_none_or(|next| next.is_ascii_whitespace()))
            || (ch == '.'
                && bytes
                    .get(i + 1)
                    .is_some_and(|next| next.is_ascii_whitespace())
                && !is_abbreviation_dot(text, i));
        if is_split {
            let slice = text[start..i].trim();
            if !slice.is_empty() {
                clauses.push(slice);
            }
            start = i + ch.len_utf8();
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        clauses.push(tail);
    }
    clauses
}

fn is_abbreviation_dot(text: &str, dot_pos: usize) -> bool {
    let before = &text[..dot_pos];
    let token = before
        .rsplit(|ch: char| ch.is_whitespace() || ch == '(' || ch == '"' || ch == '\'')
        .next()
        .unwrap_or("");
    let lower = token.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "mr" | "mrs" | "ms" | "dr" | "prof" | "sr" | "jr" | "st" | "u.s" | "u.k" | "vs" | "rep" | "sen"
    ) || (token.len() == 1 && token.chars().all(|ch| ch.is_ascii_uppercase()))
}

fn normalize_filename(filename: &str) -> String {
    let stem = filename
        .rsplit_once('.')
        .map_or(filename, |(stem, _)| stem);
    let mut out = String::with_capacity(stem.len() + 8);
    for ch in stem.chars() {
        match ch {
            '_' | '.' => out.push(' '),
            '-' => out.push_str(" | "),
            other => out.push(other),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_entity_edges(text: &str) -> String {
    text.trim()
        .trim_matches(|ch: char| {
            is_clause_separator(ch)
                || matches!(
                    ch,
                    '"' | '\''
                        | '‘'
                        | '’'
                        | '“'
                        | '”'
                        | ','
                        | '.'
                        | ';'
                        | ':'
                        | '!'
                        | '?'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                )
        })
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean_phrase_edges(text: &str) -> String {
    text.trim()
        .trim_matches(|ch: char| {
            matches!(ch, '"' | '\'' | '‘' | '’' | '“' | '”' | ',' | ';' | ':')
        })
        .trim_end_matches('.')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn looks_like_url_or_noise(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("www.")
        || lower.contains(".com/")
        || lower.contains(".org/")
}

fn split_channel_label(label: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_part in label.split(['|', '/']) {
        let mut current = Vec::new();
        for token in raw_part.split_whitespace() {
            let normalized = token.trim_end_matches('.').to_ascii_lowercase();
            if matches!(normalized.as_str(), "ch" | "channel" | "-") {
                if !current.is_empty() {
                    out.push(current.join(" "));
                    current.clear();
                }
            } else {
                current.push(token);
            }
        }
        if !current.is_empty() {
            out.push(current.join(" "));
        }
    }
    out
}

fn is_region_or_language_marker(word: &str) -> bool {
    matches!(
        word,
        "EN" | "JP" | "ID" | "KR" | "CN" | "TW" | "US" | "UK" | "English" | "Japanese"
    )
}

fn is_standalone_lowercase_term(word: &str) -> bool {
    word.chars().count() >= 4
        && !is_stop_word(word)
        && !is_role_word(word)
        && !is_common_headline_word(word)
}

fn is_lowercase_brand_word(word: &str) -> bool {
    word.chars().all(|ch| ch.is_ascii_lowercase()) && is_standalone_lowercase_term(word)
}

fn looks_all_caps_clause(tokens: &[ClauseToken<'_>]) -> bool {
    let mut eligible = 0usize;
    let mut all_caps = 0usize;
    for token in tokens {
        let alpha_count = token.core.chars().filter(|ch| ch.is_alphabetic()).count();
        if alpha_count >= 2 {
            eligible += 1;
            if is_all_caps_word(token.core) {
                all_caps += 1;
            }
        }
    }
    eligible >= 2 && all_caps * 4 >= eligible * 3
}

fn is_all_caps_word(word: &str) -> bool {
    let mut count = 0usize;
    for ch in word.chars().filter(|ch| ch.is_alphabetic()) {
        if !ch.is_uppercase() {
            return false;
        }
        count += 1;
    }
    count >= 2
}

fn looks_title_cased(tokens: &[ClauseToken<'_>]) -> bool {
    if tokens.len() < 4 {
        return false;
    }
    let capitalized = tokens
        .iter()
        .filter(|token| starts_with_uppercase(token.core))
        .count();
    capitalized * 4 >= tokens.len() * 3
}

fn starts_with_uppercase(word: &str) -> bool {
    word.chars().next().is_some_and(char::is_uppercase)
}

fn has_uppercase(word: &str) -> bool {
    word.chars().any(char::is_uppercase)
}

fn has_digit(word: &str) -> bool {
    word.chars().any(|ch| ch.is_ascii_digit())
}

fn is_acronym(word: &str) -> bool {
    let mut count = 0usize;
    for ch in word.chars().filter(|ch| ch.is_alphabetic()) {
        if !ch.is_uppercase() {
            return false;
        }
        count += 1;
    }
    (2..=8).contains(&count)
}

fn is_camel_case(word: &str) -> bool {
    if contains_cjk(word) {
        return false;
    }
    let mut saw_lower = false;
    let mut leading_upper = 0usize;
    let mut saw_non_upper = false;
    for ch in word.chars() {
        if ch.is_lowercase() {
            if leading_upper >= 2 && !saw_non_upper {
                return true;
            }
            saw_lower = true;
            saw_non_upper = true;
        } else if ch.is_uppercase() {
            if saw_lower {
                return true;
            }
            if !saw_non_upper {
                leading_upper += 1;
            }
        } else {
            saw_non_upper = true;
        }
    }
    false
}

fn contains_cjk(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            ch as u32,
            0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
        )
    })
}

fn strip_user_context_line_noise(line: &str) -> String {
    let stripped = strip_leading_timestamp(
        line.trim_start_matches(['#', '>', '-', '*', '•', '–', '—'])
            .trim_start(),
    );
    let mut out = String::with_capacity(stripped.len());
    for word in stripped.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("www.")
            || (word.contains('@') && word.contains('.'))
        {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn looks_like_glossary_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 72 {
        return false;
    }
    if trimmed.ends_with(['.', '?', '!', '。', '？', '！']) {
        return false;
    }
    let word_count = trimmed.split_whitespace().count();
    word_count <= 8 || trimmed.contains([',', '、', '，', ';', '；', '|'])
}

fn split_glossary_items(line: &str) -> Vec<&str> {
    line.split([',', '、', '，', ';', '；', '|'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect()
}

fn user_term_priority(term: &str, count: usize) -> i32 {
    let mut score = 0i32;
    let words: Vec<&str> = term.split_whitespace().collect();
    if is_camel_case(term) || term.contains('.') || (has_digit(term) && has_uppercase(term)) {
        score += 32;
    } else if words.len() >= 2 {
        score += 22;
    } else if is_acronym(term) || contains_cjk(term) {
        score += 18;
    } else {
        score += 14;
    }
    score += ((count.saturating_sub(1)).min(3) as i32) * 4;
    if is_very_common_entity(term) {
        score -= 20;
    }
    score
}

fn is_very_common_entity(term: &str) -> bool {
    matches!(
        term.to_ascii_lowercase().as_str(),
        "monday"
            | "tuesday"
            | "wednesday"
            | "thursday"
            | "friday"
            | "saturday"
            | "sunday"
            | "january"
            | "february"
            | "march"
            | "april"
            | "may"
            | "june"
            | "july"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
            | "apple"
            | "google"
            | "microsoft"
            | "meta"
            | "amazon"
            | "windows"
            | "linux"
            | "iphone"
            | "android"
            | "youtube"
            | "united states"
            | "russia"
            | "britain"
            | "india"
            | "china"
            | "japan"
            | "poland"
            | "south korea"
            | "europe"
            | "supreme court"
            | "prime minister"
            | "financial times"
            | "reuters"
            | "the register"
            | "the next web"
            | "show notes"
    )
}

fn is_worthy_single_word(word: &str) -> bool {
    if is_stop_word(word) || is_role_word(word) {
        return false;
    }
    if is_acronym(word) || is_camel_case(word) || (has_digit(word) && has_uppercase(word)) {
        return true;
    }
    starts_with_uppercase(word) && word.chars().count() >= 3 && !is_common_headline_word(word)
}

fn casing_score(text: &str) -> u8 {
    let has_upper = text.chars().any(char::is_uppercase);
    let has_lower = text.chars().any(char::is_lowercase);
    if is_camel_case(text) {
        3
    } else if has_upper && !has_lower {
        2
    } else if has_upper {
        1
    } else {
        0
    }
}

fn is_connector_word(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "of" | "the" | "and" | "in" | "on" | "at" | "to" | "for" | "with" | "by" | "de" | "la"
    )
}

fn is_role_word(word: &str) -> bool {
    let normalized = word.trim_end_matches('.').to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "ceo"
            | "cto"
            | "cfo"
            | "coo"
            | "cio"
            | "president"
            | "senator"
            | "sen"
            | "governor"
            | "gov"
            | "rep"
            | "representative"
            | "congressman"
            | "congresswoman"
            | "secretary"
            | "minister"
            | "director"
            | "chairman"
            | "chairwoman"
            | "founder"
            | "cofounder"
            | "co-founder"
            | "professor"
            | "prof"
            | "doctor"
            | "dr"
            | "mr"
            | "mrs"
            | "ms"
            | "miss"
            | "judge"
            | "mayor"
            | "us"
            | "u.s"
            | "uk"
            | "u.k"
    )
}

fn is_stop_word(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    let normalized = if lower.contains('\u{2019}') {
        std::borrow::Cow::Owned(lower.replace('\u{2019}', "'"))
    } else {
        std::borrow::Cow::Borrowed(lower.as_str())
    };
    matches!(
        normalized.as_ref(),
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "but"
            | "if"
            | "in"
            | "on"
            | "at"
            | "to"
            | "for"
            | "of"
            | "with"
            | "by"
            | "from"
            | "as"
            | "is"
            | "am"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "being"
            | "have"
            | "has"
            | "had"
            | "do"
            | "does"
            | "did"
            | "will"
            | "would"
            | "should"
            | "could"
            | "can"
            | "may"
            | "might"
            | "must"
            | "not"
            | "no"
            | "yes"
            | "this"
            | "that"
            | "these"
            | "those"
            | "it"
            | "its"
            | "he"
            | "she"
            | "they"
            | "we"
            | "you"
            | "i"
            | "i'm"
            | "i've"
            | "i'll"
            | "i'd"
            | "it's"
            | "he's"
            | "she's"
            | "we're"
            | "you're"
            | "they're"
            | "that's"
            | "there's"
            | "here's"
            | "what's"
            | "who's"
            | "let's"
            | "don't"
            | "doesn't"
            | "didn't"
            | "can't"
            | "couldn't"
            | "won't"
            | "wouldn't"
            | "shouldn't"
            | "isn't"
            | "aren't"
            | "wasn't"
            | "weren't"
            | "haven't"
            | "hasn't"
            | "hadn't"
            | "my"
            | "your"
            | "his"
            | "her"
            | "our"
            | "their"
            | "what"
            | "which"
            | "who"
            | "whom"
            | "when"
            | "where"
            | "why"
            | "how"
            | "all"
            | "any"
            | "both"
            | "each"
            | "more"
            | "most"
            | "other"
            | "some"
            | "such"
            | "into"
            | "over"
            | "after"
            | "before"
            | "between"
            | "during"
            | "about"
            | "against"
            | "through"
            | "under"
            | "again"
            | "then"
            | "once"
            | "here"
            | "there"
            | "so"
            | "than"
            | "too"
            | "very"
            | "just"
            | "also"
            | "now"
            | "only"
            | "new"
            | "live"
            | "full"
            | "official"
            | "video"
            | "audio"
            | "clip"
            | "episode"
            | "part"
            | "hd"
            | "4k"
    )
}

fn is_common_headline_word(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "makes"
            | "make"
            | "made"
            | "surprise"
            | "return"
            | "returns"
            | "people"
            | "really"
            | "high"
            | "low"
            | "expectations"
            | "resilience"
            | "watch"
            | "listen"
            | "interview"
            | "speech"
            | "talk"
            | "keynote"
            | "show"
            | "news"
            | "breaking"
            | "exclusive"
            | "update"
            | "today"
            | "tonight"
            | "best"
            | "worst"
            | "first"
            | "last"
            | "great"
            | "big"
            | "real"
            | "world"
            | "time"
            | "year"
            | "years"
            | "day"
            | "days"
            | "life"
            | "story"
            | "secret"
            | "truth"
            | "says"
            | "said"
            | "talks"
            | "explains"
            | "reveals"
            | "shares"
            | "discusses"
            | "recording"
            | "untitled"
            | "track"
            | "file"
            | "concert"
            | "attracts"
            | "million"
            | "players"
    )
}

fn split_ocr_segments(line: &str) -> Vec<String> {
    line.split(['|', '•', '·', '—', '–', '©', '™', '®'])
        .map(|part| part.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|part| !part.is_empty())
        .collect()
}

fn clean_ocr_segment(segment: &str) -> String {
    // Separate fused honorifics like "MR.JENSEN" -> "MR. JENSEN" and drop leading honorifics.
    let mut expanded = String::with_capacity(segment.len() + 4);
    let chars: Vec<char> = segment.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        expanded.push(ch);
        if ch == '.'
            && idx > 0
            && chars[idx - 1].is_ascii_alphabetic()
            && chars.get(idx + 1).is_some_and(char::is_ascii_alphabetic)
        {
            expanded.push(' ');
        }
    }
    let words: Vec<&str> = expanded
        .split_whitespace()
        .filter(|word| !is_ocr_honorific(word))
        .collect();
    words.join(" ")
}

fn is_ocr_honorific(word: &str) -> bool {
    let trimmed = word.trim_end_matches('.');
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "mr" | "mrs" | "ms" | "miss" | "dr" | "prof" | "sen" | "rep"
    )
}

fn is_clean_ocr_term(term: &str) -> bool {
    if term.chars().count() < 3 {
        return false;
    }
    let words: Vec<&str> = term.split_whitespace().collect();
    if words.is_empty() {
        return false;
    }
    // Reject repeated-word watermark artifacts like "ET ET ET".
    if words.len() >= 2
        && words
            .iter()
            .all(|word| word.eq_ignore_ascii_case(words[0]))
    {
        return false;
    }
    words.iter().all(|word| is_clean_ocr_word(word))
}

fn is_clean_ocr_word(word: &str) -> bool {
    if word.chars().any(|ch| {
        matches!(
            ch,
            '\\' | '/' | '^' | '~' | '{' | '}' | '[' | ']' | '<' | '>' | '_' | '=' | '+' | '*' | '@' | '#'
        )
    }) {
        return false;
    }
    let alpha: Vec<char> = word.chars().filter(|ch| ch.is_alphabetic()).collect();
    if alpha.is_empty() {
        return false;
    }
    // Reject garbled OCR glyphs with non-ASCII diacritics mixed with ASCII or weird casing
    // like "CuSPAN" (lowercase before multiple uppercase) or "qGPt" (lowercase start + uppercase).
    let has_ascii = alpha.iter().any(char::is_ascii_alphabetic);
    let has_non_ascii = alpha.iter().any(|ch| !ch.is_ascii_alphabetic());
    if has_ascii && has_non_ascii {
        return false;
    }
    if alpha.len() >= 3 && alpha[0].is_ascii_lowercase() && alpha[1..].iter().any(|c| c.is_ascii_uppercase()) {
        return false;
    }
    if alpha.len() >= 4
        && alpha[0].is_ascii_uppercase()
        && alpha[1].is_ascii_lowercase()
        && alpha[2..].iter().filter(|c| c.is_ascii_uppercase()).count() >= 2
    {
        return false;
    }
    true
}

fn looks_like_ocr_noise(segment: &str) -> bool {
    if segment.chars().count() < 3 || looks_like_url_or_noise(segment) {
        return true;
    }
    if segment.contains('\\') {
        return true;
    }
    let words: Vec<&str> = segment.split_whitespace().collect();
    if words.is_empty() {
        return true;
    }
    // Reject spaced single-letter OCR artifacts such as "S N L" or "E T".
    if words.len() >= 2 && words.iter().all(|word| word.chars().count() == 1) {
        return true;
    }
    // Reject timestamps or mostly-numeric overlays like "12:34" or "2026-12-10".
    let alpha = segment.chars().filter(|ch| ch.is_alphabetic()).count();
    if alpha < 2 {
        return true;
    }
    const PROMO_TRIGGERS: &[&str] = &[
        "subscribe",
        "subscribed",
        "courtesy",
        "follow",
        "unsubscribe",
    ];
    const PROMO_WORDS: &[&str] = &[
        "subscribe",
        "subscribed",
        "like",
        "share",
        "follow",
        "watch",
        "live",
        "breaking",
        "exclusive",
        "courtesy",
        "credit",
        "photo",
        "video",
        "replay",
        "hd",
        "now",
        "us",
        "here",
        "more",
        "news",
    ];
    let lowers: Vec<String> = words
        .iter()
        .map(|word| {
            word.trim_matches(|ch: char| !ch.is_alphanumeric())
                .to_ascii_lowercase()
        })
        .collect();
    if lowers.len() <= 4 && lowers.iter().any(|w| PROMO_TRIGGERS.contains(&w.as_str())) {
        return true;
    }
    lowers.iter().all(|lower| {
        lower.is_empty()
            || lower.chars().all(|ch| ch.is_ascii_digit())
            || PROMO_WORDS.contains(&lower.as_str())
    })
}

fn normalize_ocr_all_caps(segment: &str) -> String {
    let mut total = 0usize;
    let mut upper = 0usize;
    for ch in segment.chars().filter(|ch| ch.is_alphabetic()) {
        total += 1;
        if ch.is_uppercase() {
            upper += 1;
        }
    }
    if total == 0 || upper * 100 < total * 80 {
        return segment.to_owned();
    }

    segment
        .split_whitespace()
        .map(title_case_ocr_word)
        .collect::<Vec<_>>()
        .join(" ")
}

fn title_case_ocr_word(word: &str) -> String {
    // Preserve short acronyms (<= 3 letters like SNL, CEO, GPU, NBC) and alphanumeric codes (8H, MI6).
    let has_digit = word.chars().any(|ch| ch.is_ascii_digit());
    let alpha_len = word.chars().filter(|ch| ch.is_alphabetic()).count();
    if has_digit || alpha_len <= 3 {
        return word.to_owned();
    }
    if let Some(rest) = word.strip_prefix("Mc")
        && !rest.is_empty()
        && rest.chars().all(|ch| !ch.is_alphabetic() || ch.is_uppercase())
    {
        return format!("Mc{}", title_case_letters(rest));
    }
    let all_upper = word
        .chars()
        .filter(|ch| ch.is_alphabetic())
        .all(char::is_uppercase);
    if all_upper {
        title_case_letters(word)
    } else {
        word.to_owned()
    }
}

fn title_case_letters(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut seen_alpha = false;
    for ch in word.chars() {
        if ch.is_alphabetic() {
            if !seen_alpha {
                out.extend(ch.to_uppercase());
                seen_alpha = true;
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_entities_and_catchphrase_from_snl_youtube_metadata() {
        let tags = vec![
            "Entertainment Tonight".into(),
            "celebrity".into(),
            "hollywood".into(),
            "news".into(),
            "Saturday Night Live".into(),
            "Kate McKinnon".into(),
            "Bowen Yang".into(),
            "SNL".into(),
        ];
        let desc = "Kate McKinnon and Bowen Yang make surprise returns to 'Saturday Night Live,' \
            with the actress reprising her memorable role as US Senator Elizabeth Warren, \
            to grill Bowen as Nvidia CEO Jensen Huang. During her appearance, Kate also breaks \
            the 'SNL' record for the most times opening the show with the signature line, \
            'Live from New York it's Saturday Night,' which was previously held by former cast \
            member and current announcer Darrell Hammond.\n\n\
            More from Entertainment Tonight: https://www.youtube.com/channel/UC123\n\n\
            Exclusives from #EntertainmentTonight :\nhttps://www.youtube.com/playlist?list=PL123";

        let hints = TranscriptionHints::from_metadata(&MediaMetadata {
            title: Some("SNL: Kate McKinnon Makes Surprise Return With Bowen Yang"),
            channel: Some("Entertainment Tonight"),
            tags: &tags,
            chapters: &[],
            description: Some(desc),
            filename: None,
        });

        assert!(hints.terms.contains(&"SNL".to_owned()));
        assert!(hints.terms.contains(&"Kate McKinnon".to_owned()));
        assert!(hints.terms.contains(&"Bowen Yang".to_owned()));
        assert!(hints.terms.contains(&"Saturday Night Live".to_owned()));
        assert!(hints.terms.contains(&"Elizabeth Warren".to_owned()));
        assert!(hints.terms.contains(&"Nvidia".to_owned()));
        assert!(hints.terms.contains(&"Jensen Huang".to_owned()));
        assert!(hints.terms.contains(&"Darrell Hammond".to_owned()));
        assert!(!hints.terms.iter().any(|term| term.eq_ignore_ascii_case("news")));
        assert!(!hints.terms.iter().any(|term| term.contains("http")));
        assert!(
            hints
                .phrases
                .contains(&"Live from New York it's Saturday Night".to_owned())
        );
    }

    #[test]
    fn extracts_entities_from_local_filename_and_ignores_generic_names() {
        let good = TranscriptionHints::from_metadata(&MediaMetadata {
            filename: Some("Jensen_Huang-NVIDIA_GTC_2026_Keynote.mp4"),
            ..Default::default()
        });
        assert!(good.terms.contains(&"Jensen Huang".to_owned()));
        assert!(good.terms.contains(&"NVIDIA".to_owned()));
        assert!(good.terms.contains(&"GTC".to_owned()));

        let generic = TranscriptionHints::from_metadata(&MediaMetadata {
            filename: Some("recording_01.mp3"),
            ..Default::default()
        });
        assert!(generic.is_empty());
    }

    #[test]
    fn splits_role_words_between_company_and_person_names() {
        let hints = TranscriptionHints::from_metadata(&MediaMetadata {
            title: Some("Nvidia CEO Jensen Huang: People with really high expectations have very low resilience"),
            ..Default::default()
        });
        assert!(hints.terms.contains(&"Nvidia".to_owned()));
        assert!(hints.terms.contains(&"Jensen Huang".to_owned()));
        assert!(!hints.terms.iter().any(|term| term.contains("CEO")));
    }

    #[test]
    fn merges_ocr_lower_thirds_and_filters_screen_noise() {
        let mut hints = TranscriptionHints::default();
        let lines = vec![
            "JENSEN HUANG | NVIDIA CEO".to_owned(),
            "KATE McKINNON · STUDIO 8H".to_owned(),
            "SUBSCRIBE NOW · LIVE 12:34".to_owned(),
            "S N L".to_owned(),
            "COURTESY: NBC".to_owned(),
            "MR.JENSEN".to_owned(),
            "CuSPAN".to_owned(),
            "MS.\\NÄRREN".to_owned(),
            "qGPt".to_owned(),
            "ET ET ET".to_owned(),
            "Stanford Graduate School of Business".to_owned(),
        ];
        let added = hints.merge_ocr_lines(&lines);
        assert!(added.contains(&"Jensen Huang".to_owned()));
        assert!(added.contains(&"Nvidia".to_owned()));
        assert!(added.contains(&"Kate McKinnon".to_owned()));
        assert!(added.contains(&"Studio 8H".to_owned()));
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("subscribe")));
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("live")));
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("courtesy")));
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("cuspan")));
        assert!(!hints.terms.iter().any(|t| t.contains('\\')));
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("qgpt")));
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("et et et")));
    }

    #[test]
    fn filters_sentence_initial_common_words_and_preserves_metadata_over_garbled_ocr_and_curly_apostrophes() {
        let desc = "Recently, engineers discussed architecture. However, analysts disagreed. \
            Earlier, guests praised ‘Live from New York it’s Saturday Night,’ in Midtown.";
        let tags = vec!["Nvidia".to_owned()];
        let mut hints = TranscriptionHints::from_metadata(&MediaMetadata {
            title: Some("Nvidia CEO Jensen Huang Keynote"),
            tags: &tags,
            description: Some(desc),
            ..Default::default()
        });

        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("recently")));
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("however")));
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("earlier")));
        assert!(hints.terms.contains(&"Nvidia".to_owned()));
        assert!(
            hints
                .phrases
                .contains(&"Live from New York it’s Saturday Night".to_owned())
        );

        hints.merge_ocr_lines(&["nVIDIA".to_owned(), "cSPAN".to_owned()]);
        assert!(hints.terms.contains(&"Nvidia".to_owned()));
        assert!(!hints.terms.contains(&"nVIDIA".to_owned()));
        assert!(!hints.terms.contains(&"cSPAN".to_owned()));
    }

    #[test]
    fn clean_description_lead_counts_cjk_characters_rather_than_utf8_bytes() {
        let line = "語".repeat(500);
        let desc = format!("{line}\n{line}");
        let cleaned = clean_description_lead(&desc);
        assert_eq!(cleaned.chars().count(), 1001);
        assert!(cleaned.chars().count() <= MAX_DESCRIPTION_CHARS);

        let over_limit = "字".repeat(MAX_DESCRIPTION_CHARS + 200);
        assert_eq!(
            clean_description_lead(&over_limit).chars().count(),
            MAX_DESCRIPTION_CHARS
        );
    }

    #[test]
    fn extracts_channel_brand_and_strips_fullwidth_brackets_and_all_caps_shouting() {
        let tags = vec![
            "hololive".into(),
            "hololive production".into(),
            "COVER Corp".into(),
            "hololive English".into(),
            "hololive EN".into(),
            "holoEN".into(),
            "teaser".into(),
            "trailer".into(),
        ];
        let desc = "Sparkly and Sweet :D I'm ready to BALL!!! IRｙSのおめかしパーティーにご招待！！\n\n\
            STREAM MY NEW ORIGINAL MV My CAR IS IN DANGER ▼\n\
            https://youtu.be/example";

        let hints = TranscriptionHints::from_metadata(&MediaMetadata {
            title: Some("【NEW OUTFIT REVEAL】Dressing Up Real #FancyRyS 👗 おめかしタイムだ！"),
            channel: Some("IRyS Ch. hololive"),
            tags: &tags,
            chapters: &[],
            description: Some(desc),
            filename: None,
        });

        assert!(hints.terms.contains(&"FancyRyS".to_owned()), "terms={:?}", hints.terms);
        assert!(hints.terms.contains(&"IRyS".to_owned()), "terms={:?}", hints.terms);
        assert!(hints.terms.contains(&"hololive".to_owned()), "terms={:?}", hints.terms);
        assert!(!hints.terms.iter().any(|t| t.contains('【') || t.contains('】')), "terms={:?}", hints.terms);
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("outfit")), "terms={:?}", hints.terms);
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("stream")), "terms={:?}", hints.terms);
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("original")), "terms={:?}", hints.terms);
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("danger")), "terms={:?}", hints.terms);
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("i'm")), "terms={:?}", hints.terms);
        assert!(!hints.terms.iter().any(|t| t.eq_ignore_ascii_case("teaser")), "terms={:?}", hints.terms);
        assert!(!hints.terms.iter().any(|t| t.contains("パーティー")), "terms={:?}", hints.terms);
    }

    #[test]
    fn extracts_lowercase_brand_from_hyphenated_channel_and_user_glossary() {
        let from_channel = TranscriptionHints::from_metadata(&MediaMetadata {
            channel: Some("Mori Calliope Ch. hololive-EN"),
            ..Default::default()
        });
        assert!(from_channel.terms.contains(&"Mori Calliope".to_owned()));
        assert!(from_channel.terms.contains(&"hololive".to_owned()));

        let from_tags = TranscriptionHints::from_metadata(&MediaMetadata {
            tags: &["hololive English".into(), "hololive EN".into(), "news".into()],
            ..Default::default()
        });
        assert!(from_tags.terms.contains(&"hololive".to_owned()));
        assert!(!from_tags.terms.iter().any(|t| t.eq_ignore_ascii_case("news")));

        let mut manual = TranscriptionHints::default();
        let added = manual.merge_user_context("hololive, irys");
        assert!(added.iter().any(|t| t == "hololive"), "added={added:?}");
        assert!(added.iter().any(|t| t == "irys"), "added={added:?}");
    }
}
