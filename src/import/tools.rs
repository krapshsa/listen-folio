use crate::{app_dirs, i18n::Text};
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

mod download;

#[derive(Clone, Copy)]
pub enum Tool {
    Ffmpeg,
    YtDlp,
    QuickJs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolProgress {
    Downloading {
        downloaded: u64,
        total: Option<u64>,
    },
    Installing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Checking,
    Ready,
    UpdateAvailable,
    Missing,
    Unusable,
    Downloading(u64, Option<u64>),
    Installing,
    Failed,
}

impl ToolStatus {
    pub fn is_ready(self) -> bool {
        matches!(self, Self::Ready | Self::UpdateAvailable)
    }

    pub fn is_busy(self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading(..) | Self::Installing
        )
    }

    pub fn is_downloading(self) -> bool {
        matches!(self, Self::Downloading(..) | Self::Installing)
    }
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Ffmpeg, Self::YtDlp, Self::QuickJs];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ffmpeg => "FFmpeg",
            Self::YtDlp => "yt-dlp",
            Self::QuickJs => "QuickJS",
        }
    }

    fn executable(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::Ffmpeg, true) => "ffmpeg.exe",
            (Self::Ffmpeg, false) => "ffmpeg",
            (Self::YtDlp, true) => "yt-dlp.exe",
            (Self::YtDlp, false) => "yt-dlp",
            (Self::QuickJs, true) => "qjs.exe",
            (Self::QuickJs, false) => "qjs",
        }
    }

    fn resolve(self) -> io::Result<Option<PathBuf>> {
        let managed_dir = app_dirs::tools_dir()?;
        Ok(find_managed_executable(&managed_dir, self.executable()))
    }

    pub fn download(self, progress: impl FnMut(ToolProgress)) -> Result<()> {
        download::install(self, progress)
    }

    pub(crate) fn command(self) -> Result<Command> {
        let path = self.resolve()?.with_context(|| match self {
            Self::Ffmpeg => Text::FfmpegMissing,
            Self::YtDlp => Text::YtDlpMissing,
            Self::QuickJs => Text::QuickJsMissing,
        })?;
        Self::command_at(&path)
    }

    pub(crate) fn js_runtime_arg() -> Result<Option<OsString>> {
        let Some(path) = Self::QuickJs.resolve()? else {
            return Ok(None);
        };
        let mut arg = OsString::from("quickjs:");
        arg.push(std::path::absolute(&path)?);
        Ok(Some(arg))
    }

    fn command_at(path: &Path) -> Result<Command> {
        // Resolve relative paths before yt-dlp changes its working directory.
        let mut command = Command::new(std::path::absolute(path)?);
        command.stdin(Stdio::null());
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        Ok(command)
    }

    pub fn check(self) -> ToolStatus {
        let label = self.label();
        match self
            .resolve()
            .map_err(Into::into)
            .and_then(|path| path.map(|path| self.probe(&path)).transpose())
        {
            Ok(Some(details)) => {
                log::info!(target: "Tools", "{label} ready: {details}");
                ToolStatus::Ready
            }
            Ok(None) => {
                log::info!(target: "Tools", "{label} not found in tools directory.");
                ToolStatus::Missing
            }
            Err(error) => {
                log::warn!(target: "Tools", "{label} unusable: {error:#}");
                ToolStatus::Unusable
            }
        }
    }

    pub fn check_update(self) -> bool {
        let label = self.label();
        let path = match self.resolve() {
            Ok(Some(path)) => path,
            Ok(None) => return false,
            Err(error) => {
                log::warn!(target: "Tools", "Failed to locate {label} for update check: {error}");
                return false;
            }
        };
        match download::has_update(self, &path) {
            Ok(true) => {
                log::info!(target: "Tools", "Update available for {label}.");
                true
            }
            Ok(false) => {
                log::info!(target: "Tools", "{label} is up to date.");
                false
            }
            Err(error) => {
                log::warn!(target: "Tools", "Failed to check updates for {label}: {error:#}");
                false
            }
        }
    }

    fn probe(self, path: &Path) -> Result<String> {
        match self {
            Self::Ffmpeg => probe_ffmpeg(path),
            Self::YtDlp => probe_yt_dlp(path),
            Self::QuickJs => probe_quickjs(path),
        }
    }
}

fn find_managed_executable(managed_dir: &Path, name: &str) -> Option<PathBuf> {
    let path = managed_dir.join(name);
    path.is_file().then_some(path)
}

pub(super) fn ffmpeg_release_version(path: &Path) -> Result<Option<String>> {
    let output = probe_output(Tool::command_at(path)?.arg("-version"))?;
    Ok(parse_ffmpeg_release_version(&output).map(str::to_owned))
}

fn parse_ffmpeg_release_version(output: &str) -> Option<&str> {
    let first_line = output.lines().next()?.trim();
    let rest = first_line.strip_prefix("ffmpeg version ")?;
    let token = rest.split_whitespace().next()?;
    let version = token
        .trim_start_matches(['v', 'V', 'n', 'N'])
        .split('-')
        .next()?;
    is_release_version(version).then_some(version)
}

pub(super) fn is_release_version(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 24
        && value.contains('.')
        && value
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn probe_ffmpeg(path: &Path) -> Result<String> {
    let output = probe_output(Tool::command_at(path)?.args([
        "-hide_banner",
        "-h",
        "encoder=libmp3lame",
    ]))?;
    ensure!(
        output
            .lines()
            .any(|line| line.starts_with("Encoder libmp3lame [")),
        "FFmpeg is missing the libmp3lame encoder"
    );
    Ok("libmp3lame supported".into())
}

fn probe_yt_dlp(path: &Path) -> Result<String> {
    let output = probe_output(Tool::command_at(path)?.args([
        "--ignore-config",
        "--no-plugin-dirs",
        "--version",
    ]))?;
    output
        .lines()
        .map(str::trim)
        .find(|line| {
            let mut parts = line.split('.');
            [4, 2, 2].into_iter().all(|width| {
                parts.next().is_some_and(|part| {
                    part.len() == width && part.bytes().all(|byte| byte.is_ascii_digit())
                })
            })
        })
        .map(str::to_owned)
        .context("yt-dlp did not return a version")
}

fn probe_quickjs(path: &Path) -> Result<String> {
    let output = probe_output(Tool::command_at(path)?.args(["-e", "print('ok')"]))?;
    ensure!(
        output.lines().any(|line| line.trim() == "ok"),
        "QuickJS did not return expected output"
    );
    Ok("JavaScript execution ok".into())
}

fn probe_output(command: &mut Command) -> Result<String> {
    let mut output = tempfile::tempfile()?;
    let mut child = command
        .stdout(output.try_clone()?)
        .stderr(output.try_clone()?)
        .spawn()
        .context("Failed to start probe command")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < Duration::from_secs(8) => {
                thread::sleep(Duration::from_millis(40));
            }
            outcome => {
                let _ = child.kill();
                let _ = child.wait();
                outcome?;
                bail!("Probe command timed out");
            }
        }
    };
    ensure!(status.success(), "Probe command failed ({status})");
    output.rewind()?;
    let mut bytes = Vec::new();
    output.take(64 * 1024).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffmpeg_release_version_and_skips_git_snapshots() {
        assert_eq!(
            parse_ffmpeg_release_version(
                "ffmpeg version 9.1-essentials_build-www.gyan.dev Copyright (c) 2000-2026"
            ),
            Some("9.1")
        );
        assert_eq!(
            parse_ffmpeg_release_version("ffmpeg version 7.1.1-essentials_build-www.gyan.dev"),
            Some("7.1.1")
        );
        assert_eq!(
            parse_ffmpeg_release_version(
                "ffmpeg version 2026-04-01-git-abcdef-essentials_build-www.gyan.dev"
            ),
            None
        );
    }

    #[test]
    fn resolves_only_from_managed_tools_directory() {
        let managed = tempfile::tempdir().unwrap();
        let name = Tool::QuickJs.executable();
        assert_eq!(find_managed_executable(managed.path(), name), None);

        let installed = managed.path().join(name);
        std::fs::write(&installed, []).unwrap();
        assert_eq!(
            find_managed_executable(managed.path(), name),
            Some(installed)
        );
    }
}
