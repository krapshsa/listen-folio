use crate::audio::WHISPER_RATE;
use anyhow::{Context, Result, anyhow};
use std::path::Path;
use whisper_rs::{WhisperVadContext, WhisperVadContextParams, WhisperVadParams};

const VAD_THRESHOLD: f32 = 0.35;
const VAD_MIN_SPEECH_MS: i32 = 200;
const VAD_MIN_SILENCE_MS: i32 = 150;
const VAD_MAX_SPEECH_SECS: f32 = 24.0;
const VAD_SPEECH_PAD_MS: i32 = 250;

const MAX_CHUNK_SAMPLES: usize = 25 * WHISPER_RATE;
const MAX_MERGE_GAP_SAMPLES: usize = 4 * WHISPER_RATE;
const MIN_CHUNK_SAMPLES: usize = WHISPER_RATE / 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SpeechChunk {
    pub(super) start_sample: usize,
    pub(super) end_sample: usize,
}

impl SpeechChunk {
    pub(super) fn len(self) -> usize {
        self.end_sample.saturating_sub(self.start_sample)
    }
}

/// Runs Silero VAD on 16 kHz mono audio and packs detected speech spans into
/// contiguous chunks of at most 25 seconds aligned to natural pauses.
pub(super) fn detect_chunks(
    vad_model: &Path,
    samples: &[f32],
    threads: usize,
) -> Result<Vec<SpeechChunk>> {
    let model_path = vad_model
        .to_str()
        .context("VAD model path contains invalid characters")?;
    let mut ctx_params = WhisperVadContextParams::new();
    ctx_params.set_use_gpu(false);
    ctx_params.set_n_threads(threads.clamp(1, 4) as i32);

    let mut vad = WhisperVadContext::new(model_path, ctx_params)
        .map_err(|error| anyhow!("Failed to load Silero VAD model: {error}"))?;
    let segments = vad
        .segments_from_samples(default_vad_params(), samples)
        .map_err(|error| anyhow!("Silero VAD speech detection failed: {error}"))?;

    let raw_spans: Vec<SpeechChunk> = segments
        .filter_map(|segment| {
            let start = centiseconds_to_sample(segment.start, samples.len());
            let end = centiseconds_to_sample(segment.end, samples.len());
            (end > start).then_some(SpeechChunk {
                start_sample: start,
                end_sample: end,
            })
        })
        .collect();

    Ok(pack_speech_chunks(&raw_spans, samples.len()))
}

fn default_vad_params() -> WhisperVadParams {
    let mut params = WhisperVadParams::new();
    params.set_threshold(VAD_THRESHOLD);
    params.set_min_speech_duration(VAD_MIN_SPEECH_MS);
    params.set_min_silence_duration(VAD_MIN_SILENCE_MS);
    params.set_max_speech_duration(VAD_MAX_SPEECH_SECS);
    params.set_speech_pad(VAD_SPEECH_PAD_MS);
    params.set_samples_overlap(0.0);
    params
}

fn centiseconds_to_sample(centiseconds: f32, total_samples: usize) -> usize {
    if !centiseconds.is_finite() || centiseconds <= 0.0 {
        return 0;
    }
    let samples = (f64::from(centiseconds) * 0.01 * WHISPER_RATE as f64).round();
    (samples.max(0.0) as usize).min(total_samples)
}

fn pack_speech_chunks(spans: &[SpeechChunk], total_samples: usize) -> Vec<SpeechChunk> {
    if spans.is_empty() || total_samples == 0 {
        return Vec::new();
    }

    let mut packed: Vec<SpeechChunk> = Vec::new();
    for &raw in spans {
        let start = raw.start_sample.min(total_samples);
        let end = raw.end_sample.min(total_samples);
        if end > start {
            append_or_merge_span(&mut packed, start, end);
        }
    }

    // Avoid feeding sub-250ms noise blips to Whisper as standalone chunks.
    if packed.len() > 1 {
        packed.retain(|chunk| chunk.len() >= MIN_CHUNK_SAMPLES);
    }
    packed
}

fn append_or_merge_span(packed: &mut Vec<SpeechChunk>, start: usize, end: usize) {
    if let Some(current) = packed.last_mut() {
        let gap = start.saturating_sub(current.end_sample);
        let combined_end = current.end_sample.max(end);
        if gap <= MAX_MERGE_GAP_SAMPLES
            && combined_end.saturating_sub(current.start_sample) <= MAX_CHUNK_SAMPLES
        {
            current.end_sample = combined_end;
            return;
        }
        // Prevent overlap between consecutive chunks so words at boundaries are not duplicated.
        let clamped_start = start.max(current.end_sample);
        if end > clamped_start {
            packed.push(SpeechChunk {
                start_sample: clamped_start,
                end_sample: end,
            });
        }
    } else {
        packed.push(SpeechChunk {
            start_sample: start,
            end_sample: end,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(start_s: usize, end_s: usize) -> SpeechChunk {
        SpeechChunk {
            start_sample: start_s * WHISPER_RATE,
            end_sample: end_s * WHISPER_RATE,
        }
    }

    #[test]
    fn merges_nearby_spans_up_to_25s_and_splits_on_long_silence() {
        let total = 60 * WHISPER_RATE;
        let spans = vec![
            chunk(1, 8),
            chunk(9, 18),   // merges with [1, 8] -> [1, 18]
            chunk(20, 29),  // would exceed 25s -> new chunk [20, 29]
            chunk(36, 45),  // 7s silence gap (> 4s) -> new chunk [36, 45]
            chunk(46, 55),  // merges with [36, 45] -> [36, 55]
        ];
        let packed = pack_speech_chunks(&spans, total);
        assert_eq!(packed, vec![chunk(1, 18), chunk(20, 29), chunk(36, 55)]);
    }

    #[test]
    fn prevents_overlap_between_adjacent_split_chunks() {
        let total = 60 * WHISPER_RATE;
        let spans = vec![chunk(0, 22), chunk(21, 35)];
        let packed = pack_speech_chunks(&spans, total);
        assert_eq!(packed, vec![chunk(0, 22), chunk(22, 35)]);
    }
}
