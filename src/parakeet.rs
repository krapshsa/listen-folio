use crate::{
    app_dirs,
    diagnostics::ChildLog,
    mirror::{self, MirrorCandidate, VerifiedDownload},
    model::Check,
    sync_file::SyncFile,
};
use anyhow::{Context, Result, bail, ensure};
use async_zip::base::read::seek::ZipFileReader;
use futures_lite::io::{AsyncReadExt, BufReader as AsyncBufReader};
use listenfolio_transcription::{
    audio,
    transcript::{Segment, Transcript, TranscriptionControl, Word, needs_joining_space},
};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, BufReader, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::Duration,
};
use tempfile::NamedTempFile;

const CLI_ZIP_URL: &str =
    "https://github.com/mudler/parakeet.cpp/releases/download/v0.6.1/parakeet-v0.6.1-bin-win-vulkan-x64.zip";
const CLI_ZIP_BYTES: u64 = 36_194_416;
const CLI_ZIP_SHA256: &str = "1b9adfb041394ebd016865a15699614a3c095876e07e7c3d67669d5a00cdda86";

const CLI_FILE_NAME: &str = "parakeet-cli.exe";
const CLI_BYTES: u64 = 59_839_488;
const CLI_SHA256: &str = "e9c2af94a4e0eb7203afe288c6be2150193c9d105e62e18d1fc73a1a9a544ed1";

const VAD_FILE_NAME: &str = "silero-vad-f16.gguf";
const VAD_BYTES: u64 = 1_264_928;
const VAD_SHA256: &str = "8160489282352accc0e95925c2f6bf3d76fb8f7bccdce5c7e46808cb15e8443c";

const MODEL_FILE_NAME: &str = "tdt-0.6b-v2-q8_0.gguf";
const MODEL_BYTES: u64 = 903_835_936;
const MODEL_SHA256: &str = "2027e2e1a4dc60ccdd8558f93b15e7c0db4ef8895b4e82e889f3a6275d8119c6";

struct HfAsset {
    file_name: &'static str,
    expected_len: u64,
    expected_sha256: &'static str,
}

const VAD_ASSET: HfAsset = HfAsset {
    file_name: VAD_FILE_NAME,
    expected_len: VAD_BYTES,
    expected_sha256: VAD_SHA256,
};

const MODEL_ASSET: HfAsset = HfAsset {
    file_name: MODEL_FILE_NAME,
    expected_len: MODEL_BYTES,
    expected_sha256: MODEL_SHA256,
};

const HF_MIRRORS: &[(&str, &str)] = &[
    (
        "Hugging Face",
        "https://huggingface.co/mudler/parakeet-cpp-gguf/resolve/main",
    ),
    (
        "HF Mirror",
        "https://hf-mirror.com/mudler/parakeet-cpp-gguf/resolve/main",
    ),
];

/// Combined download size of the Vulkan CLI archive, Silero VAD, and TDT 0.6B v2 Q8_0 GGUF.
pub const DOWNLOAD_BYTES: u64 = CLI_ZIP_BYTES + VAD_BYTES + MODEL_BYTES;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParakeetPaths {
    pub cli: PathBuf,
    pub vad: PathBuf,
    pub model: PathBuf,
}

impl ParakeetPaths {
    pub fn from_dir(dir: &Path) -> Self {
        Self {
            cli: dir.join(CLI_FILE_NAME),
            vad: dir.join(VAD_FILE_NAME),
            model: dir.join(MODEL_FILE_NAME),
        }
    }
}

pub fn bundle_dir() -> Result<PathBuf> {
    Ok(app_dirs::data_dir()?.join("models").join("parakeet"))
}

pub fn paths() -> Result<ParakeetPaths> {
    Ok(ParakeetPaths::from_dir(&bundle_dir()?))
}

pub fn is_present() -> bool {
    let Ok(paths) = paths() else {
        return false;
    };
    file_matches_len(&paths.cli, CLI_BYTES)
        && file_matches_len(&paths.vad, VAD_BYTES)
        && file_matches_len(&paths.model, MODEL_BYTES)
}

pub fn check() -> Result<Check> {
    let dir = bundle_dir()?;
    let paths = ParakeetPaths::from_dir(&dir);
    let checks = [
        check_file(&paths.cli, CLI_BYTES, CLI_SHA256)?,
        check_file(&paths.vad, VAD_BYTES, VAD_SHA256)?,
        check_file(&paths.model, MODEL_BYTES, MODEL_SHA256)?,
    ];
    if checks.iter().all(|state| matches!(state, FileCheck::Valid)) {
        return Ok(Check::Verified(dir));
    }
    if checks
        .iter()
        .any(|state| matches!(state, FileCheck::Invalid))
    {
        return Ok(Check::Invalid);
    }
    Ok(Check::Missing)
}

pub fn remove() -> Result<()> {
    let paths = paths()?;
    for path in [&paths.cli, &paths.vad, &paths.model] {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("Failed to delete {}", path.display()));
            }
        }
    }
    if let Ok(dir) = bundle_dir() {
        let _ = fs::remove_dir(dir);
    }
    Ok(())
}

pub fn download(mut progress: impl FnMut(u64)) -> Result<PathBuf> {
    let dir = bundle_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    let paths = ParakeetPaths::from_dir(&dir);
    let mut completed = 0u64;

    if !matches!(check_file(&paths.cli, CLI_BYTES, CLI_SHA256)?, FileCheck::Valid) {
        download_and_extract_cli(&dir, &paths.cli, |bytes| {
            progress(completed.saturating_add(bytes));
        })?;
    }
    completed += CLI_ZIP_BYTES;
    progress(completed);

    ensure_hf_asset(&dir, &paths.vad, &VAD_ASSET, &mut completed, &mut progress)?;
    ensure_hf_asset(&dir, &paths.model, &MODEL_ASSET, &mut completed, &mut progress)?;
    Ok(dir)
}

fn ensure_hf_asset(
    dir: &Path,
    destination: &Path,
    asset: &HfAsset,
    completed: &mut u64,
    progress: &mut impl FnMut(u64),
) -> Result<()> {
    let base = *completed;
    if !matches!(
        check_file(destination, asset.expected_len, asset.expected_sha256)?,
        FileCheck::Valid
    ) {
        download_hf_file(dir, destination, asset, |bytes| {
            progress(base.saturating_add(bytes));
        })?;
    }
    *completed = base.saturating_add(asset.expected_len);
    progress(*completed);
    Ok(())
}

pub fn transcribe(
    paths: &ParakeetPaths,
    input_audio: &Path,
    control: &TranscriptionControl,
    on_ready: impl FnOnce(),
) -> Result<Transcript> {
    ensure!(!control.cancelled(), "Transcription cancelled");
    let workspace = tempfile::tempdir().context("Failed to create Parakeet temporary directory")?;
    let wav_path = workspace.path().join("input.wav");
    let duration = audio::write_pcm16_wav(input_audio, &wav_path, || control.cancelled())?;
    ensure!(!control.cancelled(), "Transcription cancelled");

    let output_path = workspace.path().join("parakeet.json");
    let output_file = File::create(&output_path).context("Failed to create Parakeet output file")?;
    let mut logs = ChildLog::new("Parakeet", workspace.path())?;

    let mut command = Command::new(&paths.cli);
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
        .arg("transcribe")
        .arg("--model")
        .arg(&paths.model)
        .arg("--input")
        .arg(&wav_path)
        .arg("--timestamps")
        .arg("--json")
        .arg("--vad")
        .arg("--vad-model")
        .arg(&paths.vad)
        .arg("--vad-max-seg")
        .arg("15")
        .arg("--vad-trim")
        .arg("0.1")
        .stdin(Stdio::null())
        .stdout(Stdio::from(output_file))
        .stderr(logs.writer()?);

    on_ready();
    let mut child = command.spawn().context("Failed to start Parakeet engine")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let status = crate::child_process::wait_with_log(
        &mut child,
        &mut logs,
        || control.cancelled(),
        |_| true,
    )?
    .context("Parakeet transcription aborted")?;
    check_exit(status, &logs)?;

    let file = File::open(&output_path).context("Parakeet output file not found")?;
    let parsed: ParakeetOutput =
        serde_json::from_reader(BufReader::new(file)).context("Failed to parse Parakeet output")?;
    let transcript = build_transcript(parsed, duration);
    control.set_progress(100);
    Ok(transcript)
}

fn check_exit(status: ExitStatus, output: &ChildLog) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    let detail = output.tail()?;
    if detail.is_empty() {
        bail!("Parakeet execution failed ({status}).");
    }
    bail!("Parakeet execution failed ({status}): {detail}")
}

#[derive(Deserialize)]
struct ParakeetOutput {
    #[serde(default)]
    words: Vec<ParakeetWord>,
}

#[derive(Deserialize)]
struct ParakeetWord {
    w: String,
    start: f64,
    end: f64,
    #[serde(default)]
    conf: Option<f32>,
}

fn clamp_seconds(seconds: f64, limit: Duration) -> Duration {
    if !seconds.is_finite() || seconds <= 0.0 {
        return Duration::ZERO;
    }
    Duration::try_from_secs_f64(seconds)
        .unwrap_or(limit)
        .min(limit)
}

fn build_transcript(output: ParakeetOutput, duration: Duration) -> Transcript {
    let mut words: Vec<Word> = Vec::with_capacity(output.words.len());
    for entry in output.words {
        let text = entry.w.trim().to_owned();
        if text.is_empty() {
            continue;
        }
        let prev_start = words.last().map_or(Duration::ZERO, |word| word.start);
        let start = clamp_seconds(entry.start, duration).max(prev_start);
        let min_end = (start + Duration::from_millis(1)).min(duration);
        let end = clamp_seconds(entry.end, duration)
            .max(min_end)
            .min(duration);
        let space_before = words
            .last()
            .is_some_and(|previous| needs_joining_space(&previous.text, &text));
        words.push(Word {
            text,
            space_before,
            start,
            end,
            confidence: entry
                .conf
                .filter(|score| score.is_finite())
                .map(|score| score.clamp(0.0, 1.0)),
            alternative: None,
        });
    }

    let segments = match (words.first(), words.last()) {
        (Some(first), Some(last)) => vec![Segment {
            start: first.start,
            end: last.end,
            words,
        }],
        _ => Vec::new(),
    };
    Transcript { duration, segments }
}

enum FileCheck {
    Missing,
    Invalid,
    Valid,
}

fn file_matches_len(path: &Path, expected_len: u64) -> bool {
    fs::metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_file() && meta.len() == expected_len)
}

fn check_file(path: &Path, expected_len: u64, expected_sha256: &str) -> Result<FileCheck> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(FileCheck::Missing),
        Err(error) => return Err(error).with_context(|| format!("Failed to open {}", path.display())),
    };
    if file.metadata()?.len() != expected_len {
        return Ok(FileCheck::Invalid);
    }
    if mirror::sha256_reader(file)? != expected_sha256 {
        return Ok(FileCheck::Invalid);
    }
    Ok(FileCheck::Valid)
}

fn download_and_extract_cli(
    dir: &Path,
    destination: &Path,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let mut zip_temp = NamedTempFile::new_in(dir).context("Failed to create Parakeet temporary file")?;
    log::info!(target: "Parakeet", "Downloading Parakeet engine: {CLI_ZIP_URL}");
    let spec = VerifiedDownload {
        url: CLI_ZIP_URL,
        expected_len: CLI_ZIP_BYTES,
        expected_sha256: CLI_ZIP_SHA256,
        log_target: "Parakeet",
    };
    mirror::download_verified_file(spec, zip_temp.as_file_mut(), &mut progress)
        .context("Failed to download Parakeet engine")?;
    zip_temp.as_file_mut().rewind()?;

    let mut extracted_temp =
        NamedTempFile::new_in(dir).context("Failed to create temporary file for Parakeet executable")?;
    futures_lite::future::block_on(extract_cli_from_zip(
        zip_temp.as_file().try_clone()?,
        extracted_temp.as_file_mut(),
    ))?;
    extracted_temp.as_file_mut().rewind()?;
    let actual_len = extracted_temp.as_file().metadata()?.len();
    ensure!(
        actual_len == CLI_BYTES,
        "Parakeet executable size verification failed"
    );
    let actual_sha = mirror::sha256_reader(extracted_temp.as_file().try_clone()?)?;
    ensure!(
        actual_sha == CLI_SHA256,
        "Parakeet executable hash verification failed"
    );
    extracted_temp.as_file().sync_all()?;
    persist(extracted_temp, destination)?;
    Ok(())
}

async fn extract_cli_from_zip(archive: File, output: &mut File) -> Result<()> {
    let reader = AsyncBufReader::new(SyncFile(archive));
    let mut zip = ZipFileReader::new(reader)
        .await
        .context("Failed to open Parakeet archive")?;
    let entry_index = zip
        .file()
        .entries()
        .iter()
        .enumerate()
        .find_map(|(index, entry)| {
            let name = entry.filename().as_str().ok()?;
            let leaf = name.rsplit(['/', '\\']).next()?;
            leaf.eq_ignore_ascii_case(CLI_FILE_NAME).then_some(index)
        })
        .context("parakeet-cli.exe not found in Parakeet archive")?;

    let mut entry_reader = zip.reader_with_entry(entry_index).await?;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        let count = entry_reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        written = written.saturating_add(count as u64);
        ensure!(
            written <= CLI_BYTES,
            "Parakeet executable exceeds expected size"
        );
        output.write_all(&buffer[..count])?;
    }
    Ok(())
}

fn download_hf_file(
    dir: &Path,
    destination: &Path,
    asset: &HfAsset,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let mut temporary = NamedTempFile::new_in(dir).context("Failed to create temporary model file")?;
    let urls: Vec<String> = HF_MIRRORS
        .iter()
        .map(|(_, base)| format!("{base}/{}", asset.file_name))
        .collect();
    let candidates: Vec<MirrorCandidate<'_>> = HF_MIRRORS
        .iter()
        .zip(&urls)
        .map(|((label, _), url)| MirrorCandidate { label, url })
        .collect();
    let order = mirror::order_by_speed(&candidates, "Parakeet");

    let mut last_error = None;
    for index in order {
        let candidate = candidates[index];
        log::info!(
            target: "Parakeet",
            "Downloading {} from {}: {}",
            asset.file_name,
            candidate.label,
            candidate.url
        );
        let spec = VerifiedDownload {
            url: candidate.url,
            expected_len: asset.expected_len,
            expected_sha256: asset.expected_sha256,
            log_target: "Parakeet",
        };
        match mirror::download_verified_file(spec, temporary.as_file_mut(), &mut progress) {
            Ok(_) => {
                temporary.as_file().sync_all().context("Failed to save model")?;
                persist(temporary, destination)?;
                return Ok(());
            }
            Err(error) => {
                log::warn!(
                    target: "Parakeet",
                    "Failed to download {} from {}: {error:#}",
                    asset.file_name,
                    candidate.label
                );
                last_error = Some(error);
            }
        }
    }

    match last_error {
        Some(error) => Err(error).with_context(|| format!("Failed to download {}", asset.file_name)),
        None => bail!("No available Parakeet download mirrors"),
    }
}

fn persist(temporary: NamedTempFile, path: &Path) -> Result<()> {
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("Failed to save {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_transcript_from_parakeet_json_words() {
        let raw = r#"{
            "text": "Character isn't formed.",
            "words": [
                {"w": "Character", "start": 1.04, "end": 1.52, "conf": 0.99},
                {"w": "isn't", "start": 1.52, "end": 1.84, "conf": 1.0},
                {"w": "formed.", "start": 1.84, "end": 2.24, "conf": 0.95}
            ]
        }"#;
        let parsed: ParakeetOutput = serde_json::from_str(raw).unwrap();
        let transcript = build_transcript(parsed, Duration::from_secs(10));
        assert_eq!(transcript.segments.len(), 1);
        let words = &transcript.segments[0].words;
        assert_eq!(words.len(), 3);
        assert_eq!(words[0].text, "Character");
        assert!(!words[0].space_before);
        assert_eq!(words[1].text, "isn't");
        assert!(words[1].space_before);
        assert_eq!(words[1].start, Duration::from_millis(1520));
        assert_eq!(words[2].text, "formed.");
        assert_eq!(words[2].confidence, Some(0.95));
    }

    #[test]
    fn build_transcript_clamps_extreme_floats_and_enforces_monotonic_starts() {
        let raw = r#"{
            "text": "a b c d",
            "words": [
                {"w": "a", "start": -5.0, "end": 2.0, "conf": 0.9},
                {"w": "b", "start": 5.0, "end": 5.5, "conf": 0.8},
                {"w": "c", "start": 3.0, "end": 4.0, "conf": 0.7},
                {"w": "d", "start": 1e30, "end": 1e30, "conf": 1.5}
            ]
        }"#;
        let parsed: ParakeetOutput = serde_json::from_str(raw).unwrap();
        let duration = Duration::from_secs(10);
        let transcript = build_transcript(parsed, duration);
        let words = &transcript.segments[0].words;
        assert_eq!(words.len(), 4);
        assert_eq!(words[0].start, Duration::ZERO);
        assert_eq!(words[2].start, Duration::from_secs(5));
        assert_eq!(words[3].start, duration);
        assert_eq!(words[3].end, duration);
        assert_eq!(words[3].confidence, Some(1.0));
        for pair in words.windows(2) {
            assert!(pair[0].start <= pair[1].start);
        }
    }

    #[test]
    fn asset_sha256_constants_are_valid_hex() {
        for sha in [CLI_ZIP_SHA256, CLI_SHA256, VAD_SHA256, MODEL_SHA256] {
            assert_eq!(sha.len(), 64);
            assert!(sha.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }
}
