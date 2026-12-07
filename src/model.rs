use crate::app_dirs;
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    Small,
    LargeV3Turbo,
    LargeV3,
}

impl ModelKind {
    pub const ALL: [Self; 3] = [Self::Small, Self::LargeV3Turbo, Self::LargeV3];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::LargeV3Turbo => "large-v3-turbo",
            Self::LargeV3 => "large-v3",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Small => "Whisper small",
            Self::LargeV3Turbo => "Whisper large-v3-turbo",
            Self::LargeV3 => "Whisper large-v3",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::LargeV3Turbo => "Large v3 Turbo",
            Self::LargeV3 => "Large v3",
        }
    }

    pub const fn size_label(self) -> &'static str {
        match self {
            Self::Small => "488 MB",
            Self::LargeV3Turbo => "1.6 GB",
            Self::LargeV3 => "3.1 GB",
        }
    }

    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Small => "ggml-small.bin",
            Self::LargeV3Turbo => "ggml-large-v3-turbo.bin",
            Self::LargeV3 => "ggml-large-v3.bin",
        }
    }

    pub const fn byte_len(self) -> u64 {
        match self {
            Self::Small => 487_601_967,
            Self::LargeV3Turbo => 1_624_555_275,
            Self::LargeV3 => 3_095_033_483,
        }
    }

    pub const fn sha256(self) -> &'static str {
        match self {
            Self::Small => "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
            Self::LargeV3Turbo => {
                "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69"
            }
            Self::LargeV3 => "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
        }
    }

    pub const fn rank(self) -> u8 {
        match self {
            Self::Small => 0,
            Self::LargeV3Turbo => 1,
            Self::LargeV3 => 2,
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id.trim())
    }

    pub fn path(self) -> Result<PathBuf> {
        Ok(app_dirs::data_dir()?.join("models").join(self.file_name()))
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
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| format!("無法刪除 {}", path.display())),
        }
    }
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
        Err(error) => log::warn!(target: "Whisper", "無法讀取模型設定：{error}"),
    }
    if ModelKind::LargeV3.is_present() {
        ModelKind::LargeV3
    } else {
        recommended
    }
}

pub fn save_preferred(kind: ModelKind) -> io::Result<()> {
    let directory = app_dirs::config_dir()?;
    fs::create_dir_all(&directory)?;
    fs::write(directory.join("model"), kind.id())
}

pub enum Check {
    Missing,
    Invalid,
    Verified(PathBuf),
}

pub fn check(kind: ModelKind) -> Result<Check> {
    let path = kind.path()?;
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Check::Missing),
        Err(error) => return Err(error).with_context(|| format!("無法開啟 {}", path.display())),
    };

    if file.metadata()?.len() != kind.byte_len() {
        return Ok(Check::Invalid);
    }

    let mut hash = Sha256::new();
    let mut reader = io::BufReader::with_capacity(1024 * 1024, file);
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        let count = bytes.len();
        hash.update(bytes);
        reader.consume(count);
    }
    if format!("{:x}", hash.finalize()) != kind.sha256() {
        return Ok(Check::Invalid);
    }
    Ok(Check::Verified(path))
}

pub fn download(kind: ModelKind, mut progress: impl FnMut(u64)) -> Result<PathBuf> {
    let path = kind.path()?;
    let parent = path.parent().context("找不到模型目錄")?;
    fs::create_dir_all(parent).with_context(|| format!("無法建立 {}", parent.display()))?;
    let mut temporary = NamedTempFile::new_in(parent).context("無法建立模型暫存檔")?;
    let url = format!("{BASE_URL}/{}", kind.file_name());
    let expected_len = kind.byte_len();

    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(30))
        .build()
        .get(&url)
        .call()
        .context("無法連線至 Hugging Face 下載模型")?;

    let mut reader = response.into_reader();
    let mut hash = Sha256::new();
    let mut received = 0;
    let mut buffer = vec![0; 1024 * 1024];
    let mut last_update = Instant::now();
    loop {
        let count = reader.read(&mut buffer).context("模型下載中斷")?;
        if count == 0 {
            break;
        }
        received += count as u64;
        if received > expected_len {
            bail!("下載的模型大小與預期不符");
        }
        temporary
            .write_all(&buffer[..count])
            .context("無法寫入模型，請確認磁碟空間")?;
        hash.update(&buffer[..count]);

        if last_update.elapsed() >= Duration::from_millis(120) {
            progress(received);
            last_update = Instant::now();
        }
    }

    ensure!(received == expected_len, "下載的模型不完整");
    ensure!(
        format!("{:x}", hash.finalize()) == kind.sha256(),
        "模型 SHA-256 校驗失敗"
    );
    temporary.as_file().sync_all().context("無法儲存模型")?;
    persist(temporary, &path)?;
    progress(received);
    Ok(path)
}

fn persist(temporary: NamedTempFile, path: &Path) -> Result<()> {
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("無法儲存 {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_model_kind_ids() {
        for kind in ModelKind::ALL {
            assert_eq!(ModelKind::from_id(kind.id()), Some(kind));
            assert_eq!(kind.sha256().len(), 64);
        }
    }
}
