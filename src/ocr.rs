use crate::{app_dirs, child_process, diagnostics::ChildLog, import::Tool};
use anyhow::{Context, Result, ensure};
use listenfolio_transcription::transcript::TranscriptionControl;
use std::{
    io::{self, ErrorKind, Read},
    marker::PhantomData,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
use windows::{
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
    core::HSTRING,
};

const FRAME_WIDTH: usize = 960;
const FRAME_HEIGHT: usize = 540;
const FRAME_BYTES: usize = FRAME_WIDTH * FRAME_HEIGHT * 4;
const MAX_SAMPLED_FRAMES: usize = 20;
const MIN_SAMPLE_INTERVAL_SECS: f64 = 4.0;
const MAX_SAMPLE_INTERVAL_SECS: f64 = 45.0;
const VIDEO_OCR_CONFIG: &str = "video-ocr";

pub fn load_enabled() -> bool {
    match app_dirs::config_dir().and_then(|dir| load_enabled_from(&dir)) {
        Ok(enabled) => enabled,
        Err(error) => {
            log::warn!(target: "OCR", "Failed to read video OCR preference: {error}");
            true
        }
    }
}

pub fn save_enabled(enabled: bool) -> io::Result<()> {
    save_enabled_to(&app_dirs::config_dir()?, enabled)
}

fn load_enabled_from(directory: &Path) -> io::Result<bool> {
    Ok(app_dirs::read_config_in(directory, VIDEO_OCR_CONFIG)?.is_none_or(|raw| {
        let trimmed = raw.trim();
        !(trimmed.eq_ignore_ascii_case("false")
            || trimmed == "0"
            || trimmed.eq_ignore_ascii_case("off"))
    }))
}

fn save_enabled_to(directory: &Path, enabled: bool) -> io::Result<()> {
    let value = if enabled { "true" } else { "false" };
    app_dirs::write_atomic(&directory.join(VIDEO_OCR_CONFIG), value.as_bytes())
}

/// Extracts on-screen text lines from evenly sampled keyframes of a video using
/// FFmpeg keyframe decoding and Windows' built-in `Windows.Media.Ocr` engine.
pub fn extract_video_text(
    video: &Path,
    duration: Duration,
    control: &TranscriptionControl,
) -> Result<Vec<String>> {
    let command = Tool::Ffmpeg.command()?;
    extract_video_text_with(command, video, duration, control)
}

fn extract_video_text_with(
    mut command: std::process::Command,
    video: &Path,
    duration: Duration,
    control: &TranscriptionControl,
) -> Result<Vec<String>> {
    ensure!(!control.cancelled(), "Transcription cancelled");
    let _winrt = WinRtGuard::init()?;
    let engine = create_ocr_engine()?;

    let interval = sample_interval_secs(duration);
    let filter = format!(
        "fps=1/{interval:.2},scale={FRAME_WIDTH}:{FRAME_HEIGHT}:force_original_aspect_ratio=decrease,pad={FRAME_WIDTH}:{FRAME_HEIGHT}:(ow-iw)/2:(oh-ih)/2"
    );

    let workspace = tempfile::tempdir().context("Failed to create OCR temporary directory")?;
    let mut logs = ChildLog::new("OCR", workspace.path())?;
    configure_ffmpeg_ocr_command(&mut command, video, &filter)?;
    command.stdout(Stdio::piped()).stderr(logs.writer()?);

    let mut child = ChildGuard(
        command
            .spawn()
            .context("Failed to start FFmpeg for video frame extraction")?,
    );
    let _job = child_process::bind_child_to_parent(&mut child.0)?;
    let mut stdout = child
        .0
        .stdout
        .take()
        .context("Failed to capture FFmpeg frame output")?;

    let mut frame = vec![0u8; FRAME_BYTES];
    let mut lines = Vec::new();
    let mut frames_processed = 0usize;
    let mut hit_eof = false;

    while frames_processed < MAX_SAMPLED_FRAMES && !control.cancelled() {
        logs.poll_with(|_| true);
        match read_exact_or_eof(&mut stdout, &mut frame)? {
            true => {
                frames_processed += 1;
                match recognize_bgra_frame(&engine, &frame) {
                    Ok(recognized) => lines.extend(recognized),
                    Err(error) => {
                        log::debug!(target: "OCR", "Skipped frame OCR: {error:#}");
                    }
                }
            }
            false => {
                hit_eof = true;
                break;
            }
        }
    }

    drop(stdout);
    logs.poll_with(|_| true);
    if hit_eof && !control.cancelled() {
        let status = child
            .0
            .wait()
            .context("Failed to wait for FFmpeg frame extraction")?;
        logs.poll_with(|_| true);
        ensure!(status.success(), "FFmpeg frame extraction exited with {status}");
    }
    drop(child);
    Ok(lines)
}

fn configure_ffmpeg_ocr_command(command: &mut Command, video: &Path, filter: &str) -> Result<()> {
    let absolute_video = std::path::absolute(video).context("Failed to resolve video path")?;
    command.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-skip_frame",
        "nokey",
    ]);
    if let Some(demuxer) = video_demuxer(video) {
        command.args(["-f", demuxer]);
    }
    command
        .arg("-i")
        .arg(absolute_video)
        .args(["-an", "-sn", "-dn", "-vf"])
        .arg(filter)
        .args([
            "-frames:v",
            &MAX_SAMPLED_FRAMES.to_string(),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "pipe:1",
        ]);
    Ok(())
}

fn video_demuxer(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("webm") || ext.eq_ignore_ascii_case("mkv") {
        Some("matroska,webm")
    } else if ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("mov") {
        Some("mov,mp4,m4a,3gp,3g2,mj2")
    } else {
        None
    }
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn sample_interval_secs(duration: Duration) -> f64 {
    let secs = duration.as_secs_f64();
    if !secs.is_finite() || secs <= 0.0 {
        return 6.0;
    }
    (secs / 16.0).clamp(MIN_SAMPLE_INTERVAL_SECS, MAX_SAMPLE_INTERVAL_SECS)
}

fn create_ocr_engine() -> Result<OcrEngine> {
    if let Ok(english) = Language::CreateLanguage(&HSTRING::from("en-US"))
        && let Ok(engine) = OcrEngine::TryCreateFromLanguage(&english)
    {
        return Ok(engine);
    }
    OcrEngine::TryCreateFromUserProfileLanguages()
        .context("No compatible Windows OCR language pack installed")
}

fn recognize_bgra_frame(engine: &OcrEngine, bgra: &[u8]) -> Result<Vec<String>> {
    let writer = DataWriter::new().context("Failed to create OCR buffer")?;
    writer.WriteBytes(bgra).context("Failed to write frame data")?;
    let buffer = writer.DetachBuffer().context("Failed to detach frame buffer")?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        FRAME_WIDTH as i32,
        FRAME_HEIGHT as i32,
    )
    .context("Failed to create OCR bitmap")?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .context("Failed to start Windows OCR")?
        .join()
        .context("Windows OCR recognition failed")?;
    let ocr_lines = result.Lines().context("Failed to read OCR text lines")?;
    let mut out = Vec::with_capacity(ocr_lines.Size().unwrap_or(0) as usize);
    for line in ocr_lines {
        let text = line.Text()?.to_string();
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_owned());
        }
    }
    Ok(out)
}

fn read_exact_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> Result<bool> {
    let mut offset = 0;
    while offset < buf.len() {
        match reader.read(&mut buf[offset..]) {
            Ok(0) => return Ok(false),
            Ok(count) => offset += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error).context("Failed to read video frame"),
        }
    }
    Ok(true)
}

struct WinRtGuard {
    uninit: bool,
    _not_send_sync: PhantomData<*const ()>,
}

impl WinRtGuard {
    fn init() -> Result<Self> {
        // SAFETY: Initializes WinRT MTA for the current worker thread and pairs it with
        // `RoUninitialize` on drop only when this call succeeded.
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Self {
                uninit: true,
                _not_send_sync: PhantomData,
            }),
            Err(error) if error.code() == RPC_E_CHANGED_MODE => Ok(Self {
                uninit: false,
                _not_send_sync: PhantomData,
            }),
            Err(error) => Err(error).context("Failed to initialize Windows Runtime"),
        }
    }
}

impl Drop for WinRtGuard {
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: Matches a successful `RoInitialize` call on the same thread.
            unsafe { RoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn video_ocr_preference_defaults_to_enabled_and_round_trips() -> io::Result<()> {
        let sandbox = tempfile::tempdir()?;
        let config = sandbox.path().join("config");
        assert!(load_enabled_from(&config)?);

        save_enabled_to(&config, false)?;
        assert!(!load_enabled_from(&config)?);

        save_enabled_to(&config, true)?;
        assert!(load_enabled_from(&config)?);

        for disabled in ["0", "off", "OFF", "False"] {
            fs::write(config.join(VIDEO_OCR_CONFIG), disabled)?;
            assert!(!load_enabled_from(&config)?);
        }

        fs::write(config.join(VIDEO_OCR_CONFIG), "unexpected")?;
        assert!(load_enabled_from(&config)?);
        Ok(())
    }

    #[test]
    fn configures_ffmpeg_ocr_with_file_protocol_whitelist_demuxer_and_absolute_input() {
        let mut command = Command::new("ffmpeg");
        configure_ffmpeg_ocr_command(&mut command, Path::new("-tricky.mp4"), "fps=1/6").unwrap();
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let whitelist_idx = args
            .iter()
            .position(|arg| arg == "-protocol_whitelist")
            .expect("protocol whitelist flag");
        assert_eq!(args[whitelist_idx + 1], "file,pipe");
        let format_idx = args.iter().position(|arg| arg == "-f").expect("demuxer flag");
        assert_eq!(args[format_idx + 1], "mov,mp4,m4a,3gp,3g2,mj2");
        let input_idx = args.iter().position(|arg| arg == "-i").expect("input flag");
        assert!(Path::new(&args[input_idx + 1]).is_absolute());
        assert!(!args[input_idx + 1].starts_with('-'));
    }

    #[test]
    fn computes_bounded_sampling_intervals() {
        assert!((sample_interval_secs(Duration::from_secs(30)) - 4.0).abs() < 0.01);
        assert!((sample_interval_secs(Duration::from_secs(116)) - 7.25).abs() < 0.01);
        assert!((sample_interval_secs(Duration::from_secs(3600)) - 45.0).abs() < 0.01);
    }

    #[test]
    fn initializes_windows_ocr_engine_and_handles_blank_frame() {
        let _guard = WinRtGuard::init().unwrap();
        let engine = create_ocr_engine().unwrap();
        let blank = vec![0u8; FRAME_BYTES];
        let lines = recognize_bgra_frame(&engine, &blank).unwrap();
        assert!(lines.is_empty());
    }

    #[test]
    #[ignore = "requires LISTENFOLIO_OCR_TEST_VIDEO and LISTENFOLIO_OCR_TEST_FFMPEG"]
    fn extracts_text_from_real_video() {
        let video = std::env::var_os("LISTENFOLIO_OCR_TEST_VIDEO")
            .expect("set LISTENFOLIO_OCR_TEST_VIDEO");
        let ffmpeg = std::env::var_os("LISTENFOLIO_OCR_TEST_FFMPEG")
            .expect("set LISTENFOLIO_OCR_TEST_FFMPEG");
        let start = std::time::Instant::now();
        let lines = extract_video_text_with(
            std::process::Command::new(ffmpeg),
            Path::new(&video),
            Duration::from_secs(116),
            &TranscriptionControl::default(),
        )
        .unwrap();
        let mut hints = listenfolio_transcription::transcript::TranscriptionHints::default();
        let added = hints.merge_ocr_lines(&lines);
        eprintln!(
            "OCR elapsed={:.2}s raw_lines={} terms={:?}",
            start.elapsed().as_secs_f64(),
            lines.len(),
            added
        );
        for line in lines.iter().take(25) {
            eprintln!("  LINE: {line}");
        }
    }
}
