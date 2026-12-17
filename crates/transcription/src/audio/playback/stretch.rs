use rodio::{ChannelCount, SampleRate, Source};
use std::{
    f32::consts::PI,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

pub const MIN_PLAYBACK_SPEED: f32 = 0.50;
pub const MAX_PLAYBACK_SPEED: f32 = 3.00;
pub const PLAYBACK_SPEED_STEP: f32 = 0.05;

const HOP_MS: u32 = 20;
const SEARCH_MS: u32 = 15;
const CORRELATION_STRIDE: usize = 4;
const SEARCH_STEP: usize = 2;

pub(super) fn clamp_speed(speed: f32) -> f32 {
    if !speed.is_finite() {
        return 1.0;
    }
    speed.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
}

pub(super) struct StretchControl {
    speed_bits: AtomicU32,
    media_frames: AtomicU64,
    sample_rate: SampleRate,
}

impl StretchControl {
    pub(super) fn new(speed: f32, sample_rate: SampleRate) -> Self {
        Self {
            speed_bits: AtomicU32::new(clamp_speed(speed).to_bits()),
            media_frames: AtomicU64::new(0),
            sample_rate,
        }
    }

    pub(super) fn speed(&self) -> f32 {
        f32::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }

    pub(super) fn set_speed(&self, speed: f32) {
        self.speed_bits
            .store(clamp_speed(speed).to_bits(), Ordering::Relaxed);
    }

    pub(super) fn set_media_frames(&self, frames: u64) {
        self.media_frames.store(frames, Ordering::Relaxed);
    }

    pub(super) fn position(&self) -> Duration {
        let frames = self.media_frames.load(Ordering::Relaxed);
        Duration::from_secs_f64(frames as f64 / f64::from(self.sample_rate.get()))
    }
}

/// Real-time WSOLA (Waveform Similarity Overlap-Add) time-stretcher that changes
/// playback speed while preserving voice pitch and tracking exact source-media position.
pub(super) struct TimeStretch<S> {
    source: S,
    channel_count: ChannelCount,
    channels: usize,
    sample_rate: SampleRate,
    total_duration: Option<Duration>,
    hop: usize,
    search: usize,
    fade_in: Vec<f32>,
    control: Arc<StretchControl>,
    input: Vec<f32>,
    input_base_frame: u64,
    eof: bool,
    primed: bool,
    finished: bool,
    nominal_pos: f64,
    tail: Vec<f32>,
    out: Vec<f32>,
    out_cursor: usize,
    media_cursor_frame: u64,
    hop_start_frame: u64,
    hop_frame_span: u64,
}

impl<S: Source> TimeStretch<S> {
    pub(super) fn new(source: S, control: Arc<StretchControl>) -> Self {
        let channel_count = source.channels();
        let channels = usize::from(channel_count.get());
        let sample_rate = source.sample_rate();
        let total_duration = source.total_duration();
        let hop = ((u64::from(sample_rate.get()) * u64::from(HOP_MS)) / 1000).max(16) as usize;
        let search =
            ((u64::from(sample_rate.get()) * u64::from(SEARCH_MS)) / 1000).max(4) as usize;
        let fade_in = (0..hop)
            .map(|i| 0.5 * (1.0 - (PI * i as f32 / hop as f32).cos()))
            .collect();
        Self {
            source,
            channel_count,
            channels,
            sample_rate,
            total_duration,
            hop,
            search,
            fade_in,
            control,
            input: Vec::with_capacity((hop * 2 + search * 2) * channels),
            input_base_frame: 0,
            eof: false,
            primed: false,
            finished: false,
            nominal_pos: 0.0,
            tail: Vec::new(),
            out: Vec::with_capacity(hop * channels),
            out_cursor: 0,
            media_cursor_frame: 0,
            hop_start_frame: 0,
            hop_frame_span: 0,
        }
    }

    fn input_frames(&self) -> usize {
        self.input.len() / self.channels
    }

    fn total_buffered_end(&self) -> u64 {
        self.input_base_frame + self.input_frames() as u64
    }

    fn fill_until(&mut self, target_end_frame: u64) {
        if self.eof {
            return;
        }
        while self.total_buffered_end() < target_end_frame {
            let mut read = 0;
            for _ in 0..self.channels {
                if let Some(sample) = self.source.next() {
                    self.input.push(sample);
                    read += 1;
                } else {
                    self.eof = true;
                    break;
                }
            }
            if read < self.channels {
                self.input.truncate(self.input.len() - read);
                break;
            }
        }
    }

    fn drop_before(&mut self, keep_from_frame: u64) {
        let drop_frames = keep_from_frame.saturating_sub(self.input_base_frame) as usize;
        let drop_frames = drop_frames.min(self.input_frames());
        if drop_frames > 0 {
            self.input.drain(..drop_frames * self.channels);
            self.input_base_frame += drop_frames as u64;
        }
    }

    fn produce_next_hop(&mut self) {
        self.out.clear();
        self.out_cursor = 0;
        if self.finished {
            return;
        }
        if !self.primed {
            self.produce_initial_hop();
            return;
        }

        let speed = self.control.speed();
        self.nominal_pos += self.hop as f64 * f64::from(speed);
        let nominal_frame = self.nominal_pos.round() as u64;
        let search_start = nominal_frame.saturating_sub(self.search as u64);
        let search_end = nominal_frame + self.search as u64;
        let window_frames = (self.hop * 2) as u64;

        self.fill_until(search_end + window_frames);
        let available_end = self.total_buffered_end();
        if nominal_frame + self.hop as u64 > available_end {
            self.flush_remaining(available_end);
            return;
        }

        let best_frame = if (speed - 1.0).abs() < 1e-4 {
            nominal_frame
        } else {
            self.find_best_candidate(search_start, search_end, available_end)
        };
        let local_start = best_frame.saturating_sub(self.input_base_frame) as usize;
        let cand_sample_offset = local_start * self.channels;
        self.crossfade_with_candidate(cand_sample_offset);

        let next_tail_start = (local_start + self.hop) * self.channels;
        let next_tail_end = (next_tail_start + self.hop * self.channels).min(self.input.len());
        self.tail.clear();
        if next_tail_start < next_tail_end {
            self.tail
                .extend_from_slice(&self.input[next_tail_start..next_tail_end]);
        }

        let next_end = nominal_frame + self.hop as u64;
        self.hop_start_frame = self.media_cursor_frame;
        self.hop_frame_span = next_end.saturating_sub(self.hop_start_frame);
        self.media_cursor_frame = next_end.max(self.hop_start_frame);
        self.drop_before(search_start);
    }

    fn produce_initial_hop(&mut self) {
        self.primed = true;
        let window_frames = (self.hop * 2) as u64;
        self.fill_until(window_frames);
        let available = self.input_frames();
        if available == 0 {
            self.finished = true;
            return;
        }
        if available <= self.hop {
            self.out.extend_from_slice(&self.input);
            self.hop_start_frame = 0;
            self.hop_frame_span = available as u64;
            self.media_cursor_frame = available as u64;
            self.finished = true;
            return;
        }
        let hop_samples = self.hop * self.channels;
        self.out.extend_from_slice(&self.input[..hop_samples]);
        let tail_end = (self.hop * 2).min(available) * self.channels;
        self.tail.clear();
        self.tail
            .extend_from_slice(&self.input[hop_samples..tail_end]);
        self.nominal_pos = 0.0;
        self.hop_start_frame = 0;
        self.hop_frame_span = self.hop as u64;
        self.media_cursor_frame = self.hop as u64;
    }

    fn flush_remaining(&mut self, end_frame: u64) {
        if !self.tail.is_empty() {
            self.out.extend_from_slice(&self.tail);
            self.tail.clear();
        }
        self.hop_start_frame = self.media_cursor_frame;
        self.hop_frame_span = end_frame.saturating_sub(self.hop_start_frame);
        self.media_cursor_frame = end_frame.max(self.hop_start_frame);
        self.finished = true;
    }

    fn find_best_candidate(&self, search_start: u64, search_end: u64, available_end: u64) -> u64 {
        let min_frame = search_start.max(self.input_base_frame);
        let max_frame = search_end.min(available_end.saturating_sub(self.hop as u64));
        if min_frame >= max_frame {
            return min_frame;
        }
        let mut best_frame = min_frame;
        let mut best_score = f32::NEG_INFINITY;
        let channels = self.channels;
        let mut frame = min_frame;
        while frame <= max_frame {
            let local = (frame - self.input_base_frame) as usize;
            let score = normalized_correlation(&self.tail, &self.input[local * channels..], self.hop, channels);
            if score > best_score {
                best_score = score;
                best_frame = frame;
            }
            frame += SEARCH_STEP as u64;
        }
        best_frame
    }

    fn crossfade_with_candidate(&mut self, cand_offset: usize) {
        let channels = self.channels;
        for (i, &w_in) in self.fade_in.iter().enumerate() {
            let w_out = 1.0 - w_in;
            let base = i * channels;
            let cand_base = cand_offset + base;
            for ch in 0..channels {
                let next = self.input.get(cand_base + ch).copied().unwrap_or(0.0);
                let sample = match self.tail.get(base + ch).copied() {
                    Some(prev) => prev * w_out + next * w_in,
                    None => next,
                };
                self.out.push(sample);
            }
        }
    }

    fn update_media_position(&self) {
        let total_out_frames = (self.out.len() / self.channels).max(1) as u64;
        let emitted_frames = (self.out_cursor / self.channels) as u64;
        let delta = self.hop_frame_span.saturating_mul(emitted_frames) / total_out_frames;
        self.control.set_media_frames(self.hop_start_frame + delta);
    }
}

fn normalized_correlation(reference: &[f32], candidate: &[f32], frames: usize, channels: usize) -> f32 {
    let mut dot = 0.0f32;
    let mut cand_energy = 0.0f32;
    let mut i = 0;
    while i < frames {
        let base = i * channels;
        let mut ref_mono = 0.0f32;
        let mut cand_mono = 0.0f32;
        for ch in 0..channels {
            ref_mono += reference.get(base + ch).copied().unwrap_or(0.0);
            cand_mono += candidate.get(base + ch).copied().unwrap_or(0.0);
        }
        dot += ref_mono * cand_mono;
        cand_energy += cand_mono * cand_mono;
        i += CORRELATION_STRIDE;
    }
    if cand_energy <= 1e-12 {
        return 0.0;
    }
    dot / cand_energy.sqrt()
}

impl<S: Source> Iterator for TimeStretch<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.out_cursor >= self.out.len() {
            self.produce_next_hop();
            if self.out.is_empty() {
                self.control
                    .set_media_frames(self.hop_start_frame + self.hop_frame_span);
                return None;
            }
        }
        let sample = self.out[self.out_cursor];
        self.out_cursor += 1;
        if self.out_cursor.is_multiple_of(self.channels) {
            self.update_media_position();
        }
        Some(sample)
    }
}

impl<S: Source> Source for TimeStretch<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.channel_count
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{f32::consts::TAU, num::NonZero};

    struct SineSource {
        samples: Vec<f32>,
        index: usize,
        sample_rate: SampleRate,
        channels: ChannelCount,
    }

    impl SineSource {
        fn mono(freq_hz: f32, duration_secs: f32, sample_rate: SampleRate) -> Self {
            let rate = sample_rate.get();
            let count = (duration_secs * rate as f32) as usize;
            let samples = (0..count)
                .map(|i| (TAU * freq_hz * i as f32 / rate as f32).sin() * 0.5)
                .collect();
            Self {
                samples,
                index: 0,
                sample_rate,
                channels: NonZero::new(1).unwrap(),
            }
        }
    }

    impl Iterator for SineSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            let sample = self.samples.get(self.index).copied()?;
            self.index += 1;
            Some(sample)
        }
    }

    impl Source for SineSource {
        fn current_span_len(&self) -> Option<usize> {
            Some(self.samples.len().saturating_sub(self.index))
        }

        fn channels(&self) -> ChannelCount {
            self.channels
        }

        fn sample_rate(&self) -> SampleRate {
            self.sample_rate
        }

        fn total_duration(&self) -> Option<Duration> {
            Some(Duration::from_secs_f64(
                self.samples.len() as f64 / f64::from(self.sample_rate.get()),
            ))
        }
    }

    fn estimate_frequency_hz(samples: &[f32], sample_rate: u32) -> f32 {
        let start = samples.len() / 5;
        let end = samples.len() * 4 / 5;
        let slice = &samples[start..end];
        let crossings = slice
            .windows(2)
            .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
            .count();
        crossings as f32 * sample_rate as f32 / slice.len() as f32
    }

    #[test]
    fn preserves_pitch_and_scales_duration_at_double_and_half_speed() {
        let sample_rate = NonZero::new(16_000).unwrap();
        let duration_secs = 2.0;

        for speed in [0.5f32, 1.0, 2.0, 3.0] {
            let control = Arc::new(StretchControl::new(speed, sample_rate));
            let stretch = TimeStretch::new(
                SineSource::mono(220.0, duration_secs, sample_rate),
                Arc::clone(&control),
            );
            let output: Vec<f32> = stretch.collect();
            let expected_len = (duration_secs / speed * sample_rate.get() as f32) as usize;
            let len_ratio = output.len() as f32 / expected_len as f32;
            assert!(
                (0.92..=1.08).contains(&len_ratio),
                "speed {speed}: output {} vs expected {}",
                output.len(),
                expected_len
            );
            let freq = estimate_frequency_hz(&output, sample_rate.get());
            assert!(
                (200.0..=240.0).contains(&freq),
                "speed {speed}: estimated pitch {freq} Hz drifted from 220 Hz"
            );
            let pos = control.position().as_secs_f32();
            assert!(
                (1.90..=2.05).contains(&pos),
                "speed {speed}: media position {pos}s did not track 2.0s"
            );
        }
    }

    #[test]
    fn handles_empty_short_and_dynamic_speed_changes() {
        let rate = NonZero::new(16_000).unwrap();
        let empty_control = Arc::new(StretchControl::new(1.5, rate));
        let empty = TimeStretch::new(
            SineSource::mono(220.0, 0.0, rate),
            Arc::clone(&empty_control),
        );
        assert_eq!(empty.count(), 0);

        let control = Arc::new(StretchControl::new(1.0, rate));
        let mut stretch = TimeStretch::new(
            SineSource::mono(220.0, 1.5, rate),
            Arc::clone(&control),
        );
        let mut samples = Vec::new();
        let mut last_pos = Duration::ZERO;
        for step in [1.0f32, 1.75, 0.75, 2.5] {
            control.set_speed(step);
            for sample in stretch.by_ref().take(3_000) {
                samples.push(sample);
                let pos = control.position();
                assert!(pos >= last_pos, "media position moved backwards: {pos:?} < {last_pos:?}");
                last_pos = pos;
            }
        }
        samples.extend(stretch);
        assert!(!samples.is_empty());
        assert!(samples.iter().all(|s| s.is_finite() && s.abs() <= 1.05));
    }

    #[test]
    fn half_speed_near_eof_does_not_fade_from_silence() {
        let sample_rate = NonZero::new(16_000).unwrap();
        // 3500 frames (~218.75ms) leaves a partial tail near EOF at 0.5x speed.
        let source = SineSource {
            samples: vec![0.8; 3_500],
            index: 0,
            channels: NonZero::new(1).unwrap(),
            sample_rate,
        };
        let control = Arc::new(StretchControl::new(0.5, sample_rate));
        let output: Vec<f32> = TimeStretch::new(source, control).collect();
        assert!(!output.is_empty());
        assert!(
            output.iter().all(|&s| (s - 0.8).abs() < 0.05),
            "unexpected dip near EOF; min={}",
            output.iter().copied().fold(f32::INFINITY, f32::min)
        );
    }
}
