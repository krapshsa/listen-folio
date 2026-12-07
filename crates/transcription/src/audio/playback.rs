use super::open;
use anyhow::{Context, Result, anyhow};
use rodio::{OutputStream, OutputStreamBuilder, Sink, Source};
use std::{path::Path, time::Duration};

pub struct Player {
    sink: Sink,
    stream: OutputStream,
    offset: Duration,
}

impl Player {
    pub fn new(path: &Path) -> Result<Self> {
        let mut stream =
            OutputStreamBuilder::open_default_stream().context("無法開啟音訊輸出裝置")?;
        stream.log_on_drop(false);
        let mut player = Self {
            sink: Sink::connect_new(stream.mixer()),
            stream,
            offset: Duration::ZERO,
        };
        player.load(path, Duration::ZERO, false)?;
        Ok(player)
    }

    fn load(&mut self, path: &Path, start: Duration, play: bool) -> Result<()> {
        let mut source = open(path)?;
        if !start.is_zero() {
            source
                .try_seek(start)
                .map_err(|error| anyhow!("無法跳轉到指定時間：{error}"))?;
        }
        let sink = Sink::connect_new(self.stream.mixer());
        sink.pause();
        sink.append(source);
        self.sink = sink;
        self.offset = start;
        if play {
            self.sink.play();
        }
        Ok(())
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

    pub fn position(&self) -> Duration {
        self.offset + self.sink.get_pos()
    }

    pub fn playing(&self) -> bool {
        !self.sink.empty() && !self.sink.is_paused()
    }

    pub fn ended(&self) -> bool {
        self.sink.empty()
    }
}
