use crate::{
    crispasr::EngineFlavor,
    diagnostics,
    hardware::Hardware,
    i18n::{Locale, Text},
    import::{self, Tool, ToolProgress, ToolStatus},
    model::{self, ModelKind},
    ocr, update,
};
use async_channel::Sender;
use document::Document;
use gpui::{
    AppContext, Context, Entity, FocusHandle, Image, ImageFormat, ListAlignment, ListState, Pixels,
    Point, RenderImage, ScrollHandle, Size, Task, Window, px, size,
};
use history::Entry;
use listenfolio_transcription::{
    audio::{MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED, PLAYBACK_SPEED_STEP, Player},
    transcript::{Transcript, TranscriptionControl},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use subtitles::{ExportFormat, SavedExport};
use transcription::{EtaEstimator, FuzzyEta, TranscriptionRequest};

mod anki;
mod dictionary;
mod document;
mod history;
mod motion;
mod subtitles;
mod text_area;
mod text_input;
mod theme;
mod transcription;
mod ui;
mod video;
mod vocabulary;

pub(crate) use ui::bind_keys;

const DOCUMENT_CHROME_HEIGHT: f32 = 232.;
const TERMINAL_PANEL_HEIGHT: f32 = 194.;
const MIN_TRANSCRIPT_HEIGHT: f32 = 170.;
const MIN_VIDEO_HEIGHT: f32 = 120.;
const SMALL_VIDEO_RATIO: f32 = 0.40;
const VIDEO_ASPECT_RATIO: f32 = 16. / 9.;
const MEDIA_TICK_INTERVAL: Duration = Duration::from_millis(25);
const VIDEO_FEEDBACK_DURATION: Duration = Duration::from_millis(420);
const TRANSCRIPTION_TICK_INTERVAL: Duration = Duration::from_millis(120);
const TERMINAL_COALESCE_INTERVAL: Duration = Duration::from_millis(80);
const VOCABULARY_TRANSITION_DURATION: Duration = Duration::from_millis(220);

#[derive(Clone, Copy)]
struct VideoPlaybackFeedback {
    id: u64,
    playing: bool,
    animated: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum VideoSize {
    #[default]
    Small,
    Medium,
    Large,
}

impl VideoSize {
    pub(super) const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    const fn as_config(self) -> Option<&'static str> {
        match self {
            Self::Small => Some("small"),
            Self::Medium => Some("medium"),
            Self::Large => None,
        }
    }

    fn from_config(raw: &str) -> Option<Self> {
        match raw.trim() {
            "small" => Some(Self::Small),
            // Legacy "large" meant full-pane video with subtitle overlay, now Medium.
            "medium" | "large" => Some(Self::Medium),
            _ => None,
        }
    }

    pub(super) const fn is_overlay(self) -> bool {
        matches!(self, Self::Medium | Self::Large)
    }

    const fn quality(self) -> video::Quality {
        match self {
            Self::Small => video::Quality::Compact,
            Self::Medium => video::Quality::Large,
            Self::Large => video::Quality::Fullscreen,
        }
    }

    pub(super) const fn label(self) -> Text {
        match self {
            Self::Small => Text::VideoSizeSmall,
            Self::Medium => Text::VideoSizeMedium,
            Self::Large => Text::VideoSizeLarge,
        }
    }

    pub(super) const fn tooltip(self) -> Text {
        match self {
            Self::Small => Text::VideoSizeSmallTip,
            Self::Medium => Text::VideoSizeMediumTip,
            Self::Large => Text::VideoSizeLargeTip,
        }
    }
}

#[derive(Clone)]
enum Model {
    Checking,
    Missing,
    Invalid,
    Downloading(u64),
    Ready(PathBuf),
    Error,
}

pub(super) enum AppUpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(Box<update::ReleaseInfo>),
    Downloading {
        release: Box<update::ReleaseInfo>,
        downloaded: u64,
        total: Option<u64>,
    },
    Extracting(Box<update::ReleaseInfo>),
    ReadyToRestart {
        staged: update::StagedUpdate,
        apply_failed: bool,
    },
    Failed {
        failure: update::UpdateFailure,
        release: Option<Box<update::ReleaseInfo>>,
    },
}

impl AppUpdateState {
    pub(super) fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading { .. } | Self::Extracting(_)
        )
    }

    pub(super) fn needs_attention(&self) -> bool {
        matches!(
            self,
            Self::Available(_) | Self::ReadyToRestart { .. } | Self::Failed { .. }
        )
    }

    fn take_release(&mut self) -> Option<Box<update::ReleaseInfo>> {
        match std::mem::replace(self, Self::Idle) {
            Self::Available(release)
            | Self::Downloading { release, .. }
            | Self::Extracting(release) => Some(release),
            Self::Failed { release, .. } => release,
            other => {
                *self = other;
                None
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UpdateCheckTrigger {
    Automatic,
    Manual,
}

enum Message {
    Checked(ModelKind, u64, anyhow::Result<model::Check>),
    ImportToolChecked(Tool, u64, ToolStatus),
    ImportToolUpdateAvailable(Tool, u64),
    ImportToolProgress(Tool, ToolProgress),
    ImportToolDownloaded(Tool, anyhow::Result<()>),
    DictionaryPackChecked(dictionary::DictionaryPack, bool),
    DictionaryPackProgress(dictionary::DictionaryPack, dictionary::PackProgress),
    DictionaryPackDownloaded(dictionary::DictionaryPack, anyhow::Result<()>),
    DictionaryPackLoaded(
        dictionary::DictionaryPack,
        u64,
        anyhow::Result<Arc<dictionary::PackIndex>>,
    ),
    DownloadedBytes(ModelKind, u64, u64),
    Downloaded(ModelKind, u64, anyhow::Result<PathBuf>),
    Picked(anyhow::Result<Option<PathBuf>>),
    PickedContext(anyhow::Result<Option<PathBuf>>),
    PreviewLoaded(u64, anyhow::Result<import::RemotePreview>),
    Preparing(import::Preparation),
    MediaPrepared(anyhow::Result<(import::Audio, Option<Duration>)>),
    TranscriptionStarted,
    GpuFallback(String),
    Transcribed(anyhow::Result<CompletedTranscription>),
    HistoryLoaded(anyhow::Result<Vec<Entry>>),
    HistoryStored(anyhow::Result<Entry>),
    EditStored(anyhow::Result<StoredEdit>),
    Exported(anyhow::Result<Option<SavedExport>>),
    AnkiBatchScanned(u64, Vec<anki::BatchTranscriptSummary>),
    AnkiExported(u64, anyhow::Result<Option<anki::ExportSummary>>),
    AppUpdateChecked(
        u64,
        UpdateCheckTrigger,
        std::result::Result<update::CheckOutcome, update::UpdateError>,
    ),
    AppUpdateProgress(u64, update::UpdateProgress),
    AppUpdateStaged(
        u64,
        std::result::Result<update::StagedUpdate, update::UpdateError>,
    ),
}

struct Transcription {
    control: Arc<TranscriptionControl>,
    phase: TranscriptionPhase,
    progress: u8,
    using_gpu: bool,
    eta: Option<EtaEstimator>,
}

impl Transcription {
    fn begin_recognizing(&mut self, now: Instant) {
        self.phase = TranscriptionPhase::Recognizing;
        self.eta = Some(EtaEstimator::new(now));
    }

    fn fallback_to_cpu(&mut self) {
        self.using_gpu = false;
        if matches!(self.phase, TranscriptionPhase::Recognizing) {
            self.phase = TranscriptionPhase::LoadingModel;
            self.progress = 0;
            self.eta = None;
        }
    }

    fn update_progress(&mut self, progress: u8, now: Instant) -> bool {
        let progress_changed = progress != self.progress;
        self.progress = progress;
        let eta_changed = if matches!(self.phase, TranscriptionPhase::Recognizing)
            && let Some(estimator) = &mut self.eta
        {
            let before = estimator.current();
            let after = estimator.update(progress, now);
            before != after
        } else {
            false
        };
        progress_changed || eta_changed
    }

    fn recognizing_eta(&self) -> Option<FuzzyEta> {
        matches!(self.phase, TranscriptionPhase::Recognizing)
            .then(|| self.eta.as_ref().and_then(EtaEstimator::current))
            .flatten()
    }
}

enum TranscriptionPhase {
    LoadingModel,
    PreparingAudio(import::Preparation),
    Recognizing,
}

struct CompletedTranscription {
    transcript: Transcript,
    gpu: bool,
}

enum GpuState {
    Unavailable,
    Ready,
    Failed,
}

struct StoredEdit {
    document: Document,
    span: document::WordSpan,
    saved_vocabulary: Option<Vec<vocabulary::Lookup>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum WordEditExpand {
    Previous,
    Next,
}

#[derive(Clone, Copy)]
struct WordEdit {
    span: document::WordSpan,
    min_column: usize,
    max_column: usize,
    anchor: Point<Pixels>,
    line_height: Pixels,
}

impl WordEdit {
    const fn can_expand_left(self) -> bool {
        self.span.start_column > self.min_column
    }

    const fn can_expand_right(self) -> bool {
        self.span.end_column < self.max_column
    }

    const fn is_adjacent_left(self, row: usize, column: usize) -> bool {
        self.span.row == row
            && self.can_expand_left()
            && matches!(self.span.start_column.checked_sub(1), Some(left) if left == column)
    }

    const fn is_adjacent_right(self, row: usize, column: usize) -> bool {
        self.span.row == row
            && self.can_expand_right()
            && matches!(self.span.end_column.checked_add(1), Some(right) if right == column)
    }
}

#[derive(Clone, Copy)]
struct WordMenu {
    word: WordEdit,
    position: Point<Pixels>,
    anchor: Point<Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PhrasePopover {
    card_position: (usize, usize),
    anchor: Point<Pixels>,
    line_height: Pixels,
    hovered_span: Option<document::WordSpan>,
}

impl PhrasePopover {
    fn set_hover(&mut self, span: Option<document::WordSpan>) -> bool {
        if self.hovered_span == span {
            return false;
        }
        self.hovered_span = span;
        true
    }

    fn needs_anchor_sync(
        self,
        card_position: (usize, usize),
        anchor: Point<Pixels>,
        line_height: Pixels,
    ) -> bool {
        self.card_position == card_position
            && ((self.anchor.x - anchor.x).abs() > px(1.)
                || (self.anchor.y - anchor.y).abs() > px(1.)
                || (self.line_height - line_height).abs() > px(1.))
    }

    fn sync_anchor(
        &mut self,
        card_position: (usize, usize),
        anchor: Point<Pixels>,
        line_height: Pixels,
    ) -> bool {
        if !self.needs_anchor_sync(card_position, anchor, line_height) {
            return false;
        }
        self.anchor = anchor;
        self.line_height = line_height;
        true
    }
}

enum RenameState {
    Editing(Option<Text>),
    Saving,
}

struct HistoryMenu {
    target: HistoryTarget,
    position: Point<Pixels>,
}

struct HistoryTarget {
    entry: Entry,
    return_focus: FocusHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RenameLocation {
    Sidebar,
    DocumentTitle,
}

struct HistoryRename {
    target: HistoryTarget,
    location: RenameLocation,
    state: RenameState,
}

enum HistoryDeletion<T = HistoryTarget> {
    Confirming(Box<T>),
    Deleting(PathBuf),
}

struct HistoryDeleteFocus {
    cancel: FocusHandle,
    confirm: FocusHandle,
}

impl HistoryDeleteFocus {
    fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            cancel: cx.focus_handle(),
            confirm: cx.focus_handle(),
        }
    }
}

struct OpeningHistory {
    request_id: u64,
    folder: PathBuf,
    show_status: bool,
}

enum UrlPreview {
    Loading {
        source: import::Source,
        control: Arc<TranscriptionControl>,
    },
    Ready(Box<LoadedPreview>),
    LocalReady(LocalPreview),
    Mp3Ready(Mp3Preview),
}

struct LocalPreview {
    path: PathBuf,
    format: import::Format,
    duration: Option<Duration>,
    default_title: String,
}

struct Mp3Preview {
    url: url::Url,
    name: String,
}

struct LoadedPreview {
    preview: import::RemotePreview,
    thumbnails: Vec<Option<Arc<Image>>>,
    selected_item: usize,
    use_source_subtitles: bool,
    selected_subtitle: Option<usize>,
    last_applied_title: String,
}

impl LoadedPreview {
    fn from_remote(mut preview: import::RemotePreview) -> Self {
        let thumbnails = preview
            .items
            .iter_mut()
            .map(|item| item.thumbnail.take().map(thumbnail_to_gpui_image))
            .collect();
        let selected_item = preview.selected_index;
        let has_subtitles = preview
            .items
            .get(selected_item)
            .is_some_and(|item| !item.subtitles.is_empty());
        let last_applied_title = preview
            .items
            .get(selected_item)
            .map(|item| item.title.clone())
            .unwrap_or_default();
        Self {
            preview,
            thumbnails,
            selected_item,
            use_source_subtitles: has_subtitles,
            selected_subtitle: has_subtitles.then_some(0),
            last_applied_title,
        }
    }

    fn current_item(&self) -> Option<&import::PreviewItem> {
        self.preview.items.get(self.selected_item)
    }
}

fn thumbnail_to_gpui_image(thumbnail: import::PreviewThumbnail) -> Arc<Image> {
    let format = match thumbnail.format {
        import::ThumbnailFormat::Jpeg => ImageFormat::Jpeg,
        import::ThumbnailFormat::Png => ImageFormat::Png,
        import::ThumbnailFormat::Webp => ImageFormat::Webp,
    };
    Arc::new(Image::from_bytes(format, thumbnail.bytes))
}

pub struct Workspace {
    focus: FocusHandle,
    hardware: Hardware,
    selected_model: ModelKind,
    models: [Model; ModelKind::ALL.len()],
    model_check_generation: [u64; ModelKind::ALL.len()],
    import_tools: [ToolStatus; Tool::ALL.len()],
    tool_check_generation: [u64; Tool::ALL.len()],
    sidebar_status: ui::SidebarStatus,
    source: Option<import::Source>,
    theme: theme::Theme,
    theme_motion: motion::ScalarAnimator,
    locale: Locale,
    language_save_failed: bool,
    radial_style: ui::RadialStyle,
    radial_style_save_failed: bool,
    video_ocr_enabled: bool,
    video_ocr_save_failed: bool,
    app_update: AppUpdateState,
    app_update_generation: u64,
    auto_check_updates: bool,
    auto_check_updates_save_failed: bool,
    settings_button_focus: FocusHandle,
    url_input: Entity<text_input::TextInput>,
    preview_title_input: Entity<text_input::TextInput>,
    preview_context_input: Entity<text_area::TextArea>,
    preview_context_open: bool,
    preview_context_error: Option<Text>,
    pending_user_context: Option<String>,
    preview_request: u64,
    url_preview: Option<UrlPreview>,
    word_input: Entity<text_input::TextInput>,
    editing_word: Option<WordEdit>,
    word_edit_focus: FocusHandle,
    word_menu: Option<WordMenu>,
    word_menu_focus: FocusHandle,
    word_gesture: Option<ui::WordGesture>,
    word_copy_bubble: Option<ui::WordCopyBubble>,
    word_copy_bubble_id: u64,
    phrase_popover: Option<PhrasePopover>,
    vocabulary: Vec<vocabulary::Card>,
    vocabulary_open: bool,
    vocabulary_motion: motion::ScalarAnimator,
    vocabulary_scroll: ScrollHandle,
    vocabulary_error: Option<vocabulary::StorageError>,
    vocabulary_sync: vocabulary::SyncState,
    vocabulary_selection: Option<(usize, usize)>,
    vocabulary_toggle_focus: FocusHandle,
    anki_settings: anki::AnkiSettings,
    anki_settings_save_failed: bool,
    anki_deck_input: Entity<text_input::TextInput>,
    anki_preview_back: bool,
    anki_preview_dark: Option<bool>,
    anki_export_modal: Option<ui::AnkiExportModal>,
    anki_scan_request: u64,
    anki_export_request: u64,
    dictionary_language: dictionary::DictionaryLanguage,
    dictionary_language_save_failed: bool,
    dictionary_packs: [dictionary::PackStatus; dictionary::DictionaryPack::ALL.len()],
    dictionary_pack_remove_error: Option<dictionary::DictionaryPack>,
    dictionary_indices: [Option<Arc<dictionary::PackIndex>>; dictionary::DictionaryPack::ALL.len()],
    dictionary_loading: [bool; dictionary::DictionaryPack::ALL.len()],
    dictionary_load_generation: [u64; dictionary::DictionaryPack::ALL.len()],
    saved_subtitle: Option<SavedExport>,
    history: Vec<Entry>,
    history_loading: bool,
    history_load_error: Option<Text>,
    history_open_error: Option<Text>,
    history_open_request: u64,
    opening_history: Option<OpeningHistory>,
    active_entry: Option<Entry>,
    history_menu: Option<HistoryMenu>,
    history_menu_focus: FocusHandle,
    history_navigation_focus: FocusHandle,
    document_title_focus: FocusHandle,
    history_rename: Option<HistoryRename>,
    rename_input: Entity<text_input::TextInput>,
    history_deletion: Option<HistoryDeletion>,
    history_delete_focus: HistoryDeleteFocus,
    saving_document: bool,
    storage_error: Option<Text>,
    url_error: Option<Text>,
    export_menu_open: bool,
    export_button_focus: FocusHandle,
    export_menu_focus: FocusHandle,
    exporting: bool,
    export_notice: Option<PathBuf>,
    audio: Option<Arc<import::Audio>>,
    transcript: Option<Arc<Document>>,
    transcribing: Option<Transcription>,
    stopped: bool,
    gpu: GpuState,
    terminal: bool,
    terminal_list: ListState,
    terminal_revision: u64,
    error: Option<Text>,
    model_errors: [Option<Text>; ModelKind::ALL.len()],
    player: Option<Player>,
    playback_speed: f32,
    speed_menu_open: bool,
    speed_slider_dragging: bool,
    speed_button_focus: FocusHandle,
    speed_menu_focus: FocusHandle,
    playback_error: Option<Text>,
    media_duration: Option<Duration>,
    video_decoder: Option<video::Decoder>,
    video_frame: Option<Arc<RenderImage>>,
    video_error: Option<Text>,
    video_feedback: Option<VideoPlaybackFeedback>,
    video_feedback_id: u64,
    video_size: VideoSize,
    video_size_before_fullscreen: VideoSize,
    video_fullscreen_window: bool,
    position: Duration,
    playing: bool,
    active_word: Option<(usize, usize)>,
    follow: bool,
    picker_open: bool,
    list: ListState,
    transcript_scrollbar: ui::TranscriptScrollbarState,
    transcript_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<Pixels>>>,
    sender: Sender<Message>,
    _message_task: Task<()>,
    activity_interval: Option<Duration>,
    activity_task: Option<Task<()>>,
    terminal_task: Option<Task<()>>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hardware = Hardware::detect();
        let vulkan_supported = hardware.vulkan_supported();
        let selected_model = model::load_preferred(hardware.recommended_model(vulkan_supported));
        let video_ocr_enabled = ocr::load_enabled();
        log::info!(
            target: "App",
            "ListenFolio started; checking speech recognition models (default: {}).",
            selected_model.label()
        );
        let (sender, receiver) = async_channel::unbounded();
        let check_sender = sender.clone();
        let executor = cx.background_executor().clone();
        let dict_sender = sender.clone();
        executor
            .spawn(async move {
                for pack in dictionary::DictionaryPack::ALL {
                    let installed = pack.is_installed();
                    let _ = dict_sender.try_send(Message::DictionaryPackChecked(pack, installed));
                }
            })
            .detach();
        executor
            .spawn(async move {
                let mut order = Vec::with_capacity(ModelKind::ALL.len());
                order.push(selected_model);
                for kind in ModelKind::ALL {
                    if kind != selected_model {
                        order.push(kind);
                    }
                }
                for kind in order {
                    let _ = check_sender.try_send(Message::Checked(
                        kind,
                        0,
                        model::check(kind, vulkan_supported),
                    ));
                }
            })
            .detach();
        let history_sender = sender.clone();
        executor
            .spawn(async move {
                let _ = history_sender.try_send(Message::HistoryLoaded(history::load()));
            })
            .detach();
        let tool_check_generation = [0; Tool::ALL.len()];
        Self::spawn_tool_checks(&sender, tool_check_generation, cx);
        executor
            .spawn(async move {
                update::cleanup_stale_updates();
            })
            .detach();
        let (auto_check_updates, app_update) = if update::supports_updates() {
            let auto_check = update::load_auto_check();
            let state = if auto_check {
                let update_sender = sender.clone();
                executor
                    .spawn(async move {
                        let result = update::check_for_updates();
                        let _ = update_sender.try_send(Message::AppUpdateChecked(
                            0,
                            UpdateCheckTrigger::Automatic,
                            result,
                        ));
                    })
                    .detach();
                AppUpdateState::Checking
            } else {
                AppUpdateState::Idle
            };
            (auto_check, state)
        } else {
            (false, AppUpdateState::Idle)
        };
        let gpu = if vulkan_supported {
            log::info!(target: "Vulkan", "Vulkan GPU acceleration is ready.");
            GpuState::Ready
        } else {
            GpuState::Unavailable
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        let message_task = cx.spawn(async move |this, cx| {
            while let Ok(first) = receiver.recv().await {
                let updated = this.update(cx, |view, cx| {
                    view.receive(first, cx);
                    while let Ok(message) = receiver.try_recv() {
                        view.receive(message, cx);
                    }
                    view.sync_activity_timer(cx);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        let theme = theme::Theme::preferred(window.appearance());
        let locale = Locale::preferred();
        let dictionary_language = dictionary::DictionaryLanguage::preferred(locale);
        let radial_style = ui::RadialStyle::preferred();
        let anki_settings = anki::AnkiSettings::preferred();
        let anki_deck_input = cx.new(|cx| {
            let mut input = text_input::TextInput::with_placeholder(
                locale.text(Text::AnkiDeckPlaceholder),
                theme.palette(),
                cx,
            )
            .with_tab_stop();
            input.edit_text(&anki_settings.deck_name, cx);
            input
        });
        let url_input = cx.new(|cx| {
            text_input::TextInput::with_placeholder(
                locale.text(Text::UrlPlaceholder),
                theme.palette(),
                cx,
            )
        });
        let preview_title_input = cx.new(|cx| {
            text_input::TextInput::with_placeholder(
                locale.text(Text::PreviewTitlePlaceholder),
                theme.palette(),
                cx,
            )
            .with_tab_stop()
        });
        let preview_context_input = cx.new(|cx| {
            text_area::TextArea::with_placeholder(
                locale.text(Text::PreviewContextPlaceholder),
                theme.palette(),
                cx,
            )
        });
        let word_input = cx.new(|cx| {
            text_input::TextInput::with_placeholder(
                locale.text(Text::CorrectionPlaceholder),
                theme.palette(),
                cx,
            )
            .with_tab_stop()
        });
        let word_edit_focus = cx.focus_handle();
        let rename_input = cx.new(|cx| {
            text_input::TextInput::with_placeholder(
                locale.text(Text::RenamePlaceholder),
                theme.palette(),
                cx,
            )
            .with_tab_stop()
        });
        cx.subscribe(&url_input, |view, _, _: &text_input::Submitted, cx| {
            view.accept_url(cx)
        })
        .detach();
        cx.subscribe(
            &preview_title_input,
            |view, _, _: &text_input::Submitted, cx| view.confirm_url_preview(cx),
        )
        .detach();
        cx.subscribe(
            &preview_title_input,
            |view, _, _: &text_input::Cancelled, cx| view.cancel_url_preview(cx),
        )
        .detach();
        cx.subscribe_in(
            &preview_context_input,
            window,
            |view, _, _: &text_area::Cancelled, window, cx| {
                window.focus(&view.focus, cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe(&word_input, |view, _, _: &text_input::Submitted, cx| {
            view.commit_word_edit(cx)
        })
        .detach();
        cx.subscribe_in(
            &word_input,
            window,
            |view, _, _: &text_input::Cancelled, window, cx| {
                view.cancel_word_edit(window, cx);
            },
        )
        .detach();
        cx.on_focus_out(&word_edit_focus, window, |view, _, window, cx| {
            view.cancel_word_edit(window, cx);
        })
        .detach();
        cx.subscribe_in(
            &rename_input,
            window,
            |view, _, _: &text_input::Submitted, window, cx| {
                view.commit_history_rename(window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &rename_input,
            window,
            |view, _, _: &text_input::Cancelled, window, cx| {
                view.cancel_history_rename(window, cx);
            },
        )
        .detach();
        cx.subscribe(&anki_deck_input, |view, _, _: &text_input::Submitted, cx| {
            view.commit_anki_deck_name(cx);
        })
        .detach();
        cx.subscribe_in(
            &anki_deck_input,
            window,
            |view, _, _: &text_input::Cancelled, window, cx| {
                view.close_settings(window, cx);
            },
        )
        .detach();
        let video_size = load_video_size();
        Self {
            focus,
            hardware,
            selected_model,
            models: std::array::from_fn(|_| Model::Checking),
            model_check_generation: [0; ModelKind::ALL.len()],
            import_tools: [ToolStatus::Checking; Tool::ALL.len()],
            tool_check_generation,
            sidebar_status: ui::SidebarStatus::new(cx),
            source: None,
            theme,
            theme_motion: motion::ScalarAnimator::new(theme.darkness(), theme::TRANSITION_DURATION),
            locale,
            language_save_failed: false,
            radial_style,
            radial_style_save_failed: false,
            video_ocr_enabled,
            video_ocr_save_failed: false,
            app_update,
            app_update_generation: 0,
            auto_check_updates,
            auto_check_updates_save_failed: false,
            settings_button_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            url_input,
            preview_title_input,
            preview_context_input,
            preview_context_open: false,
            preview_context_error: None,
            pending_user_context: None,
            preview_request: 0,
            url_preview: None,
            word_input,
            editing_word: None,
            word_edit_focus,
            word_menu: None,
            word_menu_focus: cx.focus_handle(),
            word_gesture: None,
            word_copy_bubble: None,
            word_copy_bubble_id: 0,
            phrase_popover: None,
            vocabulary: Vec::new(),
            vocabulary_open: true,
            vocabulary_motion: motion::ScalarAnimator::new(1., VOCABULARY_TRANSITION_DURATION),
            vocabulary_scroll: ScrollHandle::new(),
            vocabulary_error: None,
            vocabulary_sync: vocabulary::SyncState::default(),
            vocabulary_selection: None,
            vocabulary_toggle_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            anki_settings,
            anki_settings_save_failed: false,
            anki_deck_input,
            anki_preview_back: false,
            anki_preview_dark: None,
            anki_export_modal: None,
            anki_scan_request: 0,
            anki_export_request: 0,
            dictionary_language,
            dictionary_language_save_failed: false,
            dictionary_packs: [dictionary::PackStatus::Checking;
                dictionary::DictionaryPack::ALL.len()],
            dictionary_pack_remove_error: None,
            dictionary_indices: [None, None, None],
            dictionary_loading: [false; dictionary::DictionaryPack::ALL.len()],
            dictionary_load_generation: [0; dictionary::DictionaryPack::ALL.len()],
            saved_subtitle: None,
            history: Vec::new(),
            history_loading: true,
            history_load_error: None,
            history_open_error: None,
            history_open_request: 0,
            opening_history: None,
            active_entry: None,
            history_menu: None,
            history_menu_focus: cx.focus_handle(),
            history_navigation_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            document_title_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            history_rename: None,
            rename_input,
            history_deletion: None,
            history_delete_focus: HistoryDeleteFocus::new(cx),
            saving_document: false,
            storage_error: None,
            url_error: None,
            export_menu_open: false,
            export_button_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            export_menu_focus: cx.focus_handle(),
            exporting: false,
            export_notice: None,
            audio: None,
            transcript: None,
            transcribing: None,
            stopped: false,
            gpu,
            terminal: false,
            terminal_list: ListState::new(0, ListAlignment::Bottom, px(160.)),
            terminal_revision: 0,
            error: None,
            model_errors: [None; ModelKind::ALL.len()],
            player: None,
            playback_speed: 1.0,
            speed_menu_open: false,
            speed_slider_dragging: false,
            speed_button_focus: cx.focus_handle(),
            speed_menu_focus: cx.focus_handle(),
            playback_error: None,
            media_duration: None,
            video_decoder: None,
            video_frame: None,
            video_error: None,
            video_feedback: None,
            video_feedback_id: 0,
            video_size,
            video_size_before_fullscreen: video_size,
            video_fullscreen_window: false,
            position: Duration::ZERO,
            playing: false,
            active_word: None,
            follow: true,
            picker_open: false,
            list: ListState::new(0, ListAlignment::Top, px(320.)).measure_all(),
            transcript_scrollbar: ui::TranscriptScrollbarState::default(),
            transcript_bounds: std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default())),
            sender,
            _message_task: message_task,
            activity_interval: None,
            activity_task: None,
            terminal_task: None,
        }
    }

    fn palette(&self) -> theme::Palette {
        theme::Theme::palette_for_darkness(self.theme_motion.value())
    }

    fn theme_darkness(&self) -> f32 {
        self.theme_motion.value()
    }

    fn theme_icon_angle(&self) -> f32 {
        theme::icon_angle(self.theme_motion.value())
    }

    fn vocabulary_progress(&self) -> f32 {
        self.vocabulary_motion.value()
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = self.theme.toggle();
        if let Err(error) = self.theme.save() {
            self.log(format!("Failed to save theme preference: {error}"));
        }
        self.theme_motion
            .animate_to(self.theme.darkness(), Instant::now());
        self.sync_input_palettes(self.palette(), cx);
        cx.notify();
        if self.theme_motion.is_animating() {
            self.schedule_theme_frame(window, cx);
        }
    }

    fn advance_theme_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_motion.clear_frame_scheduled();
        self.theme_motion.advance(Instant::now());
        self.sync_input_palettes(self.palette(), cx);
        cx.notify();
        if self.theme_motion.is_animating() {
            self.schedule_theme_frame(window, cx);
        }
    }

    fn schedule_theme_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_motion.is_frame_scheduled() {
            return;
        }
        self.theme_motion.mark_frame_scheduled();
        let entity = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = entity.update(cx, |view, cx| view.advance_theme_transition(window, cx));
        });
    }

    fn toggle_vocabulary_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vocabulary_open = !self.vocabulary_open;
        if self.vocabulary_open {
            self.ensure_dictionaries_loaded(cx);
        }
        self.animate_vocabulary_panel(window, cx);
    }

    fn open_vocabulary_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vocabulary_open = true;
        self.animate_vocabulary_panel(window, cx);
    }

    fn animate_vocabulary_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = if self.vocabulary_open { 1. } else { 0. };
        self.vocabulary_motion.animate_to(target, Instant::now());
        cx.notify();
        if self.vocabulary_motion.is_animating() {
            self.schedule_vocabulary_frame(window, cx);
        }
    }

    fn advance_vocabulary_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vocabulary_motion.clear_frame_scheduled();
        self.vocabulary_motion.advance(Instant::now());
        cx.notify();
        if self.vocabulary_motion.is_animating() {
            self.schedule_vocabulary_frame(window, cx);
        }
    }

    fn schedule_vocabulary_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vocabulary_motion.is_frame_scheduled() {
            return;
        }
        self.vocabulary_motion.mark_frame_scheduled();
        let entity = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = entity.update(cx, |view, cx| {
                view.advance_vocabulary_transition(window, cx)
            });
        });
    }

    fn sync_input_palettes(&self, palette: theme::Palette, cx: &mut Context<Self>) {
        for input in [
            &self.url_input,
            &self.preview_title_input,
            &self.word_input,
            &self.rename_input,
            &self.anki_deck_input,
        ] {
            input.update(cx, |input, cx| input.set_palette(palette, cx));
        }
        self.preview_context_input
            .update(cx, |area, cx| area.set_palette(palette, cx));
    }

    fn can_switch_history(&self) -> bool {
        self.transcribing.is_none()
            && self.history_rename.is_none()
            && self.history_deletion.is_none()
            && !self.picker_open
            && !self.exporting
            && !self.saving_document
            && !self
                .anki_export_modal
                .as_ref()
                .is_some_and(|modal| modal.exporting)
    }

    fn can_import(&self) -> bool {
        self.can_switch_history() && self.opening_history.is_none()
    }

    fn can_apply_app_update(&self) -> bool {
        self.can_switch_history()
            && self.opening_history.is_none()
            && !self.vocabulary_sync.in_flight
            && !self
                .models
                .iter()
                .any(|state| matches!(state, Model::Downloading(_)))
            && !self.import_tools.iter().any(|status| status.is_downloading())
            && !self
                .dictionary_packs
                .iter()
                .any(|status| matches!(status, dictionary::PackStatus::Downloading(..) | dictionary::PackStatus::Indexing))
    }

    fn check_app_updates(&mut self, cx: &mut Context<Self>) {
        if !update::supports_updates() || self.app_update.is_busy() {
            return;
        }
        self.app_update_generation = self.app_update_generation.wrapping_add(1);
        let generation = self.app_update_generation;
        self.app_update = AppUpdateState::Checking;
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = update::check_for_updates();
                let _ = sender.try_send(Message::AppUpdateChecked(
                    generation,
                    UpdateCheckTrigger::Manual,
                    result,
                ));
            })
            .detach();
        cx.notify();
    }

    fn download_app_update(&mut self, cx: &mut Context<Self>) {
        if !update::supports_updates() || self.app_update.is_busy() {
            return;
        }
        let Some(release) = self.app_update.take_release() else {
            return;
        };
        self.app_update_generation = self.app_update_generation.wrapping_add(1);
        let generation = self.app_update_generation;
        let total = release.asset_size;
        let release_for_task = release.clone();
        self.app_update = AppUpdateState::Downloading {
            release,
            downloaded: 0,
            total,
        };
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = update::download_and_stage(&release_for_task, |progress| {
                    let _ = sender.try_send(Message::AppUpdateProgress(generation, progress));
                });
                let _ = sender.try_send(Message::AppUpdateStaged(generation, result));
            })
            .detach();
        cx.notify();
    }

    fn restart_and_apply_update(&mut self, cx: &mut Context<Self>) {
        if !update::supports_updates() || !self.can_apply_app_update() {
            return;
        }
        let AppUpdateState::ReadyToRestart {
            staged,
            apply_failed,
        } = &mut self.app_update
        else {
            return;
        };
        match update::launch_updater(staged) {
            Ok(()) => cx.quit(),
            Err(error) => {
                log::error!(target: "Update", "Failed to launch updater: {:#}", error.detail);
                *apply_failed = true;
                cx.notify();
            }
        }
    }

    fn toggle_auto_check_updates(&mut self, cx: &mut Context<Self>) {
        if !update::supports_updates() {
            return;
        }
        let next = !self.auto_check_updates;
        if let Err(error) = update::save_auto_check(next) {
            log::warn!(target: "Update", "Failed to save auto-update preference: {error}");
            self.auto_check_updates_save_failed = true;
            cx.notify();
            return;
        }
        self.auto_check_updates = next;
        self.auto_check_updates_save_failed = false;
        cx.notify();
    }

    fn spawn_tool_check(
        tool: Tool,
        generation: u64,
        sender: &Sender<Message>,
        cx: &Context<Self>,
    ) {
        let sender = sender.clone();
        cx.background_executor()
            .spawn(async move {
                let status = tool.check();
                let _ = sender.try_send(Message::ImportToolChecked(tool, generation, status));
                if status == ToolStatus::Ready && tool.check_update() {
                    let _ = sender.try_send(Message::ImportToolUpdateAvailable(tool, generation));
                }
            })
            .detach();
    }

    fn spawn_tool_checks(
        sender: &Sender<Message>,
        generations: [u64; Tool::ALL.len()],
        cx: &Context<Self>,
    ) {
        for tool in Tool::ALL {
            Self::spawn_tool_check(tool, generations[tool as usize], sender, cx);
        }
    }

    fn recheck_import_tools(&mut self, cx: &mut Context<Self>) {
        let mut started = false;
        for tool in Tool::ALL {
            let slot = &mut self.import_tools[tool as usize];
            if !slot.is_busy() {
                let generation = &mut self.tool_check_generation[tool as usize];
                *generation = generation.wrapping_add(1);
                let current_generation = *generation;
                *slot = ToolStatus::Checking;
                Self::spawn_tool_check(tool, current_generation, &self.sender, cx);
                started = true;
            }
        }
        if started {
            cx.notify();
        }
    }

    fn download_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let status = self.import_tools[tool as usize];
        let can_update = status.is_ready() && self.transcribing.is_none();
        let can_install = matches!(
            status,
            ToolStatus::Missing | ToolStatus::Unusable | ToolStatus::Failed
        );
        if !can_install && !can_update {
            return;
        }
        let generation = &mut self.tool_check_generation[tool as usize];
        *generation = generation.wrapping_add(1);
        self.log(format!("Downloading {}.", tool.label()));
        self.import_tools[tool as usize] = ToolStatus::Downloading(0, None);
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = tool.download(|progress| {
                    let _ = sender.try_send(Message::ImportToolProgress(tool, progress));
                });
                let _ = sender.try_send(Message::ImportToolDownloaded(tool, result));
            })
            .detach();
        cx.notify();
    }

    fn shows_import_page(&self) -> bool {
        self.transcript.is_none()
    }

    fn can_edit_document(&self) -> bool {
        self.active_entry.is_some() && self.can_import() && !self.vocabulary_sync.in_flight
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        self.picker_open = true;
        let sender = self.sender.clone();
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let owner = match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get() as usize,
            _ => 0,
        };
        let locale = self.locale;
        cx.background_executor()
            .spawn(async move {
                let _ = sender.try_send(Message::Picked(import::pick_media(owner, locale)));
            })
            .detach();
        cx.notify();
    }

    fn accept_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if !self.shows_import_page() || !self.can_import() {
            return;
        }
        let [path] = paths else {
            self.import_error(Text::OneMediaFile, cx);
            return;
        };
        let Some(format) = import::Format::from_path(path) else {
            self.import_error(Text::UnsupportedFile, cx);
            return;
        };
        self.clear_for_preview(cx);
        let duration = matches!(format, import::Format::Mp3)
            .then(|| listenfolio_transcription::audio::duration(path).ok().flatten())
            .flatten();
        let default_title = path
            .file_stem()
            .and_then(|name| name.to_str())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(self.locale.text(Text::MediaFile))
            .to_owned();
        self.preview_title_input
            .update(cx, |input, cx| input.edit_text(&default_title, cx));
        self.url_preview = Some(UrlPreview::LocalReady(LocalPreview {
            path: path.clone(),
            format,
            duration,
            default_title,
        }));
        cx.notify();
    }

    fn choose_context_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_import() || self.url_preview.is_none() {
            return;
        }
        self.picker_open = true;
        self.preview_context_error = None;
        let sender = self.sender.clone();
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let owner = match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get() as usize,
            _ => 0,
        };
        let locale = self.locale;
        cx.background_executor()
            .spawn(async move {
                let _ = sender.try_send(Message::PickedContext(import::pick_text_file(
                    owner, locale,
                )));
            })
            .detach();
        cx.notify();
    }

    fn toggle_preview_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview_context_open = !self.preview_context_open;
        if self.preview_context_open {
            self.preview_context_input
                .update(cx, |area, cx| area.focus(window, cx));
        }
        cx.notify();
    }

    fn clear_preview_context(&mut self, cx: &mut Context<Self>) {
        self.preview_context_input
            .update(cx, |area, cx| area.clear(cx));
        self.preview_context_error = None;
        cx.notify();
    }

    fn clear_for_preview(&mut self, cx: &mut Context<Self>) {
        self.cancel_url_preview_inner();
        self.error = None;
        self.url_error = None;
        self.stopped = false;
        self.source = None;
        self.audio = None;
        self.preview_context_open = false;
        self.preview_context_error = None;
        self.pending_user_context = None;
        self.preview_context_input
            .update(cx, |area, cx| area.clear(cx));
    }

    fn import_error(&mut self, error: Text, cx: &mut Context<Self>) {
        log::warn!(target: "Import", "{error}");
        self.url_error = Some(error);
        cx.notify();
    }

    fn accept_url(&mut self, cx: &mut Context<Self>) {
        if !self.shows_import_page() || !self.can_import() {
            return;
        }
        let source = import::Source::from_url(self.url_input.read(cx).text());
        match source {
            Ok(import::Source::Mp3 { url, name, .. }) => self.open_mp3_preview(url, name, cx),
            Ok(
                source @ (import::Source::YouTube { .. }
                | import::Source::X { .. }
                | import::Source::Web(_)),
            ) => self.start_url_preview(source, cx),
            Ok(import::Source::Local { path, .. }) => self.accept_paths(&[path], cx),
            Err(error) => self.import_error(error, cx),
        }
    }

    fn open_mp3_preview(&mut self, url: url::Url, name: String, cx: &mut Context<Self>) {
        self.clear_for_preview(cx);
        let default_title = Path::new(&name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
            .unwrap_or(self.locale.text(Text::MediaFile))
            .to_owned();
        self.preview_title_input
            .update(cx, |input, cx| input.edit_text(&default_title, cx));
        self.url_preview = Some(UrlPreview::Mp3Ready(Mp3Preview { url, name }));
        cx.notify();
    }

    fn start_url_preview(&mut self, source: import::Source, cx: &mut Context<Self>) {
        self.clear_for_preview(cx);
        self.preview_request = self.preview_request.wrapping_add(1);
        let request_id = self.preview_request;
        let control = Arc::new(TranscriptionControl::default());
        self.url_preview = Some(UrlPreview::Loading {
            source: source.clone(),
            control: Arc::clone(&control),
        });
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = import::probe_remote_preview(&source, &control);
                let _ = sender.try_send(Message::PreviewLoaded(request_id, result));
            })
            .detach();
        cx.notify();
    }

    fn cancel_url_preview_inner(&mut self) {
        if let Some(UrlPreview::Loading { control, .. }) = self.url_preview.take() {
            control.cancel();
        }
        self.preview_request = self.preview_request.wrapping_add(1);
    }

    fn cancel_url_preview(&mut self, cx: &mut Context<Self>) {
        self.cancel_url_preview_inner();
        self.error = None;
        self.video_ocr_save_failed = false;
        self.preview_context_open = false;
        self.preview_context_error = None;
        self.pending_user_context = None;
        self.preview_context_input
            .update(cx, |area, cx| area.clear(cx));
        cx.notify();
    }

    fn select_preview_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(UrlPreview::Ready(loaded)) = &mut self.url_preview else {
            return;
        };
        let Some(item) = loaded.preview.items.get(index) else {
            return;
        };
        loaded.selected_item = index;
        let has_subtitles = !item.subtitles.is_empty();
        loaded.use_source_subtitles = has_subtitles;
        loaded.selected_subtitle = has_subtitles.then_some(0);
        let new_title = item.title.clone();
        let edited_manually =
            self.preview_title_input.read(cx).text().trim() != loaded.last_applied_title.trim();
        if !edited_manually {
            loaded.last_applied_title = new_title.clone();
            self.preview_title_input
                .update(cx, |input, cx| input.edit_text(&new_title, cx));
        }
        cx.notify();
    }

    fn set_preview_use_subtitles(&mut self, use_subtitles: bool, cx: &mut Context<Self>) {
        let Some(UrlPreview::Ready(loaded)) = &mut self.url_preview else {
            return;
        };
        let has_subtitles = loaded
            .current_item()
            .is_some_and(|item| !item.subtitles.is_empty());
        loaded.use_source_subtitles = use_subtitles && has_subtitles;
        if loaded.use_source_subtitles && loaded.selected_subtitle.is_none() {
            loaded.selected_subtitle = Some(0);
        }
        cx.notify();
    }

    fn select_preview_subtitle(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(UrlPreview::Ready(loaded)) = &mut self.url_preview else {
            return;
        };
        let valid = loaded
            .current_item()
            .is_some_and(|item| index < item.subtitles.len());
        if valid {
            loaded.use_source_subtitles = true;
            loaded.selected_subtitle = Some(index);
            cx.notify();
        }
    }

    fn confirm_url_preview(&mut self, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        let Some(model_kind) = self.effective_selected_model() else {
            return;
        };
        self.selected_model = model_kind;
        let Some(preview) = self.url_preview.take() else {
            return;
        };
        let typed_title = self.preview_title_input.read(cx).text().trim().to_owned();
        let raw_context = self.preview_context_input.read(cx).text().trim().to_owned();
        let user_context = (!raw_context.is_empty()).then_some(raw_context);
        match preview {
            UrlPreview::Ready(loaded) => {
                let Some(item) = loaded.current_item() else {
                    cx.notify();
                    return;
                };
                let title = if typed_title.is_empty() {
                    item.title.clone()
                } else {
                    typed_title
                };
                let subtitle_lang = if loaded.use_source_subtitles {
                    loaded
                        .selected_subtitle
                        .and_then(|idx| item.subtitles.get(idx))
                        .map(|track| track.lang.clone())
                } else {
                    None
                };
                let context_for_job = subtitle_lang.is_none().then_some(user_context).flatten();
                let options = import::RemoteOptions {
                    title: Some(title),
                    subtitle_lang,
                    hints: (!item.hints.is_empty()).then(|| Box::new(item.hints.clone())),
                };
                let source = loaded.preview.source.with_preview_options(item, options);
                self.accept_source(source, context_for_job, cx);
            }
            UrlPreview::LocalReady(local) => {
                let title = (!typed_title.is_empty()).then_some(typed_title);
                self.accept_source(
                    import::Source::Local {
                        path: local.path,
                        title,
                    },
                    user_context,
                    cx,
                );
            }
            UrlPreview::Mp3Ready(mp3) => {
                let title = (!typed_title.is_empty()).then_some(typed_title);
                self.accept_source(
                    import::Source::Mp3 {
                        url: mp3.url,
                        name: mp3.name,
                        title,
                    },
                    user_context,
                    cx,
                );
            }
            UrlPreview::Loading { control, .. } => {
                control.cancel();
                self.preview_request = self.preview_request.wrapping_add(1);
                cx.notify();
            }
        }
    }

    fn accept_source(
        &mut self,
        source: import::Source,
        user_context: Option<String>,
        cx: &mut Context<Self>,
    ) {
        log::info!(target: "Import", "Imported {}.", source.label(Locale::English));
        self.reset_document(cx);
        self.pending_user_context = user_context;
        self.source = Some(source);
        self.start_transcription(cx);
        cx.notify();
    }

    fn new_transcript(&mut self, cx: &mut Context<Self>) {
        if !self.can_switch_history() {
            return;
        }
        let cancelled = self.cancel_opening_history();
        if !self.shows_import_page() {
            self.reset_document(cx);
            cx.notify();
        } else if cancelled {
            cx.notify();
        }
    }

    fn reset_document(&mut self, cx: &mut Context<Self>) {
        self.cancel_opening_history();
        self.history_menu = None;
        self.source = None;
        self.editing_word = None;
        self.word_menu = None;
        self.word_gesture = None;
        self.word_copy_bubble = None;
        self.phrase_popover = None;
        self.vocabulary.clear();
        self.vocabulary_scroll = ScrollHandle::new();
        self.vocabulary_error = None;
        self.vocabulary_sync.reset();
        self.vocabulary_selection = None;
        self.saved_subtitle = None;
        self.active_entry = None;
        self.storage_error = None;
        self.history_open_error = None;
        self.cancel_url_preview_inner();
        self.url_error = None;
        self.url_input.update(cx, |input, cx| input.clear(cx));
        self.preview_title_input
            .update(cx, |input, cx| input.clear(cx));
        self.preview_context_input
            .update(cx, |area, cx| area.clear(cx));
        self.preview_context_open = false;
        self.preview_context_error = None;
        self.pending_user_context = None;
        self.export_menu_open = false;
        self.speed_menu_open = false;
        self.speed_slider_dragging = false;
        self.export_notice = None;
        self.error = None;
        self.stopped = false;
        self.player = None;
        self.playback_error = None;
        self.media_duration = None;
        self.video_decoder = None;
        self.clear_video_frame(cx);
        self.video_error = None;
        self.video_feedback = None;
        if self.video_size == VideoSize::Large {
            self.video_size = self.video_size_before_fullscreen;
        }
        self.audio = None;
        self.playing = false;
        self.position = Duration::ZERO;
        self.active_word = None;
        self.transcript = None;
        self.transcript_scrollbar.reset(&self.list);
        self.list.reset(0);
        self.sync_activity_timer(cx);
    }

    fn download_missing_tools(&mut self, cx: &mut Context<Self>) {
        for tool in Tool::ALL {
            if matches!(
                self.import_tools[tool as usize],
                ToolStatus::Missing | ToolStatus::Unusable | ToolStatus::Failed
            ) {
                self.download_tool(tool, cx);
            }
        }
    }

    pub(in crate::app) fn aggregate_model_status(&self) -> Model {
        if let Some(downloading) = self
            .models
            .iter()
            .find(|state| matches!(state, Model::Downloading(_)))
        {
            return downloading.clone();
        }
        if let Some(ready) = self
            .models
            .iter()
            .find(|state| matches!(state, Model::Ready(_)))
        {
            return ready.clone();
        }
        if self
            .models
            .iter()
            .any(|state| matches!(state, Model::Checking))
        {
            return Model::Checking;
        }
        if self
            .models
            .iter()
            .any(|state| matches!(state, Model::Invalid))
        {
            return Model::Invalid;
        }
        if self
            .models
            .iter()
            .any(|state| matches!(state, Model::Error))
        {
            return Model::Error;
        }
        Model::Missing
    }

    pub(in crate::app) fn ready_models(&self) -> Vec<ModelKind> {
        ModelKind::ALL
            .into_iter()
            .filter(|&kind| matches!(self.models[kind as usize], Model::Ready(_)))
            .collect()
    }

    pub(in crate::app) fn effective_selected_model(&self) -> Option<ModelKind> {
        if matches!(self.models[self.selected_model as usize], Model::Ready(_)) {
            return Some(self.selected_model);
        }
        self.ready_models().into_iter().next()
    }

    fn select_model(&mut self, kind: ModelKind, cx: &mut Context<Self>) {
        if kind == self.selected_model || self.transcribing.is_some() {
            return;
        }
        if !matches!(self.models[kind as usize], Model::Ready(_)) {
            return;
        }
        self.selected_model = kind;
        if let Err(error) = model::save_preferred(kind) {
            log::warn!(target: "Transcribe2", "Failed to save model preference: {error}");
        }
        self.log(format!("Switched speech model to {}.", kind.label()));
        cx.notify();
    }

    fn set_video_ocr_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.video_ocr_enabled == enabled {
            if self.video_ocr_save_failed {
                self.video_ocr_save_failed = false;
                cx.notify();
            }
            return;
        }
        if let Err(error) = ocr::save_enabled(enabled) {
            log::warn!(target: "OCR", "Failed to save video OCR preference: {error}");
            self.video_ocr_save_failed = true;
            cx.notify();
            return;
        }
        self.video_ocr_enabled = enabled;
        self.video_ocr_save_failed = false;
        cx.notify();
    }

    fn toggle_video_ocr(&mut self, cx: &mut Context<Self>) {
        self.set_video_ocr_enabled(!self.video_ocr_enabled, cx);
    }

    fn delete_model(&mut self, kind: ModelKind, cx: &mut Context<Self>) {
        if self.transcribing.is_some()
            || !matches!(self.models[kind as usize], Model::Ready(_))
        {
            return;
        }
        match kind.remove() {
            Ok(()) => {
                self.model_check_generation[kind as usize] =
                    self.model_check_generation[kind as usize].wrapping_add(1);
                self.models[kind as usize] = Model::Missing;
                self.model_errors[kind as usize] = None;
                if kind == self.selected_model
                    && let Some(fallback) = self.ready_models().into_iter().next()
                {
                    self.selected_model = fallback;
                    if let Err(error) = model::save_preferred(fallback) {
                        log::warn!(target: "Transcribe2", "Failed to save model preference: {error}");
                    }
                }
                self.log(format!("Removed model {}.", kind.label()));
            }
            Err(error) => log::warn!(target: "Transcribe2", "{error:#}"),
        }
        cx.notify();
    }

    fn download_model(&mut self, kind: ModelKind, cx: &mut Context<Self>) {
        let idx = kind as usize;
        if !matches!(self.models[idx], Model::Missing | Model::Invalid | Model::Error) {
            return;
        }
        self.model_check_generation[idx] = self.model_check_generation[idx].wrapping_add(1);
        let generation = self.model_check_generation[idx];
        self.model_errors[idx] = None;
        self.log(format!("Downloading {}.", kind.label()));
        self.models[idx] = Model::Downloading(0);
        let use_vulkan = self.hardware.vulkan_supported();
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = model::download(kind, use_vulkan, |bytes| {
                    let _ = sender.try_send(Message::DownloadedBytes(kind, generation, bytes));
                });
                let _ = sender.try_send(Message::Downloaded(kind, generation, result));
            })
            .detach();
        cx.notify();
    }

    fn start_transcription(&mut self, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        let Some(source) = &self.source else {
            return;
        };
        if self.transcribing.is_some()
            || self.transcript.is_some()
            || self.opening_history.is_some()
        {
            return;
        }
        let Some(audio) = &self.audio else {
            self.prepare_media(source.clone(), cx);
            return;
        };
        let Some(model_kind) = self.effective_selected_model() else {
            return;
        };
        let Model::Ready(model) = &self.models[model_kind as usize] else {
            return;
        };
        self.selected_model = model_kind;
        self.error = None;
        self.stopped = false;
        let control = Arc::new(TranscriptionControl::default());
        let use_gpu = matches!(self.gpu, GpuState::Ready);
        let engine_flavor = EngineFlavor::preferred(self.hardware.vulkan_supported());
        self.transcribing = Some(Transcription {
            control: Arc::clone(&control),
            phase: TranscriptionPhase::LoadingModel,
            progress: 0,
            using_gpu: use_gpu,
            eta: None,
        });
        self.log(if use_gpu {
            format!("Preparing {} transcription with Vulkan GPU.", model_kind.label())
        } else {
            format!("Preparing {} transcription with CPU.", model_kind.label())
        });
        let request = TranscriptionRequest {
            audio: Arc::clone(audio),
            model_path: model.clone(),
            duration: self.media_duration,
            use_gpu,
            engine_flavor,
            cpu_threads: self.hardware.cpu_threads,
            video_ocr: self.video_ocr_enabled,
            user_context: self.pending_user_context.clone(),
            control,
        };
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let completed = request.run(&sender);
                let _ = sender.try_send(Message::Transcribed(completed));
            })
            .detach();
        cx.notify();
    }

    fn prepare_media(&mut self, source: import::Source, cx: &mut Context<Self>) {
        self.error = None;
        self.stopped = false;
        let control = Arc::new(TranscriptionControl::default());
        self.transcribing = Some(Transcription {
            control: Arc::clone(&control),
            phase: TranscriptionPhase::PreparingAudio(match source {
                import::Source::YouTube { .. }
                | import::Source::X { .. }
                | import::Source::Web(_) => import::Preparation::ResolvingVideo,
                import::Source::Mp3 { .. } => import::Preparation::Downloading {
                    downloaded: 0,
                    total: None,
                },
                import::Source::Local { .. } => import::Preparation::Extracting {
                    processed: Duration::ZERO,
                    total: None,
                },
            }),
            progress: 0,
            using_gpu: matches!(self.gpu, GpuState::Ready),
            eta: None,
        });
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let prepared = import::prepare(&source, &control, |stage| {
                    let _ = sender.try_send(Message::Preparing(stage));
                })
                .and_then(|audio| {
                    let duration = listenfolio_transcription::audio::duration(&audio.path)?;
                    Ok((audio, duration))
                });
                let _ = sender.try_send(Message::MediaPrepared(prepared));
            })
            .detach();
        cx.notify();
    }

    fn stop_transcription(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.transcribing {
            job.control.cancel();
            self.log("Requested to stop transcription.");
            cx.notify();
        }
    }

    fn gpu_needs_attention(&self) -> bool {
        matches!(self.gpu, GpuState::Failed)
    }

    fn gpu_display_name(&self) -> Option<&str> {
        self.hardware.gpu.as_ref().map(|gpu| gpu.name.as_str())
    }

    fn gpu_name(&self) -> &str {
        self.gpu_display_name().unwrap_or("GPU")
    }

    fn retry_gpu(&mut self, cx: &mut Context<Self>) {
        if self.transcribing.is_some() || !matches!(self.gpu, GpuState::Failed) {
            return;
        }
        self.gpu = if self.hardware.vulkan_supported() {
            self.log("Re-enabled Vulkan GPU acceleration.");
            GpuState::Ready
        } else {
            GpuState::Unavailable
        };
        cx.notify();
    }

    fn log(&self, text: impl AsRef<str>) {
        log::info!(target: "App", "{}", text.as_ref());
    }

    fn open_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal = true;
        if self.terminal_task.is_some() {
            self.update_terminal();
            cx.notify();
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        diagnostics::set_notifier(Some(tx));
        self.update_terminal();
        self.terminal_task = Some(self.spawn_terminal_listener(rx, cx));
        cx.notify();
    }

    fn close_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal = false;
        self.terminal_task = None;
        diagnostics::set_notifier(None);
        cx.notify();
    }

    fn toggle_terminal(&mut self, cx: &mut Context<Self>) {
        if self.terminal {
            self.close_terminal(cx);
        } else {
            self.open_terminal(cx);
        }
    }

    fn spawn_terminal_listener(
        &self,
        rx: async_channel::Receiver<()>,
        cx: &Context<Self>,
    ) -> Task<()> {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                let Ok(active) = this.update(cx, |view, cx| {
                    if !view.terminal {
                        return false;
                    }
                    if view.update_terminal() {
                        cx.notify();
                    }
                    true
                }) else {
                    break;
                };
                if !active {
                    break;
                }
                executor.timer(TERMINAL_COALESCE_INTERVAL).await;
            }
        })
    }

    fn update_terminal(&mut self) -> bool {
        let old_count = self.terminal_list.item_count();
        let (count, revision) = diagnostics::snapshot();
        if count == old_count && revision == self.terminal_revision {
            return false;
        }
        self.terminal_revision = revision;
        if count > old_count {
            self.terminal_list
                .splice(old_count..old_count, count - old_count);
        } else {
            self.terminal_list.splice(0..old_count, count);
        }
        true
    }

    fn active_tick_interval(&self) -> Option<Duration> {
        ActivityState {
            playing: self.playing,
            waiting_for_video_frame: self
                .video_decoder
                .as_ref()
                .is_some_and(video::Decoder::waiting_for_first_frame),
            recognizing: self
                .transcribing
                .as_ref()
                .is_some_and(|job| matches!(job.phase, TranscriptionPhase::Recognizing)),
        }
        .tick_interval()
    }

    fn sync_activity_timer(&mut self, cx: &mut Context<Self>) {
        let desired = self.active_tick_interval();
        if desired == self.activity_interval {
            return;
        }
        self.activity_interval = desired;
        self.activity_task = desired.map(|initial| {
            let executor = cx.background_executor().clone();
            cx.spawn(async move |this, cx| {
                let mut interval = initial;
                loop {
                    executor.timer(interval).await;
                    let Ok(next) = this.update(cx, |view, cx| view.tick_active(cx)) else {
                        break;
                    };
                    match next {
                        Some(next) => interval = next,
                        None => break,
                    }
                }
            })
        });
    }

    fn tick_active(&mut self, cx: &mut Context<Self>) -> Option<Duration> {
        let mut changed = false;
        if self.playing {
            changed |= self.refresh_playhead();
        }
        changed |= self.refresh_video(cx);
        if let Some(job) = &mut self.transcribing {
            let progress = job.control.progress();
            changed |= job.update_progress(progress, Instant::now());
        }
        let next = self.active_tick_interval();
        self.activity_interval = next;
        if changed {
            cx.notify();
        }
        next
    }

    fn receive(&mut self, message: Message, cx: &mut Context<Self>) {
        match message {
            Message::ImportToolChecked(tool, generation, status) => {
                if generation == self.tool_check_generation[tool as usize]
                    && !self.import_tools[tool as usize].is_downloading()
                {
                    self.import_tools[tool as usize] = status;
                }
            }
            Message::ImportToolUpdateAvailable(tool, generation) => {
                if generation == self.tool_check_generation[tool as usize]
                    && self.import_tools[tool as usize] == ToolStatus::Ready
                {
                    self.import_tools[tool as usize] = ToolStatus::UpdateAvailable;
                }
            }
            Message::ImportToolProgress(tool, progress) => {
                if self.import_tools[tool as usize].is_downloading() {
                    self.import_tools[tool as usize] = match progress {
                        ToolProgress::Downloading { downloaded, total } => {
                            ToolStatus::Downloading(downloaded, total)
                        }
                        ToolProgress::Installing => ToolStatus::Installing,
                    };
                }
            }
            Message::ImportToolDownloaded(tool, Ok(())) => {
                self.import_tools[tool as usize] = ToolStatus::Ready;
                self.log(format!("{} downloaded and ready.", tool.label()));
                let missing_error = match tool {
                    Tool::Ffmpeg => Text::FfmpegMissing,
                    Tool::YtDlp => Text::YtDlpMissing,
                    Tool::QuickJs => Text::QuickJsMissing,
                };
                if self.error == Some(missing_error) {
                    self.error = None;
                }
            }
            Message::ImportToolDownloaded(tool, Err(error)) => {
                self.import_tools[tool as usize] = ToolStatus::Failed;
                log::error!(target: "Tools", "Failed to download {}: {error:#}", tool.label());
            }
            Message::AppUpdateChecked(generation, trigger, result) => {
                if generation != self.app_update_generation {
                    return;
                }
                match result {
                    Ok(update::CheckOutcome::UpToDate) => {
                        self.app_update = AppUpdateState::UpToDate;
                        log::info!(
                            target: "Update",
                            "ListenFolio is up to date (v{}).",
                            update::CURRENT_VERSION
                        );
                    }
                    Ok(update::CheckOutcome::Available(release)) => {
                        log::info!(
                            target: "Update",
                            "Update available: ListenFolio v{}.",
                            release.version
                        );
                        self.app_update = AppUpdateState::Available(release);
                    }
                    Err(error) => {
                        log::warn!(
                            target: "Update",
                            "Failed to check for updates: {:#}",
                            error.detail
                        );
                        if trigger == UpdateCheckTrigger::Manual {
                            self.app_update = AppUpdateState::Failed {
                                failure: error.kind,
                                release: None,
                            };
                        } else {
                            self.app_update = AppUpdateState::Idle;
                        }
                    }
                }
            }
            Message::AppUpdateProgress(generation, progress) => {
                if generation != self.app_update_generation {
                    return;
                }
                match progress {
                    update::UpdateProgress::Downloading { downloaded, total } => {
                        if let AppUpdateState::Downloading {
                            downloaded: current,
                            total: current_total,
                            ..
                        } = &mut self.app_update
                        {
                            *current = downloaded;
                            *current_total = total;
                        }
                    }
                    update::UpdateProgress::Extracting => {
                        if let Some(release) = self.app_update.take_release() {
                            self.app_update = AppUpdateState::Extracting(release);
                        }
                    }
                }
            }
            Message::AppUpdateStaged(generation, result) => {
                if generation != self.app_update_generation {
                    return;
                }
                match result {
                    Ok(staged) => {
                        self.app_update = AppUpdateState::ReadyToRestart {
                            staged,
                            apply_failed: false,
                        };
                    }
                    Err(error) => {
                        log::error!(
                            target: "Update",
                            "Failed to download or verify update: {:#}",
                            error.detail
                        );
                        let release = self.app_update.take_release();
                        self.app_update = AppUpdateState::Failed {
                            failure: error.kind,
                            release,
                        };
                    }
                }
            }
            Message::DictionaryPackChecked(pack, installed) => {
                if !self.dictionary_packs[pack as usize].is_busy() {
                    self.dictionary_packs[pack as usize] = if installed {
                        dictionary::PackStatus::Ready
                    } else {
                        dictionary::PackStatus::Missing
                    };
                    if installed
                        && self.should_preload_dictionaries()
                        && self.is_dictionary_pack_needed(pack)
                    {
                        self.ensure_dictionaries_loaded(cx);
                    }
                }
            }
            Message::DictionaryPackProgress(pack, progress) => {
                if self.dictionary_packs[pack as usize].is_busy() {
                    self.dictionary_packs[pack as usize] = match progress {
                        dictionary::PackProgress::Downloading { downloaded, total } => {
                            dictionary::PackStatus::Downloading(downloaded, total)
                        }
                        dictionary::PackProgress::Indexing => dictionary::PackStatus::Indexing,
                    };
                }
            }
            Message::DictionaryPackDownloaded(pack, Ok(())) => {
                self.dictionary_packs[pack as usize] = dictionary::PackStatus::Ready;
                if self.dictionary_pack_remove_error == Some(pack) {
                    self.dictionary_pack_remove_error = None;
                }
                self.log(format!(
                    "{} downloaded and indexed.",
                    Locale::English.text(pack.title())
                ));
                if self.should_preload_dictionaries() && self.is_dictionary_pack_needed(pack) {
                    self.ensure_dictionaries_loaded(cx);
                }
            }
            Message::DictionaryPackDownloaded(pack, Err(error)) => {
                self.dictionary_packs[pack as usize] = dictionary::PackStatus::Failed;
                log::error!(
                    target: "Dictionary",
                    "Failed to download {}: {error:#}",
                    Locale::English.text(pack.title())
                );
            }
            Message::DictionaryPackLoaded(pack, generation, result) => {
                if generation != self.dictionary_load_generation[pack as usize] {
                    return;
                }
                self.dictionary_loading[pack as usize] = false;
                match result {
                    Ok(index) => {
                        if self.dictionary_packs[pack as usize].is_ready()
                            && self.is_dictionary_pack_needed(pack)
                        {
                            self.dictionary_indices[pack as usize] = Some(index);
                            self.refresh_vocabulary_definitions();
                        }
                    }
                    Err(error) => {
                        log::warn!(
                            target: "Dictionary",
                            "Failed to load {} index: {error:#}",
                            pack.id()
                        );
                        if !pack.is_installed() {
                            self.dictionary_packs[pack as usize] = dictionary::PackStatus::Missing;
                        }
                    }
                }
            }
            Message::Checked(kind, generation, Ok(model::Check::Missing))
                if generation == self.model_check_generation[kind as usize] =>
            {
                self.models[kind as usize] = Model::Missing;
                self.model_errors[kind as usize] = None;
            }
            Message::Checked(kind, generation, Ok(model::Check::Invalid))
                if generation == self.model_check_generation[kind as usize] =>
            {
                self.models[kind as usize] = Model::Invalid;
                self.model_errors[kind as usize] = None;
                log::warn!(target: "Transcribe2", "{} failed verification.", kind.label());
            }
            Message::Checked(kind, generation, Err(error))
            | Message::Downloaded(kind, generation, Err(error))
                if generation == self.model_check_generation[kind as usize] =>
            {
                self.models[kind as usize] = Model::Error;
                self.model_errors[kind as usize] = Some(Text::ModelFailed);
                log::error!(target: "Transcribe2", "{error:#}");
            }
            Message::Checked(kind, generation, Ok(model::Check::Verified(path)))
            | Message::Downloaded(kind, generation, Ok(path))
                if generation == self.model_check_generation[kind as usize] =>
            {
                self.models[kind as usize] = Model::Ready(path);
                self.model_errors[kind as usize] = None;
                if !matches!(self.models[self.selected_model as usize], Model::Ready(_)) {
                    self.selected_model = kind;
                }
                self.log(format!("{} verified.", kind.label()));
                if !self.stopped && self.error.is_none() {
                    self.start_transcription(cx);
                }
            }
            Message::DownloadedBytes(kind, generation, bytes)
                if generation == self.model_check_generation[kind as usize] =>
            {
                self.models[kind as usize] = Model::Downloading(bytes);
            }
            Message::Checked(..) | Message::Downloaded(..) | Message::DownloadedBytes(..) => {}
            Message::Picked(result) => {
                self.picker_open = false;
                match result {
                    Ok(Some(path)) => self.accept_paths(&[path], cx),
                    Ok(None) => {}
                    Err(error) => {
                        log::warn!(target: "Import", "{error:#}");
                        self.import_error(Text::PickerFailed, cx);
                    }
                }
            }
            Message::PickedContext(result) => {
                self.picker_open = false;
                match result {
                    Ok(Some(path)) => match import::load_reference_text(&path) {
                        Ok(text) => {
                            self.preview_context_input
                                .update(cx, |area, cx| area.set_text(&text, cx));
                            self.preview_context_open = true;
                            self.preview_context_error = None;
                        }
                        Err(err) => {
                            self.preview_context_open = true;
                            self.preview_context_error = Some(err);
                        }
                    },
                    Ok(None) => {}
                    Err(error) => {
                        log::warn!(target: "Import", "{error:#}");
                        self.preview_context_open = true;
                        self.preview_context_error = Some(Text::PickerFailed);
                    }
                }
            }
            Message::PreviewLoaded(request_id, result) => {
                if request_id != self.preview_request {
                    return;
                }
                match result {
                    Ok(preview) => {
                        let loaded = LoadedPreview::from_remote(preview);
                        let title = loaded.last_applied_title.clone();
                        self.preview_title_input
                            .update(cx, |input, cx| input.edit_text(&title, cx));
                        self.url_preview = Some(UrlPreview::Ready(Box::new(loaded)));
                    }
                    Err(error) => {
                        let web = matches!(
                            self.url_preview.take(),
                            Some(UrlPreview::Loading {
                                source: import::Source::Web(_),
                                ..
                            })
                        );
                        log::error!(target: "Import", "{error:#}");
                        let text = error.downcast_ref::<Text>().copied().unwrap_or(if web {
                            Text::WebPreviewFailed
                        } else {
                            Text::MediaPreparationFailed
                        });
                        if web && !matches!(text, Text::YtDlpMissing | Text::QuickJsMissing) {
                            self.url_error = Some(text);
                        } else {
                            self.error = Some(text);
                        }
                    }
                }
            }
            Message::Preparing(stage) => {
                let previous = self.transcribing.as_ref().and_then(|job| match job.phase {
                    TranscriptionPhase::PreparingAudio(prev) => Some(prev.log_message()),
                    _ => None,
                });
                if let Some(job) = &mut self.transcribing {
                    job.phase = TranscriptionPhase::PreparingAudio(stage);
                }
                let message = stage.log_message();
                if previous != Some(message) {
                    self.log(message);
                }
            }
            Message::MediaPrepared(result) => {
                if self
                    .transcribing
                    .take()
                    .is_some_and(|job| job.control.cancelled())
                {
                    self.stopped = true;
                    return;
                }
                match result {
                    Ok((audio, duration)) => {
                        self.media_duration = duration;
                        self.audio = Some(Arc::new(audio));
                        self.start_transcription(cx);
                    }
                    Err(error) => {
                        log::error!(target: "Import", "{error:#}");
                        self.error = Some(
                            error
                                .downcast_ref::<Text>()
                                .copied()
                                .unwrap_or(Text::MediaPreparationFailed),
                        );
                    }
                }
            }
            Message::TranscriptionStarted => {
                if let Some(job) = &mut self.transcribing {
                    job.begin_recognizing(Instant::now());
                }
                self.log("Model loaded; starting recognition.");
            }
            Message::GpuFallback(error) => {
                self.gpu = GpuState::Failed;
                log::warn!(
                    target: "Vulkan",
                    "Transcription failed; falling back to CPU: {error}"
                );
                if let Some(job) = &mut self.transcribing {
                    job.fallback_to_cpu();
                }
            }
            Message::HistoryLoaded(result) => {
                self.history_loading = false;
                match result {
                    Ok(entries) => self.update_history(entries),
                    Err(error) => {
                        log::error!(target: "History", "{error:#}");
                        self.history_load_error = Some(Text::HistoryLoadFailed);
                    }
                }
            }
            Message::HistoryStored(result) => {
                self.saving_document = false;
                match result {
                    Ok(entry) => {
                        self.refresh_playhead();
                        let (previous_audio, resume_at, had_video) =
                            release_media_before_audio_swap(
                                &mut self.player,
                                &mut self.video_decoder,
                                &mut self.playing,
                                self.position,
                                &mut self.audio,
                                entry.media(),
                            );
                        if let Some(previous_audio) = previous_audio {
                            cx.background_executor()
                                .spawn(async move {
                                    drop(previous_audio);
                                })
                                .detach();
                        }
                        self.active_entry = Some(entry.clone());
                        if let Some(position) = resume_at {
                            self.play(Some(position), cx);
                        } else {
                            if had_video {
                                self.start_video(self.position, cx);
                            }
                            self.sync_activity_timer(cx);
                        }
                        self.save_vocabulary(cx);
                        if let Some(modal) = &mut self.anki_export_modal {
                            modal.reconcile_stored_current(entry.clone(), self.vocabulary.len());
                        }
                        self.update_history(vec![entry]);
                    }
                    Err(error) => {
                        log::error!(target: "History", "Failed to save transcript: {error:#}");
                        self.storage_error = Some(Text::HistorySaveFailed);
                    }
                }
            }
            Message::EditStored(result) => {
                self.saving_document = false;
                self.word_input
                    .update(cx, |input, _| input.set_read_only(false));
                match result {
                    Ok(stored) => {
                        let document = Arc::new(stored.document);
                        self.active_word = document.transcript.active_word(self.position);
                        self.transcript = Some(Arc::clone(&document));
                        self.editing_word = None;
                        self.apply_vocabulary_after_merge(stored.span, stored.saved_vocabulary);
                        self.update_exported_subtitle(document, cx);
                    }
                    Err(error) => {
                        log::error!(target: "History", "Failed to save edit: {error:#}");
                        self.error = Some(Text::EditSaveFailed);
                    }
                }
                self.save_vocabulary(cx);
            }
            Message::Exported(result) => {
                self.exporting = false;
                match result {
                    Ok(Some(saved)) => {
                        let label = saved.path.display();
                        log::info!(target: "Export", "Saved {label}.");
                        self.export_notice = Some(saved.path.clone());
                        if saved.is_subtitle() {
                            self.saved_subtitle = Some(saved);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log::error!(target: "Export", "Failed to save transcript: {error:#}");
                        self.error = Some(
                            error
                                .downcast_ref::<Text>()
                                .copied()
                                .unwrap_or(Text::ExportFailed),
                        );
                    }
                }
            }
            Message::AnkiBatchScanned(request_id, summaries) => {
                if request_id == self.anki_scan_request
                    && let Some(modal) = &mut self.anki_export_modal
                {
                    let was_included = modal.include_unsaved_current;
                    modal.apply_summaries(summaries);
                    if let Some(active) = self.active_entry.clone() {
                        modal.include_unsaved_current = was_included;
                        modal.reconcile_stored_current(active, self.vocabulary.len());
                    }
                }
            }
            Message::AnkiExported(request_id, result) => {
                if request_id == self.anki_export_request
                    && let Some(modal) = &mut self.anki_export_modal
                {
                    modal.exporting = false;
                    match result {
                        Ok(Some(summary)) => {
                            log::info!(
                                target: "Anki",
                                "Exported {} vocabulary cards ({} decks) to {}.",
                                summary.card_count,
                                summary.deck_count,
                                summary.path.display()
                            );
                            modal.error = None;
                            modal.completed = Some(summary);
                        }
                        Ok(None) => {}
                        Err(error) => {
                            log::error!(target: "Anki", "Failed to export Anki deck: {error:#}");
                            let message = error
                                .downcast_ref::<Text>()
                                .copied()
                                .map(|key| self.locale.text(key).to_owned())
                                .unwrap_or_else(|| self.locale.text(Text::AnkiExportFailed).to_owned());
                            modal.error = Some(message);
                        }
                    }
                }
            }
            Message::Transcribed(result) => {
                if self
                    .transcribing
                    .take()
                    .is_some_and(|job| job.control.cancelled())
                {
                    self.stopped = true;
                    self.log("Transcription stopped; ready to restart.");
                    return;
                }
                match result {
                    Ok(CompletedTranscription { transcript, gpu }) => {
                        let document = Document::new(transcript);
                        self.list.reset(document.paragraphs.len());
                        self.transcript = Some(Arc::new(document));
                        self.start_video(self.position, cx);
                        self.refresh_playhead();
                        self.ensure_dictionaries_loaded(cx);
                        self.store_transcription(cx);
                        self.log(if gpu {
                            "Vulkan transcription completed (GPU)."
                        } else {
                            "CPU transcription completed."
                        });
                    }
                    Err(error) => {
                        log::error!(target: "Transcription", "{error:#}");
                        self.error = Some(Text::TranscriptionFailed);
                    }
                }
            }
        }
    }

    fn play(&mut self, target: Option<Duration>, cx: &mut Context<Self>) {
        if self.history_media_in_use() {
            return;
        }
        let Some(audio) = &self.audio else {
            return;
        };
        self.video_feedback = None;
        let path = &audio.path;
        let show_video_feedback = target.is_none() && audio.video.is_some();
        let was_playing = self.player.as_ref().is_some_and(Player::playing);
        let duration = self.playback_duration();
        let target = target.or_else(|| {
            (self.player.is_none()
                && !self.position.is_zero()
                && duration.is_none_or(|duration| self.position < duration))
            .then_some(self.position)
        });
        let restart = target.or_else(|| {
            self.player
                .as_ref()
                .is_some_and(Player::ended)
                .then_some(Duration::ZERO)
        });
        self.playback_error = None;
        let result = (|| {
            let player = match &mut self.player {
                Some(player) => player,
                slot @ None => {
                    let mut created = Player::new(path)?;
                    created.set_speed(self.playback_speed);
                    slot.insert(created)
                }
            };
            match target {
                Some(time) => player.seek_and_play(path, time),
                None => player.toggle(path),
            }
        })();
        if let Err(error) = result {
            log::error!(target: "Playback", "{error:#}");
            self.playback_error = Some(Text::PlaybackFailed);
        } else if let Some(start) = restart {
            self.start_video(start, cx);
        }
        self.refresh_playhead();
        if show_video_feedback
            && was_playing != self.playing
            && self.playback_error.is_none()
            && self.video_error.is_none()
        {
            self.show_video_playback_feedback(cx);
        }
        self.sync_activity_timer(cx);
        cx.notify();
    }

    fn show_video_playback_feedback(&mut self, cx: &Context<Self>) {
        self.video_feedback_id = self.video_feedback_id.wrapping_add(1);
        let id = self.video_feedback_id;
        self.video_feedback = Some(VideoPlaybackFeedback {
            id,
            playing: self.playing,
            animated: motion::animations_enabled(),
        });
        let timeout = cx.background_executor().timer(VIDEO_FEEDBACK_DURATION);
        cx.spawn(async move |this, cx| {
            timeout.await;
            let _ = this.update(cx, |view, cx| {
                if view
                    .video_feedback
                    .is_some_and(|feedback| feedback.id == id)
                {
                    view.video_feedback = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn refresh_playhead(&mut self) -> bool {
        let Some(player) = &self.player else {
            return false;
        };
        let position = match self.playback_duration() {
            Some(duration) if player.ended() => duration,
            Some(duration) => player.position().min(duration),
            None => player.position(),
        };
        let playing = player.playing();
        let word = self
            .transcript
            .as_ref()
            .and_then(|doc| doc.transcript.active_word(position));
        let row = word.map(|(row, _)| row);

        if self.follow
            && self.editing_word.is_none()
            && self.word_menu.is_none()
            && self.word_gesture.is_none()
            && self.phrase_popover.is_none()
            && !self.list.is_scrollbar_dragging()
            && row != self.active_word.map(|(row, _)| row)
            && let Some(row) = row
        {
            self.list.scroll_to_reveal_item(row);
        }
        let changed =
            position != self.position || playing != self.playing || word != self.active_word;
        self.position = position;
        self.playing = playing;
        self.active_word = word;
        changed
    }

    fn playback_duration(&self) -> Option<Duration> {
        self.transcript
            .as_ref()
            .map(|doc| doc.transcript.duration)
            .or(self.media_duration)
    }

    fn start_video(&mut self, at: Duration, cx: &mut Context<Self>) {
        self.clear_video_frame(cx);
        self.spawn_video_decoder(at, cx);
    }

    fn switch_video_quality(&mut self, at: Duration, cx: &mut Context<Self>) {
        self.spawn_video_decoder(at, cx);
    }

    fn spawn_video_decoder(&mut self, at: Duration, cx: &mut Context<Self>) {
        self.video_decoder = None;
        self.video_error = None;
        if let Some(path) = self.audio.as_ref().and_then(|audio| audio.video.as_deref()) {
            match video::Decoder::start(path, at, self.video_size.quality()) {
                Ok(decoder) => self.video_decoder = Some(decoder),
                Err(error) => self.video_failed(&error),
            }
        }
        self.sync_activity_timer(cx);
    }

    fn clear_video_frame(&mut self, cx: &mut Context<Self>) {
        if let Some(frame) = self.video_frame.take() {
            // Deferred so the current window is back in the app's window collection.
            cx.defer(move |cx| cx.drop_image(frame, None));
        }
    }

    fn refresh_video(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(decoder) = &mut self.video_decoder else {
            return false;
        };
        let frame = match decoder.poll(self.position) {
            Ok(video::PlaybackFrame::Pending(frame)) => frame,
            Ok(video::PlaybackFrame::Finished(frame)) => {
                self.video_decoder = None;
                frame
            }
            Err(error) => {
                self.video_failed(&error);
                return true;
            }
        };
        let Some(frame) = frame else {
            return false;
        };
        self.clear_video_frame(cx);
        self.video_frame = Some(frame);
        true
    }

    fn video_failed(&mut self, error: &anyhow::Error) {
        self.video_decoder = None;
        self.video_feedback = None;
        log::error!(target: "Playback", "{error:#}");
        self.video_error = Some(Text::VideoFailed);
    }

    fn file_name(&self) -> Option<String> {
        self.source.as_ref().map(|source| source.name(self.locale))
    }

    fn active_phrase_popover(
        &self,
    ) -> Option<(PhrasePopover, &[dictionary::PhraseSuggestion])> {
        if !self.can_import()
            || self.saving_document
            || self.editing_word.is_some()
            || self.word_menu.is_some()
        {
            return None;
        }
        let popover = self.phrase_popover?;
        let card = self
            .vocabulary
            .iter()
            .find(|card| card.lookup.position() == popover.card_position)?;
        (!card.suggestions.is_empty()).then_some((popover, card.suggestions.as_slice()))
    }

    fn open_phrase_popover(&mut self, word: WordEdit, cx: &mut Context<Self>) {
        let next = self
            .vocabulary
            .iter()
            .find(|card| card.lookup.span().contains(word.span.row, word.span.start_column))
            .filter(|card| !card.suggestions.is_empty())
            .map(|card| PhrasePopover {
                card_position: card.lookup.position(),
                anchor: word.anchor,
                line_height: word.line_height,
                hovered_span: None,
            });
        if self.phrase_popover != next {
            self.phrase_popover = next;
            cx.notify();
        }
    }

    fn dismiss_phrase_popover(&mut self, cx: &mut Context<Self>) {
        if self.phrase_popover.take().is_some() {
            cx.notify();
        }
    }

    fn set_phrase_popover_hover(
        &mut self,
        span: Option<document::WordSpan>,
        cx: &mut Context<Self>,
    ) {
        if let Some(popover) = &mut self.phrase_popover
            && popover.set_hover(span)
        {
            cx.notify();
        }
    }

    fn sync_phrase_popover_anchor(
        &mut self,
        card_position: (usize, usize),
        anchor: Point<Pixels>,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) {
        if let Some(popover) = &mut self.phrase_popover
            && popover.sync_anchor(card_position, anchor, line_height)
        {
            cx.notify();
        }
    }

    fn start_word_edit(&mut self, mut word: WordEdit, window: &mut Window, cx: &mut Context<Self>) {
        self.phrase_popover = None;
        let Some(document) = self
            .transcript
            .as_ref()
            .filter(|_| self.can_edit_document())
        else {
            return;
        };
        if let Some(disagreement) =
            document.disagreement_span(word.span.row, word.span.start_column)
            && disagreement.start_column >= word.min_column
            && disagreement.end_column <= word.max_column
        {
            word.span = disagreement;
        }
        let Some(text) = document.editable_range_text(word.span) else {
            return;
        };
        self.word_input.update(cx, |input, cx| {
            input.edit_text(&text, cx);
            input.focus(window, cx);
        });
        self.editing_word = Some(word);
        self.error = None;
        cx.notify();
    }

    fn apply_word_edit_suggestion(&mut self, suggestion: String, cx: &mut Context<Self>) {
        if self.saving_document || self.editing_word.is_none() {
            return;
        }
        self.word_input.update(cx, |input, cx| {
            input.edit_text(&suggestion, cx);
        });
        self.commit_word_edit(cx);
    }

    fn expand_word_edit(
        &mut self,
        direction: WordEditExpand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(mut edit), Some(document)) = (self.editing_word, self.transcript.as_ref()) else {
            return;
        };
        if self.saving_document {
            return;
        }
        let previous_span = edit.span;
        match direction {
            WordEditExpand::Previous => {
                if !edit.can_expand_left() {
                    return;
                }
                edit.span.start_column -= 1;
            }
            WordEditExpand::Next => {
                if !edit.can_expand_right() {
                    return;
                }
                edit.span.end_column += 1;
            }
        }
        let previous_original = document.editable_range_text(previous_span);
        let next_original = document.editable_range_text(edit.span);
        self.editing_word = Some(edit);
        self.error = None;
        let should_sync_text = previous_original
            .as_deref()
            .is_some_and(|original| self.word_input.read(cx).text() == original);
        self.word_input.update(cx, |input, cx| {
            if should_sync_text
                && let Some(text) = next_original.as_deref()
            {
                input.edit_text(text, cx);
                input.select_all();
            }
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn cancel_word_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_word.is_some() && !self.saving_document {
            self.editing_word = None;
            self.error = None;
            if self.word_edit_focus.contains_focused(window, cx) {
                window.focus(&self.focus, cx);
            }
            cx.notify();
        }
    }

    fn commit_word_edit(&mut self, cx: &mut Context<Self>) {
        let (Some(word), Some(document), Some(entry)) =
            (self.editing_word, &self.transcript, &self.active_entry)
        else {
            return;
        };
        if !self.can_edit_document() {
            return;
        };
        let Some(original_text) = document.range_text(word.span) else {
            self.editing_word = None;
            cx.notify();
            return;
        };
        let trimmed = self.word_input.read(cx).text().trim().to_owned();
        if trimmed.is_empty() {
            self.error = Some(Text::EmptyCorrection);
            cx.notify();
            return;
        }
        let replacement = document::apply_outer_punctuation(&original_text, &trimmed);
        self.saving_document = true;
        self.word_input
            .update(cx, |input, _| input.set_read_only(true));
        self.error = None;
        self.export_notice = None;
        let entry = entry.clone();
        let document = Arc::clone(document);
        let sender = self.sender.clone();
        let span = word.span;
        cx.background_executor()
            .spawn(async move {
                let mut document = document.as_ref().clone();
                let result = if document.replace_word_range(span, replacement) {
                    entry
                        .save_edits(&document.transcript, span)
                        .map(|saved_vocabulary| StoredEdit {
                            document,
                            span,
                            saved_vocabulary,
                        })
                } else {
                    Err(anyhow::anyhow!("Could not find word position to edit"))
                };
                let _ = sender.try_send(Message::EditStored(result));
            })
            .detach();
        cx.notify();
    }

    fn update_exported_subtitle(&mut self, document: Arc<Document>, cx: &mut Context<Self>) {
        if let Some(saved) = self.saved_subtitle.clone() {
            self.exporting = true;
            self.export_menu_open = false;
            let sender = self.sender.clone();
            cx.background_executor()
                .spawn(async move {
                    let result = saved.rewrite_subtitle(&document).map(Some);
                    let _ = sender.try_send(Message::Exported(result));
                })
                .detach();
        }
    }

    fn save_transcript(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let Some(document) = self.transcript.clone().filter(|_| self.can_import()) else {
            return;
        };
        self.exporting = true;
        self.export_menu_open = false;
        self.error = None;
        self.export_notice = None;
        let stem = sanitize_filename(self.document_title());
        let name = format!("{stem}.{}", format.extension());
        let directory = self
            .active_entry
            .as_ref()
            .map(|entry| entry.folder.clone())
            .filter(|path| path.is_dir())
            .or_else(|| crate::app_dirs::downloads_dir().filter(|path| path.is_dir()))
            .unwrap_or_else(std::env::temp_dir);
        let destination = cx.prompt_for_new_path(&directory, Some(&name));
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = async {
                    let Some(mut path) = destination.await?? else {
                        return Ok(None);
                    };
                    let append_extension = path.extension().is_none();
                    if append_extension {
                        path.set_extension(format.extension());
                    }
                    let format = ExportFormat::for_path(&path)
                        .ok_or_else(|| anyhow::anyhow!(Text::ExportExtension))?;
                    let replace = if append_extension {
                        subtitles::Replace::Never
                    } else {
                        subtitles::Replace::Confirmed
                    };
                    subtitles::save(path, &document, format, &replace).map(Some)
                }
                .await;
                let _ = sender.try_send(Message::Exported(result));
            })
            .detach();
        cx.notify();
    }

    fn update_anki_settings(
        &mut self,
        update: impl FnOnce(&mut anki::AnkiSettings),
        cx: &mut Context<Self>,
    ) {
        let mut next = self.anki_settings.clone();
        update(&mut next);
        if next == self.anki_settings {
            if self.anki_settings_save_failed {
                self.anki_settings_save_failed = false;
                cx.notify();
            }
            return;
        }
        if let Err(error) = next.save() {
            log::warn!(target: "Settings", "Failed to save Anki settings: {error}");
            self.anki_settings_save_failed = true;
            cx.notify();
            return;
        }
        self.anki_settings = next;
        self.anki_settings_save_failed = false;
        cx.notify();
    }

    fn commit_anki_deck_name(&mut self, cx: &mut Context<Self>) {
        let text = self.anki_deck_input.read(cx).text().trim().to_owned();
        let next_name = if text.is_empty() {
            anki::AnkiSettings::default().deck_name
        } else {
            text
        };
        self.anki_deck_input.update(cx, |input, cx| {
            if input.text() != next_name {
                input.edit_text(&next_name, cx);
            }
        });
        self.update_anki_settings(|settings| settings.deck_name = next_name, cx);
    }

    fn reset_anki_settings(&mut self, cx: &mut Context<Self>) {
        let defaults = anki::AnkiSettings::default();
        if let Err(error) = defaults.save() {
            log::warn!(target: "Settings", "Failed to reset Anki settings: {error}");
            self.anki_settings_save_failed = true;
            cx.notify();
            return;
        }
        self.anki_deck_input.update(cx, |input, cx| {
            input.edit_text(&defaults.deck_name, cx);
        });
        self.anki_settings = defaults;
        self.anki_settings_save_failed = false;
        cx.notify();
    }

    fn open_anki_export_modal(
        &mut self,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .anki_export_modal
            .as_ref()
            .is_some_and(|modal| modal.exporting)
        {
            return;
        }
        self.phrase_popover = None;
        self.ensure_dictionaries_loaded(cx);
        let has_current = self.transcript.is_some() && !self.shows_import_page();
        let default_scope = if has_current && !self.vocabulary.is_empty() {
            ui::AnkiExportScope::Current
        } else {
            ui::AnkiExportScope::Batch
        };
        let include_unsaved_current =
            has_current && self.active_entry.is_none() && !self.vocabulary.is_empty();
        let modal = ui::AnkiExportModal::new(
            default_scope,
            include_unsaved_current,
            return_focus,
            cx,
        );
        window.focus(&modal.focus, cx);
        self.anki_export_modal = Some(modal);

        self.anki_scan_request = self.anki_scan_request.wrapping_add(1);
        let request_id = self.anki_scan_request;
        let history = self.history.clone();
        let active = self
            .active_entry
            .as_ref()
            .map(|entry| (entry.folder.clone(), self.vocabulary.len()));
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let summaries = anki::scan_batch_summaries(
                    &history,
                    active.as_ref().map(|(folder, count)| (folder.as_path(), *count)),
                );
                let _ = sender.try_send(Message::AnkiBatchScanned(request_id, summaries));
            })
            .detach();
        cx.notify();
    }

    fn close_anki_export_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .anki_export_modal
            .as_ref()
            .is_some_and(|modal| modal.exporting)
        {
            return;
        }
        let return_focus = self
            .anki_export_modal
            .take()
            .and_then(|modal| modal.return_focus);
        if let Some(target) = return_focus {
            window.focus(&target, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn start_anki_export(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = &mut self.anki_export_modal else {
            return;
        };
        if modal.exporting {
            return;
        }

        let Some((scope, selected_folders, include_unsaved_current, summaries)) =
            self.anki_export_modal.as_ref().map(|modal| {
                (
                    modal.scope,
                    modal.selected_folders.clone(),
                    modal.include_unsaved_current,
                    modal.summaries.clone(),
                )
            })
        else {
            return;
        };

        let has_current = self.transcript.is_some() && !self.shows_import_page();
        let current_snapshot = if has_current
            && let Some(document) = &self.transcript
            && !self.vocabulary.is_empty()
        {
            Some(anki::CurrentTranscriptSnapshot {
                folder: self.active_entry.as_ref().map(|entry| entry.folder.clone()),
                title: self.document_title().to_owned(),
                created_at: self
                    .active_entry
                    .as_ref()
                    .map_or(Duration::ZERO, Entry::created_at),
                document: Arc::clone(document),
                lookups: self
                    .vocabulary
                    .iter()
                    .map(|card| card.lookup.clone())
                    .collect(),
            })
        } else {
            None
        };

        let (export_current, history_entries, suggested_stem) = match scope {
            ui::AnkiExportScope::Current => {
                let history_entries = if current_snapshot.is_some() {
                    self.active_entry.clone().into_iter().collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                (current_snapshot, history_entries, self.document_title().to_owned())
            }
            ui::AnkiExportScope::Batch => {
                let entries = summaries
                    .into_iter()
                    .filter(|item| selected_folders.contains(&item.entry.folder))
                    .map(|item| item.entry)
                    .collect::<Vec<_>>();
                let current = if include_unsaved_current {
                    current_snapshot
                } else {
                    current_snapshot.filter(|snap| {
                        snap.folder
                            .as_ref()
                            .is_some_and(|folder| selected_folders.contains(folder))
                    })
                };
                let stem = self.anki_settings.effective_deck_name().to_owned();
                (current, entries, stem)
            }
        };

        let no_cards_message = self.locale.text(Text::AnkiNoCardsSelected).to_owned();
        if export_current.is_none() && history_entries.is_empty() {
            if let Some(modal) = &mut self.anki_export_modal {
                modal.error = Some(no_cards_message);
            }
            cx.notify();
            return;
        }

        if let Some(modal) = &mut self.anki_export_modal {
            modal.exporting = true;
            modal.error = None;
            modal.completed = None;
        }

        self.anki_export_request = self.anki_export_request.wrapping_add(1);
        let export_request_id = self.anki_export_request;
        let filename = format!("{}.apkg", sanitize_filename(&suggested_stem));
        let directory = crate::app_dirs::downloads_dir()
            .filter(|path| path.is_dir())
            .or_else(|| {
                self.active_entry
                    .as_ref()
                    .map(|entry| entry.folder.clone())
                    .filter(|path| path.is_dir())
            })
            .unwrap_or_else(std::env::temp_dir);
        let destination = cx.prompt_for_new_path(&directory, Some(&filename));
        let settings = self.anki_settings.clone();
        let language = self.dictionary_language;
        let indices = self.dictionary_indices.clone();
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = async {
                    let Some(mut path) = destination.await?? else {
                        return Ok(None);
                    };
                    let append_extension = path.extension().is_none();
                    if append_extension {
                        path.set_extension("apkg");
                    } else if !path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("apkg"))
                    {
                        anyhow::bail!(Text::AnkiExportExtension);
                    }
                    anki::export_apkg(anki::ExportRequest {
                        path,
                        replace_existing: !append_extension,
                        settings,
                        language,
                        loaded_indices: indices,
                        current: export_current,
                        history_entries,
                    })
                    .map(Some)
                }
                .await;
                let _ = sender.try_send(Message::AnkiExported(export_request_id, result));
            })
            .detach();
        cx.notify();
    }

    fn document_title(&self) -> &str {
        self.active_entry.as_ref().map_or_else(
            || {
                self.source
                    .as_ref()
                    .map_or(self.locale.text(Text::Transcript), |source| {
                        source.stem(self.locale)
                    })
            },
            Entry::title,
        )
    }

    fn has_video(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|audio| audio.video.is_some())
    }

    fn is_overlay_video(&self) -> bool {
        self.has_video() && self.video_size.is_overlay()
    }

    fn is_fullscreen_video(&self) -> bool {
        !self.shows_import_page() && self.has_video() && self.video_size == VideoSize::Large
    }

    fn set_video_size(
        &mut self,
        size: VideoSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.video_size == size {
            return;
        }
        let previous = self.video_size;
        if size == VideoSize::Large {
            self.video_size_before_fullscreen = previous;
            self.export_menu_open = false;
            self.history_menu = None;
        } else {
            self.video_size_before_fullscreen = size;
            persist_video_size(size);
        }
        self.speed_menu_open = false;
        self.speed_slider_dragging = false;
        self.video_size = size;
        let returning_to_transcript = previous.is_overlay() && !size.is_overlay();
        self.dismiss_video_layout_overlays(window, cx);
        if returning_to_transcript
            && self.follow
            && let Some((row, _)) = self.active_word
        {
            self.list.scroll_to_reveal_item(row);
        }
        if size == VideoSize::Large {
            self.enter_window_fullscreen(window);
        } else {
            self.exit_window_fullscreen(window);
        }
        if previous == VideoSize::Large || size == VideoSize::Large {
            window.focus(&self.focus, cx);
        }
        self.sync_video_quality(cx);
        cx.notify();
    }

    fn exit_fullscreen_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.video_size == VideoSize::Large {
            let target = match self.video_size_before_fullscreen {
                VideoSize::Large => VideoSize::Small,
                other => other,
            };
            self.set_video_size(target, window, cx);
        } else if self.video_fullscreen_window {
            self.exit_window_fullscreen(window);
            cx.notify();
        }
    }

    fn enter_window_fullscreen(&mut self, window: &Window) {
        if !self.video_fullscreen_window && !window.is_fullscreen() {
            self.video_fullscreen_window = true;
            window.toggle_fullscreen();
        }
    }

    fn exit_window_fullscreen(&mut self, window: &Window) {
        if self.video_fullscreen_window {
            // GPUI's Windows toggle_fullscreen runs asynchronously on the main executor;
            // tracking ownership avoids missing a rapid Enter+Esc transition.
            self.video_fullscreen_window = false;
            window.toggle_fullscreen();
        }
    }

    fn dismiss_video_layout_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.word_menu = None;
        self.word_gesture = None;
        self.phrase_popover = None;
        if self.editing_word.is_some() && !self.saving_document {
            self.cancel_word_edit(window, cx);
        }
    }

    fn sync_video_quality(&mut self, cx: &mut Context<Self>) {
        if !self.has_video()
            || self
                .video_decoder
                .as_ref()
                .is_some_and(|decoder| decoder.quality() == self.video_size.quality())
        {
            return;
        }
        let at = self
            .playback_duration()
            .filter(|duration| !duration.is_zero())
            .map_or(self.position, |duration| {
                self.position
                    .min(duration.saturating_sub(Duration::from_millis(100)))
            });
        self.switch_video_quality(at, cx);
    }

    fn set_playback_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
        let snapped = snap_playback_speed(speed);
        if (snapped - self.playback_speed).abs() < 1e-4 {
            return;
        }
        self.playback_speed = snapped;
        if let Some(player) = &mut self.player {
            player.set_speed(snapped);
        }
        cx.notify();
    }

    fn step_playback_speed(&mut self, delta_steps: i32, cx: &mut Context<Self>) {
        let current_steps = (self.playback_speed / PLAYBACK_SPEED_STEP).round() as i32;
        let next = (current_steps + delta_steps) as f32 * PLAYBACK_SPEED_STEP;
        self.set_playback_speed(next, cx);
    }

    fn close_speed_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.speed_menu_open {
            return;
        }
        self.speed_menu_open = false;
        self.speed_slider_dragging = false;
        window.focus(&self.speed_button_focus, cx);
        cx.notify();
    }

    fn inline_video_size(&self, content_width: f32, window: &Window) -> Size<Pixels> {
        compute_small_video_size(
            f32::from(window.viewport_size().height),
            content_width,
            self.terminal,
        )
    }
}

pub(super) fn snap_playback_speed(raw: f32) -> f32 {
    if !raw.is_finite() {
        return 1.0;
    }
    let clamped = raw.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED);
    let steps = (clamped / PLAYBACK_SPEED_STEP).round();
    (steps * PLAYBACK_SPEED_STEP).clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
}

fn compute_small_video_size(
    viewport_height: f32,
    content_width: f32,
    terminal_open: bool,
) -> Size<Pixels> {
    let terminal = if terminal_open {
        TERMINAL_PANEL_HEIGHT
    } else {
        0.
    };
    let available_height = (viewport_height - DOCUMENT_CHROME_HEIGHT - terminal).max(200.);
    let max_with_transcript = (available_height - MIN_TRANSCRIPT_HEIGHT).max(MIN_VIDEO_HEIGHT);
    let desired_height = available_height * SMALL_VIDEO_RATIO;
    let aspect_max_height = (content_width / VIDEO_ASPECT_RATIO).max(MIN_VIDEO_HEIGHT);
    let height = desired_height
        .min(max_with_transcript)
        .min(aspect_max_height)
        .max(MIN_VIDEO_HEIGHT);
    let width = (height * VIDEO_ASPECT_RATIO).min(content_width);
    size(px(width.round()), px(height.round()))
}

#[derive(Clone, Copy)]
struct ActivityState {
    playing: bool,
    waiting_for_video_frame: bool,
    recognizing: bool,
}

impl ActivityState {
    fn tick_interval(self) -> Option<Duration> {
        if self.playing || self.waiting_for_video_frame {
            Some(MEDIA_TICK_INTERVAL)
        } else if self.recognizing {
            Some(TRANSCRIPTION_TICK_INTERVAL)
        } else {
            None
        }
    }
}

fn is_windows_reserved_device_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name).trim_end();
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_filename(raw: &str) -> String {
    const MAX_STEM_CHARS: usize = 160;
    let cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_control()
                || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed: String = cleaned
        .trim()
        .trim_matches('.')
        .chars()
        .take(MAX_STEM_CHARS)
        .collect();
    let trimmed = trimmed.trim().trim_matches('.');
    if trimmed.is_empty() {
        "ListenFolio".to_owned()
    } else if is_windows_reserved_device_name(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

fn load_video_size() -> VideoSize {
    let saved = crate::app_dirs::config_dir()
        .and_then(|dir| std::fs::read_to_string(dir.join("video_size")));
    match saved {
        Ok(raw) => VideoSize::from_config(&raw).unwrap_or_default(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => VideoSize::default(),
        Err(error) => {
            log::warn!(target: "Theme", "Failed to read video size preference: {error}");
            VideoSize::default()
        }
    }
}

fn persist_video_size(size: VideoSize) {
    let Some(value) = size.as_config() else {
        return;
    };
    if let Err(error) = crate::app_dirs::write_config("video_size", value) {
        log::warn!(target: "Theme", "Failed to save video size preference: {error}");
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        diagnostics::set_notifier(None);
        self.video_decoder = None;
        if let Some(job) = &self.transcribing {
            job.control.cancel();
        }
    }
}

fn release_media_before_audio_swap<P, V>(
    player: &mut Option<P>,
    video_decoder: &mut Option<V>,
    playing: &mut bool,
    position: Duration,
    audio: &mut Option<Arc<import::Audio>>,
    archived: import::Audio,
) -> (Option<Arc<import::Audio>>, Option<Duration>, bool) {
    let resume_at = (*playing).then_some(position);
    let had_video = video_decoder.is_some();
    *player = None;
    *video_decoder = None;
    *playing = false;
    let previous_audio = audio.replace(Arc::new(archived));
    (previous_audio, resume_at, had_video)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_saved_video_size_presets() {
        assert_eq!(VideoSize::from_config("small\n"), Some(VideoSize::Small));
        assert_eq!(VideoSize::from_config("medium"), Some(VideoSize::Medium));
        assert_eq!(VideoSize::from_config("large "), Some(VideoSize::Medium));
        assert_eq!(VideoSize::from_config("invalid"), None);
        assert_eq!(VideoSize::Small.as_config(), Some("small"));
        assert_eq!(VideoSize::Medium.as_config(), Some("medium"));
        assert_eq!(VideoSize::Large.as_config(), None);
    }

    #[test]
    fn snaps_and_clamps_playback_speed_to_five_hundredth_steps() {
        assert!((snap_playback_speed(0.1) - MIN_PLAYBACK_SPEED).abs() < 1e-6);
        assert!((snap_playback_speed(5.0) - MAX_PLAYBACK_SPEED).abs() < 1e-6);
        assert!((snap_playback_speed(f32::NAN) - 1.0).abs() < 1e-6);
        assert!((snap_playback_speed(1.23) - 1.25).abs() < 1e-6);
        assert!((snap_playback_speed(1.02) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn small_video_occupies_forty_percent_of_transcript_height() {
        let default_window = compute_small_video_size(780., 800., false);
        assert_eq!(default_window.height, px(219.));
        assert_eq!(default_window.width, px(390.));

        let full_hd = compute_small_video_size(1040., 1200., false);
        assert_eq!(full_hd.height, px(323.));
        assert_eq!(full_hd.width, px(575.));

        let narrow = compute_small_video_size(1040., 300., false);
        assert_eq!(narrow.width, px(300.));
        assert_eq!(narrow.height, px(169.));
    }

    #[test]
    fn active_tick_interval_is_none_when_idle_and_selects_active_cadence() {
        let idle = ActivityState {
            playing: false,
            waiting_for_video_frame: false,
            recognizing: false,
        };
        assert_eq!(idle.tick_interval(), None);
        assert_eq!(
            ActivityState {
                recognizing: true,
                ..idle
            }
            .tick_interval(),
            Some(TRANSCRIPTION_TICK_INTERVAL)
        );
        assert_eq!(
            ActivityState {
                playing: true,
                ..idle
            }
            .tick_interval(),
            Some(MEDIA_TICK_INTERVAL)
        );
        assert_eq!(
            ActivityState {
                waiting_for_video_frame: true,
                ..idle
            }
            .tick_interval(),
            Some(MEDIA_TICK_INTERVAL)
        );
        assert_eq!(
            ActivityState {
                playing: true,
                recognizing: true,
                ..idle
            }
            .tick_interval(),
            Some(MEDIA_TICK_INTERVAL)
        );
    }

    #[test]
    fn release_media_before_audio_swap_closes_player_handle_so_temp_dir_cleans_up() {
        let temp = tempfile::tempdir().unwrap();
        let temp_path = temp.path().to_path_buf();
        let temp_audio_path = temp_path.join("audio.mp3");
        std::fs::write(&temp_audio_path, b"mp3").unwrap();

        let archive_dir = tempfile::tempdir().unwrap();
        let archived_audio_path = archive_dir.path().join("audio.mp3");
        std::fs::write(&archived_audio_path, b"mp3").unwrap();

        let mut player = Some(std::fs::File::open(&temp_audio_path).unwrap());
        let mut video_decoder = Some(());
        let mut playing = true;
        let mut audio = Some(Arc::new(import::Audio::from_temp_dir(temp_audio_path, temp)));

        let (previous, resume_at, had_video) = release_media_before_audio_swap(
            &mut player,
            &mut video_decoder,
            &mut playing,
            Duration::from_secs(12),
            &mut audio,
            import::Audio::from_path(archived_audio_path.clone()),
        );

        assert!(player.is_none());
        assert!(video_decoder.is_none());
        assert!(!playing);
        assert_eq!(resume_at, Some(Duration::from_secs(12)));
        assert!(had_video);
        assert_eq!(audio.as_ref().unwrap().path, archived_audio_path);

        drop(previous);
        assert!(!temp_path.exists());
    }

    #[test]
    fn sanitize_filename_strips_illegal_control_chars_and_prefixes_reserved_names() {
        assert_eq!(
            sanitize_filename("How to: Rust? | Part 1/2\0"),
            "How to_ Rust_ _ Part 1_2_"
        );
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("nul.backup"), "_nul.backup");
        assert_eq!(sanitize_filename("..."), "ListenFolio");
        let long = "語".repeat(200);
        assert_eq!(sanitize_filename(&long).chars().count(), 160);
    }

    #[test]
    fn transcription_eta_resets_on_gpu_fallback() {
        let start = Instant::now();
        let mut job = Transcription {
            control: Arc::new(TranscriptionControl::default()),
            phase: TranscriptionPhase::LoadingModel,
            progress: 0,
            using_gpu: true,
            eta: None,
        };

        job.begin_recognizing(start);
        assert!(job.update_progress(5, start + Duration::from_secs(2)));
        assert_eq!(job.recognizing_eta(), None);
        assert!(job.update_progress(15, start + Duration::from_secs(12)));
        assert_eq!(job.recognizing_eta(), Some(FuzzyEta::Minutes(1)));

        job.fallback_to_cpu();
        assert!(!job.using_gpu);
        assert!(matches!(job.phase, TranscriptionPhase::LoadingModel));
        assert_eq!(job.progress, 0);
        assert_eq!(job.recognizing_eta(), None);

        let retry_start = start + Duration::from_secs(20);
        job.begin_recognizing(retry_start);
        assert!(job.update_progress(4, retry_start + Duration::from_secs(2)));
        assert_eq!(job.recognizing_eta(), None);
        assert!(job.update_progress(10, retry_start + Duration::from_secs(14)));
        assert_eq!(job.recognizing_eta(), Some(FuzzyEta::Minutes(3)));
    }

    #[test]
    fn phrase_popover_updates_hover_and_syncs_anchor_beyond_threshold() {
        let mut popover = PhrasePopover {
            card_position: (1, 2),
            anchor: gpui::point(px(200.), px(140.)),
            line_height: px(26.),
            hovered_span: None,
        };
        let span = document::WordSpan {
            row: 1,
            start_column: 2,
            end_column: 3,
        };

        assert!(!popover.set_hover(None));
        assert!(popover.set_hover(Some(span)));
        assert!(!popover.set_hover(Some(span)));
        assert_eq!(popover.hovered_span, Some(span));
        assert!(popover.set_hover(None));
        assert_eq!(popover.hovered_span, None);

        assert!(!popover.sync_anchor((1, 2), gpui::point(px(201.), px(140.5)), px(26.5)));
        assert!(!popover.sync_anchor((1, 3), gpui::point(px(300.), px(240.)), px(28.)));
        assert!(popover.sync_anchor((1, 2), gpui::point(px(220.), px(140.)), px(26.)));
        assert_eq!(popover.anchor, gpui::point(px(220.), px(140.)));
        assert!(popover.sync_anchor((1, 2), gpui::point(px(220.), px(140.)), px(28.)));
        assert_eq!(popover.line_height, px(28.));
    }
}
