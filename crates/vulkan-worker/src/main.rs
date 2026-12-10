use anyhow::{Context, Result, ensure};
use listenfolio_transcription::{
    transcript::{DtwPreset, TranscribeJob, TranscriptionControl, transcribe},
    worker_protocol::{Event, JOB_ARGUMENT, PROBE_ARGUMENT, WORKER_VERSION, WorkerJob},
};
use std::{
    ffi::CStr,
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use whisper_rs::whisper_rs_sys::{
    ggml_backend_dev_count, ggml_backend_dev_description, ggml_backend_dev_get,
    ggml_backend_dev_init, ggml_backend_dev_memory, ggml_backend_dev_t, ggml_backend_dev_type,
    ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU,
    ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU, ggml_backend_free,
};

struct SelectedGpu {
    device: ggml_backend_dev_t,
    whisper_index: i32,
    discrete: bool,
    memory_total: usize,
    description: String,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let gpu = select_best_gpu().context("找不到可用的 Vulkan GPU，請檢查顯示卡驅動程式")?;
    if args.len() == 1 && args[0] == PROBE_ARGUMENT {
        // GGML supplies the device pointer and retains it for the process lifetime.
        let backend = unsafe { ggml_backend_dev_init(gpu.device, std::ptr::null()) };
        ensure!(!backend.is_null(), "Vulkan GPU 初始化失敗");
        // The probe owns the backend instance it just created.
        unsafe { ggml_backend_free(backend) };
        println!("{WORKER_VERSION}");
        if !gpu.description.is_empty() {
            println!("{}", gpu.description);
        }
        return Ok(());
    }

    let job = parse_worker_job(&args)?;
    let control = TranscriptionControl::default();
    let finished = AtomicBool::new(false);
    let ready = AtomicBool::new(false);
    let transcript = thread::scope(|scope| {
        scope.spawn(|| {
            let mut last = 0;
            let mut announced = false;
            let mut stdout = std::io::stdout().lock();
            while !finished.load(Ordering::Relaxed) {
                if !announced && ready.load(Ordering::Relaxed) {
                    if writeln!(stdout, "{}", Event::Ready)
                        .and_then(|_| stdout.flush())
                        .is_err()
                    {
                        control.cancel();
                        break;
                    }
                    announced = true;
                }
                let progress = control.progress();
                if progress != last {
                    if writeln!(stdout, "{}", Event::Progress(progress))
                        .and_then(|_| stdout.flush())
                        .is_err()
                    {
                        control.cancel();
                        break;
                    }
                    last = progress;
                }
                thread::sleep(Duration::from_millis(100));
            }
        });
        let result = transcribe(
            TranscribeJob {
                model: &job.model,
                input: &job.input,
                gpu_device: Some(gpu.whisper_index),
                dtw_preset: DtwPreset::from_model_path(&job.model),
                decoding: job.decoding,
                vad_model: job.vad_model.as_deref(),
            },
            &control,
            || {
                ready.store(true, Ordering::Relaxed);
            },
        );
        finished.store(true, Ordering::Relaxed);
        result
    })?;

    let mut writer = BufWriter::new(File::create(&job.output).context("無法建立逐字稿")?);
    serde_json::to_writer(&mut writer, &transcript)?;
    writer.flush()?;
    Ok(())
}

fn parse_worker_job(args: &[std::ffi::OsString]) -> Result<WorkerJob> {
    let [flag, job_path] = args else {
        anyhow::bail!("用法：listenfolio-vulkan {JOB_ARGUMENT} <工作 JSON>");
    };
    ensure!(
        flag == JOB_ARGUMENT,
        "用法：listenfolio-vulkan {JOB_ARGUMENT} <工作 JSON>"
    );
    let file = File::open(Path::new(job_path)).context("無法讀取 Vulkan 工作設定檔")?;
    serde_json::from_reader(BufReader::new(file)).context("無法解析 Vulkan 工作設定檔")
}

fn select_best_gpu() -> Option<SelectedGpu> {
    // Match whisper.cpp's GPU indexing: it increments `whisper_index` over every GPU/IGPU device.
    let count = unsafe { ggml_backend_dev_count() };
    let mut best: Option<SelectedGpu> = None;
    let mut whisper_index: i32 = 0;

    for index in 0..count {
        let Some((discrete, device)) = gpu_device_at(index) else {
            continue;
        };
        let current_index = whisper_index;
        whisper_index += 1;

        let Some(candidate) = inspect_gpu_candidate(device, current_index, discrete) else {
            continue;
        };
        if best.as_ref().is_none_or(|current| {
            (candidate.discrete, candidate.memory_total) > (current.discrete, current.memory_total)
        }) {
            best = Some(candidate);
        }
    }

    best
}

fn gpu_device_at(index: usize) -> Option<(bool, ggml_backend_dev_t)> {
    let device = unsafe { ggml_backend_dev_get(index) };
    if device.is_null() {
        return None;
    }
    let dev_type = unsafe { ggml_backend_dev_type(device) };
    if dev_type == ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU {
        Some((true, device))
    } else if dev_type == ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU {
        Some((false, device))
    } else {
        None
    }
}

fn inspect_gpu_candidate(
    device: ggml_backend_dev_t,
    whisper_index: i32,
    discrete: bool,
) -> Option<SelectedGpu> {
    let description = device_description(device);
    if is_software_renderer(&description) {
        return None;
    }
    let mut free = 0usize;
    let mut total = 0usize;
    unsafe { ggml_backend_dev_memory(device, &mut free, &mut total) };
    Some(SelectedGpu {
        device,
        whisper_index,
        discrete,
        memory_total: total,
        description,
    })
}

fn device_description(device: ggml_backend_dev_t) -> String {
    let raw = unsafe { ggml_backend_dev_description(device) };
    if raw.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .trim()
        .to_owned()
}

fn is_software_renderer(description: &str) -> bool {
    let lower = description.to_ascii_lowercase();
    lower.contains("llvmpipe")
        || lower.contains("lavapipe")
        || lower.contains("swiftshader")
        || lower.contains("microsoft basic render")
        || lower.contains("warp")
}

#[cfg(test)]
mod tests {
    use super::is_software_renderer;

    #[test]
    fn filters_software_vulkan_renderers() {
        assert!(is_software_renderer("llvmpipe (LLVM 18.1, 256 bits)"));
        assert!(is_software_renderer("SwiftShader Device (Subzero)"));
        assert!(is_software_renderer("Microsoft Basic Render Driver"));
        assert!(!is_software_renderer("NVIDIA GeForce RTX 4080"));
        assert!(!is_software_renderer("AMD Radeon RX 7800 XT"));
        assert!(!is_software_renderer("Intel(R) UHD Graphics 770"));
    }
}
