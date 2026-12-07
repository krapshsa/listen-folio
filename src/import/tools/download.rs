use super::{Tool, ToolProgress};
use crate::app_dirs;
use anyhow::{Context, Result, ensure};
use async_zip::base::read::seek::ZipFileReader;
use futures_lite::io::{AsyncReadExt, BufReader as AsyncBufReader};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::Path,
    time::{Duration, Instant},
};

const USER_AGENT: &str = "ListenFolio";
const YT_DLP_BASE_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const FFMPEG_ZIP_URL: &str = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";
const FFMPEG_SHA_URL: &str =
    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip.sha256";
const FFMPEG_VERSION_URL: &str = "https://www.gyan.dev/ffmpeg/builds/release-version";
const QUICKJS_RELEASE_API: &str =
    "https://api.github.com/repos/quickjs-ng/quickjs/releases/latest";
const QUICKJS_ASSET_NAME: &str = "qjs-windows-x86_64.exe";
const QUICKJS_DOWNLOAD_PREFIX: &str =
    "https://github.com/quickjs-ng/quickjs/releases/download/";
const MAX_YT_DLP_BYTES: u64 = 128 * 1024 * 1024;
const MAX_FFMPEG_BYTES: u64 = 512 * 1024 * 1024;
const MAX_QUICKJS_BYTES: u64 = 32 * 1024 * 1024;

struct DownloadSpec<'a> {
    url: &'a str,
    expected_sha: &'a str,
    byte_limit: u64,
}

#[derive(Deserialize)]
struct GitHubRelease {
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

pub(super) fn has_update(tool: Tool, installed: &Path) -> Result<bool> {
    if !cfg!(target_arch = "x86_64") {
        return Ok(false);
    }
    let agent = update_check_agent();
    match tool {
        Tool::YtDlp => {
            let remote_sha = fetch_yt_dlp_sha256(&agent)?;
            let local_sha = sha256_file(installed)?;
            Ok(!local_sha.eq_ignore_ascii_case(&remote_sha))
        }
        Tool::QuickJs => {
            let body = fetch_github_json(&agent, QUICKJS_RELEASE_API)
                .context("無法取得 QuickJS 最新版本資訊")?;
            let (_, remote_sha) = parse_quickjs_release(&body)?;
            let local_sha = sha256_file(installed)?;
            Ok(!local_sha.eq_ignore_ascii_case(&remote_sha))
        }
        Tool::Ffmpeg => {
            let remote_text = fetch_text_with(&agent, FFMPEG_VERSION_URL)
                .context("無法取得 FFmpeg 最新版本資訊")?;
            let remote = parse_remote_release_version(&remote_text)
                .context("FFmpeg 版本資訊格式無效")?;
            let Some(local) = super::ffmpeg_release_version(installed)? else {
                return Ok(false);
            };
            Ok(local != remote)
        }
    }
}

pub(super) fn install(tool: Tool, mut progress: impl FnMut(ToolProgress)) -> Result<()> {
    ensure!(
        cfg!(target_arch = "x86_64"),
        "此平台尚未支援自動下載 {}",
        tool.label()
    );
    let tools_dir = app_dirs::tools_dir()?;
    fs::create_dir_all(&tools_dir)
        .with_context(|| format!("無法建立 {}", tools_dir.display()))?;
    let staging = tempfile::tempdir_in(&tools_dir).context("無法建立工具暫存目錄")?;
    let staged_exe = staging.path().join(tool.executable());

    match tool {
        Tool::YtDlp => download_yt_dlp(&staged_exe, &mut progress)?,
        Tool::Ffmpeg => download_ffmpeg(staging.path(), &staged_exe, &mut progress)?,
        Tool::QuickJs => download_quickjs(&staged_exe, &mut progress)?,
    }

    tool.probe(&staged_exe)
        .with_context(|| format!("下載的 {} 無法正常執行", tool.label()))?;

    let target = tools_dir.join(tool.executable());
    fs::rename(&staged_exe, &target)
        .with_context(|| format!("無法安裝至 {}", target.display()))?;
    Ok(())
}

fn fetch_yt_dlp_sha256(agent: &ureq::Agent) -> Result<String> {
    let checksums = fetch_text_with(agent, &format!("{YT_DLP_BASE_URL}/SHA2-256SUMS"))
        .context("無法取得 yt-dlp SHA-256 校驗資訊")?;
    parse_sha256_for_file(&checksums, "yt-dlp.exe")
        .context("SHA2-256SUMS 缺少 yt-dlp.exe 的校驗值")
        .map(str::to_owned)
}

fn download_yt_dlp(destination: &Path, progress: &mut impl FnMut(ToolProgress)) -> Result<()> {
    let expected_sha = fetch_yt_dlp_sha256(&http_agent())?;

    let url = format!("{YT_DLP_BASE_URL}/yt-dlp.exe");
    log::info!(target: "匯入檢查", "正在下載 yt-dlp：{url}");
    download_binary(
        DownloadSpec {
            url: &url,
            expected_sha: &expected_sha,
            byte_limit: MAX_YT_DLP_BYTES,
        },
        destination,
        progress,
    )
    .context("下載 yt-dlp 失敗")
}

fn download_quickjs(destination: &Path, progress: &mut impl FnMut(ToolProgress)) -> Result<()> {
    let body = fetch_github_json(&http_agent(), QUICKJS_RELEASE_API)
        .context("無法取得 QuickJS 最新版本資訊")?;
    let (url, expected_sha) = parse_quickjs_release(&body)?;

    log::info!(target: "匯入檢查", "正在下載 QuickJS：{url}");
    download_binary(
        DownloadSpec {
            url: &url,
            expected_sha: &expected_sha,
            byte_limit: MAX_QUICKJS_BYTES,
        },
        destination,
        progress,
    )
    .context("下載 QuickJS 失敗")
}

fn download_binary(
    spec: DownloadSpec<'_>,
    destination: &Path,
    progress: &mut impl FnMut(ToolProgress),
) -> Result<()> {
    let mut output = File::create(destination).context("無法建立工具暫存檔")?;
    stream_verified(spec, &mut output, progress)?;
    output.sync_all().context("無法寫入工具暫存檔")?;
    progress(ToolProgress::Installing);
    Ok(())
}

fn download_ffmpeg(
    staging_dir: &Path,
    destination: &Path,
    progress: &mut impl FnMut(ToolProgress),
) -> Result<()> {
    let sha_text = fetch_text(FFMPEG_SHA_URL).context("無法取得 FFmpeg SHA-256 校驗資訊")?;
    let expected_sha = parse_single_sha256(&sha_text).context("FFmpeg SHA-256 格式無效")?;

    log::info!(target: "匯入檢查", "正在下載 FFmpeg：{FFMPEG_ZIP_URL}");
    let mut archive = tempfile::tempfile_in(staging_dir).context("無法建立 FFmpeg 暫存壓縮檔")?;
    stream_verified(
        DownloadSpec {
            url: FFMPEG_ZIP_URL,
            expected_sha,
            byte_limit: MAX_FFMPEG_BYTES,
        },
        &mut archive,
        progress,
    )
    .context("下載 FFmpeg 失敗")?;
    archive.rewind()?;

    progress(ToolProgress::Installing);
    futures_lite::future::block_on(extract_ffmpeg_binary(archive, destination))
        .context("解壓縮 FFmpeg 失敗")
}

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(USER_AGENT)
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(30))
        .build()
}

fn update_check_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(USER_AGENT)
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(12))
        .build()
}

fn fetch_text(url: &str) -> Result<String> {
    fetch_text_with(&http_agent(), url)
}

fn fetch_text_with(agent: &ureq::Agent, url: &str) -> Result<String> {
    let response = agent.get(url).call()?;
    let mut text = String::new();
    response
        .into_reader()
        .take(256 * 1024)
        .read_to_string(&mut text)?;
    Ok(text)
}

fn fetch_github_json(agent: &ureq::Agent, url: &str) -> Result<String> {
    let response = agent
        .get(url)
        .set("Accept", "application/vnd.github+json")
        .call()?;
    let mut body = String::new();
    response
        .into_reader()
        .take(512 * 1024)
        .read_to_string(&mut body)?;
    Ok(body)
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("無法開啟 {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let count = file.read(&mut buffer).context("無法讀取工具檔案")?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn parse_remote_release_version(content: &str) -> Option<&str> {
    let version = content.trim().trim_start_matches(['v', 'V']);
    super::is_release_version(version).then_some(version)
}

fn stream_verified(
    spec: DownloadSpec<'_>,
    output: &mut File,
    progress: &mut impl FnMut(ToolProgress),
) -> Result<()> {
    let response = http_agent()
        .get(spec.url)
        .call()
        .context("無法連線下載檔案")?;
    let total = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&size| size > 0);
    if let Some(size) = total {
        ensure!(size <= spec.byte_limit, "遠端檔案大小超出預期上限");
    }
    progress(ToolProgress::Downloading {
        downloaded: 0,
        total,
    });

    let (downloaded, digest) = copy_and_hash(
        response.into_reader(),
        output,
        spec.byte_limit,
        |downloaded| progress(ToolProgress::Downloading { downloaded, total }),
    )?;
    ensure!(downloaded > 0, "下載的檔案為空");
    if let Some(expected_len) = total {
        ensure!(downloaded == expected_len, "下載檔案不完整");
    }
    ensure!(
        digest.eq_ignore_ascii_case(spec.expected_sha),
        "下載檔案 SHA-256 校驗失敗"
    );
    progress(ToolProgress::Downloading {
        downloaded,
        total: total.or(Some(downloaded)),
    });
    Ok(())
}

fn copy_and_hash(
    mut reader: impl Read,
    output: &mut File,
    byte_limit: u64,
    mut on_bytes: impl FnMut(u64),
) -> Result<(u64, String)> {
    let mut hash = Sha256::new();
    let mut downloaded = 0u64;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut last_update = Instant::now();
    loop {
        let count = reader.read(&mut buffer).context("下載讀取中斷")?;
        if count == 0 {
            break;
        }
        downloaded += count as u64;
        ensure!(downloaded <= byte_limit, "下載檔案大小超出預期上限");
        output
            .write_all(&buffer[..count])
            .context("無法寫入暫存檔，請確認磁碟空間")?;
        hash.update(&buffer[..count]);
        if last_update.elapsed() >= Duration::from_millis(120) {
            on_bytes(downloaded);
            last_update = Instant::now();
        }
    }
    Ok((downloaded, format!("{:x}", hash.finalize())))
}

async fn extract_ffmpeg_binary(archive: File, destination: &Path) -> Result<()> {
    let reader = AsyncBufReader::new(async_fs::File::from(archive));
    let mut zip = ZipFileReader::new(reader).await?;
    let (index, uncompressed_size) = zip
        .file()
        .entries()
        .iter()
        .enumerate()
        .find_map(|(index, entry)| {
            let name = entry.filename().as_str().ok()?;
            is_ffmpeg_zip_entry(name).then_some((index, entry.uncompressed_size()))
        })
        .context("FFmpeg 壓縮檔中找不到 bin/ffmpeg.exe")?;

    ensure!(
        uncompressed_size > 0 && uncompressed_size <= MAX_FFMPEG_BYTES,
        "FFmpeg 執行檔大小異常"
    );
    let mut output = async_fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .await?;
    let stream = zip.reader_without_entry(index).await?;
    let written = futures_lite::io::copy(stream.take(uncompressed_size + 1), &mut output).await?;
    ensure!(written == uncompressed_size, "FFmpeg 解壓後大小不符");
    Ok(())
}

fn is_ffmpeg_zip_entry(name: &str) -> bool {
    let mut parts = name.rsplit(['/', '\\']);
    matches!(
        (parts.next(), parts.next()),
        (Some(file), Some(dir))
            if file.eq_ignore_ascii_case("ffmpeg.exe") && dir.eq_ignore_ascii_case("bin")
    )
}

fn parse_quickjs_release(json: &str) -> Result<(String, String)> {
    let release: GitHubRelease =
        serde_json::from_str(json).context("QuickJS 版本資訊 JSON 格式無效")?;
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == QUICKJS_ASSET_NAME)
        .context("QuickJS 最新版本缺少 Windows x64 執行檔")?;
    ensure!(
        asset.browser_download_url.starts_with(QUICKJS_DOWNLOAD_PREFIX),
        "QuickJS 下載網址不在預期的官方來源"
    );
    let digest = asset
        .digest
        .as_deref()
        .and_then(|value| value.strip_prefix("sha256:"))
        .filter(|sha| is_sha256_hex(sha))
        .context("QuickJS 最新版本缺少有效的 SHA-256 校驗值")?
        .to_owned();
    Ok((asset.browser_download_url, digest))
}

fn parse_single_sha256(content: &str) -> Option<&str> {
    let digest = content.split_whitespace().next()?;
    is_sha256_hex(digest).then_some(digest)
}

fn parse_sha256_for_file<'a>(content: &'a str, target_name: &str) -> Option<&'a str> {
    content.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let digest = parts.next()?;
        let name = parts
            .next()?
            .trim_start_matches('*')
            .trim_start_matches("./");
        (is_sha256_hex(digest) && name.eq_ignore_ascii_case(target_name)).then_some(digest)
    })
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yt_dlp_sha256_entry_from_checksums_file() {
        let sha = "a".repeat(64);
        let other = "b".repeat(64);
        let body = format!("{other}  yt-dlp_linux\n{sha}  yt-dlp.exe\n");
        assert_eq!(
            parse_sha256_for_file(&body, "yt-dlp.exe"),
            Some(sha.as_str())
        );
    }

    #[test]
    fn parses_binary_mode_sha256_entry() {
        let sha = "0123456789abcdef".repeat(4);
        let body = format!("{sha} *./yt-dlp.exe\n");
        assert_eq!(
            parse_sha256_for_file(&body, "yt-dlp.exe"),
            Some(sha.as_str())
        );
    }

    #[test]
    fn rejects_invalid_single_sha256() {
        assert_eq!(parse_single_sha256("not-a-hash"), None);
        let valid = "f".repeat(64);
        assert_eq!(
            parse_single_sha256(&format!("  {valid}\n")),
            Some(valid.as_str())
        );
    }

    #[test]
    fn matches_ffmpeg_binary_inside_versioned_zip() {
        assert!(is_ffmpeg_zip_entry(
            "ffmpeg-7.1.1-essentials_build/bin/ffmpeg.exe"
        ));
        assert!(is_ffmpeg_zip_entry("bin/ffmpeg.exe"));
        assert!(!is_ffmpeg_zip_entry("evilbin/ffmpeg.exe"));
        assert!(!is_ffmpeg_zip_entry(
            "ffmpeg-7.1.1-essentials_build/bin/ffprobe.exe"
        ));
    }

    #[test]
    fn parses_quickjs_release_asset_and_sha256_digest() {
        let sha = "2aeabf0092c3262d6b2609824418f7dd7ed1f1df939f73b2b15645230cac0d77";
        let url = "https://github.com/quickjs-ng/quickjs/releases/download/v0.17.0/qjs-windows-x86_64.exe";
        let json = format!(
            r#"{{"assets":[{{"name":"qjs-windows-x86_64.exe","browser_download_url":"{url}","digest":"sha256:{sha}"}}]}}"#
        );
        let (parsed_url, parsed_sha) = parse_quickjs_release(&json).unwrap();
        assert_eq!(parsed_url, url);
        assert_eq!(parsed_sha, sha);
    }

    #[test]
    fn validates_remote_release_version_and_hashes_local_files() {
        assert_eq!(parse_remote_release_version(" 9.1 \n"), Some("9.1"));
        assert_eq!(parse_remote_release_version("v7.1.1"), Some("7.1.1"));
        assert_eq!(parse_remote_release_version("<html>error</html>"), None);

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.bin");
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(
            sha256_file(&file).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn rejects_quickjs_asset_from_unexpected_host() {
        let sha = "a".repeat(64);
        let json = format!(
            r#"{{"assets":[{{"name":"qjs-windows-x86_64.exe","browser_download_url":"https://evil.example/qjs.exe","digest":"sha256:{sha}"}}]}}"#
        );
        assert!(parse_quickjs_release(&json).is_err());
    }
}
