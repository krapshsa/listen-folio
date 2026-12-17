use super::{
    DownloadProgress, button, checkbox_box, danger_button, download_progress, error_banner,
    format_mb, format_mb_pair, modal_backdrop, outline_button,
    sidebar::{SettingsTab, Tone},
    text_tooltip, timestamp,
};
use crate::{
    app::{
        EditableHints, GpuState, LoadedPreview, LocalPreview, Model, Mp3Preview,
        RetranscribePreview, Transcription, TranscriptionPhase, UrlPreview, Workspace,
        theme::Palette, transcription::FuzzyEta,
    },
    i18n::{Locale, Text},
    import::{Preparation, RemoteStream, Tool},
    model::ModelKind,
};
use gpui::{prelude::*, *};
use std::{sync::Arc, time::Duration};

impl Workspace {
    pub(super) fn import_page(&self, cx: &Context<Self>) -> Div {
        let title = if self.is_retranscribe_mode() {
            self.locale.text(Text::RetranscribeHeading)
        } else if self.source.is_some() {
            self.locale.text(Text::MediaTranscription)
        } else {
            self.locale.text(Text::NewTranscript)
        };

        let aggregate_model = self.aggregate_model_status();
        let needs_model = !matches!(aggregate_model, Model::Ready(_) | Model::Checking);
        let recommended = self
            .hardware
            .recommended_model(matches!(self.gpu, GpuState::Ready));

        div().flex_1().min_h_0().child(
            div()
                .id("import-page")
                .size_full()
                .overflow_y_scroll()
                .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| {
                    view.accept_paths(paths.paths(), cx);
                }))
                .child(
                    div()
                        .w_full()
                        .max_w(rems(55.))
                        .mx_auto()
                        .px_6()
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
                                self.model_download_button(recommended, "import-model-download", cx),
                                |page, button| page.child(div().mt_3().flex().child(button)),
                            )
                        })
                        .when(
                            self.transcribing.is_none()
                                && self.url_preview.is_none()
                                && self.saving_retranscription.is_none(),
                            |page| {
                                page.when_some(
                                    self.gpu_acceleration_notice(cx),
                                    |page, notice| page.child(div().mt_4().child(notice)),
                                )
                            },
                        )
                        .when(
                            self.transcribing.is_none()
                                && self.url_preview.is_none()
                                && self.saving_retranscription.is_none(),
                            |page| page.child(self.url_bar(cx)),
                        )
                        .when(self.url_preview.is_some(), |page| {
                            page.when_some(self.url_error, |page, error| {
                                page.child(
                                    div()
                                        .mt_3()
                                        .text_size(px(12.))
                                        .text_color(rgb(self.palette().danger))
                                        .child(self.locale.text(error)),
                                )
                            })
                        })
                        .when_some(self.error, |page, error| {
                            page.child(self.import_error_banner(error, cx))
                        }),
                ),
        )
    }

    fn import_error_banner(&self, error: Text, cx: &Context<Self>) -> Div {
        let palette = self.palette();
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
            UrlPreview::LocalReady(local) => self.local_preview_card(local, cx),
            UrlPreview::Mp3Ready(mp3) => self.mp3_preview_card(mp3, cx),
            UrlPreview::Retranscribe(retranscribe) => {
                self.retranscribe_preview_card(retranscribe, cx)
            }
        }
    }

    fn url_preview_loading(&self, source: &crate::import::Source, cx: &Context<Self>) -> Div {
        let palette = self.palette();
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
        let palette = self.palette();
        let Some(item) = loaded.current_item() else {
            return div();
        };
        let thumbnail = loaded
            .thumbnails
            .get(loaded.selected_item)
            .and_then(|thumb| thumb.as_ref());
        let source_label = loaded.preview.source.label(self.locale);
        let using_source_subtitles = loaded.use_source_subtitles && !item.subtitles.is_empty();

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
            .child(self.preview_model_section(
                palette,
                PreviewModelContext {
                    has_video: true,
                    using_source_subtitles,
                },
                cx,
            ))
            .child(div().h(px(1.)).bg(rgb(palette.line)))
            .child(self.preview_subtitle_section(palette, loaded, item, cx))
            .when(loaded.hints.has_original(), |card| {
                card.child(div().h(px(1.)).bg(rgb(palette.line)))
                    .child(self.preview_metadata_hints_section(
                        palette,
                        &loaded.hints,
                        using_source_subtitles,
                        cx,
                    ))
            })
            .child(div().h(px(1.)).bg(rgb(palette.line)))
            .child(self.preview_context_section(palette, using_source_subtitles, cx))
            .when_some(
                self.gpu_acceleration_notice(cx),
                |card, notice| card.child(notice),
            )
            .child(self.preview_actions(palette, Text::ChangeUrl, cx))
    }

    fn local_preview_card(&self, local: &LocalPreview, cx: &Context<Self>) -> Div {
        let file_name = local
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&local.default_title)
            .to_owned();
        let meta_badge = match local.duration {
            Some(duration) => format!("{} · {}", local.format.label(), timestamp(duration)),
            None => local.format.label().to_owned(),
        };
        let has_video = matches!(local.format, crate::import::Format::Mp4);
        let glyph = if has_video { "▶" } else { "♫" };
        self.simple_preview_card(
            SimplePreviewCard {
                glyph,
                meta_badge,
                source_tag: self.locale.text(Text::LocalMediaLabel),
                source_detail: file_name,
                cancel_label: Text::ChangeFile,
                has_video,
                hints: &local.hints,
            },
            cx,
        )
    }

    fn mp3_preview_card(&self, mp3: &Mp3Preview, cx: &Context<Self>) -> Div {
        let source_detail = match mp3.url.host_str() {
            Some(host) => format!("{host} · {}", mp3.name),
            None => mp3.name.clone(),
        };
        self.simple_preview_card(
            SimplePreviewCard {
                glyph: "♫",
                meta_badge: crate::import::Format::Mp3.label().to_owned(),
                source_tag: self.locale.text(Text::WebMedia),
                source_detail,
                cancel_label: Text::ChangeUrl,
                has_video: false,
                hints: &mp3.hints,
            },
            cx,
        )
    }

    fn simple_preview_card(&self, card: SimplePreviewCard<'_>, cx: &Context<Self>) -> Div {
        let palette = self.palette();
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
            .child(
                div()
                    .flex()
                    .items_start()
                    .flex_wrap()
                    .gap_4()
                    .child(
                        div()
                            .w(px(112.))
                            .h(px(84.))
                            .flex_shrink_0()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(palette.line))
                            .bg(rgb(palette.surface))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .text_color(rgb(palette.muted))
                                    .child(card.glyph),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.muted))
                                    .child(card.meta_badge),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        preview_tag(palette, card.source_tag).flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .text_size(px(12.))
                                            .text_color(rgb(palette.muted))
                                            .truncate()
                                            .child(card.source_detail),
                                    ),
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
                    ),
            )
            .child(div().h(px(1.)).bg(rgb(palette.line)))
            .child(self.preview_model_section(
                palette,
                PreviewModelContext {
                    has_video: card.has_video,
                    using_source_subtitles: false,
                },
                cx,
            ))
            .when(card.hints.has_original(), |section| {
                section
                    .child(div().h(px(1.)).bg(rgb(palette.line)))
                    .child(self.preview_metadata_hints_section(palette, card.hints, false, cx))
            })
            .child(div().h(px(1.)).bg(rgb(palette.line)))
            .child(self.preview_context_section(palette, false, cx))
            .when_some(
                self.gpu_acceleration_notice(cx),
                |card, notice| card.child(notice),
            )
            .child(self.preview_actions(palette, card.cancel_label, cx))
    }

    fn retranscribe_preview_card(
        &self,
        retranscribe: &RetranscribePreview,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette();
        let entry = &retranscribe.entry;
        let glyph = if retranscribe.has_video { "▶" } else { "♫" };
        let media_type = entry.media_type(self.locale);
        let meta_badge = if entry.duration().is_zero() {
            media_type.to_owned()
        } else {
            format!("{media_type} · {}", timestamp(entry.duration()))
        };
        let can_start = self.can_manage_history() && self.effective_selected_model().is_some();
        let cancel_label = if self.transcript.is_some() {
            Text::BackToTranscript
        } else {
            Text::Cancel
        };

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
            .child(
                div()
                    .flex()
                    .items_start()
                    .flex_wrap()
                    .gap_4()
                    .child(
                        div()
                            .w(px(112.))
                            .h(px(84.))
                            .flex_shrink_0()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(palette.line))
                            .bg(rgb(palette.surface))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .text_color(rgb(palette.muted))
                                    .child(glyph),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.muted))
                                    .child(meta_badge),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(preview_tag(palette, media_type).flex_shrink_0())
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .text_size(px(12.))
                                            .text_color(rgb(palette.muted))
                                            .truncate()
                                            .child(entry.source_name().to_owned()),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.ink))
                                    .whitespace_normal()
                                    .child(entry.title().to_owned()),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(rgb(palette.line)))
            .child(self.preview_model_section(
                palette,
                PreviewModelContext {
                    has_video: retranscribe.has_video,
                    using_source_subtitles: false,
                },
                cx,
            ))
            .when(retranscribe.hints.has_original(), |card| {
                card.child(div().h(px(1.)).bg(rgb(palette.line)))
                    .child(self.preview_metadata_hints_section(
                        palette,
                        &retranscribe.hints,
                        false,
                        cx,
                    ))
            })
            .child(div().h(px(1.)).bg(rgb(palette.line)))
            .child(self.preview_context_section(palette, false, cx))
            .when_some(
                self.gpu_acceleration_notice(cx),
                |card, notice| card.child(notice),
            )
            .when(self.stopped, |card| {
                card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .whitespace_normal()
                        .child(self.locale.text(Text::RetranscriptionStopped)),
                )
            })
            .child(self.retranscribe_consequence_notice(palette, retranscribe.vocabulary_count))
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        outline_button(
                            palette,
                            "cancel-retranscribe",
                            self.locale.text(cancel_label),
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.cancel_retranscribe(Some(window), cx);
                        })),
                    )
                    .child(
                        button(
                            palette,
                            "start-retranscription",
                            self.locale.text(Text::StartRetranscription),
                            true,
                        )
                        .track_focus(&self.retranscribe_confirm_focus.trigger)
                        .tab_stop(can_start)
                        .when(can_start, |btn| {
                            btn.tab_index(0)
                                .focus(move |style| style.border_1().border_color(rgb(palette.ink)))
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.request_retranscription(window, cx);
                                }))
                        })
                        .when(!can_start, |btn| btn.cursor_default().opacity(0.45)),
                    ),
            )
    }

    fn retranscribe_consequence_notice(&self, palette: Palette, vocabulary_count: usize) -> Div {
        if vocabulary_count > 0 {
            let message = self.retranscribe_vocab_warning(vocabulary_count);
            div()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(Hsla::from(rgb(palette.danger)).opacity(0.08))
                .border_1()
                .border_color(Hsla::from(rgb(palette.danger)).opacity(0.35))
                .text_size(px(12.5))
                .text_color(rgb(palette.danger))
                .whitespace_normal()
                .child(message)
        } else {
            div()
                .text_size(px(12.))
                .text_color(rgb(palette.muted))
                .whitespace_normal()
                .child(self.locale.text(Text::RetranscribeReplaceHint))
        }
    }

    fn retranscribe_vocab_warning(&self, vocabulary_count: usize) -> String {
        if vocabulary_count == 1 {
            self.locale
                .text(Text::RetranscribeDiscardVocabSingleHint)
                .to_owned()
        } else {
            self.locale
                .with_value(Text::RetranscribeDiscardVocabHint, vocabulary_count)
        }
    }

    pub(super) fn retranscribe_confirm_modal(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let Some(UrlPreview::Retranscribe(preview)) = &self.url_preview else {
            return None;
        };
        if !preview.confirming {
            return None;
        }
        let palette = self.palette();
        let title = self
            .locale
            .with_value(Text::RetranscribeConfirmTitle, preview.entry.title());
        let body = self.retranscribe_vocab_warning(preview.vocabulary_count);
        Some(
            modal_backdrop("retranscribe-confirm-backdrop")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| {
                        view.cancel_retranscribe_confirm(window, cx);
                    }),
                )
                .child(
                    div()
                        .id("retranscribe-confirm-modal")
                        .w(px(420.))
                        .max_w(relative(1.))
                        .max_h(relative(1.))
                        .bg(rgb(palette.surface))
                        .border_1()
                        .border_color(rgb(palette.outline))
                        .rounded_xl()
                        .shadow_lg()
                        .overflow_hidden()
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_5()
                        .tab_group()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" {
                                view.cancel_retranscribe_confirm(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.ink))
                                        .whitespace_normal()
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(px(13.))
                                        .line_height(px(20.))
                                        .text_color(rgb(palette.muted))
                                        .whitespace_normal()
                                        .child(body),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_2()
                                .child(
                                    outline_button(
                                        palette,
                                        "cancel-retranscribe-confirm",
                                        self.locale.text(Text::Cancel),
                                    )
                                    .px_4()
                                    .min_w(px(76.))
                                    .track_focus(&self.retranscribe_confirm_focus.cancel)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.cancel_retranscribe_confirm(window, cx);
                                    })),
                                )
                                .child(
                                    danger_button(
                                        palette,
                                        "accept-retranscribe-confirm",
                                        self.locale.text(Text::RetranscribeConfirmAction),
                                    )
                                    .px_4()
                                    .min_w(px(76.))
                                    .track_focus(&self.retranscribe_confirm_focus.confirm)
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.accept_retranscribe_confirm(cx);
                                    })),
                                ),
                        ),
                ),
        )
    }

    fn preview_metadata_hints_section(
        &self,
        palette: Palette,
        hints: &EditableHints,
        using_source_subtitles: bool,
        cx: &Context<Self>,
    ) -> Div {
        let remove_tip: SharedString = self.locale.text(Text::RemoveHintTip).into();
        let subtitle = if using_source_subtitles {
            self.locale.text(Text::PreviewMetadataHintsSkippedWithSubtitles)
        } else {
            self.locale.text(Text::PreviewMetadataHintsHint)
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.muted))
                            .child(self.locale.text(Text::PreviewMetadataHintsLabel)),
                    )
                    .when(hints.is_modified() && !using_source_subtitles, |row| {
                        row.child(
                            button(
                                palette,
                                "preview-hints-reset",
                                self.locale.text(Text::PreviewMetadataHintsReset),
                                false,
                            )
                            .h(px(24.))
                            .px_2()
                            .text_size(px(11.5))
                            .cursor_default()
                            .tab_index(0)
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .focus(move |style| style.border_color(rgb(palette.muted)))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.reset_preview_hints(cx);
                            })),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.muted))
                    .whitespace_normal()
                    .child(subtitle),
            )
            .child(if hints.is_empty() && !using_source_subtitles {
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.muted))
                    .whitespace_normal()
                    .child(self.locale.text(Text::PreviewMetadataHintsEmptyRemoved))
            } else {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(hints.current.terms.iter().enumerate().map(|(idx, term)| {
                        let tip = remove_tip.clone();
                        metadata_hint_chip(
                            palette,
                            SharedString::from(format!("preview-hint-term-{idx}")),
                            term.clone(),
                            using_source_subtitles,
                            tip,
                        )
                        .when(!using_source_subtitles, |chip| {
                            chip.on_click(cx.listener(move |view, _, _, cx| {
                                view.remove_preview_hint_term(idx, cx);
                            }))
                        })
                    }))
                    .children(hints.current.phrases.iter().enumerate().map(|(idx, phrase)| {
                        let tip = remove_tip.clone();
                        metadata_hint_chip(
                            palette,
                            SharedString::from(format!("preview-hint-phrase-{idx}")),
                            format!("“{phrase}”"),
                            using_source_subtitles,
                            tip,
                        )
                        .when(!using_source_subtitles, |chip| {
                            chip.on_click(cx.listener(move |view, _, _, cx| {
                                view.remove_preview_hint_phrase(idx, cx);
                            }))
                        })
                    }))
            })
    }

    fn preview_context_section(
        &self,
        palette: Palette,
        using_source_subtitles: bool,
        cx: &Context<Self>,
    ) -> Div {
        let char_count = self.preview_context_input.read(cx).text().trim().chars().count();
        let has_text = char_count > 0;
        let expanded = self.preview_context_open && !using_source_subtitles;
        let chevron = if expanded { "▾" } else { "▸" };

        if !expanded {
            return div().child(
                div()
                    .id("preview-context-toggle")
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette.line))
                    .bg(rgb(palette.surface))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_default()
                    .when(!using_source_subtitles, |row| {
                        row.tab_index(0)
                            .focus(move |style| style.border_color(rgb(palette.ink)))
                            .hover(move |style| style.bg(rgb(palette.hover)))
                            .active(move |style| style.bg(rgb(palette.highlight)))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.toggle_preview_context(window, cx);
                            }))
                    })
                    .when(using_source_subtitles, |row| row.opacity(0.55))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.muted))
                                    .child(chevron),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.ink))
                                            .child(self.locale.text(Text::PreviewContextLabel)),
                                    )
                                    .when(using_source_subtitles, |col| {
                                        col.child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(rgb(palette.muted))
                                                .whitespace_normal()
                                                .child(
                                                    self.locale.text(
                                                        Text::PreviewContextSkippedWithSubtitles,
                                                    ),
                                                ),
                                        )
                                    }),
                            ),
                    )
                    .when(has_text && !using_source_subtitles, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.muted))
                                .child(self.locale.with_value(Text::PreviewContextChars, char_count)),
                        )
                    }),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .id("preview-context-toggle")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .rounded_sm()
                            .px_1()
                            .py_0p5()
                            .cursor_default()
                            .tab_index(0)
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .focus(move |style| style.border_color(rgb(palette.muted)))
                            .hover(move |style| style.bg(rgb(palette.hover)))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.toggle_preview_context(window, cx);
                            }))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.muted))
                                    .child(chevron),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.ink))
                                    .child(self.locale.text(Text::PreviewContextLabel)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(has_text, |actions| {
                                actions.child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb(palette.muted))
                                        .child(
                                            self.locale
                                                .with_value(Text::PreviewContextChars, char_count),
                                        ),
                                )
                            })
                            .child(
                                outline_button(
                                    palette,
                                    "preview-context-load-file",
                                    self.locale.text(Text::PreviewContextLoadFile),
                                )
                                .h(px(26.))
                                .px_2p5()
                                .text_size(px(12.))
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.choose_context_file(window, cx);
                                })),
                            )
                            .when(has_text, |actions| {
                                actions.child(
                                    button(
                                        palette,
                                        "preview-context-clear",
                                        self.locale.text(Text::PreviewContextClear),
                                        false,
                                    )
                                    .h(px(26.))
                                    .px_2()
                                    .text_size(px(12.))
                                    .cursor_default()
                                    .tab_index(0)
                                    .border_1()
                                    .border_color(gpui::transparent_black())
                                    .focus(move |style| style.border_color(rgb(palette.muted)))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.clear_preview_context(cx);
                                    })),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.muted))
                    .whitespace_normal()
                    .child(self.locale.text(Text::PreviewContextHint)),
            )
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette.outline))
                    .bg(rgb(palette.surface))
                    .text_size(px(13.))
                    .child(self.preview_context_input.clone()),
            )
            .when_some(self.preview_context_error, |section, err| {
                section.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(palette.danger))
                        .whitespace_normal()
                        .child(self.locale.text(err)),
                )
            })
    }

    fn preview_model_section(
        &self,
        palette: Palette,
        context: PreviewModelContext,
        cx: &Context<Self>,
    ) -> Div {
        let ready: Vec<ModelKind> = self.ready_models().collect();
        let active_model = self.effective_selected_model();
        let gpu_ready = matches!(self.gpu, GpuState::Ready);
        let recommended = self.hardware.recommended_model(gpu_ready);
        let slow_warning = active_model
            .is_some_and(|kind| self.hardware.may_be_slow(kind, gpu_ready));

        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.muted))
                    .child(self.locale.text(Text::PreviewModelSection)),
            )
            .when(ready.is_empty(), |section| {
                section.child(self.preview_empty_model_notice(palette, recommended, cx))
            })
            .when(!ready.is_empty(), |section| {
                section
                    .child(self.preview_model_pills(palette, &ready, active_model, cx))
                    .when(slow_warning, |section| {
                        section.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.muted))
                                .whitespace_normal()
                                .child(self.locale.text(Text::ModelSlowWarning)),
                        )
                    })
                    .when(context.has_video, |section| {
                        section.child(self.preview_video_ocr_row(
                            palette,
                            context.using_source_subtitles,
                            cx,
                        ))
                    })
                    .when(context.has_video && self.save_errors.video_ocr, |section| {
                        section.child(super::preferences::save_error_text(
                            palette,
                            self.locale.text(Text::VideoOcrSaveFailed),
                        ))
                    })
            })
    }

    fn preview_empty_model_notice(
        &self,
        palette: Palette,
        recommended: ModelKind,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(palette.muted))
                    .whitespace_normal()
                    .child(self.locale.text(Text::PreviewNoReadyModel)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .when_some(
                        self.model_download_button(
                            recommended,
                            "preview-download-recommended-model",
                            cx,
                        ),
                        |row, btn| row.child(btn),
                    )
                    .child(
                        outline_button(
                            palette,
                            "preview-open-model-settings",
                            self.locale.text(Text::OpenSettings),
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.open_settings(SettingsTab::Environment, None, window, cx);
                        })),
                    ),
            )
    }

    fn preview_model_pills(
        &self,
        palette: Palette,
        ready: &[ModelKind],
        active_model: Option<ModelKind>,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_wrap()
            .gap_1p5()
            .children(ready.iter().copied().map(|kind| {
                let selected = active_model == Some(kind);
                div()
                    .id(SharedString::from(format!("preview-model-{}", kind.id())))
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if selected {
                        palette.ink
                    } else {
                        palette.outline
                    }))
                    .bg(rgb(if selected {
                        palette.highlight
                    } else {
                        palette.surface
                    }))
                    .text_size(px(12.))
                    .font_weight(if selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(palette.ink))
                    .cursor_default()
                    .tab_index(0)
                    .focus(move |style| style.border_color(rgb(palette.ink)))
                    .hover(move |style| style.bg(rgb(palette.hover)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.select_model(kind, cx);
                    }))
                    .child(kind.label())
            }))
    }

    fn preview_video_ocr_row(
        &self,
        palette: Palette,
        using_source_subtitles: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let checked = self.video_ocr_enabled && !using_source_subtitles;
        let next_enabled = !self.video_ocr_enabled;
        let hint = if using_source_subtitles {
            self.locale.text(Text::VideoOcrSkippedWithSubtitles)
        } else {
            self.locale.text(Text::VideoOcrToggleHint)
        };
        div()
            .id("preview-video-ocr-toggle")
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .border_1()
            .border_color(rgb(palette.line))
            .bg(rgb(palette.surface))
            .flex()
            .items_start()
            .gap_2()
            .cursor_default()
            .when(!using_source_subtitles, |row| {
                row.tab_index(0)
                    .focus(move |style| style.border_color(rgb(palette.ink)))
                    .hover(move |style| style.bg(rgb(palette.hover)))
                    .active(move |style| style.bg(rgb(palette.highlight)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_video_ocr_enabled(next_enabled, cx);
                    }))
            })
            .when(using_source_subtitles, |row| row.opacity(0.55))
            .child(div().mt(px(2.)).child(checkbox_box(palette, checked)))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.ink))
                            .child(self.locale.text(Text::VideoOcrToggleLabel)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(palette.muted))
                            .whitespace_normal()
                            .child(hint),
                    ),
            )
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
                        id: "preview-mode-speech-only",
                        selected: !loaded.use_source_subtitles,
                        title: self.locale.text(Text::PreviewUseSpeechModelOnly),
                        hint: self.locale.text(Text::PreviewUseSpeechModelOnlyHint),
                        badge: None,
                    },
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.set_preview_use_subtitles(false, cx);
                })),
            )
    }

    fn preview_actions(&self, palette: Palette, cancel_label: Text, cx: &Context<Self>) -> Div {
        let can_start = self.can_import() && self.effective_selected_model().is_some();
        div()
            .pt_1()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(
                outline_button(palette, "change-preview-url", self.locale.text(cancel_label))
                    .on_click(cx.listener(|view, _, _, cx| view.cancel_url_preview(cx))),
            )
            .child(
                button(
                    palette,
                    "start-preview-transcription",
                    self.locale.text(Text::StartTranscription),
                    true,
                )
                .tab_stop(can_start)
                .when(can_start, |btn| {
                    btn.tab_index(0)
                        .focus(move |style| style.border_1().border_color(rgb(palette.ink)))
                        .on_click(cx.listener(|view, _, _, cx| view.confirm_url_preview(cx)))
                })
                .when(!can_start, |btn| btn.cursor_default().opacity(0.45)),
            )
    }

    fn drop_zone(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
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
            .when(self.can_import(), |zone| {
                zone.drag_over::<ExternalPaths>(move |style, _, _, _| {
                    style
                        .bg(rgb(palette.hover))
                        .border_color(rgb(palette.muted))
                })
            });

        match (&self.transcribing, &self.saving_retranscription) {
            (Some(job), _) => zone.child(self.transcription_progress(job, cx)),
            (None, Some(preview)) => zone.child(self.retranscription_saving_progress(preview)),
            (None, None) => self.import_actions(zone, cx),
        }
    }

    fn retranscription_saving_progress(&self, preview: &RetranscribePreview) -> Div {
        let palette = self.palette();
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.locale.text(Text::SavingRetranscription)),
            )
            .child(
                div()
                    .mt_2()
                    .text_color(rgb(palette.muted))
                    .child(preview.entry.title().to_owned()),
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
                    .child(self.locale.text(Text::SavingRetranscriptionDetail)),
            )
    }

    fn transcription_progress(&self, job: &Transcription, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let stopping = job.control.cancelled();
        let (message, progress_info) = if stopping {
            (self.locale.text(Text::StoppingTranscription), None)
        } else {
            let (title, bar, detail) = transcription_stage_display(
                self.locale,
                &job.phase,
                job.progress,
                job.recognizing_eta(),
            );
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
                zone.when_some(
                    self.transcription_processor_badge(job, palette),
                    |zone, badge| zone.child(badge),
                )
                .child(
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

    fn transcription_processor_badge(&self, job: &Transcription, palette: Palette) -> Option<Div> {
        if !matches!(
            job.phase,
            TranscriptionPhase::LoadingModel | TranscriptionPhase::Recognizing
        ) {
            return None;
        }
        let processor = if job.using_gpu {
            ActiveProcessor::Gpu(self.gpu_name())
        } else {
            ActiveProcessor::Cpu { gpu: &self.gpu }
        };
        let (label, tone) = transcription_processor_status(processor, self.locale);
        let color = tone.color(palette);
        Some(
            div()
                .mt_2p5()
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(tone.badge_bg(palette))
                .flex()
                .items_center()
                .gap(px(6.))
                .when(tone.has_dot(), |pill| {
                    pill.child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(color))
                })
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .child(label),
                ),
        )
    }

    fn gpu_acceleration_notice(&self, cx: &Context<Self>) -> Option<Div> {
        if !matches!(self.gpu, GpuState::Failed) {
            return None;
        }
        let palette = self.palette();
        let retry_action = self
            .gpu_outline_retry_button("import-gpu-retry", cx)
            .map(|control| control.h(px(28.)).px_3().text_size(px(12.)));
        Some(
            div()
                .px_4()
                .py_3()
                .rounded_lg()
                .bg(Hsla::from(rgb(palette.review)).opacity(0.08))
                .border_1()
                .border_color(Hsla::from(rgb(palette.review)).opacity(0.35))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(6.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgb(palette.review)),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.ink))
                                .child(self.locale.text(Text::GpuNoticeRunFailedTitle)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .whitespace_normal()
                        .child(self.locale.text(Text::CpuAfterRunFailed)),
                )
                .child(
                    div()
                        .mt_1p5()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .when_some(retry_action, |row, control| row.child(control))
                        .child(
                            outline_button(
                                palette,
                                "import-gpu-diagnostics",
                                self.locale.text(Text::ViewDiagnosticLog),
                            )
                            .h(px(28.))
                            .px_3()
                            .text_size(px(12.))
                            .on_click(cx.listener(|view, _, _, cx| view.open_terminal(cx))),
                        )
                        .child(
                            button(
                                palette,
                                "import-gpu-details",
                                self.locale.text(Text::AccelerationDetails),
                                false,
                            )
                            .h(px(28.))
                            .px_2p5()
                            .text_size(px(12.))
                            .cursor_default()
                            .tab_index(0)
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .focus(move |style| style.border_color(rgb(palette.muted)))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.open_settings(SettingsTab::Environment, None, window, cx);
                            })),
                        ),
                ),
        )
    }

    fn import_actions(&self, zone: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let file = self.file_name();
        let (heading, note) = match file.as_deref() {
            Some(name) if self.stopped => (name, self.locale.text(Text::TranscriptionStopped)),
            Some(name) if self.error.is_some() => {
                (name, self.locale.text(Text::RetryOrChangeSource))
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
                    .tab_stop(self.can_import())
                    .focus(move |style| style.border_2().border_color(rgb(palette.muted)))
                    .on_click(cx.listener(|view, _, window, cx| view.choose_file(window, cx))),
                )
                .when(
                    file.is_some()
                        && (self.error.is_some() || self.stopped)
                        && (self.audio.is_none() || self.effective_selected_model().is_some()),
                    |row| {
                        let retry_enabled = self.can_import();
                        row.child(
                            button(
                                palette,
                                "retry-transcription",
                                self.locale.text(Text::RetryTranscription),
                                true,
                            )
                            .border_2()
                            .border_color(transparent_black())
                            .tab_index(0)
                            .tab_stop(retry_enabled)
                            .focus(move |style| style.border_color(rgb(palette.muted)))
                            .when(!retry_enabled, |btn| btn.opacity(0.5).cursor_default())
                            .when(retry_enabled, |btn| {
                                btn.on_click(cx.listener(|view, _, _, cx| {
                                    view.start_transcription(cx);
                                }))
                            }),
                        )
                    },
                ),
        )
    }

    fn url_bar(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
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
                    .child({
                        let can_import = self.can_import();
                        button(
                            palette,
                            "submit-url",
                            self.locale.text(Text::ImportUrl),
                            true,
                        )
                        .tab_stop(can_import)
                        .when(can_import, |button| {
                            button
                                .tab_index(0)
                                .focus(move |style| style.border_1().border_color(rgb(palette.ink)))
                                .on_click(cx.listener(|view, _, _, cx| view.accept_url(cx)))
                        })
                        .when(!can_import, |button| button.opacity(0.5).cursor_default())
                    }),
            )
            .when_some(self.url_error.as_ref(), |bar, error| {
                bar.child(error_banner(palette, self.locale.text(*error)))
            })
    }
}

struct SimplePreviewCard<'a> {
    glyph: &'static str,
    meta_badge: String,
    source_tag: &'static str,
    source_detail: String,
    cancel_label: Text,
    has_video: bool,
    hints: &'a EditableHints,
}

fn metadata_hint_chip(
    palette: Palette,
    id: SharedString,
    label: String,
    disabled: bool,
    tip: SharedString,
) -> Stateful<Div> {
    div()
        .id(id)
        .max_w_full()
        .px_2()
        .py(px(3.))
        .rounded_md()
        .border_1()
        .border_color(rgb(palette.outline))
        .bg(rgb(palette.surface))
        .flex()
        .items_center()
        .gap_1p5()
        .text_size(px(12.))
        .text_color(rgb(palette.ink))
        .cursor_default()
        .tab_index(0)
        .tab_stop(!disabled)
        .when(disabled, |chip| chip.opacity(0.55))
        .when(!disabled, |chip| {
            chip.hover(move |style| style.bg(rgb(palette.hover)))
                .active(move |style| style.bg(rgb(palette.highlight)))
                .focus(move |style| style.border_color(rgb(palette.ink)))
                .tooltip(move |_, cx| text_tooltip(tip.clone(), palette, cx))
        })
        .child(div().min_w_0().whitespace_normal().child(label))
        .when(!disabled, |chip| {
            chip.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(rgb(palette.muted))
                    .child("×"),
            )
        })
}

#[derive(Clone, Copy)]
struct PreviewModelContext {
    has_video: bool,
    using_source_subtitles: bool,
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
        .child(div().mt(px(3.)).child(super::radio_dot(palette, selected)))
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
    eta: Option<FuzzyEta>,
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
        TranscriptionPhase::Recognizing if progress == 0 => (
            locale.text(Text::Transcribing),
            DownloadProgress::Indeterminate,
            locale.text(Text::LoadingModelDetail).into(),
        ),
        TranscriptionPhase::Recognizing => {
            let detail = match eta {
                Some(eta) => format!("{progress}% · {}", format_fuzzy_eta(locale, eta)),
                None => format!("{progress}%"),
            };
            (
                locale.text(Text::Transcribing),
                DownloadProgress::Determinate(f32::from(progress) / 100.),
                detail,
            )
        }
    }
}

fn format_fuzzy_eta(locale: Locale, eta: FuzzyEta) -> String {
    match eta {
        FuzzyEta::FinishingSoon => locale.text(Text::EtaFinishingSoon).to_owned(),
        FuzzyEta::Seconds(seconds) => locale.with_value(Text::EtaSeconds, seconds),
        FuzzyEta::Minutes(minutes) => locale.with_value(Text::EtaMinutes, minutes),
        FuzzyEta::Hours(hours) => locale.with_value(Text::EtaHours, hours),
        FuzzyEta::HoursMinutes(hours, minutes) => {
            locale.with_two_values(Text::EtaHoursMinutes, hours, minutes)
        }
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

#[derive(Clone, Copy)]
enum ActiveProcessor<'a> {
    Gpu(&'a str),
    Cpu { gpu: &'a GpuState },
}

fn transcription_processor_status(
    processor: ActiveProcessor<'_>,
    locale: Locale,
) -> (SharedString, Tone) {
    match processor {
        ActiveProcessor::Gpu(gpu_name) => (
            locale.with_value(Text::TranscribingWithGpu, gpu_name).into(),
            Tone::Ready,
        ),
        ActiveProcessor::Cpu {
            gpu: GpuState::Failed,
        } => (
            locale.text(Text::TranscribingWithCpuAfterFallback).into(),
            Tone::Attention,
        ),
        ActiveProcessor::Cpu { .. } => (locale.text(Text::TranscribingWithCpu).into(), Tone::Neutral),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActiveProcessor, FuzzyEta, GpuState, Locale, Tone, TranscriptionPhase, format_fuzzy_eta,
        transcription_processor_status, transcription_stage_display,
    };

    #[test]
    fn recognizing_stage_display_appends_fuzzy_eta_only_when_available() {
        let (_, _, without_eta) =
            transcription_stage_display(Locale::English, &TranscriptionPhase::Recognizing, 4, None);
        assert_eq!(without_eta, "4%");

        let (_, _, with_eta) = transcription_stage_display(
            Locale::English,
            &TranscriptionPhase::Recognizing,
            42,
            Some(FuzzyEta::Minutes(2)),
        );
        assert_eq!(with_eta, "42% · About 2 min left");

        let (_, _, zh_hant) = transcription_stage_display(
            Locale::TraditionalChinese,
            &TranscriptionPhase::Recognizing,
            99,
            Some(FuzzyEta::FinishingSoon),
        );
        assert_eq!(zh_hant, "99% · 即將完成");
    }

    #[test]
    fn format_fuzzy_eta_renders_all_buckets_and_locales() {
        assert_eq!(
            format_fuzzy_eta(Locale::English, FuzzyEta::Seconds(30)),
            "About 30s left"
        );
        assert_eq!(
            format_fuzzy_eta(Locale::English, FuzzyEta::Hours(2)),
            "About 2 hr left"
        );
        assert_eq!(
            format_fuzzy_eta(Locale::English, FuzzyEta::HoursMinutes(1, 15)),
            "About 1 hr 15 min left"
        );
        assert_eq!(
            format_fuzzy_eta(Locale::TraditionalChinese, FuzzyEta::HoursMinutes(1, 15)),
            "約剩 1 小時 15 分鐘"
        );
        assert_eq!(
            format_fuzzy_eta(Locale::Japanese, FuzzyEta::Seconds(40)),
            "残り約40秒"
        );
    }

    #[test]
    fn transcription_processor_status_formats_vulkan_cpu_and_fallback() {
        let (gpu_label, tone) =
            transcription_processor_status(ActiveProcessor::Gpu("RTX 4080"), Locale::English);
        assert_eq!(gpu_label.as_ref(), "Using Vulkan · RTX 4080");
        assert!(matches!(tone, Tone::Ready));

        let (_, tone) = transcription_processor_status(
            ActiveProcessor::Cpu {
                gpu: &GpuState::Failed,
            },
            Locale::English,
        );
        assert!(matches!(tone, Tone::Attention));

        let (cpu_label, tone) = transcription_processor_status(
            ActiveProcessor::Cpu {
                gpu: &GpuState::Unavailable,
            },
            Locale::English,
        );
        assert_eq!(cpu_label.as_ref(), "Using CPU");
        assert!(matches!(tone, Tone::Neutral));
    }
}
