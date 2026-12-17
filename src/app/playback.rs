use super::{Workspace, motion, video};
use crate::{i18n::Text, import};
use gpui::{Context, Pixels, Size, Window, px, size};
use listenfolio_transcription::audio::{
    MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED, OutputSync, PLAYBACK_SPEED_STEP, Player, SwitchReason,
};
use std::{sync::Arc, time::Duration};

const DOCUMENT_CHROME_HEIGHT: f32 = 232.;
const TERMINAL_PANEL_HEIGHT: f32 = 194.;
const MIN_TRANSCRIPT_HEIGHT: f32 = 170.;
const MIN_VIDEO_HEIGHT: f32 = 120.;
const SMALL_VIDEO_RATIO: f32 = 0.40;
const VIDEO_ASPECT_RATIO: f32 = 16. / 9.;
pub(super) const VIDEO_FEEDBACK_DURATION: Duration = Duration::from_millis(420);

#[derive(Clone, Copy)]
pub(super) struct VideoPlaybackFeedback {
    pub(super) id: u64,
    pub(super) playing: bool,
    pub(super) animated: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum VideoSize {
    Hidden,
    #[default]
    Small,
    Medium,
    Large,
}

impl VideoSize {
    pub(super) const ALL: [Self; 4] = [Self::Hidden, Self::Small, Self::Medium, Self::Large];

    pub(super) const fn as_config(self) -> Option<&'static str> {
        match self {
            Self::Hidden => Some("hidden"),
            Self::Small => Some("small"),
            Self::Medium => Some("medium"),
            Self::Large => None,
        }
    }

    pub(super) fn from_config(raw: &str) -> Option<Self> {
        const LEGACY_OVERLAY_VIDEO_SIZE: &str = "large";
        match raw.trim() {
            "hidden" => Some(Self::Hidden),
            "small" => Some(Self::Small),
            "medium" | LEGACY_OVERLAY_VIDEO_SIZE => Some(Self::Medium),
            _ => None,
        }
    }

    pub(super) const fn shows_video(self) -> bool {
        !matches!(self, Self::Hidden)
    }

    pub(super) const fn is_overlay(self) -> bool {
        matches!(self, Self::Medium | Self::Large)
    }

    pub(super) const fn quality(self) -> Option<video::Quality> {
        match self {
            Self::Hidden => None,
            Self::Small => Some(video::Quality::Compact),
            Self::Medium => Some(video::Quality::Large),
            Self::Large => Some(video::Quality::Fullscreen),
        }
    }

    pub(super) const fn label(self) -> Text {
        match self {
            Self::Hidden => Text::VideoSizeHidden,
            Self::Small => Text::VideoSizeSmall,
            Self::Medium => Text::VideoSizeMedium,
            Self::Large => Text::VideoSizeLarge,
        }
    }

    pub(super) const fn tooltip(self) -> Text {
        match self {
            Self::Hidden => Text::VideoSizeHiddenTip,
            Self::Small => Text::VideoSizeSmallTip,
            Self::Medium => Text::VideoSizeMediumTip,
            Self::Large => Text::VideoSizeLargeTip,
        }
    }
}

pub(super) fn load_video_size() -> VideoSize {
    match crate::app_dirs::read_config("video_size") {
        Ok(Some(raw)) => VideoSize::from_config(&raw).unwrap_or_default(),
        Ok(None) => VideoSize::default(),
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

pub(super) fn snap_playback_speed(raw: f32) -> f32 {
    if !raw.is_finite() {
        return 1.0;
    }
    let clamped = raw.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED);
    let steps = (clamped / PLAYBACK_SPEED_STEP).round();
    (steps * PLAYBACK_SPEED_STEP).clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
}

pub(super) fn compute_small_video_size(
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

pub(super) fn release_media_before_audio_swap<P, V>(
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

pub(super) fn apply_output_sync<P>(
    outcome: OutputSync,
    player: &mut Option<P>,
    playing: &mut bool,
    position: &mut Duration,
    duration: Option<Duration>,
    playback_error: &mut Option<Text>,
    current_position: impl FnOnce(&P) -> Duration,
) -> bool {
    match outcome {
        OutputSync::Unchanged | OutputSync::Recovering => false,
        OutputSync::Switched { reason } => {
            match reason {
                SwitchReason::DefaultDeviceChanged => {
                    log::info!(
                        target: "Playback",
                        "Switched audio playback to the new default output device"
                    );
                }
                SwitchReason::StreamRecovered => {
                    log::info!(
                        target: "Playback",
                        "Recovered audio playback on the default output device"
                    );
                }
            }
            true
        }
        OutputSync::SwitchDeferred(error) => {
            log::warn!(
                target: "Playback",
                "Deferred switching to new default audio output device: {error:#}"
            );
            false
        }
        OutputSync::Lost(error) => {
            if let Some(failed) = player.take() {
                let pos = current_position(&failed);
                *position = duration.map_or(pos, |limit| pos.min(limit));
            }
            *playing = false;
            log::error!(target: "Playback", "{error:#}");
            *playback_error = Some(Text::PlaybackFailed);
            true
        }
    }
}

impl Workspace {
    fn drop_failed_player(&mut self) {
        let duration = self.playback_duration();
        if let Some(player) = self.player.take() {
            let pos = player.position();
            self.position = duration.map_or(pos, |limit| pos.min(limit));
        }
        self.playing = false;
    }

    pub(super) fn sync_playback_output(&mut self) -> bool {
        let Some(audio) = &self.audio else {
            return false;
        };
        let Some(player) = &mut self.player else {
            return false;
        };
        let outcome = player.sync_output(&audio.path);
        let duration = self.playback_duration();
        apply_output_sync(
            outcome,
            &mut self.player,
            &mut self.playing,
            &mut self.position,
            duration,
            &mut self.playback_error,
            Player::position,
        )
    }

    pub(super) fn pause_playback(&mut self, cx: &mut Context<Self>) {
        if self.player.is_some() {
            self.refresh_playhead();
            if self.player.as_ref().is_some_and(Player::stream_failed) {
                self.player = None;
            } else if let Some(player) = &mut self.player {
                player.pause();
            }
        }
        self.playing = false;
        self.sync_activity_timer(cx);
    }

    pub(super) fn play(&mut self, target: Option<Duration>, cx: &mut Context<Self>) {
        if self.history_media_in_use() {
            return;
        }
        let Some(audio) = &self.audio else {
            return;
        };
        self.video_feedback = None;
        let path = &audio.path;
        let show_video_feedback =
            target.is_none() && audio.video.is_some() && self.video_size.shows_video();
        let was_playing = self.playing;
        if target.is_none()
            && self.playing
            && self.player.as_ref().is_some_and(Player::stream_failed)
        {
            self.pause_playback(cx);
            cx.notify();
            return;
        }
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
            if self.player.as_ref().is_some_and(Player::stream_failed) {
                self.drop_failed_player();
            }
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

    pub(super) fn refresh_playhead(&mut self) -> bool {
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
            && !self.transcript_search.is_open()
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

    pub(super) fn playback_duration(&self) -> Option<Duration> {
        self.transcript
            .as_ref()
            .map(|doc| doc.transcript.duration)
            .or(self.media_duration)
    }

    pub(super) fn start_video(&mut self, at: Duration, cx: &mut Context<Self>) {
        self.clear_video_frame(cx);
        self.spawn_video_decoder(at, cx);
    }

    fn spawn_video_decoder(&mut self, at: Duration, cx: &mut Context<Self>) {
        self.video_decoder = None;
        self.video_error = None;
        if let Some(quality) = self.video_size.quality()
            && let Some(path) = self.audio.as_ref().and_then(|audio| audio.video.as_deref())
        {
            match video::Decoder::start(path, at, quality) {
                Ok(decoder) => self.video_decoder = Some(decoder),
                Err(error) => self.video_failed(&error),
            }
        }
        self.sync_activity_timer(cx);
    }

    pub(super) fn clear_video_frame(&mut self, cx: &mut Context<Self>) {
        if let Some(frame) = self.video_frame.take() {
            cx.drop_image(frame, None);
        }
    }

    pub(super) fn refresh_video(&mut self, cx: &mut Context<Self>) -> bool {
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

    pub(super) fn has_video(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|audio| audio.video.is_some())
    }

    pub(super) fn shows_video(&self) -> bool {
        self.has_video() && self.video_size.shows_video()
    }

    pub(super) fn is_overlay_video(&self) -> bool {
        self.has_video() && self.video_size.is_overlay()
    }

    pub(super) fn is_fullscreen_video(&self) -> bool {
        !self.shows_import_page() && self.has_video() && self.video_size == VideoSize::Large
    }

    pub(super) fn set_video_size(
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
            self.document_menu_open = false;
            self.history_menu = None;
            self.transcript_search.close();
        } else {
            self.video_size_before_fullscreen = size;
            persist_video_size(size);
        }
        self.speed_menu_open = false;
        self.speed_slider_dragging = false;
        self.video_size = size;
        let returning_to_transcript = previous.is_overlay() && !size.is_overlay();
        self.word_menu = None;
        self.word_gesture = None;
        self.phrase_popover = None;
        if self.editing_word.is_some() && !self.saving_document {
            self.cancel_word_edit(window, cx);
        }
        if returning_to_transcript
            && self.follow
            && let Some((row, _)) = self.active_word
        {
            self.list.scroll_to_reveal_item(row);
        }
        if size == VideoSize::Large {
            if !self.video_fullscreen_window && !window.is_fullscreen() {
                self.video_fullscreen_window = true;
                window.toggle_fullscreen();
            }
        } else {
            self.exit_window_fullscreen(window);
        }
        if previous == VideoSize::Large || size == VideoSize::Large {
            window.focus(&self.focus, cx);
        }
        self.sync_video_quality(cx);
        cx.notify();
    }

    pub(super) fn exit_fullscreen_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn exit_window_fullscreen(&mut self, window: &Window) {
        if self.video_fullscreen_window {
            // GPUI's Windows toggle_fullscreen runs asynchronously on the main executor;
            // tracking ownership avoids missing a rapid Enter+Esc transition.
            self.video_fullscreen_window = false;
            window.toggle_fullscreen();
        }
    }

    fn sync_video_quality(&mut self, cx: &mut Context<Self>) {
        if !self.has_video() {
            return;
        }
        let Some(quality) = self.video_size.quality() else {
            self.video_decoder = None;
            self.clear_video_frame(cx);
            self.video_error = None;
            self.video_feedback = None;
            self.sync_activity_timer(cx);
            return;
        };
        if self
            .video_decoder
            .as_ref()
            .is_some_and(|decoder| decoder.quality() == quality)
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
        self.spawn_video_decoder(at, cx);
    }

    pub(super) fn set_playback_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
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

    pub(super) fn step_playback_speed(&mut self, delta_steps: i32, cx: &mut Context<Self>) {
        let current_steps = (self.playback_speed / PLAYBACK_SPEED_STEP).round() as i32;
        let next = (current_steps + delta_steps) as f32 * PLAYBACK_SPEED_STEP;
        self.set_playback_speed(next, cx);
    }

    pub(super) fn close_speed_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.speed_menu_open {
            return;
        }
        self.speed_menu_open = false;
        self.speed_slider_dragging = false;
        window.focus(&self.speed_button_focus, cx);
        cx.notify();
    }

    pub(super) fn inline_video_size(&self, content_width: f32, window: &Window) -> Size<Pixels> {
        compute_small_video_size(
            f32::from(window.viewport_size().height),
            content_width,
            self.terminal,
        )
    }
}
