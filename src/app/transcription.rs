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
use std::{path::PathBuf, sync::Arc};

const GPU_BEAM_SIZE: u8 = 3;

pub(super) struct TranscriptionRequest {
    pub audio: Arc<import::Audio>,
    pub model_kind: ModelKind,
    pub model_path: PathBuf,
    pub gpu_worker: Option<gpu::Worker>,
    pub parakeet_audit: Option<ParakeetPaths>,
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
        if self.control.cancelled() {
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
