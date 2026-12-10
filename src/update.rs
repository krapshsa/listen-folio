use crate::{
    app_dirs,
    mirror::{self, VerifiedBoundedDownload},
    sync_file::SyncFile,
};
use anyhow::{Context, Result, anyhow, ensure};
use async_zip::base::read::seek::ZipFileReader;
use futures_lite::io::{AsyncReadExt, BufReader as AsyncBufReader};
use serde::Deserialize;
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
const APPLY_UPDATE_FLAG: &str = "--apply-update";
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
}

impl UpdateError {
    fn new(kind: UpdateFailure, detail: anyhow::Error) -> Self {
        Self { kind, detail }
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
            log::warn!(target: "更新", "無法讀取自動檢查更新設定：{error}");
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
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Ok(CheckOutcome::UpToDate);
    }
    let current = SemVer::parse(CURRENT_VERSION).ok_or_else(|| {
        UpdateError::new(
            UpdateFailure::Generic,
            anyhow!("目前版本號格式無效：{CURRENT_VERSION}"),
        )
    })?;
    let agent = mirror::http_agent(Duration::from_secs(8), Duration::from_secs(12));
    let Some(body) = fetch_latest_release_json(&agent)? else {
        log::info!(target: "更新", "GitHub 尚未發佈正式版本。");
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
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err(UpdateError::new(
            UpdateFailure::Generic,
            anyhow!("此平台尚未支援自動下載更新"),
        ));
    }
    let staging_dir = prepare_staging_dir()?;

    log::info!(
        target: "更新",
        "開始下載 ListenFolio v{}：{}",
        release.version,
        release.download_url
    );
    let mut archive = tempfile::tempfile_in(staging_dir.path())
        .context("無法建立更新暫存壓縮檔")
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;
    mirror::download_verified_bounded(
        VerifiedBoundedDownload {
            url: &release.download_url,
            byte_limit: MAX_PACKAGE_BYTES,
            expected_sha256: &release.sha256,
            log_target: "更新",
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
        .context("無法重設更新壓縮檔讀取位置")
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    on_progress(UpdateProgress::Extracting);

    futures_lite::future::block_on(extract_verified_package(archive, staging_dir.path()))
        .map_err(|err| UpdateError::new(UpdateFailure::Integrity, err))?;

    let staged_path = staging_dir.keep();
    log::info!(
        target: "更新",
        "已下載並驗證 ListenFolio v{}（暫存於 {}）。",
        release.version,
        staged_path.display()
    );
    Ok(StagedUpdate {
        version: release.version.clone(),
        html_url: release.html_url.clone(),
        staged_dir: staged_path,
    })
}

fn prepare_staging_dir() -> std::result::Result<tempfile::TempDir, UpdateError> {
    let install_dir = app_dirs::executable_dir()
        .context("無法取得執行檔所在資料夾")
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;
    ensure_dir_writable(&install_dir)?;

    let updates_dir = app_dirs::updates_dir()
        .context("無法取得更新暫存資料夾路徑")
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;
    fs::create_dir_all(&updates_dir)
        .with_context(|| format!("無法建立 {}", updates_dir.display()))
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))?;

    tempfile::Builder::new()
        .prefix("staged-")
        .tempdir_in(&updates_dir)
        .context("無法建立更新暫存目錄")
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))
}

/// Spawns the staged `listenfolio.exe` in `--apply-update` mode so it waits for
/// this process to exit, swaps the binaries, and relaunches the updated app.
pub(crate) fn launch_updater(staged: &StagedUpdate) -> std::result::Result<(), UpdateError> {
    let target_dir = app_dirs::executable_dir()
        .context("無法取得應用程式資料夾")
        .map_err(|err| UpdateError::new(UpdateFailure::ApplyFailed, err))?;
    let helper_exe = staged.staged_dir.join("listenfolio.exe");
    if !helper_exe.is_file() {
        return Err(UpdateError::new(
            UpdateFailure::ApplyFailed,
            anyhow!("找不到已解壓的更新主程式：{}", helper_exe.display()),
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
        .with_context(|| format!("無法啟動更新程序 {}", helper_exe.display()))
        .map_err(|err| UpdateError::new(UpdateFailure::ApplyFailed, err))?;
    log::info!(
        target: "更新",
        "已啟動更新程序以套用 v{}，主程式即將關閉並重啟。",
        staged.version
    );
    Ok(())
}

/// Sweeps leftover `data/updates/` staging and backup folders on normal startup.
pub(crate) fn cleanup_stale_updates() {
    let Ok(updates_dir) = app_dirs::updates_dir() else {
        return;
    };
    if !updates_dir.is_dir() {
        return;
    }
    for attempt in 0..6 {
        let Ok(entries) = fs::read_dir(&updates_dir) else {
            return;
        };
        let mut remaining = false;
        for entry in entries.flatten() {
            let path = entry.path();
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
            let _ = fs::remove_dir(&updates_dir);
            return;
        }
        if attempt < 5 {
            thread::sleep(Duration::from_millis(250));
        }
    }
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
            let value = iter.next().context("缺少 --pid 參數")?;
            let parsed = value
                .to_str()
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|&id| id > 0)
                .context("--pid 參數無效")?;
            pid = Some(parsed);
        } else if arg == "--target-dir" {
            let value = iter.next().context("缺少 --target-dir 參數")?;
            target_dir = Some(PathBuf::from(value));
        } else if arg == "--staged-dir" {
            let value = iter.next().context("缺少 --staged-dir 參數")?;
            staged_dir = Some(PathBuf::from(value));
        }
    }
    Ok(UpdaterArgs {
        pid: pid.context("未提供 --pid")?,
        target_dir: target_dir.context("未提供 --target-dir")?,
        staged_dir: staged_dir.context("未提供 --staged-dir")?,
    })
}

fn execute_updater_mode(args: &UpdaterArgs) -> i32 {
    if validate_updater_dirs(&args.target_dir, &args.staged_dir).is_err() {
        return 1;
    }

    if !wait_for_process_exit(args.pid, WAIT_PARENT_TIMEOUT_MS) {
        append_updater_log(
            &args.target_dir,
            "等候原 ListenFolio 程序結束逾時，已取消本次替換以避免雙重執行。",
        );
        return 1;
    }
    // Allow Windows image sections and antivirus scanners a brief moment to release locks.
    thread::sleep(Duration::from_millis(200));

    let updates_dir = args.target_dir.join("data").join("updates");
    let backup_dir = updates_dir.join(format!("backup-{}", args.pid));
    let exit_code = match apply_staged_files(&args.staged_dir, &args.target_dir, &backup_dir) {
        Ok(()) => {
            append_updater_log(
                &args.target_dir,
                "更新檔案替換完成，正在重新啟動 ListenFolio。",
            );
            0
        }
        Err(error) => {
            append_updater_log(
                &args.target_dir,
                &format!("更新檔案替換失敗，已還原原版本：{error:#}"),
            );
            1
        }
    };

    relaunch_app(&args.target_dir);
    exit_code
}

fn validate_updater_dirs(target_dir: &Path, staged_dir: &Path) -> Result<()> {
    ensure!(target_dir.is_dir(), "目標資料夾不存在");
    ensure!(staged_dir.is_dir(), "暫存資料夾不存在");
    let updates_root = target_dir.join("data").join("updates");
    let canonical_updates = fs::canonicalize(&updates_root).context("無法解析更新暫存根目錄")?;
    let canonical_staged = fs::canonicalize(staged_dir).context("無法解析更新暫存目錄")?;
    let canonical_target = fs::canonicalize(target_dir).context("無法解析目標目錄")?;
    ensure!(
        canonical_staged != canonical_target && canonical_staged.starts_with(&canonical_updates),
        "暫存資料夾不在應用程式的更新目錄內"
    );
    for name in PACKAGE_FILES {
        let path = staged_dir.join(name);
        ensure!(path.is_file(), "暫存更新缺少必要檔案：{name}");
        verify_pe_header(&path).with_context(|| format!("暫存檔案標頭無效：{name}"))?;
    }
    Ok(())
}

fn apply_staged_files(staged_dir: &Path, target_dir: &Path, backup_dir: &Path) -> Result<()> {
    fs::create_dir_all(backup_dir).context("無法建立還原備份資料夾")?;
    let mut backed_up: Vec<&'static str> = Vec::with_capacity(PACKAGE_FILES.len());
    let mut copied: Vec<&'static str> = Vec::with_capacity(PACKAGE_FILES.len());

    let result = (|| -> Result<()> {
        for &name in &PACKAGE_FILES {
            let current = target_dir.join(name);
            if current.exists() {
                let backup = backup_dir.join(name);
                retry_io(|| fs::rename(&current, &backup))
                    .with_context(|| format!("無法備份原檔案 {name}"))?;
                backed_up.push(name);
            }
        }
        for &name in &PACKAGE_FILES {
            let source = staged_dir.join(name);
            let destination = target_dir.join(name);
            copied.push(name);
            retry_io(|| copy_and_sync(&source, &destination))
                .with_context(|| format!("無法寫入新檔案 {name}"))?;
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
    Err(last_error.unwrap_or_else(|| io::Error::other("檔案操作重試失敗")))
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
        append_updater_log(target_dir, &format!("無法重新啟動 ListenFolio：{error}"));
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
        let _ = writeln!(file, "[更新] {message}");
    }
}

#[cfg(windows)]
fn wait_for_process_exit(pid: u32, timeout_ms: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    // SAFETY: `OpenProcess` returns either NULL or a valid process handle owned by this function.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return true;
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

fn ensure_dir_writable(dir: &Path) -> std::result::Result<(), UpdateError> {
    tempfile::NamedTempFile::new_in(dir)
        .with_context(|| format!("無法寫入應用程式資料夾 {}", dir.display()))
        .map(|_| ())
        .map_err(|err| UpdateError::new(UpdateFailure::NotWritable, err))
}

fn fetch_latest_release_json(
    agent: &ureq::Agent,
) -> std::result::Result<Option<String>, UpdateError> {
    let response = match agent
        .get(LATEST_RELEASE_API)
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(ureq::Error::Status(status @ (403 | 429), _)) => {
            return Err(UpdateError::new(
                UpdateFailure::RateLimited,
                anyhow!("GitHub Releases API 回傳狀態碼 {status}"),
            ));
        }
        Err(ureq::Error::Status(status, _)) => {
            return Err(UpdateError::new(
                UpdateFailure::Generic,
                anyhow!("GitHub Releases API 回傳狀態碼 {status}"),
            ));
        }
        Err(ureq::Error::Transport(transport)) => {
            return Err(UpdateError::new(
                UpdateFailure::Network,
                anyhow!("連線至 GitHub Releases API 失敗：{transport}"),
            ));
        }
    };
    let mut body = String::new();
    response
        .into_reader()
        .take(512 * 1024)
        .read_to_string(&mut body)
        .context("讀取 GitHub Releases 回應失敗")
        .map_err(|err| UpdateError::new(UpdateFailure::Network, err))?;
    Ok(Some(body))
}

fn fetch_checksum_text(
    agent: &ureq::Agent,
    url: &str,
) -> std::result::Result<String, UpdateError> {
    let response = agent.get(url).call().map_err(|error| match error {
        ureq::Error::Status(403 | 429, _) => UpdateError::new(
            UpdateFailure::RateLimited,
            anyhow!("下載校驗檔時觸發 GitHub 速率限制"),
        ),
        ureq::Error::Transport(transport) => UpdateError::new(
            UpdateFailure::Network,
            anyhow!("下載校驗檔時連線失敗：{transport}"),
        ),
        other => UpdateError::new(
            UpdateFailure::Integrity,
            anyhow!("無法取得更新檔校驗資訊：{other}"),
        ),
    })?;
    let mut text = String::new();
    response
        .into_reader()
        .take(64 * 1024)
        .read_to_string(&mut text)
        .context("讀取校驗檔失敗")
        .map_err(|err| UpdateError::new(UpdateFailure::Network, err))?;
    Ok(text)
}

fn parse_release_check(
    json: &str,
    current: SemVer,
    fetch_checksum: impl FnOnce(&str) -> std::result::Result<String, UpdateError>,
) -> std::result::Result<CheckOutcome, UpdateError> {
    let release: GitHubRelease = serde_json::from_str(json)
        .context("GitHub Release JSON 格式無效")
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    if release.draft || release.prerelease {
        return Ok(CheckOutcome::UpToDate);
    }
    let tag = release
        .tag_name
        .as_deref()
        .context("GitHub Release 缺少版本標籤")
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    let remote = SemVer::parse(tag)
        .with_context(|| format!("GitHub Release 版本標籤格式無效：{tag}"))
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    if remote <= current {
        return Ok(CheckOutcome::UpToDate);
    }

    let html_url = release
        .html_url
        .filter(|url| is_trusted_release_url(url, RELEASE_PAGE_PREFIX))
        .unwrap_or_else(|| RELEASES_PAGE_URL.to_owned());

    let checksum_url = release
        .assets
        .iter()
        .find(|asset| {
            CHECKSUM_ASSET_NAMES.contains(&asset.name.as_str())
                && is_trusted_release_url(&asset.browser_download_url, DOWNLOAD_URL_PREFIX)
        })
        .map(|asset| asset.browser_download_url.clone());

    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == WINDOWS_ASSET_NAME)
        .with_context(|| format!("GitHub Release 缺少 {WINDOWS_ASSET_NAME}"))
        .map_err(|err| UpdateError::new(UpdateFailure::Generic, err))?;
    if !is_trusted_release_url(&asset.browser_download_url, DOWNLOAD_URL_PREFIX) {
        return Err(UpdateError::new(
            UpdateFailure::Integrity,
            anyhow!("更新檔下載網址不在官方 GitHub Releases 來源"),
        ));
    }

    let sha256 = resolve_asset_sha256(&asset, checksum_url.as_deref(), fetch_checksum)?;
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
    checksum_url: Option<&str>,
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
    let Some(url) = checksum_url else {
        return Err(UpdateError::new(
            UpdateFailure::Integrity,
            anyhow!("GitHub Release 缺少 {WINDOWS_ASSET_NAME} 的 SHA-256 校驗值"),
        ));
    };
    let text = fetch_checksum(url)?;
    parse_sha256_checksum(&text, WINDOWS_ASSET_NAME)
        .map(|sha| sha.to_ascii_lowercase())
        .ok_or_else(|| {
            UpdateError::new(
                UpdateFailure::Integrity,
                anyhow!("校驗檔缺少有效的 {WINDOWS_ASSET_NAME} SHA-256"),
            )
        })
}

fn parse_sha256_checksum<'a>(content: &'a str, target_name: &str) -> Option<&'a str> {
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
            None if single_line => return Some(first),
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
    let text = format!("{error:#}");
    if text.contains("SHA-256")
        || text.contains("超出預期")
        || text.contains("不完整")
        || text.contains("為空")
    {
        UpdateError::new(UpdateFailure::Integrity, error)
    } else if text.contains("寫入") || text.contains("磁碟") {
        UpdateError::new(UpdateFailure::NotWritable, error)
    } else {
        UpdateError::new(UpdateFailure::Network, error)
    }
}

struct ZipEntryMeta {
    index: usize,
    name: String,
    is_dir: bool,
    declared_size: u64,
}

async fn extract_verified_package(archive: File, destination_dir: &Path) -> Result<()> {
    let reader = AsyncBufReader::new(SyncFile(archive));
    let mut zip = ZipFileReader::new(reader)
        .await
        .context("無法開啟更新壓縮檔")?;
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
        "更新壓縮檔內容項目數量不符（實際 {} 項）",
        entries.len()
    );

    let mut seen = [false; PACKAGE_FILES.len()];
    for entry in entries {
        validate_zip_entry(&entry, &mut seen)?;
        let dest_path = destination_dir.join(&entry.name);
        extract_single_entry(&mut zip, entry.index, &dest_path, MAX_ENTRY_BYTES)
            .await
            .with_context(|| format!("解壓 {} 失敗", entry.name))?;
        verify_pe_header(&dest_path)
            .with_context(|| format!("{} 不是有效的 Windows 執行檔", entry.name))?;
    }

    for (index, &present) in seen.iter().enumerate() {
        ensure!(present, "更新壓縮檔缺少必要檔案：{}", PACKAGE_FILES[index]);
    }
    Ok(())
}

fn validate_zip_entry(entry: &ZipEntryMeta, seen: &mut [bool; PACKAGE_FILES.len()]) -> Result<()> {
    ensure!(!entry.is_dir, "更新壓縮檔不應包含資料夾：{}", entry.name);
    ensure!(
        !entry.name.contains('/') && !entry.name.contains('\\') && !entry.name.contains(".."),
        "更新壓縮檔包含無效路徑：{}",
        entry.name
    );
    let slot = PACKAGE_FILES
        .iter()
        .position(|&expected| expected == entry.name)
        .with_context(|| format!("更新壓縮檔包含未預期的檔案：{}", entry.name))?;
    ensure!(!seen[slot], "更新壓縮檔包含重複項目：{}", entry.name);
    seen[slot] = true;
    ensure!(
        entry.declared_size > 2 && entry.declared_size <= MAX_ENTRY_BYTES,
        "更新壓縮檔項目大小異常：{}",
        entry.name
    );
    Ok(())
}

async fn extract_single_entry(
    zip: &mut ZipFileReader<AsyncBufReader<SyncFile>>,
    entry_index: usize,
    destination: &Path,
    byte_limit: u64,
) -> Result<()> {
    let mut entry_reader = zip.reader_with_entry(entry_index).await?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let count = entry_reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        total = total
            .checked_add(count as u64)
            .context("解壓檔案大小超出上限")?;
        ensure!(total <= byte_limit, "解壓檔案大小超出上限");
        output.write_all(&buffer[..count])?;
    }
    ensure!(total > 2, "解壓檔案過小");
    output.sync_all()?;
    Ok(())
}

fn verify_pe_header(path: &Path) -> Result<()> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 2];
    file.read_exact(&mut header)?;
    ensure!(&header == b"MZ", "缺少 MZ 執行檔標頭");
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
}
