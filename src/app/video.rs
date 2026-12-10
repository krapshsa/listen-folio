use crate::import::{Tool, demuxer};
use anyhow::{Context, Result, bail};
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use std::{
    io::{ErrorKind, Read},
    path::Path,
    process::{Child, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, sync_channel},
    },
    thread,
    time::Duration,
};

const FRAME_RATE: u32 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Quality {
    Compact,
    Large,
    Fullscreen,
}

impl Quality {
    const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Compact => (640, 360),
            Self::Large => (960, 540),
            Self::Fullscreen => (1280, 720),
        }
    }

    const fn threads(self) -> &'static str {
        match self {
            Self::Compact => "1",
            Self::Large | Self::Fullscreen => "2",
        }
    }
}

pub(super) struct Decoder {
    child: Child,
    _job: std::os::windows::io::OwnedHandle,
    frames: Receiver<Result<Arc<RenderImage>>>,
    start: Duration,
    next_frame: u32,
    quality: Quality,
}

impl Decoder {
    pub(super) fn start(path: &Path, start: Duration, quality: Quality) -> Result<Self> {
        let (width, height) = quality.dimensions();
        let mut child = Tool::Ffmpeg
            .command()?
            .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe"])
            .arg("-ss")
            .arg(format!("{:.6}", start.as_secs_f64()))
            .args(["-f", demuxer(path), "-i"])
            .arg(std::path::absolute(path)?)
            .args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf"])
            .arg(format!(
                "fps={FRAME_RATE}:start_time=0,scale=w='min({width},{height}*dar)':h='min({height},{width}/dar)',setsar=1,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2"
            ))
            .args([
                "-threads",
                quality.threads(),
                "-pix_fmt",
                "bgra",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to start video decoder")?;
        let job = match crate::child_process::bind_child_to_parent(&mut child) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let stdout = child.stdout.take();
        let (sender, frames) = sync_channel(6);
        let decoder = Self {
            child,
            _job: job,
            frames,
            start,
            next_frame: 0,
            quality,
        };
        let mut stdout = stdout.context("Failed to capture video frame stream")?;
        let frame_bytes = (width * height * 4) as usize;
        thread::Builder::new()
            .name("video-frames".into())
            .spawn(move || {
                loop {
                    let mut pixels = vec![0; frame_bytes];
                    match stdout.read_exact(&mut pixels) {
                        Ok(()) => {
                            let Some(buffer) = RgbaImage::from_raw(width, height, pixels) else {
                                break;
                            };
                            // GPUI's RenderImage expects the bytes in BGRA order.
                            let frame = Arc::new(RenderImage::new([Frame::new(buffer)]));
                            if sender.send(Ok(frame)).is_err() {
                                break;
                            }
                        }
                        Err(error) => {
                            if error.kind() != ErrorKind::UnexpectedEof {
                                let _ = sender.send(Err(error.into()));
                            }
                            break;
                        }
                    }
                }
            })
            .context("Failed to spawn video frame reader thread")?;
        Ok(decoder)
    }

    pub(super) const fn quality(&self) -> Quality {
        self.quality
    }

    pub(super) const fn waiting_for_first_frame(&self) -> bool {
        self.next_frame == 0
    }

    pub(super) fn poll(&mut self, position: Duration) -> Result<PlaybackFrame> {
        let due = position.saturating_sub(self.start).as_secs_f64() * f64::from(FRAME_RATE);
        let mut frame = None;
        for _ in 0..8 {
            if f64::from(self.next_frame) > due {
                break;
            }
            match self.frames.try_recv() {
                Ok(next) => {
                    frame = Some(next?);
                    self.next_frame += 1;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if let Some(status) = self.child.try_wait()? {
                        if !status.success() || self.next_frame == 0 {
                            bail!("Failed to decode video frames");
                        }
                        return Ok(PlaybackFrame::Finished(frame));
                    }
                    break;
                }
            }
        }
        Ok(PlaybackFrame::Pending(frame))
    }
}

pub(super) enum PlaybackFrame {
    Pending(Option<Arc<RenderImage>>),
    Finished(Option<Arc<RenderImage>>),
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
