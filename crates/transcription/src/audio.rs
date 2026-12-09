use anyhow::{Context, Result, ensure};
use rodio::{Decoder, Source};
use rubato::{FftFixedInOut, Resampler};
use std::{fs::File, io::BufReader, path::Path, time::Duration};

#[cfg(feature = "playback")]
mod playback;
#[cfg(feature = "playback")]
pub use playback::{MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED, PLAYBACK_SPEED_STEP, Player};

pub(crate) const WHISPER_RATE: usize = 16_000;

fn open(path: &Path) -> Result<Decoder<BufReader<File>>> {
    let file = File::open(path).with_context(|| format!("無法開啟 {}", path.display()))?;
    let length = file.metadata()?.len();
    Decoder::builder()
        .with_data(BufReader::new(file))
        .with_byte_len(length)
        .with_hint("mp3")
        .with_gapless(true)
        .build()
        .context("無法解碼 MP3")
}

pub fn duration(path: &Path) -> Result<Option<Duration>> {
    Ok(open(path)?.total_duration())
}

pub(crate) fn read_for_whisper(path: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<f32>> {
    let mut decoder = open(path)?;
    let channels = usize::from(decoder.channels());
    let rate = decoder.sample_rate() as usize;
    ensure!(channels > 0 && rate > 0, "MP3 的取樣格式無效");

    let mut frames = 0usize;
    let mono = std::iter::from_fn(|| {
        if frames.is_multiple_of(4096) && cancelled() {
            return None;
        }
        frames += 1;
        let first = decoder.next()?;
        let rest: f32 = decoder.by_ref().take(channels - 1).sum();
        Some((first + rest) / channels as f32)
    });

    let samples = if rate == WHISPER_RATE {
        mono.collect()
    } else {
        resample(mono, rate)?
    };
    ensure!(!cancelled(), "轉錄已停止");
    ensure!(!samples.is_empty(), "MP3 沒有可用音訊");
    Ok(samples)
}

fn resample(mut mono: impl Iterator<Item = f32>, rate: usize) -> Result<Vec<f32>> {
    let mut resampler = FftFixedInOut::<f32>::new(rate, WHISPER_RATE, 2048, 1)?;
    let delay = resampler.output_delay();
    let mut input = resampler.input_buffer_allocate(true);
    let mut output = resampler.output_buffer_allocate(true);
    let mut result = Vec::new();
    let mut input_count = 0;

    loop {
        let mut read = 0;
        for sample in &mut input[0] {
            *sample = match mono.next() {
                Some(value) => {
                    read += 1;
                    value
                }
                None => 0.0,
            };
        }
        input_count += read;
        let (_, written) = resampler.process_into_buffer(&input, &mut output, None)?;
        result.extend_from_slice(&output[0][..written]);

        if read < input[0].len() {
            let keep = delay + (input_count as u64 * WHISPER_RATE as u64 / rate as u64) as usize;
            if result.len() >= keep {
                result.truncate(keep);
                result.drain(..delay);
                return Ok(result);
            }
        }
    }
}
