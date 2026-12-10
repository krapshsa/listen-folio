use crate::{
    app_dirs,
    mirror::{self, MirrorCandidate, VerifiedDownload},
};
use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use listenfolio_transcription::transcript::ngram::{self, NgramScorer};
use std::{
    fs::{self, File},
    io::{self, BufReader, Seek},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const MIRRORS: &[(&str, &str)] = &[
    (
        "Hugging Face",
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/main",
    ),
    (
        "HF Mirror",
        "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main",
    ),
];

const VAD_MIRRORS: &[(&str, &str)] = &[
    (
        "Hugging Face",
        "https://huggingface.co/ggml-org/whisper-vad/resolve/main",
    ),
    (
        "HF Mirror",
        "https://hf-mirror.com/ggml-org/whisper-vad/resolve/main",
    ),
];

const WHISPER_VAD_FILE_NAME: &str = "ggml-silero-v6.2.0.bin";
const WHISPER_VAD_BYTE_LEN: u64 = 885_098;
const WHISPER_VAD_SHA256: &str =
    "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987";

const ENGLISH_NGRAM_FILE_NAME: &str = "en-3gram.bin";
const ENGLISH_NGRAM_ARPA_URL: &str =
    "https://github.com/synesthesiam/rhasspy-profiles/releases/download/v1.0-en/en-70k-0.2-pruned.lm.gz";
const ENGLISH_NGRAM_ARPA_BYTES: u64 = 33_610_324;
const ENGLISH_NGRAM_ARPA_SHA256: &str =
    "f51cb08c0adb9d095ad8b1368b0353c7d25be2a56e579462463cbb8ec6bc8417";

const PARAKEET_AUDIT_CONFIG: &str = "parakeet-audit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    Small,
    LargeV3Turbo,
    LargeV3,
    Parakeet,
}

impl ModelKind {
    pub const ALL: [Self; 4] = [Self::Small, Self::LargeV3Turbo, Self::LargeV3, Self::Parakeet];

    pub const fn is_parakeet(self) -> bool {
        matches!(self, Self::Parakeet)
    }

    pub const fn is_whisper(self) -> bool {
        !self.is_parakeet()
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::LargeV3Turbo => "large-v3-turbo",
            Self::LargeV3 => "large-v3",
            Self::Parakeet => "parakeet-tdt-v2",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Small => "Whisper small",
            Self::LargeV3Turbo => "Whisper large-v3-turbo",
            Self::LargeV3 => "Whisper large-v3",
            Self::Parakeet => "Parakeet TDT v2",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::LargeV3Turbo => "Large v3 Turbo",
            Self::LargeV3 => "Large v3",
            Self::Parakeet => "Parakeet (EN)",
        }
    }

    pub const fn size_label(self) -> &'static str {
        match self {
            Self::Small => "488 MB",
            Self::LargeV3Turbo => "1.6 GB",
            Self::LargeV3 => "3.1 GB",
            Self::Parakeet => "920 MB",
        }
    }

    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Small => "ggml-small.bin",
            Self::LargeV3Turbo => "ggml-large-v3-turbo.bin",
            Self::LargeV3 => "ggml-large-v3.bin",
            Self::Parakeet => "parakeet",
        }
    }

    pub const fn byte_len(self) -> u64 {
        match self {
            Self::Small => 487_601_967,
            Self::LargeV3Turbo => 1_624_555_275,
            Self::LargeV3 => 3_095_033_483,
            Self::Parakeet => crate::parakeet::DOWNLOAD_BYTES,
        }
    }

    pub const fn sha256(self) -> &'static str {
        match self {
            Self::Small => "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
            Self::LargeV3Turbo => {
                "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69"
            }
            Self::LargeV3 => "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
            Self::Parakeet => "",
        }
    }

    pub const fn rank(self) -> u8 {
        match self {
            Self::Small | Self::Parakeet => 0,
            Self::LargeV3Turbo => 1,
            Self::LargeV3 => 2,
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id.trim())
    }

    pub fn path(self) -> Result<PathBuf> {
        if self.is_parakeet() {
            return crate::parakeet::bundle_dir();
        }
        Ok(app_dirs::data_dir()?.join("models").join(self.file_name()))
    }

    pub fn is_present(self) -> bool {
        if self.is_parakeet() {
            return crate::parakeet::is_present();
        }
        self.path()
            .ok()
            .and_then(|path| fs::metadata(path).ok())
            .is_some_and(|meta| meta.is_file() && meta.len() == self.byte_len())
    }

    pub fn remove(self) -> Result<()> {
        if self.is_parakeet() {
            return crate::parakeet::remove();
        }
        let path = self.path()?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| format!("Failed to delete {}", path.display())),
        }
    }
}

pub fn load_parakeet_audit() -> bool {
    let saved = app_dirs::config_dir()
        .and_then(|dir| fs::read_to_string(dir.join(PARAKEET_AUDIT_CONFIG)));
    match saved {
        Ok(raw) => !matches!(raw.trim(), "0" | "false" | "off"),
        Err(_) => true,
    }
}

pub fn save_parakeet_audit(enabled: bool) -> io::Result<()> {
    app_dirs::write_config(PARAKEET_AUDIT_CONFIG, if enabled { "1" } else { "0" })
}

pub fn load_preferred(recommended: ModelKind) -> ModelKind {
    let saved = app_dirs::config_dir().and_then(|dir| fs::read_to_string(dir.join("model")));
    match saved {
        Ok(id) => {
            if let Some(kind) = ModelKind::from_id(&id) {
                return kind;
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => log::warn!(target: "Whisper", "Failed to read model preference: {error}"),
    }
    if ModelKind::LargeV3.is_present() {
        ModelKind::LargeV3
    } else {
        recommended
    }
}

pub fn save_preferred(kind: ModelKind) -> io::Result<()> {
    app_dirs::write_config("model", kind.id())
}

pub enum Check {
    Missing,
    Invalid,
    Verified(PathBuf),
}

pub fn check(kind: ModelKind) -> Result<Check> {
    if kind.is_parakeet() {
        return crate::parakeet::check();
    }
    let path = kind.path()?;
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Check::Missing),
        Err(error) => return Err(error).with_context(|| format!("Failed to open {}", path.display())),
    };

    if file.metadata()?.len() != kind.byte_len() {
        return Ok(Check::Invalid);
    }

    if mirror::sha256_reader(file)? != kind.sha256() {
        return Ok(Check::Invalid);
    }
    Ok(Check::Verified(path))
}

struct MirrorFileSpec<'a> {
    mirrors: &'a [(&'a str, &'a str)],
    file_name: &'a str,
    label: &'a str,
    expected_len: u64,
    expected_sha256: &'a str,
    error_context: &'a str,
}

pub fn download(kind: ModelKind, progress: impl FnMut(u64)) -> Result<PathBuf> {
    if kind.is_parakeet() {
        return crate::parakeet::download(progress);
    }
    let path = kind.path()?;
    download_from_mirrors(
        MirrorFileSpec {
            mirrors: MIRRORS,
            file_name: kind.file_name(),
            label: kind.label(),
            expected_len: kind.byte_len(),
            expected_sha256: kind.sha256(),
            error_context: "Failed to download Whisper model",
        },
        &path,
        progress,
    )?;
    let _ = ensure_whisper_vad();
    Ok(path)
}

fn download_from_mirrors(
    spec: MirrorFileSpec<'_>,
    path: &Path,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let parent = path.parent().context("Model directory not found")?;
    fs::create_dir_all(parent).with_context(|| format!("Failed to create {}", parent.display()))?;
    let mut temporary = NamedTempFile::new_in(parent).context("Failed to create temporary model file")?;
    let urls: Vec<String> = spec
        .mirrors
        .iter()
        .map(|(_, base)| format!("{base}/{}", spec.file_name))
        .collect();
    let candidates: Vec<MirrorCandidate<'_>> = spec
        .mirrors
        .iter()
        .zip(&urls)
        .map(|((label, _), url)| MirrorCandidate { label, url })
        .collect();
    let order = mirror::order_by_speed(&candidates, "Whisper");

    let mut last_error = None;
    for index in order {
        let candidate = candidates[index];
        log::info!(
            target: "Whisper",
            "Downloading {} from {}: {}",
            spec.label,
            candidate.label,
            candidate.url
        );
        let verified = VerifiedDownload {
            url: candidate.url,
            expected_len: spec.expected_len,
            expected_sha256: spec.expected_sha256,
            log_target: "Whisper",
        };
        match mirror::download_verified_file(verified, temporary.as_file_mut(), &mut progress) {
            Ok(_) => {
                temporary.as_file().sync_all().context("Failed to save model")?;
                return persist(temporary, path);
            }
            Err(error) => {
                log::warn!(
                    target: "Whisper",
                    "Failed to download {} from {}: {error:#}",
                    spec.label,
                    candidate.label
                );
                last_error = Some(error);
            }
        }
    }

    match last_error {
        Some(error) => Err(error).context(spec.error_context.to_owned()),
        None => bail!("No available model download mirrors"),
    }
}

fn persist(temporary: NamedTempFile, path: &Path) -> Result<()> {
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("Failed to save {}", path.display()))?;
    Ok(())
}

fn whisper_vad_path() -> Result<PathBuf> {
    Ok(app_dirs::data_dir()?
        .join("models")
        .join(WHISPER_VAD_FILE_NAME))
}

fn is_verified_file(path: &Path, expected_len: u64, expected_sha256: &str) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    meta.is_file()
        && meta.len() == expected_len
        && mirror::sha256_reader(file)
            .ok()
            .is_some_and(|hash| hash == expected_sha256)
}

/// Ensures the tiny (864 KB) Silero VAD model is present for Whisper pause-aligned
/// chunking. Returns `None` if unavailable (e.g. offline), allowing Whisper to
/// proceed cleanly without VAD pre-chunking.
pub fn ensure_whisper_vad() -> Option<PathBuf> {
    let path = match whisper_vad_path() {
        Ok(path) => path,
        Err(error) => {
            log::warn!(target: "Whisper", "Failed to resolve Silero VAD model path: {error:#}");
            return None;
        }
    };
    if is_verified_file(&path, WHISPER_VAD_BYTE_LEN, WHISPER_VAD_SHA256) {
        return Some(path);
    }
    let spec = MirrorFileSpec {
        mirrors: VAD_MIRRORS,
        file_name: WHISPER_VAD_FILE_NAME,
        label: "Silero VAD",
        expected_len: WHISPER_VAD_BYTE_LEN,
        expected_sha256: WHISPER_VAD_SHA256,
        error_context: "Failed to download Silero VAD model",
    };
    match download_from_mirrors(spec, &path, |_| {}) {
        Ok(()) => {
            log::info!(target: "Whisper", "Silero VAD model ready.");
            Some(path)
        }
        Err(error) => {
            log::warn!(
                target: "Whisper",
                "Skipping Silero VAD model download; using standard transcription: {error:#}"
            );
            None
        }
    }
}

fn english_ngram_path() -> Result<PathBuf> {
    Ok(app_dirs::data_dir()?
        .join("models")
        .join(ENGLISH_NGRAM_FILE_NAME))
}

/// Ensures the compiled English 3-gram index (`en-3gram.bin`) is present and opens it.
/// Returns `None` gracefully if offline or unavailable so transcription never fails.
pub fn ensure_english_ngram() -> Option<NgramScorer> {
    let path = match english_ngram_path() {
        Ok(path) => path,
        Err(error) => {
            log::warn!(target: "N-gram", "Failed to resolve English 3-gram index path: {error:#}");
            return None;
        }
    };
    if let Ok(scorer) = NgramScorer::open(&path) {
        return Some(scorer);
    }
    match download_and_compile_english_ngram(&path) {
        Ok(()) => match NgramScorer::open(&path) {
            Ok(scorer) => {
                log::info!(target: "N-gram", "English 3-gram index ready.");
                Some(scorer)
            }
            Err(error) => {
                log::warn!(target: "N-gram", "Failed to load English 3-gram index: {error:#}");
                None
            }
        },
        Err(error) => {
            log::warn!(target: "N-gram", "Skipping English 3-gram index download: {error:#}");
            None
        }
    }
}

fn download_and_compile_english_ngram(index_path: &Path) -> Result<()> {
    let parent = index_path.parent().context("Model directory not found")?;
    fs::create_dir_all(parent).with_context(|| format!("Failed to create {}", parent.display()))?;
    let mut archive =
        NamedTempFile::new_in(parent).context("Failed to create temporary N-gram download file")?;
    let spec = VerifiedDownload {
        url: ENGLISH_NGRAM_ARPA_URL,
        expected_len: ENGLISH_NGRAM_ARPA_BYTES,
        expected_sha256: ENGLISH_NGRAM_ARPA_SHA256,
        log_target: "N-gram",
    };
    log::info!(target: "N-gram", "Downloading English 3-gram corpus and building offline index...");
    let mut ignored_progress = |_| {};
    mirror::download_verified_file(spec, archive.as_file_mut(), &mut ignored_progress)?;
    archive.as_file_mut().rewind()?;

    let compiled =
        NamedTempFile::new_in(parent).context("Failed to create temporary N-gram index file")?;
    let decoder = GzDecoder::new(archive.as_file());
    ngram::compile_arpa(BufReader::new(decoder), compiled.path())?;
    compiled
        .as_file()
        .sync_all()
        .context("Failed to save N-gram index")?;
    persist(compiled, index_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_model_kind_ids() {
        for kind in ModelKind::ALL {
            assert_eq!(ModelKind::from_id(kind.id()), Some(kind));
            if kind.is_whisper() {
                assert_eq!(kind.sha256().len(), 64);
            }
        }
    }
}
