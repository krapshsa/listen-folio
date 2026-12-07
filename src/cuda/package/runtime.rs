use super::{extract_entry, request_archive, verified_archive};
use anyhow::{Context, Result, ensure};
use async_zip::base::read::seek::ZipFileReader;
use futures_lite::io::BufReader;
use std::{fs::File, path::Path};

pub(super) const VERSION: &str = "12.9.1";
const NVIDIA_REDIST: &str = "https://developer.download.nvidia.com/compute/cuda/redist";

struct Component {
    name: &'static str,
    product: &'static str,
    archive: &'static str,
    sha256: &'static str,
    bytes: u64,
    files: &'static [(&'static str, &'static str)],
}

// Match the Windows x64 entries in NVIDIA's redistrib_12.9.1.json.
const COMPONENTS: &[Component] = &[
    Component {
        name: "CUDA Runtime",
        product: "cuda_cudart",
        archive: "cuda_cudart-windows-x86_64-12.9.79-archive",
        sha256: "179e9c43b0735ffe67207b3da556eb5a0c50f3047961882b7657d3b822d34ef8",
        bytes: 3_521_238,
        files: &[
            ("bin/cudart64_12.dll", "cudart64_12.dll"),
            ("LICENSE", "NVIDIA-CUDA-Runtime-LICENSE.txt"),
        ],
    },
    Component {
        name: "cuBLAS",
        product: "libcublas",
        archive: "libcublas-windows-x86_64-12.9.1.4-archive",
        sha256: "d534d98b0b453a98914dbf3adf47d7e84b55037abf02f87466439e1dcef581ed",
        bytes: 549_755_186,
        files: &[
            ("bin/cublas64_12.dll", "cublas64_12.dll"),
            ("bin/cublasLt64_12.dll", "cublasLt64_12.dll"),
            ("LICENSE", "NVIDIA-cuBLAS-LICENSE.txt"),
        ],
    },
];

pub(super) fn is_installed(directory: &Path) -> bool {
    COMPONENTS.iter().all(|component| {
        component
            .files
            .iter()
            .all(|&(_, filename)| directory.join(filename).is_file())
    })
}

pub(super) fn install(
    directory: &Path,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<u64> {
    let total = COMPONENTS.iter().map(|component| component.bytes).sum();
    let mut downloaded = 0;
    for component in COMPONENTS {
        progress(downloaded, Some(total));
        log::info!(target: "CUDA", "正在從 NVIDIA 下載 {}", component.name);
        component
            .install(directory, |bytes| progress(downloaded + bytes, Some(total)))
            .with_context(|| format!("無法安裝 NVIDIA {}", component.name))?;
        downloaded += component.bytes;
    }
    Ok(downloaded)
}

impl Component {
    fn install(&self, directory: &Path, progress: impl FnMut(u64)) -> Result<()> {
        let url = format!(
            "{NVIDIA_REDIST}/{}/windows-x86_64/{}.zip",
            self.product, self.archive
        );
        let response = request_archive(&url).context("無法連線下載 NVIDIA 元件")?;
        let archive = verified_archive(
            (response.into_reader(), self.bytes),
            self.sha256,
            directory,
            progress,
        )?;
        futures_lite::future::block_on(self.extract(archive, directory))
    }

    async fn extract(&self, file: File, directory: &Path) -> Result<()> {
        let reader = BufReader::new(async_fs::File::from(file));
        let mut zip = ZipFileReader::new(reader).await?;
        for &(source, filename) in self.files {
            let path = format!("{}/{source}", self.archive);
            let (index, entry) = zip
                .file()
                .entries()
                .iter()
                .enumerate()
                .find(|(_, entry)| entry.filename().as_str().ok() == Some(path.as_str()))
                .with_context(|| format!("NVIDIA ZIP 缺少 {path}"))?;
            let size = entry.uncompressed_size();
            ensure!(size <= super::MAX_PACKAGE, "NVIDIA ZIP 解壓後過大");
            extract_entry(&mut zip, index, size, &directory.join(filename)).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn installed_check_requires_all_runtime_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        assert!(!is_installed(directory.path()));

        let required: Vec<_> = COMPONENTS
            .iter()
            .flat_map(|component| component.files.iter().map(|&(_, filename)| filename))
            .collect();
        for filename in &required[..required.len() - 1] {
            fs::write(directory.path().join(filename), b"dll")?;
        }
        assert!(!is_installed(directory.path()));

        fs::write(directory.path().join(required[required.len() - 1]), b"dll")?;
        assert!(is_installed(directory.path()));
        Ok(())
    }
}
