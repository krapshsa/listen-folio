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

const WIDTH: u32 = 480;
const HEIGHT: u32 = 270;
const FRAME_RATE: u32 = 24;

pub(super) struct Decoder {
    child: Child,
    _job: std::os::windows::io::OwnedHandle,
    frames: Receiver<Result<Arc<RenderImage>>>,
    start: Duration,
    next_frame: u32,
}

impl Decoder {
    pub(super) fn start(path: &Path, start: Duration) -> Result<Self> {
        let mut child = Tool::Ffmpeg
            .command()?
            .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe"])
            .arg("-ss")
            .arg(format!("{:.6}", start.as_secs_f64()))
            .args(["-f", demuxer(path), "-i"])
            .arg(std::path::absolute(path)?)
            .args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf"])
            .arg(format!(
                "fps={FRAME_RATE}:start_time=0,scale=w='min({WIDTH},{HEIGHT}*dar)':h='min({HEIGHT},{WIDTH}/dar)',setsar=1,pad={WIDTH}:{HEIGHT}:(ow-iw)/2:(oh-ih)/2"
            ))
            .args(["-threads", "1", "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("無法啟動影片解碼器")?;
        let job = crate::child_process::bind_child_to_parent(&mut child)?;
        let stdout = child.stdout.take();
        let (sender, frames) = sync_channel(3);
        let decoder = Self {
            child,
            _job: job,
            frames,
            start,
            next_frame: 0,
        };
        let mut stdout = stdout.context("無法取得影片畫面")?;
        thread::Builder::new()
            .name("video-frames".into())
            .spawn(move || {
                loop {
                    let mut pixels = vec![0; (WIDTH * HEIGHT * 4) as usize];
                    match stdout.read_exact(&mut pixels) {
                        Ok(()) => {
                            let Some(buffer) = RgbaImage::from_raw(WIDTH, HEIGHT, pixels) else {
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
            .context("無法啟動影片畫面讀取程序")?;
        Ok(decoder)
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
                            bail!("無法解碼影片畫面");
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
