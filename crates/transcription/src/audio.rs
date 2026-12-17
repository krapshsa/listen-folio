use anyhow::{Context, Result};
use rodio::{Decoder, Source};
use std::{fs::File, io::BufReader, path::Path, time::Duration};

#[cfg(feature = "playback")]
mod playback;
#[cfg(feature = "playback")]
pub use playback::{
    MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED, OutputSync, PLAYBACK_SPEED_STEP, Player, SwitchReason,
};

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
