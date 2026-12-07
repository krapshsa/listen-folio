use anyhow::{Context, Result, ensure};
use listenfolio_transcription::{
    transcript::{DtwPreset, TranscribeJob, TranscriptionControl, transcribe},
    worker_protocol::{CUDA_VERSION, Event, PROBE_ARGUMENT},
};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use whisper_rs::whisper_rs_sys::{
    ggml_backend_dev_by_type, ggml_backend_dev_init,
    ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU, ggml_backend_free,
};

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // GGML owns the device registry. This only tests whether it exposed a GPU.
    let gpu =
        unsafe { ggml_backend_dev_by_type(ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU) };
    ensure!(!gpu.is_null(), "找不到可用的 NVIDIA GPU，請檢查驅動程式");
    if args.len() == 1 && args[0] == PROBE_ARGUMENT {
        // GGML supplies the device pointer and retains it for the process lifetime.
        let backend = unsafe { ggml_backend_dev_init(gpu, std::ptr::null()) };
        ensure!(!backend.is_null(), "NVIDIA GPU 初始化失敗");
        // The probe owns the backend instance it just created.
        unsafe { ggml_backend_free(backend) };
        println!("{CUDA_VERSION}");
        return Ok(());
    }

    let [model, input, output] = args.as_slice() else {
        anyhow::bail!("用法：listenfolio-cuda <模型> <MP3> <逐字稿 JSON>");
    };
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
        let model_path = Path::new(model);
        let result = transcribe(
            TranscribeJob {
                model: model_path,
                input: Path::new(input),
                use_gpu: true,
                dtw_preset: DtwPreset::from_model_path(model_path),
            },
            &control,
            || {
                ready.store(true, Ordering::Relaxed);
            },
        );
        finished.store(true, Ordering::Relaxed);
        result
    })?;

    let mut writer = BufWriter::new(File::create(output).context("無法建立逐字稿")?);
    serde_json::to_writer(&mut writer, &transcript)?;
    writer.flush()?;
    Ok(())
}
