use crate::diagnostics::ChildLog;
use anyhow::{Context, Result, bail, ensure};
use listenfolio_transcription::{
    transcript::{DecodingMode, Transcript, TranscriptionControl},
    worker_protocol::{Event, JOB_ARGUMENT, PROBE_ARGUMENT, ProbeResponse, WORKER_VERSION, WorkerJob},
};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

const WORKER: &str = "listenfolio-vulkan.exe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worker {
    executable: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbedGpu {
    pub worker: Worker,
    pub device_name: Option<String>,
}

pub fn worker() -> Option<Worker> {
    if !cfg!(target_arch = "x86_64") || !vulkan_runtime_installed() {
        return None;
    }
    bundled_executable().map(|executable| Worker { executable })
}

fn bundled_executable() -> Option<PathBuf> {
    let path = crate::app_dirs::executable_dir().ok()?.join(WORKER);
    path.is_file().then_some(path)
}

fn vulkan_runtime_installed() -> bool {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = [0u16; 1024];
    // SAFETY: `buffer` is writable and its length is passed in UTF-16 code units.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    length > 0
        && length < buffer.len()
        && PathBuf::from(OsString::from_wide(&buffer[..length]))
            .join("vulkan-1.dll")
            .is_file()
}

fn command(worker: &Worker) -> Command {
    let mut command = Command::new(&worker.executable);
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command.stdin(Stdio::null());
    command
}

fn wait(
    child: &mut Child,
    interrupted: impl Fn() -> bool,
    output: &mut ChildLog,
) -> Result<ExitStatus> {
    crate::child_process::wait_with_log(child, output, interrupted, |_| true)?
        .context("Vulkan 程序已中止")
}

pub fn probe(worker: &Worker) -> Result<ProbedGpu> {
    let mut output = tempfile::tempfile()?;
    let mut logs = ChildLog::new("Vulkan", &std::env::temp_dir())?;
    let mut child = command(worker)
        .arg(PROBE_ARGUMENT)
        .stdout(output.try_clone()?)
        .stderr(logs.writer()?)
        .spawn()
        .context("無法啟動 Vulkan 程序")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let start = Instant::now();
    let status = wait(
        &mut child,
        || start.elapsed() > Duration::from_secs(15),
        &mut logs,
    )
    .context("Vulkan 初始化逾時")?;
    check_exit(status, &logs)?;
    output.rewind()?;
    let mut raw = String::new();
    output.take(512).read_to_string(&mut raw)?;
    let response = ProbeResponse::parse(&raw).context("Vulkan 加速程式回應格式無效")?;
    ensure!(response.version == WORKER_VERSION, "Vulkan 加速程式版本不相容");
    if let Some(device) = &response.device_name {
        log::info!(target: "Vulkan", "GPU 初始化成功（{} · {device}）。", response.version);
    } else {
        log::info!(target: "Vulkan", "GPU 初始化成功（{}）。", response.version);
    }
    Ok(ProbedGpu {
        worker: worker.clone(),
        device_name: response.device_name,
    })
}

fn check_exit(status: ExitStatus, output: &ChildLog) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    let detail = output.tail()?;
    if detail.is_empty() {
        bail!("Vulkan 程序執行失敗 ({status})。請確認顯示卡驅動程式與套件完整性。");
    }
    bail!("Vulkan 程序執行失敗 ({status})：{detail}")
}

pub struct TranscribeOptions<'a> {
    pub model: &'a Path,
    pub input: &'a Path,
    pub decoding: DecodingMode,
    pub vad_model: Option<&'a Path>,
}

pub fn transcribe(
    worker: &Worker,
    options: TranscribeOptions<'_>,
    control: &TranscriptionControl,
    on_ready: impl FnOnce() + Send,
) -> Result<Transcript> {
    ensure!(!control.cancelled(), "轉錄已停止");
    let output = tempfile::tempdir()?;
    let result_file = output.path().join("transcript.json");
    let mut logs = ChildLog::new("Vulkan", output.path())?;
    let job_file = output.path().join("job.json");
    let job = WorkerJob {
        model: options.model.to_path_buf(),
        input: options.input.to_path_buf(),
        output: result_file.clone(),
        decoding: options.decoding,
        vad_model: options.vad_model.map(Path::to_path_buf),
    };
    let writer = File::create(&job_file).context("無法建立 Vulkan 工作設定檔")?;
    serde_json::to_writer(writer, &job).context("無法寫入 Vulkan 工作設定檔")?;
    let mut child = command(worker)
        .arg(JOB_ARGUMENT)
        .arg(&job_file)
        .stdout(Stdio::piped())
        .stderr(logs.writer()?)
        .spawn()
        .context("無法啟動 Vulkan 轉錄")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let stdout = child.stdout.take().context("無法取得 Vulkan 轉錄輸出")?;
    let status = thread::scope(|scope| {
        scope.spawn(move || {
            let mut ready = Some(on_ready);
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                match Event::parse(&line) {
                    Some(Event::Ready) => {
                        if let Some(ready) = ready.take() {
                            ready();
                        }
                    }
                    Some(Event::Progress(percent)) => control.set_progress(percent),
                    None => log::info!(target: "Vulkan", "{line}"),
                }
            }
        });
        wait(&mut child, || control.cancelled(), &mut logs)
    })?;
    check_exit(status, &logs)?;
    let mut gpu_log = String::new();
    logs.reader()?
        .take(64 * 1024)
        .read_to_string(&mut gpu_log)?;
    ensure!(
        gpu_log
            .lines()
            .any(|line| line.contains("using Vulkan") && line.contains("backend"))
            && !gpu_log
                .lines()
                .any(|line| line.contains("failed to initialize Vulkan")),
        "Whisper 未確認使用 Vulkan 後端"
    );
    read_transcript(&result_file, control)
}

fn read_transcript(path: &Path, control: &TranscriptionControl) -> Result<Transcript> {
    let result = File::open(path).context("找不到 Vulkan 逐字稿")?;
    let transcript =
        serde_json::from_reader(BufReader::new(result)).context("無法讀取 Vulkan 逐字稿")?;
    // A short run can exit before the worker's periodic progress report.
    control.set_progress(100);
    Ok(transcript)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(target_arch = "x86_64")]
    #[test]
    #[ignore = "requires a Vulkan release or debug build, a Vulkan GPU, a model, and an MP3 fixture"]
    fn transcribes_with_vulkan_worker() -> Result<()> {
        let model = std::env::var_os("LISTENFOLIO_GPU_TEST_MODEL")
            .context("設定 LISTENFOLIO_GPU_TEST_MODEL")?;
        let audio = std::env::var_os("LISTENFOLIO_GPU_TEST_AUDIO")
            .context("設定 LISTENFOLIO_GPU_TEST_AUDIO")?;
        let worker = worker().context("找不到 listenfolio-vulkan.exe 或 vulkan-1.dll")?;
        let probed = probe(&worker)?;
        let transcript = transcribe(
            &probed.worker,
            TranscribeOptions {
                model: Path::new(&model),
                input: Path::new(&audio),
                decoding: DecodingMode::BeamSearch { beam_size: 3 },
                vad_model: None,
            },
            &TranscriptionControl::default(),
            || {},
        )?;
        assert!(!transcript.segments.is_empty());
        Ok(())
    }

    #[test]
    fn marks_progress_complete_only_after_the_worker_result_is_readable() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("transcript.json");
        let control = TranscriptionControl::default();
        fs::write(&path, "{").unwrap();
        assert!(read_transcript(&path, &control).is_err());
        assert_eq!(control.progress(), 0);

        let transcript = Transcript {
            duration: Duration::from_secs(1),
            segments: vec![],
        };
        fs::write(&path, serde_json::to_vec(&transcript).unwrap()).unwrap();
        read_transcript(&path, &control).unwrap();
        assert_eq!(control.progress(), 100);
    }
}
