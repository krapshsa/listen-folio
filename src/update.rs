use crate::{
    app_dirs,
    mirror::{self, VerifiedBoundedDownload},
    sync_file::SyncFile,
};
use anyhow::{Context, Result, anyhow, ensure};
use async_zip::base::read::seek::ZipFileReader;
use futures_lite::io::{AsyncReadExt, BufReader as AsyncBufReader};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub(crate) const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const RELEASES_PAGE_URL: &str = "https://github.com/krapshsa/listen-folio/releases";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuildChannel {
    Local,
    Official,
}

pub(crate) const BUILD_CHANNEL: BuildChannel = if cfg!(feature = "official-release") {
    BuildChannel::Official
} else {
    BuildChannel::Local
};

pub(crate) const fn supports_updates() -> bool {
    matches!(BUILD_CHANNEL, BuildChannel::Official)
}

const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/krapshsa/listen-folio/releases/latest";
const RELEASE_PAGE_PREFIX: &str = "https://github.com/krapshsa/listen-folio/releases/";
const DOWNLOAD_URL_PREFIX: &str = "https://github.com/krapshsa/listen-folio/releases/download/";
const WINDOWS_ASSET_NAME: &str = "listenfolio-windows-x64.zip";
const CHECKSUM_ASSET_NAMES: [&str; 2] = ["listenfolio-windows-x64.zip.sha256", "SHA256SUMS"];
const PACKAGE_FILES: [&str; 5] = [
    "listenfolio.exe",
    "listenfolio-vulkan.exe",
    "msvcp140.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
];
const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_NOTES_CHARS: usize = 600;
const MAX_NOTES_LINES: usize = 8;
const AUTO_CHECK_CONFIG: &str = "auto-update-check";
const ACTIVE_PID_MARKER: &str = ".active-pid";
const APPLY_UPDATE_FLAG: &str = "--apply-update";
const MAX_UPDATE_REDIRECTS: usize = 5;
const WAIT_PARENT_TIMEOUT_MS: u32 = 15_000;
const FILE_RETRY_ATTEMPTS: usize = 20;
const FILE_RETRY_DELAY: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
}

impl SemVer {
    fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches(['v', 'V']);
        let mut parts = trimmed.split('.');
        let major = parse_numeric_part(parts.next()?)?;
        let minor = parse_numeric_part(parts.next()?)?;
        let patch = parse_numeric_part(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    fn display_string(self) -> String {
        format!("{}.{}.{}", self.major, self.minor, self.patch)
    }
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReleaseInfo {
    pub version: String,
    pub html_url: String,
    pub download_url: String,
    pub sha256: String,
    pub asset_size: Option<u64>,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CheckOutcome {
    UpToDate,
    Available(Box<ReleaseInfo>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateProgress {
    Downloading {
        downloaded: u64,
        total: Option<u64>,
    },
    Extracting,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StagedUpdate {
    pub version: String,
    pub html_url: String,
    pub staged_dir: PathBuf,
    pub file_hashes: [String; PACKAGE_FILES.len()],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateFailure {
    Network,
    RateLimited,
    NotWritable,
    Integrity,
    ApplyFailed,
    Generic,
}

#[derive(Debug)]
pub(crate) struct UpdateError {
    pub kind: UpdateFailure,
    pub detail: anyhow::Error,
    http_status: Option<u16>,
}

impl UpdateError {
    fn new(kind: UpdateFailure, detail: anyhow::Error) -> Self {
        Self {
            kind,
            detail,
            http_status: None,
        }
    }

    fn with_status(kind: UpdateFailure, status: u16, detail: anyhow::Error) -> Self {
        Self {
            kind,
            detail,
            http_status: Some(status),
        }
    }
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    html_url: Option<String>,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    size: Option<u64>,
    digest: Option<String>,
}

pub(crate) fn load_auto_check() -> bool {
    match app_dirs::config_dir().and_then(|dir| load_auto_check_from(&dir)) {
        Ok(enabled) => enabled,
        Err(error) => {
            log::warn!(target: "Update", "Failed to read auto-update setting: {error}");
            true
        }
    }
}

pub(crate) fn save_auto_check(enabled: bool) -> io::Result<()> {
    save_auto_check_to(&app_dirs::config_dir()?, enabled)
}

fn load_auto_check_from(directory: &Path) -> io::Result<bool> {
    match fs::read_to_string(directory.join(AUTO_CHECK_CONFIG)) {
        Ok(raw) => Ok(!matches!(raw.trim(), "false" | "0" | "off")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

fn save_auto_check_to(directory: &Path, enabled: bool) -> io::Result<()> {
    let value = if enabled { "true" } else { "false" };
    app_dirs::write_atomic(&directory.join(AUTO_CHECK_CONFIG), value.as_bytes())
}

/// Checks GitHub Releases for a newer stable release than `CURRENT_VERSION`.
pub(crate) fn check_for_updates() -> std::result::Result<CheckOutcome, UpdateError> {
    if !supports_updates() || !cfg!(all(windows, target_arch = "x86_64")) {
        return Ok(CheckOutcome::UpToDate);
    }
    let current = SemVer::parse(CURRENT_VERSION).ok_or_else(|| {
        UpdateError::new(
            UpdateFailure::Generic,
            anyhow!("Invalid current version format: {CURRENT_VERSION}"),
        )
    })?;
    let agent = updater_http_agent(Duration::from_secs(8), Duration::from_secs(12));
    let Some(body) = fetch_latest_release_json(&agent)? else {
        log::info!(target: "Update", "No stable release published on GitHub yet.");
        return Ok(CheckOutcome::UpToDate);
    };
    parse_release_check(&body, current, |checksum_url| {
        fetch_checksum_text(&agent, checksum_url)
    })
}

/// Downloads and verifies the release ZIP, then extracts all package files into
/// a staging folder inside `data/updates/`.
pub(crate) fn download_and_stage(
    release: &ReleaseInfo,
    mut on_progress: impl FnMut(UpdateProgress),
) -> std::result::Result<StagedUpdate, UpdateError> {
    if !supports_updates() {
        return Err(UpdateError::new(
            UpdateFailure::Generic,
            anyhow!("Automatic update downloads are disabled in local builds"),
        ));
    }
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err(UpdateError::new(
            UpdateFailure::Generic,
            anyhow!("Automatic update downloads are not supported on this platform"),
        ));
    }
    let staging_dir = prepare_staging_dir()?;

    log::info!(
        target: "Update",
        "Downloading ListenFolio v{}: {}",
        release.version,
        release.download_url
    );
    let mut archive = tempfile::tempfile_in(staging_dir.path())
        .context("Failed to create temporary update archive")
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;
    mirror::download_verified_bounded(
        VerifiedBoundedDownload {
            url: &release.download_url,
            byte_limit: MAX_PACKAGE_BYTES,
            expected_sha256: &release.sha256,
            log_target: "Update",
        },
        &mut archive,
        &mut |downloaded, total| {
            on_progress(UpdateProgress::Downloading {
                downloaded,
                total: total.or(release.asset_size),
            });
        },
    )
    .map_err(classify_download_error)?;

    archive
        .rewind()
        .context("Failed to rewind update archive")
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    on_progress(UpdateProgress::Extracting);

    let file_hashes =
        futures_lite::future::block_on(extract_verified_package(archive, staging_dir.path()))
            .map_err(|err| UpdateError::new(UpdateFailure::Integrity, err))?;

    let staged_path = staging_dir.keep();
    log::info!(
        target: "Update",
        "Downloaded and verified ListenFolio v{} (staged at {}).",
        release.version,
        staged_path.display()
    );
    Ok(StagedUpdate {
        version: release.version.clone(),
        html_url: release.html_url.clone(),
        staged_dir: staged_path,
        file_hashes,
    })
}

fn prepare_staging_dir() -> std::result::Result<tempfile::TempDir, UpdateError> {
    let install_dir = app_dirs::executable_dir()
        .context("Failed to resolve executable directory")
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;
    ensure_dir_writable(&install_dir)?;

    let updates_dir = app_dirs::updates_dir()
        .context("Failed to resolve updates staging directory")
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;
    fs::create_dir_all(&updates_dir)
        .with_context(|| format!("Failed to create {}", updates_dir.display()))
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;

    let dir = tempfile::Builder::new()
        .prefix("staged-")
        .tempdir_in(&updates_dir)
        .context("Failed to create update staging directory")
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;
    write_active_pid_marker(dir.path())
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;
    Ok(dir)
}

/// Spawns the staged `listenfolio.exe` in `--apply-update` mode so it waits for
/// this process to exit, swaps the binaries, and relaunches the updated app.
pub(crate) fn launch_updater(staged: &StagedUpdate) -> std::result::Result<(), UpdateError> {
    let target_dir = app_dirs::executable_dir()
        .context("Failed to resolve application directory")
        .map_err(|err| UpdateError::new(UpdateFailure::ApplyFailed, err))?;
    verify_staged_file_hashes(&staged.staged_dir, &staged.file_hashes)
        .map_err(|err| UpdateError::new(UpdateFailure::Integrity, err))?;
    let helper_exe = staged.staged_dir.join("listenfolio.exe");
    if !helper_exe.is_file() {
        return Err(UpdateError::new(
            UpdateFailure::ApplyFailed,
            anyhow!("Extracted updater executable not found: {}", helper_exe.display()),
        ));
    }
    let pid = std::process::id().to_string();
    let mut command = Command::new(&helper_exe);
    command
        .arg(APPLY_UPDATE_FLAG)
        .arg("--pid")
        .arg(&pid)
        .arg("--target-dir")
        .arg(&target_dir)
        .arg("--staged-dir")
        .arg(&staged.staged_dir)
        .current_dir(&staged.staged_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
        .spawn()
        .with_context(|| format!("Failed to launch updater {}", helper_exe.display()))
        .map_err(|err| UpdateError::new(UpdateFailure::ApplyFailed, err))?;
    log::info!(
        target: "Update",
        "Launched updater to apply v{}; restarting application.",
        staged.version
    );
    Ok(())
}

/// Sweeps leftover `data/updates/` staging and backup folders on normal startup.
pub(crate) fn cleanup_stale_updates() {
    let Ok(updates_dir) = app_dirs::updates_dir() else {
        return;
    };
    cleanup_stale_updates_in(&updates_dir, process_is_alive);
}

fn cleanup_stale_updates_in(updates_dir: &Path, is_pid_alive: impl Fn(u32) -> bool) {
    if !updates_dir.is_dir() {
        return;
    }
    for attempt in 0..6 {
        let Ok(entries) = fs::read_dir(updates_dir) else {
            return;
        };
        let mut remaining = false;
        let mut skipped_active = false;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && dir_owned_by_live_process(&path, &is_pid_alive) {
                skipped_active = true;
                continue;
            }
            let removed = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            if removed.is_err() {
                remaining = true;
            }
        }
        if !remaining {
            if !skipped_active {
                let _ = fs::remove_dir(updates_dir);
            }
            return;
        }
        if attempt < 5 {
            thread::sleep(Duration::from_millis(250));
        }
    }
}

fn write_active_pid_marker(dir: &Path) -> Result<()> {
    let marker = dir.join(ACTIVE_PID_MARKER);
    fs::write(&marker, std::process::id().to_string())
        .with_context(|| format!("Failed to create update lock marker {}", marker.display()))
}

fn dir_owned_by_live_process(dir: &Path, is_pid_alive: &impl Fn(u32) -> bool) -> bool {
    let Ok(raw) = fs::read_to_string(dir.join(ACTIVE_PID_MARKER)) else {
        return false;
    };
    let Ok(pid) = raw.trim().parse::<u32>() else {
        return false;
    };
    pid != 0 && is_pid_alive(pid)
}

/// Runs before GPUI initializes. Returns `Some(exit_code)` if invoked in
/// `--apply-update` helper mode, or `None` for normal application launch.
pub(crate) fn maybe_run_updater_mode() -> Option<i32> {
    let args: Vec<OsString> = std::env::args_os().collect();
    if !args.iter().any(|arg| arg == APPLY_UPDATE_FLAG) {
        return None;
    }
    let exit_code = match parse_updater_args(&args) {
        Ok(parsed) => execute_updater_mode(&parsed),
        Err(error) => {
            eprintln!("ListenFolio updater argument error: {error:#}");
            1
        }
    };
    Some(exit_code)
}

struct UpdaterArgs {
    pid: u32,
    target_dir: PathBuf,
    staged_dir: PathBuf,
}

fn parse_updater_args(args: &[OsString]) -> Result<UpdaterArgs> {
    let mut pid = None;
    let mut target_dir = None;
    let mut staged_dir = None;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == APPLY_UPDATE_FLAG {
            continue;
        } else if arg == "--pid" {
            let value = iter.next().context("Missing --pid argument")?;
            let parsed = value
                .to_str()
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|&id| id > 0)
                .context("Invalid --pid argument")?;
            pid = Some(parsed);
        } else if arg == "--target-dir" {
            let value = iter.next().context("Missing --target-dir argument")?;
            target_dir = Some(PathBuf::from(value));
        } else if arg == "--staged-dir" {
            let value = iter.next().context("Missing --staged-dir argument")?;
            staged_dir = Some(PathBuf::from(value));
        }
    }
    Ok(UpdaterArgs {
        pid: pid.context("--pid not provided")?,
        target_dir: target_dir.context("--target-dir not provided")?,
        staged_dir: staged_dir.context("--staged-dir not provided")?,
    })
}

fn execute_updater_mode(args: &UpdaterArgs) -> i32 {
    let Ok((target_dir, staged_dir)) = validate_updater_dirs(&args.target_dir, &args.staged_dir)
    else {
        return 1;
    };

    if !wait_for_process_exit(args.pid, WAIT_PARENT_TIMEOUT_MS) {
        append_updater_log(
            &target_dir,
            "Timed out or lacked permissions waiting for ListenFolio to exit; aborted update replacement to avoid duplicate instances.",
        );
        return 1;
    }
    // Allow Windows image sections and antivirus scanners a brief moment to release locks.
    thread::sleep(Duration::from_millis(200));

    let updates_dir = target_dir.join("data").join("updates");
    let backup_dir = updates_dir.join(format!("backup-{}", args.pid));
    let exit_code = match apply_staged_files(&staged_dir, &target_dir, &backup_dir) {
        Ok(()) => {
            append_updater_log(
                &target_dir,
                "Update files replaced; relaunching ListenFolio.",
            );
            0
        }
        Err(error) => {
            append_updater_log(
                &target_dir,
                &format!("Failed to replace update files; restored previous version: {error:#}"),
            );
            1
        }
    };

    relaunch_app(&target_dir);
    exit_code
}

fn validate_updater_dirs(target_dir: &Path, staged_dir: &Path) -> Result<(PathBuf, PathBuf)> {
    ensure!(target_dir.is_dir(), "Target directory does not exist");
    ensure!(staged_dir.is_dir(), "Staging directory does not exist");
    let updates_root = target_dir.join("data").join("updates");
    let canonical_updates =
        fs::canonicalize(&updates_root).context("Failed to canonicalize updates root directory")?;
    let canonical_staged =
        fs::canonicalize(staged_dir).context("Failed to canonicalize staging directory")?;
    let canonical_target =
        fs::canonicalize(target_dir).context("Failed to canonicalize target directory")?;
    ensure!(
        canonical_staged != canonical_target
            && canonical_staged != canonical_updates
            && canonical_staged.starts_with(&canonical_updates),
        "Staging directory is outside the application's updates directory"
    );
    for name in PACKAGE_FILES {
        let path = canonical_staged.join(name);
        ensure!(path.is_file(), "Staged update is missing required file: {name}");
        verify_pe_header(&path).with_context(|| format!("Invalid PE header in staged file: {name}"))?;
    }
    Ok((canonical_target, canonical_staged))
}

fn apply_staged_files(staged_dir: &Path, target_dir: &Path, backup_dir: &Path) -> Result<()> {
    fs::create_dir_all(backup_dir).context("Failed to create rollback backup directory")?;
    let _ = write_active_pid_marker(backup_dir);
    let mut backed_up: Vec<&'static str> = Vec::with_capacity(PACKAGE_FILES.len());
    let mut copied: Vec<&'static str> = Vec::with_capacity(PACKAGE_FILES.len());

    let result = (|| -> Result<()> {
        for &name in &PACKAGE_FILES {
            let current = target_dir.join(name);
            if current.exists() {
                let backup = backup_dir.join(name);
                retry_io(|| fs::rename(&current, &backup))
                    .with_context(|| format!("Failed to back up existing file {name}"))?;
                backed_up.push(name);
            }
        }
        for &name in &PACKAGE_FILES {
            let source = staged_dir.join(name);
            let destination = target_dir.join(name);
            copied.push(name);
            retry_io(|| copy_and_sync(&source, &destination))
                .with_context(|| format!("Failed to write updated file {name}"))?;
        }
        Ok(())
    })();

    if let Err(error) = result {
        for name in copied {
            let _ = retry_io(|| fs::remove_file(target_dir.join(name)));
        }
        for name in backed_up {
            let _ = retry_io(|| fs::rename(backup_dir.join(name), target_dir.join(name)));
        }
        return Err(error);
    }

    Ok(())
}

fn copy_and_sync(source: &Path, destination: &Path) -> io::Result<()> {
    let mut reader = File::open(source)?;
    let mut writer = File::create(destination)?;
    io::copy(&mut reader, &mut writer)?;
    writer.sync_all()?;
    Ok(())
}

fn retry_io<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut last_error = None;
    for attempt in 0..FILE_RETRY_ATTEMPTS {
        match op() {
            Ok(value) => return Ok(value),
            Err(error) => {
                last_error = Some(error);
                if attempt + 1 < FILE_RETRY_ATTEMPTS {
                    thread::sleep(FILE_RETRY_DELAY);
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| io::Error::other("File operation retries exhausted")))
}

fn relaunch_app(target_dir: &Path) {
    let exe = target_dir.join("listenfolio.exe");
    if let Err(error) = Command::new(&exe)
        .current_dir(target_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        append_updater_log(target_dir, &format!("Failed to relaunch ListenFolio: {error}"));
    }
}

fn append_updater_log(target_dir: &Path, message: &str) {
    let log_dir = target_dir.join("data").join("logs");
    if fs::create_dir_all(&log_dir).is_ok()
        && let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_dir.join("listenfolio.log"))
    {
        let _ = writeln!(file, "[Update] {message}");
    }
}

#[cfg(windows)]
fn wait_for_process_exit(pid: u32, timeout_ms: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    // SAFETY: `OpenProcess` returns either NULL or a valid process handle owned by this function.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        // SAFETY: `GetLastError` reads the calling thread's last-error value.
        return unsafe { GetLastError() } == ERROR_INVALID_PARAMETER;
    }
    // SAFETY: `handle` is valid and waited on once before being closed immediately below.
    let status = unsafe {
        let status = WaitForSingleObject(handle, timeout_ms);
        let _ = CloseHandle(handle);
        status
    };
    status == WAIT_OBJECT_0
}

#[cfg(not(windows))]
fn wait_for_process_exit(_pid: u32, _timeout_ms: u32) -> bool {
    true
}

#[cfg(windows)]
fn process_is_alive(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, STILL_ACTIVE},
        System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    };

    // SAFETY: `OpenProcess` returns NULL or a valid handle closed before returning.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let mut exit_code = 0u32;
    // SAFETY: `handle` is valid and `exit_code` points to writable stack storage.
    unsafe {
        let ok = GetExitCodeProcess(handle, &mut exit_code) != 0;
        let _ = CloseHandle(handle);
        ok && exit_code == STILL_ACTIVE as u32
    }
}

#[cfg(not(windows))]
fn process_is_alive(_pid: u32) -> bool {
    false
}

fn updater_http_agent(connect_timeout: Duration, read_timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(concat!("ListenFolio/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(connect_timeout)
        .timeout_read(read_timeout)
        .redirects(0)
        .build()
}

fn resolve_https_redirect(current: &str, location: &str) -> Result<String> {
    let base = url::Url::parse(current).context("Invalid update request URL")?;
    let next = base.join(location).context("Invalid update redirect URL")?;
    ensure!(
        next.scheme() == "https" && next.username().is_empty() && next.password().is_none(),
        "Rejected downgraded or invalid update redirect target"
    );
    Ok(next.into())
}

fn get_https_following_redirects(
    agent: &ureq::Agent,
    initial_url: &str,
    headers: &[(&str, &str)],
) -> std::result::Result<ureq::Response, UpdateError> {
    let mut current = initial_url.to_owned();
    for _ in 0..=MAX_UPDATE_REDIRECTS {
        let mut request = agent.get(&current);
        for &(name, value) in headers {
            request = request.set(name, value);
        }
        let response = request.call().map_err(|error| match error {
            ureq::Error::Status(status @ (403 | 429), _) => UpdateError::with_status(
                UpdateFailure::RateLimited,
                status,
                anyhow!("GitHub returned rate-limit status {status}"),
            ),
            ureq::Error::Status(status, _) => UpdateError::with_status(
                UpdateFailure::Generic,
                status,
                anyhow!("GitHub returned HTTP status {status}"),
            ),
            ureq::Error::Transport(transport) => UpdateError::new(
                UpdateFailure::Network,
                anyhow!("Connection failed: {transport}"),
            ),
        })?;
        if matches!(response.status(), 301 | 302 | 303 | 307 | 308) {
            let location = response
                .header("location")
                .context("Update redirect response missing Location header")
                .map_err(|err| UpdateError::new(UpdateFailure::Integrity, err))?;
            current = resolve_https_redirect(&current, location)
                .map_err(|err| UpdateError::new(UpdateFailure::Integrity, err))?;
            continue;
        }
        return Ok(response);
    }
    Err(UpdateError::new(
        UpdateFailure::Network,
        anyhow!("Too many redirects for update request"),
    ))
}

fn ensure_dir_writable(dir: &Path) -> std::result::Result<(), UpdateError> {
    tempfile::NamedTempFile::new_in(dir)
        .with_context(|| format!("Application directory is not writable: {}", dir.display()))
        .map(|_| ())
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))
}

fn fetch_latest_release_json(
    agent: &ureq::Agent,
) -> std::result::Result<Option<String>, UpdateError> {
    let response = match get_https_following_redirects(
        agent,
        LATEST_RELEASE_API,
        &[
            ("Accept", "application/vnd.github+json"),
            ("X-GitHub-Api-Version", "2022-11-28"),
        ],
    ) {
        Ok(response) => response,
        Err(err) if err.http_status == Some(404) => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut body = String::new();
    response
        .into_reader()
        .take(512 * 1024)
        .read_to_string(&mut body)
        .context("Failed to read GitHub Releases response")
        .map_err(|err| UpdateError::new(UpdateFailure::Network, err))?;
    Ok(Some(body))
}

fn fetch_checksum_text(
    agent: &ureq::Agent,
    url: &str,
) -> std::result::Result<String, UpdateError> {
    let response = get_https_following_redirects(agent, url, &[])?;
    let mut text = String::new();
    response
        .into_reader()
        .take(64 * 1024)
        .read_to_string(&mut text)
        .context("Failed to read checksum file")
        .map_err(|err| UpdateError::new(UpdateFailure::Network, err))?;
    Ok(text)
}

fn parse_release_check(
    json: &str,
    current: SemVer,
    fetch_checksum: impl FnOnce(&str) -> std::result::Result<String, UpdateError>,
) -> std::result::Result<CheckOutcome, UpdateError> {
    let release: GitHubRelease = serde_json::from_str(json)
        .context("Invalid GitHub Release JSON")
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    if release.draft || release.prerelease {
        return Ok(CheckOutcome::UpToDate);
    }
    let tag = release
        .tag_name
        .as_deref()
        .context("GitHub Release missing version tag")
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    let remote = SemVer::parse(tag)
        .with_context(|| format!("Invalid GitHub Release version tag: {tag}"))
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    if remote <= current {
        return Ok(CheckOutcome::UpToDate);
    }

    let html_url = release
        .html_url
        .filter(|url| is_trusted_release_url(url, RELEASE_PAGE_PREFIX))
        .unwrap_or_else(|| RELEASES_PAGE_URL.to_owned());

    let checksum_asset = release
        .assets
        .iter()
        .find(|asset| {
            CHECKSUM_ASSET_NAMES.contains(&asset.name.as_str())
                && is_trusted_release_url(&asset.browser_download_url, DOWNLOAD_URL_PREFIX)
        })
        .map(|asset| (asset.name.clone(), asset.browser_download_url.clone()));

    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == WINDOWS_ASSET_NAME)
        .with_context(|| format!("GitHub Release missing {WINDOWS_ASSET_NAME}"))
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    if !is_trusted_release_url(&asset.browser_download_url, DOWNLOAD_URL_PREFIX) {
        return Err(UpdateError::new(
            UpdateFailure::Integrity,
            anyhow!("Update download URL is not from official GitHub Releases"),
        ));
    }

    let sha256 = resolve_asset_sha256(
        &asset,
        checksum_asset
            .as_ref()
            .map(|(name, url)| (name.as_str(), url.as_str())),
        fetch_checksum,
    )?;
    let notes = release.body.as_deref().and_then(format_release_notes);

    Ok(CheckOutcome::Available(Box::new(ReleaseInfo {
        version: remote.display_string(),
        html_url,
        download_url: asset.browser_download_url,
        sha256,
        asset_size: asset.size.filter(|&size| size > 0),
        notes,
    })))
}

fn is_trusted_release_url(raw: &str, prefix: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.as_str().starts_with(prefix)
}

fn resolve_asset_sha256(
    asset: &GitHubAsset,
    checksum_asset: Option<(&str, &str)>,
    fetch_checksum: impl FnOnce(&str) -> std::result::Result<String, UpdateError>,
) -> std::result::Result<String, UpdateError> {
    if let Some(digest) = asset
        .digest
        .as_deref()
        .and_then(|value| value.strip_prefix("sha256:"))
        .filter(|sha| is_sha256_hex(sha))
    {
        return Ok(digest.to_ascii_lowercase());
    }
    let Some((checksum_name, url)) = checksum_asset else {
        return Err(UpdateError::new(
            UpdateFailure::Integrity,
            anyhow!("GitHub Release missing SHA-256 checksum for {WINDOWS_ASSET_NAME}"),
        ));
    };
    let text = fetch_checksum(url)?;
    let allow_bare_hash = checksum_name.eq_ignore_ascii_case(CHECKSUM_ASSET_NAMES[0]);
    parse_sha256_checksum(&text, WINDOWS_ASSET_NAME, allow_bare_hash)
        .map(|sha| sha.to_ascii_lowercase())
        .ok_or_else(|| {
            UpdateError::new(
                UpdateFailure::Integrity,
                anyhow!("Checksum file missing valid SHA-256 for {WINDOWS_ASSET_NAME}"),
            )
        })
}

fn parse_sha256_checksum<'a>(
    content: &'a str,
    target_name: &str,
    allow_bare_hash: bool,
) -> Option<&'a str> {
    let non_empty: Vec<&str> = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let single_line = non_empty.len() == 1;
    for line in non_empty {
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        if !is_sha256_hex(first) {
            continue;
        }
        match parts.next() {
            Some(name) => {
                let normalized = name.trim_start_matches('*').trim_start_matches("./");
                if normalized.eq_ignore_ascii_case(target_name) {
                    return Some(first);
                }
            }
            None if single_line && allow_bare_hash => return Some(first),
            None => {}
        }
    }
    None
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn format_release_notes(raw: &str) -> Option<String> {
    let mut lines = Vec::new();
    let mut total_chars = 0usize;
    let mut truncated = false;
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if lines.len() >= MAX_NOTES_LINES {
            truncated = true;
            break;
        }
        let line_chars = trimmed.chars().count();
        if total_chars + line_chars > MAX_NOTES_CHARS {
            let remaining = MAX_NOTES_CHARS.saturating_sub(total_chars);
            if remaining > 16 {
                let clipped: String = trimmed.chars().take(remaining).collect();
                lines.push(format!("{}…", clipped.trim_end()));
            } else {
                truncated = true;
            }
            break;
        }
        total_chars += line_chars;
        lines.push(trimmed.to_owned());
    }
    if lines.is_empty() {
        return None;
    }
    if truncated && let Some(last) = lines.last_mut() && !last.ends_with('…') {
        last.push('…');
    }
    Some(lines.join("\n"))
}

fn classify_download_error(error: anyhow::Error) -> UpdateError {
    let kind = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<mirror::DownloadError>())
        .map_or(UpdateFailure::Network, |err| match err.kind {
            mirror::DownloadErrorKind::Integrity => UpdateFailure::Integrity,
            mirror::DownloadErrorKind::DiskWrite => UpdateFailure::NotWritable,
        });
    UpdateError::new(kind, error)
}

struct ZipEntryMeta {
    index: usize,
    name: String,
    is_dir: bool,
    declared_size: u64,
}

async fn extract_verified_package(
    archive: File,
    destination_dir: &Path,
) -> Result<[String; PACKAGE_FILES.len()]> {
    let reader = AsyncBufReader::new(SyncFile(archive));
    let mut zip = ZipFileReader::new(reader)
        .await
        .context("Failed to open update archive")?;
    let entries: Vec<ZipEntryMeta> = zip
        .file()
        .entries()
        .iter()
        .enumerate()
        .map(|(index, entry)| ZipEntryMeta {
            index,
            name: entry.filename().as_str().unwrap_or_default().to_owned(),
            is_dir: entry.dir().unwrap_or(false),
            declared_size: entry.uncompressed_size(),
        })
        .collect();

    ensure!(
        entries.len() == PACKAGE_FILES.len(),
        "Update archive entry count mismatch (found {})",
        entries.len()
    );

    let mut hashes: [Option<String>; PACKAGE_FILES.len()] = Default::default();
    for entry in entries {
        let slot = validate_zip_entry(&entry, &hashes)?;
        let dest_path = destination_dir.join(&entry.name);
        let sha = extract_single_entry(&mut zip, entry.index, &dest_path, MAX_ENTRY_BYTES)
            .await
            .with_context(|| format!("Failed to extract {}", entry.name))?;
        verify_pe_header(&dest_path)
            .with_context(|| format!("{} is not a valid Windows executable", entry.name))?;
        hashes[slot] = Some(sha);
    }

    let mut finalized: [String; PACKAGE_FILES.len()] = Default::default();
    for (index, slot) in hashes.into_iter().enumerate() {
        finalized[index] = slot
            .with_context(|| format!("Update archive missing required file: {}", PACKAGE_FILES[index]))?;
    }
    Ok(finalized)
}

fn validate_zip_entry(
    entry: &ZipEntryMeta,
    seen: &[Option<String>; PACKAGE_FILES.len()],
) -> Result<usize> {
    ensure!(
        !entry.is_dir,
        "Update archive must not contain directories: {}",
        entry.name
    );
    ensure!(
        !entry.name.contains('/') && !entry.name.contains('\\') && !entry.name.contains(".."),
        "Update archive contains invalid path: {}",
        entry.name
    );
    let slot = PACKAGE_FILES
        .iter()
        .position(|&expected| expected == entry.name)
        .with_context(|| format!("Update archive contains unexpected file: {}", entry.name))?;
    ensure!(
        seen[slot].is_none(),
        "Update archive contains duplicate entry: {}",
        entry.name
    );
    ensure!(
        entry.declared_size > 2 && entry.declared_size <= MAX_ENTRY_BYTES,
        "Update archive entry has invalid size: {}",
        entry.name
    );
    Ok(slot)
}

async fn extract_single_entry(
    zip: &mut ZipFileReader<AsyncBufReader<SyncFile>>,
    entry_index: usize,
    destination: &Path,
    byte_limit: u64,
) -> Result<String> {
    let mut entry_reader = zip.reader_with_entry(entry_index).await?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    loop {
        let count = entry_reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        total = total
            .checked_add(count as u64)
            .context("Extracted file size exceeds limit")?;
        ensure!(total <= byte_limit, "Extracted file size exceeds limit");
        hasher.update(&buffer[..count]);
        output.write_all(&buffer[..count])?;
    }
    ensure!(total > 2, "Extracted file is too small");
    output.sync_all()?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn verify_staged_file_hashes(
    staged_dir: &Path,
    expected: &[String; PACKAGE_FILES.len()],
) -> Result<()> {
    for (name, expected_sha) in PACKAGE_FILES.iter().zip(expected.iter()) {
        let path = staged_dir.join(name);
        let file = File::open(&path)
            .with_context(|| format!("Extracted update file not found: {}", path.display()))?;
        let actual_sha = mirror::sha256_reader(file)
            .with_context(|| format!("Failed to read extracted update file: {}", path.display()))?;
        ensure!(
            actual_sha.eq_ignore_ascii_case(expected_sha),
            "SHA-256 verification failed for staged update file {name}"
        );
    }
    Ok(())
}

fn verify_pe_header(path: &Path) -> Result<()> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 2];
    file.read_exact(&mut header)?;
    ensure!(&header == b"MZ", "Missing MZ executable header");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_zip::{Compression, ZipEntryBuilder, base::write::ZipFileWriter};
    use futures_lite::io::Cursor;

    fn build_zip(entries: &[(&str, &[u8])]) -> File {
        let bytes = futures_lite::future::block_on(async {
            let mut cursor = Cursor::new(Vec::new());
            let mut writer = ZipFileWriter::new(&mut cursor);
            for (name, data) in entries {
                let entry = ZipEntryBuilder::new((*name).into(), Compression::Deflate);
                writer.write_entry_whole(entry, data).await.unwrap();
            }
            writer.close().await.unwrap();
            cursor.into_inner()
        });
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&bytes).unwrap();
        file.rewind().unwrap();
        file
    }

    #[test]
    fn semver_parses_and_compares_release_tags() {
        assert_eq!(
            SemVer::parse("v0.1.5"),
            Some(SemVer {
                major: 0,
                minor: 1,
                patch: 5
            })
        );
        assert!(SemVer::parse("v0.1.5") > SemVer::parse("0.1.4"));
        assert!(SemVer::parse("v0.2.0") > SemVer::parse("0.1.99"));
        assert!(SemVer::parse("v1.0.0") > SemVer::parse("0.9.9"));
        assert_eq!(SemVer::parse("0.1.5-beta.1"), None);
        assert_eq!(SemVer::parse("0.1"), None);
        assert_eq!(SemVer::parse("not-a-version"), None);
    }

    #[test]
    fn parse_release_check_detects_newer_release_with_api_digest() {
        let sha = "a1b2c3d4".repeat(8);
        let json = format!(
            r####"{{
                "tag_name": "v0.1.5",
                "draft": false,
                "prerelease": false,
                "html_url": "https://github.com/krapshsa/listen-folio/releases/tag/v0.1.5",
                "body": "### What's Changed\n- Fixed video sync\n- Added updater",
                "assets": [{{
                    "name": "listenfolio-windows-x64.zip",
                    "browser_download_url": "https://github.com/krapshsa/listen-folio/releases/download/v0.1.5/listenfolio-windows-x64.zip",
                    "size": 73400320,
                    "digest": "sha256:{sha}"
                }}]
            }}"####
        );
        let outcome = parse_release_check(&json, SemVer::parse("0.1.4").unwrap(), |_| {
            panic!("should not fetch fallback checksum when API digest exists")
        })
        .unwrap();
        match outcome {
            CheckOutcome::Available(info) => {
                assert_eq!(info.version, "0.1.5");
                assert_eq!(info.sha256, sha);
                assert_eq!(info.asset_size, Some(73_400_320));
                assert!(info.notes.as_deref().unwrap().contains("Added updater"));
            }
            CheckOutcome::UpToDate => panic!("expected available update"),
        }
    }

    #[test]
    fn parse_release_check_falls_back_to_sha256_asset_when_digest_missing() {
        let sha = "0123456789abcdef".repeat(4);
        let json = r#"{
            "tag_name": "v0.2.0",
            "draft": false,
            "prerelease": false,
            "html_url": "https://github.com/krapshsa/listen-folio/releases/tag/v0.2.0",
            "assets": [
                {
                    "name": "listenfolio-windows-x64.zip",
                    "browser_download_url": "https://github.com/krapshsa/listen-folio/releases/download/v0.2.0/listenfolio-windows-x64.zip"
                },
                {
                    "name": "listenfolio-windows-x64.zip.sha256",
                    "browser_download_url": "https://github.com/krapshsa/listen-folio/releases/download/v0.2.0/listenfolio-windows-x64.zip.sha256"
                }
            ]
        }"#;
        let outcome = parse_release_check(json, SemVer::parse("0.1.4").unwrap(), |_| {
            Ok(format!("{sha}  listenfolio-windows-x64.zip\n"))
        })
        .unwrap();
        match outcome {
            CheckOutcome::Available(info) => assert_eq!(info.sha256, sha),
            CheckOutcome::UpToDate => panic!("expected available update"),
        }
    }

    #[test]
    fn parse_release_check_treats_equal_or_older_or_prerelease_as_up_to_date() {
        let sha = "a".repeat(64);
        let equal = format!(
            r#"{{"tag_name":"v0.1.4","assets":[{{"name":"listenfolio-windows-x64.zip","browser_download_url":"https://github.com/krapshsa/listen-folio/releases/download/v0.1.4/listenfolio-windows-x64.zip","digest":"sha256:{sha}"}}]}}"#
        );
        assert_eq!(
            parse_release_check(&equal, SemVer::parse("0.1.4").unwrap(), |_| unreachable!())
                .unwrap(),
            CheckOutcome::UpToDate
        );

        let prerelease = format!(
            r#"{{"tag_name":"v0.2.0","prerelease":true,"assets":[{{"name":"listenfolio-windows-x64.zip","browser_download_url":"https://github.com/krapshsa/listen-folio/releases/download/v0.2.0/listenfolio-windows-x64.zip","digest":"sha256:{sha}"}}]}}"#
        );
        assert_eq!(
            parse_release_check(&prerelease, SemVer::parse("0.1.4").unwrap(), |_| unreachable!())
                .unwrap(),
            CheckOutcome::UpToDate
        );
    }

    #[test]
    fn parse_release_check_rejects_untrusted_download_host_and_missing_checksum() {
        let sha = "f".repeat(64);
        let evil_host = format!(
            r#"{{"tag_name":"v0.1.5","assets":[{{"name":"listenfolio-windows-x64.zip","browser_download_url":"https://evil.example/listenfolio-windows-x64.zip","digest":"sha256:{sha}"}}]}}"#
        );
        assert_eq!(
            parse_release_check(&evil_host, SemVer::parse("0.1.4").unwrap(), |_| unreachable!())
                .unwrap_err()
                .kind,
            UpdateFailure::Integrity
        );

        let no_digest = r#"{"tag_name":"v0.1.5","assets":[{"name":"listenfolio-windows-x64.zip","browser_download_url":"https://github.com/krapshsa/listen-folio/releases/download/v0.1.5/listenfolio-windows-x64.zip"}]}"#;
        assert_eq!(
            parse_release_check(no_digest, SemVer::parse("0.1.4").unwrap(), |_| unreachable!())
                .unwrap_err()
                .kind,
            UpdateFailure::Integrity
        );

        let traversal_url = format!(
            r#"{{"tag_name":"v0.1.5","assets":[{{"name":"listenfolio-windows-x64.zip","browser_download_url":"https://github.com/krapshsa/listen-folio/releases/download/../../../../evil/repo/releases/download/v0.1.5/listenfolio-windows-x64.zip","digest":"sha256:{sha}"}}]}}"#
        );
        assert_eq!(
            parse_release_check(
                &traversal_url,
                SemVer::parse("0.1.4").unwrap(),
                |_| unreachable!()
            )
            .unwrap_err()
            .kind,
            UpdateFailure::Integrity
        );
    }

    #[test]
    fn execute_updater_mode_does_not_write_logs_into_unvalidated_target_dir() {
        let sandbox = tempfile::tempdir().unwrap();
        let args = UpdaterArgs {
            pid: 0,
            target_dir: sandbox.path().to_path_buf(),
            staged_dir: sandbox.path().join("outside-staged"),
        };
        assert_eq!(execute_updater_mode(&args), 1);
        assert!(!sandbox.path().join("data").exists());
    }

    #[test]
    fn extract_verified_package_accepts_exact_five_mz_binaries() {
        let payload = b"MZ-listenfolio-test-binary";
        let zip = build_zip(&[
            ("listenfolio.exe", payload),
            ("listenfolio-vulkan.exe", payload),
            ("msvcp140.dll", payload),
            ("vcruntime140.dll", payload),
            ("vcruntime140_1.dll", payload),
        ]);
        let dest = tempfile::tempdir().unwrap();
        futures_lite::future::block_on(extract_verified_package(zip, dest.path())).unwrap();
        for name in PACKAGE_FILES {
            assert_eq!(fs::read(dest.path().join(name)).unwrap(), payload);
        }
    }

    #[test]
    fn extract_verified_package_rejects_traversal_extra_or_non_mz_entries() {
        let payload = b"MZ-ok";
        let bad_header = build_zip(&[
            ("listenfolio.exe", b"NOT-MZ"),
            ("listenfolio-vulkan.exe", payload),
            ("msvcp140.dll", payload),
            ("vcruntime140.dll", payload),
            ("vcruntime140_1.dll", payload),
        ]);
        let dest1 = tempfile::tempdir().unwrap();
        assert!(
            futures_lite::future::block_on(extract_verified_package(bad_header, dest1.path()))
                .is_err()
        );

        let traversal = build_zip(&[
            ("../listenfolio.exe", payload),
            ("listenfolio-vulkan.exe", payload),
            ("msvcp140.dll", payload),
            ("vcruntime140.dll", payload),
            ("vcruntime140_1.dll", payload),
        ]);
        let dest2 = tempfile::tempdir().unwrap();
        assert!(
            futures_lite::future::block_on(extract_verified_package(traversal, dest2.path()))
                .is_err()
        );
    }

    #[test]
    fn apply_staged_files_replaces_binaries_and_preserves_data_dir() {
        let sandbox = tempfile::tempdir().unwrap();
        let target = sandbox.path().join("app");
        let updates = target.join("data").join("updates");
        let staged = updates.join("staged-test");
        let backup = updates.join("backup-42");
        let user_data = target.join("data").join("config");
        fs::create_dir_all(&staged).unwrap();
        fs::create_dir_all(&user_data).unwrap();
        fs::write(user_data.join("locale"), "zh-Hant").unwrap();

        for name in PACKAGE_FILES {
            fs::write(target.join(name), b"MZ-old-version").unwrap();
            fs::write(staged.join(name), b"MZ-new-version").unwrap();
        }

        validate_updater_dirs(&target, &staged).unwrap();
        apply_staged_files(&staged, &target, &backup).unwrap();

        for name in PACKAGE_FILES {
            assert_eq!(fs::read(target.join(name)).unwrap(), b"MZ-new-version");
        }
        assert_eq!(fs::read_to_string(user_data.join("locale")).unwrap(), "zh-Hant");
    }

    #[test]
    fn apply_staged_files_rolls_back_when_copy_fails_midway() {
        let sandbox = tempfile::tempdir().unwrap();
        let target = sandbox.path().join("app");
        let updates = target.join("data").join("updates");
        let staged = updates.join("staged-partial");
        let backup = updates.join("backup-99");
        fs::create_dir_all(&staged).unwrap();

        for name in PACKAGE_FILES {
            fs::write(target.join(name), b"MZ-original").unwrap();
        }
        // Only stage the first file so copying the second fails.
        fs::write(staged.join(PACKAGE_FILES[0]), b"MZ-new-partial").unwrap();

        assert!(apply_staged_files(&staged, &target, &backup).is_err());
        for name in PACKAGE_FILES {
            assert_eq!(fs::read(target.join(name)).unwrap(), b"MZ-original");
        }
    }

    #[test]
    fn auto_check_preference_round_trips_and_defaults_true() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(load_auto_check_from(dir.path())?);
        save_auto_check_to(dir.path(), false)?;
        assert!(!load_auto_check_from(dir.path())?);
        save_auto_check_to(dir.path(), true)?;
        assert!(load_auto_check_from(dir.path())?);
        Ok(())
    }

    #[test]
    fn https_redirect_rejects_http_downgrade_and_allows_https_targets() {
        assert!(
            resolve_https_redirect(
                "https://github.com/krapshsa/listen-folio/releases/download/v0.2.2/SHA256SUMS",
                "http://evil.example/SHA256SUMS"
            )
            .is_err()
        );
        assert!(
            resolve_https_redirect(
                "https://github.com/a",
                "https://user:pass@objects.githubusercontent.com/file"
            )
            .is_err()
        );
        assert_eq!(
            resolve_https_redirect(
                "https://github.com/a",
                "https://objects.githubusercontent.com/file"
            )
            .unwrap(),
            "https://objects.githubusercontent.com/file"
        );
    }

    #[test]
    fn parse_sha256_checksum_requires_filename_for_sha256sums_manifest() {
        let sha = "a1b2c3d4".repeat(8);
        assert_eq!(
            parse_sha256_checksum(&sha, WINDOWS_ASSET_NAME, true),
            Some(sha.as_str())
        );
        assert_eq!(
            parse_sha256_checksum(&sha, WINDOWS_ASSET_NAME, false),
            None
        );
        let named = format!("{sha}  {WINDOWS_ASSET_NAME}\n");
        assert_eq!(
            parse_sha256_checksum(&named, WINDOWS_ASSET_NAME, false),
            Some(sha.as_str())
        );
    }

    #[test]
    fn validate_updater_dirs_rejects_updates_root_and_staged_hashes_detect_tampering() {
        let sandbox = tempfile::tempdir().unwrap();
        let target = sandbox.path().join("app");
        let updates = target.join("data").join("updates");
        fs::create_dir_all(&updates).unwrap();
        for name in PACKAGE_FILES {
            fs::write(updates.join(name), b"MZ-fake").unwrap();
        }
        assert!(validate_updater_dirs(&target, &updates).is_err());

        let zip = build_zip(&[
            ("listenfolio.exe", b"MZ-app"),
            ("listenfolio-vulkan.exe", b"MZ-vk"),
            ("msvcp140.dll", b"MZ-cpp"),
            ("vcruntime140.dll", b"MZ-vc"),
            ("vcruntime140_1.dll", b"MZ-vc1"),
        ]);
        let staged = updates.join("staged-hash");
        fs::create_dir_all(&staged).unwrap();
        let hashes =
            futures_lite::future::block_on(extract_verified_package(zip, &staged)).unwrap();
        verify_staged_file_hashes(&staged, &hashes).unwrap();

        fs::write(staged.join("listenfolio.exe"), b"MZ-tampered").unwrap();
        assert!(verify_staged_file_hashes(&staged, &hashes).is_err());
    }

    #[test]
    fn cleanup_stale_updates_skips_active_pid_and_removes_stale_entries() {
        let sandbox = tempfile::tempdir().unwrap();
        let updates = sandbox.path().join("updates");
        let active = updates.join("staged-live");
        let stale = updates.join("staged-dead");
        fs::create_dir_all(&active).unwrap();
        fs::create_dir_all(&stale).unwrap();
        fs::write(active.join(ACTIVE_PID_MARKER), "4242").unwrap();
        fs::write(stale.join(ACTIVE_PID_MARKER), "9999").unwrap();

        cleanup_stale_updates_in(&updates, |pid| pid == 4242);

        assert!(active.is_dir());
        assert!(!stale.exists());
    }

    #[test]
    fn classify_download_error_maps_mirror_errors_accurately() {
        let integrity = anyhow!(mirror::DownloadError::integrity("checksum mismatch"))
            .context("wrapped context");
        assert_eq!(
            classify_download_error(integrity).kind,
            UpdateFailure::Integrity
        );

        let disk_write = anyhow!(mirror::DownloadError::disk_write(
            "Failed to write temporary file; check disk space",
            io::Error::other("disk full"),
        ))
        .context("outer download wrapper");
        assert_eq!(
            classify_download_error(disk_write).kind,
            UpdateFailure::NotWritable
        );

        let network = anyhow!("Failed to connect to download file");
        assert_eq!(
            classify_download_error(network).kind,
            UpdateFailure::Network
        );
    }

    #[test]
    fn build_channel_matches_official_release_feature() {
        if cfg!(feature = "official-release") {
            assert_eq!(BUILD_CHANNEL, BuildChannel::Official);
            assert!(supports_updates());
        } else {
            assert_eq!(BUILD_CHANNEL, BuildChannel::Local);
            assert!(!supports_updates());
        }
    }

    #[test]
    fn local_build_disables_update_checks_and_downloads() {
        if supports_updates() {
            return;
        }
        assert_eq!(check_for_updates().unwrap(), CheckOutcome::UpToDate);
        let release = ReleaseInfo {
            version: "9.9.9".to_owned(),
            html_url: RELEASES_PAGE_URL.to_owned(),
            download_url: format!("{DOWNLOAD_URL_PREFIX}v9.9.9/{WINDOWS_ASSET_NAME}"),
            sha256: "a".repeat(64),
            asset_size: Some(1024),
            notes: None,
        };
        let err = download_and_stage(&release, |_| panic!("unexpected progress callback"))
            .unwrap_err();
        assert_eq!(err.kind, UpdateFailure::Generic);
    }
}
