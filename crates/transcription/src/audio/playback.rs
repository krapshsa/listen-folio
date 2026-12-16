use super::open;
use anyhow::{Context, Result, anyhow};
use rodio::{OutputStream, OutputStreamBuilder, Sink, Source};
use std::{path::Path, sync::Arc, time::Duration};

mod stretch;
pub use stretch::{MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED, PLAYBACK_SPEED_STEP};
use stretch::{StretchControl, TimeStretch, clamp_speed};

pub struct Player {
    sink: Sink,
    stream: OutputStream,
    offset: Duration,
    speed: f32,
    stretch: Arc<StretchControl>,
}

impl Player {
    pub fn new(path: &Path) -> Result<Self> {
        let mut stream = OutputStreamBuilder::open_default_stream()
            .context("Failed to open audio output device")?;
        stream.log_on_drop(false);
        let speed = 1.0;
        let (sink, stretch) = build_stretched_sink(&stream, path, Duration::ZERO, speed, false)?;
        Ok(Self {
            sink,
            stream,
            offset: Duration::ZERO,
            speed,
            stretch,
        })
    }

    fn load(&mut self, path: &Path, start: Duration, play: bool) -> Result<()> {
        let (sink, stretch) = build_stretched_sink(&self.stream, path, start, self.speed, play)?;
        self.sink = sink;
        self.offset = start;
        self.stretch = stretch;
        Ok(())
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.speed = clamp_speed(speed);
        self.stretch.set_speed(self.speed);
    }

    pub fn seek_and_play(&mut self, path: &Path, start: Duration) -> Result<()> {
        self.load(path, start, true)
    }

    pub fn toggle(&mut self, path: &Path) -> Result<()> {
        if self.sink.empty() {
            self.load(path, Duration::ZERO, true)?;
        } else if self.sink.is_paused() {
            self.sink.play();
        } else {
            self.sink.pause();
        }
        Ok(())
    }

    pub fn pause(&self) {
        self.sink.pause();
    }

    pub fn position(&self) -> Duration {
        self.offset + self.stretch.position()
    }

    pub fn playing(&self) -> bool {
        !self.sink.empty() && !self.sink.is_paused()
    }

    pub fn ended(&self) -> bool {
        self.sink.empty()
    }
}

fn build_stretched_sink(
    stream: &OutputStream,
    path: &Path,
    start: Duration,
    speed: f32,
    play: bool,
) -> Result<(Sink, Arc<StretchControl>)> {
    let mut source = open(path)?;
    if !start.is_zero() {
        source
            .try_seek(start)
            .map_err(|error| anyhow!("Failed to seek to target position: {error}"))?;
    }
    let control = Arc::new(StretchControl::new(speed, source.sample_rate()));
    let stretched = TimeStretch::new(source, Arc::clone(&control));
    let sink = Sink::connect_new(stream.mixer());
    sink.pause();
    sink.append(stretched);
    if play {
        sink.play();
    }
    Ok((sink, control))
}
