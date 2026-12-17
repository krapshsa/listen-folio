use super::{CompletedTranscription, Message};
use crate::{
    app_dirs,
    crispasr::{self, EngineFlavor, TranscribeOptions},
    import, ocr,
};
use anyhow::Context as _;
use async_channel::Sender;
use listenfolio_transcription::{
    audio,
    transcript::{self, Transcript, TranscriptionControl},
};
use serde::Serialize;
use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const ETA_WARMUP_ELAPSED: Duration = Duration::from_secs(3);
const ETA_WARMUP_PROGRESS: u8 = 3;
const ETA_WARMUP_STEPS: u32 = 2;
const ETA_MIN_STEP_DT_SECS: f64 = 0.05;
const ETA_EMA_ALPHA: f64 = 0.35;
const ETA_MIN_DISPLAY_UPDATE_INTERVAL: Duration = Duration::from_secs(2);
const ETA_MAX_SECONDS: f64 = 99.0 * 3600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum FuzzyEta {
    FinishingSoon,
    Seconds(u32),
    Minutes(u32),
    Hours(u32),
    HoursMinutes(u32, u32),
}

impl FuzzyEta {
    fn from_seconds(seconds: f64) -> Self {
        if !seconds.is_finite() || seconds < 10.0 {
            return Self::FinishingSoon;
        }
        let clamped = seconds.min(ETA_MAX_SECONDS);
        if clamped <= 50.0 {
            let bucket = ((clamped / 10.0).ceil() as u32 * 10).clamp(10, 50);
            return Self::Seconds(bucket);
        }
        let total_minutes = (clamped / 60.0).round().max(1.0) as u32;
        if total_minutes < 60 {
            Self::Minutes(total_minutes)
        } else {
            let hours = total_minutes / 60;
            let minutes = total_minutes % 60;
            if minutes == 0 {
                Self::Hours(hours)
            } else {
                Self::HoursMinutes(hours, minutes)
            }
        }
    }
}

pub(in crate::app) struct EtaEstimator {
    started_at: Instant,
    first_progress: Option<(u8, Instant)>,
    last_sample: Option<(u8, Instant)>,
    progress_steps: u32,
    ema_secs_per_pct: Option<f64>,
    displayed: Option<(FuzzyEta, Instant)>,
}

impl EtaEstimator {
    pub(in crate::app) fn new(now: Instant) -> Self {
        Self {
            started_at: now,
            first_progress: None,
            last_sample: None,
            progress_steps: 0,
            ema_secs_per_pct: None,
            displayed: None,
        }
    }

    pub(in crate::app) fn current(&self) -> Option<FuzzyEta> {
        self.displayed.map(|(eta, _)| eta)
    }

    pub(in crate::app) fn update(&mut self, progress: u8, now: Instant) -> Option<FuzzyEta> {
        let progress = progress.min(100);
        if progress > 0 {
            match self.last_sample {
                None => {
                    self.first_progress = Some((progress, now));
                    self.last_sample = Some((progress, now));
                    self.progress_steps = 1;
                }
                Some((prev_progress, prev_at)) if progress > prev_progress => {
                    let dp = f64::from(progress - prev_progress);
                    let dt = now.saturating_duration_since(prev_at).as_secs_f64();
                    if dt >= ETA_MIN_STEP_DT_SECS {
                        let step_rate = dt / dp;
                        self.ema_secs_per_pct = Some(match self.ema_secs_per_pct {
                            Some(prev) => prev * (1.0 - ETA_EMA_ALPHA) + step_rate * ETA_EMA_ALPHA,
                            None => step_rate,
                        });
                    }
                    self.last_sample = Some((progress, now));
                    self.progress_steps = self.progress_steps.saturating_add(1);
                }
                Some(_) => {}
            }
        }

        let elapsed_since_start = now.saturating_duration_since(self.started_at);
        if elapsed_since_start < ETA_WARMUP_ELAPSED
            || progress < ETA_WARMUP_PROGRESS
            || self.progress_steps < ETA_WARMUP_STEPS
        {
            return self.current();
        }

        let candidate = if progress >= 99 {
            FuzzyEta::FinishingSoon
        } else {
            let Some(remaining_secs) = self.estimate_remaining_seconds(now, elapsed_since_start)
            else {
                return self.current();
            };
            FuzzyEta::from_seconds(remaining_secs)
        };

        match self.displayed {
            None => {
                self.displayed = Some((candidate, now));
            }
            Some((current, _)) if current == candidate => {}
            Some((_, last_updated))
                if candidate == FuzzyEta::FinishingSoon
                    || now.saturating_duration_since(last_updated)
                        >= ETA_MIN_DISPLAY_UPDATE_INTERVAL =>
            {
                self.displayed = Some((candidate, now));
            }
            Some(_) => {}
        }

        self.current()
    }

    fn estimate_remaining_seconds(
        &self,
        now: Instant,
        elapsed_since_start: Duration,
    ) -> Option<f64> {
        let (first_progress, first_at) = self.first_progress?;
        let (last_progress, last_at) = self.last_sample?;
        let remaining_pct = f64::from(100u8.saturating_sub(last_progress));
        if remaining_pct <= 0.0 {
            return Some(0.0);
        }

        let overall_rate = if last_progress > first_progress {
            let span = last_at.saturating_duration_since(first_at).as_secs_f64();
            if span > 0.0 {
                span / f64::from(last_progress - first_progress)
            } else {
                elapsed_since_start.as_secs_f64() / f64::from(last_progress)
            }
        } else {
            elapsed_since_start.as_secs_f64() / f64::from(last_progress)
        };

        let blended_rate = match self.ema_secs_per_pct {
            Some(ema) => 0.6 * overall_rate + 0.4 * ema,
            None => overall_rate,
        };
        if !blended_rate.is_finite() || blended_rate <= 0.0 {
            return None;
        }

        let since_last = now.saturating_duration_since(last_at).as_secs_f64();
        if since_last > 2.0 * blended_rate && last_progress > first_progress {
            let stalled_overall = now.saturating_duration_since(first_at).as_secs_f64()
                / f64::from(last_progress - first_progress);
            let adjusted_rate = match self.ema_secs_per_pct {
                Some(ema) => (0.6 * stalled_overall + 0.4 * ema).max(blended_rate),
                None => stalled_overall.max(blended_rate),
            };
            Some(adjusted_rate * remaining_pct)
        } else {
            Some((blended_rate * remaining_pct - since_last.min(blended_rate)).max(1.0))
        }
    }
}

pub(super) struct CorpusDumpMeta {
    pub title: String,
    pub source_name: Option<String>,
    pub source_url: Option<String>,
    pub media_type: Option<String>,
    pub model: Option<String>,
}

pub(super) struct TranscriptionRequest {
    pub audio: Arc<import::Audio>,
    pub model_path: PathBuf,
    pub duration: Option<Duration>,
    pub use_gpu: bool,
    pub engine_flavor: EngineFlavor,
    pub cpu_threads: usize,
    pub video_ocr: bool,
    pub user_context: Option<String>,
    pub corpus_meta: CorpusDumpMeta,
    pub control: Arc<TranscriptionControl>,
}

impl TranscriptionRequest {
    pub fn run(self, sender: &Sender<Message>) -> anyhow::Result<CompletedTranscription> {
        let has_source_subtitles = self
            .audio
            .subtitles
            .as_deref()
            .is_some_and(|cues| !cues.is_empty());
        let duration = self
            .duration
            .or_else(|| audio::duration(&self.audio.path).ok().flatten());
        let mut hints = self.audio.hints.clone();
        if !has_source_subtitles {
            if let Some(context) = self.user_context.as_deref() {
                let added = hints.merge_user_context(context);
                if !added.is_empty() {
                    let preview: Vec<&str> = added.iter().take(8).map(String::as_str).collect();
                    log::info!(
                        target: "Transcription",
                        "Extracted {} terms from user context ({}).",
                        added.len(),
                        preview.join(", ")
                    );
                }
            }
            if let Some(video_duration) = duration {
                self.enrich_hints_with_video_ocr(&mut hints, video_duration);
            }
        }

        let (raw_transcript, gpu) = self.recognize(sender, duration, &hints)?;
        let transcript = match self
            .audio
            .subtitles
            .as_deref()
            .filter(|cues| !cues.is_empty())
        {
            Some(cues) => {
                log::info!(
                    target: "Transcription",
                    "Aligned source subtitles to speech word timestamps ({} cues).",
                    cues.len()
                );
                import::subtitles::align_with_transcript(cues, &raw_transcript)
            }
            None => {
                let dump_root = (!self.control.cancelled())
                    .then(resolve_corpus_dump_root)
                    .flatten();
                let raw_snapshot = dump_root.as_ref().map(|_| raw_transcript.clone());
                let (processed, report) = self.post_process(raw_transcript, &hints);
                if let (Some(root), Some(raw)) = (dump_root, raw_snapshot)
                    && !self.control.cancelled()
                    && let Err(error) = dump_corpus_case(
                        &root,
                        CorpusDumpPayload {
                            meta: &self.corpus_meta,
                            duration: duration.or(Some(processed.duration)),
                            hints: &hints,
                            user_context: self.user_context.as_deref(),
                            raw: &raw,
                            corrected: &processed,
                            report: &report,
                        },
                    )
                {
                    log::warn!(
                        target: "Corpus",
                        "Failed to dump offline corpus case: {error:#}"
                    );
                }
                processed
            }
        };
        Ok(CompletedTranscription { transcript, gpu })
    }

    fn post_process(
        &self,
        mut transcript: Transcript,
        hints: &transcript::TranscriptionHints,
    ) -> (Transcript, transcript::RefineReport) {
        if self.control.cancelled() {
            return (
                transcript.into_readable_paragraphs(),
                transcript::RefineReport::default(),
            );
        }
        let ngram = transcript::is_likely_english(&transcript)
            .then(crate::model::ensure_english_ngram)
            .flatten();
        if self.control.cancelled() {
            return (
                transcript.into_readable_paragraphs(),
                transcript::RefineReport::default(),
            );
        }

        if let Some(context) = self.user_context.as_deref().filter(|s| !s.trim().is_empty()) {
            let report = transcript::apply_user_context_with_ngram(
                &mut transcript,
                context,
                hints,
                ngram.as_ref(),
            );
            let pct = (report.coverage() * 100.0).round() as u32;
            match report.mode {
                Some(transcript::UserContextMode::ReferenceTranscript) => {
                    log::info!(
                        target: "Transcription",
                        "User context aligned as reference transcript ({pct}% match, {}/{} words).",
                        report.matched_asr_words,
                        report.total_asr_words
                    );
                }
                Some(transcript::UserContextMode::PartialReference) => {
                    log::info!(
                        target: "Transcription",
                        "User context partially aligned ({pct}% match, {}/{} words).",
                        report.matched_asr_words,
                        report.total_asr_words
                    );
                }
                Some(transcript::UserContextMode::NotesOnly) | None => {
                    log::info!(
                        target: "Transcription",
                        "User context used as notes/keywords ({pct}% verbatim overlap)."
                    );
                }
            }
            log_refine_changes(&report.refine_report);
            return (transcript, report.refine_report);
        }

        let mut transcript = transcript.into_readable_paragraphs();
        if self.control.cancelled() {
            return (transcript, transcript::RefineReport::default());
        }

        let report = transcript::refine_with_ngram(&mut transcript, hints, ngram.as_ref());
        log_refine_changes(&report);
        (transcript, report)
    }

    fn enrich_hints_with_video_ocr(
        &self,
        hints: &mut transcript::TranscriptionHints,
        duration: std::time::Duration,
    ) {
        if !self.video_ocr || self.control.cancelled() {
            return;
        }
        let Some(video_path) = &self.audio.video else {
            return;
        };
        match ocr::extract_video_text(video_path, duration, &self.control) {
            Ok(lines) if !lines.is_empty() => {
                let added = hints.merge_ocr_lines(&lines);
                if !added.is_empty() {
                    let preview: Vec<&str> = added.iter().take(6).map(String::as_str).collect();
                    log::info!(
                        target: "OCR",
                        "Extracted {} new keywords from video frames ({}).",
                        added.len(),
                        preview.join(", ")
                    );
                }
            }
            Ok(_) => {}
            Err(error) => {
                log::warn!(target: "OCR", "Skipped video frame OCR: {error:#}");
            }
        }
    }

    fn recognize(
        &self,
        sender: &Sender<Message>,
        duration: Option<Duration>,
        hints: &transcript::TranscriptionHints,
    ) -> anyhow::Result<(Transcript, bool)> {
        let ready = || {
            let _ = sender.try_send(Message::TranscriptionStarted);
        };
        let executable = crispasr::executable_path(self.engine_flavor)?;
        if self.use_gpu {
            match crispasr::transcribe(
                TranscribeOptions {
                    executable: &executable,
                    model: &self.model_path,
                    input_audio: &self.audio.path,
                    duration,
                    hints,
                    use_gpu: true,
                    cpu_threads: self.cpu_threads,
                },
                &self.control,
                ready,
            ) {
                Ok(transcript) => return Ok((transcript, true)),
                Err(error) if self.control.cancelled() => return Err(error),
                Err(error) => {
                    self.control.set_progress(0);
                    let _ = sender.try_send(Message::GpuFallback(format!("{error:#}")));
                }
            }
        }
        let transcript = crispasr::transcribe(
            TranscribeOptions {
                executable: &executable,
                model: &self.model_path,
                input_audio: &self.audio.path,
                duration,
                hints,
                use_gpu: false,
                cpu_threads: self.cpu_threads,
            },
            &self.control,
            ready,
        )?;
        Ok((transcript, false))
    }
}

fn log_refine_changes(report: &transcript::RefineReport) {
    if !report.changes.is_empty() {
        let preview: Vec<String> = report
            .changes
            .iter()
            .take(5)
            .map(|change| {
                format!(
                    "{} -> {} [{}]",
                    change.original, change.replacement, change.reason
                )
            })
            .collect();
        log::info!(
            target: "Transcription",
            "Auto-corrected {} words or phrases ({}).",
            report.changes.len(),
            preview.join(", ")
        );
    }
}

#[derive(Serialize)]
struct DumpedCaseMeta<'a> {
    title: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_url: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration: Option<Duration>,
    #[serde(skip_serializing_if = "transcript::TranscriptionHints::is_empty")]
    hints: &'a transcript::TranscriptionHints,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_context: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    origin: &'static str,
    needs_paragraphs: bool,
}

fn resolve_corpus_dump_root() -> Option<PathBuf> {
    let raw = env::var_os("LISTENFOLIO_DUMP_CORPUS")?;
    let fallback = env::var_os("LISTENFOLIO_CORPUS_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::current_dir().ok().map(|dir| dir.join("testdata")));
    parse_corpus_dump_root(&raw, fallback)
}

fn parse_corpus_dump_root(value: &OsStr, default_root: Option<PathBuf>) -> Option<PathBuf> {
    let text = value.to_string_lossy();
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed == "0"
        || trimmed.eq_ignore_ascii_case("false")
        || trimmed.eq_ignore_ascii_case("no")
    {
        return None;
    }
    if trimmed == "1"
        || trimmed.eq_ignore_ascii_case("true")
        || trimmed.eq_ignore_ascii_case("yes")
    {
        return default_root;
    }
    Some(PathBuf::from(trimmed))
}

fn slugify_case_name(title: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 64 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "case".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn allocate_unique_case_dir(cases_root: &Path, base_slug: &str) -> anyhow::Result<PathBuf> {
    fs::create_dir_all(cases_root)
        .with_context(|| format!("Failed to create \"{}\"", cases_root.display()))?;
    let mut suffix = 1u32;
    loop {
        let name = if suffix == 1 {
            base_slug.to_owned()
        } else {
            format!("{base_slug}-{suffix}")
        };
        let candidate = cases_root.join(name);
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                suffix = suffix.saturating_add(1);
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to create \"{}\"", candidate.display()));
            }
        }
    }
}

struct CorpusDumpPayload<'a> {
    meta: &'a CorpusDumpMeta,
    duration: Option<Duration>,
    hints: &'a transcript::TranscriptionHints,
    user_context: Option<&'a str>,
    raw: &'a Transcript,
    corrected: &'a Transcript,
    report: &'a transcript::RefineReport,
}

fn dump_corpus_case(
    corpus_root: &Path,
    payload: CorpusDumpPayload<'_>,
) -> anyhow::Result<PathBuf> {
    let slug = slugify_case_name(&payload.meta.title);
    let case_dir = allocate_unique_case_dir(&corpus_root.join("cases"), &slug)?;
    let case_meta = DumpedCaseMeta {
        title: &payload.meta.title,
        source_name: payload.meta.source_name.as_deref(),
        source_url: payload.meta.source_url.as_deref(),
        media_type: payload.meta.media_type.as_deref(),
        duration: payload.duration,
        hints: payload.hints,
        user_context: payload.user_context.filter(|text| !text.trim().is_empty()),
        model: payload.meta.model.as_deref(),
        origin: "live_dump",
        needs_paragraphs: true,
    };

    let meta_bytes = serde_json::to_vec_pretty(&case_meta)?;
    let raw_bytes = serde_json::to_vec(payload.raw)?;
    let corrected_bytes = serde_json::to_vec(payload.corrected)?;
    let report_bytes = serde_json::to_vec_pretty(payload.report)?;

    app_dirs::write_atomic(&case_dir.join("meta.json"), &meta_bytes)?;
    app_dirs::write_atomic(&case_dir.join("raw_transcript.json"), &raw_bytes)?;
    app_dirs::write_atomic(&case_dir.join("corrected.json"), &corrected_bytes)?;
    app_dirs::write_atomic(&case_dir.join("refine_report.json"), &report_bytes)?;

    log::info!(
        target: "Corpus",
        "Saved offline corpus case to \"{}\".",
        case_dir.display()
    );
    Ok(case_dir)
}

#[cfg(test)]
mod tests {
    use super::{
        CorpusDumpMeta, CorpusDumpPayload, EtaEstimator, FuzzyEta, dump_corpus_case,
        parse_corpus_dump_root, slugify_case_name,
    };
    use listenfolio_transcription::transcript::{
        RefineChange, RefineReport, Segment, Transcript, TranscriptionHints, Word,
    };
    use std::{
        ffi::OsStr,
        fs,
        path::PathBuf,
        time::{Duration, Instant},
    };

    #[test]
    fn fuzzy_eta_buckets_seconds_minutes_and_hours() {
        assert_eq!(FuzzyEta::from_seconds(0.0), FuzzyEta::FinishingSoon);
        assert_eq!(FuzzyEta::from_seconds(9.9), FuzzyEta::FinishingSoon);
        assert_eq!(FuzzyEta::from_seconds(f64::NAN), FuzzyEta::FinishingSoon);
        assert_eq!(FuzzyEta::from_seconds(10.0), FuzzyEta::Seconds(10));
        assert_eq!(FuzzyEta::from_seconds(10.1), FuzzyEta::Seconds(20));
        assert_eq!(FuzzyEta::from_seconds(41.0), FuzzyEta::Seconds(50));
        assert_eq!(FuzzyEta::from_seconds(50.0), FuzzyEta::Seconds(50));
        assert_eq!(FuzzyEta::from_seconds(51.0), FuzzyEta::Minutes(1));
        assert_eq!(FuzzyEta::from_seconds(89.0), FuzzyEta::Minutes(1));
        assert_eq!(FuzzyEta::from_seconds(90.0), FuzzyEta::Minutes(2));
        assert_eq!(FuzzyEta::from_seconds(3569.0), FuzzyEta::Minutes(59));
        assert_eq!(FuzzyEta::from_seconds(3570.0), FuzzyEta::Hours(1));
        assert_eq!(FuzzyEta::from_seconds(3600.0), FuzzyEta::Hours(1));
        assert_eq!(FuzzyEta::from_seconds(4500.0), FuzzyEta::HoursMinutes(1, 15));
        assert_eq!(FuzzyEta::from_seconds(1e12), FuzzyEta::Hours(99));
    }

    #[test]
    fn eta_estimator_waits_for_warmup_and_stays_none_without_progress() {
        let start = Instant::now();
        let mut eta = EtaEstimator::new(start);

        // Zero progress (e.g. CrispASR) never produces an ETA.
        assert_eq!(eta.update(0, start + Duration::from_secs(20)), None);

        // A fast clip finishing under 3 seconds stays hidden.
        let mut fast = EtaEstimator::new(start);
        assert_eq!(fast.update(25, start + Duration::from_millis(800)), None);
        assert_eq!(fast.update(60, start + Duration::from_millis(1600)), None);
        assert_eq!(fast.update(99, start + Duration::from_millis(2400)), None);

        // A single jump is not enough until a second step is observed.
        let mut single_step = EtaEstimator::new(start);
        assert_eq!(single_step.update(10, start + Duration::from_secs(4)), None);
    }

    #[test]
    fn eta_estimator_estimates_steady_pace_and_transitions_to_finishing_soon() {
        let start = Instant::now();
        let mut eta = EtaEstimator::new(start);

        // Initial warmup chunk takes 4s to hit 2%, then steady 1s per 1%.
        assert_eq!(eta.update(2, start + Duration::from_secs(4)), None);
        assert_eq!(
            eta.update(12, start + Duration::from_secs(14)),
            Some(FuzzyEta::Minutes(1))
        );
        // 50% remaining at 1s/% -> 50s.
        assert_eq!(
            eta.update(50, start + Duration::from_secs(52)),
            Some(FuzzyEta::Seconds(50))
        );
        // Reaching 99% switches immediately to FinishingSoon even within the 2s throttle.
        assert_eq!(
            eta.update(99, start + Duration::from_millis(52_500)),
            Some(FuzzyEta::FinishingSoon)
        );
    }

    #[test]
    fn eta_estimator_throttles_jitter_and_handles_stalls() {
        let start = Instant::now();
        let mut eta = EtaEstimator::new(start);

        // Establish ~2s per 1% pace -> at 10% remaining is ~180s (3 min).
        assert_eq!(eta.update(5, start + Duration::from_secs(5)), None);
        assert_eq!(
            eta.update(10, start + Duration::from_secs(15)),
            Some(FuzzyEta::Minutes(3))
        );

        // Brief faster tick within 2s should not cause display flicker.
        assert_eq!(
            eta.update(15, start + Duration::from_millis(15_800)),
            Some(FuzzyEta::Minutes(3))
        );

        // Long stall at 15% must not count down toward FinishingSoon.
        let stalled = eta.update(15, start + Duration::from_secs(60));
        assert!(
            matches!(stalled, Some(FuzzyEta::Minutes(m)) if m >= 4),
            "expected stalled ETA to increase, got {stalled:?}"
        );
    }

    #[test]
    fn corpus_dump_root_parses_flags_and_explicit_paths() {
        let default_root = Some(PathBuf::from("testdata"));
        assert_eq!(
            parse_corpus_dump_root(OsStr::new(""), default_root.clone()),
            None
        );
        assert_eq!(
            parse_corpus_dump_root(OsStr::new("0"), default_root.clone()),
            None
        );
        assert_eq!(
            parse_corpus_dump_root(OsStr::new("false"), default_root.clone()),
            None
        );
        assert_eq!(
            parse_corpus_dump_root(OsStr::new("1"), default_root.clone()),
            default_root
        );
        assert_eq!(
            parse_corpus_dump_root(OsStr::new("TRUE"), default_root.clone()),
            default_root
        );
        assert_eq!(
            parse_corpus_dump_root(OsStr::new("D:\\offline\\corpus"), default_root),
            Some(PathBuf::from("D:\\offline\\corpus"))
        );
    }

    #[test]
    fn slugify_case_name_normalizes_titles_and_handles_non_ascii() {
        assert_eq!(
            slugify_case_name("【NEW OUTFIT REVEAL】Dressing Up Real #FancyRyS 👗"),
            "new-outfit-reveal-dressing-up-real-fancyrys"
        );
        assert_eq!(slugify_case_name("日本語だけ"), "case");
    }

    #[test]
    fn dump_corpus_case_writes_all_files_and_avoids_collisions() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let meta = CorpusDumpMeta {
            title: "Nvidia CEO: Jensen Huang".to_owned(),
            source_name: Some("Nvidia CEO: Jensen Huang".to_owned()),
            source_url: Some("https://example.com/watch?v=1".to_owned()),
            media_type: Some("YouTube".to_owned()),
            model: Some("transcribe-2".to_owned()),
        };
        let hints = TranscriptionHints {
            terms: vec!["Jensen Huang".to_owned()],
            phrases: Vec::new(),
        };
        let word = Word {
            text: "Hello".to_owned(),
            space_before: false,
            start: Duration::ZERO,
            end: Duration::from_millis(500),
            confidence: Some(0.95),
            alternative: None,
        };
        let transcript = Transcript {
            duration: Duration::from_secs(1),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(1),
                words: vec![word],
            }],
        };
        let report = RefineReport {
            changes: vec![RefineChange {
                original: "Iris".to_owned(),
                replacement: "IRyS".to_owned(),
                reason: "phonetic_entity",
            }],
        };

        let first = dump_corpus_case(
            temp.path(),
            CorpusDumpPayload {
                meta: &meta,
                duration: Some(Duration::from_secs(1)),
                hints: &hints,
                user_context: None,
                raw: &transcript,
                corrected: &transcript,
                report: &report,
            },
        )?;
        let second = dump_corpus_case(
            temp.path(),
            CorpusDumpPayload {
                meta: &meta,
                duration: Some(Duration::from_secs(1)),
                hints: &hints,
                user_context: Some("reference notes"),
                raw: &transcript,
                corrected: &transcript,
                report: &report,
            },
        )?;

        assert_eq!(
            first.file_name().and_then(OsStr::to_str),
            Some("nvidia-ceo-jensen-huang")
        );
        assert_eq!(
            second.file_name().and_then(OsStr::to_str),
            Some("nvidia-ceo-jensen-huang-2")
        );
        for name in [
            "meta.json",
            "raw_transcript.json",
            "corrected.json",
            "refine_report.json",
        ] {
            assert!(first.join(name).is_file(), "missing {name}");
            assert!(second.join(name).is_file(), "missing {name}");
        }
        let meta_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(second.join("meta.json"))?)?;
        assert_eq!(meta_json["origin"], "live_dump");
        assert_eq!(meta_json["needs_paragraphs"], true);
        assert_eq!(meta_json["user_context"], "reference notes");
        Ok(())
    }
}
