use super::package::Worker;
use crate::diagnostics::ChildLog;
use anyhow::{Context, Result, bail, ensure};
use listenfolio_transcription::{
    transcript::{Transcript, TranscriptionControl},
    worker_protocol::{CUDA_VERSION, Event, PROBE_ARGUMENT},
};
use std::{
    ffi::OsString,
    fs::File,
    io::{BufRead, BufReader, Read, Seek},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

fn command(worker: &Worker) -> Command {
    let mut command = Command::new(&worker.executable);
    command.current_dir(&worker.runtime_dir);
    command.env(
        "PATH",
        prepend_path(&worker.runtime_dir, std::env::var_os("PATH")),
    );
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command.stdin(Stdio::null());
    command
}

fn prepend_path(runtime_dir: &Path, existing: Option<OsString>) -> OsString {
    let mut paths = vec![runtime_dir.to_path_buf()];
    if let Some(existing) = &existing
        && !existing.is_empty()
    {
        paths.extend(std::env::split_paths(existing).filter(|path| !path.as_os_str().is_empty()));
    }
    std::env::join_paths(paths).unwrap_or_else(|_| {
        let mut combined = OsString::from(runtime_dir.as_os_str());
        if let Some(existing) = existing
            && !existing.is_empty()
        {
            combined.push(";");
            combined.push(existing);
        }
        combined
    })
}

fn wait(
    child: &mut Child,
    interrupted: impl Fn() -> bool,
    output: &mut ChildLog,
) -> Result<ExitStatus> {
    loop {
        output.poll();
        match child.try_wait() {
            Ok(Some(status)) => {
                output.poll();
                return Ok(status);
            }
            Ok(None) if !interrupted() => thread::sleep(Duration::from_millis(60)),
            outcome => {
                let _ = child.kill();
                let _ = child.wait();
                outcome?;
                bail!("CUDA 程序已中止");
            }
        }
    }
}

pub fn probe(worker: &Worker) -> Result<()> {
    let mut output = tempfile::tempfile()?;
    let mut logs = ChildLog::new("CUDA", &std::env::temp_dir())?;
    let mut child = command(worker)
        .arg(PROBE_ARGUMENT)
        .stdout(output.try_clone()?)
        .stderr(logs.writer()?)
        .spawn()
        .context("無法啟動 CUDA 程序")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let start = Instant::now();
    let status = wait(
        &mut child,
        || start.elapsed() > Duration::from_secs(15),
        &mut logs,
    )
    .context("CUDA 初始化逾時")?;
    check_exit(status, &logs)?;
    output.rewind()?;
    let mut protocol = String::new();
    output.take(256).read_to_string(&mut protocol)?;
    let protocol = protocol.trim();
    ensure!(protocol == CUDA_VERSION, "CUDA 加速包版本不相容");
    log::info!(target: "CUDA", "GPU 初始化成功（{protocol}）。");
    Ok(())
}

fn check_exit(status: ExitStatus, output: &ChildLog) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    let detail = output.tail()?;
    if detail.is_empty() {
        bail!("CUDA 程序執行失敗 ({status})。請確認 NVIDIA 驅動程式與加速包完整性。");
    }
    bail!("CUDA 程序執行失敗 ({status})：{detail}")
}

pub fn transcribe(
    worker: &Worker,
    model: &Path,
    input: &Path,
    control: &TranscriptionControl,
    on_ready: impl FnOnce() + Send,
) -> Result<Transcript> {
    ensure!(!control.cancelled(), "轉錄已停止");
    let output = tempfile::tempdir()?;
    let result_file = output.path().join("transcript.json");
    let mut logs = ChildLog::new("CUDA", output.path())?;
    let mut child = command(worker)
        .arg(model)
        .arg(input)
        .arg(&result_file)
        .stdout(Stdio::piped())
        .stderr(logs.writer()?)
        .spawn()
        .context("無法啟動 CUDA 轉錄")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let stdout = child.stdout.take().context("無法取得 CUDA 轉錄輸出")?;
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
                    None => log::info!(target: "CUDA", "{line}"),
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
            .any(|line| line.contains("using CUDA") && line.contains("backend"))
            && !gpu_log
                .lines()
                .any(|line| line.contains("failed to initialize CUDA")),
        "Whisper 未確認使用 CUDA 後端"
    );
    read_transcript(&result_file, control)
}

fn read_transcript(path: &Path, control: &TranscriptionControl) -> Result<Transcript> {
    let result = File::open(path).context("找不到 CUDA 逐字稿")?;
    let transcript =
        serde_json::from_reader(BufReader::new(result)).context("無法讀取 CUDA 逐字稿")?;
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
    #[ignore = "requires a CUDA release or debug build, an NVIDIA GPU, a model, and an MP3 fixture"]
    fn transcribes_with_cuda_worker() -> Result<()> {
        let model = std::env::var_os("LISTENFOLIO_CUDA_TEST_MODEL")
            .context("設定 LISTENFOLIO_CUDA_TEST_MODEL")?;
        let audio = std::env::var_os("LISTENFOLIO_CUDA_TEST_AUDIO")
            .context("設定 LISTENFOLIO_CUDA_TEST_AUDIO")?;
        let worker = crate::cuda::enable(|_, _| {})?;
        let transcript = transcribe(
            &worker,
            Path::new(&model),
            Path::new(&audio),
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

    #[test]
    fn prepends_runtime_directory_to_path() {
        let runtime = Path::new(r"C:\ListenFolio\cuda\12.9.1");
        let existing = OsString::from(r"C:\Windows\System32;C:\Tools");
        let combined = prepend_path(runtime, Some(existing));
        let entries: Vec<_> = std::env::split_paths(&combined).collect();
        assert_eq!(entries.first().map(std::path::PathBuf::as_path), Some(runtime));
        assert_eq!(entries.len(), 3);
        assert_eq!(prepend_path(runtime, Some(OsString::new())), runtime.as_os_str());
        assert_eq!(prepend_path(runtime, None), runtime.as_os_str());
    }
}
