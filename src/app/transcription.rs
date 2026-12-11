use super::{CompletedTranscription, Message};
use crate::{
    gpu, import,
    model::ModelKind,
    ocr,
    parakeet::{self, ParakeetPaths},
};
use async_channel::Sender;
use listenfolio_transcription::transcript::{
    self, DecodingMode, DtwPreset, TranscribeJob, Transcript, TranscriptionControl,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const GPU_BEAM_SIZE: u8 = 3;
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

pub(super) struct TranscriptionRequest {
    pub audio: Arc<import::Audio>,
    pub model_kind: ModelKind,
    pub model_path: PathBuf,
    pub gpu_worker: Option<gpu::Worker>,
    pub parakeet_audit: Option<ParakeetPaths>,
    pub video_ocr: bool,
    pub control: Arc<TranscriptionControl>,
}

impl TranscriptionRequest {
    pub fn run(self, sender: &Sender<Message>) -> anyhow::Result<CompletedTranscription> {
        let (transcript, gpu) = self.recognize(sender)?;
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
                import::subtitles::align_with_transcript(cues, &transcript)
            }
            None => self.post_process(transcript, sender),
        };
        Ok(CompletedTranscription { transcript, gpu })
    }

    fn post_process(&self, transcript: Transcript, sender: &Sender<Message>) -> Transcript {
        let mut transcript = transcript.into_readable_paragraphs();
        let mut hints = self.audio.hints.clone();
        self.enrich_hints_with_video_ocr(&mut hints, transcript.duration);

        let is_english = transcript::is_likely_english(&transcript);
        let ngram = if is_english && !self.control.cancelled() {
            crate::model::ensure_english_ngram()
        } else {
            None
        };

        if self.model_kind.is_whisper()
            && !self.control.cancelled()
            && let Some(paths) = &self.parakeet_audit
            && is_english
        {
            let _ = sender.try_send(Message::AuditStarted);
            log::info!(
                target: "Transcription",
                "Detected English audio; starting Parakeet acoustic audit."
            );
            match parakeet::transcribe(paths, &self.audio.path, &self.control, || {}) {
                Ok(secondary) if !self.control.cancelled() => {
                    let report = transcript::fuse_secondary(
                        &mut transcript,
                        &secondary,
                        &hints,
                        ngram.as_ref(),
                    );
                    if !report.auto_resolved.is_empty() || report.alternatives_marked > 0 {
                        log::info!(
                            target: "Transcription",
                            "Parakeet English audit completed: auto-resolved {} items, marked {} disagreements.",
                            report.auto_resolved.len(),
                            report.alternatives_marked
                        );
                    }
                }
                Ok(_) => {}
                Err(_) if self.control.cancelled() => return transcript,
                Err(error) => {
                    log::warn!(
                        target: "Transcription",
                        "Parakeet English audit failed; keeping Whisper transcript: {error:#}"
                    );
                }
            }
        }

        if self.control.cancelled() {
            return transcript;
        }

        if let Some(scorer) = &ngram {
            let ngram_changes = transcript::ngram::refine_minimal_pairs(&mut transcript, &hints, scorer);
            if !ngram_changes.is_empty() {
                let preview: Vec<String> = ngram_changes
                    .iter()
                    .take(5)
                    .map(|change| format!("{} -> {}", change.original, change.replacement))
                    .collect();
                log::info!(
                    target: "N-gram",
                    "Refined {} confusable words using English 3-gram context ({}).",
                    ngram_changes.len(),
                    preview.join(", ")
                );
            }
        }

        let report = transcript::refine(&mut transcript, &hints);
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
                "Auto-corrected {} proper nouns or phrases ({}).",
                report.changes.len(),
                preview.join(", ")
            );
        }
        transcript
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

    fn recognize(&self, sender: &Sender<Message>) -> anyhow::Result<(Transcript, bool)> {
        let ready = || {
            let _ = sender.try_send(Message::TranscriptionStarted);
        };
        let path = &self.audio.path;
        if self.model_kind.is_parakeet() {
            let paths = ParakeetPaths::from_dir(&self.model_path);
            let transcript = parakeet::transcribe(&paths, path, &self.control, ready)?;
            return Ok((transcript, self.gpu_worker.is_some()));
        }
        let vad_model = crate::model::ensure_whisper_vad();
        if let Some(worker) = &self.gpu_worker {
            match gpu::transcribe(
                worker,
                gpu::TranscribeOptions {
                    model: &self.model_path,
                    input: path,
                    decoding: DecodingMode::BeamSearch {
                        beam_size: GPU_BEAM_SIZE,
                    },
                    vad_model: vad_model.as_deref(),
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
        let dtw_preset = match self.model_kind {
            ModelKind::Small => DtwPreset::Small,
            ModelKind::LargeV3Turbo => DtwPreset::LargeV3Turbo,
            ModelKind::LargeV3 | ModelKind::Parakeet => DtwPreset::LargeV3,
        };
        let transcript = transcript::transcribe(
            TranscribeJob {
                model: &self.model_path,
                input: path,
                gpu_device: None,
                dtw_preset,
                decoding: DecodingMode::Greedy,
                vad_model: vad_model.as_deref(),
            },
            &self.control,
            ready,
        )?;
        Ok((transcript, false))
    }
}

#[cfg(test)]
mod tests {
    use super::{EtaEstimator, FuzzyEta};
    use std::time::{Duration, Instant};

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

        // Zero progress (e.g. Parakeet CLI) never produces an ETA.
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
}
