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
        .context("Vulkan process aborted")
}

pub fn probe(worker: &Worker) -> Result<ProbedGpu> {
    let mut output = tempfile::tempfile()?;
    let mut logs = ChildLog::new("Vulkan", &std::env::temp_dir())?;
    let mut child = command(worker)
        .arg(PROBE_ARGUMENT)
        .stdout(output.try_clone()?)
        .stderr(logs.writer()?)
        .spawn()
        .context("Failed to start Vulkan process")?;
    let _job = crate::child_process::bind_child_to_parent(&mut child)?;
    let start = Instant::now();
    let status = wait(
        &mut child,
        || start.elapsed() > Duration::from_secs(15),
        &mut logs,
    )
    .context("Vulkan initialization timed out")?;
    check_exit(status, &logs)?;
    output.rewind()?;
    let response = parse_probe_stdout(output).context("Invalid Vulkan worker response format")?;
    ensure!(
        response.version == WORKER_VERSION,
        "Incompatible Vulkan worker version"
    );
    if let Some(device) = &response.device_name {
        log::info!(target: "Vulkan", "GPU initialized ({} · {device}).", response.version);
    } else {
        log::info!(target: "Vulkan", "GPU initialized ({}).", response.version);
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
        bail!("Vulkan worker failed ({status}). Verify graphics drivers and package integrity.");
    }
    bail!("Vulkan worker failed ({status}): {detail}")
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
    ensure!(!control.cancelled(), "Transcription cancelled");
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
    let writer = File::create(&job_file).context("Failed to create Vulkan job config file")?;
    serde_json::to_writer(writer, &job).context("Failed to write Vulkan job config file")?;
    let mut child = command(worker)
        .arg(JOB_ARGUMENT)
        .arg(&job_file)
        .stdout(Stdio::piped())
        .stderr(logs.writer()?)
        .spawn()
        .context("Failed to start Vulkan transcription")?;
    let job_handle = crate::child_process::bind_child_to_parent(&mut child)?;
    let stdout = child
        .stdout
        .take()
        .context("Failed to capture Vulkan transcription output")?;
    let status = thread::scope(|scope| {
        scope.spawn(move || {
            let mut ready = Some(on_ready);
            drain_worker_stdout(BufReader::new(stdout), control, || {
                if let Some(ready) = ready.take() {
                    ready();
                }
            });
        });
        let result = wait(&mut child, || control.cancelled(), &mut logs);
        drop(job_handle);
        result
    })?;
    check_exit(status, &logs)?;
    confirm_vulkan_backend(logs.reader()?)?;
    read_transcript(&result_file, control)
}

const MAX_PROBE_STDOUT_BYTES: u64 = 16 * 1024;
const MAX_WORKER_LINE_BYTES: usize = 16 * 1024;

fn parse_probe_stdout(reader: impl Read) -> Result<ProbeResponse> {
    let mut raw = Vec::new();
    reader
        .take(MAX_PROBE_STDOUT_BYTES)
        .read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw);
    ProbeResponse::parse(&text).context("Invalid Vulkan worker response format")
}

fn read_capped_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    cap: usize,
) -> std::io::Result<usize> {
    buf.clear();
    let mut total = 0usize;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(total);
        }
        let newline = available.iter().position(|&b| b == b'\n');
        let chunk_len = newline.map_or(available.len(), |idx| idx + 1);
        let remaining_cap = cap.saturating_sub(buf.len());
        if remaining_cap > 0 {
            buf.extend_from_slice(&available[..chunk_len.min(remaining_cap)]);
        }
        reader.consume(chunk_len);
        total += chunk_len;
        if newline.is_some() {
            return Ok(total);
        }
    }
}

fn drain_worker_stdout(
    mut reader: impl BufRead,
    control: &TranscriptionControl,
    mut on_ready: impl FnMut(),
) {
    let mut raw = Vec::new();
    loop {
        match read_capped_line(&mut reader, &mut raw, MAX_WORKER_LINE_BYTES) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&raw);
                let line = text.trim_end_matches(['\r', '\n']);
                match Event::parse(line) {
                    Some(Event::Ready) => on_ready(),
                    Some(Event::Progress(percent)) => control.set_progress(percent),
                    None => log::info!(target: "Vulkan", "{line}"),
                }
            }
        }
    }
}

fn confirm_vulkan_backend(reader: impl Read) -> Result<()> {
    let mut reader = BufReader::new(reader);
    let mut raw = Vec::new();
    let mut used_vulkan = false;
    let mut failed_vulkan = false;
    loop {
        if read_capped_line(&mut reader, &mut raw, MAX_WORKER_LINE_BYTES)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&raw);
        if line.contains("using Vulkan") && line.contains("backend") {
            used_vulkan = true;
        }
        if line.contains("failed to initialize Vulkan") {
            failed_vulkan = true;
        }
    }
    ensure!(
        used_vulkan && !failed_vulkan,
        "Whisper did not confirm using the Vulkan backend"
    );
    Ok(())
}

fn read_transcript(path: &Path, control: &TranscriptionControl) -> Result<Transcript> {
    let result = File::open(path).context("Vulkan transcript file not found")?;
    let transcript =
        serde_json::from_reader(BufReader::new(result)).context("Failed to read Vulkan transcript")?;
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
            .context("Set LISTENFOLIO_GPU_TEST_MODEL")?;
        let audio = std::env::var_os("LISTENFOLIO_GPU_TEST_AUDIO")
            .context("Set LISTENFOLIO_GPU_TEST_AUDIO")?;
        let worker = worker().context("listenfolio-vulkan.exe or vulkan-1.dll not found")?;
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

    #[test]
    fn worker_stdout_survives_non_utf8_and_stderr_confirms_vulkan_past_64kib() {
        let mut stdout_bytes = Vec::new();
        stdout_bytes.extend_from_slice(b"driver noise \xff\xfe bytes\n");
        stdout_bytes.extend_from_slice(b"ready\n");
        stdout_bytes.extend_from_slice(b"80\n");
        let control = TranscriptionControl::default();
        let mut saw_ready = false;
        drain_worker_stdout(std::io::Cursor::new(stdout_bytes), &control, || {
            saw_ready = true;
        });
        assert!(saw_ready);
        assert_eq!(control.progress(), 80);

        let mut stderr_bytes = "Loading metadata and driver log line\n"
            .repeat(2_500)
            .into_bytes();
        stderr_bytes.extend_from_slice(b"non-utf8 \xff\xfe line\n");
        stderr_bytes.extend_from_slice(b"ggml_vulkan: using Vulkan0 backend\n");
        assert!(confirm_vulkan_backend(std::io::Cursor::new(stderr_bytes.clone())).is_ok());

        stderr_bytes.extend_from_slice(b"whisper: failed to initialize Vulkan\n");
        assert!(confirm_vulkan_backend(std::io::Cursor::new(stderr_bytes)).is_err());
    }

    #[test]
    fn probe_stdout_survives_non_utf8_driver_noise_and_caps_line_reads() {
        let probe_bytes = b"ICD noise \xff\xfe\nlistenfolio-vulkan/2\nAMD Radeon RX 7900\n";
        let response = parse_probe_stdout(std::io::Cursor::new(probe_bytes)).unwrap();
        assert_eq!(response.version, WORKER_VERSION);
        assert_eq!(response.device_name.as_deref(), Some("AMD Radeon RX 7900"));

        let huge_line = vec![b'x'; MAX_WORKER_LINE_BYTES * 3];
        let mut reader = BufReader::new(std::io::Cursor::new(huge_line));
        let mut buf = Vec::new();
        let consumed = read_capped_line(&mut reader, &mut buf, MAX_WORKER_LINE_BYTES).unwrap();
        assert_eq!(consumed, MAX_WORKER_LINE_BYTES * 3);
        assert_eq!(buf.len(), MAX_WORKER_LINE_BYTES);
    }
}
