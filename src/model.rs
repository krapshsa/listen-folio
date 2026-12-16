use crate::{
    app_dirs,
    crispasr::{self, EngineCheck, EngineFlavor},
    mirror::{self, MirrorCandidate, VerifiedDownload},
};
use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use listenfolio_transcription::transcript::ngram::{self, NgramScorer};
use std::{
    fs,
    io::{self, BufReader, Seek},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const HF_BASES: &[(&str, &str)] = &[
    ("Hugging Face", "https://huggingface.co"),
    ("HF Mirror", "https://hf-mirror.com"),
];

const ENGLISH_NGRAM_FILE_NAME: &str = "en-3gram.bin";
const ENGLISH_NGRAM_ARPA_URL: &str =
    "https://github.com/synesthesiam/rhasspy-profiles/releases/download/v1.0-en/en-70k-0.2-pruned.lm.gz";
const ENGLISH_NGRAM_ARPA_BYTES: u64 = 33_610_324;
const ENGLISH_NGRAM_ARPA_SHA256: &str =
    "f51cb08c0adb9d095ad8b1368b0353c7d25be2a56e579462463cbb8ec6bc8417";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    Transcribe2Nano,
    Transcribe2,
}

impl ModelKind {
    pub const ALL: [Self; 2] = [Self::Transcribe2Nano, Self::Transcribe2];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Transcribe2Nano => "transcribe-2-nano",
            Self::Transcribe2 => "transcribe-2",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Transcribe2Nano => "Transcribe 2.0 Nano",
            Self::Transcribe2 => "Transcribe 2.0",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Transcribe2Nano => "Nano",
            Self::Transcribe2 => "2.0 (2B)",
        }
    }

    pub const fn size_label(self) -> &'static str {
        match self {
            Self::Transcribe2Nano => "481 MB",
            Self::Transcribe2 => "2.2 GB",
        }
    }

    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Transcribe2Nano => "cohere-transcribe-2-nano-q8_0.gguf",
            Self::Transcribe2 => "cohere-transcribe-2-q8_0.gguf",
        }
    }

    const fn hf_repo(self) -> &'static str {
        match self {
            Self::Transcribe2Nano => "cstr/cohere-transcribe-2.0-nano-GGUF",
            Self::Transcribe2 => "cstr/cohere-transcribe-2.0-GGUF",
        }
    }

    pub const fn byte_len(self) -> u64 {
        match self {
            Self::Transcribe2Nano => 504_498_240,
            Self::Transcribe2 => 2_313_732_064,
        }
    }

    pub const fn sha256(self) -> &'static str {
        match self {
            Self::Transcribe2Nano => {
                "190d17c4cc5eb57cea55d4b8dae41ec1c033c6f7e8a7bd1efcd526d0cc4e9037"
            }
            Self::Transcribe2 => {
                "4f9e7fa9b5af1f4f993d6984f2218ffa38502a8578dc821f99aecefbea561820"
            }
        }
    }

    pub const fn rank(self) -> u8 {
        match self {
            Self::Transcribe2Nano => 0,
            Self::Transcribe2 => 1,
        }
    }

    pub fn download_bytes(self, use_vulkan: bool) -> u64 {
        let flavor = EngineFlavor::preferred(use_vulkan);
        if crispasr::is_engine_present(flavor) {
            self.byte_len()
        } else {
            self.byte_len() + flavor.zip_bytes()
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id.trim())
    }

    pub fn path(self) -> Result<PathBuf> {
        Ok(crispasr::models_root()?.join(self.file_name()))
    }

    pub fn is_present(self) -> bool {
        self.path()
            .ok()
            .and_then(|path| fs::metadata(path).ok())
            .is_some_and(|meta| meta.is_file() && meta.len() == self.byte_len())
    }

    pub fn remove(self) -> Result<()> {
        let path = self.path()?;
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to delete {}", path.display()));
            }
        }
        if !Self::ALL.into_iter().any(Self::is_present) {
            let _ = crispasr::remove_all_engines();
        }
        Ok(())
    }
}

pub fn load_preferred(recommended: ModelKind) -> ModelKind {
    match app_dirs::read_config("model") {
        Ok(Some(id)) => {
            if let Some(kind) = ModelKind::from_id(&id) {
                return kind;
            }
        }
        Ok(None) => {}
        Err(error) => log::warn!(target: "Transcribe2", "Failed to read model preference: {error}"),
    }
    if ModelKind::Transcribe2.is_present() {
        ModelKind::Transcribe2
    } else if ModelKind::Transcribe2Nano.is_present() {
        ModelKind::Transcribe2Nano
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

pub fn check(kind: ModelKind, use_vulkan: bool) -> Result<Check> {
    let path = kind.path()?;
    match mirror::verify_file_sha256(&path, kind.byte_len(), kind.sha256())? {
        mirror::FileVerify::Missing => return Ok(Check::Missing),
        mirror::FileVerify::Invalid => return Ok(Check::Invalid),
        mirror::FileVerify::Valid => {}
    }

    let flavor = EngineFlavor::preferred(use_vulkan);
    match crispasr::check_engine(flavor)? {
        EngineCheck::Verified(_) => Ok(Check::Verified(path)),
        EngineCheck::Missing => Ok(Check::Missing),
        EngineCheck::Invalid => Ok(Check::Invalid),
    }
}

pub fn download(
    kind: ModelKind,
    use_vulkan: bool,
    mut progress: impl FnMut(u64),
) -> Result<PathBuf> {
    let flavor = EngineFlavor::preferred(use_vulkan);
    let engine_bytes = if crispasr::is_engine_present(flavor) {
        0
    } else {
        flavor.zip_bytes()
    };

    crispasr::ensure_engine(flavor, |bytes| {
        if engine_bytes > 0 {
            progress(bytes.min(engine_bytes));
        }
    })?;
    progress(engine_bytes);

    let path = kind.path()?;
    let verified = matches!(
        mirror::verify_file_sha256(&path, kind.byte_len(), kind.sha256()),
        Ok(mirror::FileVerify::Valid)
    );
    if !verified {
        download_model_from_mirrors(kind, &path, |bytes| {
            progress(engine_bytes.saturating_add(bytes));
        })?;
    }
    progress(engine_bytes.saturating_add(kind.byte_len()));
    Ok(path)
}

fn download_model_from_mirrors(
    kind: ModelKind,
    path: &Path,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let parent = path.parent().context("Model directory not found")?;
    fs::create_dir_all(parent).with_context(|| format!("Failed to create {}", parent.display()))?;
    let mut temporary =
        NamedTempFile::new_in(parent).context("Failed to create temporary model file")?;
    let urls: Vec<String> = HF_BASES
        .iter()
        .map(|(_, base)| format!("{base}/{}/resolve/main/{}", kind.hf_repo(), kind.file_name()))
        .collect();
    let candidates: Vec<MirrorCandidate<'_>> = HF_BASES
        .iter()
        .zip(&urls)
        .map(|((label, _), url)| MirrorCandidate { label, url })
        .collect();
    let order = mirror::order_by_speed(&candidates, "Transcribe2");

    let mut last_error = None;
    for index in order {
        let candidate = candidates[index];
        log::info!(
            target: "Transcribe2",
            "Downloading {} from {}: {}",
            kind.label(),
            candidate.label,
            candidate.url
        );
        let verified = VerifiedDownload {
            url: candidate.url,
            expected_len: kind.byte_len(),
            expected_sha256: kind.sha256(),
            log_target: "Transcribe2",
        };
        match mirror::download_verified_file(verified, temporary.as_file_mut(), &mut progress) {
            Ok(_) => {
                temporary
                    .as_file()
                    .sync_all()
                    .context("Failed to save model")?;
                temporary
                    .persist(path)
                    .map_err(|error| error.error)
                    .with_context(|| format!("Failed to save {}", path.display()))?;
                return Ok(());
            }
            Err(error) => {
                log::warn!(
                    target: "Transcribe2",
                    "Failed to download {} from {}: {error:#}",
                    kind.label(),
                    candidate.label
                );
                last_error = Some(error);
            }
        }
    }

    match last_error {
        Some(error) => Err(error).context("Failed to download Transcribe 2.0 model"),
        None => bail!("No available model download mirrors"),
    }
}

fn english_ngram_path() -> Result<PathBuf> {
    Ok(app_dirs::data_dir()?
        .join("models")
        .join(ENGLISH_NGRAM_FILE_NAME))
}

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
    compiled
        .persist(index_path)
        .map_err(|error| error.error)
        .with_context(|| format!("Failed to save {}", index_path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_model_kind_ids_and_checksums() {
        for kind in ModelKind::ALL {
            assert_eq!(ModelKind::from_id(kind.id()), Some(kind));
            assert_eq!(kind.sha256().len(), 64);
            assert!(kind.sha256().bytes().all(|b| b.is_ascii_hexdigit()));
        }
        assert_eq!(ModelKind::from_id("large-v3"), None);
        assert_eq!(ModelKind::from_id("parakeet-tdt-v2"), None);
    }

    #[test]
    fn english_ngram_checksum_is_valid_sha256_hex() {
        assert_eq!(ENGLISH_NGRAM_ARPA_SHA256.len(), 64);
        assert!(
            ENGLISH_NGRAM_ARPA_SHA256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        );
    }
}
