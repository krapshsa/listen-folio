use crate::app_dirs;
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Mutex, TryLockError},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_SESSION_ENTRIES: usize = 10_000;
const MAX_CHILD_LINE_BYTES: usize = 16 * 1024;

static SESSION: Mutex<Session> = Mutex::new(Session {
    entries: VecDeque::new(),
    revision: 0,
    file: None,
    path: None,
});
static NOTIFIER: Mutex<Option<async_channel::Sender<()>>> = Mutex::new(None);

struct Session {
    entries: VecDeque<Entry>,
    revision: u64,
    file: Option<File>,
    path: Option<PathBuf>,
}

#[derive(Clone)]
pub struct Entry {
    pub level: Level,
    pub prefix: String,
    pub text: String,
}

struct TerminalLogger;
static LOGGER: TerminalLogger = TerminalLogger;

impl Log for TerminalLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Info
            || [app_dirs::SLUG, "whisper_rs", "cpal", "rodio", "symphonia"]
                .iter()
                .any(|target| metadata.target().starts_with(target))
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let target = record.target();
            let source = if target.starts_with("whisper_rs") {
                "Whisper"
            } else {
                target
            };
            write(record.level(), source, &record.args().to_string());
        }
    }

    fn flush(&self) {
        // Each entry is written directly to the file as it arrives.
    }
}

pub fn init() {
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let filename = format!(
        "{}-{}-{}.log",
        app_dirs::SLUG,
        started.as_millis(),
        std::process::id()
    );
    let open_log = |directory: &Path| {
        fs::create_dir_all(directory)?;
        let path = directory.join(&filename);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok::<_, io::Error>((path, file))
    };
    match app_dirs::data_dir().and_then(|data| open_log(&data.join("logs"))) {
        Ok((path, file)) => {
            let mut session = SESSION.lock().unwrap_or_else(|error| error.into_inner());
            session.file = Some(file);
            session.path = Some(path);
        }
        Err(error) => write(
            Level::Error,
            "App",
            &format!("Failed to create diagnostic log file: {error}"),
        ),
    }

    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(LevelFilter::Trace);
        listenfolio_transcription::install_logging_hooks();
    }

    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        try_write(Level::Error, "App", &panic.to_string());
        previous(panic);
    }));

    write(
        Level::Info,
        "App",
        &format!(
            "{} {} · {} {} · PID {} · UTC Unix start {}",
            app_dirs::NAME,
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::process::id(),
            started.as_secs()
        ),
    );
}

pub fn set_notifier(notifier: Option<async_channel::Sender<()>>) {
    *NOTIFIER.lock().unwrap_or_else(|error| error.into_inner()) = notifier;
}

fn notify_listener() {
    let notifier = match NOTIFIER.try_lock() {
        Ok(guard) => guard.clone(),
        Err(TryLockError::Poisoned(error)) => error.into_inner().clone(),
        Err(TryLockError::WouldBlock) => None,
    };
    if let Some(notifier) = notifier {
        let _ = notifier.try_send(());
    }
}

pub fn write(level: Level, source: &str, text: &str) {
    let appended = SESSION
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .record(level, source, text);
    if appended {
        notify_listener();
    }
}

fn try_write(level: Level, source: &str, text: &str) {
    let appended = match SESSION.try_lock() {
        Ok(mut guard) => guard.record(level, source, text),
        Err(TryLockError::Poisoned(error)) => error.into_inner().record(level, source, text),
        Err(TryLockError::WouldBlock) => false,
    };
    if appended {
        notify_listener();
    }
}

impl Session {
    fn record(&mut self, level: Level, source: &str, text: &str) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let seconds = now.as_secs() % 86_400;
        let timestamp = format!(
            "{:02}:{:02}:{:02}.{:03}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60,
            now.subsec_millis()
        );
        let prefix = format!("{timestamp}  [{level}]  {source}");
        let mut appended = false;
        for line in text
            .split(['\n', '\r'])
            .filter(|line| !line.trim().is_empty())
        {
            if let Some(file) = &mut self.file
                && let Err(error) = writeln!(file, "{prefix}  {line}")
            {
                self.file = None;
                self.push_entry(Entry {
                    level: Level::Error,
                    prefix: format!("{timestamp}  [ERROR]  App"),
                    text: format!("Failed to continue writing diagnostic log file: {error}"),
                });
            }
            self.push_entry(Entry {
                level,
                prefix: prefix.clone(),
                text: line.to_owned(),
            });
            appended = true;
        }
        appended
    }

    fn push_entry(&mut self, entry: Entry) {
        if self.entries.len() >= MAX_SESSION_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
        self.revision = self.revision.wrapping_add(1);
    }
}

pub fn snapshot() -> (usize, u64) {
    let session = SESSION
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    (session.entries.len(), session.revision)
}

#[cfg(test)]
pub fn count() -> usize {
    snapshot().0
}

pub fn entry(index: usize) -> Option<Entry> {
    SESSION
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .entries
        .get(index)
        .cloned()
}

pub fn path() -> Option<PathBuf> {
    SESSION
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .path
        .clone()
}

pub struct ChildLog {
    source: &'static str,
    file: tempfile::NamedTempFile,
    reader: BufReader<File>,
    pending: Vec<u8>,
}

impl ChildLog {
    pub fn new(source: &'static str, directory: &Path) -> io::Result<Self> {
        let file = tempfile::NamedTempFile::new_in(directory)?;
        let reader = BufReader::new(file.reopen()?);
        Ok(Self {
            source,
            file,
            reader,
            pending: Vec::new(),
        })
    }

    pub fn writer(&self) -> io::Result<File> {
        self.file.as_file().try_clone()
    }

    pub fn poll(&mut self) {
        self.poll_with(|_| true);
    }

    pub fn poll_with(&mut self, mut on_line: impl FnMut(&str) -> bool) {
        if let Err(error) = self.read_available(&mut on_line) {
            write(
                Level::Warn,
                self.source,
                &format!("Failed to read tool output: {error}"),
            );
        }
    }

    fn read_available(&mut self, on_line: &mut impl FnMut(&str) -> bool) -> io::Result<()> {
        loop {
            let remaining = MAX_CHILD_LINE_BYTES.saturating_sub(self.pending.len());
            if remaining == 0 {
                self.record_pending(on_line);
                continue;
            }
            let read = (&mut self.reader)
                .take(remaining as u64)
                .read_until(b'\n', &mut self.pending)?;
            if read == 0 {
                break;
            }
            if self.pending.ends_with(b"\n") || self.pending.len() >= MAX_CHILD_LINE_BYTES {
                self.record_pending(on_line);
            }
        }
        Ok(())
    }

    fn record_pending(&mut self, on_line: &mut impl FnMut(&str) -> bool) {
        let text = String::from_utf8_lossy(&self.pending);
        let line = text.trim_end_matches(['\r', '\n']);
        if on_line(line) {
            write(Level::Info, self.source, &text);
        }
        self.pending.clear();
    }

    pub fn tail(&self) -> io::Result<String> {
        let mut file = self.file.reopen()?;
        file.seek(SeekFrom::Start(file.metadata()?.len().saturating_sub(4096)))?;
        let mut bytes = Vec::new();
        file.take(4096).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
    }

    pub fn reader(&self) -> io::Result<File> {
        self.file.reopen()
    }
}

impl Drop for ChildLog {
    fn drop(&mut self) {
        self.poll();
        if !self.pending.is_empty() {
            self.record_pending(&mut |_| true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_the_same_ordered_entries_while_the_log_is_open() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut session = Session {
            entries: VecDeque::new(),
            revision: 0,
            file: Some(file.reopen().unwrap()),
            path: Some(file.path().to_owned()),
        };
        session.record(Level::Info, "App", "Application started");
        session.record(Level::Warn, "Vulkan", "first line\r\nsecond line");
        let saved = fs::read_to_string(file.path()).unwrap();
        let expected: Vec<_> = session
            .entries
            .iter()
            .map(|entry| format!("{}  {}", entry.prefix, entry.text))
            .collect();
        assert_eq!(saved.lines().collect::<Vec<_>>(), expected);
        assert_eq!(expected.len(), 3);
    }

    #[test]
    fn reads_new_output_without_losing_partial_lines_or_utf8() {
        let directory = tempfile::tempdir().unwrap();
        let start = count();
        let source = "diagnostics-test";
        let mut output = ChildLog::new(source, directory.path()).unwrap();
        let mut writer = output.writer().unwrap();
        let message = "—first line\nlast line".as_bytes();

        writer.write_all(&message[..2]).unwrap();
        output.poll();
        writer.write_all(&message[2..]).unwrap();
        output.poll();
        drop(writer);
        assert_eq!(output.tail().unwrap(), "—first line\nlast line");
        drop(output);

        let lines: Vec<_> = (start..count())
            .filter_map(entry)
            .filter(|entry| entry.prefix.ends_with(source))
            .map(|entry| entry.text)
            .collect();
        assert_eq!(lines, ["—first line", "last line"]);
    }

    #[test]
    fn record_reports_whether_any_non_empty_entries_were_appended() {
        let mut session = Session {
            entries: VecDeque::new(),
            revision: 0,
            file: None,
            path: None,
        };
        assert!(!session.record(Level::Info, "notifier-test", "   \r\n"));
        assert!(session.record(Level::Info, "notifier-test", "first entry"));
        assert_eq!(session.revision, 1);
    }

    #[test]
    fn notifies_listener_while_registered_and_stops_when_cleared() {
        let (tx, rx) = async_channel::bounded(1);
        set_notifier(Some(tx));
        write(Level::Info, "notifier-test", "first entry");
        assert!(rx.try_recv().is_ok());

        set_notifier(None);
        while rx.try_recv().is_ok() {}
        write(Level::Info, "notifier-test", "no notification after clearing");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn try_write_does_not_deadlock_while_session_locked_and_entries_are_bounded() {
        let _guard = SESSION.lock().unwrap_or_else(|error| error.into_inner());
        try_write(Level::Error, "panic-test", "reentrant panic message");
        drop(_guard);

        let mut session = Session {
            entries: VecDeque::new(),
            revision: 0,
            file: None,
            path: None,
        };
        for i in 0..(MAX_SESSION_ENTRIES + 25) {
            session.record(Level::Info, "cap", &format!("line-{i}"));
        }
        assert_eq!(session.entries.len(), MAX_SESSION_ENTRIES);
        assert_eq!(session.revision, (MAX_SESSION_ENTRIES + 25) as u64);
        assert_eq!(
            session.entries.back().map(|e| e.text.as_str()),
            Some(format!("line-{}", MAX_SESSION_ENTRIES + 24).as_str())
        );
    }

    #[test]
    fn child_log_bounds_pending_buffer_on_newline_free_output() {
        let directory = tempfile::tempdir().unwrap();
        let mut output = ChildLog::new("child-cap-test", directory.path()).unwrap();
        let mut writer = output.writer().unwrap();
        writer
            .write_all(&vec![b'a'; MAX_CHILD_LINE_BYTES + 128])
            .unwrap();
        output.poll();
        assert!(output.pending.len() < MAX_CHILD_LINE_BYTES);
    }
}
