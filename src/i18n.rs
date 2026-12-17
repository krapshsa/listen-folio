use crate::app_dirs;
use std::{collections::BTreeMap, fmt, io, path::Path, sync::OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Locale {
    English,
    #[default]
    TraditionalChinese,
    SimplifiedChinese,
    Japanese,
}

impl Locale {
    pub(crate) const ALL: [Self; 4] = [
        Self::English,
        Self::TraditionalChinese,
        Self::SimplifiedChinese,
        Self::Japanese,
    ];

    pub(crate) const fn tag(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::TraditionalChinese => "zh-Hant",
            Self::SimplifiedChinese => "zh-Hans",
            Self::Japanese => "ja",
        }
    }

    pub(crate) fn name(self) -> &'static str {
        self.text(Text::LocaleName)
    }

    pub(crate) fn preferred() -> Self {
        match app_dirs::config_dir().and_then(|dir| Self::load(&dir)) {
            Ok(locale) => locale,
            Err(error) => {
                log::warn!(
                    target: "Settings",
                    "Failed to read interface language preference: {error}"
                );
                Self::default()
            }
        }
    }

    pub(crate) fn save(self) -> io::Result<()> {
        self.save_to(&app_dirs::config_dir()?)
    }

    fn load(directory: &Path) -> io::Result<Self> {
        Ok(app_dirs::read_config_in(directory, "locale")?
            .and_then(|saved| {
                Self::ALL
                    .into_iter()
                    .find(|locale| locale.tag() == saved.trim())
            })
            .unwrap_or_default())
    }

    fn save_to(self, directory: &Path) -> io::Result<()> {
        app_dirs::write_atomic(&directory.join("locale"), self.tag().as_bytes())
    }
}

macro_rules! define_texts {
    ($($key:ident,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Text {
            $($key,)*
        }

        impl Text {
            const KEYS: &'static [(Self, &'static str)] = &[
                $((Self::$key, stringify!($key)),)*
            ];
        }
    };
}

define_texts! {
    LocaleName,
    InterfaceLanguage,
    InterfaceLanguageHint,
    LanguageSaveFailed,
    ClickBehavior,
    ClickBehaviorHint,
    RadialLabeled,
    RadialLabeledHint,
    RadialCompact,
    RadialCompactHint,
    RadialStyleSaveFailed,
    DarkTheme,
    LightTheme,
    DiagnosticLog,
    OpenLog,
    LogUnavailable,
    Checking,
    RecheckTools,
    HideVocabulary,
    ShowVocabulary,
    VocabularyNeedsTranscript,
    Vocabulary,
    VocabularyEmpty,
    Headword,
    PhraseSuggestions,
    PhraseSuggestionTip,
    NoDefinition,
    DictionaryNotDownloaded,
    DictionaryNotInstalledHint,
    DictionaryLoading,
    DictionaryPreparing,
    OpenDictionarySettings,
    PlayAt,
    OnlineDictCambridge,
    OnlineDictOxford,
    OnlineDictMerriamWebster,
    OnlineDictYahooTw,
    OnlineDictYoudao,
    OnlineDictYoudaoBadge,
    OnlineDictWeblio,
    OnlineDictEijiro,
    OnlineDictEijiroBadge,
    DictSourceWordNet,
    DictSourceEcdictTraditional,
    DictSourceEcdictSimplified,
    DictSourceEjdict,
    Dictionary,
    DictionaryLanguage,
    DictionaryLanguageHint,
    DictionaryLanguageSaveFailed,
    DictLangEnglish,
    DictLangEnglishHint,
    DictLangTraditionalChinese,
    DictLangTraditionalChineseHint,
    DictLangSimplifiedChinese,
    DictLangSimplifiedChineseHint,
    DictLangJapanese,
    DictLangJapaneseHint,
    OfflineDictionaries,
    OfflineDictionariesHint,
    DictPackWordNet,
    DictPackWordNetDesc,
    DictPackEcdict,
    DictPackEcdictDesc,
    DictPackEjdict,
    DictPackEjdictDesc,
    Download,
    Indexing,
    DownloadItemFailed,
    DictionaryPackRemoveFailed,
    OpenOnYouTube,
    OpenOnX,
    OpenSourceUrl,
    DeleteVocabularyCard,
    Retry,
    VocabularyLoadFailed,
    VocabularySaveFailed,
    VocabularyDeleteFailed,
    MediaTranscription,
    NewTranscript,
    StoppingTranscription,
    ResolvingVideo,
    ResolvingVideoDetail,
    DownloadingAudio,
    DownloadingVideo,
    DownloadingVideoStream,
    DownloadingAudioStream,
    ConnectingStream,
    MergingVideo,
    MergingVideoDetail,
    ExtractingAudio,
    ExtractingAudioDetail,
    Transcribing,
    PreparingTranscription,
    LoadingModelDetail,
    MediaFile,
    WebMedia,
    StopTranscription,
    TranscriptionStopped,
    RetryOrChangeSource,
    WaitingForModel,
    DropMedia,
    SupportedMedia,
    ChangeFile,
    ChooseFile,
    RetryTranscription,
    OrUseUrl,
    ImportUrl,
    UrlPlaceholder,
    LoadingPreview,
    LoadingPreviewDetail,
    PreviewTitleLabel,
    PreviewTitlePlaceholder,
    PreviewDetectedLanguage,
    PreviewSelectVideo,
    PreviewSubtitleSection,
    PreviewUseSourceSubtitles,
    PreviewUseSourceSubtitlesHint,
    PreviewUseSpeechModelOnly,
    PreviewUseSpeechModelOnlyHint,
    PreviewNoOriginalSubtitles,
    PreviewContextLabel,
    PreviewContextHint,
    PreviewContextPlaceholder,
    PreviewContextSkippedWithSubtitles,
    PreviewContextLoadFile,
    PreviewContextClear,
    PreviewContextChars,
    ChooseContextFile,
    ContextFileFilter,
    ContextFileTooLarge,
    ContextFileReadFailed,
    StartTranscription,
    ChangeUrl,
    CorrectionPlaceholder,
    RenamePlaceholder,
    Audio,
    Transcript,
    Segment,
    Segments,
    SavingCorrections,
    SavingTranscriptAndMedia,
    EditShortcuts,
    WordEditShortcuts,
    IncludePreviousWord,
    IncludeNextWord,
    WordGestures,
    RetrySave,
    NoSpeech,
    Saving,
    Export,
    ExportPlain,
    ExportSubtitles,
    LoadingVideo,
    VideoSizeHidden,
    VideoSizeSmall,
    VideoSizeMedium,
    VideoSizeLarge,
    VideoSizeHiddenTip,
    VideoSizeSmallTip,
    VideoSizeMediumTip,
    VideoSizeLargeTip,
    ExitFullscreenTip,
    PlaybackSpeed,
    DecreaseSpeed,
    IncreaseSpeed,
    Pause,
    Play,
    PlayFromStart,
    FollowPlayback,
    Copy,
    Copied,
    Edit,
    PlayHere,
    LookUp,
    Cancel,
    Delete,
    Save,
    ModelMissing,
    DownloadSelectedModel,
    Settings,
    General,
    OpenSettings,
    SetupNoticeModelAndTools,
    SetupNoticeModel,
    SetupNoticeTools,
    SpeechModel,
    ModelSetupHint,
    MediaTools,
    MediaToolsHint,
    DownloadAllTools,
    Recommended,
    Downloaded,
    RemoveModel,
    ModelTranscribe2NanoDesc,
    ModelTranscribe2Desc,
    DownloadModel,
    ModelNotDownloaded,
    PreviewModelSection,
    PreviewNoReadyModel,
    LocalMediaLabel,
    EtaFinishingSoon,
    EtaSeconds,
    EtaMinutes,
    EtaHours,
    EtaHoursMinutes,
    AlternativeSuggestion,
    ModelSlowWarning,
    GpuNoticeRunFailedTitle,
    AccelerationDetails,
    TranscribingWithGpu,
    TranscribingWithCpu,
    TranscribingWithCpuAfterFallback,
    Later,
    VerificationFailed,
    DownloadAgain,
    Downloading,
    Ready,
    PreparingFailed,
    RetryDownload,
    Preparing,
    Installing,
    RetryAcceleration,
    Environment,
    ModelRequired,
    ModelDownloading,
    ModelNeedsAttention,
    ImportLimited,
    UpdatesAvailable,
    UpdateAvailable,
    FfmpegDescription,
    YtDlpDescription,
    QuickJsDescription,
    CpuAfterRunFailed,
    ViewDiagnosticLog,
    ToolMissing,
    ToolUnusable,
    DownloadFfmpeg,
    DownloadYtDlp,
    DownloadQuickJs,
    Update,
    ToolDownloadFailed,
    LoadingHistory,
    Opening,
    Deleting,
    MoreActionsFor,
    Rename,
    OpenFolder,
    DeleteTranscript,
    RenameTitle,
    DeleteTitle,
    DeleteConsequences,
    UnknownTime,
    SavedPath,
    SupportedMediaFilter,
    ChooseMedia,
    OneMediaFile,
    UnsupportedFile,
    InvalidUrl,
    UrlCredentials,
    XNoVideo,
    XLoginRequired,
    WebNoMedia,
    WebPreviewFailed,
    WebLoginRequired,
    WebRateLimited,
    WebLiveUnavailable,
    WebSelectionChanged,
    PickerFailed,
    ModelFailed,
    MediaPreparationFailed,
    FfmpegMissing,
    YtDlpMissing,
    QuickJsMissing,
    HistoryLoadFailed,
    HistoryOpenFailed,
    HistorySaveFailed,
    HistoryDeleteFailed,
    HistoryCleanupFailed,
    HistoryRenameFailed,
    DuplicateName,
    InvalidName,
    NameTooLong,
    EditSaveFailed,
    ExportFailed,
    ExportExtension,
    SubtitleChanged,
    SubtitleReadFailed,
    TranscriptionFailed,
    PlaybackFailed,
    VideoFailed,
    EmptyCorrection,
    AnkiTab,
    ExportAnki,
    ExportAnkiMenu,
    AnkiCardStyle,
    AnkiCardStyleHint,
    AnkiResetDefaults,
    AnkiSettingsSaveFailed,
    AnkiCardPreset,
    AnkiPresetWordFirst,
    AnkiPresetWordFirstHint,
    AnkiPresetSentenceFirst,
    AnkiPresetSentenceFirstHint,
    AnkiPresetCloze,
    AnkiPresetClozeHint,
    AnkiCardFields,
    AnkiShowSentence,
    AnkiHighlightWord,
    AnkiShowHeadword,
    AnkiShowSource,
    AnkiAppearance,
    AnkiLayoutTheme,
    AnkiThemeClean,
    AnkiThemeClassic,
    AnkiThemeCompact,
    AnkiFontSize,
    AnkiFontSmall,
    AnkiFontMedium,
    AnkiFontLarge,
    AnkiAccentColor,
    AnkiAccentBlue,
    AnkiAccentAmber,
    AnkiAccentGreen,
    AnkiAccentNeutral,
    AnkiDeckSection,
    AnkiDeckPlaceholder,
    AnkiSubdeckPerTranscript,
    AnkiDeckPreview,
    AnkiPreview,
    AnkiSampleSense1,
    AnkiSampleSense2,
    AnkiSampleSource,
    AnkiFront,
    AnkiBack,
    AnkiLight,
    AnkiDark,
    AnkiExportTitle,
    AnkiScopeCurrent,
    AnkiScopeBatch,
    AnkiNoCardsCurrent,
    AnkiNoCardsAnywhere,
    AnkiNoCardsSelected,
    AnkiCardCount,
    AnkiTranscriptCount,
    AnkiBatchHint,
    AnkiSelectAll,
    AnkiDeselectAll,
    AnkiScanningTranscripts,
    AnkiStyleSummary,
    AnkiCustomizeStyle,
    AnkiExporting,
    AnkiExportAction,
    AnkiExportedCount,
    AnkiExportFailed,
    AnkiExportExtension,
    AnkiDone,
    AppUpdates,
    AppUpdatesHint,
    CurrentVersion,
    CheckForUpdates,
    CheckingForUpdates,
    UpToDate,
    NewVersionAvailable,
    DownloadUpdate,
    DownloadingUpdate,
    ExtractingUpdate,
    UpdateReadyToRestart,
    UpdateReadyHint,
    RestartAndUpdate,
    UpdateBusyHint,
    ViewReleaseNotes,
    OpenGitHubReleases,
    AutoCheckUpdates,
    AutoCheckUpdatesSaveFailed,
    UpdateCheckFailedNetwork,
    UpdateCheckFailedRateLimited,
    UpdateFailedNotWritable,
    UpdateFailedIntegrity,
    UpdateFailedApply,
    UpdateFailedGeneric,
    RetryUpdate,
    SettingsUpdateAvailableTip,
    SettingsUpdateReadyTip,
    LocalBuildBadge,
    LocalBuildUpdatesDisabled,
    VideoOcrSection,
    VideoOcrSectionHint,
    VideoOcrToggleLabel,
    VideoOcrToggleHint,
    VideoOcrSkippedWithSubtitles,
    VideoOcrSaveFailed,
    DocumentMoreActions,
    RetranscribeMenu,
    RetranscribeHeading,
    StartRetranscription,
    BackToTranscript,
    SavingRetranscription,
    SavingRetranscriptionDetail,
    RetranscriptionStopped,
    RetranscribeReplaceHint,
    RetranscribeDiscardVocabSingleHint,
    RetranscribeDiscardVocabHint,
    RetranscribeConfirmTitle,
    RetranscribeConfirmAction,
    PreviewMetadataHintsLabel,
    PreviewMetadataHintsHint,
    PreviewMetadataHintsSkippedWithSubtitles,
    PreviewMetadataHintsReset,
    PreviewMetadataHintsEmptyRemoved,
    RemoveHintTip,
    FindInTranscript,
    FindPlaceholder,
    FindPreviousMatch,
    FindNextMatch,
    CloseFind,
}

type Catalog = Box<[Box<str>]>;

fn load_catalog(tag: &str, raw: &str) -> Catalog {
    let mut parsed: BTreeMap<String, String> = serde_json::from_str(raw)
        .unwrap_or_else(|error| panic!("invalid bundled locale file locales/{tag}.json: {error}"));
    let mut entries = Vec::with_capacity(Text::KEYS.len());
    for &(_, key) in Text::KEYS {
        let value = parsed
            .remove(key)
            .unwrap_or_else(|| panic!("missing key {key:?} in locales/{tag}.json"));
        entries.push(value.into_boxed_str());
    }
    assert!(
        parsed.is_empty(),
        "unknown keys in locales/{tag}.json: {:?}",
        parsed.keys().collect::<Vec<_>>()
    );
    entries.into_boxed_slice()
}

fn catalogs() -> &'static [Catalog; 4] {
    static CATALOGS: OnceLock<[Catalog; 4]> = OnceLock::new();
    CATALOGS.get_or_init(|| {
        [
            load_catalog("en", include_str!("../locales/en.json")),
            load_catalog("zh-Hant", include_str!("../locales/zh-Hant.json")),
            load_catalog("zh-Hans", include_str!("../locales/zh-Hans.json")),
            load_catalog("ja", include_str!("../locales/ja.json")),
        ]
    })
}

impl Locale {
    pub(crate) fn text(self, message: Text) -> &'static str {
        &catalogs()[self as usize][message as usize]
    }

    pub(crate) fn with_value(self, message: Text, argument: impl fmt::Display) -> String {
        let template = self.text(message);
        match template.split_once("{}") {
            Some((before, after)) => format!("{before}{argument}{after}"),
            None => template.to_owned(),
        }
    }

    pub(crate) fn with_two_values(
        self,
        message: Text,
        first: impl fmt::Display,
        second: impl fmt::Display,
    ) -> String {
        let template = self.text(message);
        let Some((before_first, rest)) = template.split_once("{}") else {
            return template.to_owned();
        };
        let Some((between, after_second)) = rest.split_once("{}") else {
            return format!("{before_first}{first}{rest}");
        };
        format!("{before_first}{first}{between}{second}{after_second}")
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(Locale::English.text(*self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn locale_preference_round_trips_all_languages() -> io::Result<()> {
        let sandbox = tempfile::tempdir()?;
        let config = sandbox.path().join("config");
        for locale in Locale::ALL {
            locale.save_to(&config)?;
            assert_eq!(Locale::load(&config)?, locale);
        }
        Ok(())
    }

    #[test]
    fn missing_or_unknown_preference_defaults_to_traditional_chinese() -> io::Result<()> {
        let config = tempfile::tempdir()?;
        assert_eq!(Locale::load(config.path())?, Locale::TraditionalChinese);
        fs::write(config.path().join("locale"), "unknown")?;
        assert_eq!(Locale::load(config.path())?, Locale::TraditionalChinese);
        Ok(())
    }

    #[test]
    fn all_locales_have_matching_placeholders_and_english_has_no_cjk() {
        for &(variant, key) in Text::KEYS {
            let en_text = Locale::English.text(variant);
            assert!(
                !en_text.chars().any(is_cjk_letter),
                "locales/en.json key {key} contains CJK text: {en_text:?}"
            );
            let en_placeholders = en_text.matches("{}").count();
            for locale in Locale::ALL {
                let text = locale.text(variant);
                assert_eq!(
                    text.matches("{}").count(),
                    en_placeholders,
                    "placeholder count mismatch for {}::{key}",
                    locale.tag()
                );
            }
        }
    }

    #[test]
    fn production_rust_source_contains_no_cjk_text() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![root.join("build.rs")];
        collect_rust_files(&root.join("src"), &mut files);
        collect_rust_files(&root.join("crates"), &mut files);
        files.sort();

        let mut violations = Vec::new();
        for file in files {
            let source = fs::read_to_string(&file).expect("Rust source file should be readable");
            let rel = file.strip_prefix(root).unwrap_or(&file);
            for (line_no, snippet) in find_cjk_in_production_rust(&source) {
                violations.push(format!("{}:{line_no}: {snippet}", rel.display()));
            }
        }
        assert!(
            violations.is_empty(),
            "Found CJK text in production Rust source:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn rust_cjk_scanner_handles_test_braces_single_line_cfg_and_one_line_files() {
        let after_string_brace = "#[cfg(test)]\nmod tests {\n    fn t() { let _ = \"{\"; }\n}\npub fn prod() -> &'static str { \"中文\" }\n";
        assert_eq!(find_cjk_in_production_rust(after_string_brace).len(), 1);

        let single_line_cfg = "#[cfg(test)] use std::fmt;\npub fn prod() -> &'static str { \"中文\" }\n";
        assert_eq!(find_cjk_in_production_rust(single_line_cfg).len(), 1);

        let closing_brace_in_test_string =
            "#[cfg(test)]\nmod tests {\n    const X: &str = \"}\";\n    const Y: &str = \"測試\";\n}\n";
        assert!(find_cjk_in_production_rust(closing_brace_in_test_string).is_empty());

        let one_line = "pub const MSG: &str = \"中文\";";
        assert_eq!(find_cjk_in_production_rust(one_line).len(), 1);
    }

    fn is_cjk_letter(ch: char) -> bool {
        matches!(
            ch,
            '\u{3040}'..='\u{30ff}'
                | '\u{3400}'..='\u{4dbf}'
                | '\u{4e00}'..='\u{9fff}'
                | '\u{f900}'..='\u{faff}'
        )
    }

    fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rust_files(&path, out);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    fn find_cjk_in_production_rust(source: &str) -> Vec<(usize, String)> {
        let bytes = source.as_bytes();
        let len = bytes.len();
        let mut i = 0usize;
        let mut line = 1usize;
        let mut pending_cfg_test = false;
        let mut in_test_block = false;
        let mut test_brace_depth = 0usize;
        let mut flagged_lines = std::collections::BTreeSet::new();

        while i < len {
            let b = bytes[i];
            if b == b'\n' {
                line += 1;
                i += 1;
                continue;
            }
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }

            if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                let start = i;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
                if !(in_test_block || pending_cfg_test) && source[start..i].chars().any(is_cjk_letter) {
                    flagged_lines.insert(line);
                }
                continue;
            }

            if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                let mut depth = 1usize;
                i += 2;
                while i < len && depth > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        let ch = source[i..].chars().next().unwrap();
                        if ch == '\n' {
                            line += 1;
                        } else if !(in_test_block || pending_cfg_test) && is_cjk_letter(ch) {
                            flagged_lines.insert(line);
                        }
                        i += ch.len_utf8();
                    }
                }
                continue;
            }

            if let Some((after_open, hashes)) = match_raw_string_start(bytes, i) {
                i = after_open;
                while i < len {
                    if bytes[i] == b'"'
                        && bytes.get(i + 1..i + 1 + hashes).is_some_and(|s| s.iter().all(|&c| c == b'#'))
                    {
                        i += 1 + hashes;
                        break;
                    }
                    let ch = source[i..].chars().next().unwrap();
                    if ch == '\n' {
                        line += 1;
                    } else if !(in_test_block || pending_cfg_test) && is_cjk_letter(ch) {
                        flagged_lines.insert(line);
                    }
                    i += ch.len_utf8();
                }
                continue;
            }

            if b == b'"' {
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(len);
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    let ch = source[i..].chars().next().unwrap();
                    if ch == '\n' {
                        line += 1;
                    } else if !(in_test_block || pending_cfg_test) && is_cjk_letter(ch) {
                        flagged_lines.insert(line);
                    }
                    i += ch.len_utf8();
                }
                continue;
            }

            if b == b'\''
                && let Some(end) = match_char_literal(source, i)
            {
                if !(in_test_block || pending_cfg_test) && source[i..end].chars().any(is_cjk_letter) {
                    flagged_lines.insert(line);
                }
                i = end;
                continue;
            }

            if !in_test_block && b == b'#' && bytes.get(i + 1) == Some(&b'[') {
                let start = i;
                let mut bracket_depth = 0usize;
                while i < len {
                    match bytes[i] {
                        b'[' => {
                            bracket_depth += 1;
                            i += 1;
                        }
                        b']' => {
                            bracket_depth -= 1;
                            i += 1;
                            if bracket_depth == 0 {
                                break;
                            }
                        }
                        b'\n' => {
                            line += 1;
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
                let attr: String = source[start..i]
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect();
                if attr == "#[cfg(test)]" {
                    pending_cfg_test = true;
                }
                continue;
            }

            if b == b'{' {
                if in_test_block {
                    test_brace_depth += 1;
                } else if pending_cfg_test {
                    pending_cfg_test = false;
                    in_test_block = true;
                    test_brace_depth = 1;
                }
                i += 1;
                continue;
            }

            if b == b'}' {
                if in_test_block {
                    test_brace_depth -= 1;
                    if test_brace_depth == 0 {
                        in_test_block = false;
                    }
                }
                i += 1;
                continue;
            }

            if b == b';' && pending_cfg_test {
                pending_cfg_test = false;
                i += 1;
                continue;
            }

            let ch = source[i..].chars().next().unwrap();
            if !(in_test_block || pending_cfg_test) && is_cjk_letter(ch) {
                flagged_lines.insert(line);
            }
            i += ch.len_utf8();
        }

        let lines: Vec<&str> = source.lines().collect();
        flagged_lines
            .into_iter()
            .map(|num| (num, lines.get(num - 1).copied().unwrap_or("").trim().to_owned()))
            .collect()
    }

    fn match_raw_string_start(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
        if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
            return None;
        }
        let mut cursor = i;
        if matches!(bytes[cursor], b'b' | b'c') && bytes.get(cursor + 1) == Some(&b'r') {
            cursor += 2;
        } else if bytes[cursor] == b'r' {
            cursor += 1;
        } else {
            return None;
        }
        let mut hashes = 0usize;
        while bytes.get(cursor) == Some(&b'#') {
            hashes += 1;
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'"') {
            Some((cursor + 1, hashes))
        } else {
            None
        }
    }

    fn match_char_literal(source: &str, start: usize) -> Option<usize> {
        let rest = &source[start + 1..];
        let mut chars = rest.char_indices();
        let (_, first) = chars.next()?;
        if first == '\\' {
            for (offset, ch) in chars {
                if ch == '\'' {
                    return Some(start + 1 + offset + 1);
                }
                if ch == '\n' {
                    return None;
                }
            }
            None
        } else {
            let (offset, closing) = chars.next()?;
            (closing == '\'').then_some(start + 1 + offset + 1)
        }
    }
}
