use super::{
    Document, Message, Workspace,
    document::WordSpan,
    vocabulary::{self, Lookup},
};
use crate::i18n::{Locale, Text};
use crate::import::{Audio, Format, Source, SourceLink};
use anyhow::{Context as _, Result, anyhow, ensure};
use gpui::{Context, FocusHandle, Pixels, Point, Window, px};
use listenfolio_transcription::transcript::{Transcript, TranscriptionHints};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod rename;
pub(super) use rename::reserved_device_name;
use rename::Title as RenameTitle;

pub(super) const DOCUMENT_TITLE_LINE_HEIGHT: Pixels = px(38.);

const METADATA: &str = "metadata.json";
const TRANSCRIPT: &str = "transcript.json";
const AUDIO: &str = "audio.mp3";
const VOCABULARY: &str = "vocabulary.json";
const OPEN_STATUS_DELAY: Duration = Duration::from_millis(150);

pub(super) enum RenameState {
    Editing(Option<Text>),
    Saving,
}

pub(super) struct HistoryMenu {
    pub(super) target: HistoryTarget,
    pub(super) position: Point<Pixels>,
}

pub(super) struct HistoryTarget {
    pub(super) entry: Entry,
    pub(super) return_focus: FocusHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RenameLocation {
    Sidebar,
    DocumentTitle,
}

pub(super) struct HistoryRename {
    pub(super) target: HistoryTarget,
    pub(super) location: RenameLocation,
    pub(super) state: RenameState,
}

pub(super) enum HistoryDeletion<T = HistoryTarget> {
    Confirming(Box<T>),
    Deleting(PathBuf),
}

pub(super) struct HistoryDeleteFocus {
    pub(super) cancel: FocusHandle,
    pub(super) confirm: FocusHandle,
}

impl HistoryDeleteFocus {
    pub(super) fn new(cx: &gpui::App) -> Self {
        Self {
            cancel: cx.focus_handle(),
            confirm: cx.focus_handle(),
        }
    }
}

pub(super) struct OpeningHistory {
    pub(super) request_id: u64,
    pub(super) folder: PathBuf,
    pub(super) show_status: bool,
}

struct OpenedHistory {
    entry: Entry,
    document: Document,
    media: Audio,
    vocabulary: Result<Vec<Lookup>>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Metadata {
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_title: Option<String>,
    source_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_url: Option<String>,
    media_type: String,
    duration: Duration,
    created_at: Duration,
    #[serde(default, skip_serializing_if = "TranscriptionHints::is_empty")]
    hints: TranscriptionHints,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_context: Option<String>,
}

#[derive(Clone)]
pub(super) struct Entry {
    pub(super) folder: PathBuf,
    metadata: Metadata,
}

impl Entry {
    pub(super) fn title(&self) -> &str {
        self.metadata.title_in(&self.folder)
    }

    pub(super) fn media_type(&self, locale: Locale) -> &str {
        let label = self.metadata.media_type.as_str();
        if Locale::ALL.iter().any(|item| item.text(Text::Audio) == label) {
            locale.text(Text::Audio)
        } else if Locale::ALL
            .iter()
            .any(|item| item.text(Text::WebMedia) == label)
        {
            locale.text(Text::WebMedia)
        } else {
            label
        }
    }

    pub(super) fn source_name(&self) -> &str {
        &self.metadata.source_name
    }

    pub(super) fn source_link(&self) -> Option<SourceLink> {
        self.metadata
            .source_url
            .as_deref()
            .and_then(SourceLink::from_url)
    }

    pub(super) fn duration(&self) -> Duration {
        self.metadata.duration
    }

    pub(super) fn created_at(&self) -> Duration {
        self.metadata.created_at
    }

    pub(super) fn hints(&self) -> &TranscriptionHints {
        &self.metadata.hints
    }

    pub(super) fn user_context(&self) -> Option<&str> {
        self.metadata.user_context.as_deref()
    }

    fn audio_path(&self) -> PathBuf {
        self.folder.join(AUDIO)
    }

    fn archived_video(&self) -> Option<PathBuf> {
        ["source.mp4", "source.mkv", "source.webm"]
            .into_iter()
            .map(|name| self.folder.join(name))
            .find(|path| path.is_file())
    }

    pub(super) fn has_video(&self) -> bool {
        self.archived_video().is_some()
    }

    pub(super) fn media_with_hints(&self, hints: TranscriptionHints) -> Audio {
        Audio::from_archive(self.audio_path(), self.archived_video(), hints)
    }

    pub(super) fn media(&self) -> Audio {
        self.media_with_hints(self.metadata.hints.clone())
    }

    pub(super) fn overwrite_transcription(
        &self,
        transcript: &Transcript,
        hints: &TranscriptionHints,
        user_context: Option<&str>,
    ) -> Result<Self> {
        let (_lock, mut metadata) = self.lock_history_verified(
            "Transcript changed on disk; reopen ListenFolio and try again.",
        )?;
        let transcript_path = self.folder.join(TRANSCRIPT);
        let vocab_path = self.folder.join(VOCABULARY);
        let previous_transcript = fs::read(&transcript_path).with_context(|| {
            format!(
                "Failed to read original transcript \"{}\"",
                transcript_path.display()
            )
        })?;
        let previous_vocabulary = match fs::read(&vocab_path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("Failed to read original vocabulary \"{}\"", vocab_path.display())
                });
            }
        };

        write_json(&transcript_path, transcript)?;
        if let Err(error) = fs::remove_file(&vocab_path)
            && error.kind() != io::ErrorKind::NotFound
        {
            let _ = crate::app_dirs::write_atomic(&transcript_path, &previous_transcript);
            return Err(error).with_context(|| {
                format!("Failed to clear vocabulary \"{}\"", vocab_path.display())
            });
        }

        metadata.duration = transcript.duration;
        metadata.hints = hints.clone();
        metadata.user_context = normalize_user_context(user_context);
        if let Err(error) = write_json(&self.folder.join(METADATA), &metadata) {
            let _ = crate::app_dirs::write_atomic(&transcript_path, &previous_transcript);
            if let Some(previous_vocab) = previous_vocabulary {
                let _ = crate::app_dirs::write_atomic(&vocab_path, &previous_vocab);
            }
            return Err(error);
        }

        Ok(Self {
            folder: self.folder.clone(),
            metadata,
        })
    }

    #[cfg(test)]
    pub(super) fn load_document(&self) -> Result<Document> {
        read_json(&self.folder.join(TRANSCRIPT)).map(Document::from_paragraphs)
    }

    fn lock_history_verified(&self, stale_message: &'static str) -> Result<(File, Metadata)> {
        let root = self
            .folder
            .parent()
            .context("Missing parent directory for transcript")?;
        let lock = lock_history(root).context("Failed to lock transcript history directory")?;
        let metadata: Metadata = read_json(&self.folder.join(METADATA))?;
        ensure!(metadata.created_at == self.metadata.created_at, "{stale_message}");
        Ok((lock, metadata))
    }

    fn persist_transcript_with_vocabulary(
        &self,
        transcript: &Transcript,
        vocabulary: Option<&[Lookup]>,
    ) -> Result<()> {
        let transcript_path = self.folder.join(TRANSCRIPT);
        let previous_transcript = match vocabulary {
            Some(_) => Some(fs::read(&transcript_path).with_context(|| {
                format!(
                    "Failed to read original transcript \"{}\"",
                    transcript_path.display()
                )
            })?),
            None => None,
        };
        write_json(&transcript_path, transcript)?;
        if let Some(lookups) = vocabulary
            && let Err(error) = write_json(&self.folder.join(VOCABULARY), lookups)
        {
            if let Some(previous) = previous_transcript {
                let _ = crate::app_dirs::write_atomic(&transcript_path, &previous);
            }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn load_document_for_open(&self) -> Result<(Document, Result<Vec<Lookup>>)> {
        let transcript: Transcript = read_json(&self.folder.join(TRANSCRIPT))?;
        let (split_transcript, split_map) = transcript.split_long_paragraphs();
        if !split_map.changed() {
            return Ok((
                Document::from_paragraphs(split_transcript),
                self.load_vocabulary(),
            ));
        }

        let (_lock, _) = self.lock_history_verified(
            "Transcript changed on disk; reopen ListenFolio and try again.",
        )?;
        let locked_transcript: Transcript = read_json(&self.folder.join(TRANSCRIPT))?;
        let vocabulary = self.load_vocabulary();
        let Ok(mut lookups) = vocabulary else {
            return Ok((Document::from_paragraphs(locked_transcript), vocabulary));
        };
        let (split_transcript, split_map) = locked_transcript.split_long_paragraphs();
        if !split_map.changed() {
            return Ok((Document::from_paragraphs(split_transcript), Ok(lookups)));
        }
        let vocab_changed = vocabulary::remap_lookups_after_split(&mut lookups, &split_map);
        if let Err(error) = self.persist_transcript_with_vocabulary(
            &split_transcript,
            vocab_changed.then_some(lookups.as_slice()),
        ) {
            log::warn!(
                target: "History",
                "Failed to persist split paragraphs for \"{}\": {error:#}",
                self.folder.display()
            );
        }
        Ok((Document::from_paragraphs(split_transcript), Ok(lookups)))
    }

    pub(super) fn load_document_and_vocabulary(&self) -> Result<(Vec<Lookup>, Option<Document>)> {
        let (_lock, _) = self.lock_history_verified(
            "Transcript changed on disk; reopen ListenFolio and try again.",
        )?;
        let mut lookups = self.load_vocabulary()?;
        if lookups.is_empty() {
            return Ok((lookups, None));
        }
        let transcript: Transcript = read_json(&self.folder.join(TRANSCRIPT))?;
        let (split_transcript, split_map) = transcript.split_long_paragraphs();
        if split_map.changed() {
            let vocab_changed = vocabulary::remap_lookups_after_split(&mut lookups, &split_map);
            if let Err(error) = self.persist_transcript_with_vocabulary(
                &split_transcript,
                vocab_changed.then_some(lookups.as_slice()),
            ) {
                log::warn!(
                    target: "History",
                    "Failed to persist split paragraphs for \"{}\": {error:#}",
                    self.folder.display()
                );
            }
        }
        Ok((lookups, Some(Document::from_paragraphs(split_transcript))))
    }

    pub(super) fn save_edits(
        &self,
        transcript: &Transcript,
        span: WordSpan,
    ) -> Result<Option<Vec<Lookup>>> {
        let (_lock, _) = self.lock_history_verified(
            "Transcript changed on disk; reopen ListenFolio and try again.",
        )?;
        let merged_vocabulary = if span.is_multi_word() {
            let mut saved = self.load_vocabulary()?;
            let changed = vocabulary::adjust_lookups_after_merge(&mut saved, span);
            Some((saved, changed))
        } else {
            None
        };
        let vocab_to_write = merged_vocabulary
            .as_ref()
            .and_then(|(saved, changed)| changed.then_some(saved.as_slice()));
        self.persist_transcript_with_vocabulary(transcript, vocab_to_write)?;
        Ok(merged_vocabulary.map(|(saved, _)| saved))
    }

    pub(super) fn load_vocabulary(&self) -> Result<Vec<Lookup>> {
        match read_json(&self.folder.join(VOCABULARY)) {
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|error| error.kind() == io::ErrorKind::NotFound) =>
            {
                Ok(Vec::new())
            }
            stored => stored,
        }
    }

    pub(super) fn update_vocabulary<'a>(
        &self,
        pending: impl Iterator<Item = &'a Lookup>,
        removed: Option<WordSpan>,
    ) -> Result<Vec<Lookup>> {
        let (_lock, _) = self.lock_history_verified(
            "Transcript changed on disk; reopen ListenFolio and try again.",
        )?;
        let mut saved = self.load_vocabulary()?;
        let previous_len = saved.len();
        saved.retain(|lookup| !removed.is_some_and(|rem| lookup.span().overlaps(rem)));
        let removed_from_disk = saved.len() != previous_len;
        let mut changed = false;
        for incoming in pending {
            let incoming_span = incoming.span();
            if removed.is_some_and(|rem| incoming_span.overlaps(rem)) {
                continue;
            }
            if saved.iter().any(|existing| existing == incoming) {
                continue;
            }
            let mut replaced = false;
            let mut index = 0;
            while index < saved.len() {
                if saved[index].span().overlaps(incoming_span) {
                    if !replaced {
                        saved[index] = incoming.clone();
                        replaced = true;
                        index += 1;
                    } else {
                        saved.remove(index);
                    }
                    changed = true;
                } else {
                    index += 1;
                }
            }
            if !replaced {
                saved.push(incoming.clone());
                changed = true;
            }
        }
        if removed_from_disk || changed {
            write_json(&self.folder.join(VOCABULARY), &saved)?;
        }
        Ok(saved)
    }

    fn rename(&self, RenameTitle(title): RenameTitle) -> Result<Self> {
        let root = self
            .folder
            .parent()
            .context("Missing parent directory for transcript")?;
        let (_lock, mut metadata) = self.lock_history_verified(
            "Transcript moved on disk; reopen ListenFolio and try again.",
        )?;
        let folder = root.join(&title);
        if folder != self.folder {
            let parent = root
                .canonicalize()
                .context("Missing transcript history directory")?;
            let source = self
                .folder
                .file_name()
                .context("Missing transcript folder name")?;
            metadata.title = metadata.title_in(&self.folder).to_owned();
            // Until the move finishes, readers still see the title of the original folder.
            metadata.pending_title = Some(title.clone());
            write_json(&self.folder.join(METADATA), &metadata)
                .context("Failed to save new title; ensure the folder is writable.")?;
            rename::move_folder(&parent.join(source), &parent.join(&title))
                .map_err(rename_folder_error)?;
        }
        metadata.title = title;
        metadata.pending_title = None;
        let result = write_json(&folder.join(METADATA), &metadata);
        if folder == self.folder {
            result.context("Failed to save new title; ensure the folder is writable.")?;
        } else if let Err(error) = result {
            // A matching pending title already records the move if this write fails.
            log::warn!(target: "History", "{error:#}");
        }
        Ok(Self { folder, metadata })
    }

    fn stage_deletion(&self, root: &Path) -> Result<tempfile::TempDir> {
        let _lock = lock_history(root).context("Failed to lock transcript history directory")?;
        let root = root
            .canonicalize()
            .context("Missing transcript history directory")?;
        let name = self
            .folder
            .file_name()
            .context("Missing transcript folder name")?;
        let folder = self
            .folder
            .canonicalize()
            .context("Transcript folder not found")?;
        ensure!(
            folder == root.join(name),
            "Transcript folder is outside the history directory."
        );
        let metadata: Metadata = read_json(&folder.join(METADATA))?;
        ensure!(
            metadata.created_at == self.metadata.created_at,
            "Transcript changed on disk; reopen ListenFolio and try again."
        );
        let staging = tempfile::Builder::new()
            .prefix(".deleted-")
            .tempdir_in(&root)?;
        // Move the archive out of the history list before recursive cleanup can fail.
        rename::move_folder(&folder, &staging.path().join("archive"))
            .context("Failed to remove transcript folder; close programs using it and try again.")?;
        Ok(staging)
    }

    fn delete(&self) -> Result<Option<String>> {
        let staging = self.stage_deletion(&root()?)?;
        let path = staging.path().to_path_buf();
        Ok(staging
            .close()
            .err()
            .map(|error| {
                format!(
                    "Removed transcript, but failed to clean up \"{}\": {error}",
                    path.display()
                )
            }))
    }
}

fn lock_history(root: &Path) -> io::Result<File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".rename.lock"))?;
    lock.lock()?;
    Ok(lock)
}

fn rename_folder_error(error: io::Error) -> anyhow::Error {
    match error.kind() {
        io::ErrorKind::AlreadyExists => anyhow!(Text::DuplicateName),
        io::ErrorKind::PermissionDenied => anyhow!(error)
            .context("Failed to rename folder; close programs using it or check permissions."),
        _ => anyhow!(error).context("Failed to rename transcript folder"),
    }
}

fn root() -> Result<PathBuf> {
    Ok(crate::app_dirs::data_dir()?.join("transcripts"))
}

pub(super) fn load() -> Result<Vec<Entry>> {
    let dir = root()?;
    cleanup_orphaned_deletions(&dir);
    scan(&dir)
}

fn cleanup_orphaned_deletions(root: &Path) {
    let Ok(entries) = root.read_dir() else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".deleted-"))
            && let Err(error) = fs::remove_dir_all(&path)
        {
            log::warn!(
                target: "History",
                "Failed to clean up orphaned deletion staging {}: {error}",
                path.display()
            );
        }
    }
}

fn scan(root: &Path) -> Result<Vec<Entry>> {
    let folders = match root.read_dir() {
        Ok(folders) => folders,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("Failed to read transcript history directory"),
    };
    let mut entries = Vec::new();
    for folder in folders {
        let folder = match folder {
            Ok(folder) => folder,
            Err(error) => {
                log::warn!(target: "History", "Skipping unreadable transcript entry: {error}");
                continue;
            }
        };
        let is_dir = match folder.file_type() {
            Ok(file_type) => file_type.is_dir(),
            Err(error) => {
                log::warn!(
                    target: "History",
                    "Failed to inspect {}: {error}",
                    folder.path().display()
                );
                continue;
            }
        };
        if !is_dir {
            continue;
        }
        let path = folder.path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(".deleted-"))
        {
            continue;
        }
        match read_json(&path.join(METADATA)) {
            Ok(metadata) => entries.push(Entry {
                folder: path,
                metadata,
            }),
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|error| error.kind() == io::ErrorKind::NotFound) => {}
            Err(error) => log::warn!(target: "History", "{error:#}"),
        }
    }
    Ok(entries)
}

pub(in crate::app) fn store(
    root: &Path,
    source: &Source,
    audio: &Audio,
    transcript: &Transcript,
    user_context: Option<&str>,
) -> Result<Entry> {
    fs::create_dir_all(root).context("Failed to create transcript history directory")?;
    let folder = tempfile::Builder::new()
        .prefix("transcript-")
        .tempdir_in(root)
        .context("Failed to create transcript folder")?;
    copy_media(&audio.path, &folder.path().join(AUDIO))?;
    copy_original(source, audio.video.as_deref(), folder.path())?;
    write_json(&folder.path().join(TRANSCRIPT), transcript)?;
    let metadata = Metadata::new(source, transcript.duration, audio.hints.clone(), user_context);
    // A concurrent scan can discover the entry only after all of its files are ready.
    write_json(&folder.path().join(METADATA), &metadata)?;
    Ok(Entry {
        folder: folder.keep(),
        metadata,
    })
}

fn copy_original(source: &Source, video: Option<&Path>, folder: &Path) -> Result<()> {
    if let Source::Local { path, .. } = source {
        let original = match Format::from_path(path) {
            Some(Format::Mp4) => Some("source.mp4"),
            Some(Format::M4a) => Some("source.m4a"),
            _ => None,
        };
        if let Some(original) = original {
            copy_media(path, &folder.join(original))?;
        }
    } else if let Some(path) = video {
        let name = path.file_name().context("Missing video filename")?;
        copy_media(path, &folder.join(name))?;
    }
    Ok(())
}

impl Metadata {
    fn title_in(&self, folder: &Path) -> &str {
        self.pending_title
            .as_deref()
            .filter(|title| rename::folder_has_title(folder, title))
            .unwrap_or(&self.title)
    }

    fn new(
        source: &Source,
        duration: Duration,
        hints: TranscriptionHints,
        user_context: Option<&str>,
    ) -> Self {
        Self {
            title: source.stem(Locale::default()).to_owned(),
            pending_title: None,
            source_name: source.name(Locale::default()),
            source_url: source.source_link().map(|link| link.url),
            media_type: source.label(Locale::English).to_owned(),
            duration,
            created_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default(),
            hints,
            user_context: normalize_user_context(user_context),
        }
    }
}

fn normalize_user_context(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn copy_media(from: &Path, to: &Path) -> Result<()> {
    let copy = || -> io::Result<()> {
        let mut original = File::open(from)?;
        let mut archived = File::create(to)?;
        io::copy(&mut original, &mut archived)?;
        archived.sync_all()
    };
    copy().with_context(|| format!("Failed to archive media \"{}\"", from.display()))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let read = || -> Result<T> { Ok(serde_json::from_reader(BufReader::new(File::open(path)?))?) };
    read().with_context(|| format!("Failed to read \"{}\"", path.display()))
}

fn write_json(path: &Path, record: &(impl Serialize + ?Sized)) -> Result<()> {
    let write = || -> Result<()> {
        let parent = path.parent().context("Missing transcript folder")?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        {
            let mut writer = BufWriter::new(file.as_file_mut());
            serde_json::to_writer(&mut writer, record)?;
            writer.flush()?;
        }
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    };
    write().with_context(|| format!("Failed to save \"{}\"", path.display()))
}

impl Workspace {
    pub(super) fn can_show_history_actions(&self) -> bool {
        self.can_switch_history() && !self.history_loading
    }

    pub(super) fn can_manage_history(&self) -> bool {
        self.can_import() && !self.history_loading && !self.vocabulary_sync.in_flight
    }

    pub(super) fn open_history_menu(
        &mut self,
        entry: Entry,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage_history() {
            return;
        }
        let return_focus = self
            .history_menu
            .as_ref()
            .map(|menu| menu.target.return_focus.clone())
            .or_else(|| window.focused(cx))
            .unwrap_or_else(|| self.focus.clone());
        self.export_menu_open = false;
        self.document_menu_open = false;
        self.word_menu = None;
        self.word_gesture = None;
        self.history_menu = Some(HistoryMenu {
            target: HistoryTarget {
                entry,
                return_focus,
            },
            position,
        });
        window.focus(&self.history_menu_focus, cx);
        cx.notify();
    }

    pub(super) fn close_history_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.history_menu.take() {
            window.focus(&menu.target.return_focus, cx);
            cx.notify();
        }
    }

    pub(super) fn reveal_history_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &self.history_menu {
            cx.open_with_system(&menu.target.entry.folder);
            self.close_history_menu(window, cx);
        }
    }

    pub(super) fn confirm_history_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(HistoryMenu { target, .. }) = self.history_menu.take() else {
            return;
        };
        self.history_deletion = Some(HistoryDeletion::Confirming(Box::new(target)));
        self.history_open_error = None;
        window.focus(&self.history_delete_focus.cancel, cx);
        cx.notify();
    }

    pub(super) fn confirm_active_document_delete(
        &mut self,
        return_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage_history() {
            return;
        }
        let Some(entry) = self.active_entry.clone() else {
            return;
        };
        self.document_menu_open = false;
        self.export_menu_open = false;
        self.history_menu = None;
        self.word_menu = None;
        self.word_gesture = None;
        self.phrase_popover = None;
        self.history_deletion = Some(HistoryDeletion::Confirming(Box::new(HistoryTarget {
            entry,
            return_focus,
        })));
        self.history_open_error = None;
        window.focus(&self.history_delete_focus.cancel, cx);
        cx.notify();
    }

    pub(super) fn cancel_history_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = take_confirming_delete(&mut self.history_deletion, false) {
            window.focus(&target.return_focus, cx);
            self.save_vocabulary(cx);
            cx.notify();
        }
    }

    pub(super) fn accept_history_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) =
            take_confirming_delete(&mut self.history_deletion, self.vocabulary_sync.in_flight)
        {
            self.delete_history(target, window, cx);
        }
    }

    pub(super) fn is_confirming_history_delete(&self) -> bool {
        matches!(self.history_deletion, Some(HistoryDeletion::Confirming(_)))
    }

    pub(super) fn focus_next_history_delete_action(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_history_delete_action(window, &self.history_delete_focus.cancel, cx);
    }

    pub(super) fn focus_previous_history_delete_action(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_history_delete_action(window, &self.history_delete_focus.confirm, cx);
    }

    fn focus_history_delete_action(
        &self,
        window: &mut Window,
        fallback: &FocusHandle,
        cx: &mut Context<Self>,
    ) {
        let next = if self.history_delete_focus.cancel.is_focused(window) {
            &self.history_delete_focus.confirm
        } else if self.history_delete_focus.confirm.is_focused(window) {
            &self.history_delete_focus.cancel
        } else {
            fallback
        };
        window.focus(next, cx);
    }

    fn delete_history(
        &mut self,
        target: HistoryTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vocabulary_sync.in_flight {
            return;
        }
        let HistoryTarget {
            entry,
            return_focus,
        } = target;
        let folder = entry.folder.clone();
        let resume_at = self.suspend_history_media(&folder, cx);
        self.history_deletion = Some(HistoryDeletion::Deleting(folder.clone()));
        let task = cx
            .background_executor()
            .spawn(async move { entry.delete() });
        cx.spawn_in(window, async move |view, cx| {
            let deletion = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                let removed = deletion.is_ok();
                view.finish_history_delete(&folder, deletion, resume_at, cx);
                window.focus(
                    if removed {
                        &view.history_navigation_focus
                    } else {
                        &return_focus
                    },
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_history_delete(
        &mut self,
        folder: &Path,
        deletion: Result<Option<String>>,
        resume_at: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        self.history_deletion = None;
        match deletion {
            Ok(cleanup_warning) => {
                self.history.retain(|entry| entry.folder != folder);
                if self.is_active_history(folder) {
                    self.reset_document(cx);
                }
                if let Some(warning) = &cleanup_warning {
                    log::warn!(target: "History", "{warning}");
                }
                self.history_open_error = cleanup_warning.map(|_| Text::HistoryCleanupFailed);
            }
            Err(error) => {
                log::error!(target: "History", "Failed to delete transcript: {error:#}");
                self.history_open_error = Some(Text::HistoryDeleteFailed);
                if self.is_active_history(folder) {
                    self.restore_history_media(resume_at, cx);
                }
            }
        }
        self.save_vocabulary(cx);
        cx.notify();
    }

    pub(super) fn start_history_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(HistoryMenu { target, .. }) = self.history_menu.take() else {
            return;
        };
        self.begin_history_rename(target, RenameLocation::Sidebar, window, cx);
    }

    pub(super) fn start_active_document_rename(
        &mut self,
        return_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage_history() {
            return;
        }
        let Some(entry) = self.active_entry.clone() else {
            return;
        };
        self.export_menu_open = false;
        self.document_menu_open = false;
        self.history_menu = None;
        self.word_menu = None;
        self.word_gesture = None;
        self.editing_word = None;
        self.phrase_popover = None;
        self.begin_history_rename(
            HistoryTarget {
                entry,
                return_focus,
            },
            RenameLocation::DocumentTitle,
            window,
            cx,
        );
    }

    fn begin_history_rename(
        &mut self,
        target: HistoryTarget,
        location: RenameLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input_height = match location {
            RenameLocation::Sidebar => px(22.),
            RenameLocation::DocumentTitle => DOCUMENT_TITLE_LINE_HEIGHT,
        };
        self.rename_input.update(cx, |input, cx| {
            input.set_height(input_height);
            input.edit_text(target.entry.title(), cx);
            input.select_all();
            input.focus(window, cx);
        });
        self.history_rename = Some(HistoryRename {
            target,
            location,
            state: RenameState::Editing(None),
        });
        cx.notify();
    }

    pub(super) fn cancel_history_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .history_rename
            .as_ref()
            .is_some_and(|rename| matches!(rename.state, RenameState::Editing(_)))
        {
            self.close_history_rename(window, cx);
        }
    }

    fn close_history_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rename) = self.history_rename.take() {
            window.focus(&rename.target.return_focus, cx);
            self.save_vocabulary(cx);
            cx.notify();
        }
    }

    pub(super) fn commit_history_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vocabulary_sync.in_flight {
            return;
        }
        let Some(rename) = &mut self.history_rename else {
            return;
        };
        if !matches!(rename.state, RenameState::Editing(_)) {
            return;
        }
        let title = match RenameTitle::normalize(self.rename_input.read(cx).text()) {
            Ok(title) => title,
            Err(error) => {
                rename.state = RenameState::Editing(Some(
                    error
                        .downcast_ref::<Text>()
                        .copied()
                        .unwrap_or(Text::HistoryRenameFailed),
                ));
                self.rename_input
                    .update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
                return;
            }
        };
        let entry = rename.target.entry.clone();
        rename.state = RenameState::Saving;
        let resume_at = self.suspend_history_media(&entry.folder, cx);
        self.rename_input
            .update(cx, |input, _| input.set_read_only(true));
        let task = cx
            .background_executor()
            .spawn(async move { entry.rename(title) });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.finish_history_rename(result, resume_at, window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_history_rename(
        &mut self,
        result: Result<Entry>,
        resume_at: Option<Duration>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename_input
            .update(cx, |input, _| input.set_read_only(false));
        let Some(rename) = &self.history_rename else {
            return;
        };
        let folder = rename.target.entry.folder.clone();
        let location = rename.location;
        let return_focus = rename.target.return_focus.clone();
        let active = self.is_active_history(&folder);
        match result {
            Ok(entry) => {
                self.use_renamed_entry(&folder, entry);
                self.history_rename = None;
                let next_focus = match location {
                    RenameLocation::Sidebar => &self.history_navigation_focus,
                    RenameLocation::DocumentTitle => &return_focus,
                };
                window.focus(next_focus, cx);
            }
            Err(error) => {
                log::error!(target: "History", "Failed to rename transcript: {error:#}");
                if let Some(rename) = &mut self.history_rename {
                    rename.state = RenameState::Editing(Some(
                        error
                            .downcast_ref::<Text>()
                            .copied()
                            .unwrap_or(Text::HistoryRenameFailed),
                    ));
                }
                self.rename_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
        }
        if active {
            self.restore_history_media(resume_at, cx);
        }
        if self.history_rename.is_none() {
            self.save_vocabulary(cx);
        }
        cx.notify();
    }

    pub(super) fn is_active_history(&self, folder: &Path) -> bool {
        self.active_entry
            .as_ref()
            .is_some_and(|entry| entry.folder == folder)
    }

    pub(super) fn is_highlighted_history(&self, folder: &Path) -> bool {
        self.opening_history
            .as_ref()
            .map(|opening| opening.folder.as_path())
            .or_else(|| self.retranscribe_entry_folder())
            .or_else(|| self.active_entry.as_ref().map(|entry| entry.folder.as_path()))
            .is_some_and(|current| current == folder)
    }

    pub(super) fn is_showing_opening_status(&self, folder: &Path) -> bool {
        self.opening_history
            .as_ref()
            .is_some_and(|opening| opening.show_status && opening.folder == folder)
    }

    pub(super) fn cancel_opening_history(&mut self) -> bool {
        if self.opening_history.take().is_some() {
            self.history_open_request = self.history_open_request.wrapping_add(1);
            true
        } else {
            false
        }
    }

    pub(super) fn history_media_in_use(&self) -> bool {
        let renaming_active = self.history_rename.as_ref().is_some_and(|rename| {
            matches!(rename.state, RenameState::Saving)
                && self.is_active_history(&rename.target.entry.folder)
        });
        renaming_active
            || matches!(&self.history_deletion, Some(HistoryDeletion::Deleting(folder)) if self.is_active_history(folder))
    }

    fn suspend_history_media(&mut self, folder: &Path, cx: &mut Context<Self>) -> Option<Duration> {
        if !self.is_active_history(folder) {
            return None;
        }
        self.refresh_playhead();
        let resume_at = self.playing.then_some(self.position);
        // Windows can refuse a directory move while a decoder holds media open.
        self.player = None;
        self.video_decoder = None;
        self.playing = false;
        self.sync_activity_timer(cx);
        resume_at
    }

    fn restore_history_media(&mut self, resume_at: Option<Duration>, cx: &mut Context<Self>) {
        if let Some(position) = resume_at {
            self.play(Some(position), cx);
        } else {
            self.start_video(self.position, cx);
        }
    }

    fn use_renamed_entry(&mut self, old_folder: &Path, entry: Entry) {
        self.history.retain(|entry| entry.folder != old_folder);
        if self.is_active_history(old_folder) {
            self.active_entry = Some(entry.clone());
            if let Some(saved) = &mut self.saved_subtitle
                && let Ok(relative) = saved.path.strip_prefix(old_folder)
            {
                saved.path = entry.folder.join(relative);
                self.export_notice = Some(saved.path.clone());
            }
            self.audio = Some(Arc::new(entry.media()));
        }
        self.update_history([entry]);
    }

    pub(super) fn update_history(&mut self, entries: impl IntoIterator<Item = Entry>) {
        merge_history(&mut self.history, entries);
    }

    pub(super) fn open_history(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if !self.can_switch_history() {
            return;
        }
        if self.is_active_history(&entry.folder) {
            let cancelled = self.cancel_opening_history();
            if self.is_retranscribe_preview_open() {
                self.cancel_retranscribe(None, cx);
            } else if cancelled {
                cx.notify();
            }
            return;
        }
        if self
            .opening_history
            .as_ref()
            .is_some_and(|opening| opening.folder == entry.folder)
        {
            return;
        }
        self.history_open_request = self.history_open_request.wrapping_add(1);
        let request_id = self.history_open_request;
        self.phrase_popover = None;
        self.opening_history = Some(OpeningHistory {
            request_id,
            folder: entry.folder.clone(),
            show_status: false,
        });
        self.history_open_error = None;
        self.spawn_history_open(request_id, entry, cx);
        self.schedule_opening_status(request_id, cx);
        cx.notify();
    }

    fn spawn_history_open(&self, request_id: u64, entry: Entry, cx: &Context<Self>) {
        let load = cx.background_executor().spawn(async move {
            let (document, vocabulary) = entry.load_document_for_open()?;
            let media = entry.media();
            Ok(OpenedHistory {
                entry,
                document,
                media,
                vocabulary,
            })
        });
        cx.spawn(async move |view, cx| {
            let opened = load.await;
            let _ = view.update(cx, |view, cx| {
                view.finish_open_history(request_id, opened, cx);
            });
        })
        .detach();
    }

    fn schedule_opening_status(&self, request_id: u64, cx: &Context<Self>) {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            executor.timer(OPEN_STATUS_DELAY).await;
            let _ = view.update(cx, |view, cx| {
                if let Some(opening) = &mut view.opening_history
                    && opening.request_id == request_id
                    && !opening.show_status
                {
                    opening.show_status = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn finish_open_history(
        &mut self,
        request_id: u64,
        result: Result<OpenedHistory>,
        cx: &mut Context<Self>,
    ) {
        if !self
            .opening_history
            .as_ref()
            .is_some_and(|opening| opening.request_id == request_id)
        {
            return;
        }
        self.opening_history = None;
        match result {
            Ok(OpenedHistory {
                entry,
                document,
                media,
                vocabulary,
            }) => {
                self.reset_document(cx);
                self.list.reset(document.paragraphs.len());
                self.audio = Some(Arc::new(media));
                self.transcript = Some(Arc::new(document));
                self.start_video(Duration::ZERO, cx);
                self.active_entry = Some(entry);
                self.apply_loaded_vocabulary(vocabulary);
                self.ensure_dictionaries_loaded(cx);
            }
            Err(error) => {
                log::error!(target: "History", "{error:#}");
                self.history_open_error = Some(Text::HistoryOpenFailed);
                if !self.stopped && self.error.is_none() {
                    self.start_transcription(cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn store_transcription(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some(audio), Some(document)) =
            (&self.source, &self.audio, &self.transcript)
        else {
            return;
        };
        if self.saving_document || self.active_entry.is_some() {
            return;
        }
        self.saving_document = true;
        self.storage_error = None;
        let source = source.clone();
        let audio = Arc::clone(audio);
        let document = Arc::clone(document);
        let user_context = self.pending_user_context.clone();
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let stored = root().and_then(|root| {
                    store(
                        &root,
                        &source,
                        &audio,
                        &document.transcript,
                        user_context.as_deref(),
                    )
                });
                let _ = sender.try_send(Message::HistoryStored(stored));
            })
            .detach();
        cx.notify();
    }
}

fn merge_history(history: &mut Vec<Entry>, entries: impl IntoIterator<Item = Entry>) {
    history.extend(entries);
    history.sort_unstable_by(|left, right| {
        right
            .created_at()
            .cmp(&left.created_at())
            .then_with(|| left.folder.cmp(&right.folder))
    });
    history.dedup_by(|left, right| left.folder == right.folder);
}

pub(super) fn replace_entry_in_history(history: &mut Vec<Entry>, updated: Entry) {
    history.retain(|entry| entry.folder != updated.folder);
    merge_history(history, [updated]);
}

fn take_confirming_delete<T>(
    slot: &mut Option<HistoryDeletion<T>>,
    vocabulary_sync_in_flight: bool,
) -> Option<T> {
    if vocabulary_sync_in_flight {
        return None;
    }
    if matches!(slot, Some(HistoryDeletion::Confirming(_)))
        && let Some(HistoryDeletion::Confirming(target)) = slot.take()
    {
        Some(*target)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use listenfolio_transcription::transcript::{Segment, Word};

    #[test]
    fn repeated_imports_keep_independent_audio_and_edited_transcripts() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path().join("history");
        let original = sandbox.path().join("訪談.mp4");
        let audio = sandbox.path().join("extracted.mp3");
        fs::write(&original, b"original video")?;
        fs::write(&audio, b"playback audio")?;
        let source = Source::Local {
            path: original.clone(),
            title: None,
            hints: None,
        };
        let duration = Duration::from_secs(3);
        let word_start = Duration::from_millis(480);
        let transcript = Transcript {
            duration,
            segments: vec![Segment {
                start: word_start,
                end: duration,
                words: vec![Word {
                    text: "hello".into(),
                    space_before: false,
                    start: word_start,
                    end: duration,
                    confidence: Some(0.9),
                    alternative: None,
                }],
            }],
        };
        let playback = Audio::from_path(audio.clone());
        let first = store(&root, &source, &playback, &transcript, None)?;
        let second = store(&root, &source, &playback, &transcript, None)?;
        fs::remove_file(original)?;
        fs::remove_file(audio)?;
        let mut document = first.load_document()?;
        document.replace_word_range(WordSpan::single(0, 0), "你好".into());
        first.save_edits(&document.transcript, WordSpan::single(0, 0))?;

        let entries = scan(&root)?;
        assert_eq!(entries.len(), 2);
        let reopened = entries
            .iter()
            .find(|entry| entry.folder == first.folder)
            .unwrap();
        let restored = reopened.load_document()?;
        assert_eq!(restored.plain_text(), "你好\n");
        assert_eq!(restored.transcript.active_word(word_start), Some((0, 0)));
        assert_eq!(reopened.title(), "訪談");
        assert_eq!(fs::read(reopened.audio_path())?, b"playback audio");
        assert_eq!(
            fs::read(reopened.media().video.context("missing archived video")?)?,
            b"original video"
        );
        assert_eq!(second.load_document()?.plain_text(), "hello\n");
        Ok(())
    }

    #[test]
    fn reopens_downloaded_video_after_its_temporary_folder_is_removed() -> Result<()> {
        let download = tempfile::tempdir()?;
        let history = tempfile::tempdir()?;
        let video = download.path().join("source.mkv");
        let audio = download.path().join(AUDIO);
        fs::write(&video, b"downloaded video")?;
        fs::write(&audio, b"extracted audio")?;
        store(
            history.path(),
            &Source::YouTube {
                id: "jNQXAC9IVRw".into(),
                options: Default::default(),
            },
            &Audio::from_archive(audio, Some(video), TranscriptionHints::default()),
            &Transcript {
                duration: Duration::ZERO,
                segments: Vec::new(),
            },
            None,
        )?;
        download.close()?;
        let entry = scan(history.path())?
            .pop()
            .context("missing history transcript")?;
        let archived = entry.media().video.context("missing archived video")?;
        assert_eq!(fs::read(archived)?, b"downloaded video");
        Ok(())
    }

    #[test]
    fn missing_original_leaves_no_history_entry_after_copying_playback_audio() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path().join("history");
        let source = Source::Local {
            path: sandbox.path().join("missing.m4a"),
            title: None,
            hints: None,
        };
        let audio = sandbox.path().join("extracted.mp3");
        fs::write(&audio, b"playback audio")?;
        let transcript = Transcript {
            duration: Duration::ZERO,
            segments: Vec::new(),
        };

        assert!(store(&root, &source, &Audio::from_path(audio), &transcript, None).is_err());
        assert!(scan(&root)?.is_empty());
        assert!(root.read_dir()?.next().is_none());
        Ok(())
    }

    #[test]
    fn deleting_a_vocabulary_card_preserves_order_when_another_card_is_saved() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let entry = archived_entry(sandbox.path())?;
        let lookups: [Lookup; 4] = serde_json::from_value(serde_json::json!([
            { "row": 0, "column": 0, "text": "hello" },
            { "row": 0, "column": 1, "text": "world" },
            { "row": 0, "column": 2, "text": "again" },
            { "row": 0, "column": 3, "text": "later" },
        ]))?;
        entry.update_vocabulary(lookups[..3].iter(), None)?;

        entry.update_vocabulary(lookups[3..].iter(), Some(WordSpan::single(0, 1)))?;

        let positions: Vec<_> = entry
            .load_vocabulary()?
            .iter()
            .map(Lookup::position)
            .collect();
        assert_eq!(positions, [(0, 0), (0, 2), (0, 3)]);
        Ok(())
    }

    #[test]
    fn rename_moves_legacy_history_and_preserves_its_contents() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let entry = archived_entry(sandbox.path())?;
        let contents = |folder: &Path| {
            [TRANSCRIPT, AUDIO, "source.mp4", "captions.srt"]
                .map(|name| fs::read(folder.join(name)).unwrap())
        };
        let before = contents(&entry.folder);

        let renamed = entry.rename(RenameTitle::normalize("  訪談／ Cafe\u{301} : 第二集.  ")?)?;

        assert_eq!(renamed.folder, sandbox.path().join("訪談／ Café 第二集"));
        assert!(!entry.folder.exists());
        assert_eq!(contents(&renamed.folder), before);
        let entries = scan(sandbox.path())?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title(), "訪談／ Café 第二集");
        assert_eq!(entries[0].source_name(), "original.mp4");
        let metadata: Metadata = read_json(&renamed.folder.join(METADATA))?;
        assert_eq!(metadata.title, renamed.title());
        assert!(metadata.pending_title.is_none());
        Ok(())
    }

    #[test]
    fn rename_collision_keeps_original_entry_and_existing_destination() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let entry = archived_entry(sandbox.path())?;
        let destination = sandbox.path().join("訪談");
        fs::create_dir(&destination)?;

        assert!(entry.rename(RenameTitle::normalize("訪談")?).is_err());

        assert!(destination.is_dir());
        assert!(destination.read_dir()?.next().is_none());
        let entries = scan(sandbox.path())?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].folder, entry.folder);
        assert_eq!(entries[0].title(), "original");
        Ok(())
    }

    #[test]
    fn interrupted_rename_uses_the_title_matching_the_current_folder() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let entry = archived_entry(sandbox.path())?;
        let mut metadata = entry.metadata.clone();
        metadata.pending_title = Some("新名稱".into());
        write_json(&entry.folder.join(METADATA), &metadata)?;
        assert_eq!(scan(sandbox.path())?[0].title(), "original");

        let moved = sandbox.path().join("新名稱");
        fs::rename(&entry.folder, &moved)?;

        let reloaded = scan(sandbox.path())?;
        assert_eq!(reloaded[0].folder, moved);
        assert_eq!(reloaded[0].title(), "新名稱");
        let renamed = reloaded[0].rename(RenameTitle::normalize("再改名")?)?;
        assert_eq!(renamed.title(), "再改名");
        Ok(())
    }

    #[test]
    fn rename_can_change_only_the_case_on_windows() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let entry = archived_entry(sandbox.path())?;
        let lower = entry.rename(RenameTitle::normalize("case")?)?;
        let upper = lower.rename(RenameTitle::normalize("Case")?)?;

        assert_eq!(upper.title(), "Case");
        let entries = scan(sandbox.path())?;
        assert_eq!(entries[0].title(), "Case");
        assert_eq!(entries[0].folder.file_name().unwrap(), "Case");
        Ok(())
    }

    fn archived_entry(root: &Path) -> Result<Entry> {
        let source = root.join("original.mp4");
        let audio = root.join("playback.mp3");
        fs::write(&source, b"original video")?;
        fs::write(&audio, b"playback audio")?;
        let transcript = Transcript {
            duration: Duration::ZERO,
            segments: Vec::new(),
        };
        let entry = store(
            root,
            &Source::Local {
                path: source,
                title: None,
                hints: None,
            },
            &Audio::from_path(audio),
            &transcript,
            None,
        )?;
        fs::write(entry.folder.join("captions.srt"), b"exported subtitles")?;
        Ok(entry)
    }

    #[test]
    fn deleting_an_archive_leaves_other_entries_and_source_media() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let entry = archived_entry(sandbox.path())?.rename(RenameTitle::normalize("訪談")?)?;
        let other = archived_entry(sandbox.path())?;

        let staging = entry.stage_deletion(sandbox.path())?;
        assert_eq!(scan(sandbox.path())?[0].folder, other.folder);
        staging.close()?;

        assert!(!entry.folder.exists());
        assert!(other.audio_path().is_file());
        assert!(sandbox.path().join("original.mp4").is_file());
        assert_eq!(scan(sandbox.path())?.len(), 1);
        Ok(())
    }

    #[test]
    fn deleting_rejects_an_archive_outside_the_history_root() -> Result<()> {
        let history = tempfile::tempdir()?;
        let external = tempfile::tempdir()?;
        let entry = archived_entry(external.path())?;

        assert!(entry.stage_deletion(history.path()).is_err());
        assert!(entry.audio_path().is_file());
        Ok(())
    }

    #[test]
    fn merge_history_orders_newest_first_and_deduplicates_folders() {
        let entry = |folder: &str, created_secs: u64| Entry {
            folder: PathBuf::from(folder),
            metadata: Metadata {
                title: folder.into(),
                pending_title: None,
                source_name: format!("{folder}.mp3"),
                source_url: None,
                media_type: "Audio".into(),
                duration: Duration::from_secs(10),
                created_at: Duration::from_secs(created_secs),
                hints: TranscriptionHints::default(),
                user_context: None,
            },
        };
        let mut history = vec![entry("oldest", 10), entry("same-b", 20)];

        merge_history(
            &mut history,
            vec![entry("newest", 30), entry("same-a", 20), entry("oldest", 10)],
        );

        let folders: Vec<_> = history
            .iter()
            .map(|entry| entry.folder.to_string_lossy().into_owned())
            .collect();
        assert_eq!(folders, ["newest", "same-a", "same-b", "oldest"]);
    }

    #[test]
    fn stores_and_preserves_youtube_and_x_source_urls_across_reload_and_rename() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let audio = sandbox.path().join("playback.mp3");
        fs::write(&audio, b"playback audio")?;
        let transcript = Transcript {
            duration: Duration::ZERO,
            segments: Vec::new(),
        };

        let youtube = store(
            sandbox.path(),
            &Source::YouTube {
                id: "jNQXAC9IVRw".into(),
                options: Default::default(),
            },
            &Audio::from_path(audio.clone()),
            &transcript,
            None,
        )?;
        let x = store(
            sandbox.path(),
            &Source::X {
                id: "1845123456789012345".into(),
                video_index: Some(2),
                options: Default::default(),
            },
            &Audio::from_path(audio.clone()),
            &transcript,
            None,
        )?;
        let mp3 = store(
            sandbox.path(),
            &Source::from_url("https://example.com/podcast/clip.mp3").unwrap(),
            &Audio::from_path(audio),
            &transcript,
            None,
        )?;

        let renamed_youtube = youtube.rename(RenameTitle::normalize("YouTube 測試")?)?;
        let entries = scan(sandbox.path())?;
        let reloaded_youtube = entries
            .iter()
            .find(|entry| entry.folder == renamed_youtube.folder)
            .context("missing renamed YouTube transcript")?;
        let reloaded_x = entries
            .iter()
            .find(|entry| entry.folder == x.folder)
            .context("missing X transcript")?;
        let reloaded_mp3 = entries
            .iter()
            .find(|entry| entry.folder == mp3.folder)
            .context("missing MP3 URL transcript")?;

        assert_eq!(
            reloaded_youtube.source_link(),
            SourceLink::from_url("https://www.youtube.com/watch?v=jNQXAC9IVRw")
        );
        assert_eq!(
            reloaded_x.source_link(),
            SourceLink::from_url("https://x.com/i/status/1845123456789012345")
        );
        assert_eq!(
            reloaded_mp3.source_link(),
            SourceLink::from_url("https://example.com/podcast/clip.mp3")
        );
        Ok(())
    }

    #[test]
    fn local_and_untrusted_metadata_source_urls_do_not_expose_links() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let entry = archived_entry(sandbox.path())?;
        assert_eq!(entry.source_link(), None);

        let mut metadata = entry.metadata.clone();
        metadata.source_url = Some("javascript:alert(1)".into());
        write_json(&entry.folder.join(METADATA), &metadata)?;

        let reloaded = scan(sandbox.path())?;
        assert_eq!(reloaded[0].source_link(), None);
        Ok(())
    }

    #[test]
    fn save_edits_with_merge_updates_transcript_and_remaps_vocabulary() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path().join("history");
        let original = sandbox.path().join("clip.mp3");
        let audio = sandbox.path().join("extracted.mp3");
        fs::write(&original, b"original")?;
        fs::write(&audio, b"playback")?;
        let word = |text: &str, space_before, start, end| Word {
            text: text.to_owned(),
            space_before,
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            confidence: None,
            alternative: None,
        };
        let transcript = Transcript {
            duration: Duration::from_secs(3),
            segments: vec![Segment {
                start: Duration::from_millis(100),
                end: Duration::from_millis(2400),
                words: vec![
                    word("We", false, 100, 300),
                    word("ed", true, 400, 700),
                    word("vidia", true, 700, 1200),
                    word("chips.", true, 1300, 2400),
                ],
            }],
        };
        let entry = store(
            &root,
            &Source::Local {
                path: original,
                title: None,
                hints: None,
            },
            &Audio::from_path(audio),
            &transcript,
            None,
        )?;
        let initial_vocab = [
            serde_json::from_value::<Lookup>(serde_json::json!({
                "row": 0,
                "column": 2,
                "text": "vidia"
            }))?,
            serde_json::from_value::<Lookup>(serde_json::json!({
                "row": 0,
                "column": 3,
                "text": "chips."
            }))?,
        ];
        entry.update_vocabulary(initial_vocab.iter(), None)?;

        let span = WordSpan {
            row: 0,
            start_column: 1,
            end_column: 2,
        };
        let mut document = entry.load_document()?;
        assert!(document.replace_word_range(span, "Nvidia".into()));
        let saved_vocab = entry.save_edits(&document.transcript, span)?;

        let reloaded_doc = entry.load_document()?;
        assert_eq!(reloaded_doc.plain_text(), "We Nvidia chips.\n");
        let reloaded_vocab = entry.load_vocabulary()?;
        assert_eq!(saved_vocab.as_ref(), Some(&reloaded_vocab));
        assert_eq!(reloaded_vocab.len(), 1);
        assert_eq!(reloaded_vocab[0].position(), (0, 2));
        assert_eq!(reloaded_vocab[0].text(), "chips.");
        Ok(())
    }

    #[test]
    fn save_edits_with_merge_preserves_transcript_when_vocabulary_is_corrupt() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path().join("history");
        let original = sandbox.path().join("clip.mp3");
        let audio = sandbox.path().join("extracted.mp3");
        fs::write(&original, b"original")?;
        fs::write(&audio, b"playback")?;
        let word = |text: &str, space_before, start, end| Word {
            text: text.to_owned(),
            space_before,
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            confidence: None,
            alternative: None,
        };
        let transcript = Transcript {
            duration: Duration::from_secs(3),
            segments: vec![Segment {
                start: Duration::from_millis(100),
                end: Duration::from_millis(2400),
                words: vec![
                    word("We", false, 100, 300),
                    word("ed", true, 400, 700),
                    word("vidia", true, 700, 1200),
                    word("chips.", true, 1300, 2400),
                ],
            }],
        };
        let entry = store(
            &root,
            &Source::Local {
                path: original,
                title: None,
                hints: None,
            },
            &Audio::from_path(audio),
            &transcript,
            None,
        )?;
        fs::write(entry.folder.join(VOCABULARY), "{not valid json")?;

        let span = WordSpan {
            row: 0,
            start_column: 1,
            end_column: 2,
        };
        let mut document = entry.load_document()?;
        assert!(document.replace_word_range(span, "Nvidia".into()));
        assert!(entry.save_edits(&document.transcript, span).is_err());

        let reloaded_doc = entry.load_document()?;
        assert_eq!(reloaded_doc.plain_text(), "We ed vidia chips.\n");
        Ok(())
    }

    #[test]
    fn stores_and_reloads_transcription_hints_and_reads_legacy_metadata() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let audio_file = sandbox.path().join("clip.mp3");
        fs::write(&audio_file, b"mp3")?;
        let hints = TranscriptionHints {
            terms: vec!["Nvidia".into(), "Jensen Huang".into()],
            phrases: vec!["Live from New York it's Saturday Night".into()],
        };
        let audio = Audio::from_archive(audio_file, None, hints.clone());
        let transcript = Transcript {
            duration: Duration::from_secs(5),
            segments: Vec::new(),
        };

        let entry = store(
            sandbox.path(),
            &Source::Local {
                path: PathBuf::from("clip.mp3"),
                title: None,
                hints: None,
            },
            &audio,
            &transcript,
            Some("  Speaker: Jensen Huang\nTopic: Blackwell GPU  "),
        )?;
        let reloaded = scan(sandbox.path())?;
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].folder, entry.folder);
        assert_eq!(reloaded[0].media().hints, hints);
        assert_eq!(reloaded[0].hints(), &hints);
        assert_eq!(
            reloaded[0].user_context(),
            Some("Speaker: Jensen Huang\nTopic: Blackwell GPU")
        );

        let legacy: Metadata = serde_json::from_value(serde_json::json!({
            "title": "Legacy",
            "source_name": "legacy.mp3",
            "media_type": "MP3",
            "duration": {"secs": 10, "nanos": 0},
            "created_at": {"secs": 1, "nanos": 0}
        }))?;
        assert!(legacy.hints.is_empty());
        assert!(legacy.user_context.is_none());
        Ok(())
    }

    #[test]
    fn accept_history_delete_preserves_confirming_state_while_vocabulary_sync_in_flight() {
        let mut slot = Some(HistoryDeletion::Confirming(Box::new("target-a")));

        assert_eq!(take_confirming_delete(&mut slot, true), None);
        assert!(matches!(slot, Some(HistoryDeletion::Confirming(_))));

        assert_eq!(take_confirming_delete(&mut slot, false), Some("target-a"));
        assert!(slot.is_none());
    }

    #[test]
    fn preserves_archived_source_webm_video_in_entry_media() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let audio_file = sandbox.path().join("audio.mp3");
        let webm_file = sandbox.path().join("source.webm");
        fs::write(&audio_file, b"mp3")?;
        fs::write(&webm_file, b"webm")?;
        let audio = Audio::from_archive(audio_file, Some(webm_file), TranscriptionHints::default());
        let transcript = Transcript {
            duration: Duration::from_secs(3),
            segments: Vec::new(),
        };

        let source = Source::from_url("https://x.com/user/status/1234567890")
            .map_err(|_| anyhow!("invalid X url"))?;
        let entry = store(sandbox.path(), &source, &audio, &transcript, None)?;
        assert_eq!(entry.media().video, Some(entry.folder.join("source.webm")));
        assert!(entry.has_video());
        Ok(())
    }

    #[test]
    fn load_document_for_open_splits_overlong_segment_and_remaps_vocabulary() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path().join("transcripts");
        let audio = sandbox.path().join("audio.mp3");
        fs::write(&audio, b"mp3")?;

        let words: Vec<Word> = (0..140)
            .map(|i| Word {
                text: if i == 110 {
                    "targetword".into()
                } else {
                    "example".into()
                },
                space_before: i != 0,
                start: Duration::from_millis(i as u64 * 250),
                end: Duration::from_millis(i as u64 * 250 + 230),
                confidence: Some(0.95),
                alternative: None,
            })
            .collect();
        let transcript = Transcript {
            duration: Duration::from_secs(40),
            segments: vec![Segment {
                start: words[0].start,
                end: words.last().unwrap().end,
                words,
            }],
        };
        let entry = store(
            &root,
            &Source::Local {
                path: audio.clone(),
                title: None,
                hints: None,
            },
            &Audio::from_path(audio),
            &transcript,
            None,
        )?;
        let saved_vocab: Vec<Lookup> = serde_json::from_value(serde_json::json!([
            { "row": 0, "column": 110, "text": "targetword" }
        ]))?;
        entry.update_vocabulary(saved_vocab.iter(), None)?;

        let (doc, vocab) = entry.load_document_for_open()?;
        let vocab = vocab?;
        assert!(doc.paragraphs.len() >= 3);
        assert_eq!(vocab.len(), 1);
        let (new_row, new_col) = vocab[0].position();
        assert!(new_row > 0);
        assert_eq!(
            doc.word_at(new_row, new_col).map(|w| w.text.as_str()),
            Some("targetword")
        );

        // Reloading from disk reflects the persisted split and remapped vocabulary.
        let reloaded_doc = entry.load_document()?;
        let reloaded_vocab = entry.load_vocabulary()?;
        assert_eq!(reloaded_doc.paragraphs.len(), doc.paragraphs.len());
        assert_eq!(reloaded_vocab, vocab);
        Ok(())
    }

    #[test]
    fn update_vocabulary_replaces_overlapping_cards_in_place() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let entry = archived_entry(sandbox.path())?;

        let word_zero = Lookup::single(0, 0, "She".into());
        let word_one = Lookup::single(0, 1, "picked".into());
        let word_five = Lookup::single(0, 5, "quickly".into());
        entry.update_vocabulary([word_zero.clone(), word_one, word_five.clone()].iter(), None)?;

        let phrase = Lookup::from_span(
            WordSpan {
                row: 0,
                start_column: 1,
                end_column: 3,
            },
            "picked it up".into(),
        );
        let after_same_start = entry.update_vocabulary(std::iter::once(&phrase), None)?;
        assert_eq!(
            after_same_start,
            vec![word_zero.clone(), phrase.clone(), word_five.clone()]
        );

        let entry2 = archived_entry(sandbox.path())?;
        let word_three = Lookup::single(0, 3, "up".into());
        entry2.update_vocabulary([word_zero.clone(), word_three.clone()].iter(), None)?;
        let after_earlier_start = entry2.update_vocabulary(std::iter::once(&phrase), None)?;
        assert_eq!(after_earlier_start, vec![word_zero.clone(), phrase.clone()]);

        let entry3 = archived_entry(sandbox.path())?;
        let picked = Lookup::single(0, 1, "picked".into());
        entry3.update_vocabulary(
            [word_zero.clone(), picked, word_five.clone(), word_three].iter(),
            None,
        )?;
        let collapsed = entry3.update_vocabulary(std::iter::once(&phrase), None)?;
        assert_eq!(collapsed, vec![word_zero, phrase, word_five]);
        assert_eq!(entry3.load_vocabulary()?, collapsed);

        let entry4 = archived_entry(sandbox.path())?;
        let stale_tail = Lookup::single(0, 3, "up".into());
        entry4.update_vocabulary(std::iter::once(&stale_tail), None)?;
        let leftward_phrase = Lookup::from_span(
            WordSpan {
                row: 0,
                start_column: 1,
                end_column: 3,
            },
            "picked it up".into(),
        );
        let after_delete = entry4.update_vocabulary(
            std::iter::once(&leftward_phrase),
            Some(leftward_phrase.span()),
        )?;
        assert!(after_delete.is_empty());
        assert!(entry4.load_vocabulary()?.is_empty());
        Ok(())
    }

    #[test]
    fn overwrite_transcription_replaces_transcript_clears_vocabulary_and_preserves_media()
    -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path().join("history");
        let audio = sandbox.path().join("audio.mp3");
        let video = sandbox.path().join("source.mkv");
        fs::write(&audio, b"archived-audio")?;
        fs::write(&video, b"archived-video")?;

        let initial_hints = TranscriptionHints {
            terms: vec!["OldTerm".into(), "Noise".into()],
            phrases: vec!["Old phrase".into()],
        };
        let initial_transcript = Transcript {
            duration: Duration::from_secs(4),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(4),
                words: vec![Word {
                    text: "old".into(),
                    space_before: false,
                    start: Duration::ZERO,
                    end: Duration::from_secs(1),
                    confidence: Some(0.8),
                    alternative: None,
                }],
            }],
        };
        let entry = store(
            &root,
            &Source::YouTube {
                id: "jNQXAC9IVRw".into(),
                options: crate::import::RemoteOptions {
                    title: Some("Original Title".into()),
                    subtitle_lang: None,
                    hints: Some(Box::new(initial_hints)),
                },
            },
            &Audio::from_archive(audio, Some(video), TranscriptionHints::default()),
            &initial_transcript,
            Some("initial notes"),
        )?;
        let saved_vocab = Lookup::single(0, 0, "old".into());
        entry.update_vocabulary(std::iter::once(&saved_vocab), None)?;
        assert_eq!(entry.load_vocabulary()?.len(), 1);

        let updated_hints = TranscriptionHints {
            terms: vec!["OldTerm".into()],
            phrases: Vec::new(),
        };
        let updated_transcript = Transcript {
            duration: Duration::from_secs(6),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(6),
                words: vec![Word {
                    text: "updated".into(),
                    space_before: false,
                    start: Duration::ZERO,
                    end: Duration::from_secs(2),
                    confidence: Some(0.95),
                    alternative: None,
                }],
            }],
        };

        let updated = entry.overwrite_transcription(
            &updated_transcript,
            &updated_hints,
            Some("  refined context  "),
        )?;

        assert_eq!(updated.folder, entry.folder);
        assert_eq!(updated.title(), "Original Title");
        assert_eq!(updated.created_at(), entry.created_at());
        assert_eq!(updated.source_link(), entry.source_link());
        assert_eq!(updated.duration(), Duration::from_secs(6));
        assert_eq!(updated.hints(), &updated_hints);
        assert_eq!(updated.user_context(), Some("refined context"));
        assert!(updated.has_video());
        assert_eq!(fs::read(updated.audio_path())?, b"archived-audio");
        assert_eq!(
            fs::read(updated.media().video.context("missing archived video")?)?,
            b"archived-video"
        );
        assert_eq!(updated.load_document()?.plain_text(), "updated\n");
        assert!(updated.load_vocabulary()?.is_empty());
        assert!(!updated.folder.join(VOCABULARY).exists());

        let reloaded = scan(&root)?;
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].duration(), Duration::from_secs(6));
        assert_eq!(reloaded[0].hints(), &updated_hints);
        assert_eq!(reloaded[0].user_context(), Some("refined context"));
        Ok(())
    }

    #[test]
    fn replace_entry_in_history_replaces_stale_metadata_for_same_folder_and_timestamp() {
        let folder = PathBuf::from("same-folder");
        let created_at = Duration::from_secs(42);
        let original = Entry {
            folder: folder.clone(),
            metadata: Metadata {
                title: "Clip".into(),
                pending_title: None,
                source_name: "clip.mp3".into(),
                source_url: None,
                media_type: "MP3".into(),
                duration: Duration::from_secs(10),
                created_at,
                hints: TranscriptionHints {
                    terms: vec!["Alpha".into()],
                    phrases: Vec::new(),
                },
                user_context: Some("old".into()),
            },
        };
        let mut updated = original.clone();
        updated.metadata.duration = Duration::from_secs(15);
        updated.metadata.hints.terms = vec!["Beta".into()];
        updated.metadata.user_context = Some("new".into());

        let mut history = vec![original];
        replace_entry_in_history(&mut history, updated);

        assert_eq!(history.len(), 1);
        assert_eq!(history[0].duration(), Duration::from_secs(15));
        assert_eq!(history[0].hints().terms, ["Beta"]);
        assert_eq!(history[0].user_context(), Some("new"));
    }
}
