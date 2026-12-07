use super::worker::probe;
use anyhow::{Context, Result, ensure};
use async_zip::base::read::seek::ZipFileReader;
use futures_lite::io::{AsyncReadExt, BufReader as AsyncBufReader};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod runtime;

const WORKER: &str = "listenfolio-cuda.exe";
const MAX_PACKAGE: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worker {
    pub(super) executable: PathBuf,
    pub(super) runtime_dir: PathBuf,
}

pub fn available() -> bool {
    cfg!(target_arch = "x86_64") && bundled_worker().is_some()
}

pub fn runtime_version() -> &'static str {
    runtime::VERSION
}

fn bundled_worker() -> Option<PathBuf> {
    let path = crate::app_dirs::executable_dir().ok()?.join(WORKER);
    path.is_file().then_some(path)
}

fn runtime_dir() -> Result<PathBuf> {
    Ok(crate::app_dirs::executable_dir()?
        .join("cuda")
        .join(runtime::VERSION))
}

pub fn installed_worker() -> Option<Worker> {
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    let executable = bundled_worker()?;
    let runtime_dir = runtime_dir().ok()?;
    runtime::is_installed(&runtime_dir).then_some(Worker {
        executable,
        runtime_dir,
    })
}

pub fn enable(mut progress: impl FnMut(u64, Option<u64>)) -> Result<Worker> {
    ensure!(cfg!(target_arch = "x86_64"), "此版本尚未提供 CUDA 加速元件");
    let executable = bundled_worker().context("找不到 CUDA 加速程式，請確認套件完整")?;
    ensure!(
        driver_installed(),
        "找不到 NVIDIA 驅動程式，請安裝相容的驅動程式"
    );
    if let Some(worker) = installed_worker() {
        probe(&worker)?;
        return Ok(worker);
    }
    let target_dir = runtime_dir()?;
    let parent = target_dir.parent().context("找不到 CUDA 目錄")?;
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    let total = runtime::install(staging.path(), &mut progress)?;
    progress(total, Some(total));
    finish_install(executable, staging.path(), &target_dir)
}

fn finish_install(executable: PathBuf, staging: &Path, runtime_dir: &Path) -> Result<Worker> {
    ensure!(runtime::is_installed(staging), "CUDA 加速元件不完整");
    let staged = Worker {
        executable: executable.clone(),
        runtime_dir: staging.to_path_buf(),
    };
    probe(&staged)?;
    if runtime_dir.exists() && !runtime::is_installed(runtime_dir) {
        fs::remove_dir_all(runtime_dir).context("無法清理不完整的 CUDA 目錄")?;
    }
    let installed = Worker {
        executable,
        runtime_dir: runtime_dir.to_path_buf(),
    };
    if let Err(error) = fs::rename(staging, runtime_dir) {
        if !runtime::is_installed(runtime_dir) {
            return Err(error).context("無法安裝 CUDA 加速元件");
        }
        probe(&installed)?;
    }
    Ok(installed)
}

fn request_archive(url: &str) -> Result<ureq::Response> {
    Ok(ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(30))
        .build()
        .get(url)
        .call()?)
}

fn verified_archive(
    (mut reader, byte_limit): (impl Read, u64),
    sha: &str,
    directory: &Path,
    mut progress: impl FnMut(u64),
) -> Result<File> {
    let mut archive = tempfile::tempfile_in(directory)?;
    let mut hash = Sha256::new();
    let mut downloaded = 0;
    let mut buffer = vec![0; 1024 * 1024];
    let mut last_update = Instant::now();
    loop {
        let count = reader.read(&mut buffer).context("下載讀取中斷")?;
        if count == 0 {
            break;
        }
        downloaded += count as u64;
        ensure!(downloaded <= byte_limit, "下載檔案過大");
        archive.write_all(&buffer[..count])?;
        hash.update(&buffer[..count]);
        if last_update.elapsed() >= Duration::from_millis(150) {
            progress(downloaded);
            last_update = Instant::now();
        }
    }
    ensure!(
        format!("{:x}", hash.finalize()).eq_ignore_ascii_case(sha),
        "下載檔案 SHA-256 校驗失敗"
    );
    archive.rewind()?;
    Ok(archive)
}

async fn extract_entry(
    archive: &mut ZipFileReader<AsyncBufReader<async_fs::File>>,
    index: usize,
    size: u64,
    destination: &Path,
) -> Result<()> {
    let mut output = async_fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .await?;
    let stream = archive.reader_without_entry(index).await?;
    let written = futures_lite::io::copy(stream.take(size + 1), &mut output).await?;
    ensure!(written == size, "ZIP 內的檔案大小不符");
    Ok(())
}

fn driver_installed() -> bool {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = [0; 1024];
    // The buffer is writable and its length is supplied in UTF-16 code units.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    length > 0
        && length < buffer.len()
        && PathBuf::from(OsString::from_wide(&buffer[..length]))
            .join("nvcuda.dll")
            .is_file()
}
