use super::{
    Audio, Format, Preparation, RemoteStream, Tool,
    subtitles::{SubtitleCue, parse_subtitles},
    wait_for_audio_tool,
};
use crate::{
    diagnostics::ChildLog,
    i18n::{Locale, Text},
};
use anyhow::{Context, Result, bail, ensure};
use listenfolio_transcription::transcript::{
    MediaMetadata, TranscriptionControl, TranscriptionHints,
};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use url::Url;

mod preview;
pub use preview::{
    PreviewItem, PreviewThumbnail, RemotePreview, ThumbnailFormat, probe,
};

const YT_DLP_PROGRESS_PREFIX: &str = "LISTENFOLIO_PROGRESS\t";
const DOWNLOAD_ID_FILE: &str = "download-id.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcePlatform {
    YouTube,
    X,
    Web,
}

impl SourcePlatform {
    fn configure_yt_dlp(self, command: &mut Command) -> Result<()> {
        let runtime = match self {
            Self::YouTube => Some(Tool::js_runtime_arg()?.context(Text::QuickJsMissing)?),
            Self::X => None,
            Self::Web => Tool::js_runtime_arg()?,
        };
        if let Some(runtime) = runtime {
            command.arg("--js-runtimes").arg(runtime);
        }
        Ok(())
    }

    fn configure_yt_dlp_download(self, playlist_item: Option<u32>, command: &mut Command) {
        if let Some(item) = playlist_item {
            command.args(["--playlist-items", &item.to_string()]);
        }
        if playlist_item.is_none() || self == Self::Web {
            command.arg("--no-playlist");
        }
        if self == Self::Web {
            command.args([
                "--match-filters",
                "!is_live & live_status !=? is_upcoming",
                "--remux-video",
                "mkv",
                "--no-simulate",
                "--progress",
                "--print-to-file",
                "after_move:%(id)j",
                DOWNLOAD_ID_FILE,
            ]);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLink {
    pub platform: SourcePlatform,
    pub url: String,
}

impl SourceLink {
    pub fn from_url(input: &str) -> Option<Self> {
        let url = parse_http_url(input).ok()?;
        if let Some(source) = parse_youtube_url(&url) {
            return source.source_link();
        }
        if let Some(source) = parse_x_url(&url) {
            return source.source_link();
        }
        Some(Self {
            platform: SourcePlatform::Web,
            url: url.into(),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteOptions {
    pub title: Option<String>,
    pub subtitle_lang: Option<String>,
    pub hints: Option<Box<TranscriptionHints>>,
}

#[derive(Clone)]
pub enum Source {
    Local {
        path: PathBuf,
        title: Option<String>,
    },
    Mp3 {
        url: Url,
        name: String,
        title: Option<String>,
    },
    YouTube { id: String, options: RemoteOptions },
    X {
        id: String,
        video_index: Option<u32>,
        options: RemoteOptions,
    },
    Web(WebSource),
}

#[derive(Clone)]
pub struct WebSource {
    url: Url,
    selection: Option<WebSelection>,
    options: RemoteOptions,
}

#[derive(Clone)]
struct WebSelection {
    index: u32,
    media_id: Option<String>,
}

impl Source {
    pub fn from_url(input: &str) -> std::result::Result<Self, Text> {
        let url = parse_http_url(input)?;
        if let Some(source) = parse_youtube_url(&url) {
            return Ok(source);
        }
        if let Some(source) = parse_x_url(&url) {
            return Ok(source);
        }
        let name = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .unwrap_or_default();
        if matches!(Format::from_path(Path::new(name)), Some(Format::Mp3)) {
            return Ok(Self::Mp3 {
                name: decode_url_filename(name),
                url,
                title: None,
            });
        }
        Ok(Self::Web(WebSource {
            url,
            selection: None,
            options: RemoteOptions::default(),
        }))
    }

    pub fn with_preview_options(&self, selected: &PreviewItem, options: RemoteOptions) -> Self {
        match self {
            Self::YouTube { id, .. } => Self::YouTube {
                id: id.clone(),
                options,
            },
            Self::X { id, .. } => Self::X {
                id: id.clone(),
                video_index: Some(selected.index),
                options,
            },
            Self::Web(web) => Self::Web(WebSource {
                url: web.url.clone(),
                selection: Some(WebSelection {
                    index: selected.index,
                    media_id: selected.media_id.clone(),
                }),
                options,
            }),
            other => other.clone(),
        }
    }

    pub fn hints(&self) -> TranscriptionHints {
        match self {
            Self::Local { path, title } => TranscriptionHints::from_metadata(&MediaMetadata {
                title: title.as_deref(),
                filename: path.file_name().and_then(|name| name.to_str()),
                ..Default::default()
            }),
            Self::Mp3 { name, title, .. } => TranscriptionHints::from_metadata(&MediaMetadata {
                title: title.as_deref(),
                filename: Some(name),
                ..Default::default()
            }),
            Self::YouTube { options, .. }
            | Self::X { options, .. }
            | Self::Web(WebSource { options, .. }) => {
                if let Some(hints) = options.hints.as_deref().filter(|hints| !hints.is_empty()) {
                    hints.clone()
                } else {
                    TranscriptionHints::from_metadata(&MediaMetadata {
                        title: options.title.as_deref(),
                        ..Default::default()
                    })
                }
            }
        }
    }

    pub fn name(&self, locale: Locale) -> String {
        match self {
            Self::Local { path, title } => title
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(locale.text(Text::MediaFile))
                        .to_owned()
                }),
            Self::Mp3 { name, title, .. } => title
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| name.clone()),
            Self::YouTube { id, options } => options
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("YouTube · {id}")),
            Self::X { id, options, .. } => options
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("X · {id}")),
            Self::Web(_) => self.stem(locale).to_owned(),
        }
    }

    pub fn stem(&self, locale: Locale) -> &str {
        match self {
            Self::Local { path, title } => title
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| {
                    path.file_stem()
                        .and_then(|name| name.to_str())
                        .unwrap_or(locale.text(Text::Transcript))
                }),
            Self::Mp3 { name, title, .. } => title
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| {
                    Path::new(name)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .map(str::trim)
                        .filter(|stem| !stem.is_empty())
                        .unwrap_or(locale.text(Text::Transcript))
                }),
            Self::YouTube { id, options } | Self::X { id, options, .. } => options
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(id),
            Self::Web(WebSource { url, options, .. }) => options
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .or_else(|| url.host_str())
                .unwrap_or(locale.text(Text::MediaFile)),
        }
    }

    pub fn label(&self, locale: Locale) -> &'static str {
        match self {
            Self::Local { path, .. } => {
                Format::from_path(path).map_or(locale.text(Text::Audio), Format::label)
            }
            Self::Mp3 { .. } => "MP3",
            Self::YouTube { .. } => "YouTube",
            Self::X { .. } => "X",
            Self::Web(web)
                if matches!(
                    web.url.host_str(),
                    Some("instagram.com" | "www.instagram.com" | "m.instagram.com")
                ) =>
            {
                "Instagram"
            }
            Self::Web(_) => locale.text(Text::WebMedia),
        }
    }

    pub fn source_link(&self) -> Option<SourceLink> {
        match self {
            Self::YouTube { id, .. } => Some(SourceLink {
                platform: SourcePlatform::YouTube,
                url: youtube_watch_url(id),
            }),
            Self::X { id, .. } => Some(SourceLink {
                platform: SourcePlatform::X,
                url: x_status_url(id),
            }),
            Self::Mp3 { url, .. } | Self::Web(WebSource { url, .. }) => Some(SourceLink {
                platform: SourcePlatform::Web,
                url: url.as_str().to_owned(),
            }),
            Self::Local { .. } => None,
        }
    }
}

fn decode_url_filename(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            decoded.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    match String::from_utf8(decoded) {
        Ok(text)
            if !text.is_empty()
                && !text
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '/' | '\\')) =>
        {
            text
        }
        _ => segment.to_owned(),
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn parse_http_url(input: &str) -> std::result::Result<Url, Text> {
    let url = Url::parse(input.trim()).map_err(|_| Text::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Text::UrlCredentials);
    }
    Ok(url)
}

pub(super) fn youtube_watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

pub(super) fn x_status_url(id: &str) -> String {
    format!("https://x.com/i/status/{id}")
}

fn parse_youtube_url(url: &Url) -> Option<Source> {
    let mut parts = url.path_segments().into_iter().flatten();
    let first = parts.next();
    let youtube_id = match (url.host_str(), first) {
        (Some("youtu.be"), id) => id.map(str::to_owned),
        (
            Some("youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com"),
            Some("watch"),
        ) => url
            .query_pairs()
            .find(|(key, _)| key == "v")
            .map(|(_, id)| id.into_owned()),
        (
            Some("youtube.com" | "www.youtube.com" | "m.youtube.com"),
            Some("shorts" | "live" | "embed"),
        ) => parts.next().map(str::to_owned),
        _ => None,
    }?;
    if youtube_id.len() != 11
        || !youtube_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    Some(Source::YouTube {
        id: youtube_id,
        options: RemoteOptions::default(),
    })
}

fn parse_x_url(url: &Url) -> Option<Source> {
    if !matches!(
        url.host_str(),
        Some(
            "x.com"
                | "www.x.com"
                | "mobile.x.com"
                | "twitter.com"
                | "www.twitter.com"
                | "mobile.twitter.com"
        )
    ) {
        return None;
    }
    let mut segments: Vec<&str> = url.path_segments().into_iter().flatten().collect();
    while segments.last() == Some(&"") {
        segments.pop();
    }
    let (id, rest) = match segments.as_slice() {
        ["i", "web", "status" | "statuses", id, rest @ ..]
        | ["i", "status" | "statuses", id, rest @ ..] => (*id, rest),
        [user, "status" | "statuses", id, rest @ ..]
            if !user.is_empty() && !user.eq_ignore_ascii_case("i") =>
        {
            (*id, rest)
        }
        _ => return None,
    };
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let video_index = match rest {
        [] => None,
        ["video", index] => Some(index.parse::<u32>().ok().filter(|&number| number > 0)?),
        _ => return None,
    };
    Some(Source::X {
        id: id.to_owned(),
        video_index,
        options: RemoteOptions::default(),
    })
}

const MAX_MP3_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_SUBTITLE_FILE_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn download_mp3(
    url: &Url,
    control: &TranscriptionControl,
    on_stage: &impl Fn(Preparation),
) -> Result<Audio> {
    ensure!(!control.cancelled(), "Transcription stopped");
    let directory = tempfile::tempdir().context("Failed to create temporary audio directory")?;
    let path = directory.path().join("audio.mp3");
    let response = crate::mirror::http_agent(Duration::from_secs(10), Duration::from_secs(10))
        .get(url.as_str())
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(|error| match error {
            ureq::Error::Status(status, _) => anyhow::anyhow!("MP3 server returned HTTP {status}"),
            ureq::Error::Transport(transport) => {
                anyhow::anyhow!("Failed to connect for MP3 download ({:?})", transport.kind())
            }
        })?;
    let compressed = response.header("Content-Encoding").is_some_and(|value| {
        let trimmed = value.trim();
        !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("identity")
    });
    let total = if compressed {
        None
    } else {
        response
            .header("Content-Length")
            .and_then(|value| value.trim().parse::<u64>().ok())
            .filter(|&bytes| bytes > 0)
    };
    if let Some(expected) = total {
        ensure!(
            expected <= MAX_MP3_DOWNLOAD_BYTES,
            "MP3 file exceeds download size limit"
        );
    }
    on_stage(Preparation::Downloading {
        downloaded: 0,
        total,
    });
    let mut body = response.into_reader();
    let mut file = File::create(&path).context("Failed to create temporary MP3 file")?;
    let mut buffer = [0; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_report = Instant::now();
    loop {
        ensure!(!control.cancelled(), "Transcription stopped");
        let bytes = body.read(&mut buffer).context("MP3 download interrupted")?;
        if bytes == 0 {
            break;
        }
        downloaded = downloaded.saturating_add(bytes as u64);
        ensure!(
            downloaded <= MAX_MP3_DOWNLOAD_BYTES,
            "MP3 file exceeds download size limit"
        );
        file.write_all(&buffer[..bytes])
            .context("Failed to write temporary MP3 file")?;
        if last_report.elapsed() >= Duration::from_millis(120) {
            last_report = Instant::now();
            on_stage(Preparation::Downloading { downloaded, total });
        }
    }
    on_stage(Preparation::Downloading { downloaded, total });
    ensure!(downloaded > 0, "MP3 URL returned an empty file");
    if let Some(expected) = total {
        ensure!(downloaded == expected, "MP3 download incomplete");
    }
    Ok(Audio {
        path,
        video: None,
        subtitles: None,
        hints: TranscriptionHints::default(),
        _directory: Some(directory),
    })
}

pub(super) struct DownloadedMedia {
    pub path: PathBuf,
    pub has_video: bool,
    pub subtitles: Option<Vec<SubtitleCue>>,
}

struct YtDlpRequest<'a> {
    url: &'a str,
    format: &'a str,
    playlist_item: Option<u32>,
    subtitle_lang: Option<&'a str>,
    platform: SourcePlatform,
}

enum YtDlpOutcome {
    Succeeded,
    Failed(String),
}

pub(super) fn download_youtube(
    id: &str,
    options: &RemoteOptions,
    directory: &Path,
    control: &TranscriptionControl,
    on_stage: &impl Fn(Preparation),
) -> Result<DownloadedMedia> {
    let url = youtube_watch_url(id);
    let request = YtDlpRequest {
        url: &url,
        format: "bv[height<=720]+ba/b[ext=mp4]/bv+ba/ba[ext=m4a]/ba[ext=webm]",
        playlist_item: None,
        subtitle_lang: options.subtitle_lang.as_deref(),
        platform: SourcePlatform::YouTube,
    };
    if let YtDlpOutcome::Failed(details) = run_yt_dlp(&request, directory, control, on_stage)? {
        bail!("Failed to download YouTube media: {details}");
    }
    // Separate video and audio are merged to MKV, while the pre-muxed fallback is MP4.
    let (path, has_video) = find_downloaded_media(
        directory,
        &[
            ("source.mkv", true),
            ("source.mp4", true),
            ("source.m4a", false),
            ("source.webm", false),
        ],
    )
    .context("YouTube did not return a supported media format")?;
    let subtitles = load_downloaded_subtitles(directory, request.subtitle_lang);
    Ok(DownloadedMedia {
        path,
        has_video,
        subtitles,
    })
}

pub(super) fn download_x(
    id: &str,
    video_index: Option<u32>,
    options: &RemoteOptions,
    directory: &Path,
    control: &TranscriptionControl,
    on_stage: &impl Fn(Preparation),
) -> Result<DownloadedMedia> {
    let url = x_status_url(id);
    let request = YtDlpRequest {
        url: &url,
        format: "b[ext=mp4][height<=720]/bv[height<=720]+ba/b[ext=mp4]/bv+ba/b",
        // Default to the first video on multi-video posts unless a specific /video/N was requested.
        playlist_item: Some(video_index.unwrap_or(1)),
        subtitle_lang: options.subtitle_lang.as_deref(),
        platform: SourcePlatform::X,
    };
    if let YtDlpOutcome::Failed(details) = run_yt_dlp(&request, directory, control, on_stage)? {
        if let Some(reason) = classify_x_download_error(&details) {
            return Err(anyhow::anyhow!("Failed to download X media: {details}").context(reason));
        }
        bail!("Failed to download X media: {details}");
    }
    let (path, has_video) = find_downloaded_media(
        directory,
        &[
            ("source.mp4", true),
            ("source.mkv", true),
            ("source.webm", true),
            ("source.m4a", false),
        ],
    )
    .ok_or_else(|| {
        anyhow::anyhow!("X did not return a supported media format").context(Text::XNoVideo)
    })?;
    let subtitles = load_downloaded_subtitles(directory, request.subtitle_lang);
    Ok(DownloadedMedia {
        path,
        has_video,
        subtitles,
    })
}

impl WebSource {
    pub(super) fn download(
        &self,
        directory: &Path,
        control: &TranscriptionControl,
        on_stage: &impl Fn(Preparation),
    ) -> Result<DownloadedMedia> {
        let selection = self.selection.as_ref().context("No media item selected for import")?;
        let request = YtDlpRequest {
            url: self.url.as_str(),
            format: "bv*[height<=720]+ba/b[height<=720]/bv*+ba/b/ba/best*",
            playlist_item: Some(selection.index),
            subtitle_lang: self.options.subtitle_lang.as_deref(),
            platform: SourcePlatform::Web,
        };
        if let YtDlpOutcome::Failed(details) = run_yt_dlp(&request, directory, control, on_stage)? {
            return Err(anyhow::anyhow!("Failed to download web media: {details}")
                .context(classify_web_error(&details).unwrap_or(Text::MediaPreparationFailed)));
        }
        let path = directory.join("source.mkv");
        ensure!(path.is_file(), Text::WebNoMedia);
        selection.verify_download(directory)?;
        Ok(DownloadedMedia {
            has_video: super::downloaded_media_has_video(&path, directory, control)?,
            path,
            subtitles: load_downloaded_subtitles(directory, request.subtitle_lang),
        })
    }
}

impl WebSelection {
    fn verify_download(&self, directory: &Path) -> Result<()> {
        let Some(expected) = &self.media_id else {
            return Ok(());
        };
        let raw = fs::read_to_string(directory.join(DOWNLOAD_ID_FILE))
            .context("Failed to verify downloaded media item")?;
        let id: Option<String> =
            serde_json::from_str(raw.trim()).context("Failed to parse downloaded media item")?;
        ensure!(id.as_deref() == Some(expected.as_str()), Text::WebSelectionChanged);
        Ok(())
    }
}

fn run_yt_dlp(
    request: &YtDlpRequest<'_>,
    directory: &Path,
    control: &TranscriptionControl,
    on_stage: &impl Fn(Preparation),
) -> Result<YtDlpOutcome> {
    ensure!(!control.cancelled(), "Transcription stopped");
    let mut output_log = ChildLog::new("yt-dlp", directory)?;
    let mut command = build_yt_dlp_command(request, directory, &output_log)?;
    let mut child = command.spawn().context("Failed to start yt-dlp")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let status = wait_for_audio_tool(&mut child, control, &mut output_log, |line| {
        if let Some(stage) = parse_yt_dlp_progress(line) {
            on_stage(stage);
            return !line.starts_with(YT_DLP_PROGRESS_PREFIX);
        }
        true
    })?;
    if !status.success() {
        return Ok(YtDlpOutcome::Failed(output_log.tail()?));
    }
    Ok(YtDlpOutcome::Succeeded)
}

fn build_yt_dlp_command(
    request: &YtDlpRequest<'_>,
    directory: &Path,
    output_log: &ChildLog,
) -> Result<Command> {
    let mut command = Tool::YtDlp.command()?;
    let ffmpeg = Tool::Ffmpeg.command()?;
    command.arg("--ffmpeg-location").arg(ffmpeg.get_program());
    request.platform.configure_yt_dlp(&mut command)?;
    command.args(["--ignore-config", "--no-plugin-dirs"]);
    request
        .platform
        .configure_yt_dlp_download(request.playlist_item, &mut command);
    if let Some(lang) = request.subtitle_lang {
        command.args([
            "--write-subs",
            "--sub-langs",
            lang,
            "--sub-format",
            "vtt/srt/best",
            "--convert-subs",
            "vtt",
        ]);
    }
    command
        .args([
            "--newline",
            "--progress-delta",
            "0.25",
            "--progress-template",
            "download:LISTENFOLIO_PROGRESS\t%(progress.downloaded_bytes)s\t%(progress.total_bytes)s\t%(progress.total_bytes_estimate)s\t%(info.vcodec)s\t%(info.acodec)s",
            "--no-mtime",
            "--socket-timeout",
            "12",
            "--retries",
            "2",
            "-f",
            request.format,
            "--merge-output-format",
            "mkv",
            "-o",
            "source.%(ext)s",
            "--",
        ])
        .arg(request.url)
        .current_dir(directory)
        .stdout(output_log.writer()?)
        .stderr(output_log.writer()?);
    Ok(command)
}

fn load_downloaded_subtitles(
    directory: &Path,
    subtitle_lang: Option<&str>,
) -> Option<Vec<SubtitleCue>> {
    let lang = subtitle_lang?;
    let entries = fs::read_dir(directory).ok()?;
    let mut subtitle_files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with("source.")
                            && (name.ends_with(".vtt") || name.ends_with(".srt"))
                    })
        })
        .collect();
    subtitle_files.sort();
    let Some(path) = subtitle_files.into_iter().next() else {
        log::warn!(target: "Import", "Source subtitles for language {lang} were not downloaded; falling back to speech recognition.");
        return None;
    };
    let mut bytes = Vec::new();
    let read_result = File::open(&path)
        .and_then(|file| file.take(MAX_SUBTITLE_FILE_BYTES + 1).read_to_end(&mut bytes));
    if let Err(error) = read_result {
        log::warn!(target: "Import", "Failed to read source subtitle file: {error}");
        return None;
    }
    if bytes.len() as u64 > MAX_SUBTITLE_FILE_BYTES {
        log::warn!(target: "Import", "Source subtitle file exceeds size limit; falling back to speech recognition.");
        return None;
    }
    let content = String::from_utf8_lossy(&bytes);
    let cues = parse_subtitles(&content);
    if cues.is_empty() {
        log::warn!(target: "Import", "Source subtitle file ({lang}) contains no usable text; falling back to speech recognition.");
        return None;
    }
    log::info!(target: "Import", "Downloaded source subtitles ({lang}, {} cues).", cues.len());
    Some(cues)
}

fn find_downloaded_media(directory: &Path, candidates: &[(&str, bool)]) -> Option<(PathBuf, bool)> {
    candidates
        .iter()
        .map(|&(name, has_video)| (directory.join(name), has_video))
        .find(|(path, _)| path.is_file())
}

fn classify_x_download_error(details: &str) -> Option<Text> {
    let lower = details.to_ascii_lowercase();
    if lower.contains("no video could be found") {
        Some(Text::XNoVideo)
    } else if lower.contains("nsfw")
        || lower.contains("age-restricted")
        || lower.contains("age restricted")
        || lower.contains("requires authentication")
        || lower.contains("protected")
        || lower.contains("login")
        || lower.contains("log in")
        || lower.contains("cookies")
    {
        Some(Text::XLoginRequired)
    } else {
        None
    }
}

const WEB_RATE_LIMIT_PATTERNS: &[&str] = &[
    "rate-limit",
    "rate limit",
    "too many requests",
    "http error 429",
];

const WEB_LOGIN_REQUIRED_PATTERNS: &[&str] = &[
    "requires authentication",
    "requires login",
    "login is required",
    "log in to access",
    "sign in to confirm",
    "restricted video",
    "redirected to the login page",
    "registered users who follow",
];

const WEB_NO_MEDIA_PATTERNS: &[&str] = &[
    "unsupported url",
    "no video formats found",
    "no video could be found",
    "there is no video in this post",
];

fn contains_any(haystack: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|pattern| haystack.contains(pattern))
}

fn classify_web_error(details: &str) -> Option<Text> {
    let lower = details.to_ascii_lowercase();
    if contains_any(&lower, WEB_RATE_LIMIT_PATTERNS) {
        Some(Text::WebRateLimited)
    } else if lower.contains("empty media response") {
        None
    } else if contains_any(&lower, WEB_LOGIN_REQUIRED_PATTERNS) {
        Some(Text::WebLoginRequired)
    } else if contains_any(&lower, WEB_NO_MEDIA_PATTERNS) {
        Some(Text::WebNoMedia)
    } else {
        None
    }
}

fn parse_yt_dlp_progress(line: &str) -> Option<Preparation> {
    if let Some(rest) = line.strip_prefix(YT_DLP_PROGRESS_PREFIX) {
        let mut fields = rest.split('\t');
        let downloaded_raw = fields.next()?;
        let total_raw = fields.next()?;
        let estimate_raw = fields.next()?;
        let vcodec = fields.next().unwrap_or_default();
        let acodec = fields.next().unwrap_or_default();
        let downloaded = parse_opt_u64(downloaded_raw)?;
        let total = parse_opt_u64(total_raw)
            .or_else(|| parse_opt_u64(estimate_raw))
            .filter(|&bytes| bytes > 0);
        let has_video = is_present_codec(vcodec);
        let has_audio = is_present_codec(acodec);
        let stream = match (has_video, has_audio) {
            (true, false) => RemoteStream::Video,
            (false, true) => RemoteStream::Audio,
            _ => RemoteStream::Media,
        };
        return Some(Preparation::DownloadingMedia {
            stream,
            downloaded,
            total,
        });
    }
    let trimmed = line.trim_start();
    if trimmed.starts_with("[Merger]")
        || trimmed.starts_with("[VideoRemuxer]")
        || trimmed.starts_with("[FixupM3u8]")
    {
        return Some(Preparation::MergingVideo);
    }
    None
}

fn parse_opt_u64(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Ok(value) = trimmed.parse::<u64>() {
        return Some(value);
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.)
        .map(|value| value as u64)
}

fn is_present_codec(codec: &str) -> bool {
    !matches!(codec.trim(), "" | "none" | "NA" | "None")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::thread;

    #[test]
    fn distinguishes_supported_media_urls() {
        for link in [
            " https://www.youtube.com/watch?v=jNQXAC9IVRw&list=ignored ",
            "https://youtu.be/jNQXAC9IVRw?t=2",
            "https://m.youtube.com/shorts/jNQXAC9IVRw",
        ] {
            assert!(
                matches!(Source::from_url(link).unwrap(), Source::YouTube { id, .. } if id == "jNQXAC9IVRw")
            );
        }
        assert!(matches!(
            Source::from_url("https://example.com/clip.MP3?signature=abc").unwrap(),
            Source::Mp3 { name, .. } if name == "clip.MP3"
        ));
        for link in [
            "file:///tmp/test.mp3",
            "https://user:password@host.test/test.mp3",
        ] {
            assert!(Source::from_url(link).is_err(), "{link}");
        }
    }

    #[test]
    fn passes_other_http_urls_to_web_preview_with_their_parameters() {
        for link in [
            "https://www.instagram.com/p/aye83DjauH/?img_index=2&igsh=example",
            "https://www.instagram.com/reel/Chunk8-jurw/",
            "https://www.instagram.com/share/reel/example/",
            "https://example.com/watch?id=42&token=signature",
            "https://youtube.com.host.test/watch?v=jNQXAC9IVRw",
            "https://www.youtube.com/playlist?list=example",
            "https://youtu.be/invalid/id",
        ] {
            let source = Source::from_url(link).unwrap();
            assert!(matches!(source, Source::Web(web) if web.url.as_str() == link));
        }
    }

    #[test]
    fn mp3_source_supports_custom_title_and_percent_decoded_filenames() {
        let mut source =
            Source::from_url("https://example.com/podcasts/My%20Episode%20%231.mp3?sig=1")
                .unwrap();
        assert_eq!(source.name(Locale::English), "My Episode #1.mp3");
        assert_eq!(source.stem(Locale::English), "My Episode #1");

        if let Source::Mp3 { title, .. } = &mut source {
            *title = Some("  Interview with Alice  ".into());
        } else {
            panic!("expected Source::Mp3");
        }
        assert_eq!(source.name(Locale::English), "Interview with Alice");
        assert_eq!(source.stem(Locale::English), "Interview with Alice");
        assert!(
            !source.hints().is_empty(),
            "custom MP3 title should populate transcription hints"
        );
    }

    #[test]
    fn downloads_mp3_to_a_temporary_playback_file() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = io::BufReader::new(&mut socket);
            use io::BufRead;
            let mut line = String::new();
            loop {
                if request.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                line.clear();
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nID3")
                .unwrap();
        });
        let source = Source::from_url(&format!("http://{address}/sample.mp3")).unwrap();
        let stages = std::cell::RefCell::new(Vec::new());
        let audio = super::super::prepare(&source, &TranscriptionControl::default(), |stage| {
            stages.borrow_mut().push(stage);
        })
        .unwrap();
        assert!(matches!(
            stages.borrow().last(),
            Some(Preparation::Downloading {
                downloaded: 3,
                total: Some(3),
            })
        ));
        assert_eq!(std::fs::read(&audio.path).unwrap(), b"ID3");
        let path = audio.path.clone();
        drop(audio);
        assert!(!path.exists());
        server.join().unwrap();
    }

    #[test]
    fn keeps_x_video_selection_and_passes_other_x_urls_to_web_preview() {
        for link in [
            "https://x.com/rustlang/status/1845123456789012345",
            "https://www.x.com/rustlang/statuses/1845123456789012345/",
            "https://mobile.twitter.com/rustlang/status/1845123456789012345?s=20",
            "https://twitter.com/i/web/status/1845123456789012345",
            "https://x.com/i/status/1845123456789012345",
        ] {
            assert!(
                matches!(
                    Source::from_url(link).unwrap(),
                    Source::X { id, video_index: None, .. } if id == "1845123456789012345"
                ),
                "{link}"
            );
        }
        assert!(matches!(
            Source::from_url("https://x.com/rustlang/status/1845123456789012345/video/2").unwrap(),
            Source::X { id, video_index: Some(2), .. } if id == "1845123456789012345"
        ));
        for link in [
            "https://x.com/i/spaces/1vOxwExample",
            "https://twitter.com/i/spaces/1vOxwExample/peek",
            "https://x.com/spaces/1vOxwExample",
            "https://x.com/rustlang/status/not-a-number",
            "https://x.com/rustlang/status/",
            "https://x.com/rustlang/status/1845123456789012345/video/0",
            "https://x.com/rustlang",
            "https://x.com/rustlang/status/1845123456789012345/photo/1",
            "https://x.com.host.test/rustlang/status/1845123456789012345",
        ] {
            assert!(
                matches!(Source::from_url(link).unwrap(), Source::Web(_)),
                "{link}"
            );
        }
    }

    #[test]
    fn does_not_assume_an_empty_instagram_response_requires_login() {
        assert_eq!(
            classify_web_error(
                "Instagram sent an empty media response. Check if this post is accessible in your browser without being logged-in."
            ),
            None
        );
    }

    #[test]
    fn classifies_common_web_download_errors() {
        assert_eq!(
            classify_web_error("ERROR: HTTP Error 429: Too Many Requests"),
            Some(Text::WebRateLimited)
        );
        assert_eq!(
            classify_web_error("ERROR: This video requires login to access"),
            Some(Text::WebLoginRequired)
        );
        assert_eq!(
            classify_web_error("ERROR: Unsupported URL: https://example.com/article"),
            Some(Text::WebNoMedia)
        );
        assert_eq!(
            classify_web_error("ERROR: Unable to download webpage: timed out"),
            None
        );
    }

    #[test]
    fn labels_instagram_web_hosts_including_mobile() {
        for link in [
            "https://instagram.com/reel/abc/",
            "https://www.instagram.com/reel/abc/",
            "https://m.instagram.com/reel/abc/",
        ] {
            let source = Source::from_url(link).unwrap();
            assert_eq!(source.label(Locale::English), "Instagram", "{link}");
        }
        let generic = Source::from_url("https://example.com/watch?v=1").unwrap();
        assert_eq!(generic.label(Locale::English), "Web");
    }

    #[test]
    fn classifies_common_x_download_errors() {
        assert_eq!(
            classify_x_download_error("ERROR: [twitter] 123: No video could be found in this tweet"),
            Some(Text::XNoVideo)
        );
        assert_eq!(
            classify_x_download_error(
                "ERROR: [twitter] 123: NSFW tweet requires authentication. Use --cookies"
            ),
            Some(Text::XLoginRequired)
        );
        assert_eq!(
            classify_x_download_error("ERROR: [twitter] 123: Unable to download webpage"),
            None
        );
    }

    #[test]
    fn parses_yt_dlp_progress_and_merger_lines() {
        assert_eq!(
            parse_yt_dlp_progress("LISTENFOLIO_PROGRESS\t1048576\t10485760\tNA\tavc1\tnone"),
            Some(Preparation::DownloadingMedia {
                stream: RemoteStream::Video,
                downloaded: 1_048_576,
                total: Some(10_485_760),
            })
        );
        assert_eq!(
            parse_yt_dlp_progress("LISTENFOLIO_PROGRESS\t500000\tNA\t2000000.0\tnone\topus"),
            Some(Preparation::DownloadingMedia {
                stream: RemoteStream::Audio,
                downloaded: 500_000,
                total: Some(2_000_000),
            })
        );
        assert_eq!(
            parse_yt_dlp_progress("[Merger] Merging formats into \"source.mkv\""),
            Some(Preparation::MergingVideo)
        );
        assert_eq!(
            parse_yt_dlp_progress("[FixupM3u8] Fixing MPEG-TS in MP4 container of \"source.mp4\""),
            Some(Preparation::MergingVideo)
        );
    }

    #[test]
    fn verifies_downloaded_web_media_id_and_handles_missing_ids() {
        let dir = tempfile::tempdir().unwrap();
        let id_path = dir.path().join(DOWNLOAD_ID_FILE);

        // Missing expected ID should succeed even if yt-dlp wrote null or no ID file.
        let unpinned = WebSelection {
            index: 1,
            media_id: None,
        };
        assert!(unpinned.verify_download(dir.path()).is_ok());
        fs::write(&id_path, "null\n").unwrap();
        assert!(unpinned.verify_download(dir.path()).is_ok());

        let pinned = WebSelection {
            index: 2,
            media_id: Some("clip-42".into()),
        };
        fs::write(&id_path, "\"clip-42\"\n").unwrap();
        assert!(pinned.verify_download(dir.path()).is_ok());

        fs::write(&id_path, "\"clip-99\"\n").unwrap();
        let mismatch = pinned.verify_download(dir.path()).unwrap_err();
        assert_eq!(mismatch.downcast_ref::<Text>(), Some(&Text::WebSelectionChanged));

        fs::write(&id_path, "null\n").unwrap();
        let null_id = pinned.verify_download(dir.path()).unwrap_err();
        assert_eq!(null_id.downcast_ref::<Text>(), Some(&Text::WebSelectionChanged));
    }

    #[test]
    fn builds_and_validates_source_links_for_known_and_generic_web_urls() {
        assert_eq!(
            SourceLink::from_url("https://youtu.be/jNQXAC9IVRw?si=tracking"),
            Some(SourceLink {
                platform: SourcePlatform::YouTube,
                url: "https://www.youtube.com/watch?v=jNQXAC9IVRw".into(),
            })
        );
        assert_eq!(
            SourceLink::from_url("https://twitter.com/rustlang/status/1845123456789012345/video/2"),
            Some(SourceLink {
                platform: SourcePlatform::X,
                url: "https://x.com/i/status/1845123456789012345".into(),
            })
        );
        assert_eq!(
            SourceLink::from_url("https://example.com/podcast/ep1.mp3"),
            Some(SourceLink {
                platform: SourcePlatform::Web,
                url: "https://example.com/podcast/ep1.mp3".into(),
            })
        );
        for untrusted in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "https://user:pass@example.com/clip.mp3",
            "not-a-url",
        ] {
            assert_eq!(SourceLink::from_url(untrusted), None, "{untrusted}");
        }
    }

    #[test]
    fn download_mp3_requests_identity_handles_gzip_responses_and_honors_pre_cancel() {
        let cancelled = TranscriptionControl::default();
        cancelled.cancel();
        let unreachable = Url::parse("http://127.0.0.1:1/never-called.mp3").unwrap();
        assert!(download_mp3(&unreachable, &cancelled, &|_| {}).is_err());

        let payload = b"ID3-fake-mp3-data-repeating-for-compression-ratio-0123456789".repeat(32);
        let mut encoder =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&payload).unwrap();
        let compressed = encoder.finish().unwrap();
        assert_ne!(compressed.len(), payload.len());

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_body = compressed.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 4096];
            let read = stream.read(&mut req_buf).unwrap();
            let request = String::from_utf8_lossy(&req_buf[..read]).to_ascii_lowercase();
            assert!(
                request.contains("accept-encoding: identity"),
                "expected Accept-Encoding: identity, got: {request}"
            );
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&server_body).unwrap();
        });

        let url = Url::parse(&format!("http://{addr}/episode.mp3")).unwrap();
        let control = TranscriptionControl::default();
        let audio = download_mp3(&url, &control, &|_| {}).unwrap();
        assert_eq!(fs::read(&audio.path).unwrap(), payload);
        server.join().unwrap();
    }
}
