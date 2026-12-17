use listenfolio_transcription::transcript::{
    NgramScorer, RefineReport, Transcript, TranscriptionHints, apply_user_context_with_ngram,
    is_likely_english, refine_with_ngram,
};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Default, Deserialize, Serialize)]
struct CaseMeta {
    #[serde(default)]
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    media_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    duration: Option<Duration>,
    #[serde(default, skip_serializing_if = "TranscriptionHints::is_empty")]
    hints: TranscriptionHints,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    #[serde(default)]
    needs_paragraphs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin_dir: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
struct StoredChange {
    original: String,
    replacement: String,
    reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
struct StoredRefineReport {
    #[serde(default)]
    changes: Vec<StoredChange>,
}

impl From<&RefineReport> for StoredRefineReport {
    fn from(report: &RefineReport) -> Self {
        Self {
            changes: report
                .changes
                .iter()
                .map(|change| StoredChange {
                    original: change.original.clone(),
                    replacement: change.replacement.clone(),
                    reason: change.reason.to_owned(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct ChangeMatcher {
    original: String,
    replacement: String,
    #[serde(default)]
    reason: Option<String>,
}

impl ChangeMatcher {
    fn matches(&self, change: &StoredChange) -> bool {
        change.original == self.original
            && change.replacement == self.replacement
            && self
                .reason
                .as_deref()
                .is_none_or(|reason| change.reason == reason)
    }
}

#[derive(Debug, Default, Deserialize)]
struct CaseExpectations {
    #[serde(default)]
    must_contain: Vec<String>,
    #[serde(default)]
    must_not_contain: Vec<String>,
    #[serde(default)]
    must_apply: Vec<ChangeMatcher>,
    #[serde(default)]
    must_not_apply: Vec<ChangeMatcher>,
    #[serde(default)]
    max_changes: Option<usize>,
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/transcription should live two levels under workspace root")
        .to_path_buf()
}

fn corpus_root() -> PathBuf {
    env::var_os("LISTENFOLIO_CORPUS_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("testdata"))
}

fn resolve_ngram_path(corpus_dir: &Path) -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("LISTENFOLIO_NGRAM_PATH").filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    let candidates = [
        corpus_dir.join("models").join("en-3gram.bin"),
        corpus_dir.join("en-3gram.bin"),
        workspace_root()
            .join("target")
            .join("release")
            .join("data")
            .join("models")
            .join("en-3gram.bin"),
    ];
    candidates.into_iter().find(|path| path.is_file())
}

fn env_flag_enabled(name: &str) -> bool {
    env::var(name).ok().is_some_and(|value| {
        let trimmed = value.trim();
        trimmed == "1"
            || trimmed.eq_ignore_ascii_case("true")
            || trimmed.eq_ignore_ascii_case("yes")
    })
}

fn replay_pipeline(
    raw: &Transcript,
    meta: &CaseMeta,
    ngram: Option<&NgramScorer>,
) -> (Transcript, StoredRefineReport) {
    let mut transcript = raw.clone();
    let effective_ngram = is_likely_english(&transcript).then_some(ngram).flatten();

    if let Some(context) = meta
        .user_context
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        let report =
            apply_user_context_with_ngram(&mut transcript, context, &meta.hints, effective_ngram);
        return (transcript, StoredRefineReport::from(&report.refine_report));
    }

    if meta.needs_paragraphs {
        transcript = transcript.into_readable_paragraphs();
    }
    let report = refine_with_ngram(&mut transcript, &meta.hints, effective_ngram);
    (transcript, StoredRefineReport::from(&report))
}

fn render_transcript(transcript: &Transcript) -> String {
    let mut paragraphs = Vec::with_capacity(transcript.segments.len());
    for segment in &transcript.segments {
        let mut line = String::new();
        for (idx, word) in segment.words.iter().enumerate() {
            if idx > 0 && word.space_before {
                line.push(' ');
            }
            line.push_str(&word.text);
        }
        paragraphs.push(line);
    }
    paragraphs.join("\n\n")
}

fn word_count(transcript: &Transcript) -> usize {
    transcript
        .segments
        .iter()
        .map(|segment| segment.words.len())
        .sum()
}

fn evaluate_expectations(
    rendered: &str,
    report: &StoredRefineReport,
    expectations: &CaseExpectations,
) -> Vec<String> {
    let mut failures = Vec::new();
    for needle in &expectations.must_contain {
        if !rendered.contains(needle.as_str()) {
            failures.push(format!("expected transcript to contain {needle:?}"));
        }
    }
    for forbidden in &expectations.must_not_contain {
        if rendered.contains(forbidden.as_str()) {
            failures.push(format!(
                "expected transcript NOT to contain {forbidden:?}"
            ));
        }
    }
    for matcher in &expectations.must_apply {
        if !report.changes.iter().any(|change| matcher.matches(change)) {
            failures.push(format!(
                "expected refine change {:?} -> {:?} (reason: {:?}) was not applied",
                matcher.original, matcher.replacement, matcher.reason
            ));
        }
    }
    for forbidden in &expectations.must_not_apply {
        if let Some(hit) = report.changes.iter().find(|change| forbidden.matches(change)) {
            failures.push(format!(
                "forbidden refine change applied: {:?} -> {:?} [{}]",
                hit.original, hit.replacement, hit.reason
            ));
        }
    }
    if let Some(max) = expectations.max_changes
        && report.changes.len() > max
    {
        failures.push(format!(
            "change count {} exceeded max_changes {}",
            report.changes.len(),
            max
        ));
    }
    failures
}

fn first_text_diff(expected: &str, actual: &str) -> Option<String> {
    if expected == actual {
        return None;
    }
    let exp_words: Vec<&str> = expected.split_whitespace().collect();
    let act_words: Vec<&str> = actual.split_whitespace().collect();
    let mismatch = exp_words
        .iter()
        .zip(act_words.iter())
        .position(|(a, b)| a != b);
    let idx = mismatch.unwrap_or_else(|| exp_words.len().min(act_words.len()));
    let start = idx.saturating_sub(4);
    let exp_ctx = exp_words
        .get(start..(idx + 5).min(exp_words.len()))
        .unwrap_or(&[])
        .join(" ");
    let act_ctx = act_words
        .get(start..(idx + 5).min(act_words.len()))
        .unwrap_or(&[])
        .join(" ");
    Some(format!(
        "text diverged around word #{idx}:\n  expected: ...{exp_ctx}...\n  actual:   ...{act_ctx}..."
    ))
}

fn diff_reports(expected: &StoredRefineReport, actual: &StoredRefineReport) -> Vec<String> {
    if expected == actual {
        return Vec::new();
    }
    let mut lines = Vec::new();
    lines.push(format!(
        "refine_report mismatch (expected {} changes, got {}):",
        expected.changes.len(),
        actual.changes.len()
    ));
    let mut unmatched_expected = expected.changes.clone();
    let mut added = Vec::new();
    for change in &actual.changes {
        if let Some(pos) = unmatched_expected.iter().position(|item| item == change) {
            unmatched_expected.remove(pos);
        } else {
            added.push(change);
        }
    }
    for removed in unmatched_expected.iter().take(12) {
        lines.push(format!(
            "  - {} -> {} [{}]",
            removed.original, removed.replacement, removed.reason
        ));
    }
    for change in added.iter().take(12) {
        lines.push(format!(
            "  + {} -> {} [{}]",
            change.original, change.replacement, change.reason
        ));
    }
    lines
}

fn discover_case_dirs(cases_root: &Path, filter: Option<&str>) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(cases_root) else {
        return Vec::new();
    };
    let filter_lower = filter.map(str::to_ascii_lowercase);
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter(|path| {
            let Some(needle) = filter_lower.as_deref() else {
                return true;
            };
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.to_ascii_lowercase().contains(needle))
        })
        .collect();
    dirs.sort();
    dirs
}

/// Replays every offline audio-aligned transcript saved under `testdata/cases/`
/// (or `$LISTENFOLIO_CORPUS_DIR/cases/`).
///
/// Usage:
/// - Run regression check:
///   `cargo test -p listenfolio-transcription --test offline_corpus -- --ignored --nocapture`
/// - Run a single case:
///   `$env:LISTENFOLIO_CORPUS_CASE="fancyrys"; cargo test -p listenfolio-transcription --test offline_corpus -- --ignored --nocapture`
/// - Update snapshots after reviewing diffs:
///   `$env:LISTENFOLIO_UPDATE_CORPUS="1"; cargo test -p listenfolio-transcription --test offline_corpus -- --ignored --nocapture`
#[test]
#[ignore = "offline real-audio corpus; run explicitly with -- --ignored --nocapture"]
fn replay_offline_corpus() {
    let root = corpus_root();
    let cases_root = root.join("cases");
    if !cases_root.is_dir() {
        eprintln!(
            "No offline corpus found at \"{}\". Put cases under testdata/cases/<slug>/ or set LISTENFOLIO_CORPUS_DIR.",
            cases_root.display()
        );
        return;
    }

    let filter = env::var("LISTENFOLIO_CORPUS_CASE")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let update_snapshots = env_flag_enabled("LISTENFOLIO_UPDATE_CORPUS");

    let ngram_path = resolve_ngram_path(&root);
    let ngram = ngram_path.as_deref().and_then(|path| {
        match NgramScorer::open(path) {
            Ok(scorer) => {
                println!("Loaded English 3-gram scorer: {}", path.display());
                Some(scorer)
            }
            Err(error) => {
                eprintln!(
                    "Warning: failed to load 3-gram scorer at \"{}\": {error:#}",
                    path.display()
                );
                None
            }
        }
    });
    if ngram.is_none() {
        eprintln!(
            "Note: en-3gram.bin not found; running without 3-gram minimal-pair scoring. Set LISTENFOLIO_NGRAM_PATH or place it in testdata/models/en-3gram.bin."
        );
    }

    let case_dirs = discover_case_dirs(&cases_root, filter.as_deref());
    assert!(
        !case_dirs.is_empty(),
        "No matching cases found in \"{}\" (filter={filter:?})",
        cases_root.display()
    );

    let mut all_failures = Vec::new();
    println!(
        "\nReplaying {} offline corpus case(s) from \"{}\" (update_snapshots={update_snapshots}):",
        case_dirs.len(),
        cases_root.display()
    );

    for case_dir in &case_dirs {
        let slug = case_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("<unknown>");
        let meta_path = case_dir.join("meta.json");
        let raw_path = case_dir.join("raw_transcript.json");
        if !raw_path.is_file() {
            println!("  [SKIP] {slug}: missing raw_transcript.json");
            continue;
        }

        let meta: CaseMeta = if meta_path.is_file() {
            let bytes = fs::read_to_string(&meta_path)
                .unwrap_or_else(|err| panic!("failed to read {}: {err}", meta_path.display()));
            serde_json::from_str(&bytes)
                .unwrap_or_else(|err| panic!("failed to parse {}: {err}", meta_path.display()))
        } else {
            CaseMeta::default()
        };

        let raw_bytes = fs::read_to_string(&raw_path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", raw_path.display()));
        let raw: Transcript = serde_json::from_str(&raw_bytes)
            .unwrap_or_else(|err| panic!("failed to parse {}: {err}", raw_path.display()));

        let (actual_transcript, actual_report) = replay_pipeline(&raw, &meta, ngram.as_ref());
        let actual_rendered = render_transcript(&actual_transcript);

        println!(
            "  [CASE] {slug} ({} words, {} hints, needs_paragraphs={}) -> {} changes",
            word_count(&raw),
            meta.hints.terms.len(),
            meta.needs_paragraphs,
            actual_report.changes.len()
        );
        for change in actual_report.changes.iter().take(10) {
            println!(
                "         {} -> {} [{}]",
                change.original, change.replacement, change.reason
            );
        }
        if actual_report.changes.len() > 10 {
            println!("         ... (+{} more)", actual_report.changes.len() - 10);
        }

        let mut case_failures = Vec::new();

        let expected_path = case_dir.join("expected.json");
        if expected_path.is_file() {
            let text = fs::read_to_string(&expected_path)
                .unwrap_or_else(|err| panic!("failed to read {}: {err}", expected_path.display()));
            let expectations: CaseExpectations = serde_json::from_str(&text)
                .unwrap_or_else(|err| panic!("failed to parse {}: {err}", expected_path.display()));
            case_failures.extend(evaluate_expectations(
                &actual_rendered,
                &actual_report,
                &expectations,
            ));
        }

        let corrected_path = case_dir.join("corrected.json");
        let report_path = case_dir.join("refine_report.json");
        if update_snapshots {
            let transcript_json = serde_json::to_string(&actual_transcript)
                .expect("Transcript serialization should succeed");
            fs::write(&corrected_path, transcript_json)
                .unwrap_or_else(|err| panic!("failed to write {}: {err}", corrected_path.display()));
            let report_json = serde_json::to_string_pretty(&actual_report)
                .expect("RefineReport serialization should succeed");
            fs::write(&report_path, report_json)
                .unwrap_or_else(|err| panic!("failed to write {}: {err}", report_path.display()));
            println!("         [UPDATED] corrected.json & refine_report.json");
        } else {
            if report_path.is_file() {
                let text = fs::read_to_string(&report_path)
                    .unwrap_or_else(|err| panic!("failed to read {}: {err}", report_path.display()));
                let saved_report: StoredRefineReport = serde_json::from_str(&text).unwrap_or_else(
                    |err| panic!("failed to parse {}: {err}", report_path.display()),
                );
                case_failures.extend(diff_reports(&saved_report, &actual_report));
            }
            if corrected_path.is_file() {
                let text = fs::read_to_string(&corrected_path).unwrap_or_else(|err| {
                    panic!("failed to read {}: {err}", corrected_path.display())
                });
                let saved_transcript: Transcript = serde_json::from_str(&text).unwrap_or_else(
                    |err| panic!("failed to parse {}: {err}", corrected_path.display()),
                );
                let saved_rendered = render_transcript(&saved_transcript);
                if let Some(diff) = first_text_diff(&saved_rendered, &actual_rendered) {
                    case_failures.push(diff);
                }
            }
        }

        if !case_failures.is_empty() {
            all_failures.push(format!("[{slug}]\n  {}", case_failures.join("\n  ")));
        }
    }

    assert!(
        all_failures.is_empty(),
        "Offline corpus regressions detected:\n\n{}\n\nIf these changes are intentional, re-run with LISTENFOLIO_UPDATE_CORPUS=1.",
        all_failures.join("\n\n")
    );
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use listenfolio_transcription::transcript::{Segment, Word};

    fn synthetic_transcript(words: &[&str]) -> Transcript {
        let words: Vec<Word> = words
            .iter()
            .enumerate()
            .map(|(idx, text)| Word {
                text: (*text).to_owned(),
                space_before: idx > 0,
                start: Duration::from_millis(idx as u64 * 400),
                end: Duration::from_millis((idx as u64 + 1) * 400),
                confidence: Some(0.9),
                alternative: None,
            })
            .collect();
        let end = words.last().map_or(Duration::ZERO, |word| word.end);
        Transcript {
            duration: end,
            segments: vec![Segment {
                start: Duration::ZERO,
                end,
                words,
            }],
        }
    }

    #[test]
    fn replay_pipeline_applies_metadata_refinement_and_matches_expectations() {
        let raw = synthetic_transcript(&[
            "Welcome", "to", "Whole", "Life", "English", "with", "Iris.",
        ]);
        let meta = CaseMeta {
            title: "Synthetic VTuber clip".to_owned(),
            hints: TranscriptionHints {
                terms: vec!["hololive".to_owned(), "IRyS".to_owned()],
                phrases: Vec::new(),
            },
            needs_paragraphs: false,
            ..CaseMeta::default()
        };

        let (corrected, report) = replay_pipeline(&raw, &meta, None);
        let rendered = render_transcript(&corrected);
        let expectations = CaseExpectations {
            must_contain: vec!["hololive".to_owned(), "IRyS.".to_owned()],
            must_not_contain: vec!["Whole Life".to_owned()],
            must_apply: vec![ChangeMatcher {
                original: "Whole Life".to_owned(),
                replacement: "hololive".to_owned(),
                reason: Some("split_word_entity".to_owned()),
            }],
            must_not_apply: vec![ChangeMatcher {
                original: "English".to_owned(),
                replacement: "England".to_owned(),
                reason: None,
            }],
            max_changes: Some(4),
        };

        let failures = evaluate_expectations(&rendered, &report, &expectations);
        assert!(failures.is_empty(), "unexpected failures: {failures:?}");
    }

    #[test]
    fn evaluate_expectations_flags_missing_and_forbidden_changes() {
        let report = StoredRefineReport {
            changes: vec![StoredChange {
                original: "Anthropic".to_owned(),
                replacement: "Entropic".to_owned(),
                reason: "phonetic_entity".to_owned(),
            }],
        };
        let expectations = CaseExpectations {
            must_contain: vec!["Anthropic".to_owned()],
            must_not_contain: vec!["Entropic".to_owned()],
            must_apply: vec![ChangeMatcher {
                original: "Whole Life".to_owned(),
                replacement: "hololive".to_owned(),
                reason: None,
            }],
            must_not_apply: vec![ChangeMatcher {
                original: "Anthropic".to_owned(),
                replacement: "Entropic".to_owned(),
                reason: None,
            }],
            max_changes: Some(0),
        };

        let failures = evaluate_expectations("Entropic builds software.", &report, &expectations);
        assert_eq!(failures.len(), 5, "failures: {failures:?}");
    }

    #[test]
    fn report_and_text_diffs_detect_drift() {
        let expected = StoredRefineReport {
            changes: vec![StoredChange {
                original: "Iris".to_owned(),
                replacement: "IRyS".to_owned(),
                reason: "phonetic_entity".to_owned(),
            }],
        };
        let actual = StoredRefineReport::default();
        let report_diff = diff_reports(&expected, &actual);
        assert!(!report_diff.is_empty());

        let text_diff = first_text_diff("Welcome to IRyS stream", "Welcome to Iris stream");
        assert!(text_diff.is_some());
        assert!(first_text_diff("same text", "same text").is_none());
    }
}
