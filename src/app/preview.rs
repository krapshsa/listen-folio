use super::{Message, Workspace, history::Entry};
use crate::{
    i18n::{Locale, Text},
    import,
};
use gpui::{Context, FocusHandle, Image, ImageFormat, Window};
use listenfolio_transcription::transcript::{
    MediaMetadata, TranscriptionControl, TranscriptionHints,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct EditableHints {
    pub(super) original: TranscriptionHints,
    pub(super) current: TranscriptionHints,
}

impl EditableHints {
    pub(super) fn new(hints: TranscriptionHints) -> Self {
        Self {
            current: hints.clone(),
            original: hints,
        }
    }

    pub(super) fn remove_term(&mut self, index: usize) -> bool {
        if index < self.current.terms.len() {
            self.current.terms.remove(index);
            true
        } else {
            false
        }
    }

    pub(super) fn remove_phrase(&mut self, index: usize) -> bool {
        if index < self.current.phrases.len() {
            self.current.phrases.remove(index);
            true
        } else {
            false
        }
    }

    pub(super) fn reset(&mut self) -> bool {
        if self.current != self.original {
            self.current = self.original.clone();
            true
        } else {
            false
        }
    }

    pub(super) fn is_modified(&self) -> bool {
        self.current != self.original
    }

    pub(super) fn has_original(&self) -> bool {
        !self.original.is_empty()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.current.is_empty()
    }
}

pub(super) struct RetranscribeConfirmFocus {
    pub(super) trigger: FocusHandle,
    pub(super) cancel: FocusHandle,
    pub(super) confirm: FocusHandle,
}

impl RetranscribeConfirmFocus {
    pub(super) fn new(cx: &gpui::App) -> Self {
        Self {
            trigger: cx.focus_handle(),
            cancel: cx.focus_handle(),
            confirm: cx.focus_handle(),
        }
    }
}

fn take_retranscribe_confirm(confirming: &mut bool, vocabulary_sync_in_flight: bool) -> bool {
    if !*confirming || vocabulary_sync_in_flight {
        return false;
    }
    *confirming = false;
    true
}

pub(super) struct RetranscribePreview {
    pub(super) entry: Entry,
    pub(super) has_video: bool,
    pub(super) hints: EditableHints,
    pub(super) vocabulary_count: usize,
    pub(super) return_focus: FocusHandle,
    pub(super) confirming: bool,
}

pub(super) enum UrlPreview {
    Loading {
        source: import::Source,
        control: Arc<TranscriptionControl>,
    },
    Ready(Box<LoadedPreview>),
    LocalReady(LocalPreview),
    Mp3Ready(Mp3Preview),
    Retranscribe(Box<RetranscribePreview>),
}

pub(super) struct LocalPreview {
    pub(super) path: PathBuf,
    pub(super) format: import::Format,
    pub(super) duration: Option<Duration>,
    pub(super) default_title: String,
    pub(super) hints: EditableHints,
}

pub(super) struct Mp3Preview {
    pub(super) url: url::Url,
    pub(super) name: String,
    pub(super) hints: EditableHints,
}

pub(super) struct LoadedPreview {
    pub(super) preview: import::RemotePreview,
    pub(super) thumbnails: Vec<Option<Arc<Image>>>,
    pub(super) selected_item: usize,
    pub(super) use_source_subtitles: bool,
    pub(super) selected_subtitle: Option<usize>,
    pub(super) last_applied_title: String,
    pub(super) hints: EditableHints,
}

impl LoadedPreview {
    pub(super) fn from_remote(mut preview: import::RemotePreview) -> Self {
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
        let hints = EditableHints::new(
            preview
                .items
                .get(selected_item)
                .map(|item| item.hints.clone())
                .unwrap_or_default(),
        );
        Self {
            preview,
            thumbnails,
            selected_item,
            use_source_subtitles: has_subtitles,
            selected_subtitle: has_subtitles.then_some(0),
            last_applied_title,
            hints,
        }
    }

    pub(super) fn current_item(&self) -> Option<&import::PreviewItem> {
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

fn window_hwnd(window: &Window) -> usize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get() as usize,
        _ => 0,
    }
}

impl Workspace {
    pub(super) fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        self.picker_open = true;
        let sender = self.sender.clone();
        let owner = window_hwnd(window);
        let locale = self.locale;
        cx.background_executor()
            .spawn(async move {
                let _ = sender.try_send(Message::Picked(import::pick_media(owner, locale)));
            })
            .detach();
        cx.notify();
    }

    pub(super) fn accept_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if !self.shows_import_page() || !self.can_import() || self.is_retranscribe_mode() {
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
            .unwrap_or_else(|| self.locale.text(Text::MediaFile))
            .to_owned();
        let hints = EditableHints::new(TranscriptionHints::from_metadata(&MediaMetadata {
            title: Some(&default_title),
            filename: path.file_name().and_then(|name| name.to_str()),
            ..Default::default()
        }));
        self.preview_title_input
            .update(cx, |input, cx| input.edit_text(&default_title, cx));
        self.url_preview = Some(UrlPreview::LocalReady(LocalPreview {
            path: path.clone(),
            format,
            duration,
            default_title,
            hints,
        }));
        cx.notify();
    }

    pub(super) fn choose_context_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_import() || self.url_preview.is_none() {
            return;
        }
        self.picker_open = true;
        self.preview_context_error = None;
        let sender = self.sender.clone();
        let owner = window_hwnd(window);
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

    pub(super) fn toggle_preview_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview_context_open = !self.preview_context_open;
        if self.preview_context_open {
            self.preview_context_input
                .update(cx, |area, cx| area.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn clear_preview_context(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn import_error(&mut self, error: Text, cx: &mut Context<Self>) {
        log::warn!(target: "Import", "{error}");
        self.url_error = Some(error);
        cx.notify();
    }

    pub(super) fn accept_url(&mut self, cx: &mut Context<Self>) {
        if !self.shows_import_page() || !self.can_import() || self.is_retranscribe_mode() {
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
            .unwrap_or_else(|| self.locale.text(Text::MediaFile))
            .to_owned();
        let hints = EditableHints::new(TranscriptionHints::from_metadata(&MediaMetadata {
            title: Some(&default_title),
            filename: Some(&name),
            ..Default::default()
        }));
        self.preview_title_input
            .update(cx, |input, cx| input.edit_text(&default_title, cx));
        self.url_preview = Some(UrlPreview::Mp3Ready(Mp3Preview { url, name, hints }));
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

    pub(super) fn cancel_url_preview_inner(&mut self) {
        if let Some(UrlPreview::Loading { control, .. }) = self.url_preview.take() {
            control.cancel();
        }
        self.preview_request = self.preview_request.wrapping_add(1);
    }

    pub(super) fn cancel_url_preview(&mut self, cx: &mut Context<Self>) {
        self.cancel_url_preview_inner();
        self.error = None;
        self.save_errors.video_ocr = false;
        self.preview_context_open = false;
        self.preview_context_error = None;
        self.pending_user_context = None;
        self.preview_context_input
            .update(cx, |area, cx| area.clear(cx));
        cx.notify();
    }

    pub(super) fn is_retranscribe_preview_open(&self) -> bool {
        matches!(self.url_preview, Some(UrlPreview::Retranscribe(_)))
    }

    pub(in crate::app) fn is_retranscribe_confirming(&self) -> bool {
        matches!(
            &self.url_preview,
            Some(UrlPreview::Retranscribe(preview)) if preview.confirming
        )
    }

    pub(super) fn open_retranscribe(
        &mut self,
        entry: Entry,
        return_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage_history() {
            return;
        }
        self.export_menu_open = false;
        self.document_menu_open = false;
        self.history_menu = None;
        self.speed_menu_open = false;
        self.speed_slider_dragging = false;
        self.word_menu = None;
        self.word_gesture = None;
        self.phrase_popover = None;
        self.editing_word = None;
        self.history_rename = None;
        self.pause_playback(cx);

        let vocabulary_count = if self.is_active_history(&entry.folder) {
            self.vocabulary.len()
        } else {
            entry.load_vocabulary().map_or(0, |v| v.len())
        };
        let has_video = entry.has_video();
        let hints = EditableHints::new(entry.hints().clone());
        let user_context = entry.user_context().unwrap_or("");
        self.preview_context_input
            .update(cx, |area, cx| area.set_text(user_context, cx));
        self.preview_context_open = !user_context.trim().is_empty();
        if self.transcript.is_none() {
            self.source = None;
            self.audio = None;
        }
        self.preview_context_error = None;
        self.error = None;
        self.url_error = None;
        self.stopped = false;
        self.save_errors.video_ocr = false;
        self.cancel_url_preview_inner();
        self.url_preview = Some(UrlPreview::Retranscribe(Box::new(RetranscribePreview {
            entry,
            has_video,
            hints,
            vocabulary_count,
            return_focus,
            confirming: false,
        })));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn cancel_retranscribe(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.url_preview, Some(UrlPreview::Retranscribe(_))) {
            return;
        }
        let return_focus = match self.url_preview.take() {
            Some(UrlPreview::Retranscribe(preview)) => Some(preview.return_focus),
            _ => None,
        };
        self.error = None;
        self.url_error = None;
        self.stopped = false;
        self.save_errors.video_ocr = false;
        self.preview_context_open = false;
        self.preview_context_error = None;
        self.preview_context_input
            .update(cx, |area, cx| area.clear(cx));
        if let (Some(window), Some(focus)) = (window, return_focus) {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(super) fn request_retranscription(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage_history() || self.effective_selected_model().is_none() {
            return;
        }
        let Some(UrlPreview::Retranscribe(preview)) = &mut self.url_preview else {
            return;
        };
        if preview.vocabulary_count > 0 {
            preview.confirming = true;
            window.focus(&self.retranscribe_confirm_focus.cancel, cx);
            cx.notify();
        } else {
            self.begin_retranscription(cx);
        }
    }

    pub(super) fn cancel_retranscribe_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(UrlPreview::Retranscribe(preview)) = &mut self.url_preview
            && preview.confirming
        {
            preview.confirming = false;
            window.focus(&self.retranscribe_confirm_focus.trigger, cx);
            cx.notify();
        }
    }

    pub(super) fn accept_retranscribe_confirm(&mut self, cx: &mut Context<Self>) {
        let should_begin = match &mut self.url_preview {
            Some(UrlPreview::Retranscribe(preview)) => {
                take_retranscribe_confirm(&mut preview.confirming, self.vocabulary_sync.in_flight)
            }
            _ => false,
        };
        if should_begin {
            self.begin_retranscription(cx);
        }
    }

    pub(super) fn focus_next_retranscribe_confirm_action(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_retranscribe_confirm_action(window, &self.retranscribe_confirm_focus.cancel, cx);
    }

    pub(super) fn focus_previous_retranscribe_confirm_action(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_retranscribe_confirm_action(
            window,
            &self.retranscribe_confirm_focus.confirm,
            cx,
        );
    }

    fn focus_retranscribe_confirm_action(
        &self,
        window: &mut Window,
        fallback: &FocusHandle,
        cx: &mut Context<Self>,
    ) {
        let next = if self.retranscribe_confirm_focus.cancel.is_focused(window) {
            &self.retranscribe_confirm_focus.confirm
        } else if self.retranscribe_confirm_focus.confirm.is_focused(window) {
            &self.retranscribe_confirm_focus.cancel
        } else {
            fallback
        };
        window.focus(next, cx);
    }

    fn active_preview_hints_mut(&mut self) -> Option<&mut EditableHints> {
        match self.url_preview.as_mut()? {
            UrlPreview::Ready(loaded) => Some(&mut loaded.hints),
            UrlPreview::LocalReady(local) => Some(&mut local.hints),
            UrlPreview::Mp3Ready(mp3) => Some(&mut mp3.hints),
            UrlPreview::Retranscribe(retranscribe) => Some(&mut retranscribe.hints),
            UrlPreview::Loading { .. } => None,
        }
    }

    pub(super) fn remove_preview_hint_term(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(hints) = self.active_preview_hints_mut()
            && hints.remove_term(index)
        {
            cx.notify();
        }
    }

    pub(super) fn remove_preview_hint_phrase(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(hints) = self.active_preview_hints_mut()
            && hints.remove_phrase(index)
        {
            cx.notify();
        }
    }

    pub(super) fn reset_preview_hints(&mut self, cx: &mut Context<Self>) {
        if let Some(hints) = self.active_preview_hints_mut()
            && hints.reset()
        {
            cx.notify();
        }
    }

    pub(super) fn select_preview_item(&mut self, index: usize, cx: &mut Context<Self>) {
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
        loaded.hints = EditableHints::new(item.hints.clone());
        let edited_manually =
            self.preview_title_input.read(cx).text().trim() != loaded.last_applied_title.trim();
        if !edited_manually {
            let new_title = item.title.clone();
            self.preview_title_input
                .update(cx, |input, cx| input.edit_text(&new_title, cx));
            loaded.last_applied_title = new_title;
        }
        cx.notify();
    }

    pub(super) fn set_preview_use_subtitles(&mut self, use_subtitles: bool, cx: &mut Context<Self>) {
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

    pub(super) fn select_preview_subtitle(&mut self, index: usize, cx: &mut Context<Self>) {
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

    pub(super) fn confirm_url_preview(&mut self, cx: &mut Context<Self>) {
        if !self.can_import() || self.is_retranscribe_preview_open() {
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
                let hints = loaded
                    .hints
                    .has_original()
                    .then(|| Box::new(loaded.hints.current.clone()));
                let options = import::RemoteOptions {
                    title: Some(title),
                    subtitle_lang,
                    hints,
                };
                let source = loaded.preview.source.with_preview_options(item, options);
                self.accept_source(source, context_for_job, cx);
            }
            UrlPreview::LocalReady(local) => {
                let title = (!typed_title.is_empty()).then_some(typed_title);
                let hints = local
                    .hints
                    .is_modified()
                    .then(|| Box::new(local.hints.current));
                self.accept_source(
                    import::Source::Local {
                        path: local.path,
                        title,
                        hints,
                    },
                    user_context,
                    cx,
                );
            }
            UrlPreview::Mp3Ready(mp3) => {
                let title = (!typed_title.is_empty()).then_some(typed_title);
                let hints = mp3
                    .hints
                    .is_modified()
                    .then(|| Box::new(mp3.hints.current));
                self.accept_source(
                    import::Source::Mp3 {
                        url: mp3.url,
                        name: mp3.name,
                        title,
                        hints,
                    },
                    user_context,
                    cx,
                );
            }
            UrlPreview::Retranscribe(_) => {}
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
}

#[cfg(test)]
mod tests {
    use super::{EditableHints, take_retranscribe_confirm};
    use listenfolio_transcription::transcript::TranscriptionHints;

    #[test]
    fn take_retranscribe_confirm_clears_flag_only_when_idle() {
        let mut confirming = true;
        assert!(!take_retranscribe_confirm(&mut confirming, true));
        assert!(confirming);

        assert!(take_retranscribe_confirm(&mut confirming, false));
        assert!(!confirming);

        assert!(!take_retranscribe_confirm(&mut confirming, false));
    }

    #[test]
    fn editable_hints_removes_items_tracks_modification_and_resets() {
        let mut hints = EditableHints::new(TranscriptionHints {
            terms: vec!["Nvidia".into(), "Blackwell".into()],
            phrases: vec!["Live from New York".into()],
        });
        assert!(hints.has_original());
        assert!(!hints.is_modified());
        assert!(!hints.is_empty());

        assert!(hints.remove_term(0));
        assert!(hints.is_modified());
        assert_eq!(hints.current.terms, ["Blackwell"]);
        assert!(!hints.remove_term(5));

        assert!(hints.remove_phrase(0));
        assert!(hints.current.phrases.is_empty());
        assert!(hints.remove_term(0));
        assert!(hints.is_empty());
        assert!(hints.has_original());

        assert!(hints.reset());
        assert!(!hints.is_modified());
        assert_eq!(hints.current.terms, ["Nvidia", "Blackwell"]);
        assert_eq!(hints.current.phrases, ["Live from New York"]);
        assert!(!hints.reset());
    }
}
