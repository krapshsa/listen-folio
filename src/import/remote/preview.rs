use super::{Source, classify_x_download_error};
use crate::{diagnostics::ChildLog, i18n::Text, import::Tool};
use anyhow::{Context, Result, bail, ensure};
use listenfolio_transcription::transcript::TranscriptionControl;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
    time::Duration,
};
use url::Url;

const MAX_METADATA_BYTES: u64 = 16 * 1024 * 1024;
const MAX_THUMBNAIL_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PREVIEW_TITLE_CHARS: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleTrack {
    pub lang: String,
    pub name: Option<String>,
}

impl SubtitleTrack {
    pub fn display_label(&self) -> String {
        match self.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) if !name.eq_ignore_ascii_case(&self.lang) => {
                format!("{name} ({})", self.lang)
            }
            _ => self.lang.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbnailFormat {
    Jpeg,
    Png,
    Webp,
}

#[derive(Clone)]
pub struct PreviewThumbnail {
    pub format: ThumbnailFormat,
    pub bytes: Vec<u8>,
}

#[derive(Clone)]
pub struct PreviewItem {
    pub index: u32,
    pub title: String,
    pub duration: Option<Duration>,
    pub thumbnail: Option<PreviewThumbnail>,
    pub detected_language: Option<String>,
    pub subtitles: Vec<SubtitleTrack>,
}

#[derive(Clone)]
pub struct RemotePreview {
    pub source: Source,
    pub items: Vec<PreviewItem>,
    pub selected_index: usize,
}

#[derive(Default, Deserialize)]
struct YtDlpInfo {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default)]
    thumbnails: Vec<YtDlpThumbnail>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    formats: Vec<YtDlpFormat>,
    #[serde(default)]
    subtitles: BTreeMap<String, Vec<YtDlpCaption>>,
    #[serde(default)]
    automatic_captions: BTreeMap<String, Vec<YtDlpCaption>>,
    #[serde(default)]
    entries: Option<Vec<YtDlpInfo>>,
}

#[derive(Default, Deserialize)]
struct YtDlpThumbnail {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    preference: Option<i64>,
}

#[derive(Default, Deserialize)]
struct YtDlpFormat {
    #[serde(default)]
    acodec: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    language_preference: Option<i64>,
    #[serde(default)]
    format_note: Option<String>,
}

#[derive(Default, Deserialize)]
struct YtDlpCaption {
    #[serde(default)]
    ext: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewPlatform {
    YouTube,
    X,
}

struct MetadataTarget {
    url: String,
    platform: PreviewPlatform,
    requested_index: Option<u32>,
}

pub fn probe(source: &Source, control: &TranscriptionControl) -> Result<RemotePreview> {
    let target = match source {
        Source::YouTube { id, .. } => MetadataTarget {
            url: super::youtube_watch_url(id),
            platform: PreviewPlatform::YouTube,
            requested_index: None,
        },
        Source::X {
            id, video_index, ..
        } => MetadataTarget {
            url: super::x_status_url(id),
            platform: PreviewPlatform::X,
            requested_index: *video_index,
        },
        _ => bail!("僅支援 YouTube 與 X 網址預覽"),
    };

    let directory = tempfile::tempdir().context("無法建立預覽暫存目錄")?;
    let json = run_yt_dlp_metadata(&target, directory.path(), control)?;
    let root: YtDlpInfo = serde_json::from_str(&json).context("無法解析影片中繼資料")?;
    let fallback_title = source.name(crate::i18n::Locale::default());
    let mut items = build_preview_items(root, &fallback_title, target.platform, control)?;
    ensure!(!control.cancelled(), "已取消預覽");
    if items.is_empty() {
        if target.platform == PreviewPlatform::X {
            return Err(anyhow::anyhow!("X 貼文未包含可下載的影片").context(Text::XNoVideo));
        }
        bail!("未取得影片資訊");
    }

    // Keep only the first item on YouTube even if metadata unexpectedly includes entries.
    if target.platform == PreviewPlatform::YouTube && items.len() > 1 {
        items.truncate(1);
    }
    let selected_index = target
        .requested_index
        .and_then(|requested| items.iter().position(|item| item.index == requested))
        .unwrap_or(0)
        .min(items.len().saturating_sub(1));

    Ok(RemotePreview {
        source: source.clone(),
        items,
        selected_index,
    })
}

fn run_yt_dlp_metadata(
    target: &MetadataTarget,
    directory: &Path,
    control: &TranscriptionControl,
) -> Result<String> {
    ensure!(!control.cancelled(), "已取消預覽");
    let mut command = Tool::YtDlp.command()?;
    if target.platform == PreviewPlatform::YouTube {
        command.arg("--js-runtimes").arg(Tool::js_runtime_arg()?);
    }
    let metadata_path = directory.join("metadata.json");
    let stdout_file = File::create(&metadata_path).context("無法建立預覽輸出檔")?;
    let mut error_log = ChildLog::new("yt-dlp", directory)?;
    command.args(["--ignore-config", "--no-plugin-dirs"]);
    if target.platform == PreviewPlatform::YouTube {
        command.arg("--no-playlist");
    }
    command
        .args([
            "--dump-single-json",
            "--skip-download",
            "--no-warnings",
            "--socket-timeout",
            "12",
            "--retries",
            "1",
            "--",
        ])
        .arg(&target.url)
        .current_dir(directory)
        .stdout(stdout_file)
        .stderr(error_log.writer()?);
    let mut child = command.spawn().context("無法啟動 yt-dlp")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let status = crate::child_process::wait_with_log(
        &mut child,
        &mut error_log,
        || control.cancelled(),
        |_| true,
    )?
    .context("已取消預覽")?;
    if !status.success() {
        let details = error_log.tail()?;
        if target.platform == PreviewPlatform::X
            && let Some(reason) = classify_x_download_error(&details)
        {
            return Err(anyhow::anyhow!("無法載入 X 預覽：{details}").context(reason));
        }
        bail!("無法載入影片資訊：{details}");
    }
    let mut raw = Vec::new();
    File::open(&metadata_path)
        .context("無法讀取預覽資訊")?
        .take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut raw)
        .context("無法讀取預覽 JSON")?;
    ensure!(
        raw.len() as u64 <= MAX_METADATA_BYTES,
        "預覽資訊超出預期大小上限"
    );
    String::from_utf8(raw).context("預覽 JSON 不是有效的 UTF-8")
}

fn build_preview_items(
    root: YtDlpInfo,
    fallback_title: &str,
    platform: PreviewPlatform,
    control: &TranscriptionControl,
) -> Result<Vec<PreviewItem>> {
    let is_playlist = root.entries.as_ref().is_some_and(|list| !list.is_empty());
    let parent_title = is_playlist
        .then(|| root.title.clone().or_else(|| root.description.clone()))
        .flatten();
    let entries = match root.entries {
        Some(entries) if !entries.is_empty() => entries,
        _ => vec![root],
    };
    let thumbnail_agent =
        crate::mirror::http_agent(Duration::from_secs(8), Duration::from_secs(10));
    let mut items = Vec::with_capacity(entries.len());
    for (idx, entry) in entries.into_iter().enumerate() {
        ensure!(!control.cancelled(), "已取消預覽");
        let title = choose_title(
            entry.title.as_deref(),
            entry.description.as_deref(),
            parent_title.as_deref(),
            fallback_title,
        );
        let duration = entry
            .duration
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
        let detected_language = detect_original_language(&entry);
        let subtitles =
            extract_eligible_subtitles(&entry, detected_language.as_deref(), platform);
        let thumbnail = choose_thumbnail_url(&entry)
            .and_then(|url| fetch_thumbnail(&thumbnail_agent, &url, control));
        items.push(PreviewItem {
            index: (idx + 1) as u32,
            title,
            duration,
            thumbnail,
            detected_language,
            subtitles,
        });
    }
    Ok(items)
}

fn choose_title(
    title: Option<&str>,
    description: Option<&str>,
    parent_title: Option<&str>,
    fallback: &str,
) -> String {
    for candidate in [title, parent_title, description].into_iter().flatten() {
        let normalized = normalize_single_line(candidate);
        if !normalized.is_empty() {
            return truncate_chars(&normalized, MAX_PREVIEW_TITLE_CHARS);
        }
    }
    fallback.to_owned()
}

fn normalize_single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        format!("{}…", prefix.trim_end())
    } else {
        prefix
    }
}

fn detect_original_language(info: &YtDlpInfo) -> Option<String> {
    if let Some(lang) = detect_language_from_automatic_captions(&info.automatic_captions) {
        return Some(lang);
    }
    if let Some(lang) = info.language.as_deref().and_then(base_language) {
        return Some(lang);
    }
    detect_language_from_audio_formats(&info.formats)
}

fn detect_language_from_automatic_captions(
    captions: &BTreeMap<String, Vec<YtDlpCaption>>,
) -> Option<String> {
    for (key, formats) in captions {
        if key.to_ascii_lowercase().ends_with("-orig")
            && !all_captions_translated(formats)
            && let Some(base) = base_language(key)
        {
            return Some(base);
        }
    }
    let mut untranslated = HashSet::new();
    for (key, formats) in captions {
        if !formats.is_empty()
            && !all_captions_translated(formats)
            && let Some(base) = base_language(key)
        {
            untranslated.insert(base);
        }
    }
    (untranslated.len() == 1)
        .then(|| untranslated.into_iter().next())
        .flatten()
}

fn detect_language_from_audio_formats(formats: &[YtDlpFormat]) -> Option<String> {
    let mut audio_langs = Vec::new();
    for format in formats {
        if format
            .acodec
            .as_deref()
            .is_some_and(|codec| !super::is_present_codec(codec))
        {
            continue;
        }
        let Some(base) = format.language.as_deref().and_then(base_language) else {
            continue;
        };
        let is_original = format
            .format_note
            .as_deref()
            .is_some_and(|note| note.to_ascii_lowercase().contains("original"));
        audio_langs.push((
            is_original,
            format.language_preference.unwrap_or(i64::MIN),
            base,
        ));
    }
    if let Some((_, _, lang)) = audio_langs.iter().find(|(orig, _, _)| *orig) {
        return Some(lang.clone());
    }
    let unique: HashSet<&str> = audio_langs.iter().map(|(_, _, l)| l.as_str()).collect();
    if unique.len() == 1 {
        return unique.into_iter().next().map(str::to_owned);
    }
    audio_langs
        .into_iter()
        .max_by_key(|(_, pref, _)| *pref)
        .filter(|(_, pref, _)| *pref > 0)
        .map(|(_, _, lang)| lang)
}

fn extract_eligible_subtitles(
    info: &YtDlpInfo,
    detected_language: Option<&str>,
    platform: PreviewPlatform,
) -> Vec<SubtitleTrack> {
    let mut candidates: Vec<SubtitleTrack> = info
        .subtitles
        .iter()
        .filter(|(key, formats)| is_usable_manual_subtitle(key, formats))
        .map(|(key, formats)| SubtitleTrack {
            lang: key.clone(),
            name: formats
                .iter()
                .find_map(|caption| caption.name.as_deref())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
        })
        .collect();

    if let Some(video_lang) = detected_language {
        candidates.retain(|track| base_language(&track.lang).as_deref() == Some(video_lang));
    } else if platform == PreviewPlatform::YouTube {
        // Without a detected spoken language on YouTube, only trust manual subtitles when
        // every manual track belongs to a single base language (no multi-language translations).
        let bases: HashSet<String> = candidates
            .iter()
            .filter_map(|track| base_language(&track.lang))
            .collect();
        if bases.len() > 1 {
            return Vec::new();
        }
    }

    candidates.sort_by(|left, right| {
        let left_orig = left.lang.to_ascii_lowercase().ends_with("-orig");
        let right_orig = right.lang.to_ascii_lowercase().ends_with("-orig");
        right_orig
            .cmp(&left_orig)
            .then_with(|| left.lang.len().cmp(&right.lang.len()))
            .then_with(|| left.lang.cmp(&right.lang))
    });
    candidates
}

fn is_usable_manual_subtitle(key: &str, formats: &[YtDlpCaption]) -> bool {
    if key.eq_ignore_ascii_case("live_chat") || formats.is_empty() {
        return false;
    }
    if all_captions_translated(formats) {
        return false;
    }
    formats.iter().any(|caption| {
        caption.ext.as_deref().is_none_or(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "vtt" | "srt" | "ttml" | "srv3" | "srv2" | "srv1" | "json3"
            )
        })
    })
}

fn all_captions_translated(formats: &[YtDlpCaption]) -> bool {
    !formats.is_empty()
        && formats.iter().all(|caption| {
            caption
                .url
                .as_deref()
                .is_some_and(caption_url_is_translated)
        })
}

fn caption_url_is_translated(raw_url: &str) -> bool {
    Url::parse(raw_url)
        .ok()
        .is_some_and(|url| url.query_pairs().any(|(key, _)| key == "tlang"))
}

pub(crate) fn base_language(tag: &str) -> Option<String> {
    let trimmed = tag.trim();
    let primary = trimmed
        .split(['-', '_'])
        .next()?
        .trim()
        .to_ascii_lowercase();
    if primary.is_empty()
        || primary.len() > 8
        || !primary.bytes().all(|byte| byte.is_ascii_alphabetic())
        || matches!(primary.as_str(), "und" | "zxx" | "mul" | "live")
    {
        return None;
    }
    Some(primary)
}

fn choose_thumbnail_url(info: &YtDlpInfo) -> Option<String> {
    let best = info
        .thumbnails
        .iter()
        .filter_map(|thumb| {
            let url = thumb.url.as_deref()?.trim();
            if super::parse_http_url(url).is_err() {
                return None;
            }
            let width = thumb.width.unwrap_or(0);
            // Prefer medium-high thumbnails (480..=1280px) for sharp, fast preview rendering.
            let size_score = match width {
                480..=1280 => 3,
                240..=479 => 2,
                1281..=2048 => 2,
                _ => 1,
            };
            let pref = thumb.preference.unwrap_or(0);
            Some((size_score, pref, width, url))
        })
        .max_by_key(|&(size_score, pref, width, _)| (size_score, pref, width))
        .map(|(_, _, _, url)| url.to_owned());

    best.or_else(|| {
        info.thumbnail
            .as_deref()
            .map(str::trim)
            .filter(|url| super::parse_http_url(url).is_ok())
            .map(str::to_owned)
    })
}

fn fetch_thumbnail(
    agent: &ureq::Agent,
    url: &str,
    control: &TranscriptionControl,
) -> Option<PreviewThumbnail> {
    if control.cancelled() {
        return None;
    }
    let response = match agent.get(url).call() {
        Ok(response) => response,
        Err(error) => {
            log::debug!(target: "匯入", "略過縮圖下載（{url}）：{error}");
            return None;
        }
    };
    let mut bytes = Vec::new();
    if let Err(error) = response
        .into_reader()
        .take(MAX_THUMBNAIL_BYTES + 1)
        .read_to_end(&mut bytes)
    {
        log::debug!(target: "匯入", "讀取縮圖失敗（{url}）：{error}");
        return None;
    }
    if bytes.len() as u64 > MAX_THUMBNAIL_BYTES {
        log::debug!(target: "匯入", "縮圖超出大小上限，已略過（{url}）");
        return None;
    }
    let format = detect_thumbnail_format(&bytes)?;
    Some(PreviewThumbnail { format, bytes })
}

fn detect_thumbnail_format(bytes: &[u8]) -> Option<ThumbnailFormat> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ThumbnailFormat::Jpeg)
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(ThumbnailFormat::Png)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ThumbnailFormat::Webp)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caption(ext: &str, url: &str, name: Option<&str>) -> YtDlpCaption {
        YtDlpCaption {
            ext: Some(ext.into()),
            url: Some(url.into()),
            name: name.map(str::to_owned),
        }
    }

    #[test]
    fn detects_original_language_from_untranslated_automatic_caption() {
        let mut info = YtDlpInfo::default();
        info.automatic_captions.insert(
            "en".into(),
            vec![caption(
                "vtt",
                "https://www.youtube.com/api/timedtext?lang=ja&kind=asr&tlang=en",
                Some("English"),
            )],
        );
        info.automatic_captions.insert(
            "ja-orig".into(),
            vec![caption(
                "vtt",
                "https://www.youtube.com/api/timedtext?lang=ja&kind=asr",
                Some("Japanese (Original)"),
            )],
        );
        assert_eq!(detect_original_language(&info).as_deref(), Some("ja"));
    }

    #[test]
    fn filters_out_translated_manual_subtitles_using_detected_language() {
        let mut info = YtDlpInfo {
            language: Some("en-US".into()),
            ..Default::default()
        };
        info.subtitles.insert(
            "en".into(),
            vec![caption(
                "vtt",
                "https://www.youtube.com/api/timedtext?lang=en",
                Some("English"),
            )],
        );
        info.subtitles.insert(
            "zh-Hant".into(),
            vec![caption(
                "vtt",
                "https://www.youtube.com/api/timedtext?lang=zh-Hant",
                Some("Chinese (Traditional)"),
            )],
        );
        info.subtitles.insert(
            "live_chat".into(),
            vec![caption("json", "https://www.youtube.com/live_chat", None)],
        );

        let detected = detect_original_language(&info);
        assert_eq!(detected.as_deref(), Some("en"));
        let eligible =
            extract_eligible_subtitles(&info, detected.as_deref(), PreviewPlatform::YouTube);
        assert_eq!(
            eligible,
            vec![SubtitleTrack {
                lang: "en".into(),
                name: Some("English".into()),
            }]
        );
    }

    #[test]
    fn returns_empty_when_only_translated_subtitles_exist() {
        let mut info = YtDlpInfo {
            language: Some("ja".into()),
            ..Default::default()
        };
        info.subtitles.insert(
            "en".into(),
            vec![caption(
                "vtt",
                "https://www.youtube.com/api/timedtext?lang=en",
                Some("English"),
            )],
        );
        let detected = detect_original_language(&info);
        assert!(
            extract_eligible_subtitles(&info, detected.as_deref(), PreviewPlatform::YouTube)
                .is_empty()
        );
    }

    #[test]
    fn detects_thumbnail_magic_bytes() {
        assert_eq!(
            detect_thumbnail_format(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(ThumbnailFormat::Jpeg)
        );
        assert_eq!(
            detect_thumbnail_format(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]),
            Some(ThumbnailFormat::Png)
        );
        assert_eq!(
            detect_thumbnail_format(b"RIFF\x24\x00\x00\x00WEBPVP8 "),
            Some(ThumbnailFormat::Webp)
        );
        assert_eq!(detect_thumbnail_format(b"<html></html>"), None);
    }
}
