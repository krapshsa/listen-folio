mod apkg;

use super::{
    Document, Message, Workspace,
    dictionary::{self, DictionaryLanguage, DictionaryPack, PackIndex},
    document::WordSpan,
    history::Entry as HistoryEntry,
    sanitize_filename, ui,
    vocabulary::{Card as VocabularyCard, Lookup},
};
use crate::{
    app_dirs,
    i18n::{Locale, Text},
};
use anyhow::{Context, Result, ensure};
use gpui::{Context as GpuiContext, FocusHandle, Window};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const SETTINGS_FILE: &str = "anki-export.json";
const DEFAULT_DECK_NAME: &str = "ListenFolio";
const SENTENCE_WINDOW_WORDS: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum CardPreset {
    #[default]
    WordFirst,
    SentenceFirst,
    Cloze,
}

impl CardPreset {
    pub(super) const ALL: [Self; 3] = [Self::WordFirst, Self::SentenceFirst, Self::Cloze];

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::WordFirst => "word-first",
            Self::SentenceFirst => "sentence-first",
            Self::Cloze => "cloze",
        }
    }

    pub(super) const fn title(self) -> Text {
        match self {
            Self::WordFirst => Text::AnkiPresetWordFirst,
            Self::SentenceFirst => Text::AnkiPresetSentenceFirst,
            Self::Cloze => Text::AnkiPresetCloze,
        }
    }

    pub(super) const fn hint(self) -> Text {
        match self {
            Self::WordFirst => Text::AnkiPresetWordFirstHint,
            Self::SentenceFirst => Text::AnkiPresetSentenceFirstHint,
            Self::Cloze => Text::AnkiPresetClozeHint,
        }
    }

    pub(super) const fn requires_sentence(self) -> bool {
        matches!(self, Self::SentenceFirst | Self::Cloze)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum CardStyleTheme {
    #[default]
    Clean,
    Classic,
    Compact,
}

impl CardStyleTheme {
    pub(super) const ALL: [Self; 3] = [Self::Clean, Self::Classic, Self::Compact];

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Classic => "classic",
            Self::Compact => "compact",
        }
    }

    pub(super) const fn title(self) -> Text {
        match self {
            Self::Clean => Text::AnkiThemeClean,
            Self::Classic => Text::AnkiThemeClassic,
            Self::Compact => Text::AnkiThemeCompact,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum CardFontSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl CardFontSize {
    pub(super) const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }

    pub(super) const fn title(self) -> Text {
        match self {
            Self::Small => Text::AnkiFontSmall,
            Self::Medium => Text::AnkiFontMedium,
            Self::Large => Text::AnkiFontLarge,
        }
    }

    pub(super) const fn base_px(self) -> f32 {
        match self {
            Self::Small => 14.,
            Self::Medium => 16.,
            Self::Large => 19.,
        }
    }

    pub(super) const fn word_px(self) -> f32 {
        match self {
            Self::Small => 24.,
            Self::Medium => 28.,
            Self::Large => 34.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum CardAccent {
    #[default]
    Blue,
    Amber,
    Green,
    Neutral,
}

impl CardAccent {
    pub(super) const ALL: [Self; 4] = [Self::Blue, Self::Amber, Self::Green, Self::Neutral];

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Amber => "amber",
            Self::Green => "green",
            Self::Neutral => "neutral",
        }
    }

    pub(super) const fn title(self) -> Text {
        match self {
            Self::Blue => Text::AnkiAccentBlue,
            Self::Amber => Text::AnkiAccentAmber,
            Self::Green => Text::AnkiAccentGreen,
            Self::Neutral => Text::AnkiAccentNeutral,
        }
    }

    pub(super) const fn light_hex(self) -> u32 {
        match self {
            Self::Blue => 0x285e96,
            Self::Amber => 0x9c6500,
            Self::Green => 0x2b734a,
            Self::Neutral => 0x262626,
        }
    }

    pub(super) const fn dark_hex(self) -> u32 {
        match self {
            Self::Blue => 0x94bdf2,
            Self::Amber => 0xf0c14b,
            Self::Green => 0x76d19e,
            Self::Neutral => 0xe9e9e9,
        }
    }

    pub(super) const fn light_tint_css(self) -> &'static str {
        match self {
            Self::Blue => "rgba(40, 94, 150, 0.12)",
            Self::Amber => "rgba(156, 101, 0, 0.13)",
            Self::Green => "rgba(43, 115, 74, 0.12)",
            Self::Neutral => "rgba(38, 38, 38, 0.10)",
        }
    }

    pub(super) const fn dark_tint_css(self) -> &'static str {
        match self {
            Self::Blue => "rgba(148, 189, 242, 0.18)",
            Self::Amber => "rgba(240, 193, 75, 0.18)",
            Self::Green => "rgba(118, 209, 158, 0.18)",
            Self::Neutral => "rgba(233, 233, 233, 0.14)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct AnkiSettings {
    pub(super) preset: CardPreset,
    pub(super) theme: CardStyleTheme,
    pub(super) font_size: CardFontSize,
    pub(super) accent: CardAccent,
    pub(super) show_sentence: bool,
    pub(super) highlight_word: bool,
    pub(super) show_headword: bool,
    pub(super) show_source: bool,
    pub(super) deck_name: String,
    pub(super) subdeck_per_transcript: bool,
}

impl Default for AnkiSettings {
    fn default() -> Self {
        Self {
            preset: CardPreset::WordFirst,
            theme: CardStyleTheme::Clean,
            font_size: CardFontSize::Medium,
            accent: CardAccent::Blue,
            show_sentence: true,
            highlight_word: true,
            show_headword: true,
            show_source: true,
            deck_name: DEFAULT_DECK_NAME.to_owned(),
            subdeck_per_transcript: true,
        }
    }
}

impl AnkiSettings {
    pub(super) fn preferred() -> Self {
        match app_dirs::config_dir().and_then(|dir| Self::load_from(&dir)) {
            Ok(settings) => settings,
            Err(error) => {
                log::warn!(target: "Settings", "Failed to read Anki export settings: {error}");
                Self::default()
            }
        }
    }

    pub(super) fn save(&self) -> io::Result<()> {
        self.save_to(&app_dirs::config_dir()?)
    }

    pub(super) fn effective_deck_name(&self) -> &str {
        let trimmed = self.deck_name.trim();
        if trimmed.is_empty() {
            DEFAULT_DECK_NAME
        } else {
            trimmed
        }
    }

    pub(super) fn sanitized_base_deck(&self) -> String {
        let base = sanitize_deck_segment(self.effective_deck_name());
        if base.is_empty() {
            DEFAULT_DECK_NAME.to_owned()
        } else {
            base
        }
    }

    pub(super) fn deck_for_transcript(&self, title: &str) -> String {
        let base = self.sanitized_base_deck();
        if self.subdeck_per_transcript {
            let child = sanitize_deck_segment(title);
            if child.is_empty() {
                base
            } else {
                format!("{base}::{child}")
            }
        } else {
            base
        }
    }

    fn load_from(directory: &Path) -> io::Result<Self> {
        let Some(raw) = app_dirs::read_config_in(directory, SETTINGS_FILE)? else {
            return Ok(Self::default());
        };
        match serde_json::from_str(&raw) {
            Ok(settings) => Ok(settings),
            Err(error) => {
                log::warn!(
                    target: "Settings",
                    "Invalid Anki settings format, falling back to defaults: {error}"
                );
                Ok(Self::default())
            }
        }
    }

    fn save_to(&self, directory: &Path) -> io::Result<()> {
        let payload = serde_json::to_vec_pretty(self)
            .map_err(|error| io::Error::other(format!("serialize anki settings: {error}")))?;
        app_dirs::write_atomic(&directory.join(SETTINGS_FILE), &payload)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SentenceParts {
    pub(super) before: String,
    pub(super) target: String,
    pub(super) after: String,
}

#[derive(Clone, Debug)]
pub(super) struct PreviewCard {
    pub(super) word: String,
    pub(super) headword: Option<String>,
    pub(super) senses: Vec<String>,
    pub(super) dictionary_source: Option<&'static str>,
    pub(super) sentence: SentenceParts,
    pub(super) source_title: String,
    pub(super) timestamp: String,
}

impl PreviewCard {
    pub(super) fn sample(locale: Locale) -> Self {
        Self {
            word: "resilient".to_owned(),
            headword: Some("resilience".to_owned()),
            senses: vec![
                locale.text(Text::AnkiSampleSense1).to_owned(),
                locale.text(Text::AnkiSampleSense2).to_owned(),
            ],
            dictionary_source: Some(locale.text(Text::AnkiSampleSource)),
            sentence: SentenceParts {
                before: "Small daily habits help build a ".to_owned(),
                target: "resilient".to_owned(),
                after: " learning routine over time.".to_owned(),
            },
            source_title: "How to Learn Faster".to_owned(),
            timestamp: "02:18".to_owned(),
        }
    }

    pub(super) fn from_vocabulary(
        card: &VocabularyCard,
        document: &Document,
        source_title: &str,
    ) -> Self {
        let span = card.lookup.span();
        let sentence = extract_sentence(document, span)
            .unwrap_or_else(|| SentenceParts {
                before: String::new(),
                target: card.entry.word.clone(),
                after: String::new(),
            });
        let timestamp = document
            .word_at(span.row, span.start_column)
            .map(|word| format_timestamp(word.start))
            .unwrap_or_default();
        Self {
            word: card.entry.word.clone(),
            headword: card.entry.matched_headword().map(str::to_owned),
            senses: card
                .entry
                .definition
                .as_ref()
                .map(|def| def.senses.clone())
                .unwrap_or_default(),
            dictionary_source: card
                .entry
                .definition
                .as_ref()
                .map(|def| def.source_label),
            sentence,
            source_title: source_title.to_owned(),
            timestamp,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ExportCard {
    pub(super) guid: String,
    pub(super) deck_name: String,
    pub(super) word: String,
    pub(super) headword: Option<String>,
    pub(super) senses: Vec<String>,
    pub(super) dictionary_source: Option<&'static str>,
    pub(super) sentence: Option<SentenceParts>,
    pub(super) source_title: String,
    pub(super) timestamp: String,
    pub(super) tags: Vec<String>,
}

#[derive(Clone)]
pub(super) struct BatchTranscriptSummary {
    pub(super) entry: HistoryEntry,
    pub(super) card_count: usize,
}

#[derive(Clone)]
pub(super) struct CurrentTranscriptSnapshot {
    pub(super) folder: Option<PathBuf>,
    pub(super) title: String,
    pub(super) created_at: Duration,
    pub(super) document: Arc<Document>,
    pub(super) lookups: Vec<Lookup>,
}

#[derive(Clone, Debug)]
pub(super) struct ExportSummary {
    pub(super) path: PathBuf,
    pub(super) card_count: usize,
    pub(super) deck_count: usize,
}

pub(super) struct ExportRequest {
    pub(super) path: PathBuf,
    pub(super) replace_existing: bool,
    pub(super) settings: AnkiSettings,
    pub(super) language: DictionaryLanguage,
    pub(super) loaded_indices: [Option<Arc<PackIndex>>; DictionaryPack::ALL.len()],
    pub(super) current: Option<CurrentTranscriptSnapshot>,
    pub(super) history_entries: Vec<HistoryEntry>,
}

pub(super) fn scan_batch_summaries(
    history: &[HistoryEntry],
    active: Option<(&Path, usize)>,
) -> Vec<BatchTranscriptSummary> {
    let mut summaries = Vec::new();
    for entry in history {
        let count = if active.is_some_and(|(folder, _)| folder == entry.folder.as_path()) {
            active.map_or(0, |(_, count)| count)
        } else {
            match entry.load_vocabulary() {
                Ok(items) => items.len(),
                Err(error) => {
                    log::warn!(
                        target: "Anki",
                        "Failed to load vocabulary cards for \"{}\": {error:#}",
                        entry.title()
                    );
                    0
                }
            }
        };
        if count > 0 {
            summaries.push(BatchTranscriptSummary {
                entry: entry.clone(),
                card_count: count,
            });
        }
    }
    summaries
}

pub(super) fn export_apkg(request: ExportRequest) -> Result<ExportSummary> {
    let indices = ensure_required_indices(request.language, request.loaded_indices);
    let collector = CardCollector {
        settings: &request.settings,
        language: request.language,
        indices: &indices,
    };
    let mut cards = Vec::new();

    if let Some(current_snapshot) = &request.current
        && current_snapshot.folder.is_none()
    {
        collector.collect(
            DocumentCardsSource {
                document: &current_snapshot.document,
                lookups: &current_snapshot.lookups,
                title: &current_snapshot.title,
                created_at: current_snapshot.created_at,
            },
            &mut cards,
        );
    }

    for entry in request.history_entries {
        if let Some(current_snapshot) = &request.current
            && current_snapshot.folder.as_deref() == Some(entry.folder.as_path())
        {
            collector.collect(
                DocumentCardsSource {
                    document: &current_snapshot.document,
                    lookups: &current_snapshot.lookups,
                    title: &current_snapshot.title,
                    created_at: entry.created_at(),
                },
                &mut cards,
            );
            continue;
        }
        let (lookups, document) = entry
            .load_document_and_vocabulary()
            .with_context(|| {
                format!(
                    "Failed to load transcript and vocabulary cards for \"{}\"",
                    entry.title()
                )
            })?;
        let Some(document) = document else {
            continue;
        };
        collector.collect(
            DocumentCardsSource {
                document: &document,
                lookups: &lookups,
                title: entry.title(),
                created_at: entry.created_at(),
            },
            &mut cards,
        );
    }

    ensure!(!cards.is_empty(), Text::AnkiNoCardsSelected);
    let deck_count = apkg::write_apkg(
        &request.path,
        request.replace_existing,
        &request.settings,
        &cards,
    )?;
    Ok(ExportSummary {
        path: request.path,
        card_count: cards.len(),
        deck_count,
    })
}

#[derive(Clone, Copy)]
struct DocumentCardsSource<'a> {
    document: &'a Document,
    lookups: &'a [Lookup],
    title: &'a str,
    created_at: Duration,
}

struct CardCollector<'a> {
    settings: &'a AnkiSettings,
    language: DictionaryLanguage,
    indices: &'a [Option<Arc<PackIndex>>; DictionaryPack::ALL.len()],
}

impl CardCollector<'_> {
    fn collect(&self, source: DocumentCardsSource<'_>, out: &mut Vec<ExportCard>) {
        let deck_name = self.settings.deck_for_transcript(source.title);
        let source_tag = sanitize_tag(source.title);
        for lookup in source.lookups {
            let span = lookup.span();
            let Some(word_token) = source.document.word_at(span.row, span.start_column) else {
                continue;
            };
            if source.document.word_at(span.row, span.end_column).is_none() {
                continue;
            }
            let Some(entry) =
                dictionary::Entry::from_transcript(lookup.text(), self.language, self.indices)
            else {
                continue;
            };
            let sentence = extract_sentence(source.document, span);
            let guid = stable_guid(source.created_at, span.row, span.start_column, &entry.word);
            let mut tags = vec!["listenfolio".to_owned()];
            if !source_tag.is_empty() {
                tags.push(source_tag.clone());
            }
            let headword = entry.matched_headword().map(str::to_owned);
            let (senses, dictionary_source) = match entry.definition {
                Some(def) => (def.senses, Some(def.source_label)),
                None => (Vec::new(), None),
            };
            out.push(ExportCard {
                guid,
                deck_name: deck_name.clone(),
                word: entry.word,
                headword,
                senses,
                dictionary_source,
                sentence,
                source_title: source.title.to_owned(),
                timestamp: format_timestamp(word_token.start),
                tags,
            });
        }
    }
}

fn ensure_required_indices(
    language: DictionaryLanguage,
    mut indices: [Option<Arc<PackIndex>>; DictionaryPack::ALL.len()],
) -> [Option<Arc<PackIndex>>; DictionaryPack::ALL.len()] {
    for pack in language.required_packs() {
        let slot = pack as usize;
        if indices[slot].is_none() && pack.is_installed() {
            match pack.load() {
                Ok(index) => indices[slot] = Some(Arc::new(index)),
                Err(error) => {
                    log::warn!(
                        target: "Anki",
                        "Failed to load offline dictionary {}: {error:#}",
                        pack.id()
                    );
                }
            }
        }
    }
    indices
}

pub(super) fn extract_sentence(document: &Document, span: WordSpan) -> Option<SentenceParts> {
    let segment = document.transcript.segments.get(span.row)?;
    if span.start_column > span.end_column || span.end_column >= segment.words.len() {
        return None;
    }

    let mut start = span.start_column;
    while start > 0 && span.start_column - start < SENTENCE_WINDOW_WORDS {
        if ends_sentence(&segment.words[start - 1].text) {
            break;
        }
        start -= 1;
    }

    let mut end = span.end_column;
    while end + 1 < segment.words.len() && end - span.end_column < SENTENCE_WINDOW_WORDS {
        if ends_sentence(&segment.words[end].text) {
            break;
        }
        end += 1;
    }

    let mut before = String::new();
    for (offset, word) in segment.words[start..span.start_column].iter().enumerate() {
        if offset > 0 && word.space_before {
            before.push(' ');
        }
        before.push_str(&word.text);
    }

    let first_word = &segment.words[span.start_column];
    if span.start_column > start && first_word.space_before {
        before.push(' ');
    }

    let raw_target = document.range_text(span)?;
    let (lead, core, trail) = super::document::split_outer_punctuation(&raw_target);
    before.push_str(lead);
    let target_core = (!core.is_empty()).then(|| core.to_owned());
    let mut after = String::from(trail);
    let target = target_core.unwrap_or(raw_target);
    for word in &segment.words[(span.end_column + 1)..=end] {
        if word.space_before {
            after.push(' ');
        }
        after.push_str(&word.text);
    }

    Some(SentenceParts {
        before,
        target,
        after,
    })
}

fn ends_sentence(token: &str) -> bool {
    let trimmed = token.trim_end_matches(['"', '\'', '”', '’', ')', ']', '」', '』']);
    trimmed.ends_with(['.', '!', '?', '。', '！', '？'])
}

fn format_timestamp(time: Duration) -> String {
    let total = time.as_secs();
    let hours = total / 3600;
    let minutes = total / 60 % 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn stable_guid(created_at: Duration, row: usize, column: usize, word: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"listenfolio-anki-v1:");
    hasher.update(created_at.as_nanos().to_le_bytes());
    hasher.update((row as u64).to_le_bytes());
    hasher.update((column as u64).to_le_bytes());
    hasher.update(word.to_ascii_lowercase().as_bytes());
    let digest = hasher.finalize();
    let mut guid = String::with_capacity(16);
    for byte in &digest[..8] {
        let _ = write!(&mut guid, "{byte:02x}");
    }
    guid
}

fn sanitize_deck_segment(raw: &str) -> String {
    raw.replace("::", " - ")
        .replace(['\r', '\n', '\t'], " ")
        .trim_matches(|ch: char| ch.is_whitespace() || ch == ':')
        .to_owned()
}

fn sanitize_tag(raw: &str) -> String {
    let mut tag = String::new();
    let mut last_underscore = false;
    for ch in raw.chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            tag.push(ch);
            last_underscore = false;
        } else if !last_underscore && !tag.is_empty() {
            tag.push('_');
            last_underscore = true;
        }
    }
    tag.trim_matches('_').chars().take(48).collect()
}

pub(super) fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            '\u{001f}' => {}
            other => escaped.push(other),
        }
    }
    escaped
}

pub(super) fn render_templates(settings: &AnkiSettings) -> (String, String, String) {
    let headword_block = if settings.show_headword {
        "{{#Headword}}<div class=\"lf-headword\">→ {{Headword}}</div>{{/Headword}}"
    } else {
        ""
    };
    let source_block = if settings.show_source {
        "{{#Source}}<div class=\"lf-source\">{{Source}}{{#Timestamp}} · {{Timestamp}}{{/Timestamp}}</div>{{/Source}}"
    } else {
        ""
    };
    let sentence_block = if settings.show_sentence || settings.preset.requires_sentence() {
        "{{#Sentence}}<div class=\"lf-sentence\">{{Sentence}}</div>{{/Sentence}}"
    } else {
        ""
    };
    let definition_block = "{{#Definition}}<div class=\"lf-defs\">{{Definition}}</div>{{/Definition}}{{#DictionarySource}}<div class=\"lf-dict-src\">{{DictionarySource}}</div>{{/DictionarySource}}";

    let (front, back) = match settings.preset {
        CardPreset::WordFirst => {
            let front_sentence = if settings.show_sentence {
                "{{#Sentence}}<div class=\"lf-sentence lf-sentence-sub\">{{Sentence}}</div>{{/Sentence}}"
            } else {
                ""
            };
            let front = format!(
                "<div class=\"lf-card\"><div class=\"lf-word\">{{{{Word}}}}</div>{front_sentence}</div>"
            );
            let back = format!(
                "<div class=\"lf-card\"><div class=\"lf-word\">{{{{Word}}}}</div>{headword_block}<hr class=\"lf-divider\">{definition_block}{sentence_block}{source_block}</div>"
            );
            (front, back)
        }
        CardPreset::SentenceFirst | CardPreset::Cloze => {
            let prompt = if matches!(settings.preset, CardPreset::Cloze) {
                "{{SentenceCloze}}"
            } else {
                "{{Sentence}}"
            };
            let front = format!(
                "<div class=\"lf-card\"><div class=\"lf-sentence lf-sentence-main\">{prompt}</div>{source_block}</div>"
            );
            let back = format!(
                "<div class=\"lf-card\"><div class=\"lf-sentence lf-sentence-main\">{{{{Sentence}}}}</div><hr class=\"lf-divider\"><div class=\"lf-word lf-word-sub\">{{{{Word}}}}</div>{headword_block}{definition_block}{source_block}</div>"
            );
            (front, back)
        }
    };

    let css = build_css(settings);
    (front, back, css)
}

fn build_css(settings: &AnkiSettings) -> String {
    let font_family = match settings.theme {
        CardStyleTheme::Classic => "Georgia, 'Noto Serif TC', 'Times New Roman', serif",
        CardStyleTheme::Clean | CardStyleTheme::Compact => {
            "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Microsoft JhengHei', sans-serif"
        }
    };
    let text_align = match settings.theme {
        CardStyleTheme::Classic => "center",
        CardStyleTheme::Clean | CardStyleTheme::Compact => "left",
    };
    let card_padding = match settings.theme {
        CardStyleTheme::Compact => "18px 20px",
        CardStyleTheme::Clean | CardStyleTheme::Classic => "26px 28px",
    };
    let card_radius = match settings.theme {
        CardStyleTheme::Compact => "8px",
        CardStyleTheme::Clean | CardStyleTheme::Classic => "12px",
    };
    let base_px = settings.font_size.base_px() as u32;
    let word_px = settings.font_size.word_px() as u32;
    let sub_word_px = (word_px * 3 / 4).max(18);
    let accent_light = format!("#{:06x}", settings.accent.light_hex());
    let accent_dark = format!("#{:06x}", settings.accent.dark_hex());
    let tint_light = settings.accent.light_tint_css();
    let tint_dark = settings.accent.dark_tint_css();

    format!(
        r#".card {{
  font-family: {font_family};
  font-size: {base_px}px;
  line-height: 1.6;
  color: #262626;
  background-color: #f7f7f7;
  margin: 0;
  padding: 20px 14px;
  text-align: {text_align};
}}
.lf-card {{
  max-width: 560px;
  margin: 0 auto;
  padding: {card_padding};
  background: #ffffff;
  border: 1px solid #e5e5e5;
  border-radius: {card_radius};
}}
.lf-word {{
  font-size: {word_px}px;
  font-weight: 700;
  line-height: 1.25;
  color: {accent_light};
  letter-spacing: -0.01em;
}}
.lf-word-sub {{
  font-size: {sub_word_px}px;
}}
.lf-headword {{
  margin-top: 4px;
  font-size: 0.82em;
  color: #6b6b6b;
}}
.lf-divider {{
  border: none;
  border-top: 1px solid #e8e8e8;
  margin: 16px 0;
}}
.lf-defs {{
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 8px;
}}
.lf-sense {{
  line-height: 1.55;
}}
.lf-dict-src {{
  margin-top: 8px;
  font-size: 0.78em;
  color: #6b6b6b;
}}
.lf-sentence {{
  margin-top: 14px;
  padding: 12px 14px;
  background: #f7f7f7;
  border-radius: 8px;
  font-size: 0.96em;
  line-height: 1.65;
}}
.lf-sentence-main {{
  margin-top: 0;
  padding: 0;
  background: transparent;
  font-size: 1.12em;
}}
.lf-sentence-sub {{
  margin-top: 14px;
}}
.lf-target {{
  color: {accent_light};
  background: {tint_light};
  padding: 1px 5px;
  border-radius: 4px;
  font-weight: 600;
}}
.lf-blank {{
  display: inline-block;
  min-width: 64px;
  text-align: center;
  color: {accent_light};
  border-bottom: 2px solid {accent_light};
  font-weight: 600;
  padding: 0 4px;
}}
.lf-source {{
  margin-top: 16px;
  font-size: 0.78em;
  color: #6b6b6b;
}}
.card.nightMode,
.card.night_mode {{
  color: #e9e9e9;
  background-color: #191919;
}}
.nightMode .lf-card,
.night_mode .lf-card {{
  background: #222222;
  border-color: #333333;
}}
.nightMode .lf-word,
.night_mode .lf-word {{
  color: {accent_dark};
}}
.nightMode .lf-headword,
.nightMode .lf-dict-src,
.nightMode .lf-source,
.night_mode .lf-headword,
.night_mode .lf-dict-src,
.night_mode .lf-source {{
  color: #a3a3a3;
}}
.nightMode .lf-divider,
.night_mode .lf-divider {{
  border-top-color: #333333;
}}
.nightMode .lf-sentence,
.night_mode .lf-sentence {{
  background: #191919;
}}
.nightMode .lf-sentence-main,
.night_mode .lf-sentence-main {{
  background: transparent;
}}
.nightMode .lf-target,
.night_mode .lf-target {{
  color: {accent_dark};
  background: {tint_dark};
}}
.nightMode .lf-blank,
.night_mode .lf-blank {{
  color: {accent_dark};
  border-bottom-color: {accent_dark};
}}
"#
    )
}

impl Workspace {
    pub(super) fn update_anki_settings(
        &mut self,
        update: impl FnOnce(&mut AnkiSettings),
        cx: &mut GpuiContext<Self>,
    ) {
        let mut next = self.anki_settings.clone();
        update(&mut next);
        if next == self.anki_settings {
            if self.save_errors.anki_settings {
                self.save_errors.anki_settings = false;
                cx.notify();
            }
            return;
        }
        if let Err(error) = next.save() {
            log::warn!(target: "Settings", "Failed to save Anki settings: {error}");
            self.save_errors.anki_settings = true;
            cx.notify();
            return;
        }
        self.anki_settings = next;
        self.save_errors.anki_settings = false;
        cx.notify();
    }

    pub(super) fn commit_anki_deck_name(&mut self, cx: &mut GpuiContext<Self>) {
        let text = self.anki_deck_input.read(cx).text().trim().to_owned();
        let next_name = if text.is_empty() {
            AnkiSettings::default().deck_name
        } else {
            text
        };
        self.anki_deck_input.update(cx, |input, cx| {
            if input.text() != next_name {
                input.edit_text(&next_name, cx);
            }
        });
        self.update_anki_settings(|settings| settings.deck_name = next_name, cx);
    }

    pub(super) fn reset_anki_settings(&mut self, cx: &mut GpuiContext<Self>) {
        let defaults = AnkiSettings::default();
        if let Err(error) = defaults.save() {
            log::warn!(target: "Settings", "Failed to reset Anki settings: {error}");
            self.save_errors.anki_settings = true;
            cx.notify();
            return;
        }
        self.anki_deck_input.update(cx, |input, cx| {
            input.edit_text(&defaults.deck_name, cx);
        });
        self.anki_settings = defaults;
        self.save_errors.anki_settings = false;
        cx.notify();
    }

    pub(super) fn open_anki_export_modal(
        &mut self,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut GpuiContext<Self>,
    ) {
        if self
            .anki_export_modal
            .as_ref()
            .is_some_and(|modal| modal.exporting)
        {
            return;
        }
        self.phrase_popover = None;
        self.ensure_dictionaries_loaded(cx);
        let has_current = self.transcript.is_some();
        let default_scope = if has_current && !self.vocabulary.is_empty() {
            ui::AnkiExportScope::Current
        } else {
            ui::AnkiExportScope::Batch
        };
        let include_unsaved_current =
            has_current && self.active_entry.is_none() && !self.vocabulary.is_empty();
        let modal = ui::AnkiExportModal::new(
            default_scope,
            include_unsaved_current,
            return_focus,
            cx,
        );
        window.focus(&modal.focus, cx);
        self.anki_export_modal = Some(modal);

        self.anki_scan_request = self.anki_scan_request.wrapping_add(1);
        let request_id = self.anki_scan_request;
        let history = self.history.clone();
        let active = self
            .active_entry
            .as_ref()
            .map(|entry| (entry.folder.clone(), self.vocabulary.len()));
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let summaries = scan_batch_summaries(
                    &history,
                    active.as_ref().map(|(folder, count)| (folder.as_path(), *count)),
                );
                let _ = sender.try_send(Message::AnkiBatchScanned(request_id, summaries));
            })
            .detach();
        cx.notify();
    }

    pub(super) fn close_anki_export_modal(&mut self, window: &mut Window, cx: &mut GpuiContext<Self>) {
        if self
            .anki_export_modal
            .as_ref()
            .is_some_and(|modal| modal.exporting)
        {
            return;
        }
        let return_focus = self
            .anki_export_modal
            .take()
            .and_then(|modal| modal.return_focus);
        if let Some(target) = return_focus {
            window.focus(&target, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn start_anki_export(&mut self, cx: &mut GpuiContext<Self>) {
        let Some(modal) = self.anki_export_modal.as_ref() else {
            return;
        };
        if modal.exporting {
            return;
        }
        let scope = modal.scope;
        let current_snapshot = self
            .transcript
            .as_ref()
            .filter(|_| !self.vocabulary.is_empty())
            .map(|document| CurrentTranscriptSnapshot {
                folder: self.active_entry.as_ref().map(|entry| entry.folder.clone()),
                title: self.document_title().to_owned(),
                created_at: self
                    .active_entry
                    .as_ref()
                    .map_or(Duration::ZERO, HistoryEntry::created_at),
                document: Arc::clone(document),
                lookups: self
                    .vocabulary
                    .iter()
                    .map(|card| card.lookup.clone())
                    .collect(),
            });

        let (export_current, history_entries, suggested_stem) = match scope {
            ui::AnkiExportScope::Current => {
                let history_entries = if current_snapshot.is_some() {
                    self.active_entry.clone().into_iter().collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                (current_snapshot, history_entries, self.document_title().to_owned())
            }
            ui::AnkiExportScope::Batch => {
                let entries = modal
                    .summaries
                    .iter()
                    .filter(|item| modal.selected_folders.contains(&item.entry.folder))
                    .map(|item| item.entry.clone())
                    .collect::<Vec<_>>();
                let current = if modal.include_unsaved_current {
                    current_snapshot
                } else {
                    current_snapshot.filter(|snap| {
                        snap.folder
                            .as_ref()
                            .is_some_and(|folder| modal.selected_folders.contains(folder))
                    })
                };
                let stem = self.anki_settings.effective_deck_name().to_owned();
                (current, entries, stem)
            }
        };

        let no_cards_message = self.locale.text(Text::AnkiNoCardsSelected).to_owned();
        if export_current.is_none() && history_entries.is_empty() {
            if let Some(modal) = &mut self.anki_export_modal {
                modal.error = Some(no_cards_message);
            }
            cx.notify();
            return;
        }

        if let Some(modal) = &mut self.anki_export_modal {
            modal.exporting = true;
            modal.error = None;
            modal.completed = None;
        }

        self.anki_export_request = self.anki_export_request.wrapping_add(1);
        let export_request_id = self.anki_export_request;
        let filename = format!("{}.apkg", sanitize_filename(&suggested_stem));
        let directory = crate::app_dirs::downloads_dir()
            .filter(|path| path.is_dir())
            .or_else(|| {
                self.active_entry
                    .as_ref()
                    .map(|entry| entry.folder.clone())
                    .filter(|path| path.is_dir())
            })
            .unwrap_or_else(std::env::temp_dir);
        let destination = cx.prompt_for_new_path(&directory, Some(&filename));
        let settings = self.anki_settings.clone();
        let language = self.dictionary_language;
        let indices = self.dictionary_indices.clone();
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = async {
                    let Some(mut path) = destination.await?? else {
                        return Ok(None);
                    };
                    let append_extension = path.extension().is_none();
                    if append_extension {
                        path.set_extension("apkg");
                    } else if !path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("apkg"))
                    {
                        anyhow::bail!(Text::AnkiExportExtension);
                    }
                    export_apkg(ExportRequest {
                        path,
                        replace_existing: !append_extension,
                        settings,
                        language,
                        loaded_indices: indices,
                        current: export_current,
                        history_entries,
                    })
                    .map(Some)
                }
                .await;
                let _ = sender.try_send(Message::AnkiExported(export_request_id, result));
            })
            .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use listenfolio_transcription::transcript::{Segment, Transcript, Word};

    fn sample_word(text: &str, space_before: bool, ms: u64) -> Word {
        Word {
            text: text.to_owned(),
            space_before,
            start: Duration::from_millis(ms),
            end: Duration::from_millis(ms + 250),
            confidence: None,
            alternative: None,
        }
    }

    #[test]
    fn settings_round_trip_in_directory() -> io::Result<()> {
        let sandbox = tempfile::tempdir()?;
        let settings = AnkiSettings {
            preset: CardPreset::Cloze,
            theme: CardStyleTheme::Classic,
            font_size: CardFontSize::Large,
            accent: CardAccent::Green,
            show_sentence: false,
            highlight_word: false,
            show_headword: false,
            show_source: false,
            deck_name: "English Study".to_owned(),
            subdeck_per_transcript: false,
        };
        settings.save_to(sandbox.path())?;
        assert_eq!(AnkiSettings::load_from(sandbox.path())?, settings);
        Ok(())
    }

    #[test]
    fn extracts_single_sentence_around_clicked_word() {
        let doc = Document::from_paragraphs(Transcript {
            duration: Duration::from_secs(10),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(10),
                words: vec![
                    sample_word("First", false, 0),
                    sample_word("sentence.", true, 500),
                    sample_word("Stay", true, 1200),
                    sample_word("resilient,", true, 1600),
                    sample_word("always!", true, 2100),
                    sample_word("Third", true, 3000),
                    sample_word("line.", true, 3500),
                ],
            }],
        });

        let parts = extract_sentence(&doc, WordSpan::single(0, 3)).expect("sentence extracted");
        assert_eq!(parts.before, "Stay ");
        assert_eq!(parts.target, "resilient");
        assert_eq!(parts.after, ", always!");
    }

    #[test]
    fn extracts_sentence_for_contiguous_and_separable_phrases() {
        let doc = Document::from_paragraphs(Transcript {
            duration: Duration::from_secs(12),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(12),
                words: vec![
                    sample_word("Intro.", false, 0),
                    sample_word("I", true, 500),
                    sample_word("can't", true, 800),
                    sample_word("\"put", true, 1100),
                    sample_word("up", true, 1400),
                    sample_word("with\"", true, 1700),
                    sample_word("this!", true, 2000),
                    sample_word("She", true, 2600),
                    sample_word("picked", true, 2900),
                    sample_word("it", true, 3200),
                    sample_word("up,", true, 3500),
                    sample_word("quickly.", true, 3800),
                ],
            }],
        });

        let contiguous = extract_sentence(
            &doc,
            WordSpan {
                row: 0,
                start_column: 3,
                end_column: 5,
            },
        )
        .expect("contiguous phrase sentence extracted");
        assert_eq!(contiguous.before, "I can't \"");
        assert_eq!(contiguous.target, "put up with");
        assert_eq!(contiguous.after, "\" this!");

        let separable = extract_sentence(
            &doc,
            WordSpan {
                row: 0,
                start_column: 8,
                end_column: 10,
            },
        )
        .expect("separable phrase sentence extracted");
        assert_eq!(separable.before, "She ");
        assert_eq!(separable.target, "picked it up");
        assert_eq!(separable.after, ", quickly.");
        assert_eq!(
            format!("{}{{{{c1::{}}}}}{}", separable.before, separable.target, separable.after),
            "She {{c1::picked it up}}, quickly."
        );
    }

    #[test]
    fn deck_name_handles_subdeck_and_sanitization() {
        let mut settings = AnkiSettings::default();
        assert_eq!(
            settings.deck_for_transcript("A::B\nTalk"),
            "ListenFolio::A - B Talk"
        );
        settings.deck_name = "English:".to_owned();
        assert_eq!(
            settings.deck_for_transcript(":Episode 1:"),
            "English::Episode 1"
        );
        settings.subdeck_per_transcript = false;
        assert_eq!(settings.deck_for_transcript("Anything"), "English");
    }

    #[test]
    fn night_mode_css_uses_compound_card_selector_and_escape_strips_field_separator() {
        let (_, _, css) = render_templates(&AnkiSettings::default());
        assert!(css.contains(".card.nightMode"));
        assert!(css.contains(".card.night_mode"));
        assert!(!css.contains(".nightMode .card"));
        assert!(!css.contains(".night_mode .card"));
        assert_eq!(escape_html("a\x1fb<c>"), "ab&lt;c&gt;");
    }

    #[test]
    fn apkg_export_builds_valid_archive() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let output = sandbox.path().join("deck.apkg");
        let settings = AnkiSettings::default();
        let cards = vec![ExportCard {
            guid: "abcdef0123456789".to_owned(),
            deck_name: "ListenFolio::Demo".to_owned(),
            word: "resilient".to_owned(),
            headword: Some("resilience".to_owned()),
            senses: vec!["adj. able to recover quickly".to_owned()],
            dictionary_source: Some(Locale::English.text(Text::DictSourceWordNet)),
            sentence: Some(SentenceParts {
                before: "Stay ".to_owned(),
                target: "resilient".to_owned(),
                after: " every day.".to_owned(),
            }),
            source_title: "Demo".to_owned(),
            timestamp: "00:12".to_owned(),
            tags: vec!["listenfolio".to_owned(), "Demo".to_owned()],
        }];

        let deck_count = apkg::write_apkg(&output, true, &settings, &cards)?;
        assert_eq!(deck_count, 1);
        assert!(output.is_file());

        let bytes = fs::read(&output)?;
        let entries = futures_lite::future::block_on(async {
            use futures_lite::io::{AsyncReadExt as _, Cursor};
            let mut reader =
                async_zip::base::read1::seek::ZipArchiveReader::open(Cursor::new(bytes)).await?;
            let mut db_bytes = Vec::new();
            let mut media_text = String::new();
            for idx in 0..reader.cdrs().len() {
                let name = reader.cdrs()[idx]
                    .insecure_file_name
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let mut entry_reader = reader.file(idx).await?;
                if name == "collection.anki2" {
                    entry_reader.read_to_end(&mut db_bytes).await?;
                } else if name == "media" {
                    entry_reader.read_to_string(&mut media_text).await?;
                }
            }
            anyhow::Ok((db_bytes, media_text))
        })?;

        assert_eq!(entries.1, "{}");
        let db_path = sandbox.path().join("extracted.anki2");
        fs::write(&db_path, &entries.0)?;
        let conn = rusqlite::Connection::open(&db_path)?;
        let note_count: i64 = conn.query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))?;
        let card_count: i64 = conn.query_row("SELECT COUNT(*) FROM cards", [], |row| row.get(0))?;
        let (sfld, csum, tags, flds): (String, i64, String, String) = conn.query_row(
            "SELECT sfld, csum, tags, flds FROM notes LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        assert_eq!(note_count, 1);
        assert_eq!(card_count, 1);
        assert_eq!(sfld, "resilient");
        assert_eq!(csum, 0xd196_4f12_i64);
        assert!(tags.contains("listenfolio"));
        assert!(flds.contains("lf-target"));
        assert!(flds.contains("lf-blank"));
        assert_eq!(flds.split('\x1f').count(), 8);

        let cloze_output = sandbox.path().join("cloze.apkg");
        let cloze_settings = AnkiSettings {
            preset: CardPreset::Cloze,
            ..AnkiSettings::default()
        };
        apkg::write_apkg(&cloze_output, true, &cloze_settings, &cards)?;
        let read_mid_and_models = |path: &Path| -> Result<(i64, serde_json::Value)> {
            let bytes = fs::read(path)?;
            let db_bytes = futures_lite::future::block_on(async {
                use futures_lite::io::{AsyncReadExt as _, Cursor};
                let mut reader =
                    async_zip::base::read1::seek::ZipArchiveReader::open(Cursor::new(bytes))
                        .await?;
                let mut out = Vec::new();
                for idx in 0..reader.cdrs().len() {
                    if reader.cdrs()[idx].insecure_file_name.as_str() == Some("collection.anki2") {
                        reader.file(idx).await?.read_to_end(&mut out).await?;
                    }
                }
                anyhow::Ok(out)
            })?;
            let tmp = sandbox.path().join(format!(
                "check-{}.anki2",
                path.file_stem().unwrap().to_string_lossy()
            ));
            fs::write(&tmp, &db_bytes)?;
            let conn = rusqlite::Connection::open(&tmp)?;
            let mid: i64 = conn.query_row("SELECT mid FROM notes LIMIT 1", [], |r| r.get(0))?;
            let models: String = conn.query_row("SELECT models FROM col LIMIT 1", [], |r| r.get(0))?;
            Ok((mid, serde_json::from_str(&models)?))
        };
        let (word_mid, word_models) = read_mid_and_models(&output)?;
        let (cloze_mid, cloze_models) = read_mid_and_models(&cloze_output)?;
        assert_ne!(word_mid, cloze_mid);
        assert!(word_models.get(word_mid.to_string()).is_some());
        assert!(cloze_models.get(cloze_mid.to_string()).is_some());
        assert_ne!(
            word_models[word_mid.to_string()]["name"],
            cloze_models[cloze_mid.to_string()]["name"]
        );
        Ok(())
    }

    #[test]
    fn export_apkg_loads_history_entry_under_lock_and_rejects_empty_selection() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let audio = sandbox.path().join("sample.mp3");
        fs::write(&audio, b"mp3")?;
        let transcript = Transcript {
            duration: Duration::from_secs(4),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(4),
                words: vec![
                    Word {
                        text: "Hello".into(),
                        space_before: false,
                        start: Duration::ZERO,
                        end: Duration::from_secs(2),
                        confidence: None,
                        alternative: None,
                    },
                    Word {
                        text: "world.".into(),
                        space_before: true,
                        start: Duration::from_secs(2),
                        end: Duration::from_secs(4),
                        confidence: None,
                        alternative: None,
                    },
                ],
            }],
        };
        let entry = crate::app::history::store(
            sandbox.path(),
            &crate::import::Source::Local {
                path: audio.clone(),
                title: None,
                hints: None,
            },
            &crate::import::Audio::from_path(audio),
            &transcript,
            None,
        )?;
        let lookup: Lookup = serde_json::from_value(serde_json::json!({
            "row": 0,
            "column": 1,
            "text": "world"
        }))?;
        entry.update_vocabulary(std::iter::once(&lookup), None)?;

        let out = sandbox.path().join("locked.apkg");
        let summary = export_apkg(ExportRequest {
            path: out.clone(),
            replace_existing: true,
            settings: AnkiSettings::default(),
            language: DictionaryLanguage::TraditionalChinese,
            loaded_indices: [None, None, None],
            current: None,
            history_entries: vec![entry],
        })?;
        assert_eq!(summary.card_count, 1);
        assert!(out.is_file());

        let empty_err = export_apkg(ExportRequest {
            path: sandbox.path().join("empty.apkg"),
            replace_existing: true,
            settings: AnkiSettings::default(),
            language: DictionaryLanguage::TraditionalChinese,
            loaded_indices: [None, None, None],
            current: None,
            history_entries: Vec::new(),
        })
        .unwrap_err();
        assert_eq!(
            empty_err.downcast_ref::<crate::i18n::Text>(),
            Some(&crate::i18n::Text::AnkiNoCardsSelected)
        );
        Ok(())
    }
}
