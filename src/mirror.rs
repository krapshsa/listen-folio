use anyhow::{Context, Result, anyhow, ensure};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, Write},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadErrorKind {
    Integrity,
    DiskWrite,
}

#[derive(Debug)]
pub struct DownloadError {
    pub kind: DownloadErrorKind,
    message: &'static str,
    source: Option<io::Error>,
}

impl DownloadError {
    pub(crate) const fn integrity(message: &'static str) -> Self {
        Self {
            kind: DownloadErrorKind::Integrity,
            message,
            source: None,
        }
    }

    pub(crate) const fn disk_write(message: &'static str, source: io::Error) -> Self {
        Self {
            kind: DownloadErrorKind::DiskWrite,
            message,
            source: Some(source),
        }
    }
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for DownloadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_ref()
            .map(|error| error as &(dyn std::error::Error + 'static))
    }
}

const USER_AGENT: &str = "ListenFolio";
const PROBE_BYTES: u64 = 512 * 1024;
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const PROBE_READ_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_OVERALL_DEADLINE: Duration = Duration::from_secs(6);
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_BUFFER_BYTES: usize = 1024 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);
const MAX_RESUME_ATTEMPTS: usize = 3;

#[derive(Clone, Copy)]
pub struct MirrorCandidate<'a> {
    pub label: &'a str,
    pub url: &'a str,
}

#[derive(Clone, Copy)]
pub struct VerifiedDownload<'a> {
    pub url: &'a str,
    pub expected_len: u64,
    pub expected_sha256: &'a str,
    pub log_target: &'a str,
}

#[derive(Clone, Copy)]
pub struct VerifiedBoundedDownload<'a> {
    pub url: &'a str,
    pub byte_limit: u64,
    pub expected_sha256: &'a str,
    pub log_target: &'a str,
}

#[derive(Clone, Copy)]
pub struct StreamDownload<'a> {
    pub url: &'a str,
    pub known_total: Option<u64>,
    pub byte_limit: u64,
    pub expected_sha256: Option<&'a str>,
    pub read_timeout: Duration,
}

pub type HttpResponse = ureq::http::Response<ureq::Body>;

pub fn tls_config() -> ureq::tls::TlsConfig {
    static PROVIDER: std::sync::OnceLock<std::sync::Arc<rustls::crypto::CryptoProvider>> =
        std::sync::OnceLock::new();
    #[expect(
        deprecated,
        reason = "ring avoids aws-lc-sys CMake and NASM build prerequisites on Windows"
    )]
    let provider =
        PROVIDER.get_or_init(|| std::sync::Arc::new(rustls::crypto::ring::default_provider()));
    ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(std::sync::Arc::clone(provider))
        .build()
}

pub fn header_str<'a>(response: &'a HttpResponse, name: &str) -> Option<&'a str> {
    response.headers().get(name).and_then(|value| value.to_str().ok())
}

pub fn http_agent(connect_timeout: Duration, read_timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .tls_config(tls_config())
        .timeout_connect(Some(connect_timeout))
        .timeout_recv_response(Some(read_timeout))
        .timeout_per_read(Some(read_timeout))
        .build()
        .into()
}

pub fn hex_lower(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(LUT[(byte >> 4) as usize] as char);
        out.push(LUT[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn sha256_reader(reader: impl Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut buffered = BufReader::with_capacity(1024 * 1024, reader);
    loop {
        let bytes = buffered.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        let count = bytes.len();
        hash.update(bytes);
        buffered.consume(count);
    }
    Ok(hex_lower(&hash.finalize()))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let file = File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
    sha256_reader(file).with_context(|| format!("Failed to read {}", path.display()))
}

pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn parse_sha256_checksum<'a>(
    content: &'a str,
    target_name: &str,
    allow_bare_hash: bool,
) -> Option<&'a str> {
    let non_empty: Vec<&str> = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let single_line = non_empty.len() == 1;
    for line in non_empty {
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        if !is_sha256_hex(first) {
            continue;
        }
        match parts.next() {
            Some(name) => {
                let normalized = name.trim_start_matches('*').trim_start_matches("./");
                if normalized.eq_ignore_ascii_case(target_name) {
                    return Some(first);
                }
            }
            None if single_line && allow_bare_hash => return Some(first),
            None => {}
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileVerify {
    Missing,
    Invalid,
    Valid,
}

pub fn verify_file_sha256(
    path: &Path,
    expected_len: u64,
    expected_sha256: &str,
) -> Result<FileVerify> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(FileVerify::Missing),
        Err(error) => {
            return Err(error).with_context(|| format!("Failed to open {}", path.display()));
        }
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != expected_len {
        return Ok(FileVerify::Invalid);
    }
    if sha256_reader(file)? != expected_sha256 {
        return Ok(FileVerify::Invalid);
    }
    Ok(FileVerify::Valid)
}

#[derive(Clone, Copy)]
enum LengthConstraint {
    Exact(u64),
    AtMost(u64),
}

struct ProbeOutcome {
    index: usize,
    result: Result<(u64, Duration)>,
}

/// Probes candidates concurrently with a small Range request and places the
/// fastest reachable candidate first without waiting for slow or stalled mirrors.
pub fn order_by_speed(candidates: &[MirrorCandidate<'_>], log_target: &str) -> Vec<usize> {
    let default_order: Vec<usize> = (0..candidates.len()).collect();
    if candidates.len() <= 1 {
        return default_order;
    }

    let rx = spawn_probes(candidates);
    let deadline = Instant::now() + PROBE_OVERALL_DEADLINE;
    for _ in 0..candidates.len() {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let Ok(outcome) = rx.recv_timeout(remaining) else {
            break;
        };
        match outcome.result {
            Ok((bytes, elapsed)) => {
                let winner = candidates[outcome.index];
                log::info!(
                    target: log_target,
                    "Selected download mirror: {} ({} KB / {:.2}s)",
                    winner.label,
                    bytes.div_ceil(1024),
                    elapsed.as_secs_f64()
                );
                return prioritize_index(candidates.len(), outcome.index);
            }
            Err(error) => {
                log::debug!(
                    target: log_target,
                    "Skipped mirror {} during speed probe: {error:#}",
                    candidates[outcome.index].label
                );
            }
        }
    }

    log::warn!(
        target: log_target,
        "Mirror speed probe received no response; trying default order."
    );
    default_order
}

fn spawn_probes(candidates: &[MirrorCandidate<'_>]) -> mpsc::Receiver<ProbeOutcome> {
    let (tx, rx) = mpsc::channel();
    for (index, candidate) in candidates.iter().enumerate() {
        let tx = tx.clone();
        let url = candidate.url.to_owned();
        thread::spawn(move || {
            let result = probe_range(&url, PROBE_BYTES);
            let _ = tx.send(ProbeOutcome { index, result });
        });
    }
    rx
}

enum StreamError {
    Read(anyhow::Error),
    Fatal(anyhow::Error),
}

struct DownloadState<'a> {
    output: &'a mut File,
    hash: Sha256,
    received: u64,
    known_total: Option<u64>,
    byte_limit: u64,
    buffer: Vec<u8>,
    last_update: Instant,
}

impl<'a> DownloadState<'a> {
    fn new(output: &'a mut File, constraint: LengthConstraint) -> Result<Self> {
        output.set_len(0)?;
        output.rewind()?;
        let (known_total, byte_limit) = match constraint {
            LengthConstraint::Exact(len) => (Some(len), len),
            LengthConstraint::AtMost(limit) => (None, limit),
        };
        Ok(Self {
            output,
            hash: Sha256::new(),
            received: 0,
            known_total,
            byte_limit,
            buffer: vec![0u8; DOWNLOAD_BUFFER_BYTES],
            last_update: Instant::now(),
        })
    }

    fn reset(&mut self) -> Result<()> {
        self.output.set_len(0)?;
        self.output.rewind()?;
        self.hash = Sha256::new();
        self.received = 0;
        Ok(())
    }

    fn update_total_from_header(
        &mut self,
        response: &HttpResponse,
        constraint: LengthConstraint,
    ) -> Result<()> {
        if let LengthConstraint::AtMost(limit) = constraint {
            let total = header_str(response, "Content-Length")
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|&size| size > 0);
            if let Some(size) = total {
                ensure!(
                    size <= limit,
                    DownloadError::integrity("Remote file size exceeds expected limit")
                );
            }
            self.known_total = total;
            self.byte_limit = total.unwrap_or(limit);
        }
        Ok(())
    }

    fn is_complete(&self) -> bool {
        self.known_total
            .is_some_and(|expected| self.received == expected)
    }

    fn append_stream(
        &mut self,
        reader: impl Read,
        on_progress: &mut impl FnMut(u64, Option<u64>),
    ) -> std::result::Result<(), StreamError> {
        let mut sink = StreamSink {
            output: self.output,
            buffer: &mut self.buffer,
            received: &mut self.received,
            byte_limit: self.byte_limit,
            known_total: self.known_total,
            hash: Some(&mut self.hash),
            last_update: &mut self.last_update,
        };
        sink.copy_from(reader, on_progress)
    }
}

struct StreamSink<'a> {
    output: &'a mut File,
    buffer: &'a mut [u8],
    received: &'a mut u64,
    byte_limit: u64,
    known_total: Option<u64>,
    hash: Option<&'a mut Sha256>,
    last_update: &'a mut Instant,
}

impl StreamSink<'_> {
    fn copy_from(
        &mut self,
        mut reader: impl Read,
        on_progress: &mut impl FnMut(u64, Option<u64>),
    ) -> std::result::Result<(), StreamError> {
        loop {
            let count = reader
                .read(self.buffer)
                .context("Download read interrupted")
                .map_err(StreamError::Read)?;
            if count == 0 {
                return Ok(());
            }
            let next_received = self.received.checked_add(count as u64).ok_or_else(|| {
                StreamError::Fatal(anyhow!(DownloadError::integrity(
                    "Downloaded file size exceeds expected limit"
                )))
            })?;
            if next_received > self.byte_limit {
                return Err(StreamError::Fatal(anyhow!(DownloadError::integrity(
                    "Downloaded file size exceeds expected limit"
                ))));
            }
            self.output.write_all(&self.buffer[..count]).map_err(|error| {
                StreamError::Fatal(anyhow!(DownloadError::disk_write(
                    "Failed to write temporary file; check disk space",
                    error,
                )))
            })?;
            *self.received = next_received;
            if let Some(hasher) = self.hash.as_deref_mut() {
                hasher.update(&self.buffer[..count]);
            }
            if self.last_update.elapsed() >= PROGRESS_INTERVAL {
                on_progress(*self.received, self.known_total);
                *self.last_update = Instant::now();
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ResumeRequest<'a> {
    url: &'a str,
    constraint: LengthConstraint,
    expected_sha256: &'a str,
    log_target: &'a str,
}

/// Downloads a file with automatic HTTP Range resume on transient mid-stream
/// disconnects and verifies exact byte length and SHA-256.
pub fn download_verified_file(
    spec: VerifiedDownload<'_>,
    output: &mut File,
    on_progress: &mut impl FnMut(u64),
) -> Result<u64> {
    download_with_resume(
        ResumeRequest {
            url: spec.url,
            constraint: LengthConstraint::Exact(spec.expected_len),
            expected_sha256: spec.expected_sha256,
            log_target: spec.log_target,
        },
        output,
        &mut |downloaded, _| on_progress(downloaded),
    )
}

/// Downloads a file whose exact length is discovered from `Content-Length`
/// (bounded by `byte_limit`), with automatic HTTP Range resume and SHA-256 verification.
pub fn download_verified_bounded(
    spec: VerifiedBoundedDownload<'_>,
    output: &mut File,
    on_progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<u64> {
    download_with_resume(
        ResumeRequest {
            url: spec.url,
            constraint: LengthConstraint::AtMost(spec.byte_limit),
            expected_sha256: spec.expected_sha256,
            log_target: spec.log_target,
        },
        output,
        on_progress,
    )
}

/// Streams a single HTTP response (allowing HTTP gzip) into `output`,
/// enforcing `byte_limit` and optionally verifying the decompressed SHA-256.
pub fn download_stream(
    spec: StreamDownload<'_>,
    output: &mut File,
    on_progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<u64> {
    let response = http_agent(DOWNLOAD_CONNECT_TIMEOUT, spec.read_timeout)
        .get(spec.url)
        .call()
        .context("Failed to connect to download file")?;
    let total = spec.known_total.or_else(|| {
        header_str(&response, "Content-Length")
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|&size| size > 0)
    });
    if let Some(size) = total {
        ensure!(
            size <= spec.byte_limit,
            DownloadError::integrity("Remote file size exceeds expected limit")
        );
    }
    on_progress(0, total);

    let mut hasher = spec.expected_sha256.map(|_| Sha256::new());
    let mut downloaded = 0u64;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut last_update = Instant::now();
    let mut sink = StreamSink {
        output,
        buffer: &mut buffer,
        received: &mut downloaded,
        byte_limit: spec.byte_limit,
        known_total: total,
        hash: hasher.as_mut(),
        last_update: &mut last_update,
    };
    sink.copy_from(response.into_body().into_reader(), on_progress)
        .map_err(|error| match error {
            StreamError::Read(error) | StreamError::Fatal(error) => error,
        })?;
    ensure!(
        downloaded > 0,
        DownloadError::integrity("Downloaded file is empty")
    );
    if let (Some(expected), Some(hasher)) = (spec.expected_sha256, hasher) {
        ensure!(
            hex_lower(&hasher.finalize()).eq_ignore_ascii_case(expected),
            DownloadError::integrity("Downloaded file SHA-256 checksum mismatch")
        );
    }
    on_progress(downloaded, total.or(Some(downloaded)));
    Ok(downloaded)
}

fn download_with_resume(
    request: ResumeRequest<'_>,
    output: &mut File,
    on_progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<u64> {
    let agent = http_agent(DOWNLOAD_CONNECT_TIMEOUT, DOWNLOAD_READ_TIMEOUT);
    let mut state = DownloadState::new(output, request.constraint)?;
    let mut resume_attempts = 0usize;

    loop {
        let response = open_stream(&agent, request.url, state.received)?;
        if state.received == 0 {
            state.update_total_from_header(&response, request.constraint)?;
            on_progress(0, state.known_total);
        } else if response.status().as_u16() == 206 {
            validate_content_range(header_str(&response, "Content-Range"), state.received)?;
        } else {
            state.reset()?;
            state.update_total_from_header(&response, request.constraint)?;
            on_progress(0, state.known_total);
        }

        let started_offset = state.received;
        let outcome = state.append_stream(response.into_body().into_reader(), on_progress);
        let made_progress = state.received > started_offset;
        match outcome {
            Ok(()) if state.is_complete() || state.known_total.is_none() => break,
            Ok(()) if made_progress && resume_attempts < MAX_RESUME_ATTEMPTS => {
                resume_attempts += 1;
                log::warn!(
                    target: request.log_target,
                    "Download ended early ({} MB received), attempting resume #{resume_attempts}",
                    state.received / (1024 * 1024)
                );
            }
            Ok(()) => break,
            Err(StreamError::Read(error))
                if made_progress && resume_attempts < MAX_RESUME_ATTEMPTS =>
            {
                resume_attempts += 1;
                log::warn!(
                    target: request.log_target,
                    "Download interrupted ({} MB received), attempting resume #{resume_attempts}: {error:#}",
                    state.received / (1024 * 1024)
                );
            }
            Err(StreamError::Read(error) | StreamError::Fatal(error)) => return Err(error),
        }
    }

    ensure!(
        state.received > 0,
        DownloadError::integrity("Downloaded file is empty")
    );
    if let Some(expected_len) = state.known_total {
        ensure!(
            state.received == expected_len,
            DownloadError::integrity("Downloaded file is incomplete")
        );
    }
    ensure!(
        hex_lower(&state.hash.finalize()).eq_ignore_ascii_case(request.expected_sha256),
        DownloadError::integrity("Downloaded file SHA-256 checksum mismatch")
    );
    on_progress(state.received, state.known_total.or(Some(state.received)));
    Ok(state.received)
}

fn prioritize_index(len: usize, winner: usize) -> Vec<usize> {
    let mut order = Vec::with_capacity(len);
    order.push(winner);
    order.extend((0..len).filter(|&index| index != winner));
    order
}

fn probe_range(url: &str, limit: u64) -> Result<(u64, Duration)> {
    let started = Instant::now();
    let agent = http_agent(PROBE_CONNECT_TIMEOUT, PROBE_READ_TIMEOUT);
    let range = format!("bytes=0-{}", limit.saturating_sub(1));
    let response = agent
        .get(url)
        .header("Range", &range)
        .header("Accept-Encoding", "identity")
        .call()?;
    ensure!(
        matches!(response.status().as_u16(), 200 | 206),
        "Unexpected speed probe status code: {}",
        response.status()
    );
    let mut reader = response.into_body().into_reader().take(limit);
    let mut buffer = [0u8; 32 * 1024];
    let mut total = 0u64;
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
    }
    ensure!(total > 0, "Speed probe response is empty");
    Ok((total, started.elapsed()))
}

fn open_stream(agent: &ureq::Agent, url: &str, offset: u64) -> Result<HttpResponse> {
    let mut request = agent.get(url).header("Accept-Encoding", "identity");
    if offset > 0 {
        request = request.header("Range", &format!("bytes={offset}-"));
    }
    request.call().context("Failed to connect to download file")
}

fn validate_content_range(header: Option<&str>, expected_offset: u64) -> Result<()> {
    let expected_prefix = format!("bytes {expected_offset}-");
    let valid = header.is_some_and(|value| {
        value
            .get(..expected_prefix.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&expected_prefix))
    });
    ensure!(valid, "Server returned unexpected resume range");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    fn spawn_http_server(
        handler: impl Fn(Vec<String>, &mut std::net::TcpStream) + Send + 'static,
        max_requests: usize,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..max_requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut headers = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    headers.push(line.trim_end().to_owned());
                }
                handler(headers, &mut stream);
            }
        });
        (format!("http://{address}/payload.bin"), handle)
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hash = Sha256::new();
        hash.update(bytes);
        hex_lower(&hash.finalize())
    }

    #[test]
    fn order_by_speed_picks_fastest_candidate_without_waiting_for_slow_mirror() {
        let (slow_url, _slow_handle) = spawn_http_server(
            |_headers, stream| {
                thread::sleep(Duration::from_secs(3));
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nslow");
            },
            1,
        );
        let (fast_url, fast_handle) = spawn_http_server(
            |_headers, stream| {
                let _ = stream.write_all(
                    b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-3/4\r\nContent-Length: 4\r\n\r\nfast",
                );
            },
            1,
        );

        let started = Instant::now();
        let order = order_by_speed(
            &[
                MirrorCandidate {
                    label: "slow",
                    url: &slow_url,
                },
                MirrorCandidate {
                    label: "fast",
                    url: &fast_url,
                },
            ],
            "test",
        );
        assert_eq!(order, vec![1, 0]);
        assert!(started.elapsed() < Duration::from_secs(2));
        fast_handle.join().unwrap();
    }

    #[test]
    fn download_verified_file_resumes_after_mid_stream_disconnect() {
        let payload = b"listenfolio-resumable-payload-0123456789".to_vec();
        let expected_sha = sha256_hex(&payload);
        let split = 16usize;
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_ref = Arc::clone(&attempts);
        let payload_ref = payload.clone();

        let (url, handle) = spawn_http_server(
            move |headers, stream| {
                let attempt = attempts_ref.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload_ref.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&payload_ref[..split]);
                } else {
                    assert!(
                        headers
                            .iter()
                            .any(|line| line.eq_ignore_ascii_case(&format!("Range: bytes={split}-")))
                    );
                    let rest = &payload_ref[split..];
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        split,
                        payload_ref.len() - 1,
                        payload_ref.len(),
                        rest.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(rest);
                }
            },
            2,
        );

        let mut file = tempfile::tempfile().unwrap();
        let mut reported = 0u64;
        let downloaded = download_verified_file(
            VerifiedDownload {
                url: &url,
                expected_len: payload.len() as u64,
                expected_sha256: &expected_sha,
                log_target: "test",
            },
            &mut file,
            &mut |bytes| reported = bytes,
        )
        .unwrap();

        assert_eq!(downloaded, payload.len() as u64);
        assert_eq!(reported, payload.len() as u64);
        file.rewind().unwrap();
        let mut actual = Vec::new();
        file.read_to_end(&mut actual).unwrap();
        assert_eq!(actual, payload);
        handle.join().unwrap();
    }

    #[test]
    fn validates_content_range_prefix_strictly() {
        assert!(validate_content_range(Some("bytes 1024-2047/4096"), 1024).is_ok());
        assert!(validate_content_range(Some("bytes 0-2047/4096"), 1024).is_err());
        assert!(validate_content_range(None, 1024).is_err());
    }

    #[test]
    fn download_verified_bounded_discovers_length_and_resumes() {
        let payload = b"ffmpeg-tool-bounded-resume-stream-9876543210".to_vec();
        let expected_sha = sha256_hex(&payload);
        let split = 12usize;
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_ref = Arc::clone(&attempts);
        let payload_ref = payload.clone();

        let (url, handle) = spawn_http_server(
            move |_headers, stream| {
                let attempt = attempts_ref.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload_ref.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&payload_ref[..split]);
                } else {
                    let rest = &payload_ref[split..];
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        split,
                        payload_ref.len() - 1,
                        payload_ref.len(),
                        rest.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(rest);
                }
            },
            2,
        );

        let mut file = tempfile::tempfile().unwrap();
        let mut updates = Vec::new();
        let downloaded = download_verified_bounded(
            VerifiedBoundedDownload {
                url: &url,
                byte_limit: 1024,
                expected_sha256: &expected_sha,
                log_target: "test",
            },
            &mut file,
            &mut |bytes, total| updates.push((bytes, total)),
        )
        .unwrap();

        assert_eq!(downloaded, payload.len() as u64);
        assert_eq!(updates.first().copied(), Some((0, Some(payload.len() as u64))));
        assert_eq!(
            updates.last().copied(),
            Some((payload.len() as u64, Some(payload.len() as u64)))
        );
        handle.join().unwrap();
    }

    #[test]
    fn does_not_retry_when_stream_exceeds_byte_limit() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_ref = Arc::clone(&attempts);
        let (url, handle) = spawn_http_server(
            move |_headers, stream| {
                attempts_ref.fetch_add(1, Ordering::SeqCst);
                let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&[b'x'; 64]);
            },
            1,
        );

        let mut file = tempfile::tempfile().unwrap();
        let error = download_verified_bounded(
            VerifiedBoundedDownload {
                url: &url,
                byte_limit: 16,
                expected_sha256: &"0".repeat(64),
                log_target: "test",
            },
            &mut file,
            &mut |_, _| {},
        )
        .unwrap_err();

        assert!(error.to_string().contains("exceeds expected limit"));
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        handle.join().unwrap();
    }

    #[test]
    fn validate_content_range_handles_non_ascii_headers_without_panicking() {
        assert!(validate_content_range(Some("bytes 10-99/100"), 10).is_ok());
        assert!(validate_content_range(Some("BYTES 10-99/100"), 10).is_ok());
        assert!(validate_content_range(Some("中文標頭測試文字內容"), 10).is_err());
        assert!(validate_content_range(Some("bytes 10中文"), 10).is_err());
        assert!(validate_content_range(None, 10).is_err());
    }
}
