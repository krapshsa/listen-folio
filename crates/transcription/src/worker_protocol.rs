use crate::transcript::{DecodingMode, TranscriptionControl};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

pub const PROBE_ARGUMENT: &str = "--probe";
pub const JOB_ARGUMENT: &str = "--job";
pub const WORKER_VERSION: &str = "listenfolio-vulkan/2";

const READY: &str = "ready";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerJob {
    pub model: PathBuf,
    pub input: PathBuf,
    pub output: PathBuf,
    #[serde(default)]
    pub decoding: DecodingMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vad_model: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeResponse {
    pub version: String,
    pub device_name: Option<String>,
}

impl ProbeResponse {
    pub fn parse(output: &str) -> Option<Self> {
        let lines: Vec<&str> = output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        let start = lines
            .iter()
            .position(|line| line.starts_with("listenfolio-vulkan/"))
            .unwrap_or(0);
        let version = (*lines.get(start)?).to_owned();
        let device_name = lines.get(start + 1).map(|&line| line.to_owned());
        Some(Self {
            version,
            device_name,
        })
    }
}

pub enum Event {
    Ready,
    Progress(u8),
}

impl Event {
    pub fn parse(line: &str) -> Option<Self> {
        match line.trim() {
            READY => Some(Self::Ready),
            text => text.parse().ok().map(Self::Progress),
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ready => output.write_str(READY),
            Self::Progress(percent) => percent.fmt(output),
        }
    }
}

struct FinishGuard<'a>(&'a AtomicBool);

impl Drop for FinishGuard<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn emit_pending_events(
    writer: &mut impl Write,
    ready: &AtomicBool,
    control: &TranscriptionControl,
    announced: &mut bool,
    last: &mut u8,
) -> bool {
    if !*announced && ready.load(Ordering::Acquire) {
        if writeln!(writer, "{}", Event::Ready)
            .and_then(|_| writer.flush())
            .is_err()
        {
            control.cancel();
            return false;
        }
        *announced = true;
    }
    let progress = control.progress();
    if progress != *last {
        if writeln!(writer, "{}", Event::Progress(progress))
            .and_then(|_| writer.flush())
            .is_err()
        {
            control.cancel();
            return false;
        }
        *last = progress;
    }
    true
}

pub fn run_with_progress_reporter<T, W: Write + Send>(
    mut writer: W,
    control: &TranscriptionControl,
    poll_interval: Duration,
    work: impl FnOnce(&dyn Fn()) -> T,
) -> T {
    let finished = AtomicBool::new(false);
    let ready = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut last = 0;
            let mut announced = false;
            while !finished.load(Ordering::Acquire) {
                if !emit_pending_events(&mut writer, &ready, control, &mut announced, &mut last) {
                    return;
                }
                thread::sleep(poll_interval);
            }
            let _ = emit_pending_events(&mut writer, &ready, control, &mut announced, &mut last);
        });
        let _guard = FinishGuard(&finished);
        work(&|| {
            ready.store(true, Ordering::Release);
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_probe_response_with_and_without_device_name() {
        assert_eq!(
            ProbeResponse::parse("listenfolio-vulkan/2\nNVIDIA GeForce RTX 4080\n"),
            Some(ProbeResponse {
                version: WORKER_VERSION.into(),
                device_name: Some("NVIDIA GeForce RTX 4080".into()),
            })
        );
        assert_eq!(
            ProbeResponse::parse("listenfolio-vulkan/2\n"),
            Some(ProbeResponse {
                version: WORKER_VERSION.into(),
                device_name: None,
            })
        );
        assert_eq!(ProbeResponse::parse("   \n"), None);
        assert_eq!(
            ProbeResponse::parse("vkLayer: warning\nlistenfolio-vulkan/2\nRTX 4090\n"),
            Some(ProbeResponse {
                version: WORKER_VERSION.into(),
                device_name: Some("RTX 4090".into()),
            })
        );
    }

    #[test]
    fn round_trips_worker_job_json() {
        let job = WorkerJob {
            model: PathBuf::from("ggml-large-v3.bin"),
            input: PathBuf::from("audio.mp3"),
            output: PathBuf::from("transcript.json"),
            decoding: DecodingMode::BeamSearch { beam_size: 3 },
            vad_model: Some(PathBuf::from("ggml-silero-v6.2.0.bin")),
        };
        let encoded = serde_json::to_string(&job).unwrap();
        let decoded: WorkerJob = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, job);
    }

    #[test]
    fn progress_reporter_flushes_ready_for_fast_jobs_and_does_not_deadlock_on_panic() {
        let output = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        struct SharedBuf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl Write for SharedBuf {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let control = TranscriptionControl::default();
        let value = run_with_progress_reporter(
            SharedBuf(std::sync::Arc::clone(&output)),
            &control,
            Duration::from_millis(200),
            |on_ready| {
                on_ready();
                control.set_progress(100);
                42
            },
        );
        assert_eq!(value, 42);
        let text = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        let events: Vec<&str> = text.lines().collect();
        assert!(events.contains(&"ready"), "expected Ready event, got {events:?}");
        assert!(events.contains(&"100"), "expected final progress, got {events:?}");

        let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_with_progress_reporter(
                std::io::sink(),
                &TranscriptionControl::default(),
                Duration::from_millis(10),
                |_| -> () { panic!("simulated worker panic") },
            );
        }));
        assert!(panic_result.is_err());

        fn assert_send_write<W: Write + Send>(_: W) {}
        assert_send_write(std::io::stdout());
    }
}
