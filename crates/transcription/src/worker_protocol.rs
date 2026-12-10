use crate::transcript::DecodingMode;
use serde::{Deserialize, Serialize};
use std::{fmt, path::PathBuf};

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
        let mut lines = output.lines().map(str::trim).filter(|line| !line.is_empty());
        let version = lines.next()?.to_owned();
        let device_name = lines.next().map(str::to_owned);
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
}
