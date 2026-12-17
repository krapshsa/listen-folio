use crate::diagnostics::ChildLog;
use anyhow::{Context, Result, bail, ensure};
use listenfolio_transcription::transcript::{
    MediaMetadata, TranscriptionControl, TranscriptionHints,
};
use std::{
    path::{Path, PathBuf},
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};

mod remote;
pub mod subtitles;
mod tools;
pub use remote::{
    PreviewItem, PreviewThumbnail, RemoteOptions, RemotePreview, Source, SourceLink,
    SourcePlatform, ThumbnailFormat, probe as probe_remote_preview,
};
pub use tools::{Tool, ToolProgress, ToolStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteStream {
    Media,
    Video,
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preparation {
    Downloading {
        downloaded: u64,
        total: Option<u64>,
    },
    ResolvingVideo,
    DownloadingMedia {
        stream: RemoteStream,
        downloaded: u64,
        total: Option<u64>,
    },
    MergingVideo,
    Extracting {
        processed: Duration,
        total: Option<Duration>,
    },
}

impl Preparation {
    pub fn log_message(self) -> &'static str {
        match self {
            Self::Downloading { .. } => "Downloading audio from URL.",
            Self::ResolvingVideo => "Resolving video metadata.",
            Self::DownloadingMedia {
                stream: RemoteStream::Video,
                ..
            } => "Downloading video stream.",
            Self::DownloadingMedia {
                stream: RemoteStream::Audio,
                ..
            } => "Downloading audio track.",
            Self::DownloadingMedia {
                stream: RemoteStream::Media,
                ..
            } => "Downloading video.",
            Self::MergingVideo => "Merging video and audio.",
            Self::Extracting { .. } => "Extracting audio track from media file.",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Format {
    Mp3,
    Mp4,
    M4a,
}

impl Format {
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        if extension.eq_ignore_ascii_case("mp3") {
            Some(Self::Mp3)
        } else if extension.eq_ignore_ascii_case("mp4") {
            Some(Self::Mp4)
        } else if extension.eq_ignore_ascii_case("m4a") {
            Some(Self::M4a)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp3 => "MP3",
            Self::Mp4 => "MP4",
            Self::M4a => "M4A",
        }
    }
}

pub struct Audio {
    pub path: PathBuf,
    pub video: Option<PathBuf>,
    pub subtitles: Option<Vec<subtitles::SubtitleCue>>,
    pub hints: TranscriptionHints,
    _directory: Option<tempfile::TempDir>,
}

impl Audio {
    pub fn from_path(path: PathBuf) -> Self {
        Self {
            path,
            video: None,
            subtitles: None,
            hints: TranscriptionHints::default(),
            _directory: None,
        }
    }

    pub fn from_archive(
        path: PathBuf,
        video: Option<PathBuf>,
        hints: TranscriptionHints,
    ) -> Self {
        Self {
            video,
            hints,
            ..Self::from_path(path)
        }
    }

    #[cfg(test)]
    pub fn from_temp_dir(path: PathBuf, directory: tempfile::TempDir) -> Self {
        Self {
            _directory: Some(directory),
            ..Self::from_path(path)
        }
    }
}

pub fn prepare(
    source: &Source,
    control: &TranscriptionControl,
    on_stage: impl Fn(Preparation),
) -> Result<Audio> {
    let source_hints = source.hints();
    let mut audio = match source {
        Source::Local { path, .. } => {
            ensure!(!control.cancelled(), "Transcription stopped");
            return match Format::from_path(path).context("Only MP3, MP4, and M4A are supported")? {
                Format::Mp3 => Ok(Audio {
                    hints: source_hints,
                    ..Audio::from_path(path.into())
                }),
                format @ (Format::Mp4 | Format::M4a) => {
                    on_stage(Preparation::Extracting {
                        processed: Duration::ZERO,
                        total: None,
                    });
                    let directory =
                        tempfile::tempdir().context("Failed to create temporary audio directory")?;
                    let video = matches!(format, Format::Mp4).then(|| path.clone());
                    let mut audio = extract_audio(
                        AudioInput {
                            path,
                            video,
                            subtitles: None,
                        },
                        directory,
                        control,
                        &on_stage,
                    )?;
                    if source.has_explicit_hints() {
                        audio.hints = source_hints;
                    } else if !source_hints.is_empty() {
                        audio.hints = merge_hints(source_hints, audio.hints);
                    }
                    Ok(audio)
                }
            };
        }
        Source::Mp3 { url, .. } => {
            on_stage(Preparation::Downloading {
                downloaded: 0,
                total: None,
            });
            remote::download_mp3(url, control, &on_stage)?
        }
        Source::YouTube { id, options } => prepare_remote_video(control, &on_stage, |dir| {
            remote::download_youtube(id, options, dir, control, &on_stage)
        })?,
        Source::X {
            id,
            video_index,
            options,
        } => prepare_remote_video(control, &on_stage, |dir| {
            remote::download_x(id, *video_index, options, dir, control, &on_stage)
        })?,
        Source::Web(web) => {
            prepare_remote_video(control, &on_stage, |dir| web.download(dir, control, &on_stage))?
        }
    };
    if source.has_explicit_hints() || audio.hints.is_empty() {
        audio.hints = source_hints;
    } else if !source_hints.is_empty() {
        audio.hints = merge_hints(source_hints, audio.hints);
    }
    Ok(audio)
}

struct AudioInput<'a> {
    path: &'a Path,
    video: Option<PathBuf>,
    subtitles: Option<Vec<subtitles::SubtitleCue>>,
}

fn prepare_remote_video(
    control: &TranscriptionControl,
    on_stage: &impl Fn(Preparation),
    download: impl FnOnce(&Path) -> Result<remote::DownloadedMedia>,
) -> Result<Audio> {
    on_stage(Preparation::ResolvingVideo);
    let directory = tempfile::tempdir().context("Failed to create temporary media directory")?;
    let media = download(directory.path())?;
    on_stage(Preparation::Extracting {
        processed: Duration::ZERO,
        total: None,
    });
    let video = media.has_video.then(|| media.path.clone());
    extract_audio(
        AudioInput {
            path: &media.path,
            video,
            subtitles: media.subtitles,
        },
        directory,
        control,
        on_stage,
    )
}

fn extract_audio(
    input: AudioInput<'_>,
    directory: tempfile::TempDir,
    control: &TranscriptionControl,
    on_stage: &impl Fn(Preparation),
) -> Result<Audio> {
    let AudioInput {
        path,
        video,
        subtitles,
    } = input;
    let output = directory.path().join("audio.mp3");
    let mut output_log = ChildLog::new("FFmpeg", directory.path())?;
    let mut command = ffmpeg_input(path)?;
    command.args([
        "-progress",
        "pipe:1",
        "-map",
        "0:a:0",
        "-vn",
        "-c:a",
        "libmp3lame",
        "-q:a",
        "2",
    ]);
    if video.is_some() {
        command.args(["-af", "aresample=async=1:first_pts=0"]);
    }
    command.arg(&output);
    let mut total_duration = None;
    let mut last_report: Option<Instant> = None;
    let mut meta_title: Option<String> = None;
    let mut meta_artist: Option<String> = None;
    let status = run_ffmpeg(&mut command, control, &mut output_log, |line| {
        if meta_title.is_none()
            && let Some(value) = parse_ffmpeg_metadata(line, "title")
        {
            meta_title = Some(value);
        } else if meta_artist.is_none()
            && let Some(value) = parse_ffmpeg_metadata(line, "artist")
        {
            meta_artist = Some(value);
        }
        if total_duration.is_none()
            && let Some(duration) = parse_ffmpeg_duration(line)
        {
            total_duration = Some(duration);
            on_stage(Preparation::Extracting {
                processed: Duration::ZERO,
                total: total_duration,
            });
            return true;
        }
        if let Some(processed) = parse_ffmpeg_out_time(line) {
            if last_report.is_none_or(|prev| prev.elapsed() >= Duration::from_millis(150)) {
                last_report = Some(Instant::now());
                on_stage(Preparation::Extracting {
                    processed,
                    total: total_duration,
                });
            }
            return false;
        }
        !is_ffmpeg_progress_line(line)
    })?;
    if !status.success() {
        let details = output_log.tail()?;
        if video.is_some() && details.contains("matches no streams") {
            write_silent_track(path, directory.path(), control)?;
        } else {
            bail!("Failed to extract audio track: {details}");
        }
    }
    let hints = TranscriptionHints::from_metadata(&MediaMetadata {
        title: meta_title.as_deref(),
        channel: meta_artist.as_deref(),
        ..Default::default()
    });
    Ok(Audio {
        path: output,
        video,
        subtitles,
        hints,
        _directory: Some(directory),
    })
}

fn ffmpeg_input(path: &Path) -> Result<std::process::Command> {
    let mut command = Tool::Ffmpeg.command()?;
    command
        .args([
            "-nostdin",
            "-y",
            "-v",
            "info",
            "-nostats",
            "-protocol_whitelist",
            "file,pipe",
            "-f",
            demuxer(path),
            "-i",
        ])
        .arg(std::path::absolute(path)?);
    Ok(command)
}

fn downloaded_media_has_video(
    path: &Path,
    directory: &Path,
    control: &TranscriptionControl,
) -> Result<bool> {
    let mut output_log = ChildLog::new("FFmpeg", directory)?;
    let mut command = ffmpeg_input(path)?;
    // The uppercase selector excludes attached cover art in audio downloads.
    command.args([
        "-map",
        "0:V:0",
        "-c",
        "copy",
        "-frames:v",
        "1",
        "-f",
        "null",
        "-",
    ]);
    if run_ffmpeg(&mut command, control, &mut output_log, |_| true)?.success() {
        return Ok(true);
    }
    let details = output_log.tail()?;
    if details.contains("matches no streams") {
        return Ok(false);
    }
    bail!("Failed to inspect media video track: {details}")
}

fn write_silent_track(path: &Path, directory: &Path, control: &TranscriptionControl) -> Result<()> {
    let mut output_log = ChildLog::new("FFmpeg", directory)?;
    let mut command = ffmpeg_input(path)?;
    // The copied video packets limit the silence to the video's length.
    command.current_dir(directory).args([
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=16000:cl=mono",
        "-map",
        "0:V:0",
        "-map",
        "1:a:0",
        "-c:v",
        "copy",
        "-c:a",
        "libmp3lame",
        "-shortest",
        "-f",
        "tee",
        "[select=a:f=mp3]audio.mp3|[select=v:f=null]-",
    ]);
    if !run_ffmpeg(&mut command, control, &mut output_log, |_| true)?.success() {
        bail!("Failed to prepare video without audio track: {}", output_log.tail()?);
    }
    Ok(())
}

fn run_ffmpeg(
    command: &mut std::process::Command,
    control: &TranscriptionControl,
    output_log: &mut ChildLog,
    on_line: impl FnMut(&str) -> bool,
) -> Result<ExitStatus> {
    let mut child = command
        .stdout(output_log.writer()?)
        .stderr(output_log.writer()?)
        .spawn()
        .context("Failed to start FFmpeg")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    wait_for_audio_tool(&mut child, control, output_log, on_line)
}

pub(crate) fn demuxer(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("webm") || ext.eq_ignore_ascii_case("mkv") => {
            "matroska"
        }
        _ => "mov",
    }
}

fn wait_for_audio_tool(
    child: &mut Child,
    control: &TranscriptionControl,
    output: &mut ChildLog,
    on_line: impl FnMut(&str) -> bool,
) -> Result<ExitStatus> {
    crate::child_process::wait_with_log(child, output, || control.cancelled(), on_line)?
        .context("Transcription stopped")
}

fn parse_ffmpeg_metadata(line: &str, key: &str) -> Option<String> {
    let trimmed = line.trim();
    let (field, value) = trimmed.split_once(':')?;
    if !field.trim().eq_ignore_ascii_case(key) {
        return None;
    }
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn extend_unique_ci(target: &mut Vec<String>, items: Vec<String>) {
    for item in items {
        if !target
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&item))
        {
            target.push(item);
        }
    }
}

fn merge_hints(mut primary: TranscriptionHints, secondary: TranscriptionHints) -> TranscriptionHints {
    extend_unique_ci(&mut primary.terms, secondary.terms);
    extend_unique_ci(&mut primary.phrases, secondary.phrases);
    primary
}

fn parse_ffmpeg_duration(line: &str) -> Option<Duration> {
    let rest = line.trim().strip_prefix("Duration:")?.trim_start();
    let token = rest.split(',').next()?.trim();
    let mut parts = token.split(':');
    let hours: u64 = parts.next()?.parse().ok()?;
    let minutes: u64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    if !seconds.is_finite() || seconds < 0. {
        return None;
    }
    let whole_secs = hours.checked_mul(3600)?.checked_add(minutes.checked_mul(60)?)?;
    let total_secs = whole_secs as f64 + seconds;
    (total_secs > 0.)
        .then(|| Duration::try_from_secs_f64(total_secs).ok())
        .flatten()
}

fn parse_ffmpeg_out_time(line: &str) -> Option<Duration> {
    let value = line.trim().strip_prefix("out_time_us=")?;
    let micros: i64 = value.trim().parse().ok()?;
    (micros >= 0).then(|| Duration::from_micros(micros as u64))
}

fn is_ffmpeg_progress_line(line: &str) -> bool {
    let trimmed = line.trim();
    [
        "frame=",
        "fps=",
        "stream_",
        "bitrate=",
        "total_size=",
        "out_time",
        "dup_frames=",
        "drop_frames=",
        "speed=",
        "progress=",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix))
}

const MAX_REFERENCE_TEXT_BYTES: u64 = 512 * 1024;

pub fn pick_media(owner: usize, locale: crate::i18n::Locale) -> Result<Option<PathBuf>> {
    use crate::i18n::Text;
    let label = format!(
        "{} (*.mp3;*.mp4;*.m4a)",
        locale.text(Text::SupportedMediaFilter)
    );
    pick_open_file(
        owner,
        locale.text(Text::ChooseMedia),
        &label,
        "*.mp3;*.mp4;*.m4a",
    )
}

pub fn pick_text_file(owner: usize, locale: crate::i18n::Locale) -> Result<Option<PathBuf>> {
    use crate::i18n::Text;
    let label = format!("{} (*.txt;*.md)", locale.text(Text::ContextFileFilter));
    pick_open_file(
        owner,
        locale.text(Text::ChooseContextFile),
        &label,
        "*.txt;*.md",
    )
}

enum BoundedReadError {
    Io(std::io::Error),
    TooLarge,
}

fn read_file_bounded(
    path: &Path,
    max_bytes: u64,
) -> std::result::Result<Vec<u8>, BoundedReadError> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(BoundedReadError::Io)?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(BoundedReadError::Io)?;
    if bytes.len() as u64 > max_bytes {
        return Err(BoundedReadError::TooLarge);
    }
    Ok(bytes)
}

pub fn load_reference_text(path: &Path) -> std::result::Result<String, crate::i18n::Text> {
    use crate::i18n::Text;
    let bytes = read_file_bounded(path, MAX_REFERENCE_TEXT_BYTES).map_err(|error| match error {
        BoundedReadError::Io(_) => Text::ContextFileReadFailed,
        BoundedReadError::TooLarge => Text::ContextFileTooLarge,
    })?;
    let text = String::from_utf8(bytes).map_err(|_| Text::ContextFileReadFailed)?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

fn pick_open_file(
    owner: usize,
    title: &str,
    filter_label: &str,
    filter_pattern: &str,
) -> Result<Option<PathBuf>> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
        OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    ensure!(
        !title.contains('\0') && !filter_label.contains('\0') && !filter_pattern.contains('\0'),
        "File picker string contains interior NUL"
    );
    let mut filter: Vec<u16> =
        Vec::with_capacity(filter_label.len() + filter_pattern.len() + 3);
    filter.extend(filter_label.encode_utf16());
    filter.push(0);
    filter.extend(filter_pattern.encode_utf16());
    filter.extend([0, 0]);
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let mut file = vec![0u16; 32_768];
    let mut options = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrTitle: title.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY,
        ..Default::default()
    };
    // SAFETY: `options.lStructSize` matches `OPENFILENAMEW`, `filter` is double-NUL-terminated,
    // `title` is NUL-terminated, and `file` outlives the synchronous `GetOpenFileNameW` call.
    if unsafe { GetOpenFileNameW(&mut options) } == 0 {
        // SAFETY: `CommDlgExtendedError` reads thread-local dialog status with no pointer inputs.
        let error = unsafe { CommDlgExtendedError() };
        ensure!(error == 0, "Windows file picker error 0x{error:X}");
        return Ok(None);
    }
    let end = file
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(file.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&file[..end]))))
}

#[cfg(test)]
mod tests {
    use super::{Duration, is_ffmpeg_progress_line, parse_ffmpeg_duration, parse_ffmpeg_out_time};

    #[test]
    fn parses_ffmpeg_duration_and_progress_timestamps() {
        assert_eq!(
            parse_ffmpeg_duration("  Duration: 00:11:19.50, start: 0.000000, bitrate: 128 kb/s"),
            Some(Duration::from_millis(679_500))
        );
        assert_eq!(parse_ffmpeg_duration("  Duration: N/A, start: 0.0"), None);
        assert_eq!(
            parse_ffmpeg_out_time("out_time_us=125000000"),
            Some(Duration::from_secs(125))
        );
        assert_eq!(parse_ffmpeg_out_time("out_time_us=N/A"), None);
        assert!(is_ffmpeg_progress_line("progress=continue"));
        assert!(!is_ffmpeg_progress_line("Stream #0:0: Audio: opus"));
    }
}
