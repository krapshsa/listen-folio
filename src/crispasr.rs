use crate::{
    app_dirs,
    diagnostics::ChildLog,
    mirror::{self, VerifiedDownload},
    sync_file::SyncFile,
};
use anyhow::{Context, Result, bail, ensure};
use async_zip::base::read::seek::ZipFileReader;
use futures_lite::io::{AsyncReadExt, BufReader as AsyncBufReader};
use listenfolio_transcription::transcript::{
    Segment, Transcript, TranscriptionControl, TranscriptionHints, Word, needs_joining_space,
};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufReader, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::Duration,
};
use tempfile::NamedTempFile;

const VULKAN_ZIP_URL: &str = "https://github.com/CrispStrobe/CrispASR/releases/download/v0.8.59/crispasr-windows-x86_64-vulkan.zip";
const VULKAN_ZIP_BYTES: u64 = 38_182_166;
const VULKAN_ZIP_SHA256: &str =
    "08c555326f17cef477829241e02f81687072869ec77db4f99964fef4daf93392";

const CPU_ZIP_URL: &str = "https://github.com/CrispStrobe/CrispASR/releases/download/v0.8.59/crispasr-windows-x86_64-cpu.zip";
const CPU_ZIP_BYTES: u64 = 9_998_643;
const CPU_ZIP_SHA256: &str =
    "e1e5ecb3e3bf11abedc8480a55238b98b39b2b9cf9cc60916dd550e4108a27dd";

const CLI_FILE_NAME: &str = "crispasr.exe";
const MAX_HOTWORDS: usize = 32;

#[derive(Clone, Copy)]
struct BundledFile {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

const VULKAN_FILES: &[BundledFile] = &[
    BundledFile {
        name: "crispasr.exe",
        bytes: 17_263_616,
        sha256: "1793d03f14533785aaa1db6346d1d102a4863c6a156f0d28f159172e21ca76c0",
    },
    BundledFile {
        name: "crispasr.dll",
        bytes: 19_321_344,
        sha256: "e0668f688a1b278feb84caa30f295a6ea526883d851c544ae491b2cd2d60d472",
    },
    BundledFile {
        name: "ggml.dll",
        bytes: 62_464,
        sha256: "675a1c56c743ac56db6abb4be9c9ab1c7cec06b59f6a2e7a7cb36b0d0a558653",
    },
    BundledFile {
        name: "ggml-base.dll",
        bytes: 738_816,
        sha256: "649bf6ad80271a058e606a018ab92c261c24719363ccfa993c36774aae9d4441",
    },
    BundledFile {
        name: "ggml-cpu.dll",
        bytes: 1_182_208,
        sha256: "0cb79accffac8fe84873f1282b46f74a3b34509c7b10e6f19179d4dce9201ad9",
    },
    BundledFile {
        name: "ggml-vulkan.dll",
        bytes: 45_093_888,
        sha256: "683bbbfb27b6e58c101aaf998d27c0a863f51d2a2c2161a374b7d0104a68781f",
    },
];

const CPU_FILES: &[BundledFile] = &[
    BundledFile {
        name: "crispasr.exe",
        bytes: 21_148_672,
        sha256: "8a6d224a2ba50ca311f2a1107fc18e6dcfe9c8c31417e027334076036fc422f9",
    },
    BundledFile {
        name: "openblas.dll",
        bytes: 1_778_688,
        sha256: "0bca324c0887c257547c245a14403f3735b3c0ca1aa7e82ca093adc46542670b",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineFlavor {
    Vulkan,
    Cpu,
}

impl EngineFlavor {
    pub const fn preferred(use_vulkan: bool) -> Self {
        if use_vulkan { Self::Vulkan } else { Self::Cpu }
    }

    pub const fn zip_bytes(self) -> u64 {
        match self {
            Self::Vulkan => VULKAN_ZIP_BYTES,
            Self::Cpu => CPU_ZIP_BYTES,
        }
    }

    const fn zip_url(self) -> &'static str {
        match self {
            Self::Vulkan => VULKAN_ZIP_URL,
            Self::Cpu => CPU_ZIP_URL,
        }
    }

    const fn zip_sha256(self) -> &'static str {
        match self {
            Self::Vulkan => VULKAN_ZIP_SHA256,
            Self::Cpu => CPU_ZIP_SHA256,
        }
    }

    const fn files(self) -> &'static [BundledFile] {
        match self {
            Self::Vulkan => VULKAN_FILES,
            Self::Cpu => CPU_FILES,
        }
    }

    const fn dir_name(self) -> &'static str {
        match self {
            Self::Vulkan => "engine-vulkan",
            Self::Cpu => "engine-cpu",
        }
    }
}

pub enum EngineCheck {
    Missing,
    Invalid,
    Verified(PathBuf),
}

pub fn models_root() -> Result<PathBuf> {
    Ok(app_dirs::data_dir()?.join("models").join("transcribe2"))
}

fn engine_dir(flavor: EngineFlavor) -> Result<PathBuf> {
    Ok(models_root()?.join(flavor.dir_name()))
}

pub fn executable_path(flavor: EngineFlavor) -> Result<PathBuf> {
    Ok(engine_dir(flavor)?.join(CLI_FILE_NAME))
}

pub fn is_engine_present(flavor: EngineFlavor) -> bool {
    let Ok(dir) = engine_dir(flavor) else {
        return false;
    };
    flavor.files().iter().all(|file| {
        fs::metadata(dir.join(file.name))
            .ok()
            .is_some_and(|meta| meta.is_file() && meta.len() == file.bytes)
    })
}

pub fn check_engine(flavor: EngineFlavor) -> Result<EngineCheck> {
    let dir = engine_dir(flavor)?;
    let mut any_missing = false;
    for file in flavor.files() {
        match mirror::verify_file_sha256(&dir.join(file.name), file.bytes, file.sha256)? {
            mirror::FileVerify::Valid => {}
            mirror::FileVerify::Missing => any_missing = true,
            mirror::FileVerify::Invalid => return Ok(EngineCheck::Invalid),
        }
    }
    if any_missing {
        Ok(EngineCheck::Missing)
    } else {
        Ok(EngineCheck::Verified(dir.join(CLI_FILE_NAME)))
    }
}

pub fn ensure_engine(flavor: EngineFlavor, mut progress: impl FnMut(u64)) -> Result<PathBuf> {
    if let EngineCheck::Verified(exe) = check_engine(flavor)? {
        progress(flavor.zip_bytes());
        return Ok(exe);
    }
    let dir = engine_dir(flavor)?;
    fs::create_dir_all(&dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    download_and_extract_engine(flavor, &dir, progress)?;
    Ok(dir.join(CLI_FILE_NAME))
}

pub fn remove_all_engines() -> Result<()> {
    for flavor in [EngineFlavor::Vulkan, EngineFlavor::Cpu] {
        let dir = engine_dir(flavor)?;
        if dir.exists() {
            fs::remove_dir_all(&dir)
                .with_context(|| format!("Failed to remove {}", dir.display()))?;
        }
    }
    if let Ok(root) = models_root() {
        let _ = fs::remove_dir(root);
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct TranscribeOptions<'a> {
    pub executable: &'a Path,
    pub model: &'a Path,
    pub input_audio: &'a Path,
    pub duration: Option<Duration>,
    pub hints: &'a TranscriptionHints,
    pub use_gpu: bool,
    pub cpu_threads: usize,
}

pub fn transcribe(
    options: TranscribeOptions<'_>,
    control: &TranscriptionControl,
    on_ready: impl FnOnce(),
) -> Result<Transcript> {
    ensure!(!control.cancelled(), "Transcription cancelled");
    let workspace = tempfile::tempdir().context("Failed to create Transcribe 2.0 workspace")?;
    let output_prefix = workspace.path().join("output");
    let output_json = workspace.path().join("output.json");
    let mut logs = ChildLog::new("Transcribe2", workspace.path())?;

    let mut command = Command::new(options.executable);
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    // In-place KV cache view accelerates Vulkan decoding ~11.5x with byte-identical output.
    command.env("CRISPASR_COHERE_V2_VIEW_KV", "1");
    command
        .arg("--backend")
        .arg("cohere_v2")
        .arg("-m")
        .arg(options.model)
        .arg("-f")
        .arg(options.input_audio)
        .arg("-l")
        .arg("auto")
        .arg("--transcript-mode")
        .arg("clean")
        .arg("-ojf")
        .arg("-of")
        .arg(&output_prefix);

    if !options.use_gpu {
        let threads = inference_threads(options.cpu_threads);
        command.arg("-ng").arg("-t").arg(threads.to_string());
    }
    if let Some(hotwords) = format_hotwords(options.hints) {
        log::info!(target: "Transcribe2", "Passing hotwords to decoder: {hotwords}");
        command.arg("--hotwords").arg(hotwords);
    }

    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(logs.writer()?);

    on_ready();
    let mut child = command
        .spawn()
        .context("Failed to start Transcribe 2.0 engine")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let status = crate::child_process::wait_with_log(
        &mut child,
        &mut logs,
        || control.cancelled(),
        |_| true,
    )?
    .context("Transcribe 2.0 execution aborted")?;
    check_exit(status, &logs)?;

    let file = File::open(&output_json).context("Transcribe 2.0 output JSON not found")?;
    let parsed: CrispOutput = serde_json::from_reader(BufReader::new(file))
        .context("Failed to parse Transcribe 2.0 output")?;
    let transcript = build_transcript(parsed, options.duration);
    control.set_progress(100);
    Ok(transcript)
}

fn inference_threads(logical_threads: usize) -> usize {
    if logical_threads <= 4 {
        logical_threads.max(1)
    } else {
        (logical_threads / 2).clamp(4, 8)
    }
}

fn format_hotwords(hints: &TranscriptionHints) -> Option<String> {
    let mut seen = HashSet::new();
    let mut terms = Vec::new();
    for raw in &hints.terms {
        let cleaned: String = raw
            .chars()
            .filter(|ch| !matches!(ch, ',' | '\r' | '\n' | '\0'))
            .collect();
        let trimmed = cleaned.trim();
        if trimmed.chars().count() < 2 {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            terms.push(trimmed.to_owned());
            if terms.len() >= MAX_HOTWORDS {
                break;
            }
        }
    }
    (!terms.is_empty()).then(|| terms.join(","))
}

fn check_exit(status: ExitStatus, output: &ChildLog) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    let detail = output.tail()?;
    if detail.is_empty() {
        bail!("Transcribe 2.0 failed ({status}).");
    }
    bail!("Transcribe 2.0 failed ({status}): {detail}")
}

#[derive(Deserialize)]
struct CrispOutput {
    #[serde(default)]
    transcription: Vec<CrispSegment>,
}

#[derive(Deserialize)]
struct CrispSegment {
    #[serde(default)]
    words: Vec<CrispWord>,
    #[serde(default)]
    tokens: Vec<CrispToken>,
}

#[derive(Deserialize)]
struct CrispWord {
    text: String,
    offsets: CrispOffsets,
}

#[derive(Deserialize)]
struct CrispOffsets {
    from: i64,
    to: i64,
}

#[derive(Deserialize)]
struct CrispToken {
    text: String,
    #[serde(default)]
    p: Option<f32>,
}

fn millis_clamped(ms: i64, limit: Option<Duration>) -> Duration {
    let dur = Duration::from_millis(ms.max(0) as u64);
    match limit {
        Some(max) => dur.min(max),
        None => dur,
    }
}

fn align_token_confidence(words: &[CrispWord], tokens: &[CrispToken]) -> Vec<Option<f32>> {
    let mut confidences = Vec::with_capacity(words.len());
    let mut target = String::new();
    let mut acc = String::new();
    let mut tok_idx = 0usize;
    for word in words {
        target.clear();
        target.extend(word.text.chars().filter(|ch| !ch.is_whitespace()));
        if target.is_empty() {
            confidences.push(None);
            continue;
        }
        acc.clear();
        let mut lexical_min_p: Option<f32> = None;
        let mut fallback_min_p: Option<f32> = None;
        let saved_idx = tok_idx;
        while tok_idx < tokens.len() && acc.len() < target.len() {
            let token = &tokens[tok_idx];
            if let Some(p) = token.p.filter(|score| score.is_finite()) {
                let clamped = p.clamp(0.0, 1.0);
                fallback_min_p = Some(fallback_min_p.map_or(clamped, |cur| cur.min(clamped)));
                if token.text.chars().any(char::is_alphanumeric) {
                    lexical_min_p = Some(lexical_min_p.map_or(clamped, |cur| cur.min(clamped)));
                }
            }
            acc.extend(
                token
                    .text
                    .chars()
                    .filter(|&ch| ch != '\u{2581}' && !ch.is_whitespace()),
            );
            tok_idx += 1;
            if acc == target {
                break;
            }
        }
        if acc == target {
            confidences.push(lexical_min_p.or(fallback_min_p));
        } else {
            tok_idx = saved_idx;
            confidences.push(None);
        }
    }
    confidences
}

fn build_transcript(output: CrispOutput, known_duration: Option<Duration>) -> Transcript {
    let mut words: Vec<Word> = Vec::new();
    for segment in output.transcription {
        let confidences = align_token_confidence(&segment.words, &segment.tokens);
        for (entry, confidence) in segment.words.into_iter().zip(confidences) {
            let text = entry.text.trim().to_owned();
            if text.is_empty() {
                continue;
            }
            let prev_start = words.last().map_or(Duration::ZERO, |word| word.start);
            let start = millis_clamped(entry.offsets.from, known_duration).max(prev_start);
            let min_end = match known_duration {
                Some(limit) => (start + Duration::from_millis(1)).min(limit),
                None => start + Duration::from_millis(1),
            };
            let end = millis_clamped(entry.offsets.to, known_duration).max(min_end);
            let space_before = words
                .last()
                .is_some_and(|previous| needs_joining_space(&previous.text, &text));
            words.push(Word {
                text,
                space_before,
                start,
                end,
                confidence,
                alternative: None,
            });
        }
    }

    let duration = known_duration
        .or_else(|| words.last().map(|word| word.end))
        .unwrap_or(Duration::ZERO);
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

fn download_and_extract_engine(
    flavor: EngineFlavor,
    dir: &Path,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let mut zip_temp =
        NamedTempFile::new_in(dir).context("Failed to create Transcribe 2.0 archive temp file")?;
    log::info!(
        target: "Transcribe2",
        "Downloading CrispASR runtime: {}",
        flavor.zip_url()
    );
    let spec = VerifiedDownload {
        url: flavor.zip_url(),
        expected_len: flavor.zip_bytes(),
        expected_sha256: flavor.zip_sha256(),
        log_target: "Transcribe2",
    };
    mirror::download_verified_file(spec, zip_temp.as_file_mut(), &mut progress)
        .context("Failed to download CrispASR runtime")?;
    zip_temp.as_file_mut().rewind()?;

    for bundled in flavor.files() {
        let mut extracted_temp = NamedTempFile::new_in(dir)
            .with_context(|| format!("Failed to create temp file for {}", bundled.name))?;
        futures_lite::future::block_on(extract_named_file(
            zip_temp.as_file().try_clone()?,
            bundled.name,
            bundled.bytes,
            extracted_temp.as_file_mut(),
        ))?;
        extracted_temp.as_file_mut().rewind()?;
        let actual_len = extracted_temp.as_file().metadata()?.len();
        ensure!(
            actual_len == bundled.bytes,
            "{} size verification failed",
            bundled.name
        );
        let actual_sha = mirror::sha256_reader(extracted_temp.as_file().try_clone()?)?;
        ensure!(
            actual_sha == bundled.sha256,
            "{} hash verification failed",
            bundled.name
        );
        extracted_temp.as_file().sync_all()?;
        extracted_temp
            .persist(dir.join(bundled.name))
            .map_err(|error| error.error)
            .with_context(|| format!("Failed to save {}", bundled.name))?;
    }
    Ok(())
}

async fn extract_named_file(
    archive: File,
    target_name: &str,
    max_bytes: u64,
    output: &mut File,
) -> Result<()> {
    let reader = AsyncBufReader::new(SyncFile(archive));
    let mut zip = ZipFileReader::new(reader)
        .await
        .context("Failed to open CrispASR archive")?;
    let entry_index = zip
        .file()
        .entries()
        .iter()
        .enumerate()
        .find_map(|(index, entry)| {
            let name = entry.filename().as_str().ok()?;
            let leaf = name.rsplit(['/', '\\']).next()?;
            leaf.eq_ignore_ascii_case(target_name).then_some(index)
        })
        .with_context(|| format!("{target_name} not found in CrispASR archive"))?;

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
            written <= max_bytes,
            "{target_name} exceeds expected size"
        );
        output.write_all(&buffer[..count])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_crispasr_words_and_aligns_sentencepiece_confidences() {
        let raw = r#"{
            "transcription": [{
                "words": [
                    {"text": "Character", "offsets": {"from": 1040, "to": 1520}},
                    {"text": "isn't", "offsets": {"from": 1520, "to": 1840}},
                    {"text": "formed.", "offsets": {"from": 1840, "to": 2240}}
                ],
                "tokens": [
                    {"text": "\u2581Character", "p": 0.99},
                    {"text": "\u2581isn", "p": 0.72},
                    {"text": "'t", "p": 0.95},
                    {"text": "\u2581formed", "p": 0.98},
                    {"text": ".", "p": 0.88}
                ]
            }]
        }"#;
        let parsed: CrispOutput = serde_json::from_str(raw).unwrap();
        let transcript = build_transcript(parsed, Some(Duration::from_secs(10)));
        assert_eq!(transcript.segments.len(), 1);
        let words = &transcript.segments[0].words;
        assert_eq!(words.len(), 3);
        assert_eq!(words[0].text, "Character");
        assert!(!words[0].space_before);
        assert_eq!(words[0].confidence, Some(0.99));
        assert_eq!(words[1].text, "isn't");
        assert!(words[1].space_before);
        assert_eq!(words[1].start, Duration::from_millis(1520));
        assert_eq!(words[1].confidence, Some(0.72));
        assert_eq!(words[2].text, "formed.");
        assert_eq!(words[2].confidence, Some(0.98));
    }

    #[test]
    fn ignores_punctuation_token_confidence_when_word_has_lexical_tokens() {
        let raw = r#"{
            "transcription": [{
                "words": [
                    {"text": "foursome,", "offsets": {"from": 100, "to": 500}},
                    {"text": "isn't", "offsets": {"from": 500, "to": 900}},
                    {"text": "...", "offsets": {"from": 900, "to": 1000}}
                ],
                "tokens": [
                    {"text": "\u2581foursome", "p": 0.99},
                    {"text": ",", "p": 0.48},
                    {"text": "\u2581isn", "p": 0.72},
                    {"text": "'t", "p": 0.95},
                    {"text": "\u2581...", "p": 0.54}
                ]
            }]
        }"#;
        let parsed: CrispOutput = serde_json::from_str(raw).unwrap();
        let transcript = build_transcript(parsed, Some(Duration::from_secs(5)));
        let words = &transcript.segments[0].words;
        assert_eq!(words.len(), 3);
        assert_eq!(words[0].text, "foursome,");
        assert_eq!(words[0].confidence, Some(0.99));
        assert_eq!(words[1].text, "isn't");
        assert_eq!(words[1].confidence, Some(0.72));
        assert_eq!(words[2].text, "...");
        assert_eq!(words[2].confidence, Some(0.54));
    }

    #[test]
    fn enforces_monotonic_clamped_timestamps() {
        let raw = r#"{
            "transcription": [{
                "words": [
                    {"text": "a", "offsets": {"from": -100, "to": 500}},
                    {"text": "b", "offsets": {"from": 4000, "to": 4500}},
                    {"text": "c", "offsets": {"from": 3000, "to": 3500}},
                    {"text": "d", "offsets": {"from": 99000, "to": 99500}}
                ]
            }]
        }"#;
        let parsed: CrispOutput = serde_json::from_str(raw).unwrap();
        let duration = Duration::from_secs(10);
        let transcript = build_transcript(parsed, Some(duration));
        let words = &transcript.segments[0].words;
        assert_eq!(words[0].start, Duration::ZERO);
        assert_eq!(words[2].start, Duration::from_secs(4));
        assert_eq!(words[3].start, duration);
        assert_eq!(words[3].end, duration);
    }

    #[test]
    fn format_hotwords_sanitizes_and_deduplicates() {
        let hints = TranscriptionHints {
            terms: vec![
                "Anthropic".into(),
                "anthropic".into(),
                "A".into(),
                "Jensen, Huang\n".into(),
            ],
            phrases: Vec::new(),
        };
        assert_eq!(
            format_hotwords(&hints).as_deref(),
            Some("Anthropic,Jensen Huang")
        );
    }

    #[test]
    fn sha256_constants_are_valid_hex() {
        for sha in [VULKAN_ZIP_SHA256, CPU_ZIP_SHA256]
            .into_iter()
            .chain(VULKAN_FILES.iter().map(|f| f.sha256))
            .chain(CPU_FILES.iter().map(|f| f.sha256))
        {
            assert_eq!(sha.len(), 64);
            assert!(sha.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }
}
