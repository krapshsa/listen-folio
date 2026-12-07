use std::fmt;

pub const PROBE_ARGUMENT: &str = "--probe";
pub const CUDA_VERSION: &str = "listenfolio-cuda/1";

const READY: &str = "ready";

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
