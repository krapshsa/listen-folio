use super::{
    Message, Workspace,
    document::{self, WordSpan},
};
use crate::{
    app_dirs,
    i18n::{Locale, Text},
};
use anyhow::Result;
use gpui::Context;
use listenfolio_transcription::transcript::Word;
use std::{
    cmp::Reverse,
    collections::HashMap,
    fs, io,
    path::Path,
    sync::{Arc, OnceLock},
};
use url::Url;

mod download;
mod store;

pub(super) use store::PackIndex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DictionaryLanguage {
    English,
    TraditionalChinese,
    SimplifiedChinese,
    Japanese,
}

impl DictionaryLanguage {
    pub(super) const ALL: [Self; 4] = [
        Self::English,
        Self::TraditionalChinese,
        Self::SimplifiedChinese,
        Self::Japanese,
    ];

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::TraditionalChinese => "zh-Hant",
            Self::SimplifiedChinese => "zh-Hans",
            Self::Japanese => "ja",
        }
    }

    const fn default_for_locale(locale: Locale) -> Self {
        match locale {
            Locale::English => Self::English,
            Locale::TraditionalChinese => Self::TraditionalChinese,
            Locale::SimplifiedChinese => Self::SimplifiedChinese,
            Locale::Japanese => Self::Japanese,
        }
    }

    pub(super) const fn title(self) -> Text {
        match self {
            Self::English => Text::DictLangEnglish,
            Self::TraditionalChinese => Text::DictLangTraditionalChinese,
            Self::SimplifiedChinese => Text::DictLangSimplifiedChinese,
            Self::Japanese => Text::DictLangJapanese,
        }
    }

    pub(super) const fn hint(self) -> Text {
        match self {
            Self::English => Text::DictLangEnglishHint,
            Self::TraditionalChinese => Text::DictLangTraditionalChineseHint,
            Self::SimplifiedChinese => Text::DictLangSimplifiedChineseHint,
            Self::Japanese => Text::DictLangJapaneseHint,
        }
    }

    pub(super) const fn primary_pack(self) -> DictionaryPack {
        match self {
            Self::English => DictionaryPack::WordNet,
            Self::TraditionalChinese | Self::SimplifiedChinese => DictionaryPack::Ecdict,
            Self::Japanese => DictionaryPack::Ejdict,
        }
    }

    const fn fallback_pack(self) -> Option<DictionaryPack> {
        match self {
            Self::English => None,
            Self::TraditionalChinese | Self::SimplifiedChinese | Self::Japanese => {
                Some(DictionaryPack::WordNet)
            }
        }
    }

    pub(super) fn required_packs(self) -> impl Iterator<Item = DictionaryPack> {
        std::iter::once(self.primary_pack()).chain(self.fallback_pack())
    }

    pub(super) const fn online_dictionaries(self) -> &'static [OnlineDictionary] {
        match self {
            Self::English => ONLINE_ENGLISH,
            Self::TraditionalChinese => ONLINE_TRADITIONAL_CHINESE,
            Self::SimplifiedChinese => ONLINE_SIMPLIFIED_CHINESE,
            Self::Japanese => ONLINE_JAPANESE,
        }
    }

    pub(super) fn preferred(locale: Locale) -> Self {
        let fallback = Self::default_for_locale(locale);
        match app_dirs::config_dir().and_then(|dir| Self::load(&dir, fallback)) {
            Ok(language) => language,
            Err(error) => {
                log::warn!(target: "Settings", "Failed to read dictionary language preference: {error}");
                fallback
            }
        }
    }

    pub(super) fn save(self) -> io::Result<()> {
        self.save_to(&app_dirs::config_dir()?)
    }

    fn load(directory: &Path, fallback: Self) -> io::Result<Self> {
        match fs::read_to_string(directory.join("dictionary-language")) {
            Ok(saved) => Ok(Self::ALL
                .into_iter()
                .find(|language| language.id() == saved.trim())
                .unwrap_or(fallback)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(fallback),
            Err(error) => Err(error),
        }
    }

    fn save_to(self, directory: &Path) -> io::Result<()> {
        app_dirs::write_atomic(&directory.join("dictionary-language"), self.id().as_bytes())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum DictionaryPack {
    WordNet = 0,
    Ecdict = 1,
    Ejdict = 2,
}

impl DictionaryPack {
    pub(super) const ALL: [Self; 3] = [Self::WordNet, Self::Ecdict, Self::Ejdict];

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::WordNet => "wordnet",
            Self::Ecdict => "ecdict",
            Self::Ejdict => "ejdict",
        }
    }

    pub(super) const fn title(self) -> Text {
        match self {
            Self::WordNet => Text::DictPackWordNet,
            Self::Ecdict => Text::DictPackEcdict,
            Self::Ejdict => Text::DictPackEjdict,
        }
    }

    pub(super) const fn description(self) -> Text {
        match self {
            Self::WordNet => Text::DictPackWordNetDesc,
            Self::Ecdict => Text::DictPackEcdictDesc,
            Self::Ejdict => Text::DictPackEjdictDesc,
        }
    }

    pub(super) const fn size_label(self) -> &'static str {
        match self {
            Self::WordNet => "9.5 MB",
            Self::Ecdict => "22 MB",
            Self::Ejdict => "2 MB",
        }
    }

    pub(super) const fn license_label(self) -> &'static str {
        match self {
            Self::WordNet => "Open English WordNet 2025 · CC BY 4.0 / Princeton WordNet 3.1",
            Self::Ecdict => "ECDICT · MIT License",
            Self::Ejdict => "EJDict-hand · Public Domain (CC0)",
        }
    }

    pub(super) const fn has_forms_file(self) -> bool {
        matches!(self, Self::WordNet | Self::Ecdict)
    }

    pub(super) fn is_installed(self) -> bool {
        store::is_installed(self)
    }

    pub(super) fn load(self) -> Result<PackIndex> {
        PackIndex::load(self)
    }

    pub(super) fn download(self, progress: impl FnMut(PackProgress)) -> Result<()> {
        download::install(self, progress)
    }

    pub(super) fn remove(self) -> Result<()> {
        store::remove(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PackStatus {
    Checking,
    Missing,
    Downloading(u64, Option<u64>),
    Indexing,
    Ready,
    Failed,
}

impl PackStatus {
    pub(super) fn is_busy(self) -> bool {
        matches!(self, Self::Downloading(..) | Self::Indexing)
    }

    pub(super) fn is_ready(self) -> bool {
        matches!(self, Self::Ready)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum PackProgress {
    Downloading { downloaded: u64, total: Option<u64> },
    Indexing,
}

#[derive(Clone, Copy)]
enum Badge {
    Fixed(&'static str),
    Localized(Text),
}

#[derive(Clone, Copy)]
pub(super) struct OnlineDictionary {
    pub(super) id: &'static str,
    badge: Badge,
    pub(super) name: Text,
    url_template: &'static str,
}

impl OnlineDictionary {
    pub(super) fn badge(self, locale: Locale) -> &'static str {
        match self.badge {
            Badge::Fixed(text) => text,
            Badge::Localized(text) => locale.text(text),
        }
    }

    pub(super) fn url_for(self, term: &str) -> Option<Url> {
        render_url_template(self.url_template, term)
    }
}

const ONLINE_ENGLISH: &[OnlineDictionary] = &[
    OnlineDictionary {
        id: "cambridge-en",
        badge: Badge::Fixed("C"),
        name: Text::OnlineDictCambridge,
        url_template: "https://dictionary.cambridge.org/dictionary/english/{slug}",
    },
    OnlineDictionary {
        id: "oxford-en",
        badge: Badge::Fixed("O"),
        name: Text::OnlineDictOxford,
        url_template: "https://www.oxfordlearnersdictionaries.com/definition/english/{slug}",
    },
    OnlineDictionary {
        id: "merriam-webster",
        badge: Badge::Fixed("MW"),
        name: Text::OnlineDictMerriamWebster,
        url_template: "https://www.merriam-webster.com/dictionary/{word}",
    },
];

const ONLINE_TRADITIONAL_CHINESE: &[OnlineDictionary] = &[
    OnlineDictionary {
        id: "cambridge-zh-hant",
        badge: Badge::Fixed("C"),
        name: Text::OnlineDictCambridge,
        url_template: "https://dictionary.cambridge.org/dictionary/english-chinese-traditional/{slug}",
    },
    OnlineDictionary {
        id: "yahoo-tw",
        badge: Badge::Fixed("Y"),
        name: Text::OnlineDictYahooTw,
        url_template: "https://tw.dictionary.yahoo.com/dictionary?p={word}",
    },
    OnlineDictionary {
        id: "oxford-zh-hant",
        badge: Badge::Fixed("O"),
        name: Text::OnlineDictOxford,
        url_template: "https://www.oxfordlearnersdictionaries.com/definition/english/{slug}",
    },
];

const ONLINE_SIMPLIFIED_CHINESE: &[OnlineDictionary] = &[
    OnlineDictionary {
        id: "cambridge-zh-hans",
        badge: Badge::Fixed("C"),
        name: Text::OnlineDictCambridge,
        url_template: "https://dictionary.cambridge.org/dictionary/english-chinese-simplified/{slug}",
    },
    OnlineDictionary {
        id: "youdao",
        badge: Badge::Localized(Text::OnlineDictYoudaoBadge),
        name: Text::OnlineDictYoudao,
        url_template: "https://dict.youdao.com/search?q={word}",
    },
    OnlineDictionary {
        id: "oxford-zh-hans",
        badge: Badge::Fixed("O"),
        name: Text::OnlineDictOxford,
        url_template: "https://www.oxfordlearnersdictionaries.com/definition/english/{slug}",
    },
];

const ONLINE_JAPANESE: &[OnlineDictionary] = &[
    OnlineDictionary {
        id: "cambridge-ja",
        badge: Badge::Fixed("C"),
        name: Text::OnlineDictCambridge,
        url_template: "https://dictionary.cambridge.org/dictionary/english-japanese/{slug}",
    },
    OnlineDictionary {
        id: "weblio",
        badge: Badge::Fixed("W"),
        name: Text::OnlineDictWeblio,
        url_template: "https://ejje.weblio.jp/content/{word}",
    },
    OnlineDictionary {
        id: "eijiro",
        badge: Badge::Localized(Text::OnlineDictEijiroBadge),
        name: Text::OnlineDictEijiro,
        url_template: "https://eow.alc.co.jp/search?q={word}",
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PhraseSuggestion {
    pub(super) span: WordSpan,
    pub(super) surface: String,
    pub(super) headword: String,
    pub(super) separable: bool,
}

impl PhraseSuggestion {
    pub(super) fn label(&self) -> String {
        if !self.separable || self.span.word_count() <= 3 {
            return self.surface.clone();
        }
        let mut tokens = self.surface.split_ascii_whitespace();
        let Some(first) = tokens.next() else {
            return self.surface.clone();
        };
        let Some(last) = tokens.next_back() else {
            return self.surface.clone();
        };
        let first = document::split_outer_punctuation(first).1;
        let last = document::split_outer_punctuation(last).1;
        if first.is_empty() || last.is_empty() {
            return self.surface.clone();
        }
        format!("{first} … {last}")
    }
}

pub(super) struct Definition {
    pub(super) headword: String,
    pub(super) source_label: &'static str,
    pub(super) senses: Vec<String>,
}

pub(super) struct Entry {
    pub(super) word: String,
    query: String,
    pub(super) definition: Option<Definition>,
}

impl Entry {
    pub(super) fn from_transcript(
        text: &str,
        language: DictionaryLanguage,
        indices: &[Option<Arc<PackIndex>>; DictionaryPack::ALL.len()],
    ) -> Option<Self> {
        let word = text.trim_matches(|ch: char| !ch.is_alphanumeric());
        let query = normalize_term(word)?;
        let definition = lookup(&query, language, indices);
        Some(Self {
            word: word.to_owned(),
            query,
            definition,
        })
    }

    pub(super) fn matched_headword(&self) -> Option<&str> {
        self.definition
            .as_ref()
            .map(|definition| definition.headword.as_str())
            .filter(|headword| *headword != self.query)
    }

    pub(super) fn lookup_term(&self) -> &str {
        self.matched_headword().unwrap_or(&self.query)
    }
}

pub(super) fn normalize_term(text: &str) -> Option<String> {
    let trimmed = text.trim_matches(|ch: char| !ch.is_alphanumeric());
    let normalized = trimmed.replace('’', "'").replace(['‐', '‑', '–'], "-");
    if !normalized.bytes().any(|byte| byte.is_ascii_alphabetic())
        || !normalized.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || ch.is_ascii_whitespace()
                || matches!(ch, '\'' | '-' | '.')
        })
    {
        return None;
    }
    Some(
        normalized
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase(),
    )
}

fn lookup(
    term: &str,
    language: DictionaryLanguage,
    indices: &[Option<Arc<PackIndex>>; DictionaryPack::ALL.len()],
) -> Option<Definition> {
    let primary = language.primary_pack();
    let fallback = language.fallback_pack();
    let primary_index = indices[primary as usize].as_deref();
    let fallback_index = fallback.and_then(|pack| indices[pack as usize].as_deref());

    if let Some(index) = primary_index
        && let Some((headword, glosses)) = lookup_in_pack(term, index, fallback_index)
    {
        return Some(build_definition(headword, glosses, primary, language));
    }

    if let (Some(pack), Some(index)) = (fallback, fallback_index)
        && let Some((headword, glosses)) = lookup_in_pack(term, index, None)
    {
        return Some(build_definition(headword, glosses, pack, language));
    }

    None
}

fn lookup_in_pack<'a>(
    term: &str,
    index: &'a PackIndex,
    extra_forms: Option<&PackIndex>,
) -> Option<(&'a str, &'a str)> {
    if let Some(found) = lookup_contiguous_in_pack(term, index, extra_forms) {
        return Some(found);
    }
    if term.contains(' ') {
        let tokens: Vec<&str> = term.split_ascii_whitespace().collect();
        return lookup_separable_in_pack(&tokens, index, extra_forms);
    }
    None
}

fn lookup_contiguous_in_pack<'a>(
    term: &str,
    index: &'a PackIndex,
    extra_forms: Option<&PackIndex>,
) -> Option<(&'a str, &'a str)> {
    if let Some(exact) = index.lookup(term) {
        return Some(exact);
    }
    if let Some(found) = index.forms(term).find_map(|form| index.lookup(form)) {
        return Some(found);
    }
    if let Some(extra) = extra_forms
        && let Some(found) = extra.forms(term).find_map(|form| index.lookup(form))
    {
        return Some(found);
    }
    if !term.contains(' ') {
        let stems = regular_stems(term);
        return stems.iter().find_map(|stem| index.lookup(stem));
    }
    let tokens: Vec<&str> = term.split_ascii_whitespace().collect();
    if !(2..=4).contains(&tokens.len()) {
        return None;
    }
    let rest = tokens[1..].join(" ");
    for lemma in lemma_candidates(tokens[0], index, extra_forms) {
        let candidate = format!("{lemma} {rest}");
        if let Some(found) = index.lookup(&candidate) {
            return Some(found);
        }
    }
    let last = tokens[tokens.len() - 1];
    let prefix = tokens[..tokens.len() - 1].join(" ");
    for lemma in lemma_candidates(last, index, extra_forms) {
        let candidate = format!("{prefix} {lemma}");
        if let Some(found) = index.lookup(&candidate) {
            return Some(found);
        }
    }
    None
}

fn lookup_separable_in_pack<'a>(
    tokens: &[&str],
    index: &'a PackIndex,
    extra_forms: Option<&PackIndex>,
) -> Option<(&'a str, &'a str)> {
    if !(3..=5).contains(&tokens.len()) {
        return None;
    }
    let first = tokens[0];
    let particle = tokens[tokens.len() - 1];
    let gap = &tokens[1..tokens.len() - 1];
    if !is_phrasal_particle(particle)
        || is_non_verb_function_word(first)
        || has_clause_breaking_gap(gap)
    {
        return None;
    }
    let direct = format!("{first} {particle}");
    if let Some(found) = index.lookup(&direct) {
        return Some(found);
    }
    for lemma in lemma_candidates(first, index, extra_forms) {
        let candidate = format!("{lemma} {particle}");
        if let Some(found) = index.lookup(&candidate) {
            return Some(found);
        }
    }
    None
}

fn lemma_candidates(
    token: &str,
    index: &PackIndex,
    extra_forms: Option<&PackIndex>,
) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut push_unique = |candidate: &str| {
        if candidate != token && !candidates.iter().any(|existing| existing == candidate) {
            candidates.push(candidate.to_owned());
        }
    };
    for form in index.forms(token) {
        push_unique(form);
    }
    if let Some(extra) = extra_forms {
        for form in extra.forms(token) {
            push_unique(form);
        }
    }
    for stem in regular_stems(token) {
        push_unique(&stem);
    }
    candidates
}

fn lookup_contiguous_headword(
    term: &str,
    language: DictionaryLanguage,
    indices: &[Option<Arc<PackIndex>>; DictionaryPack::ALL.len()],
) -> Option<String> {
    let primary = language.primary_pack();
    let fallback = language.fallback_pack();
    let primary_index = indices[primary as usize].as_deref();
    let fallback_index = fallback.and_then(|pack| indices[pack as usize].as_deref());

    if let Some(index) = primary_index
        && let Some((headword, _)) = lookup_contiguous_in_pack(term, index, fallback_index)
    {
        return Some(headword.to_owned());
    }
    if let Some(index) = fallback_index
        && let Some((headword, _)) = lookup_contiguous_in_pack(term, index, None)
    {
        return Some(headword.to_owned());
    }
    None
}

fn lookup_separable_headword(
    tokens: &[&str],
    language: DictionaryLanguage,
    indices: &[Option<Arc<PackIndex>>; DictionaryPack::ALL.len()],
) -> Option<String> {
    let primary = language.primary_pack();
    let fallback = language.fallback_pack();
    let primary_index = indices[primary as usize].as_deref();
    let fallback_index = fallback.and_then(|pack| indices[pack as usize].as_deref());

    if let Some(index) = primary_index
        && let Some((headword, _)) = lookup_separable_in_pack(tokens, index, fallback_index)
    {
        return Some(headword.to_owned());
    }
    if let Some(index) = fallback_index
        && let Some((headword, _)) = lookup_separable_in_pack(tokens, index, None)
    {
        return Some(headword.to_owned());
    }
    None
}

fn is_phrasal_particle(token: &str) -> bool {
    matches!(
        token,
        "up" | "down"
            | "out"
            | "in"
            | "off"
            | "on"
            | "away"
            | "back"
            | "over"
            | "through"
            | "around"
            | "about"
            | "aside"
            | "apart"
            | "along"
            | "forth"
            | "by"
            | "together"
            | "across"
            | "forward"
            | "behind"
            | "into"
            | "onto"
    )
}

fn is_non_verb_function_word(token: &str) -> bool {
    matches!(
        token,
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "but"
            | "nor"
            | "yet"
            | "so"
            | "if"
            | "because"
            | "while"
            | "although"
            | "though"
            | "to"
            | "of"
            | "in"
            | "on"
            | "at"
            | "for"
            | "with"
            | "by"
            | "from"
            | "into"
            | "onto"
            | "about"
            | "than"
            | "then"
            | "that"
            | "this"
            | "these"
            | "those"
            | "it"
            | "he"
            | "she"
            | "they"
            | "we"
            | "you"
            | "i"
            | "me"
            | "him"
            | "her"
            | "us"
            | "them"
            | "my"
            | "your"
            | "his"
            | "its"
            | "our"
            | "their"
            | "not"
            | "no"
            | "is"
            | "are"
            | "was"
            | "were"
            | "am"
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
            | "shall"
            | "should"
            | "can"
            | "could"
            | "may"
            | "might"
            | "must"
    )
}

fn is_clause_breaking_gap_word(token: &str) -> bool {
    matches!(
        token,
        "and" | "or"
            | "but"
            | "because"
            | "if"
            | "when"
            | "while"
            | "although"
            | "though"
            | "which"
            | "who"
            | "whom"
            | "whose"
            | "where"
            | "is"
            | "are"
            | "was"
            | "were"
            | "am"
            | "be"
            | "been"
            | "being"
            | "has"
            | "have"
            | "had"
            | "do"
            | "does"
            | "did"
            | "will"
            | "would"
            | "can"
            | "could"
            | "should"
            | "shall"
            | "may"
            | "might"
            | "must"
    )
}

fn has_clause_breaking_gap(gap: &[&str]) -> bool {
    gap.is_empty()
        || gap.iter().any(|&token| is_clause_breaking_gap_word(token))
        || (gap.len() > 1 && gap.contains(&"that"))
}

fn is_noisy_prep_pronoun_pair(first: &str, second: &str) -> bool {
    matches!(
        first,
        "in" | "on"
            | "at"
            | "to"
            | "for"
            | "with"
            | "of"
            | "by"
            | "from"
            | "into"
            | "onto"
            | "about"
            | "over"
            | "under"
            | "through"
    ) && matches!(
        second,
        "this" | "that" | "these" | "those" | "it" | "him" | "her" | "them" | "me" | "us" | "you"
    )
}

fn has_internal_clause_break(words: &[Word], start: usize, end: usize) -> bool {
    for word in &words[start..end] {
        let text = word.text.as_str();
        let (_, _, trailing) = document::split_outer_punctuation(text);
        let check = if trailing.is_empty() && !text.chars().any(char::is_alphanumeric) {
            text
        } else {
            trailing
        };
        if check.chars().any(|ch| {
            matches!(
                ch,
                '.' | '!' | '?' | ',' | ';' | ':' | '—' | '–' | ')' | ']' | '"' | '”'
            )
        }) {
            return true;
        }
    }
    for word in &words[(start + 1)..=end] {
        let text = word.text.as_str();
        let (leading, _, _) = document::split_outer_punctuation(text);
        let check = if leading.is_empty() && !text.chars().any(char::is_alphanumeric) {
            text
        } else {
            leading
        };
        if check
            .chars()
            .any(|ch| matches!(ch, '(' | '[' | '"' | '“' | '—' | '–'))
        {
            return true;
        }
    }
    false
}

fn surface_from_words(words: &[Word]) -> String {
    let mut raw = String::new();
    for (index, word) in words.iter().enumerate() {
        if index > 0 && word.space_before {
            raw.push(' ');
        }
        raw.push_str(&word.text);
    }
    document::split_outer_punctuation(&raw).1.to_owned()
}

fn prefer_same_headword(
    candidate: &PhraseSuggestion,
    existing: &PhraseSuggestion,
    anchor_start: usize,
) -> bool {
    let key = |s: &PhraseSuggestion| {
        (
            s.separable,
            s.span.word_count(),
            s.span.start_column != anchor_start,
            s.span.start_column,
            s.span.end_column,
        )
    };
    key(candidate) < key(existing)
}

pub(super) fn suggest_phrases(
    words: &[Word],
    row: usize,
    current_span: WordSpan,
    language: DictionaryLanguage,
    indices: &[Option<Arc<PackIndex>>; DictionaryPack::ALL.len()],
) -> Vec<PhraseSuggestion> {
    let has_loaded_index = language
        .required_packs()
        .any(|pack| indices[pack as usize].is_some());
    if !has_loaded_index
        || words.is_empty()
        || current_span.row != row
        || current_span.start_column > current_span.end_column
        || current_span.end_column >= words.len()
    {
        return Vec::new();
    }

    let current_headword = if current_span.is_phrase() {
        let current_surface =
            surface_from_words(&words[current_span.start_column..=current_span.end_column]);
        normalize_term(&current_surface)
            .and_then(|query| lookup(&query, language, indices))
            .map(|def| def.headword)
    } else {
        None
    };

    let mut by_headword: HashMap<String, PhraseSuggestion> = HashMap::new();
    let mut record = |suggestion: PhraseSuggestion| {
        if current_headword.as_deref() == Some(suggestion.headword.as_str()) {
            return;
        }
        match by_headword.get(&suggestion.headword) {
            Some(existing)
                if !prefer_same_headword(&suggestion, existing, current_span.start_column) => {}
            _ => {
                by_headword.insert(suggestion.headword.clone(), suggestion);
            }
        }
    };

    let min_start = current_span.end_column.saturating_sub(3);
    let max_start = current_span.start_column;
    for start in min_start..=max_start {
        let min_end = (start + 1).max(current_span.end_column);
        let max_end = (start + 3).min(words.len() - 1);
        for end in min_end..=max_end {
            if start == current_span.start_column && end == current_span.end_column {
                continue;
            }
            if has_internal_clause_break(words, start, end) {
                continue;
            }
            let surface = surface_from_words(&words[start..=end]);
            let Some(query) = normalize_term(&surface) else {
                continue;
            };
            let tokens: Vec<&str> = query.split_ascii_whitespace().collect();
            if !(2..=4).contains(&tokens.len()) {
                continue;
            }
            if tokens.len() == 2 && is_noisy_prep_pronoun_pair(tokens[0], tokens[1]) {
                continue;
            }
            if let Some(headword) = lookup_contiguous_headword(&query, language, indices) {
                record(PhraseSuggestion {
                    span: WordSpan {
                        row,
                        start_column: start,
                        end_column: end,
                    },
                    surface,
                    headword,
                    separable: false,
                });
            }
        }
    }

    if !current_span.is_phrase() {
        let col = current_span.start_column;
        let mut separable_ranges = Vec::new();
        if col + 2 < words.len() {
            let max_end = (col + 4).min(words.len() - 1);
            for end in (col + 2)..=max_end {
                separable_ranges.push((col, end));
            }
        }
        if col >= 2 {
            let min_start = col.saturating_sub(4);
            let max_start = col - 2;
            for start in min_start..=max_start {
                separable_ranges.push((start, col));
            }
        }
        for (start, end) in separable_ranges {
            if has_internal_clause_break(words, start, end) {
                continue;
            }
            let surface = surface_from_words(&words[start..=end]);
            let Some(query) = normalize_term(&surface) else {
                continue;
            };
            let tokens: Vec<&str> = query.split_ascii_whitespace().collect();
            if !(3..=5).contains(&tokens.len()) {
                continue;
            }
            if let Some(headword) = lookup_separable_headword(&tokens, language, indices) {
                record(PhraseSuggestion {
                    span: WordSpan {
                        row,
                        start_column: start,
                        end_column: end,
                    },
                    surface,
                    headword,
                    separable: true,
                });
            }
        }
    }

    let mut suggestions: Vec<PhraseSuggestion> = by_headword.into_values().collect();
    suggestions.sort_by_key(|s| {
        let lexical_words = if s.separable { 2 } else { s.span.word_count() };
        (
            Reverse(lexical_words),
            s.separable,
            s.span.start_column != current_span.start_column,
            s.span.word_count(),
            s.span.start_column,
            s.span.end_column,
        )
    });
    suggestions.truncate(3);
    suggestions
}

fn simplified_to_tw(text: &str) -> String {
    static CONVERTER: OnceLock<Option<ferrous_opencc::OpenCC>> = OnceLock::new();
    let converter = CONVERTER.get_or_init(|| {
        match ferrous_opencc::OpenCC::from_config(ferrous_opencc::config::BuiltinConfig::S2twp) {
            Ok(opencc) => Some(opencc),
            Err(error) => {
                log::warn!(target: "Dictionary", "Failed to initialize S2TWP OpenCC converter: {error}");
                None
            }
        }
    });
    match converter {
        Some(opencc) => opencc.convert(text),
        None => text.to_owned(),
    }
}

fn build_definition(
    headword: &str,
    glosses: &str,
    pack: DictionaryPack,
    language: DictionaryLanguage,
) -> Definition {
    let convert_to_tw =
        pack == DictionaryPack::Ecdict && language == DictionaryLanguage::TraditionalChinese;
    let senses = glosses
        .split('\t')
        .filter(|sense| !sense.is_empty())
        .map(|sense| {
            if convert_to_tw {
                simplified_to_tw(sense)
            } else {
                sense.to_owned()
            }
        })
        .collect();
    let source_label = match (pack, language) {
        (DictionaryPack::WordNet, DictionaryLanguage::English) => {
            Locale::English.text(Text::DictSourceWordNet)
        }
        (DictionaryPack::WordNet, _) => Locale::TraditionalChinese.text(Text::DictSourceWordNet),
        (DictionaryPack::Ecdict, DictionaryLanguage::TraditionalChinese) => {
            Locale::TraditionalChinese.text(Text::DictSourceEcdictTraditional)
        }
        (DictionaryPack::Ecdict, _) => {
            Locale::SimplifiedChinese.text(Text::DictSourceEcdictSimplified)
        }
        (DictionaryPack::Ejdict, _) => Locale::Japanese.text(Text::DictSourceEjdict),
    };
    Definition {
        headword: headword.to_owned(),
        source_label,
        senses,
    }
}

fn render_url_template(template: &str, term: &str) -> Option<Url> {
    let encoded_word = percent_encode_component(term);
    let encoded_slug = percent_encode_component(&term.replace(' ', "-"));
    let rendered = template
        .replace("{word}", &encoded_word)
        .replace("{slug}", &encoded_slug);
    Url::parse(&rendered).ok()
}

fn percent_encode_component(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn regular_stems(term: &str) -> Vec<String> {
    let mut stems = Vec::new();
    if !term
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte == b'\'')
    {
        return stems;
    }

    for (suffix, replacement) in [
        ("'s", ""),
        ("ies", "y"),
        ("s", ""),
        ("es", ""),
        ("ied", "y"),
        ("ed", ""),
        ("d", ""),
        ("ing", ""),
        ("ing", "e"),
    ] {
        let Some(stem) = term.strip_suffix(suffix).filter(|stem| stem.len() >= 2) else {
            continue;
        };
        stems.push(format!("{stem}{replacement}"));
        if matches!(suffix, "ed" | "ing") && replacement.is_empty() {
            let last = stem.as_bytes()[stem.len() - 1];
            if !b"aeiou".contains(&last) && stem.as_bytes()[stem.len() - 2] == last {
                stems.push(stem[..stem.len() - 1].to_owned());
            }
        }
    }
    stems
}

impl Workspace {
    pub(super) fn should_preload_dictionaries(&self) -> bool {
        self.transcript.is_some() || !self.vocabulary.is_empty()
    }

    pub(super) fn is_dictionary_pack_needed(&self, pack: DictionaryPack) -> bool {
        self.dictionary_language
            .required_packs()
            .any(|needed| needed == pack)
    }

    pub(super) fn primary_dictionary_missing(&self) -> bool {
        matches!(
            self.dictionary_packs[self.dictionary_language.primary_pack() as usize],
            PackStatus::Missing | PackStatus::Failed
        )
    }

    pub(super) fn primary_dictionary_loading(&self) -> bool {
        let primary = self.dictionary_language.primary_pack() as usize;
        self.dictionary_loading[primary] || self.dictionary_packs[primary].is_busy()
    }

    pub(super) fn primary_dictionary_preparing(&self) -> bool {
        let primary = self.dictionary_language.primary_pack() as usize;
        self.dictionary_packs[primary].is_busy()
    }

    pub(super) fn ensure_dictionaries_loaded(&mut self, cx: &mut Context<Self>) {
        let mut started = false;
        for pack in self.dictionary_language.required_packs() {
            let slot = pack as usize;
            if self.dictionary_packs[slot].is_ready()
                && self.dictionary_indices[slot].is_none()
                && !self.dictionary_loading[slot]
            {
                self.dictionary_load_generation[slot] =
                    self.dictionary_load_generation[slot].wrapping_add(1);
                let generation = self.dictionary_load_generation[slot];
                self.dictionary_loading[slot] = true;
                let sender = self.sender.clone();
                cx.background_executor()
                    .spawn(async move {
                        let result = pack.load().map(Arc::new);
                        let _ = sender.try_send(Message::DictionaryPackLoaded(
                            pack,
                            generation,
                            result,
                        ));
                    })
                    .detach();
                started = true;
            }
        }
        if started {
            cx.notify();
        }
    }

    pub(super) fn select_dictionary_language(
        &mut self,
        language: DictionaryLanguage,
        cx: &mut Context<Self>,
    ) {
        if language == self.dictionary_language {
            if self.dictionary_language_save_failed {
                self.dictionary_language_save_failed = false;
                cx.notify();
            }
            return;
        }
        if let Err(error) = language.save() {
            log::warn!(target: "Settings", "Failed to save dictionary language preference: {error}");
            self.dictionary_language_save_failed = true;
            cx.notify();
            return;
        }
        self.dictionary_language = language;
        self.dictionary_language_save_failed = false;

        for pack in DictionaryPack::ALL {
            if !self.is_dictionary_pack_needed(pack) {
                let slot = pack as usize;
                self.dictionary_load_generation[slot] =
                    self.dictionary_load_generation[slot].wrapping_add(1);
                self.dictionary_loading[slot] = false;
                self.dictionary_indices[slot] = None;
            }
        }

        self.refresh_vocabulary_definitions();
        if self.should_preload_dictionaries() {
            self.ensure_dictionaries_loaded(cx);
        }
        cx.notify();
    }

    pub(super) fn download_dictionary_pack(
        &mut self,
        pack: DictionaryPack,
        cx: &mut Context<Self>,
    ) {
        let slot = pack as usize;
        if !matches!(
            self.dictionary_packs[slot],
            PackStatus::Missing | PackStatus::Failed
        ) {
            return;
        }
        if self.dictionary_pack_remove_error == Some(pack) {
            self.dictionary_pack_remove_error = None;
        }
        self.log(format!("Downloading {}.", Locale::English.text(pack.title())));
        self.dictionary_packs[slot] = PackStatus::Downloading(0, None);
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = pack.download(|progress| {
                    let _ = sender.try_send(Message::DictionaryPackProgress(pack, progress));
                });
                let _ = sender.try_send(Message::DictionaryPackDownloaded(pack, result));
            })
            .detach();
        cx.notify();
    }

    pub(super) fn remove_dictionary_pack(&mut self, pack: DictionaryPack, cx: &mut Context<Self>) {
        let slot = pack as usize;
        if !self.dictionary_packs[slot].is_ready() {
            return;
        }
        match pack.remove() {
            Ok(()) => {
                self.dictionary_pack_remove_error = None;
                self.dictionary_packs[slot] = PackStatus::Missing;
                self.dictionary_load_generation[slot] =
                    self.dictionary_load_generation[slot].wrapping_add(1);
                self.dictionary_loading[slot] = false;
                self.dictionary_indices[slot] = None;
                self.refresh_vocabulary_definitions();
                self.log(format!("Removed {}.", Locale::English.text(pack.title())));
            }
            Err(error) => {
                log::warn!(target: "Dictionary", "{error:#}");
                self.dictionary_pack_remove_error = Some(pack);
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn empty_indices() -> [Option<Arc<PackIndex>>; DictionaryPack::ALL.len()] {
        [None, None, None]
    }

    fn build_index(
        pack: DictionaryPack,
        entries: &[(&str, &[&str])],
        forms: &[(&str, &[&str])],
    ) -> Arc<PackIndex> {
        let dir = tempfile::tempdir().unwrap();
        let entry_map: BTreeMap<String, Vec<String>> = entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.iter().map(|s| (*s).to_owned()).collect()))
            .collect();
        let form_map: BTreeMap<String, Vec<String>> = forms
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.iter().map(|s| (*s).to_owned()).collect()))
            .collect();
        store::write_pack_to_dir(
            pack,
            dir.path(),
            &entry_map,
            pack.has_forms_file().then_some(&form_map),
        )
        .unwrap();
        Arc::new(PackIndex::load_from_dir(pack, dir.path()).unwrap())
    }

    #[test]
    fn dictionary_language_preference_round_trips_and_defaults_to_locale() -> io::Result<()> {
        let config = tempfile::tempdir()?;
        assert_eq!(
            DictionaryLanguage::load(config.path(), DictionaryLanguage::Japanese)?,
            DictionaryLanguage::Japanese
        );
        for lang in DictionaryLanguage::ALL {
            lang.save_to(config.path())?;
            assert_eq!(
                DictionaryLanguage::load(config.path(), DictionaryLanguage::English)?,
                lang
            );
        }
        Ok(())
    }

    #[test]
    fn traditional_and_simplified_share_ecdict_and_fallback_to_wordnet() {
        let mut indices = empty_indices();
        indices[DictionaryPack::Ecdict as usize] = Some(build_index(
            DictionaryPack::Ecdict,
            &[("software", &["n. 软件"])],
            &[],
        ));
        indices[DictionaryPack::WordNet as usize] = Some(build_index(
            DictionaryPack::WordNet,
            &[("defenestration", &["n.  throwing someone out of a window"])],
            &[],
        ));

        let trad =
            Entry::from_transcript("software", DictionaryLanguage::TraditionalChinese, &indices)
                .unwrap();
        let trad_def = trad.definition.as_ref().unwrap();
        assert_eq!(trad_def.source_label, "英漢 · ECDICT");
        assert!(trad_def.senses.iter().any(|s| s.contains("軟體")));

        let simp =
            Entry::from_transcript("software", DictionaryLanguage::SimplifiedChinese, &indices)
                .unwrap();
        let simp_def = simp.definition.as_ref().unwrap();
        assert_eq!(simp_def.source_label, "英简 · ECDICT");
        assert!(simp_def.senses.iter().any(|s| s.contains("软件")));

        let fallback = Entry::from_transcript(
            "defenestration",
            DictionaryLanguage::TraditionalChinese,
            &indices,
        )
        .unwrap();
        let fb_def = fallback.definition.as_ref().unwrap();
        assert_eq!(fb_def.source_label, "英英 · Open English WordNet");
        assert!(fb_def.senses.iter().any(|s| s.contains("window")));
    }

    #[test]
    fn ejdict_uses_wordnet_irregular_forms_when_available() {
        let mut indices = empty_indices();
        indices[DictionaryPack::Ejdict as usize] =
            Some(build_index(DictionaryPack::Ejdict, &[("go", &["行く"])], &[]));
        indices[DictionaryPack::WordNet as usize] = Some(build_index(
            DictionaryPack::WordNet,
            &[("go", &["v.  move"])],
            &[("went", &["go"])],
        ));

        let entry = Entry::from_transcript("went", DictionaryLanguage::Japanese, &indices).unwrap();
        let def = entry.definition.as_ref().unwrap();
        assert_eq!(def.headword, "go");
        assert_eq!(def.source_label, "英和 · EJDict-hand");
        assert_eq!(def.senses, vec!["行く"]);
    }

    #[test]
    fn renders_flexible_online_urls_for_all_languages() {
        for language in DictionaryLanguage::ALL {
            let links = language.online_dictionaries();
            assert_eq!(links.len(), 3);
            for dict in links {
                let url = dict.url_for("ice cream").unwrap();
                assert!(url.scheme() == "https");
                assert!(
                    url.as_str().contains("ice-cream") || url.as_str().contains("ice%20cream"),
                    "unexpected URL for {}: {}",
                    dict.id,
                    url
                );
            }
        }
        assert!(Entry::from_transcript("逐字稿", DictionaryLanguage::English, &empty_indices()).is_none());
    }

    #[test]
    fn regular_stems_prefers_true_double_consonant_lemmas_over_truncated_matches() {
        let mut indices = empty_indices();
        indices[DictionaryPack::WordNet as usize] = Some(build_index(
            DictionaryPack::WordNet,
            &[
                ("ad", &["n.  a public promotion"]),
                ("add", &["v.  make an addition"]),
                ("cal", &["n.  unit of heat"]),
                ("call", &["v.  assign a specified name"]),
                ("pas", &["n.  ballet step"]),
                ("pass", &["v.  go across or through"]),
                ("stop", &["v.  come to a halt"]),
                ("run", &["v.  move fast by using one's feet"]),
            ],
            &[],
        ));

        for (inflected, expected_lemma) in [
            ("added", "add"),
            ("called", "call"),
            ("passed", "pass"),
            ("stopped", "stop"),
            ("running", "run"),
        ] {
            let entry = Entry::from_transcript(inflected, DictionaryLanguage::English, &indices)
                .unwrap_or_else(|| panic!("expected entry for {inflected}"));
            let def = entry
                .definition
                .as_ref()
                .unwrap_or_else(|| panic!("expected definition for {inflected}"));
            assert_eq!(
                def.headword, expected_lemma,
                "wrong lemma for {inflected}"
            );
        }
    }

    fn transcript_words(tokens: &[&str]) -> Vec<Word> {
        tokens
            .iter()
            .enumerate()
            .map(|(index, text)| Word {
                text: (*text).to_owned(),
                space_before: index > 0,
                start: std::time::Duration::from_millis(index as u64 * 300),
                end: std::time::Duration::from_millis(index as u64 * 300 + 250),
                confidence: None,
                alternative: None,
            })
            .collect()
    }

    fn phrase_test_indices() -> [Option<Arc<PackIndex>>; DictionaryPack::ALL.len()] {
        let mut indices = empty_indices();
        indices[DictionaryPack::WordNet as usize] = Some(build_index(
            DictionaryPack::WordNet,
            &[
                ("figure out", &["v.  understand or solve"]),
                ("give up", &["v.  stop trying"]),
                ("ice cream", &["n.  frozen sweet food"]),
                ("pick up", &["v.  lift or collect"]),
                ("put up", &["v.  erect or provide lodging"]),
                ("put up with", &["v.  tolerate"]),
                ("side effect", &["n.  secondary unintended effect"]),
                ("with this", &["phrase.  noisy dictionary entry"]),
                ("cat up", &["phrase.  fake entry"]),
                ("the up", &["phrase.  fake entry"]),
                ("thought over", &["v.  considered"]),
                ("went back", &["v.  returned"]),
                ("go back", &["v.  return"]),
                ("take off", &["v.  remove or depart"]),
                ("take on", &["v.  accept responsibility"]),
                ("take out", &["v.  extract or bring out"]),
                ("take over", &["v.  assume control"]),
            ],
            &[
                ("gave", &["give"]),
                ("went", &["go"]),
                ("thought", &["think"]),
            ],
        ));
        indices
    }

    #[test]
    fn looks_up_contiguous_inflected_compound_and_separable_phrases() {
        let indices = phrase_test_indices();

        let exact = Entry::from_transcript("ice cream", DictionaryLanguage::English, &indices).unwrap();
        assert_eq!(exact.word, "ice cream");
        assert_eq!(exact.matched_headword(), None);
        assert_eq!(exact.definition.as_ref().unwrap().headword, "ice cream");

        let irregular = Entry::from_transcript("gave up", DictionaryLanguage::English, &indices).unwrap();
        assert_eq!(irregular.word, "gave up");
        assert_eq!(irregular.matched_headword(), Some("give up"));
        assert_eq!(irregular.lookup_term(), "give up");

        let doubled = Entry::from_transcript("putting up with", DictionaryLanguage::English, &indices).unwrap();
        assert_eq!(doubled.matched_headword(), Some("put up with"));
        assert_eq!(doubled.lookup_term(), "put up with");

        let compound = Entry::from_transcript("side effects", DictionaryLanguage::English, &indices).unwrap();
        assert_eq!(compound.matched_headword(), Some("side effect"));

        let separable_short = Entry::from_transcript("picked it up", DictionaryLanguage::English, &indices).unwrap();
        assert_eq!(separable_short.word, "picked it up");
        assert_eq!(separable_short.matched_headword(), Some("pick up"));
        assert_eq!(separable_short.lookup_term(), "pick up");

        let separable_long = Entry::from_transcript(
            "figure this whole thing out",
            DictionaryLanguage::English,
            &indices,
        )
        .unwrap();
        assert_eq!(separable_long.matched_headword(), Some("figure out"));

        let single_that = Entry::from_transcript("pick that up", DictionaryLanguage::English, &indices).unwrap();
        assert_eq!(single_that.matched_headword(), Some("pick up"));
    }

    #[test]
    fn rejects_clause_breaking_gaps_and_function_word_verbs_in_separable_lookup() {
        let indices = phrase_test_indices();

        for rejected in [
            "picked it and up",
            "picked it is up",
            "thought that was over",
            "the cat up",
            "picked a b c d up",
        ] {
            let entry = Entry::from_transcript(rejected, DictionaryLanguage::English, &indices).unwrap();
            assert!(
                entry.definition.is_none(),
                "expected no separable match for {rejected:?}, got {:?}",
                entry.definition.as_ref().map(|d| &d.headword)
            );
        }
    }

    #[test]
    fn suggests_phrases_with_ranking_anchors_labels_and_punctuation_boundaries() {
        let indices = phrase_test_indices();

        let words = transcript_words(&["I", "can't", "putting", "up", "with", "this."]);
        let from_verb = suggest_phrases(
            &words,
            0,
            WordSpan::single(0, 2),
            DictionaryLanguage::English,
            &indices,
        );
        assert_eq!(
            from_verb.iter().map(|s| s.headword.as_str()).collect::<Vec<_>>(),
            vec!["put up with", "put up"]
        );
        assert!(!from_verb[0].separable);

        let from_two_word = suggest_phrases(
            &words,
            0,
            WordSpan {
                row: 0,
                start_column: 2,
                end_column: 3,
            },
            DictionaryLanguage::English,
            &indices,
        );
        assert_eq!(
            from_two_word.iter().map(|s| s.headword.as_str()).collect::<Vec<_>>(),
            vec!["put up with"]
        );

        let from_with = suggest_phrases(
            &words,
            0,
            WordSpan::single(0, 4),
            DictionaryLanguage::English,
            &indices,
        );
        assert!(from_with.iter().all(|s| s.headword != "with this"));

        let sep_words = transcript_words(&["She", "picked", "it", "up", "quickly."]);
        let from_picked = suggest_phrases(
            &sep_words,
            0,
            WordSpan::single(0, 1),
            DictionaryLanguage::English,
            &indices,
        );
        assert_eq!(from_picked.len(), 1);
        assert_eq!(from_picked[0].headword, "pick up");
        assert_eq!(from_picked[0].label(), "picked it up");
        assert!(from_picked[0].separable);

        let from_up = suggest_phrases(
            &sep_words,
            0,
            WordSpan::single(0, 3),
            DictionaryLanguage::English,
            &indices,
        );
        assert_eq!(from_up, from_picked);

        let from_it = suggest_phrases(
            &sep_words,
            0,
            WordSpan::single(0, 2),
            DictionaryLanguage::English,
            &indices,
        );
        assert!(from_it.is_empty());

        let long_sep = transcript_words(&["Let's", "figure", "this", "whole", "thing", "out."]);
        let long_suggestions = suggest_phrases(
            &long_sep,
            0,
            WordSpan::single(0, 1),
            DictionaryLanguage::English,
            &indices,
        );
        assert_eq!(long_suggestions.len(), 1);
        assert_eq!(long_suggestions[0].surface, "figure this whole thing out");
        assert_eq!(long_suggestions[0].label(), "figure … out");

        let punct_words = transcript_words(&["We", "went,", "then", "back."]);
        assert!(
            suggest_phrases(
                &punct_words,
                0,
                WordSpan::single(0, 1),
                DictionaryLanguage::English,
                &indices,
            )
            .is_empty()
        );

        let dense_words = transcript_words(&["take", "off", "on", "out", "over"]);
        let dense = suggest_phrases(
            &dense_words,
            0,
            WordSpan::single(0, 0),
            DictionaryLanguage::English,
            &indices,
        );
        assert_eq!(dense.len(), 3);
        assert_eq!(dense[0].headword, "take off");
        assert!(!dense[0].separable);
        assert!(dense[1].separable);
        assert!(dense[2].separable);
    }
}
