use crate::{
    app_dirs,
    diagnostics::ChildLog,
    mirror::{self, VerifiedDownload},
    sync_file::SyncFile,
};
use anyhow::{Context, Result, bail, ensure};
use async_zip::base::read1::{ZipOptions, seek::ZipArchiveReader};
use futures_lite::io::{AsyncReadExt, BufReader as AsyncBufReader};
use listenfolio_transcription::transcript::{
    Segment, Transcript, TranscriptionControl, TranscriptionHints, Word, needs_joining_space,
    split_word_pieces,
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
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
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

const MAX_INTERPOLATED_CHAR_MS: i64 = 400;

#[derive(Deserialize)]
struct CrispOutput {
    #[serde(default)]
    transcription: Vec<CrispSegment>,
}

#[derive(Deserialize)]
struct CrispSegment {
    #[serde(default)]
    text: String,
    #[serde(default)]
    offsets: Option<CrispOffsets>,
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

#[derive(Clone, Copy, Deserialize)]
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

#[derive(Clone, Copy)]
struct CharTiming {
    from: i64,
    to: i64,
    interpolated: bool,
}

#[derive(Clone, Copy)]
struct TokenChar {
    ch: char,
    confidence: Option<f32>,
    is_lexical: bool,
}

fn millis_clamped(ms: i64, limit: Option<Duration>) -> Duration {
    let dur = Duration::from_millis(ms.max(0) as u64);
    match limit {
        Some(max) => dur.min(max),
        None => dur,
    }
}

fn decode_byte_fallback_token(text: &str) -> Option<u8> {
    let hex = text.strip_prefix("<0x")?.strip_suffix('>')?;
    (hex.len() == 2)
        .then(|| u8::from_str_radix(hex, 16).ok())
        .flatten()
}

fn decode_token_chars(tokens: &[CrispToken]) -> Vec<TokenChar> {
    let mut out = Vec::new();
    let mut pending_bytes: Vec<u8> = Vec::new();
    let mut pending_min_p: Option<f32> = None;

    let flush_pending =
        |pending_bytes: &mut Vec<u8>, pending_min_p: &mut Option<f32>, out: &mut Vec<TokenChar>| {
            if pending_bytes.is_empty() {
                return;
            }
            let min_p = pending_min_p.take();
            for ch in String::from_utf8_lossy(pending_bytes).chars() {
                if !ch.is_whitespace() {
                    out.push(TokenChar {
                        ch,
                        confidence: min_p,
                        is_lexical: ch.is_alphanumeric(),
                    });
                }
            }
            pending_bytes.clear();
        };

    for token in tokens {
        let score = token
            .p
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0));
        if let Some(byte) = decode_byte_fallback_token(&token.text) {
            pending_bytes.push(byte);
            if let Some(s) = score {
                pending_min_p = Some(pending_min_p.map_or(s, |cur| cur.min(s)));
            }
            if std::str::from_utf8(&pending_bytes).is_ok() {
                flush_pending(&mut pending_bytes, &mut pending_min_p, &mut out);
            }
            continue;
        }
        flush_pending(&mut pending_bytes, &mut pending_min_p, &mut out);
        let token_has_alnum = token.text.chars().any(char::is_alphanumeric);
        for ch in token
            .text
            .chars()
            .filter(|&ch| ch != '\u{2581}' && !ch.is_whitespace())
        {
            out.push(TokenChar {
                ch,
                confidence: score,
                is_lexical: token_has_alnum && ch.is_alphanumeric(),
            });
        }
    }
    flush_pending(&mut pending_bytes, &mut pending_min_p, &mut out);
    out
}

fn chars_match(left: char, right: char) -> bool {
    left == right || left.eq_ignore_ascii_case(&right)
}

fn align_char_confidences(
    text_non_ws: &[(usize, char)],
    tokens: &[CrispToken],
) -> Vec<Option<(f32, bool)>> {
    let token_chars = decode_token_chars(tokens);
    let mut out = vec![None; text_non_ws.len()];
    let mut tok_idx = 0usize;
    for (idx, &(_, ch)) in text_non_ws.iter().enumerate() {
        let end = (tok_idx + 6).min(token_chars.len());
        if let Some(offset) = token_chars[tok_idx..end]
            .iter()
            .position(|tc| chars_match(tc.ch, ch))
        {
            let matched = token_chars[tok_idx + offset];
            if let Some(score) = matched.confidence {
                out[idx] = Some((score, matched.is_lexical));
            }
            tok_idx += offset + 1;
        }
    }
    out
}

fn align_char_timestamps(
    text_non_ws: &[(usize, char)],
    crisp_words: &[CrispWord],
    segment_offsets: Option<CrispOffsets>,
) -> Vec<Option<CharTiming>> {
    let mut timings: Vec<Option<CharTiming>> = vec![None; text_non_ws.len()];
    let mut cursor = 0usize;
    let mut matched_indices = Vec::new();
    let mut word_chars = Vec::new();

    for word in crisp_words {
        word_chars.clear();
        word_chars.extend(word.text.chars().filter(|ch| !ch.is_whitespace()));
        if word_chars.is_empty() {
            continue;
        }
        let first_lookahead = if word_chars.len() == 1 { 8 } else { 24 };
        matched_indices.clear();
        let mut scan = cursor;
        let mut all_matched = true;
        for (k, &wc) in word_chars.iter().enumerate() {
            let lookahead = if k == 0 { first_lookahead } else { 4 };
            let limit = (scan + lookahead).min(text_non_ws.len());
            if let Some(rel) = text_non_ws[scan..limit]
                .iter()
                .position(|&(_, ch)| chars_match(ch, wc))
            {
                let idx = scan + rel;
                matched_indices.push(idx);
                scan = idx + 1;
            } else {
                all_matched = false;
                break;
            }
        }
        if all_matched && !matched_indices.is_empty() {
            let count = matched_indices.len() as i64;
            let from = word.offsets.from.max(0);
            let to = word.offsets.to.max(from);
            let span = to - from;
            for (k, &idx) in matched_indices.iter().enumerate() {
                let c_from = from + span * (k as i64) / count;
                let c_to = from + span * ((k as i64) + 1) / count;
                timings[idx] = Some(CharTiming {
                    from: c_from,
                    to: c_to.max(c_from),
                    interpolated: false,
                });
            }
            cursor = scan;
        }
    }

    if timings.iter().all(Option::is_none)
        && let Some(offsets) = segment_offsets
        && !text_non_ws.is_empty()
    {
        let count = text_non_ws.len() as i64;
        let from = offsets.from.max(0);
        let to = offsets.to.max(from);
        let span = to - from;
        for (k, slot) in timings.iter_mut().enumerate() {
            let c_from = from + span * (k as i64) / count;
            let c_to = from + span * ((k as i64) + 1) / count;
            *slot = Some(CharTiming {
                from: c_from,
                to: c_to.max(c_from),
                interpolated: true,
            });
        }
        return timings;
    }

    // Interpolate characters dropped from CrispASR's `words` (e.g. punctuation and
    // byte-fallback kanji in Japanese-detected chunks), capping duration so a dropped
    // character does not swallow a long silence pause.
    let mut idx = 0usize;
    while idx < timings.len() {
        if timings[idx].is_some() {
            idx += 1;
            continue;
        }
        let run_start = idx;
        while idx < timings.len() && timings[idx].is_none() {
            idx += 1;
        }
        let run_end = idx;
        let left_t = if run_start > 0 {
            timings[run_start - 1].map_or(0, |timing| timing.to)
        } else {
            timings
                .get(run_end)
                .and_then(|slot| slot.map(|timing| timing.from))
                .or_else(|| segment_offsets.map(|offsets| offsets.from.max(0)))
                .unwrap_or(0)
        };
        let raw_right = timings
            .get(run_end)
            .and_then(|slot| slot.map(|timing| timing.from))
            .or_else(|| segment_offsets.map(|offsets| offsets.to.max(0)))
            .unwrap_or(left_t)
            .max(left_t);
        let len = (run_end - run_start) as i64;
        let right_t = raw_right.min(left_t.saturating_add(MAX_INTERPOLATED_CHAR_MS.saturating_mul(len)));
        for k in 0..(run_end - run_start) {
            let c_from = left_t + (right_t - left_t) * (k as i64) / len;
            let c_to = left_t + (right_t - left_t) * ((k as i64) + 1) / len;
            timings[run_start + k] = Some(CharTiming {
                from: c_from,
                to: c_to.max(c_from),
                interpolated: true,
            });
        }
    }

    timings
}

fn synthesize_segment_text(words: &[CrispWord]) -> String {
    let mut out = String::new();
    let mut prev: Option<&str> = None;
    for word in words {
        let trimmed = word.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(previous) = prev {
            let standalone_punct =
                !trimmed.chars().any(char::is_alphanumeric) && trimmed.chars().count() > 1;
            if needs_joining_space(previous, trimmed) || standalone_punct {
                out.push(' ');
            }
        }
        out.push_str(trimmed);
        prev = Some(trimmed);
    }
    out
}

fn build_transcript(output: CrispOutput, known_duration: Option<Duration>) -> Transcript {
    let mut words: Vec<Word> = Vec::new();
    for segment in output.transcription {
        let owned_text;
        let text = {
            let trimmed = segment.text.trim();
            if !trimmed.is_empty() {
                trimmed
            } else {
                owned_text = synthesize_segment_text(&segment.words);
                owned_text.as_str()
            }
        };
        if text.is_empty() {
            continue;
        }
        let pieces = split_word_pieces(text);
        if pieces.is_empty() {
            continue;
        }

        let text_non_ws: Vec<(usize, char)> = text
            .char_indices()
            .filter(|(_, ch)| !ch.is_whitespace())
            .collect();
        let char_confidences = align_char_confidences(&text_non_ws, &segment.tokens);
        let char_timings = align_char_timestamps(&text_non_ws, &segment.words, segment.offsets);

        for (piece_idx, piece) in pieces.into_iter().enumerate() {
            let first_ci = text_non_ws.partition_point(|&(bi, _)| bi < piece.byte_range.start);
            let end_ci = text_non_ws.partition_point(|&(bi, _)| bi < piece.byte_range.end);

            let prev_start = words.last().map_or(Duration::ZERO, |word| word.start);
            let (raw_from, raw_to) = project_piece_timing(
                &text_non_ws[first_ci..end_ci],
                &char_timings[first_ci..end_ci],
                prev_start.as_millis() as i64,
            );
            let start = millis_clamped(raw_from, known_duration).max(prev_start);
            let min_end = match known_duration {
                Some(limit) => (start + Duration::from_millis(1)).min(limit),
                None => start + Duration::from_millis(1),
            };
            let end = millis_clamped(raw_to, known_duration).max(min_end);

            let confidence = project_piece_confidence(&char_confidences[first_ci..end_ci]);
            let space_before = if piece_idx == 0 {
                words
                    .last()
                    .is_some_and(|previous| needs_joining_space(&previous.text, &piece.text))
            } else {
                piece.space_before
            };

            words.push(Word {
                text: piece.text,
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

fn project_piece_timing(
    chars: &[(usize, char)],
    timings: &[Option<CharTiming>],
    fallback_ms: i64,
) -> (i64, i64) {
    // Prefer directly mapped characters and lexical characters so dropped trailing
    // punctuation (e.g. `?` in Japanese-detected chunks) does not stretch the word's
    // end timestamp into a following pause.
    let mut primary_from: Option<i64> = None;
    let mut primary_to: Option<i64> = None;
    let mut fallback_from: Option<i64> = None;
    let mut fallback_to: Option<i64> = None;

    for (&(_, ch), slot) in chars.iter().zip(timings) {
        let Some(timing) = slot else {
            continue;
        };
        fallback_from.get_or_insert(timing.from);
        fallback_to = Some(timing.to);
        if !timing.interpolated || ch.is_alphanumeric() {
            primary_from.get_or_insert(timing.from);
            primary_to = Some(timing.to);
        }
    }

    let from = primary_from.or(fallback_from).unwrap_or(fallback_ms);
    let to = primary_to.or(fallback_to).unwrap_or(from);
    (from, to)
}

fn project_piece_confidence(confidences: &[Option<(f32, bool)>]) -> Option<f32> {
    let mut lexical_min: Option<f32> = None;
    let mut fallback_min: Option<f32> = None;
    for &(score, is_lexical) in confidences.iter().flatten() {
        fallback_min = Some(fallback_min.map_or(score, |cur| cur.min(score)));
        if is_lexical {
            lexical_min = Some(lexical_min.map_or(score, |cur| cur.min(score)));
        }
    }
    lexical_min.or(fallback_min)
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

    let archive = zip_temp.as_file().try_clone()?;
    futures_lite::future::block_on(extract_bundled_files(archive, flavor.files(), dir))
}

async fn extract_bundled_files(
    archive: File,
    files: &[BundledFile],
    dir: &Path,
) -> Result<()> {
    use sha2::{Digest, Sha256};

    let reader = AsyncBufReader::new(SyncFile(archive));
    let mut zip = ZipArchiveReader::open_with_options(reader, ZipOptions::untrusted())
        .await
        .context("Failed to open CrispASR archive")?;
    let mut buffer = vec![0u8; 64 * 1024];

    for bundled in files {
        let entry_index = zip
            .cdrs()
            .iter()
            .enumerate()
            .find_map(|(index, entry)| {
                let name = entry.insecure_file_name.as_str()?;
                let leaf = name.rsplit(['/', '\\']).next()?;
                leaf.eq_ignore_ascii_case(bundled.name).then_some(index)
            })
            .with_context(|| format!("{} not found in CrispASR archive", bundled.name))?;

        let mut extracted_temp = NamedTempFile::new_in(dir)
            .with_context(|| format!("Failed to create temp file for {}", bundled.name))?;
        let mut entry_reader = zip.file(entry_index).await?;
        let mut hasher = Sha256::new();
        let mut written = 0u64;
        loop {
            let count = entry_reader.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            written = written.saturating_add(count as u64);
            ensure!(
                written <= bundled.bytes,
                "{} exceeds expected size",
                bundled.name
            );
            hasher.update(&buffer[..count]);
            extracted_temp.as_file_mut().write_all(&buffer[..count])?;
        }
        ensure!(
            written == bundled.bytes,
            "{} size verification failed",
            bundled.name
        );
        let actual_sha = mirror::hex_lower(&hasher.finalize());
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
    fn splits_merged_japanese_clause_in_english_detected_chunk_and_decodes_byte_fallback() {
        let raw = r#"{
            "transcription": [{
                "text": "bit. ちょっと久しぶり。焦点しました。Are you",
                "words": [
                    {"text": "bit.", "offsets": {"from": 8160, "to": 8480}},
                    {"text": "ちょっと久しぶり。焦点しました。Are", "offsets": {"from": 8560, "to": 12560}},
                    {"text": "you", "offsets": {"from": 12560, "to": 12800}}
                ],
                "tokens": [
                    {"text": "\u2581bit", "p": 0.99},
                    {"text": ".", "p": 0.50},
                    {"text": "\u2581", "p": 0.41},
                    {"text": "ちょっと", "p": 0.98},
                    {"text": "久", "p": 0.99},
                    {"text": "し", "p": 0.99},
                    {"text": "ぶ", "p": 0.99},
                    {"text": "り", "p": 0.99},
                    {"text": "。", "p": 0.60},
                    {"text": "<0xE7>", "p": 0.40},
                    {"text": "<0x84>", "p": 0.99},
                    {"text": "<0xA6>", "p": 0.99},
                    {"text": "点", "p": 0.99},
                    {"text": "しました", "p": 0.99},
                    {"text": "。", "p": 0.95},
                    {"text": "A", "p": 0.81},
                    {"text": "re", "p": 0.99},
                    {"text": "\u2581you", "p": 0.99}
                ]
            }]
        }"#;
        let parsed: CrispOutput = serde_json::from_str(raw).unwrap();
        let transcript = build_transcript(parsed, Some(Duration::from_secs(20)));
        let words = &transcript.segments[0].words;
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "bit.",
                "ちょっと",
                "久しぶり。",
                "焦点",
                "しま",
                "した。",
                "Are",
                "you"
            ]
        );
        assert_eq!(words[0].end, Duration::from_millis(8480));
        assert!(words[1].space_before);
        assert!(!words[2].space_before);
        assert!(!words[6].space_before);
        assert!(words[7].space_before);
        // Byte-fallback kanji 焦 (<0xE7><0x84><0xA6>) preserves its 0.40 low confidence.
        assert_eq!(words[3].confidence, Some(0.40));
        assert_eq!(words[6].confidence, Some(0.81));
        assert!(words[1].start == Duration::from_millis(8560));
        assert!(words[6].end == Duration::from_millis(12560));
        assert!(words.windows(2).all(|pair| pair[0].start <= pair[1].start));
    }

    #[test]
    fn repairs_shattered_english_dropped_kanji_and_punctuation_in_japanese_detected_chunk() {
        let raw = r#"{
            "transcription": [{
                "text": "How are you doing? It's 新衣装の枠として、メイド衣装。",
                "words": [
                    {"text": "H", "offsets": {"from": 1000, "to": 1100}},
                    {"text": "ow", "offsets": {"from": 1100, "to": 1300}},
                    {"text": "are", "offsets": {"from": 1300, "to": 1500}},
                    {"text": "you", "offsets": {"from": 1500, "to": 1700}},
                    {"text": "doing", "offsets": {"from": 1700, "to": 2000}},
                    {"text": "It", "offsets": {"from": 3600, "to": 3800}},
                    {"text": "s", "offsets": {"from": 3800, "to": 3900}},
                    {"text": "新", "offsets": {"from": 4000, "to": 4100}},
                    {"text": "衣", "offsets": {"from": 4100, "to": 4200}},
                    {"text": "装", "offsets": {"from": 4200, "to": 4400}},
                    {"text": "の", "offsets": {"from": 4400, "to": 4500}},
                    {"text": "として", "offsets": {"from": 4900, "to": 5200}},
                    {"text": "メ", "offsets": {"from": 5300, "to": 5400}},
                    {"text": "イ", "offsets": {"from": 5400, "to": 5500}},
                    {"text": "ド", "offsets": {"from": 5500, "to": 5600}},
                    {"text": "衣", "offsets": {"from": 5600, "to": 5700}},
                    {"text": "装", "offsets": {"from": 5700, "to": 5900}}
                ],
                "tokens": [
                    {"text": "H", "p": 0.47},
                    {"text": "ow", "p": 0.99},
                    {"text": "\u2581are", "p": 0.99},
                    {"text": "\u2581you", "p": 0.99},
                    {"text": "\u2581doing", "p": 0.99},
                    {"text": "?", "p": 0.40},
                    {"text": "\u2581It", "p": 0.85},
                    {"text": "'", "p": 0.99},
                    {"text": "s", "p": 0.99},
                    {"text": "\u2581", "p": 0.90},
                    {"text": "新", "p": 0.99},
                    {"text": "衣", "p": 0.99},
                    {"text": "装", "p": 0.99},
                    {"text": "の", "p": 0.99},
                    {"text": "<0xE6>", "p": 0.92},
                    {"text": "<0x9E>", "p": 0.99},
                    {"text": "<0xA0>", "p": 0.99},
                    {"text": "として", "p": 0.99},
                    {"text": "、", "p": 0.50},
                    {"text": "メ", "p": 0.99},
                    {"text": "イ", "p": 0.99},
                    {"text": "ド", "p": 0.99},
                    {"text": "衣", "p": 0.99},
                    {"text": "装", "p": 0.99},
                    {"text": "。", "p": 0.50}
                ]
            }]
        }"#;
        let parsed: CrispOutput = serde_json::from_str(raw).unwrap();
        let transcript = build_transcript(parsed, Some(Duration::from_secs(10)));
        let words = &transcript.segments[0].words;
        let reconstructed: String = words
            .iter()
            .enumerate()
            .map(|(i, w)| {
                if i > 0 && w.space_before {
                    format!(" {}", w.text)
                } else {
                    w.text.clone()
                }
            })
            .collect();
        assert_eq!(
            reconstructed,
            "How are you doing? It's 新衣装の枠として、メイド衣装。"
        );

        let how = words.iter().find(|w| w.text == "How").unwrap();
        assert_eq!((how.start, how.end), (Duration::from_millis(1000), Duration::from_millis(1300)));
        assert_eq!(how.confidence, Some(0.47));

        // Dropped `?` must not stretch `doing?` across the 1.6s pause before `It's`.
        let doing = words.iter().find(|w| w.text == "doing?").unwrap();
        assert_eq!(doing.end, Duration::from_millis(2000));
        assert_eq!(doing.confidence, Some(0.99));

        let its = words.iter().find(|w| w.text == "It's").unwrap();
        assert_eq!((its.start, its.end), (Duration::from_millis(3600), Duration::from_millis(3900)));

        // Dropped byte-fallback kanji `枠` is recovered with interpolated timing and decoded confidence.
        let waku = words.iter().find(|w| w.text == "枠").unwrap();
        assert_eq!((waku.start, waku.end), (Duration::from_millis(4500), Duration::from_millis(4900)));
        assert_eq!(waku.confidence, Some(0.92));

        let maid = words.iter().find(|w| w.text == "メイド").unwrap();
        assert_eq!((maid.start, maid.end), (Duration::from_millis(5300), Duration::from_millis(5600)));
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
