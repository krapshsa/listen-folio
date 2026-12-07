use super::{download_verified_archive, extract_entry};
use crate::{
    mirror::{self, MirrorCandidate, VerifiedDownload},
    sync_file::SyncFile,
};
use anyhow::{Context, Result, bail, ensure};
use async_zip::base::read::seek::ZipFileReader;
use futures_lite::io::BufReader;
use std::{fs::File, path::Path};

pub(super) const VERSION: &str = "12.9.1";

struct ArchiveMirror {
    label: &'static str,
    url: &'static str,
    sha256: &'static str,
    bytes: u64,
    files: &'static [(&'static str, &'static str)],
}

struct Component {
    name: &'static str,
    mirrors: &'static [ArchiveMirror],
}

// Match Windows x64 CUDA 12.9.1 runtime binaries from NVIDIA redistrib_12.9.1.json
// and the corresponding official NVIDIA wheels on PyPI (Fastly CDN).
const COMPONENTS: &[Component] = &[
    Component {
        name: "CUDA Runtime",
        mirrors: &[
            ArchiveMirror {
                label: "NVIDIA",
                url: "https://developer.download.nvidia.com/compute/cuda/redist/cuda_cudart/windows-x86_64/cuda_cudart-windows-x86_64-12.9.79-archive.zip",
                sha256: "179e9c43b0735ffe67207b3da556eb5a0c50f3047961882b7657d3b822d34ef8",
                bytes: 3_521_238,
                files: &[
                    (
                        "cuda_cudart-windows-x86_64-12.9.79-archive/bin/cudart64_12.dll",
                        "cudart64_12.dll",
                    ),
                    (
                        "cuda_cudart-windows-x86_64-12.9.79-archive/LICENSE",
                        "NVIDIA-CUDA-Runtime-LICENSE.txt",
                    ),
                ],
            },
            ArchiveMirror {
                label: "PyPI CDN",
                url: "https://files.pythonhosted.org/packages/59/df/e7c3a360be4f7b93cee39271b792669baeb3846c58a4df6dfcf187a7ffab/nvidia_cuda_runtime_cu12-12.9.79-py3-none-win_amd64.whl",
                sha256: "8e018af8fa02363876860388bd10ccb89eb9ab8fb0aa749aaf58430a9f7c4891",
                bytes: 3_591_604,
                files: &[
                    ("nvidia/cuda_runtime/bin/cudart64_12.dll", "cudart64_12.dll"),
                    (
                        "nvidia_cuda_runtime_cu12-12.9.79.dist-info/licenses/License.txt",
                        "NVIDIA-CUDA-Runtime-LICENSE.txt",
                    ),
                ],
            },
        ],
    },
    Component {
        name: "cuBLAS",
        mirrors: &[
            ArchiveMirror {
                label: "NVIDIA",
                url: "https://developer.download.nvidia.com/compute/cuda/redist/libcublas/windows-x86_64/libcublas-windows-x86_64-12.9.1.4-archive.zip",
                sha256: "d534d98b0b453a98914dbf3adf47d7e84b55037abf02f87466439e1dcef581ed",
                bytes: 549_755_186,
                files: &[
                    (
                        "libcublas-windows-x86_64-12.9.1.4-archive/bin/cublas64_12.dll",
                        "cublas64_12.dll",
                    ),
                    (
                        "libcublas-windows-x86_64-12.9.1.4-archive/bin/cublasLt64_12.dll",
                        "cublasLt64_12.dll",
                    ),
                    (
                        "libcublas-windows-x86_64-12.9.1.4-archive/LICENSE",
                        "NVIDIA-cuBLAS-LICENSE.txt",
                    ),
                ],
            },
            ArchiveMirror {
                label: "PyPI CDN",
                url: "https://files.pythonhosted.org/packages/45/a1/a17fade6567c57452cfc8f967a40d1035bb9301db52f27808167fbb2be2f/nvidia_cublas_cu12-12.9.1.4-py3-none-win_amd64.whl",
                sha256: "1e5fee10662e6e52bd71dec533fbbd4971bb70a5f24f3bc3793e5c2e9dc640bf",
                bytes: 553_153_899,
                files: &[
                    ("nvidia/cublas/bin/cublas64_12.dll", "cublas64_12.dll"),
                    ("nvidia/cublas/bin/cublasLt64_12.dll", "cublasLt64_12.dll"),
                    (
                        "nvidia_cublas_cu12-12.9.1.4.dist-info/licenses/License.txt",
                        "NVIDIA-cuBLAS-LICENSE.txt",
                    ),
                ],
            },
        ],
    },
];

pub(super) fn is_installed(directory: &Path) -> bool {
    COMPONENTS.iter().all(|component| {
        component.mirrors[0]
            .files
            .iter()
            .all(|&(_, filename)| directory.join(filename).is_file())
    })
}

pub(super) fn install(
    directory: &Path,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<u64> {
    let mirror_order = choose_mirror_order();
    let preferred = mirror_order.first().copied().unwrap_or(0);
    let mut downloaded = 0u64;

    for (index, component) in COMPONENTS.iter().enumerate() {
        let remaining_preferred: u64 = COMPONENTS[index + 1..]
            .iter()
            .map(|next| next.mirrors[preferred].bytes)
            .sum();
        let installed_bytes = component
            .install(directory, &mirror_order, |bytes, active_bytes| {
                progress(
                    downloaded + bytes,
                    Some(downloaded + active_bytes + remaining_preferred),
                );
            })
            .with_context(|| format!("無法安裝 NVIDIA {}", component.name))?;
        downloaded += installed_bytes;
    }
    Ok(downloaded)
}

fn choose_mirror_order() -> Vec<usize> {
    // Probe the large cuBLAS archive once to select the fastest CDN for both components.
    let probe_component = COMPONENTS.last().unwrap_or(&COMPONENTS[0]);
    let candidates: Vec<MirrorCandidate<'_>> = probe_component
        .mirrors
        .iter()
        .map(|mirror| MirrorCandidate {
            label: mirror.label,
            url: mirror.url,
        })
        .collect();
    mirror::order_by_speed(&candidates, "CUDA")
}

impl Component {
    fn install(
        &self,
        directory: &Path,
        mirror_order: &[usize],
        mut progress: impl FnMut(u64, u64),
    ) -> Result<u64> {
        let mut last_error = None;
        for &index in mirror_order {
            let mirror = &self.mirrors[index];
            progress(0, mirror.bytes);
            log::info!(target: "CUDA", "正在從 {} 下載 {}", mirror.label, self.name);
            match mirror.install(directory, |bytes| progress(bytes, mirror.bytes)) {
                Ok(()) => return Ok(mirror.bytes),
                Err(error) => {
                    log::warn!(
                        target: "CUDA",
                        "從 {} 下載 {} 失敗：{error:#}",
                        mirror.label,
                        self.name
                    );
                    last_error = Some(error);
                }
            }
        }
        match last_error {
            Some(error) => Err(error),
            None => bail!("找不到可用的 CUDA 下載來源"),
        }
    }
}

impl ArchiveMirror {
    fn install(&self, directory: &Path, progress: impl FnMut(u64)) -> Result<()> {
        let spec = VerifiedDownload {
            url: self.url,
            expected_len: self.bytes,
            expected_sha256: self.sha256,
            log_target: "CUDA",
        };
        let archive = download_verified_archive(spec, directory, progress)
            .context("無法連線下載 NVIDIA 元件")?;
        futures_lite::future::block_on(self.extract(archive, directory))
    }

    async fn extract(&self, file: File, directory: &Path) -> Result<()> {
        let reader = BufReader::new(SyncFile(file));
        let mut zip = ZipFileReader::new(reader).await?;
        for &(source, filename) in self.files {
            let (index, entry) = zip
                .file()
                .entries()
                .iter()
                .enumerate()
                .find(|(_, entry)| entry.filename().as_str().ok() == Some(source))
                .with_context(|| format!("NVIDIA 封裝檔缺少 {source}"))?;
            let size = entry.uncompressed_size();
            ensure!(size <= super::MAX_PACKAGE, "NVIDIA 封裝檔解壓後過大");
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
            .flat_map(|component| {
                component.mirrors[0]
                    .files
                    .iter()
                    .map(|&(_, filename)| filename)
            })
            .collect();
        for (index, filename) in required.iter().enumerate() {
            fs::write(directory.path().join(filename), b"")?;
            assert_eq!(is_installed(directory.path()), index + 1 == required.len());
        }
        Ok(())
    }

    #[test]
    fn all_mirrors_extract_identical_destination_files() {
        for component in COMPONENTS {
            assert!(component.mirrors.len() >= 2);
            let expected: Vec<&str> = component.mirrors[0]
                .files
                .iter()
                .map(|&(_, dest)| dest)
                .collect();
            for mirror in component.mirrors {
                assert_eq!(mirror.sha256.len(), 64);
                let actual: Vec<&str> = mirror.files.iter().map(|&(_, dest)| dest).collect();
                assert_eq!(actual, expected);
            }
        }
    }
}
