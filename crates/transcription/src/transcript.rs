use crate::audio;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
    time::Duration,
};
use unicode_segmentation::UnicodeSegmentation;
use whisper_rs::{
    DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext,
    WhisperContextParameters, WhisperSysContext, WhisperSysState,
};

mod fusion;
mod hints;
pub mod ngram;
mod paragraphs;
mod refine;
mod timing;
mod vad;
pub use fusion::{FusionChange, FusionReport, fuse_secondary, is_likely_english};
pub use hints::{MediaMetadata, TranscriptionHints};
pub use ngram::NgramScorer;
pub use paragraphs::{SegmentSplitMap, needs_joining_space};
pub use refine::{RefineChange, RefineReport, refine};
use timing::{DtwToken, TimedToken, boundary_time, dtw_intervals};

#[derive(Clone, Serialize, Deserialize)]
pub struct Transcript {
    pub duration: Duration,
    pub segments: Vec<Segment>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Segment {
    pub start: Duration,
    pub end: Duration,
    pub words: Vec<Word>,
}

fn default_span_len() -> usize {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordAlternative {
    pub text: String,
    #[serde(default = "default_span_len")]
    pub span_len: usize,
    #[serde(default)]
    pub span_offset: usize,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub space_before: bool,
    pub start: Duration,
    pub end: Duration,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<WordAlternative>,
}

impl Word {
    pub fn needs_review(&self) -> bool {
        self.alternative.is_some() || self.confidence.is_some_and(|score| score < 0.65)
    }
}

impl Transcript {
    pub fn active_word(&self, position: Duration) -> Option<(usize, usize)> {
        let row = self
            .segments
            .partition_point(|segment| segment.start <= position)
            .checked_sub(1)?;
        let segment = &self.segments[row];
        if position >= segment.end {
            return None;
        }
        let column = segment
            .words
            .partition_point(|word| word.start <= position)
            .checked_sub(1)?;
        (position < segment.words[column].end).then_some((row, column))
    }
}

#[derive(Default)]
pub struct TranscriptionControl {
    cancelled: AtomicBool,
    progress: AtomicU8,
}

impl TranscriptionControl {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn progress(&self) -> u8 {
        self.progress.load(Ordering::Relaxed)
    }

    pub fn set_progress(&self, progress: u8) {
        self.progress.store(progress.min(100), Ordering::Relaxed);
    }
}

struct ProgressSlice<'a> {
    control: &'a TranscriptionControl,
    base_percent: u8,
    span_percent: u8,
}

unsafe extern "C" fn progress_callback(
    _: *mut WhisperSysContext,
    _: *mut WhisperSysState,
    percent: i32,
    data: *mut c_void,
) {
    let slice = unsafe { &*data.cast::<ProgressSlice<'_>>() };
    let local = percent.clamp(0, 100) as u32;
    let mapped = u32::from(slice.base_percent) + (local * u32::from(slice.span_percent) / 100);
    slice
        .control
        .progress
        .fetch_max(mapped.min(99) as u8, Ordering::Relaxed);
}

unsafe extern "C" fn abort_callback(data: *mut c_void) -> bool {
    unsafe { &*data.cast::<TranscriptionControl>() }.cancelled()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DtwPreset {
    Small,
    LargeV3Turbo,
    LargeV3,
}

impl DtwPreset {
    pub fn from_model_path(path: &Path) -> Self {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_ascii_lowercase);
        match name.as_deref() {
            Some(name) if name.contains("small") => Self::Small,
            Some(name) if name.contains("large-v3-turbo") || name.contains("turbo") => {
                Self::LargeV3Turbo
            }
            _ => Self::LargeV3,
        }
    }

    fn into_whisper(self) -> DtwModelPreset {
        match self {
            Self::Small => DtwModelPreset::Small,
            Self::LargeV3Turbo => DtwModelPreset::LargeV3Turbo,
            Self::LargeV3 => DtwModelPreset::LargeV3,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecodingMode {
    #[default]
    Greedy,
    BeamSearch {
        beam_size: u8,
    },
}

pub struct TranscribeJob<'a> {
    pub model: &'a Path,
    pub input: &'a Path,
    pub gpu_device: Option<i32>,
    pub dtw_preset: DtwPreset,
    pub decoding: DecodingMode,
    pub vad_model: Option<&'a Path>,
}

const VAD_MIN_AUDIO_SAMPLES: usize = 26 * audio::WHISPER_RATE;

pub fn transcribe(
    job: TranscribeJob<'_>,
    control: &TranscriptionControl,
    on_ready: impl FnOnce(),
) -> Result<Transcript> {
    let samples = audio::read_for_whisper(job.input, || control.cancelled())?;
    let duration = Duration::from_secs_f64(samples.len() as f64 / audio::WHISPER_RATE as f64);
    let threads = std::thread::available_parallelism()
        .map_or(1, |count| count.get().saturating_sub(1).clamp(1, 8));

    let chunks = plan_audio_chunks(job.vad_model, &samples, threads);
    ensure!(!control.cancelled(), "Transcription stopped");

    let mut options = WhisperContextParameters::new();
    match job.gpu_device {
        Some(device) => {
            options.use_gpu(true);
            options.gpu_device(device);
        }
        None => {
            options.use_gpu(false);
        }
    }
    options.dtw_parameters(DtwParameters {
        mode: DtwMode::ModelPreset {
            model_preset: job.dtw_preset.into_whisper(),
        },
        ..Default::default()
    });
    let context = WhisperContext::new_with_params(job.model, options)
        .context("Failed to load Whisper model")?;
    ensure!(!control.cancelled(), "Transcription stopped");
    let mut state = context.create_state().context("Failed to initialize Whisper")?;
    let duration_ms = duration.as_millis() as u64;
    let total_chunk_samples: usize = chunks.iter().map(|chunk| chunk.len()).sum::<usize>().max(1);

    ensure!(!control.cancelled(), "Transcription stopped");
    on_ready();

    let mut decoder = ChunkDecoder {
        context: &context,
        state: &mut state,
        threads,
        decoding: job.decoding,
        duration_ms,
        control,
        detected_language: None,
        last_end: 0,
        segments: Vec::new(),
    };
    let mut processed_samples = 0usize;

    for chunk in chunks {
        ensure!(!control.cancelled(), "Transcription stopped");
        let base_percent = ((processed_samples as u64 * 99) / total_chunk_samples as u64) as u8;
        let next_samples = processed_samples.saturating_add(chunk.len());
        let next_percent = ((next_samples as u64 * 99) / total_chunk_samples as u64) as u8;
        let progress_slice = ProgressSlice {
            control,
            base_percent,
            span_percent: next_percent.saturating_sub(base_percent).max(1),
        };
        let chunk_offset_ms = (chunk.start_sample as u64 * 1000) / audio::WHISPER_RATE as u64;
        let chunk_samples = &samples[chunk.start_sample..chunk.end_sample];

        decoder.transcribe_chunk(chunk_samples, chunk_offset_ms, &progress_slice)?;
        processed_samples = next_samples;
    }

    control.set_progress(100);
    Ok(Transcript {
        duration,
        segments: decoder.segments,
    })
}

const LANG_LOCK_MIN_SAMPLES: usize = 5 * audio::WHISPER_RATE;

struct ChunkDecoder<'a> {
    context: &'a WhisperContext,
    state: &'a mut whisper_rs::WhisperState,
    threads: usize,
    decoding: DecodingMode,
    duration_ms: u64,
    control: &'a TranscriptionControl,
    detected_language: Option<&'static str>,
    last_end: u64,
    segments: Vec<Segment>,
}

fn plan_audio_chunks(
    vad_model: Option<&Path>,
    samples: &[f32],
    threads: usize,
) -> Vec<vad::SpeechChunk> {
    let full = vec![vad::SpeechChunk {
        start_sample: 0,
        end_sample: samples.len(),
    }];
    let Some(vad_path) = vad_model else {
        return full;
    };
    if samples.len() <= VAD_MIN_AUDIO_SAMPLES {
        return full;
    }
    match vad::detect_chunks(vad_path, samples, threads) {
        Ok(chunks) if !chunks.is_empty() => chunks,
        Ok(_) => full,
        Err(error) => {
            eprintln!("Silero VAD segmentation failed, falling back to full-audio recognition: {error:#}");
            full
        }
    }
}

impl ChunkDecoder<'_> {
    fn transcribe_chunk(
        &mut self,
        chunk_samples: &[f32],
        offset_ms: u64,
        progress: &ProgressSlice<'_>,
    ) -> Result<()> {
        let strategy = match self.decoding {
            DecodingMode::Greedy => SamplingStrategy::Greedy { best_of: 1 },
            DecodingMode::BeamSearch { beam_size } => SamplingStrategy::BeamSearch {
                beam_size: i32::from(beam_size.clamp(2, 8)),
                patience: -1.0,
            },
        };
        let mut params = FullParams::new(strategy);
        params.set_n_threads(self.threads as i32);
        params.set_language(self.detected_language);
        // Decode each audio window independently so a repeated phrase cannot seed later windows.
        params.set_n_max_text_ctx(0);
        params.set_token_timestamps(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        let progress_ptr = (progress as *const ProgressSlice<'_>)
            .cast_mut()
            .cast::<c_void>();
        let abort_ptr = (self.control as *const TranscriptionControl)
            .cast_mut()
            .cast::<c_void>();
        // SAFETY: `self.state.full` consumes `params` synchronously before `progress` or
        // `self.control` can be dropped, and both callbacks only read/write atomics.
        unsafe {
            params.set_progress_callback(Some(progress_callback));
            params.set_progress_callback_user_data(progress_ptr);
            params.set_abort_callback(Some(abort_callback));
            params.set_abort_callback_user_data(abort_ptr);
        }
        ensure!(!self.control.cancelled(), "Transcription stopped");
        let result = self.state.full(params, chunk_samples);
        ensure!(!self.control.cancelled(), "Transcription stopped");
        result.context("Whisper transcription failed")?;

        let segments_before = self.segments.len();
        self.collect_segments(offset_ms)?;
        if self.detected_language.is_none()
            && chunk_samples.len() >= LANG_LOCK_MIN_SAMPLES
            && self.segments.len() > segments_before
        {
            self.detected_language =
                whisper_rs::get_lang_str(self.state.full_lang_id_from_state());
        }
        Ok(())
    }

    fn collect_segments(&mut self, offset: u64) -> Result<()> {
        let duration_ms = self.duration_ms;
        for segment in self.state.as_iter() {
            ensure!(!self.control.cancelled(), "Transcription stopped");
            let start = offset
                .saturating_add(milliseconds(segment.start_timestamp()))
                .clamp(self.last_end, duration_ms);
            let end = offset
                .saturating_add(milliseconds(segment.end_timestamp()))
                .clamp(start, duration_ms);
            let mut tokens = Vec::new();
            let mut dtw = Vec::new();
            let mut probabilities = Vec::new();
            let mut bytes = Vec::new();
            let mut last_token_end = start;
            for token in (0..segment.n_tokens()).filter_map(|index| segment.get_token(index)) {
                if token.token_id() >= self.context.token_eot() {
                    continue;
                }
                let text = token.to_bytes()?;
                if text.is_empty() {
                    continue;
                }

                let byte_offset = bytes.len();
                bytes.extend_from_slice(text);
                let data = token.token_data();
                probabilities.push((byte_offset..bytes.len(), data.p));
                dtw.push(DtwToken {
                    bytes: byte_offset..bytes.len(),
                    start: (data.t_dtw >= 0)
                        .then(|| offset.saturating_add(milliseconds(data.t_dtw))),
                    estimated_duration: milliseconds(data.t1).saturating_sub(milliseconds(data.t0)),
                });
                if data.t0 >= 0 && data.t1 > data.t0 {
                    let token_start = offset
                        .saturating_add(milliseconds(data.t0))
                        .clamp(last_token_end, end);
                    let token_end = offset
                        .saturating_add(milliseconds(data.t1))
                        .clamp(token_start, end);
                    if token_end > token_start {
                        tokens.push(TimedToken {
                            bytes: byte_offset..bytes.len(),
                            start: token_start,
                            end: token_end,
                        });
                        last_token_end = token_end;
                    }
                }
            }

            // Whisper may split a Unicode character across multiple tokens.
            let words = match std::str::from_utf8(&bytes) {
                Ok(text) => match dtw_intervals(text, &dtw, offset, self.last_end, duration_ms) {
                    Some(aligned) => {
                        let aligned_start = aligned.first().map_or(start, |token| token.start);
                        let aligned_end = aligned.last().map_or(end, |token| token.end);
                        split_words(text, &aligned, aligned_start, aligned_end, &probabilities)
                    }
                    None => split_words(text, &tokens, start, end, &probabilities),
                },
                Err(_) => split_words(&segment.to_str_lossy()?, &[], start, end, &[]),
            };
            if let (Some(first), Some(last)) = (words.first(), words.last()) {
                self.last_end = last.end.as_millis() as u64;
                self.segments.push(Segment {
                    start: first.start,
                    end: last.end,
                    words,
                });
            }
        }
        Ok(())
    }
}

fn milliseconds(centiseconds: i64) -> u64 {
    (centiseconds.max(0) as u64).saturating_mul(10)
}

pub struct WordPiece {
    pub offset: usize,
    pub piece_len: usize,
    pub text: String,
    pub space_before: bool,
}

pub fn split_word_pieces(text: &str) -> Vec<WordPiece> {
    let mut words: Vec<WordPiece> = Vec::new();
    let mut prefix = String::new();
    let mut space_before = false;
    for (offset, piece) in text.split_word_bound_indices() {
        if piece.chars().all(char::is_whitespace) {
            space_before = !words.is_empty();
        } else if piece.chars().any(char::is_alphanumeric) {
            prefix.push_str(piece);
            words.push(WordPiece {
                offset,
                piece_len: piece.len(),
                text: std::mem::take(&mut prefix),
                space_before,
            });
            space_before = false;
        } else if !space_before && let Some(word) = words.last_mut() {
            word.text.push_str(piece);
        } else {
            prefix.push_str(piece);
        }
    }
    if let Some(word) = words.last_mut() {
        word.text.push_str(&prefix);
    }
    words
}

fn split_words(
    text: &str,
    tokens: &[TimedToken],
    start: u64,
    end: u64,
    probabilities: &[(std::ops::Range<usize>, f32)],
) -> Vec<Word> {
    split_word_pieces(text)
        .into_iter()
        .map(|piece| {
            let from = boundary_time(piece.offset, false, text.len(), tokens, start, end);
            let to = boundary_time(
                piece.offset + piece.piece_len,
                true,
                text.len(),
                tokens,
                start,
                end,
            );
            let first = probabilities.partition_point(|(bytes, _)| bytes.end <= piece.offset);
            let (sum, count) = probabilities[first..]
                .iter()
                .take_while(|(bytes, _)| bytes.start < piece.offset + piece.piece_len)
                .map(|(_, score)| *score)
                .filter(|score| (0.0..=1.0).contains(score))
                .fold((0.0, 0), |(sum, count), score| (sum + score, count + 1));
            Word {
                text: piece.text,
                space_before: piece.space_before,
                start: Duration::from_millis(from),
                end: Duration::from_millis(to.max(from)),
                confidence: (count > 0).then(|| sum / count as f32),
                alternative: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn averages_text_token_scores_even_without_token_timestamps() {
        let words = split_words(" hardware", &[], 0, 1000, &[(0..5, 0.4), (5..9, 0.8)]);
        assert_eq!(words[0].text, "hardware");
        assert!((words[0].confidence.unwrap() - 0.6).abs() < 0.0001);
        assert!(words[0].needs_review());
        let legacy = serde_json::json!({
            "text": "hardware", "space_before": false,
            "start": {"secs": 0, "nanos": 0}, "end": {"secs": 1, "nanos": 0}
        });
        let word: Word = serde_json::from_value(legacy).unwrap();
        assert!(!word.needs_review());
    }

    #[test]
    fn whisper_callbacks_report_progress_and_respect_stop() {
        let control = TranscriptionControl::default();
        let slice = ProgressSlice {
            control: &control,
            base_percent: 20,
            span_percent: 50,
        };
        let progress_data = (&slice as *const ProgressSlice<'_>).cast_mut().cast();
        let abort_data = (&control as *const TranscriptionControl).cast_mut().cast();
        unsafe {
            progress_callback(std::ptr::null_mut(), std::ptr::null_mut(), 50, progress_data);
            progress_callback(std::ptr::null_mut(), std::ptr::null_mut(), 20, progress_data);
            assert_eq!(control.progress(), 45);
            assert!(!abort_callback(abort_data));
            control.cancel();
            assert!(abort_callback(abort_data));
        }
    }

    #[test]
    fn infers_dtw_preset_from_model_filename() {
        assert_eq!(
            DtwPreset::from_model_path(Path::new("models/ggml-small.bin")),
            DtwPreset::Small
        );
        assert_eq!(
            DtwPreset::from_model_path(Path::new("models/GGML-LARGE-V3-TURBO.BIN")),
            DtwPreset::LargeV3Turbo
        );
        assert_eq!(
            DtwPreset::from_model_path(Path::new("models/ggml-large-v3.bin")),
            DtwPreset::LargeV3
        );
        assert_eq!(
            DtwPreset::from_model_path(Path::new("custom.bin")),
            DtwPreset::LargeV3
        );
    }
}
