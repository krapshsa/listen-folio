use anyhow::{Context, Result, ensure};
use rodio::{Decoder, Source};
use rubato::{FftFixedInOut, Resampler};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
    time::Duration,
};

#[cfg(feature = "playback")]
mod playback;
#[cfg(feature = "playback")]
pub use playback::{MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED, PLAYBACK_SPEED_STEP, Player};

pub(crate) const WHISPER_RATE: usize = 16_000;

fn open(path: &Path) -> Result<Decoder<BufReader<File>>> {
    let file = File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
    let length = file.metadata()?.len();
    Decoder::builder()
        .with_data(BufReader::new(file))
        .with_byte_len(length)
        .with_hint("mp3")
        .with_gapless(true)
        .build()
        .context("Failed to decode MP3")
}

pub fn duration(path: &Path) -> Result<Option<Duration>> {
    Ok(open(path)?.total_duration())
}

pub(crate) fn read_for_whisper(path: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<f32>> {
    let mut decoder = open(path)?;
    let channels = usize::from(decoder.channels());
    let rate = decoder.sample_rate() as usize;
    ensure!(channels > 0 && rate > 0, "Invalid MP3 sample format");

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
    ensure!(!cancelled(), "Transcription stopped");
    ensure!(!samples.is_empty(), "MP3 contains no usable audio");
    Ok(samples)
}

pub fn write_pcm16_wav(
    input: &Path,
    output: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<Duration> {
    let samples = read_for_whisper(input, &cancelled)?;
    ensure!(!cancelled(), "Transcription stopped");
    let duration = Duration::from_secs_f64(samples.len() as f64 / WHISPER_RATE as f64);
    let file = File::create(output)
        .with_context(|| format!("Failed to create temporary audio file {}", output.display()))?;
    let mut writer = BufWriter::new(file);
    write_pcm16_wav_samples(&mut writer, &samples)?;
    writer.flush().context("Failed to write temporary audio file")?;
    Ok(duration)
}

fn write_pcm16_wav_samples(writer: &mut impl Write, samples: &[f32]) -> Result<()> {
    let data_bytes = u32::try_from(samples.len().saturating_mul(2))
        .context("Audio length exceeds WAV format limit")?;
    let riff_size = data_bytes
        .checked_add(36)
        .context("Audio length exceeds WAV format limit")?;
    let sample_rate = WHISPER_RATE as u32;
    let byte_rate = sample_rate * 2;

    writer.write_all(b"RIFF")?;
    writer.write_all(&riff_size.to_le_bytes())?;
    writer.write_all(b"WAVE")?;
    writer.write_all(b"fmt ")?;
    writer.write_all(&16u32.to_le_bytes())?;
    writer.write_all(&1u16.to_le_bytes())?; // PCM
    writer.write_all(&1u16.to_le_bytes())?; // mono
    writer.write_all(&sample_rate.to_le_bytes())?;
    writer.write_all(&byte_rate.to_le_bytes())?;
    writer.write_all(&2u16.to_le_bytes())?; // block align
    writer.write_all(&16u16.to_le_bytes())?; // bits per sample
    writer.write_all(b"data")?;
    writer.write_all(&data_bytes.to_le_bytes())?;

    for &sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        let quantized = (clamped * f32::from(i16::MAX)).round() as i16;
        writer.write_all(&quantized.to_le_bytes())?;
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_valid_mono_16khz_pcm16_wav_header_and_samples() {
        let mut bytes = Vec::new();
        write_pcm16_wav_samples(&mut bytes, &[-1.5, 0.0, 0.5, 1.5]).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 44);
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 16_000);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8);
        let pcm: Vec<i16> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| i16::from_le_bytes(pair))
            .collect();
        assert_eq!(pcm, vec![-32767, 0, 16384, 32767]);
    }
}
