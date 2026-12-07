use super::{
    DownloadProgress, button, download_progress, error_banner, format_mb, format_mb_pair,
    outline_button, timestamp,
};
use crate::{
    app::{
        Cuda, LoadedPreview, Model, Transcription, TranscriptionPhase, UrlPreview, Workspace,
        theme::Palette,
    },
    i18n::{Locale, Text},
    import::{Preparation, RemoteStream, Tool},
};
use gpui::{prelude::*, *};
use std::{sync::Arc, time::Duration};

impl Workspace {
    pub(super) fn import_page(&self, cx: &Context<Self>) -> Div {
        let title = if self.source.is_some() {
            self.locale.text(Text::MediaTranscription)
        } else {
            self.locale.text(Text::NewTranscript)
        };

        let needs_model = !matches!(self.model, Model::Ready(_) | Model::Checking);

        div().flex_1().min_h_0().child(
            div()
                .id("import-page")
                .size_full()
                .overflow_y_scroll()
                .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| {
                    view.accept_paths(paths.paths(), cx);
                }))
                .child(
                    page_width()
                        .pt(px(50.))
                        .pb_8()
                        .child(
                            div()
                                .text_size(px(36.))
                                .font_weight(FontWeight::BOLD)
                                .child(title),
                        )
                        .child(match &self.url_preview {
                            Some(preview) => self.url_preview_panel(preview, cx).into_any_element(),
                            None => self.drop_zone(cx).into_any_element(),
                        })
                        .when(self.source.is_some() && needs_model, |page| {
                            page.when_some(
                                self.model_download_button("import-model-download", cx),
                                |page, button| page.child(div().mt_3().flex().child(button)),
                            )
                        })
                        .when(self.transcribing.is_none() && self.url_preview.is_none(), |page| {
                            page.child(self.url_bar(cx))
                        })
                        .when_some(self.error, |page, error| {
                            page.child(self.import_error_banner(error, cx))
                        }),
                ),
        )
    }

    fn import_error_banner(&self, error: Text, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        let download_action = match error {
            Text::FfmpegMissing => {
                self.tool_download_button(Tool::Ffmpeg, "import-download-ffmpeg", cx)
            }
            Text::YtDlpMissing => {
                self.tool_download_button(Tool::YtDlp, "import-download-yt-dlp", cx)
            }
            Text::QuickJsMissing => {
                self.tool_download_button(Tool::QuickJs, "import-download-quickjs", cx)
            }
            _ => None,
        };
        error_banner(palette, self.locale.text(error)).when_some(download_action, |banner, action| {
            banner.child(div().mt_2().flex().child(action))
        })
    }

    fn url_preview_panel(&self, preview: &UrlPreview, cx: &Context<Self>) -> Div {
        match preview {
            UrlPreview::Loading { source, .. } => self.url_preview_loading(source, cx),
            UrlPreview::Ready(loaded) => self.url_preview_card(loaded, cx),
        }
    }

    fn url_preview_loading(&self, source: &crate::import::Source, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        div()
            .mt_7()
            .min_h(rems(18.))
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .p_5()
            .rounded_xl()
            .border_1()
            .border_color(rgb(palette.outline))
            .bg(rgb(palette.panel))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.locale.text(Text::LoadingPreview)),
            )
            .child(
                div()
                    .mt_2()
                    .text_color(rgb(palette.muted))
                    .child(source.name(self.locale)),
            )
            .child(
                div()
                    .mt_3()
                    .w(px(320.))
                    .max_w(relative(1.))
                    .child(download_progress(palette, DownloadProgress::Indeterminate)),
            )
            .child(
                div()
                    .mt_1()
                    .text_size(px(12.))
                    .text_color(rgb(palette.muted))
                    .child(self.locale.text(Text::LoadingPreviewDetail)),
            )
            .child(
                outline_button(palette, "cancel-url-preview", self.locale.text(Text::Cancel))
                    .mt_3()
                    .on_click(cx.listener(|view, _, _, cx| view.cancel_url_preview(cx))),
            )
    }

    fn url_preview_card(&self, loaded: &LoadedPreview, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        let Some(item) = loaded.current_item() else {
            return div();
        };
        let thumbnail = loaded
            .thumbnails
            .get(loaded.selected_item)
            .and_then(|thumb| thumb.as_ref());
        let source_label = loaded.preview.source.label(self.locale);

        div()
            .mt_7()
            .p_5()
            .rounded_xl()
            .border_1()
            .border_color(rgb(palette.outline))
            .bg(rgb(palette.panel))
            .flex()
            .flex_col()
            .gap_4()
            .child(self.preview_header(palette, source_label, item, thumbnail))
            .when(loaded.preview.items.len() > 1, |card| {
                card.child(div().h(px(1.)).bg(rgb(palette.line)))
                    .child(self.preview_video_picker(palette, loaded, cx))
            })
            .child(div().h(px(1.)).bg(rgb(palette.line)))
            .child(self.preview_subtitle_section(palette, loaded, item, cx))
            .child(self.preview_actions(palette, cx))
    }

    fn preview_header(
        &self,
        palette: Palette,
        source_label: &'static str,
        item: &crate::import::PreviewItem,
        thumbnail: Option<&Arc<Image>>,
    ) -> Div {
        div()
            .flex()
            .items_start()
            .flex_wrap()
            .gap_4()
            .child(preview_thumbnail_box(
                palette,
                thumbnail,
                item.duration,
                ThumbnailSize {
                    width: 240.,
                    height: 135.,
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(preview_tag(palette, source_label))
                            .when_some(item.detected_language.as_deref(), |row, lang| {
                                row.child(preview_tag(
                                    palette,
                                    self.locale.with_value(Text::PreviewDetectedLanguage, lang),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(palette.muted))
                            .child(self.locale.text(Text::PreviewTitleLabel)),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(palette.outline))
                            .bg(rgb(palette.surface))
                            .child(self.preview_title_input.clone()),
                    ),
            )
    }

    fn preview_video_picker(
        &self,
        palette: Palette,
        loaded: &LoadedPreview,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.muted))
                    .child(self.locale.text(Text::PreviewSelectVideo)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(loaded.preview.items.iter().enumerate().map(|(idx, item)| {
                        let selected = idx == loaded.selected_item;
                        let thumb = loaded.thumbnails.get(idx).and_then(|t| t.as_ref());
                        let label = match item.duration {
                            Some(duration) => format!("#{} · {}", item.index, timestamp(duration)),
                            None => format!("#{}", item.index),
                        };
                        div()
                            .id(SharedString::from(format!("preview-video-{idx}")))
                            .p_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(if selected {
                                palette.ink
                            } else {
                                palette.line
                            }))
                            .bg(rgb(if selected {
                                palette.highlight
                            } else {
                                palette.surface
                            }))
                            .cursor_default()
                            .tab_index(0)
                            .focus(move |style| style.border_color(rgb(palette.ink)))
                            .hover(move |style| style.bg(rgb(palette.hover)))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.select_preview_item(idx, cx);
                            }))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(preview_thumbnail_box(
                                palette,
                                thumb,
                                None,
                                ThumbnailSize {
                                    width: 112.,
                                    height: 63.,
                                },
                            ))
                            .child(
                                div()
                                    .px_1()
                                    .text_size(px(11.))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if selected {
                                        palette.ink
                                    } else {
                                        palette.muted
                                    }))
                                    .child(label),
                            )
                    })),
            )
    }

    fn preview_subtitle_section(
        &self,
        palette: Palette,
        loaded: &LoadedPreview,
        item: &crate::import::PreviewItem,
        cx: &Context<Self>,
    ) -> Div {
        if item.subtitles.is_empty() {
            return div()
                .text_size(px(12.5))
                .text_color(rgb(palette.muted))
                .child(self.locale.text(Text::PreviewNoOriginalSubtitles));
        }

        let single_track_label = (item.subtitles.len() == 1)
            .then(|| item.subtitles[0].display_label());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.muted))
                    .child(self.locale.text(Text::PreviewSubtitleSection)),
            )
            .child(
                preview_option_row(
                    palette,
                    PreviewOption {
                        id: "preview-mode-source-subtitles",
                        selected: loaded.use_source_subtitles,
                        title: self.locale.text(Text::PreviewUseSourceSubtitles),
                        hint: self.locale.text(Text::PreviewUseSourceSubtitlesHint),
                        badge: single_track_label,
                    },
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.set_preview_use_subtitles(true, cx);
                })),
            )
            .when(loaded.use_source_subtitles && item.subtitles.len() > 1, |section| {
                section.child(
                    div()
                        .pl_6()
                        .flex()
                        .flex_wrap()
                        .gap_1p5()
                        .children(item.subtitles.iter().enumerate().map(|(idx, track)| {
                            let active = loaded.selected_subtitle == Some(idx);
                            div()
                                .id(SharedString::from(format!("preview-sub-track-{idx}")))
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(if active {
                                    palette.ink
                                } else {
                                    palette.outline
                                }))
                                .bg(rgb(if active {
                                    palette.highlight
                                } else {
                                    palette.surface
                                }))
                                .text_size(px(12.))
                                .text_color(rgb(palette.ink))
                                .cursor_default()
                                .tab_index(0)
                                .focus(move |style| style.border_color(rgb(palette.ink)))
                                .hover(move |style| style.bg(rgb(palette.hover)))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.select_preview_subtitle(idx, cx);
                                }))
                                .child(track.display_label())
                        })),
                )
            })
            .child(
                preview_option_row(
                    palette,
                    PreviewOption {
                        id: "preview-mode-whisper-only",
                        selected: !loaded.use_source_subtitles,
                        title: self.locale.text(Text::PreviewUseWhisperOnly),
                        hint: self.locale.text(Text::PreviewUseWhisperOnlyHint),
                        badge: None,
                    },
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.set_preview_use_subtitles(false, cx);
                })),
            )
    }

    fn preview_actions(&self, palette: Palette, cx: &Context<Self>) -> Div {
        div()
            .pt_1()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(
                outline_button(palette, "change-preview-url", self.locale.text(Text::ChangeUrl))
                    .tab_index(0)
                    .on_click(cx.listener(|view, _, _, cx| view.cancel_url_preview(cx))),
            )
            .child(
                button(
                    palette,
                    "start-preview-transcription",
                    self.locale.text(Text::StartTranscription),
                    true,
                )
                .tab_index(0)
                .on_click(cx.listener(|view, _, _, cx| view.confirm_url_preview(cx))),
            )
    }

    fn drop_zone(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.theme.palette();
        let zone = div()
            .id("import-zone")
            .mt_7()
            .min_h(rems(18.))
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .p_5()
            .rounded_xl()
            .border_1()
            .border_dashed()
            .border_color(rgb(palette.outline))
            .bg(rgb(palette.panel))
            .when(self.can_switch_history(), |zone| {
                zone.drag_over::<ExternalPaths>(move |style, _, _, _| {
                    style
                        .bg(rgb(palette.hover))
                        .border_color(rgb(palette.muted))
                })
            });

        match &self.transcribing {
            Some(job) => zone.child(self.transcription_progress(job, cx)),
            None => self.import_actions(zone, cx),
        }
    }

    fn transcription_progress(&self, job: &Transcription, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        let stopping = job.control.cancelled();
        let (message, progress_info) = if stopping {
            (self.locale.text(Text::StoppingTranscription), None)
        } else {
            let (title, bar, detail) =
                transcription_stage_display(self.locale, &job.phase, job.progress);
            (title, Some((bar, detail)))
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(message),
            )
            .child(
                div().mt_2().text_color(rgb(palette.muted)).child(
                    self.file_name()
                        .unwrap_or_else(|| self.locale.text(Text::MediaFile).into()),
                ),
            )
            .when_some(progress_info, |zone, (bar, detail)| {
                zone.child(
                    div()
                        .mt_3()
                        .w(px(320.))
                        .max_w(relative(1.))
                        .child(download_progress(palette, bar)),
                )
                .child(
                    div()
                        .mt_1()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .child(detail),
                )
            })
            .when(!stopping, |zone| {
                zone.child(
                    outline_button(
                        palette,
                        "stop-transcription",
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(9.)).bg(rgb(palette.danger)))
                            .child(self.locale.text(Text::StopTranscription)),
                    )
                    .mt_3()
                    .on_click(cx.listener(|view, _, _, cx| view.stop_transcription(cx))),
                )
            })
    }

    fn import_actions(&self, zone: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.theme.palette();
        let file = self.file_name();
        let (heading, note) = match file.as_deref() {
            Some(name) if self.stopped => (name, self.locale.text(Text::TranscriptionStopped)),
            Some(name) if self.error.is_some() => {
                (name, self.locale.text(Text::RetryOrChangeSource))
            }
            Some(name) if matches!(self.cuda, Cuda::Downloading(..)) => {
                (name, self.locale.text(Text::WaitingForAcceleration))
            }
            Some(name) => (name, self.locale.text(Text::WaitingForModel)),
            None => (
                self.locale.text(Text::DropMedia),
                self.locale.text(Text::SupportedMedia),
            ),
        };
        let icon = if file.is_some() {
            div()
                .text_color(rgb(palette.muted))
                .text_size(px(22.))
                .child("♫")
        } else {
            media_icons(palette)
        };
        let description = div()
            .w_full()
            .text_center()
            .child(
                div()
                    .when(file.is_some(), |title| title.mt_1().truncate())
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading.to_owned()),
            )
            .child(
                div()
                    .mt_1()
                    .text_size(px(13.))
                    .text_color(rgb(palette.muted))
                    .child(note),
            );
        zone.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .when(file.is_none(), |media| media.gap_3())
                .child(icon)
                .child(description),
        )
        .child(
            div()
                .mt_3()
                .when(file.is_none(), |row| row.mt_6())
                .w_full()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap_2()
                .child(
                    button(
                        palette,
                        "pick-media",
                        if file.is_some() {
                            self.locale.text(Text::ChangeFile)
                        } else {
                            self.locale.text(Text::ChooseFile)
                        },
                        file.is_none(),
                    )
                    .tab_index(0)
                    .tab_stop(self.can_switch_history())
                    .focus(move |style| style.border_2().border_color(rgb(palette.muted)))
                    .on_click(cx.listener(|view, _, window, cx| view.choose_file(window, cx))),
                )
                .when(
                    file.is_some()
                        && (self.error.is_some() || self.stopped)
                        && (self.audio.is_none() || matches!(self.model, Model::Ready(_))),
                    |row| {
                        row.child(
                            button(
                                palette,
                                "retry-transcription",
                                self.locale.text(Text::RetryTranscription),
                                true,
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.start_transcription(cx))),
                        )
                    },
                ),
        )
    }

    fn url_bar(&self, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        div()
            .flex_shrink_0()
            .mt_5()
            .child(
                div()
                    .mb_2()
                    .text_color(rgb(palette.muted))
                    .text_size(px(13.))
                    .child(self.locale.text(Text::OrUseUrl)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(palette.outline))
                            .child(self.url_input.clone()),
                    )
                    .child(
                        button(
                            palette,
                            "submit-url",
                            self.locale.text(Text::ImportUrl),
                            true,
                        )
                        .when(self.can_switch_history(), |button| {
                            button.on_click(cx.listener(|view, _, _, cx| view.accept_url(cx)))
                        })
                        .when(!self.can_switch_history(), |button| {
                            button.opacity(0.5).cursor_default()
                        }),
                    ),
            )
            .when_some(self.url_error.as_ref(), |bar, error| {
                bar.child(error_banner(palette, self.locale.text(*error)))
            })
    }
}

#[derive(Clone, Copy)]
struct ThumbnailSize {
    width: f32,
    height: f32,
}

struct PreviewOption {
    id: &'static str,
    selected: bool,
    title: &'static str,
    hint: &'static str,
    badge: Option<String>,
}

fn preview_thumbnail_box(
    palette: Palette,
    thumbnail: Option<&Arc<Image>>,
    duration: Option<Duration>,
    size: ThumbnailSize,
) -> Div {
    div()
        .relative()
        .w(px(size.width))
        .h(px(size.height))
        .flex_shrink_0()
        .rounded_lg()
        .overflow_hidden()
        .border_1()
        .border_color(rgb(palette.line))
        .bg(rgb(palette.surface))
        .flex()
        .items_center()
        .justify_center()
        .child(match thumbnail {
            Some(image) => img(Arc::clone(image))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div()
                .text_size(px(22.))
                .text_color(rgb(palette.muted))
                .child("▶")
                .into_any_element(),
        })
        .when_some(duration, |box_div, duration| {
            box_div.child(
                div()
                    .absolute()
                    .right(px(6.))
                    .bottom(px(6.))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(Hsla::black().opacity(0.75))
                    .text_color(gpui::white())
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(timestamp(duration)),
            )
        })
}

fn preview_tag(palette: Palette, text: impl Into<SharedString>) -> Div {
    div()
        .px_2()
        .py(px(2.))
        .rounded(px(4.))
        .bg(rgb(palette.highlight))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.ink))
        .child(text.into())
}

fn preview_option_row(palette: Palette, option: PreviewOption) -> Stateful<Div> {
    let PreviewOption {
        id,
        selected,
        title,
        hint,
        badge,
    } = option;
    div()
        .id(id)
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(if selected {
            palette.outline
        } else {
            palette.line
        }))
        .bg(rgb(palette.surface))
        .cursor_default()
        .tab_index(0)
        .focus(move |style| style.border_color(rgb(palette.ink)))
        .hover(move |style| style.bg(rgb(palette.hover)))
        .flex()
        .items_start()
        .gap_2p5()
        .child(
            div()
                .mt(px(3.))
                .size(px(14.))
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(rgb(if selected {
                    palette.ink
                } else {
                    palette.outline
                }))
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |dot| {
                    dot.child(div().size(px(6.)).rounded_full().bg(rgb(palette.ink)))
                }),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.ink))
                                .child(title),
                        )
                        .when_some(badge, |row, label| row.child(preview_tag(palette, label))),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .whitespace_normal()
                        .child(hint),
                ),
        )
}

fn media_icons(palette: Palette) -> Div {
    let icon_tile = || {
        div()
            .flex()
            .items_center()
            .justify_center()
            .size_12()
            .rounded_lg()
            .bg(rgb(palette.highlight))
            .text_color(rgb(palette.ink))
    };

    div()
        .flex()
        .flex_shrink_0()
        .gap_2()
        .child(
            icon_tile().child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_7()
                    .h_5()
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(palette.ink))
                    .text_xs()
                    .child("▶"),
            ),
        )
        .child(
            icon_tile()
                .gap_0p5()
                .children([0.5, 0.75, 1.25, 0.75, 0.5].map(|height| {
                    div()
                        .w_0p5()
                        .h(rems(height))
                        .rounded_full()
                        .bg(rgb(palette.ink))
                })),
        )
}

fn transcription_stage_display(
    locale: Locale,
    phase: &TranscriptionPhase,
    progress: u8,
) -> (&'static str, DownloadProgress, String) {
    match *phase {
        TranscriptionPhase::PreparingAudio(Preparation::ResolvingVideo) => (
            locale.text(Text::ResolvingVideo),
            DownloadProgress::Indeterminate,
            locale.text(Text::ResolvingVideoDetail).into(),
        ),
        TranscriptionPhase::PreparingAudio(Preparation::Downloading { downloaded, total }) => {
            let (bar, detail) = download_transfer_display(locale, downloaded, total);
            (locale.text(Text::DownloadingAudio), bar, detail)
        }
        TranscriptionPhase::PreparingAudio(Preparation::DownloadingMedia {
            stream,
            downloaded,
            total,
        }) => {
            let title = match stream {
                RemoteStream::Media => Text::DownloadingVideo,
                RemoteStream::Video => Text::DownloadingVideoStream,
                RemoteStream::Audio => Text::DownloadingAudioStream,
            };
            let (bar, detail) = download_transfer_display(locale, downloaded, total);
            (locale.text(title), bar, detail)
        }
        TranscriptionPhase::PreparingAudio(Preparation::MergingVideo) => (
            locale.text(Text::MergingVideo),
            DownloadProgress::Indeterminate,
            locale.text(Text::MergingVideoDetail).into(),
        ),
        TranscriptionPhase::PreparingAudio(Preparation::Extracting { processed, total }) => {
            let (bar, detail) = match total.filter(|duration| !duration.is_zero()) {
                Some(total) => {
                    let ratio = (processed.as_secs_f32() / total.as_secs_f32()).clamp(0., 1.);
                    let detail = format!(
                        "{:.0}% · {} / {}",
                        ratio * 100.,
                        timestamp(processed.min(total)),
                        timestamp(total)
                    );
                    (DownloadProgress::Determinate(ratio), detail)
                }
                None if processed > Duration::ZERO => {
                    (DownloadProgress::Indeterminate, timestamp(processed))
                }
                None => (
                    DownloadProgress::Indeterminate,
                    locale.text(Text::ExtractingAudioDetail).into(),
                ),
            };
            (locale.text(Text::ExtractingAudio), bar, detail)
        }
        TranscriptionPhase::LoadingModel => (
            locale.text(Text::PreparingTranscription),
            DownloadProgress::Indeterminate,
            locale.text(Text::LoadingModelDetail).into(),
        ),
        TranscriptionPhase::Recognizing => (
            locale.text(Text::Transcribing),
            DownloadProgress::Determinate(f32::from(progress) / 100.),
            format!("{progress}%"),
        ),
    }
}

fn download_transfer_display(
    locale: Locale,
    downloaded: u64,
    total: Option<u64>,
) -> (DownloadProgress, String) {
    match total.filter(|&bytes| bytes > 0) {
        Some(total) => {
            let ratio = (downloaded as f32 / total as f32).clamp(0., 1.);
            let detail = format!(
                "{:.0}% · {}",
                ratio * 100.,
                format_mb_pair(downloaded, total)
            );
            (DownloadProgress::Determinate(ratio), detail)
        }
        None if downloaded > 0 => (DownloadProgress::Indeterminate, format_mb(downloaded)),
        None => (
            DownloadProgress::Indeterminate,
            locale.text(Text::ConnectingStream).into(),
        ),
    }
}

fn page_width() -> Div {
    div().w_full().max_w(rems(55.)).mx_auto().px_6()
}
