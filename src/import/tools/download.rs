use super::{Tool, ToolProgress};
use crate::{
    app_dirs,
    mirror::{self, VerifiedBoundedDownload},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sevenz_rust2::{Archive, BlockDecoder, Password};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Seek},
    path::Path,
    time::Duration,
};

const YT_DLP_BASE_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const FFMPEG_RELEASE_API: &str =
    "https://api.github.com/repos/GyanD/codexffmpeg/releases/latest";
const FFMPEG_ASSET_PREFIX: &str = "ffmpeg-";
const FFMPEG_ASSET_SUFFIX: &str = "-essentials_build.7z";
const FFMPEG_DOWNLOAD_PREFIX: &str =
    "https://github.com/GyanD/codexffmpeg/releases/download/";
const QUICKJS_RELEASE_API: &str =
    "https://api.github.com/repos/quickjs-ng/quickjs/releases/latest";
const QUICKJS_ASSET_NAME: &str = "qjs-windows-x86_64.exe";
const QUICKJS_DOWNLOAD_PREFIX: &str =
    "https://github.com/quickjs-ng/quickjs/releases/download/";
const MAX_YT_DLP_BYTES: u64 = 128 * 1024 * 1024;
const MAX_FFMPEG_BYTES: u64 = 512 * 1024 * 1024;
const MAX_FFMPEG_DECODER_MEM_KB: usize = 512 * 1024;
const MAX_QUICKJS_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: Option<String>,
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
            let local_sha = mirror::sha256_file(installed)?;
            Ok(!local_sha.eq_ignore_ascii_case(&remote_sha))
        }
        Tool::QuickJs => {
            let body = fetch_github_json(&agent, QUICKJS_RELEASE_API)
                .context("Failed to fetch latest QuickJS release info")?;
            let (_, remote_sha) = parse_quickjs_release(&body)?;
            let local_sha = mirror::sha256_file(installed)?;
            Ok(!local_sha.eq_ignore_ascii_case(&remote_sha))
        }
        Tool::Ffmpeg => {
            let body = fetch_github_json(&agent, FFMPEG_RELEASE_API)
                .context("Failed to fetch latest FFmpeg release info")?;
            let remote = parse_ffmpeg_release_version(&body)?;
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
        "Automatic download of {} is not supported on this platform",
        tool.label()
    );
    let tools_dir = app_dirs::tools_dir()?;
    fs::create_dir_all(&tools_dir)
        .with_context(|| format!("Failed to create {}", tools_dir.display()))?;
    let staging =
        tempfile::tempdir_in(&tools_dir).context("Failed to create temporary tools staging directory")?;
    let staged_exe = staging.path().join(tool.executable());

    match tool {
        Tool::YtDlp => download_yt_dlp(&staged_exe, &mut progress)?,
        Tool::Ffmpeg => download_ffmpeg(staging.path(), &staged_exe, &mut progress)?,
        Tool::QuickJs => download_quickjs(&staged_exe, &mut progress)?,
    }

    tool.probe(&staged_exe)
        .with_context(|| format!("Downloaded {} failed verification", tool.label()))?;

    let target = tools_dir.join(tool.executable());
    fs::rename(&staged_exe, &target)
        .with_context(|| format!("Failed to install to {}", target.display()))?;
    Ok(())
}

fn fetch_yt_dlp_sha256(agent: &ureq::Agent) -> Result<String> {
    let checksums = fetch_text_with(agent, &format!("{YT_DLP_BASE_URL}/SHA2-256SUMS"))
        .context("Failed to fetch yt-dlp SHA-256 checksums")?;
    parse_sha256_for_file(&checksums, "yt-dlp.exe")
        .context("SHA2-256SUMS is missing checksum for yt-dlp.exe")
        .map(str::to_owned)
}

fn download_yt_dlp(destination: &Path, progress: &mut impl FnMut(ToolProgress)) -> Result<()> {
    let expected_sha = fetch_yt_dlp_sha256(&http_agent())?;

    let url = format!("{YT_DLP_BASE_URL}/yt-dlp.exe");
    log::info!(target: "Tools", "Downloading yt-dlp: {url}");
    download_binary(
        VerifiedBoundedDownload {
            url: &url,
            byte_limit: MAX_YT_DLP_BYTES,
            expected_sha256: &expected_sha,
            log_target: "Tools",
        },
        destination,
        progress,
    )
    .context("Failed to download yt-dlp")
}

fn download_quickjs(destination: &Path, progress: &mut impl FnMut(ToolProgress)) -> Result<()> {
    let body = fetch_github_json(&http_agent(), QUICKJS_RELEASE_API)
        .context("Failed to fetch latest QuickJS release info")?;
    let (url, expected_sha) = parse_quickjs_release(&body)?;

    log::info!(target: "Tools", "Downloading QuickJS: {url}");
    download_binary(
        VerifiedBoundedDownload {
            url: &url,
            byte_limit: MAX_QUICKJS_BYTES,
            expected_sha256: &expected_sha,
            log_target: "Tools",
        },
        destination,
        progress,
    )
    .context("Failed to download QuickJS")
}

fn download_binary(
    spec: VerifiedBoundedDownload<'_>,
    destination: &Path,
    progress: &mut impl FnMut(ToolProgress),
) -> Result<()> {
    let mut output = File::create(destination).context("Failed to create temporary tool file")?;
    mirror::download_verified_bounded(spec, &mut output, &mut |downloaded, total| {
        progress(ToolProgress::Downloading { downloaded, total });
    })?;
    output.sync_all().context("Failed to sync temporary tool file")?;
    progress(ToolProgress::Installing);
    Ok(())
}

fn download_ffmpeg(
    staging_dir: &Path,
    destination: &Path,
    progress: &mut impl FnMut(ToolProgress),
) -> Result<()> {
    let body = fetch_github_json(&http_agent(), FFMPEG_RELEASE_API)
        .context("Failed to fetch latest FFmpeg release info")?;
    let (url, expected_sha) = parse_ffmpeg_release(&body)?;

    log::info!(target: "Tools", "Downloading FFmpeg: {url}");
    let mut archive =
        tempfile::tempfile_in(staging_dir).context("Failed to create temporary FFmpeg archive")?;
    mirror::download_verified_bounded(
        VerifiedBoundedDownload {
            url: &url,
            byte_limit: MAX_FFMPEG_BYTES,
            expected_sha256: &expected_sha,
            log_target: "Tools",
        },
        &mut archive,
        &mut |downloaded, total| {
            progress(ToolProgress::Downloading { downloaded, total });
        },
    )
    .context("Failed to download FFmpeg")?;
    archive.rewind()?;

    progress(ToolProgress::Installing);
    extract_ffmpeg_binary(archive, destination).context("Failed to extract FFmpeg")
}

fn http_agent() -> ureq::Agent {
    mirror::http_agent(Duration::from_secs(20), Duration::from_secs(30))
}

fn update_check_agent() -> ureq::Agent {
    mirror::http_agent(Duration::from_secs(8), Duration::from_secs(12))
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

fn parse_remote_release_version(content: &str) -> Option<&str> {
    let version = content.trim().trim_start_matches(['v', 'V']);
    super::is_release_version(version).then_some(version)
}

fn extract_ffmpeg_binary(archive: File, destination: &Path) -> Result<()> {
    let mut reader = BufReader::new(archive);
    let password = Password::empty();
    let archive =
        Archive::read_with_memory_limit(&mut reader, &password, MAX_FFMPEG_DECODER_MEM_KB)?;
    let (block_index, expected_size) = find_ffmpeg_archive_entry(&archive)?;
    let thread_count =
        std::thread::available_parallelism().map_or(1, |count| count.get().min(256) as u32);
    let decoder = BlockDecoder::new_with_memory_limit(
        thread_count,
        MAX_FFMPEG_DECODER_MEM_KB,
        block_index,
        &archive,
        &password,
        &mut reader,
    );
    let mut extracted = false;
    let mut extract_error = None;
    decoder.for_each_entries(&mut |entry, stream| {
        if entry.is_directory() || !is_ffmpeg_archive_entry(entry.name()) {
            return Ok(true);
        }
        match write_extracted_ffmpeg(stream, destination, expected_size) {
            Ok(()) => extracted = true,
            Err(error) => extract_error = Some(error),
        }
        Ok(false)
    })?;
    if let Some(error) = extract_error {
        return Err(error);
    }
    ensure!(extracted, "bin/ffmpeg.exe not found in FFmpeg archive");
    Ok(())
}

fn find_ffmpeg_archive_entry(archive: &Archive) -> Result<(usize, u64)> {
    let (file_index, expected_size) = archive
        .files
        .iter()
        .enumerate()
        .find_map(|(index, entry)| {
            (!entry.is_directory() && is_ffmpeg_archive_entry(entry.name()))
                .then_some((index, entry.size()))
        })
        .context("bin/ffmpeg.exe not found in FFmpeg archive")?;
    ensure!(
        expected_size > 0 && expected_size <= MAX_FFMPEG_BYTES,
        "Unexpected FFmpeg binary size"
    );
    let block_index = archive
        .stream_map
        .file_block_index
        .get(file_index)
        .copied()
        .flatten()
        .context("FFmpeg archive is missing data block for bin/ffmpeg.exe")?;
    Ok((block_index, expected_size))
}

fn write_extracted_ffmpeg(
    stream: &mut dyn Read,
    destination: &Path,
    expected_size: u64,
) -> Result<()> {
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let written = io::copy(&mut stream.take(expected_size + 1), &mut output)?;
    ensure!(written == expected_size, "Extracted FFmpeg size mismatch");
    output.sync_all()?;
    Ok(())
}

fn is_ffmpeg_archive_entry(name: &str) -> bool {
    let mut parts = name.rsplit(['/', '\\']);
    matches!(
        (parts.next(), parts.next()),
        (Some(file), Some(dir))
            if file.eq_ignore_ascii_case("ffmpeg.exe") && dir.eq_ignore_ascii_case("bin")
    )
}

fn is_ffmpeg_archive_asset(name: &str) -> bool {
    name.strip_prefix(FFMPEG_ASSET_PREFIX)
        .and_then(|rest| rest.strip_suffix(FFMPEG_ASSET_SUFFIX))
        .is_some_and(super::is_release_version)
}

fn parse_ffmpeg_release_version(json: &str) -> Result<String> {
    let release: GitHubRelease =
        serde_json::from_str(json).context("Invalid FFmpeg release JSON")?;
    release
        .tag_name
        .as_deref()
        .and_then(parse_remote_release_version)
        .map(str::to_owned)
        .context("Invalid FFmpeg release version format")
}

fn parse_ffmpeg_release(json: &str) -> Result<(String, String)> {
    let release: GitHubRelease =
        serde_json::from_str(json).context("Invalid FFmpeg release JSON")?;
    let asset = release
        .assets
        .into_iter()
        .find(|asset| is_ffmpeg_archive_asset(&asset.name))
        .context("Latest FFmpeg release is missing the Windows essentials 7z archive")?;
    verify_github_asset(asset, FFMPEG_DOWNLOAD_PREFIX, "FFmpeg")
}

fn parse_quickjs_release(json: &str) -> Result<(String, String)> {
    let release: GitHubRelease =
        serde_json::from_str(json).context("Invalid QuickJS release JSON")?;
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == QUICKJS_ASSET_NAME)
        .context("Latest QuickJS release is missing the Windows x64 executable")?;
    verify_github_asset(asset, QUICKJS_DOWNLOAD_PREFIX, "QuickJS")
}

fn verify_github_asset(
    asset: GitHubAsset,
    download_prefix: &str,
    label: &str,
) -> Result<(String, String)> {
    ensure!(
        asset.browser_download_url.starts_with(download_prefix),
        "{label} download URL is not from the expected official source"
    );
    let digest = asset
        .digest
        .as_deref()
        .and_then(|value| value.strip_prefix("sha256:"))
        .filter(|sha| is_sha256_hex(sha))
        .with_context(|| format!("Latest {label} release is missing a valid SHA-256 digest"))?
        .to_owned();
    Ok((asset.browser_download_url, digest))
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
    fn matches_ffmpeg_binary_inside_versioned_archive() {
        assert!(is_ffmpeg_archive_entry(
            "ffmpeg-9.1-essentials_build/bin/ffmpeg.exe"
        ));
        assert!(is_ffmpeg_archive_entry("bin/ffmpeg.exe"));
        assert!(!is_ffmpeg_archive_entry("evilbin/ffmpeg.exe"));
        assert!(!is_ffmpeg_archive_entry(
            "ffmpeg-9.1-essentials_build/bin/ffprobe.exe"
        ));
    }

    #[test]
    fn parses_ffmpeg_release_asset_version_and_sha256_digest() {
        let sha = "835b9a733445ba7a56a37a26cf7bde84e2f3ce7da2a8ec984276bb2abb1b922c";
        let zip_url =
            "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip";
        let sevenz_url =
            "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.7z";
        let json = format!(
            r#"{{"tag_name":"9.1","assets":[{{"name":"ffmpeg-9.1-essentials_build.zip","browser_download_url":"{zip_url}","digest":"sha256:{sha}"}},{{"name":"ffmpeg-9.1-essentials_build.7z","browser_download_url":"{sevenz_url}","digest":"sha256:{sha}"}}]}}"#
        );
        assert_eq!(parse_ffmpeg_release_version(&json).unwrap(), "9.1");
        let (parsed_url, parsed_sha) = parse_ffmpeg_release(&json).unwrap();
        assert_eq!(parsed_url, sevenz_url);
        assert_eq!(parsed_sha, sha);
    }

    #[test]
    fn rejects_ffmpeg_asset_from_unexpected_host_or_wrong_variant() {
        let sha = "a".repeat(64);
        let evil = format!(
            r#"{{"tag_name":"9.1","assets":[{{"name":"ffmpeg-9.1-essentials_build.7z","browser_download_url":"https://evil.example/ffmpeg.7z","digest":"sha256:{sha}"}}]}}"#
        );
        assert!(parse_ffmpeg_release(&evil).is_err());

        let full_only = format!(
            r#"{{"tag_name":"9.1","assets":[{{"name":"ffmpeg-9.1-full_build.7z","browser_download_url":"https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-full_build.7z","digest":"sha256:{sha}"}}]}}"#
        );
        assert!(parse_ffmpeg_release(&full_only).is_err());

        let snapshot_only = format!(
            r#"{{"tag_name":"9.1","assets":[{{"name":"ffmpeg-2026-04-01-git-abcdef-essentials_build.7z","browser_download_url":"https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-2026-04-01-git-abcdef-essentials_build.7z","digest":"sha256:{sha}"}}]}}"#
        );
        assert!(parse_ffmpeg_release(&snapshot_only).is_err());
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
            mirror::sha256_file(&file).unwrap(),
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
