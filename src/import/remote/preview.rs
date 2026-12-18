use super::{Source, SourcePlatform, classify_web_error, classify_x_download_error};
use crate::{diagnostics::ChildLog, i18n::Text, import::Tool};
use anyhow::{Context, Result, bail, ensure};
use listenfolio_transcription::transcript::{
    MediaMetadata, TranscriptionControl, TranscriptionHints,
};
use serde::{Deserialize, Deserializer};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
    time::Duration,
};
use url::Url;

const MAX_METADATA_BYTES: u64 = 16 * 1024 * 1024;
const WEB_PREVIEW_RANGE: &str = "1:12";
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
    pub(super) media_id: Option<String>,
    pub title: String,
    pub duration: Option<Duration>,
    pub thumbnail: Option<PreviewThumbnail>,
    pub detected_language: Option<String>,
    pub subtitles: Vec<SubtitleTrack>,
    pub hints: TranscriptionHints,
}

#[derive(Clone)]
pub struct RemotePreview {
    pub source: Source,
    pub items: Vec<PreviewItem>,
    pub selected_index: usize,
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Default, Deserialize)]
struct YtDlpChapter {
    #[serde(default)]
    title: Option<String>,
}

#[derive(Default, Deserialize)]
struct YtDlpInfo {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    playlist_index: Option<u32>,
    #[serde(default)]
    is_live: Option<bool>,
    #[serde(default)]
    live_status: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    uploader: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    tags: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    chapters: Vec<YtDlpChapter>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    thumbnails: Vec<YtDlpThumbnail>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    formats: Vec<YtDlpFormat>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    subtitles: BTreeMap<String, Vec<YtDlpCaption>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    automatic_captions: BTreeMap<String, Vec<YtDlpCaption>>,
    #[serde(default)]
    entries: Option<Vec<Option<YtDlpInfo>>>,
}

impl YtDlpInfo {
    fn is_importable_web_item(&self) -> bool {
        !self.is_live_or_upcoming()
            && self.entries.is_none()
            && self.formats.iter().any(|format| {
                format.url.as_ref().is_some_and(|url| !url.is_empty())
                    && format.vcodec.as_deref() != Some("images")
                    && !matches!(
                        format.ext.as_deref(),
                        Some("mhtml" | "jpg" | "jpeg" | "png" | "webp" | "gif" | "svg")
                    )
            })
    }

    fn is_live_or_upcoming(&self) -> bool {
        self.is_live == Some(true)
            || matches!(self.live_status.as_deref(), Some("is_live" | "is_upcoming"))
    }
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
    url: Option<String>,
    #[serde(default)]
    ext: Option<String>,
    #[serde(default)]
    vcodec: Option<String>,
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

struct MetadataTarget {
    url: String,
    platform: SourcePlatform,
    requested_index: Option<u32>,
}

pub fn probe(source: &Source, control: &TranscriptionControl) -> Result<RemotePreview> {
    let target = match source {
        Source::YouTube { id, .. } => MetadataTarget {
            url: super::youtube_watch_url(id),
            platform: SourcePlatform::YouTube,
            requested_index: None,
        },
        Source::X {
            id, video_index, ..
        } => MetadataTarget {
            url: super::x_status_url(id),
            platform: SourcePlatform::X,
            requested_index: *video_index,
        },
        Source::Web(web) => MetadataTarget {
            url: web.url.as_str().to_owned(),
            platform: SourcePlatform::Web,
            requested_index: None,
        },
        _ => bail!("Preview is not supported for this source"),
    };

    let directory = tempfile::tempdir().context("Failed to create temporary preview directory")?;
    let root = run_yt_dlp_metadata(&target, directory.path(), control)?;
    let fallback_title = source.name(crate::i18n::Locale::default());
    let items = resolve_preview_items(root, &fallback_title, target.platform, control)?;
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

fn resolve_preview_items(
    root: YtDlpInfo,
    fallback_title: &str,
    platform: SourcePlatform,
    control: &TranscriptionControl,
) -> Result<Vec<PreviewItem>> {
    let has_live_web_entry = platform == SourcePlatform::Web
        && (root.is_live_or_upcoming()
            || root.entries.as_ref().is_some_and(|entries| {
                entries
                    .iter()
                    .flatten()
                    .any(YtDlpInfo::is_live_or_upcoming)
            }));
    if platform == SourcePlatform::Web && root.is_live_or_upcoming() {
        bail!(Text::WebLiveUnavailable);
    }
    let mut items = build_preview_items(root, fallback_title, platform, control)?;
    ensure!(!control.cancelled(), "Preview cancelled");
    if items.is_empty() {
        match platform {
            SourcePlatform::YouTube => bail!("No video metadata returned"),
            SourcePlatform::X => {
                return Err(
                    anyhow::anyhow!("X post contains no downloadable video").context(Text::XNoVideo),
                );
            }
            SourcePlatform::Web if has_live_web_entry => bail!(Text::WebLiveUnavailable),
            SourcePlatform::Web => bail!(Text::WebNoMedia),
        }
    }
    if platform == SourcePlatform::YouTube && items.len() > 1 {
        items.truncate(1);
    }
    Ok(items)
}

fn run_yt_dlp_metadata(
    target: &MetadataTarget,
    directory: &Path,
    control: &TranscriptionControl,
) -> Result<YtDlpInfo> {
    ensure!(!control.cancelled(), "Preview cancelled");
    let mut command = Tool::YtDlp.command()?;
    target.platform.configure_yt_dlp(&mut command)?;
    let metadata_path = directory.join("metadata.json");
    let stdout_file = File::create(&metadata_path).context("Failed to create preview output file")?;
    let mut error_log = ChildLog::new("yt-dlp", directory)?;
    command.args(["--ignore-config", "--no-plugin-dirs"]);
    match target.platform {
        SourcePlatform::YouTube => {
            command.arg("--no-playlist");
        }
        SourcePlatform::Web => {
            command.args([
                "--no-playlist",
                "--playlist-items",
                WEB_PREVIEW_RANGE,
                "--ignore-no-formats-error",
            ]);
        }
        SourcePlatform::X => {}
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
    let mut child = command.spawn().context("Failed to start yt-dlp")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let status = crate::child_process::wait_with_log(
        &mut child,
        &mut error_log,
        || control.cancelled(),
        |_| true,
    )?
    .context("Preview cancelled")?;
    if status.success() {
        return read_metadata(&metadata_path);
    }
    // A failed web playlist entry can leave usable metadata for other entries.
    if target.platform == SourcePlatform::Web
        && let Ok(root) = read_metadata(&metadata_path)
        && root.entries.as_ref().is_some_and(|entries| {
            entries
                .iter()
                .flatten()
                .any(YtDlpInfo::is_importable_web_item)
        })
    {
        return Ok(root);
    }
    let details = error_log.tail()?;
    if target.platform == SourcePlatform::X
        && let Some(reason) = classify_x_download_error(&details)
    {
        return Err(anyhow::anyhow!("Failed to load X preview: {details}").context(reason));
    }
    if target.platform == SourcePlatform::Web {
        return Err(anyhow::anyhow!("Failed to load media metadata: {details}")
            .context(classify_web_error(&details).unwrap_or(Text::WebPreviewFailed)));
    }
    bail!("Failed to load video metadata: {details}");
}

fn read_metadata(path: &Path) -> Result<YtDlpInfo> {
    let raw = match crate::import::read_file_bounded(path, MAX_METADATA_BYTES) {
        Ok(raw) => raw,
        Err(crate::import::BoundedReadError::Io(error)) => {
            return Err(error).context("Failed to read preview metadata");
        }
        Err(crate::import::BoundedReadError::TooLarge) => {
            bail!("Preview metadata exceeds maximum allowed size");
        }
    };
    serde_json::from_slice(&raw).context("Failed to parse media metadata")
}

fn build_preview_items(
    mut root: YtDlpInfo,
    fallback_title: &str,
    platform: SourcePlatform,
    control: &TranscriptionControl,
) -> Result<Vec<PreviewItem>> {
    let web = platform == SourcePlatform::Web;
    let entries = root
        .entries
        .take()
        .filter(|entries| web || !entries.is_empty());
    let parent_title = entries
        .as_ref()
        .and_then(|_| root.title.take().or_else(|| root.description.take()));
    let entries = entries.unwrap_or_else(|| vec![Some(root)]);
    let thumbnail_agent = build_thumbnail_agent();
    let mut items = Vec::with_capacity(entries.len());
    for (idx, entry) in entries.into_iter().enumerate() {
        ensure!(!control.cancelled(), "Preview cancelled");
        let Some(entry) = entry else { continue };
        if web && !entry.is_importable_web_item() {
            continue;
        }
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
        let position = (idx + 1) as u32;
        let index = if web {
            entry.playlist_index.unwrap_or(position)
        } else {
            position
        };
        let channel = entry.channel.as_deref().or(entry.uploader.as_deref());
        let chapters: Vec<String> = entry
            .chapters
            .iter()
            .filter_map(|chapter| chapter.title.as_deref().map(str::trim))
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .collect();
        let hints = TranscriptionHints::from_metadata(&MediaMetadata {
            title: entry.title.as_deref().or(Some(title.as_str())),
            channel,
            tags: &entry.tags,
            chapters: &chapters,
            description: entry.description.as_deref(),
            filename: None,
        });
        items.push(PreviewItem {
            index,
            media_id: entry.id,
            title,
            duration,
            thumbnail,
            detected_language,
            subtitles,
            hints,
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
    let mut out = String::with_capacity(text.len());
    for (index, word) in text.split_whitespace().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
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

fn has_multiple_base_languages(tracks: &[SubtitleTrack]) -> bool {
    let mut first_base: Option<String> = None;
    for base in tracks.iter().filter_map(|track| base_language(&track.lang)) {
        match &first_base {
            None => first_base = Some(base),
            Some(existing) if existing != &base => return true,
            Some(_) => {}
        }
    }
    false
}

fn has_orig_suffix(lang: &str) -> bool {
    lang.len() >= 5 && lang[lang.len() - 5..].eq_ignore_ascii_case("-orig")
}

fn detect_language_from_automatic_captions(
    captions: &BTreeMap<String, Vec<YtDlpCaption>>,
) -> Option<String> {
    // Auto-dubbed YouTube videos emit one `*-orig` caption track per dubbed audio language.
    // Only trust `*-orig` when it unambiguously points to a single base language.
    let mut orig_langs = HashSet::new();
    let mut untranslated = HashSet::new();
    for (key, formats) in captions {
        if formats.is_empty() || all_captions_translated(formats) {
            continue;
        }
        let Some(base) = base_language(key) else {
            continue;
        };
        if has_orig_suffix(key) {
            orig_langs.insert(base.clone());
        }
        untranslated.insert(base);
    }
    if orig_langs.len() == 1 {
        return orig_langs.into_iter().next();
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
        if is_original {
            return Some(base);
        }
        audio_langs.push((format.language_preference.unwrap_or(i64::MIN), base));
    }
    let unique: HashSet<&str> = audio_langs.iter().map(|(_, lang)| lang.as_str()).collect();
    if unique.len() == 1 {
        return audio_langs.into_iter().next().map(|(_, lang)| lang);
    }
    audio_langs
        .into_iter()
        .max_by_key(|(pref, _)| *pref)
        .filter(|(pref, _)| *pref > 0)
        .map(|(_, lang)| lang)
}

fn extract_eligible_subtitles(
    info: &YtDlpInfo,
    detected_language: Option<&str>,
    platform: SourcePlatform,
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
    } else if matches!(platform, SourcePlatform::YouTube | SourcePlatform::Web)
        && has_multiple_base_languages(&candidates)
    {
        return Vec::new();
    }

    candidates.sort_by(|left, right| {
        let left_orig = has_orig_suffix(&left.lang);
        let right_orig = has_orig_suffix(&right.lang);
        right_orig
            .cmp(&left_orig)
            .then_with(|| left.lang.len().cmp(&right.lang.len()))
            .then_with(|| left.lang.cmp(&right.lang))
    });
    candidates
}

fn is_usable_manual_subtitle(key: &str, formats: &[YtDlpCaption]) -> bool {
    if !is_valid_subtitle_lang_tag(key) || formats.is_empty() {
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

fn is_valid_subtitle_lang_tag(tag: &str) -> bool {
    let trimmed = tag.trim();
    if trimmed.is_empty()
        || trimmed.len() > 32
        || trimmed.eq_ignore_ascii_case("live_chat")
        || trimmed.eq_ignore_ascii_case("all")
    {
        return false;
    }
    if !trimmed.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
    }) {
        return false;
    }
    if !trimmed.as_bytes()[0].is_ascii_alphabetic() {
        return false;
    }
    base_language(trimmed).is_some()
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

fn base_language(tag: &str) -> Option<String> {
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
            if !is_safe_public_thumbnail_url(url) {
                return None;
            }
            let width = thumb.width.unwrap_or(0);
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
            .filter(|url| is_safe_public_thumbnail_url(url))
            .map(str::to_owned)
    })
}

fn parse_safe_public_thumbnail_url(raw: &str) -> Option<Url> {
    let url = super::parse_http_url(raw).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    let host = url.host()?;
    let allowed = match host {
        url::Host::Ipv4(ip) => is_public_ip(std::net::IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => is_public_ip(std::net::IpAddr::V6(ip)),
        url::Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            !lower.is_empty()
                && lower != "localhost"
                && !lower.ends_with(".localhost")
                && !lower.ends_with(".local")
                && !lower.ends_with(".internal")
                && lower.contains('.')
        }
    };
    allowed.then_some(url)
}

fn is_safe_public_thumbnail_url(raw: &str) -> bool {
    parse_safe_public_thumbnail_url(raw).is_some()
}

fn is_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_this_network = octets[0] == 0;
            let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
            let is_ietf_protocol = octets[0] == 192 && octets[1] == 0 && octets[2] == 0;
            let is_benchmark = octets[0] == 198 && (octets[1] == 18 || octets[1] == 19);
            let is_reserved = octets[0] >= 240;
            !v4.is_private()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_broadcast()
                && !v4.is_documentation()
                && !v4.is_unspecified()
                && !v4.is_multicast()
                && !is_this_network
                && !is_cgnat
                && !is_ietf_protocol
                && !is_benchmark
                && !is_reserved
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ip(std::net::IpAddr::V4(mapped));
            }
            let segments = v6.segments();
            let is_ipv4_compatible = segments[0..6] == [0; 6];
            let is_nat64 = segments[0] == 0x0064
                && segments[1] == 0xff9b
                && (segments[2..6] == [0; 4] || segments[2] == 1);
            let is_discard = segments[0] == 0x0100 && segments[1..4] == [0; 3];
            let is_documentation = segments[0] == 0x2001 && segments[1] == 0x0db8;
            let is_unique_local = (segments[0] & 0xfe00) == 0xfc00;
            let is_unicast_link_local = (segments[0] & 0xffc0) == 0xfe80;
            let is_site_local = (segments[0] & 0xffc0) == 0xfec0;
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !is_ipv4_compatible
                && !is_nat64
                && !is_discard
                && !is_documentation
                && !is_unique_local
                && !is_unicast_link_local
                && !is_site_local
        }
    }
}

#[derive(Debug)]
struct PublicIpResolver;

impl PublicIpResolver {
    #[cfg(test)]
    fn resolve_netloc(netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        let addrs: Vec<std::net::SocketAddr> =
            std::net::ToSocketAddrs::to_socket_addrs(netloc)?.collect();
        Self::ensure_all_public(&addrs)?;
        Ok(addrs)
    }

    fn ensure_all_public(addrs: &[std::net::SocketAddr]) -> std::io::Result<()> {
        if addrs.is_empty() || !addrs.iter().all(|addr| is_public_ip(addr.ip())) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "blocked non-public thumbnail address",
            ));
        }
        Ok(())
    }
}

impl ureq::unversioned::resolver::Resolver for PublicIpResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> std::result::Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let addrs = ureq::unversioned::resolver::DefaultResolver::default()
            .resolve(uri, config, timeout)?;
        Self::ensure_all_public(&addrs).map_err(ureq::Error::Io)?;
        Ok(addrs)
    }
}

fn build_thumbnail_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .tls_config(crate::mirror::tls_config())
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build();
    ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::default(),
        PublicIpResolver,
    )
}

fn fetch_thumbnail(
    agent: &ureq::Agent,
    url: &str,
    control: &TranscriptionControl,
) -> Option<PreviewThumbnail> {
    const MAX_REDIRECTS: usize = 3;
    let mut current = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        if control.cancelled() {
            return None;
        }
        let parsed = parse_safe_public_thumbnail_url(&current)?;
        let host = parsed.host_str().unwrap_or("unknown").to_owned();
        let response = match agent.get(&current).call() {
            Ok(response) => response,
            Err(error) => {
                log::debug!(target: "Import", "Skipped thumbnail download ({host}): {error}");
                return None;
            }
        };
        if (300..400).contains(&response.status().as_u16()) {
            let location = crate::mirror::header_str(&response, "location")?;
            let next = parsed.join(location).ok()?;
            current = next.into();
            continue;
        }
        let mut bytes = Vec::new();
        if let Err(error) = response
            .into_body()
            .into_reader()
            .take(MAX_THUMBNAIL_BYTES + 1)
            .read_to_end(&mut bytes)
        {
            log::debug!(target: "Import", "Failed to read thumbnail ({host}): {error}");
            return None;
        }
        if bytes.len() as u64 > MAX_THUMBNAIL_BYTES {
            log::debug!(target: "Import", "Thumbnail exceeds size limit; skipped ({host})");
            return None;
        }
        let format = detect_thumbnail_format(&bytes)?;
        return Some(PreviewThumbnail { format, bytes });
    }
    None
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

    #[test]
    fn web_preview_skips_non_media_entries_and_preserves_download_positions() {
        let root = serde_json::from_str(
            r#"{
            "title": "Carousel",
            "thumbnails": null,
            "formats": null,
            "subtitles": null,
            "automatic_captions": null,
            "entries": [
                null,
                {"id": "photo", "formats": null, "thumbnails": null, "subtitles": null},
                {"id": "video", "formats": [{"url": "https://example.com/video.mp4"}]},
                {"id": "audio", "playlist_index": 7,
                 "formats": [{"url": "https://example.com/audio.m4a", "vcodec": "none"}]},
                {"id": "storyboard", "formats": [{"url": "https://example.com/storyboard",
                                                     "ext": "mhtml", "vcodec": "images"}]}
            ]
        }"#,
        )
        .unwrap();
        let items = build_preview_items(
            root,
            "Web",
            SourcePlatform::Web,
            &TranscriptionControl::default(),
        )
        .unwrap();
        let selections: Vec<_> = items
            .iter()
            .map(|entry| (entry.index, entry.media_id.as_deref()))
            .collect();
        assert_eq!(selections, [(3, Some("video")), (7, Some("audio"))]);
    }

    #[test]
    fn web_preview_reports_live_unavailable_for_is_live_and_all_live_playlists() {
        let live_flag: YtDlpInfo = serde_json::from_str(
            r#"{"id": "live1", "is_live": true, "formats": [{"url": "https://example.com/live.m3u8"}]}"#,
        )
        .unwrap();
        let error = resolve_preview_items(
            live_flag,
            "Web",
            SourcePlatform::Web,
            &TranscriptionControl::default(),
        )
        .err()
        .unwrap();
        assert_eq!(error.downcast_ref::<Text>(), Some(&Text::WebLiveUnavailable));

        let live_playlist: YtDlpInfo = serde_json::from_str(
            r#"{
                "title": "Live Channel",
                "entries": [
                    {"id": "stream", "live_status": "is_live",
                     "formats": [{"url": "https://example.com/live.m3u8"}]}
                ]
            }"#,
        )
        .unwrap();
        let error = resolve_preview_items(
            live_playlist,
            "Web",
            SourcePlatform::Web,
            &TranscriptionControl::default(),
        )
        .err()
        .unwrap();
        assert_eq!(error.downcast_ref::<Text>(), Some(&Text::WebLiveUnavailable));
    }

    #[test]
    fn x_preview_keeps_video_numbers_in_response_order() {
        let root = serde_json::from_str(
            r#"{"entries": [{"playlist_index": 7}, {"playlist_index": 9}]}"#,
        )
        .unwrap();
        let items = build_preview_items(root, "X", SourcePlatform::X, &TranscriptionControl::default())
            .unwrap();
        assert_eq!(items.iter().map(|entry| entry.index).collect::<Vec<_>>(), [1, 2]);
    }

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
    fn ignores_ambiguous_multi_dub_orig_captions_and_uses_video_language() {
        let mut info = YtDlpInfo {
            language: Some("en-US".into()),
            ..Default::default()
        };
        for lang in ["de-orig", "en-orig", "es-orig", "fr-orig"] {
            info.automatic_captions.insert(
                lang.into(),
                vec![caption(
                    "vtt",
                    &format!("https://www.youtube.com/api/timedtext?lang={lang}&kind=asr"),
                    None,
                )],
            );
        }
        assert_eq!(detect_original_language(&info).as_deref(), Some("en"));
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
            extract_eligible_subtitles(&info, detected.as_deref(), SourcePlatform::YouTube);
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
            extract_eligible_subtitles(&info, detected.as_deref(), SourcePlatform::YouTube)
                .is_empty()
        );
    }

    #[test]
    fn rejects_ambiguous_multi_language_subtitles_on_web_without_detected_language() {
        let mut multi = YtDlpInfo::default();
        multi.subtitles.insert(
            "en".into(),
            vec![caption("vtt", "https://example.com/en.vtt", Some("English"))],
        );
        multi.subtitles.insert(
            "fr".into(),
            vec![caption("vtt", "https://example.com/fr.vtt", Some("French"))],
        );
        assert!(extract_eligible_subtitles(&multi, None, SourcePlatform::Web).is_empty());

        let mut single = YtDlpInfo::default();
        single.subtitles.insert(
            "en".into(),
            vec![caption("vtt", "https://example.com/en.vtt", Some("English"))],
        );
        assert_eq!(
            extract_eligible_subtitles(&single, None, SourcePlatform::Web),
            vec![SubtitleTrack {
                lang: "en".into(),
                name: Some("English".into()),
            }]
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

    #[test]
    fn builds_transcription_hints_from_yt_dlp_metadata() {
        let root = YtDlpInfo {
            title: Some("SNL: Kate McKinnon Makes Surprise Return With Bowen Yang".into()),
            channel: Some("Entertainment Tonight".into()),
            description: Some(
                "Kate McKinnon and Bowen Yang make surprise returns to 'Saturday Night Live,' \
                to grill Bowen as Nvidia CEO Jensen Huang, breaking Darrell Hammond's record."
                    .into(),
            ),
            tags: vec!["SNL".into(), "news".into()],
            ..Default::default()
        };
        let items = build_preview_items(
            root,
            "fallback",
            SourcePlatform::YouTube,
            &TranscriptionControl::default(),
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        let hints = &items[0].hints;
        assert!(hints.terms.contains(&"Nvidia".to_owned()));
        assert!(hints.terms.contains(&"Jensen Huang".to_owned()));
        assert!(hints.terms.contains(&"Darrell Hammond".to_owned()));
    }

    #[test]
    fn rejects_private_loopback_metadata_thumbnail_urls_and_invalid_subtitle_lang_keys() {
        for blocked in [
            "http://i.ytimg.com/vi/abc/hqdefault.jpg",
            "https://127.0.0.1/thumb.jpg",
            "https://localhost/thumb.jpg",
            "https://sub.localhost/thumb.jpg",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.5/thumb.jpg",
            "https://192.168.1.1/thumb.jpg",
            "https://[::1]/thumb.jpg",
            "https://[::ffff:127.0.0.1]/thumb.jpg",
            "https://printer.local/thumb.jpg",
        ] {
            assert!(
                !is_safe_public_thumbnail_url(blocked),
                "expected thumbnail URL to be blocked: {blocked}"
            );
        }
        assert!(is_safe_public_thumbnail_url(
            "https://i.ytimg.com/vi/abc/hqdefault.jpg"
        ));

        let mut info = YtDlpInfo::default();
        for bad_lang in ["all", "-en", "en-x,all", "en-(a+)+$", "123"] {
            info.subtitles.insert(
                bad_lang.into(),
                vec![caption("vtt", "https://example.com/sub.vtt", None)],
            );
        }
        info.subtitles.insert(
            "en-US".into(),
            vec![caption("vtt", "https://example.com/en.vtt", Some("English"))],
        );

        let tracks_no_detect = extract_eligible_subtitles(&info, None, SourcePlatform::Web);
        assert_eq!(
            tracks_no_detect
                .iter()
                .map(|track| track.lang.as_str())
                .collect::<Vec<_>>(),
            vec!["en-US"]
        );
        let tracks_en = extract_eligible_subtitles(&info, Some("en"), SourcePlatform::Web);
        assert_eq!(
            tracks_en
                .iter()
                .map(|track| track.lang.as_str())
                .collect::<Vec<_>>(),
            vec!["en-US"]
        );
    }

    #[test]
    fn public_ip_resolver_blocks_special_use_ranges_and_allows_public_ips() {
        for blocked in [
            "0.1.2.3",
            "192.0.0.1",
            "240.0.0.1",
            "64:ff9b::127.0.0.1",
            "64:ff9b:1::1",
            "::127.0.0.1",
            "100::1",
            "2001:db8::1",
            "fec0::1",
        ] {
            let ip: std::net::IpAddr = blocked.parse().unwrap();
            assert!(!is_public_ip(ip), "expected non-public IP to be blocked: {blocked}");
        }
        for allowed in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            let ip: std::net::IpAddr = allowed.parse().unwrap();
            assert!(is_public_ip(ip), "expected public IP to be allowed: {allowed}");
        }

        let err = PublicIpResolver::resolve_netloc("127.0.0.1:443").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        let ok = PublicIpResolver::resolve_netloc("1.1.1.1:443").unwrap();
        assert_eq!(ok.len(), 1);

        let agent = build_thumbnail_agent();
        assert!(agent.config().proxy().is_none());
        let err = agent.get("http://127.0.0.1:9/thumb.jpg").call().unwrap_err();
        assert!(
            matches!(err, ureq::Error::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::PermissionDenied),
            "expected PublicIpResolver PermissionDenied, got {err:?}"
        );
    }
}
