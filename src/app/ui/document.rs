use super::{
    DownloadProgress, Palette, button, download_progress, error_banner, outline_button,
    text_tooltip, timestamp,
};
use crate::app::{
    Document, ExportFormat, HistoryRename, RenameLocation, RenameState, VIDEO_FEEDBACK_DURATION,
    VideoPlaybackFeedback, Workspace,
    history::{DOCUMENT_TITLE_LINE_HEIGHT, Entry},
};
use crate::i18n::Text;
use crate::import::{Source, SourceLink, SourcePlatform};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

mod phrase_popover;
mod playback;
mod radial;
mod row;
mod scrollbar;
mod search;
mod word_edit;

pub(in crate::app) use radial::{WordCopyBubble, WordGesture};
pub(in crate::app) use scrollbar::TranscriptScrollbarState;
use row::{SubtitleOverlay, TranscriptRow};

const SOURCE_LINK_GROUP: &str = "source-link";

#[derive(Clone, Copy)]
pub(super) struct DocumentLayout {
    pub(super) content_width: f32,
    pub(super) stack_player: bool,
}

impl Workspace {
    pub(super) fn document(
        &self,
        document: &Arc<Document>,
        layout: DocumentLayout,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette();
        let transcript = &document.transcript;
        let count = transcript.segments.len();
        let segments = self.locale.with_value(
            if count == 1 {
                Text::Segment
            } else {
                Text::Segments
            },
            count,
        );
        let media_type = self.active_entry.as_ref().map_or_else(
            || {
                self.source
                    .as_ref()
                    .map_or_else(|| self.locale.text(Text::Audio), |source| source.label(self.locale))
            },
            |entry| entry.media_type(self.locale),
        );
        let duration_and_segments = format!("{}  ·  {segments}", timestamp(transcript.duration));
        let active = self.active_word;
        let entity = cx.weak_entity();
        let rows = Arc::clone(document);
        let editing = self.editing_word;
        let phrase_popover = self.active_phrase_popover().map(|(popover, _)| popover);
        let document_rename = self
            .history_rename
            .as_ref()
            .filter(|rename| rename.location == RenameLocation::DocumentTitle);

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                document_width()
                    .flex_shrink_0()
                    .pt_7()
                    .pb_4()
                    .child(self.document_summary(media_type, &duration_and_segments))
                    .child(match document_rename {
                        Some(rename) => self.document_title_rename(rename, cx).into_any_element(),
                        None => div()
                            .mt_2()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(self.document_title_heading(cx))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_shrink_0()
                                    .child(self.find_transcript_button(cx))
                                    .child(self.export_menu(cx))
                                    .when(self.active_entry.is_some(), |actions| {
                                        actions.child(self.document_more_menu(cx))
                                    }),
                            )
                            .into_any_element(),
                    })
                    .child(
                        div()
                            .mt_2()
                            .text_size(px(13.))
                            .text_color(rgb(palette.muted))
                            .child(if self.saving_document {
                                if self.active_entry.is_some() {
                                    self.locale.text(Text::SavingCorrections)
                                } else {
                                    self.locale.text(Text::SavingTranscriptAndMedia)
                                }
                            } else if self.editing_word.is_some() {
                                self.locale.text(Text::WordEditShortcuts)
                            } else if document_rename.is_some() {
                                self.locale.text(Text::EditShortcuts)
                            } else {
                                self.locale.text(Text::WordGestures)
                            }),
                    )
                    .when_some(self.error.as_ref(), |page, error| {
                        page.child(error_banner(palette, self.locale.text(*error)))
                    })
                    .when_some(self.storage_error.as_ref(), |page, error| {
                        page.child(error_banner(palette, self.locale.text(*error)))
                            .child(
                                button(
                                    palette,
                                    "retry-history-save",
                                    self.locale.text(Text::RetrySave),
                                    false,
                                )
                                .mt_2()
                                .tab_index(0)
                                .focus(|style| style.bg(rgb(palette.hover)))
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.store_transcription(cx);
                                    },
                                )),
                            )
                    })
                    .when_some(self.export_notice.as_ref(), |page, notice| {
                        page.child(
                            div()
                                .mt_2()
                                .text_size(px(12.))
                                .text_color(rgb(palette.ready))
                                .truncate()
                                .child(self.locale.with_value(Text::SavedPath, notice.display())),
                        )
                    }),
            )
            .when(self.is_overlay_video(), |page| {
                page.child(
                    document_width()
                        .flex_1()
                        .min_h_0()
                        .pb_4()
                        .child(self.overlay_video_surface(document, cx)),
                )
            })
            .when(!self.is_overlay_video(), |page| {
                page.when(self.shows_video(), |page| {
                    let bounds = self.inline_video_size(layout.content_width, window);
                    page.child(
                        document_width()
                            .flex_shrink_0()
                            .pb_4()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .w(bounds.width)
                                    .h(bounds.height)
                                    .min_h_0()
                                    .child(self.video_surface(cx)),
                            ),
                    )
                })
                .children(self.transcript_search_bar(cx))
                .when(transcript.segments.is_empty(), |page| {
                    page.child(
                        document_width()
                            .flex_1()
                            .py_6()
                            .border_t_1()
                            .border_color(rgb(palette.line))
                            .text_color(rgb(palette.muted))
                            .child(self.locale.text(Text::NoSpeech)),
                    )
                })
                .when(!transcript.segments.is_empty(), |page| {
                    let transcript_bounds = std::rc::Rc::clone(&self.transcript_bounds);
                    page.child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        transcript_bounds.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                list(self.list.clone(), move |row, _, cx| {
                                    let active_column = active
                                        .filter(|(active_row, _)| *active_row == row)
                                        .map(|(_, column)| column);
                                    let phrase_preview = phrase_popover
                                        .and_then(|popover| popover.hovered_span)
                                        .filter(|span| span.row == row);
                                    let phrase_anchor_column = phrase_popover
                                        .filter(|popover| popover.card_position.0 == row)
                                        .map(|popover| popover.card_position.1);
                                    TranscriptRow {
                                        document: Arc::clone(&rows),
                                        workspace: entity.clone(),
                                        palette,
                                        row,
                                    }
                                    .render(
                                        active_column,
                                        cx,
                                        editing.filter(|edit| edit.span.row == row),
                                        phrase_preview,
                                        phrase_anchor_column,
                                    )
                                    .into_any_element()
                                })
                                .with_sizing_behavior(ListSizingBehavior::Auto)
                                .flex_1()
                                .min_h_0(),
                            )
                            .child(self.transcript_scrollbar(cx)),
                    )
                })
            })
            .child(self.player_bar(layout.stack_player, cx))
            .children(self.word_radial(window, cx))
            .children(self.word_edit_popover(window, cx))
            .children(self.phrase_popover(window, cx))
            .children(self.word_copy_bubble(window))
    }

    fn document_summary(&self, media_type: &str, duration_and_segments: &str) -> Div {
        let palette = self.palette();
        let row = div()
            .flex()
            .items_center()
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(rgb(palette.muted));
        match self.active_source_link() {
            Some(link) => row
                .child(self.source_link_chip(link))
                .child(div().ml(px(2.)).child(format!("·  {duration_and_segments}"))),
            None => row.child(format!("{media_type}  ·  {duration_and_segments}")),
        }
    }

    fn source_link_chip(&self, link: SourceLink) -> Stateful<Div> {
        let palette = self.palette();
        let tooltip = self.locale.text(match link.platform {
            SourcePlatform::YouTube => Text::OpenOnYouTube,
            SourcePlatform::X => Text::OpenOnX,
            SourcePlatform::Web => Text::OpenSourceUrl,
        });
        let url = link.url;
        div()
            .id("open-source-url")
            .group(SOURCE_LINK_GROUP)
            .ml(px(-6.))
            .my(px(-4.))
            .px(px(5.))
            .py(px(3.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .border_1()
            .border_color(transparent_black())
            .cursor_pointer()
            .tab_index(0)
            .hover(move |style| style.bg(rgb(palette.hover)))
            .active(move |style| style.bg(rgb(palette.highlight)))
            .focus(move |style| style.border_color(rgb(palette.muted)))
            .tooltip(move |_, cx| text_tooltip(tooltip.into(), palette, cx))
            .child(source_platform_icon(link.platform, palette))
            .on_click(move |_, _, cx| cx.open_url(&url))
    }

    fn active_source_link(&self) -> Option<SourceLink> {
        self.active_entry.as_ref().map_or_else(
            || self.source.as_ref().and_then(Source::source_link),
            Entry::source_link,
        )
    }

    fn document_title_heading(&self, cx: &Context<Self>) -> Div {
        let can_rename = self.active_entry.is_some() && self.can_show_history_actions();
        if !can_rename {
            return self.static_document_title().flex_1();
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .child(self.renamable_document_title(cx).max_w_full())
    }

    fn static_document_title(&self) -> Div {
        div()
            .min_w_0()
            .text_size(px(30.))
            .line_height(DOCUMENT_TITLE_LINE_HEIGHT)
            .font_weight(FontWeight::BOLD)
            .truncate()
            .child(self.document_title().to_owned())
    }

    fn renamable_document_title(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let rename_tip = self.locale.text(Text::Rename);
        div()
            .id("document-title")
            .min_w_0()
            .ml(px(-9.))
            .my(px(-3.))
            .px_2()
            .py(px(2.))
            .rounded_md()
            .border_1()
            .border_color(transparent_black())
            .cursor_pointer()
            .tab_index(0)
            .track_focus(&self.document_title_focus)
            .hover(move |style| style.bg(rgb(palette.hover)))
            .focus(move |style| style.border_color(rgb(palette.muted)))
            .tooltip(move |_, cx| text_tooltip(rename_tip.into(), palette, cx))
            .text_size(px(30.))
            .line_height(DOCUMENT_TITLE_LINE_HEIGHT)
            .font_weight(FontWeight::BOLD)
            .truncate()
            .child(self.document_title().to_owned())
            .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
                let return_focus = if matches!(event, ClickEvent::Keyboard(_)) {
                    view.document_title_focus.clone()
                } else {
                    view.focus.clone()
                };
                view.start_active_document_rename(return_focus, window, cx);
            }))
    }

    fn document_title_rename(&self, rename: &HistoryRename, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let saving = matches!(rename.state, RenameState::Saving);
        let error = match &rename.state {
            RenameState::Editing(error) => error.map(|error| self.locale.text(error)),
            RenameState::Saving => None,
        };
        div()
            .id("document-title-rename")
            .mt_2()
            .flex()
            .flex_col()
            .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                view.cancel_history_rename(window, cx);
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    view.cancel_history_rename(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ml(px(-9.))
                            .my(px(-3.))
                            .px_2()
                            .py(px(2.))
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(palette.outline))
                            .bg(rgb(palette.surface))
                            .text_size(px(30.))
                            .line_height(DOCUMENT_TITLE_LINE_HEIGHT)
                            .font_weight(FontWeight::BOLD)
                            .child(self.rename_input.clone()),
                    )
                    .child(
                        button(
                            palette,
                            "cancel-document-rename",
                            self.locale.text(Text::Cancel),
                            false,
                        )
                        .when(!saving, |btn| {
                            btn.tab_index(0)
                                .border_1()
                                .border_color(transparent_black())
                                .focus(move |style| style.border_color(rgb(palette.muted)))
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.cancel_history_rename(window, cx);
                                }))
                        })
                        .when(saving, |btn| btn.opacity(0.5).cursor_default()),
                    )
                    .child(
                        button(
                            palette,
                            "save-document-rename",
                            self.locale.text(if saving { Text::Saving } else { Text::Save }),
                            true,
                        )
                        .when(!saving, |btn| {
                            btn.tab_index(0)
                                .border_1()
                                .border_color(transparent_black())
                                .focus(move |style| style.border_color(rgb(palette.muted)))
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.commit_history_rename(window, cx);
                                }))
                        })
                        .when(saving, |btn| btn.opacity(0.5).cursor_default()),
                    ),
            )
            .when_some(error, |form, error| form.child(error_banner(palette, error)))
    }

    fn export_menu(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let can_export = self.can_import();
        div()
            .relative()
            .flex_shrink_0()
            .child(
                button(
                    palette,
                    "transcript-download",
                    if self.exporting {
                        self.locale.text(Text::Saving)
                    } else {
                        self.locale.text(Text::Export)
                    },
                    false,
                )
                .border_1()
                .border_color(rgb(palette.line))
                .text_color(rgb(palette.ink))
                .track_focus(&self.export_button_focus)
                .tab_index(0)
                .tab_stop(can_export)
                .focus(|style| style.border_color(rgb(palette.muted)))
                .when(!can_export, |trigger| {
                    trigger.opacity(0.5).cursor_default()
                })
                .when(can_export, |trigger| {
                    trigger.on_click(cx.listener(|view, _, window, cx| {
                        if !view.can_import() {
                            return;
                        }
                        view.export_menu_open = !view.export_menu_open;
                        if view.export_menu_open {
                            view.document_menu_open = false;
                            view.history_menu = None;
                            view.speed_menu_open = false;
                            view.speed_slider_dragging = false;
                            view.word_menu = None;
                            view.phrase_popover = None;
                            window.focus(&view.export_menu_focus, cx);
                        } else {
                            window.focus(&view.export_button_focus, cx);
                        }
                        cx.notify();
                    }))
                }),
            )
            .when(self.export_menu_open && self.can_import(), |trigger| {
                trigger.child(deferred(
                    div()
                        .id("transcript-download-popover")
                        .absolute()
                        .top(px(37.))
                        .right_0()
                        .w(px(264.))
                        .track_focus(&self.export_menu_focus)
                        .tab_index(0)
                        .tab_group()
                        .tab_stop(false)
                        .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                            view.export_menu_open = false;
                            if view.export_menu_focus.contains_focused(window, cx) {
                                window.focus(&view.focus, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" {
                                view.export_menu_open = false;
                                window.focus(&view.export_button_focus, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .occlude()
                                .p_1()
                                .rounded_lg()
                                .border_1()
                                .border_color(rgb(palette.outline))
                                .bg(rgb(palette.surface))
                                .shadow_md()
                                .children(
                                    [
                                        (
                                            "export-txt",
                                            self.locale.text(Text::ExportPlain),
                                            ExportFormat::Txt,
                                        ),
                                        (
                                            "export-srt",
                                            self.locale.text(Text::ExportSubtitles),
                                            ExportFormat::Srt,
                                        ),
                                    ]
                                    .into_iter()
                                    .map(
                                        |(id, label, format)| {
                                            button(palette, id, label, false)
                                                .w_full()
                                                .justify_start()
                                                .text_color(rgb(palette.ink))
                                                .tab_index(0)
                                                .focus(|style| style.bg(rgb(palette.hover)))
                                                .on_click(cx.listener(
                                                    move |view, _, window, cx| {
                                                        window.focus(&view.export_button_focus, cx);
                                                        view.save_transcript(format, cx);
                                                    },
                                                ))
                                        },
                                    ),
                                )
                                .child(
                                    div()
                                        .my_1()
                                        .h(px(1.))
                                        .bg(rgb(palette.line)),
                                )
                                .child(
                                    button(
                                        palette,
                                        "export-anki",
                                        self.locale.text(Text::ExportAnkiMenu),
                                        false,
                                    )
                                    .w_full()
                                    .justify_start()
                                    .text_color(rgb(palette.ink))
                                    .tab_index(0)
                                    .focus(|style| style.bg(rgb(palette.hover)))
                                    .on_click(cx.listener(
                                        |view, _, window, cx| {
                                            view.export_menu_open = false;
                                            let return_focus =
                                                Some(view.export_button_focus.clone());
                                            view.open_anki_export_modal(return_focus, window, cx);
                                        },
                                    )),
                                ),
                        ),
                ))
            })
    }

    fn document_more_menu(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let can_manage = self.can_manage_history();
        let open = self.document_menu_open && can_manage;
        let tip: SharedString = self.locale.text(Text::DocumentMoreActions).into();
        let ink = Hsla::from(rgb(palette.ink));
        let dots = div().flex().items_center().gap(px(3.)).children((0..3usize).map(|index| {
            div()
                .id(("document-more-dot", index))
                .size(px(3.))
                .rounded_full()
                .bg(ink)
        }));

        div()
            .relative()
            .flex_shrink_0()
            .child(
                button(palette, "document-more-actions", dots, false)
                    .w(px(33.))
                    .px_0()
                    .cursor_default()
                    .border_1()
                    .border_color(rgb(palette.line))
                    .text_color(rgb(palette.ink))
                    .track_focus(&self.document_more_button_focus)
                    .tab_index(0)
                    .tab_stop(can_manage)
                    .focus(move |style| style.border_color(rgb(palette.muted)))
                    .when(open, |trigger| trigger.bg(rgb(palette.hover)))
                    .when(!open, |trigger| {
                        trigger.tooltip(move |_, cx| text_tooltip(tip.clone(), palette, cx))
                    })
                    .when(!can_manage, |trigger| {
                        trigger
                            .opacity(0.5)
                            .hover(|style| style.bg(transparent_black()))
                    })
                    .when(can_manage, |trigger| {
                        trigger
                            .active(move |style| style.bg(rgb(palette.highlight)))
                            .on_click(cx.listener(|view, _, window, cx| {
                                if !view.can_manage_history() {
                                    return;
                                }
                                view.document_menu_open = !view.document_menu_open;
                                if view.document_menu_open {
                                    view.export_menu_open = false;
                                    view.history_menu = None;
                                    view.speed_menu_open = false;
                                    view.speed_slider_dragging = false;
                                    view.word_menu = None;
                                    view.phrase_popover = None;
                                    window.focus(&view.document_more_menu_focus, cx);
                                } else {
                                    window.focus(&view.document_more_button_focus, cx);
                                }
                                cx.notify();
                            }))
                    }),
            )
            .when(open, |trigger| {
                trigger.child(deferred(
                    div()
                        .id("document-more-popover")
                        .absolute()
                        .top(px(37.))
                        .right_0()
                        .w(px(210.))
                        .track_focus(&self.document_more_menu_focus)
                        .tab_index(0)
                        .tab_group()
                        .tab_stop(false)
                        .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                            view.document_menu_open = false;
                            if view.document_more_menu_focus.contains_focused(window, cx) {
                                window.focus(&view.focus, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" {
                                view.document_menu_open = false;
                                window.focus(&view.document_more_button_focus, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .occlude()
                                .p_1()
                                .rounded_lg()
                                .border_1()
                                .border_color(rgb(palette.outline))
                                .bg(rgb(palette.surface))
                                .shadow_md()
                                .child(
                                    button(
                                        palette,
                                        "document-retranscribe",
                                        self.locale.text(Text::RetranscribeMenu),
                                        false,
                                    )
                                    .w_full()
                                    .justify_start()
                                    .cursor_default()
                                    .text_color(rgb(palette.ink))
                                    .tab_index(0)
                                    .focus(move |style| style.bg(rgb(palette.hover)))
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        if let Some(entry) = view.active_entry.clone() {
                                            let return_focus =
                                                view.document_more_button_focus.clone();
                                            view.open_retranscribe(
                                                entry,
                                                return_focus,
                                                window,
                                                cx,
                                            );
                                        }
                                    })),
                                )
                                .child(
                                    button(
                                        palette,
                                        "document-rename",
                                        self.locale.text(Text::Rename),
                                        false,
                                    )
                                    .w_full()
                                    .justify_start()
                                    .cursor_default()
                                    .text_color(rgb(palette.ink))
                                    .tab_index(0)
                                    .focus(move |style| style.bg(rgb(palette.hover)))
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        let return_focus = view.document_more_button_focus.clone();
                                        view.start_active_document_rename(return_focus, window, cx);
                                    })),
                                )
                                .child(
                                    button(
                                        palette,
                                        "document-open-folder",
                                        self.locale.text(Text::OpenFolder),
                                        false,
                                    )
                                    .w_full()
                                    .justify_start()
                                    .cursor_default()
                                    .text_color(rgb(palette.ink))
                                    .tab_index(0)
                                    .focus(move |style| style.bg(rgb(palette.hover)))
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.document_menu_open = false;
                                        if let Some(entry) = &view.active_entry {
                                            cx.open_with_system(&entry.folder);
                                        }
                                        window.focus(&view.document_more_button_focus, cx);
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    div()
                                        .my_1()
                                        .h(px(1.))
                                        .bg(rgb(palette.line)),
                                )
                                .child(
                                    button(
                                        palette,
                                        "document-delete",
                                        self.locale.text(Text::DeleteTranscript),
                                        false,
                                    )
                                    .w_full()
                                    .justify_start()
                                    .cursor_default()
                                    .text_color(rgb(palette.danger))
                                    .tab_index(0)
                                    .focus(move |style| style.bg(rgb(palette.hover)))
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        let return_focus = view.document_more_button_focus.clone();
                                        view.confirm_active_document_delete(
                                            return_focus,
                                            window,
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                ))
            })
    }

    pub(super) fn fullscreen_video(
        &self,
        document: &Arc<Document>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(palette.video_stage))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.overlay_video_surface(document, cx).rounded_none()),
            )
            .child(self.player_bar(false, cx))
            .children(self.word_radial(window, cx))
            .children(self.word_edit_popover(window, cx))
            .children(self.phrase_popover(window, cx))
            .children(self.word_copy_bubble(window))
    }

    fn video_surface(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        div()
            .id("video-surface")
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .overflow_hidden()
            .bg(rgb(palette.video_stage))
            .when(self.video_error.is_none(), |surface| {
                surface
                    .cursor_pointer()
                    .on_click(cx.listener(|view, _, _, cx| view.play(None, cx)))
            })
            .child(match (&self.video_frame, &self.video_error) {
                (Some(frame), None) => img(Arc::clone(frame))
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                (_, error) => div()
                    .px_3()
                    .text_size(px(13.))
                    .text_color(Hsla::from(rgb(Palette::CAPTION_INK)).opacity(0.72))
                    .text_center()
                    .child(self.locale.text(error.unwrap_or(Text::LoadingVideo)))
                    .into_any_element(),
            })
            .when_some(self.video_feedback, |surface, feedback| {
                surface.child(video_playback_feedback(feedback))
            })
    }

    fn overlay_video_surface(
        &self,
        document: &Arc<Document>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.video_surface(cx)
            .children(self.video_subtitle_overlay(document, cx))
    }

    fn video_subtitle_overlay(
        &self,
        document: &Arc<Document>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let active_popover = self.active_phrase_popover().map(|(popover, _)| popover);
        let cue = self
            .editing_word
            .and_then(|edit| document.cue_for_word(edit.span.row, edit.span.start_column))
            .or_else(|| {
                active_popover.and_then(|popover| {
                    document.cue_for_word(popover.card_position.0, popover.card_position.1)
                })
            })
            .or_else(|| document.cue_at(self.position))?
            .clone();
        let editing = self.editing_word.filter(|edit| {
            edit.span.row == cue.row
                && cue.range_for_column(edit.span.start_column).is_some()
                && cue.range_for_column(edit.span.end_column).is_some()
        });
        let phrase_preview = active_popover
            .and_then(|popover| popover.hovered_span)
            .filter(|span| span.row == cue.row);
        let phrase_anchor_column = active_popover
            .filter(|popover| {
                popover.card_position.0 == cue.row
                    && cue.range_for_column(popover.card_position.1).is_some()
            })
            .map(|popover| popover.card_position.1);
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_4()
                .px_5()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("video-subtitle-overlay")
                        .block_mouse_except_scroll()
                        .max_w(px(760.))
                        .px_4()
                        .py_2()
                        .rounded_lg()
                        .bg(Hsla::from(rgb(Palette::CAPTION_BACKDROP)).opacity(0.80))
                        .child(
                            SubtitleOverlay {
                                document: Arc::clone(document),
                                workspace: cx.weak_entity(),
                                cue,
                            }
                            .render(
                                self.active_word,
                                editing,
                                phrase_preview,
                                phrase_anchor_column,
                                &self.vocabulary,
                            ),
                        ),
                ),
        )
    }

    fn player_bar(&self, stack: bool, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let controls = self.transport_controls(cx);
        let timeline = self.playback_timeline(cx);
        let content = document_width().py_3();
        let content = if stack {
            content
                .flex()
                .flex_col()
                .gap_2()
                .child(timeline)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(controls)
                        .child(self.player_trailing_controls(cx)),
                )
        } else {
            content.child(
                controls
                    .child(timeline.mx_1())
                    .child(self.player_trailing_controls(cx)),
            )
        };
        div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(palette.line))
            .bg(rgb(palette.surface))
            .when_some(self.playback_error, |bar, error| {
                bar.child(document_width().child(error_banner(palette, self.locale.text(error))))
            })
            .child(content)
    }

    fn playback_timeline(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let duration = self.playback_duration();
        let playable_duration = duration.filter(|duration| !duration.is_zero());
        let ratio = playable_duration.map_or(0., |duration| {
            self.position.as_secs_f32() / duration.as_secs_f32()
        });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2()
            .when(self.transcript.is_some() && !self.is_overlay_video(), |timeline| {
                timeline.child(self.follow_toggle(cx))
            })
            .child(self.seek_bar(playable_duration, ratio, cx))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.muted))
                    .flex_shrink_0()
                    .child(format!(
                        "{} / {}",
                        timestamp(self.position),
                        duration.map_or_else(|| "–".into(), timestamp)
                    )),
            )
    }

    fn transport_controls(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let transport_icon = div()
            .size(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .when(self.playing, |icon| {
                icon.children((0..2).map(|_| div().w(px(3.)).h(px(10.)).bg(rgb(palette.surface))))
            })
            .when(!self.playing, |icon| icon.text_size(px(11.)).child("▶"));
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                button(
                    palette,
                    "play-pause",
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(transport_icon)
                        .child(if self.playing {
                            self.locale.text(Text::Pause)
                        } else {
                            self.locale.text(Text::Play)
                        }),
                    true,
                )
                .tab_index(0)
                .focus(|style| style.border_1().border_color(rgb(palette.outline)))
                .on_click(cx.listener(|view, _, _, cx| view.play(None, cx))),
            )
            .child(
                outline_button(palette, "restart", self.locale.text(Text::PlayFromStart))
                    .on_click(cx.listener(|view, _, _, cx| view.play(Some(Duration::ZERO), cx))),
            )
    }

    fn follow_toggle(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        div()
            .id("follow")
            .h(px(33.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_2()
            .rounded_md()
            .tab_index(0)
            .focus(|style| style.bg(rgb(palette.hover)))
            .text_size(px(12.))
            .text_color(rgb(if self.follow {
                palette.ink
            } else {
                palette.muted
            }))
            .hover(|style| style.bg(rgb(palette.hover)))
            .cursor_pointer()
            .child(self.locale.text(Text::FollowPlayback))
            .child(
                div()
                    .w(px(28.))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .when(self.follow, |track| track.justify_end())
                    .px(px(2.))
                    .rounded_full()
                    .bg(rgb(if self.follow {
                        palette.ink
                    } else {
                        palette.outline
                    }))
                    .child(div().size(px(12.)).rounded_full().bg(rgb(palette.surface))),
            )
            .on_click(cx.listener(|view, _, _, cx| {
                view.follow = !view.follow;
                if view.follow
                    && let Some((row, _)) = view.active_word
                {
                    view.list.scroll_to_reveal_item(row);
                }
                cx.notify();
            }))
    }

    fn seek_bar(
        &self,
        duration: Option<Duration>,
        ratio: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette();
        let bounds = Rc::new(Cell::<Bounds<Pixels>>::default());
        let measured = Rc::clone(&bounds);
        div()
            .on_children_prepainted(move |children, _, _| {
                if let Some(child) = children.first() {
                    measured.set(*child);
                }
            })
            .id("playback-timeline")
            .flex_1()
            .min_w_0()
            .py_3()
            .child(download_progress(palette, DownloadProgress::Determinate(ratio)))
            .when_some(duration, |bar, duration| {
                let limit = duration.saturating_sub(Duration::from_millis(50));
                bar.cursor_pointer()
                    .rounded_md()
                    .tab_index(0)
                    .focus(|style| style.bg(rgb(palette.hover)))
                    .hover(|style| style.bg(rgb(palette.hover)))
                    .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                        let bounds = bounds.get();
                        if let Some(position) = event.mouse_position()
                            && bounds.size.width > px(0.)
                        {
                            let ratio = (position.x - bounds.origin.x) / bounds.size.width;
                            let at = duration.mul_f32(ratio.clamp(0., 1.)).min(limit);
                            view.play(Some(at), cx);
                        }
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                        let step = Duration::from_secs(5);
                        let at = match event.keystroke.key.as_str() {
                            "left" => view.position.saturating_sub(step),
                            "right" => (view.position + step).min(limit),
                            _ => return,
                        };
                        cx.stop_propagation();
                        view.play(Some(at), cx);
                    }))
            })
    }
}

fn video_playback_feedback(feedback: VideoPlaybackFeedback) -> Div {
    let ink = rgb(Palette::CAPTION_INK);
    let badge = div()
        .size(px(48.))
        .rounded_full()
        .bg(Hsla::from(rgb(Palette::CAPTION_BACKDROP)).opacity(0.82))
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .when(feedback.playing, |badge| {
            badge.text_color(ink).text_size(px(20.)).child("▶")
        })
        .when(!feedback.playing, |badge| {
            badge.children((0..2).map(|_| div().w(px(4.)).h(px(16.)).bg(ink)))
        });
    let overlay = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center();
    if !feedback.animated {
        return overlay.child(badge);
    }
    overlay.child(badge.with_animation(
        ("video-playback-feedback", feedback.id),
        Animation::new(VIDEO_FEEDBACK_DURATION),
        |badge, progress| {
            let opacity = ((1. - progress) / 0.75).min(1.);
            badge.size(px(48. + 6. * progress)).opacity(opacity)
        },
    ))
}

fn source_platform_icon(platform: SourcePlatform, palette: Palette) -> AnyElement {
    let ink: Hsla = rgb(palette.ink).into();
    match platform {
        SourcePlatform::YouTube => youtube_icon(),
        SourcePlatform::X => muted_source_icon(x_icon(ink)),
        SourcePlatform::Web => muted_source_icon(link_icon(ink)),
    }
}

fn muted_source_icon(icon: AnyElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .opacity(0.68)
        .group_hover(SOURCE_LINK_GROUP, |style| style.opacity(1.))
        .child(icon)
        .into_any_element()
}

fn youtube_icon() -> AnyElement {
    let red: Hsla = rgb(Palette::YOUTUBE_RED).into();
    let play_color: Hsla = rgb(Palette::YOUTUBE_PLAY).into();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = window.scale_factor();
            let snap = |value: Pixels| px((f32::from(value) * scale).round() / scale);
            let snapped = Bounds::from_corners(
                point(snap(bounds.left()), snap(bounds.top())),
                point(snap(bounds.right()), snap(bounds.bottom())),
            );
            window.paint_quad(fill(snapped, red).corner_radii(px(3.5)));
            // Nudge slightly up so the small play mark sits at optical center across fractional DPI scales.
            let center = snapped.center() - point(px(0.), px(0.35));
            let mut play = PathBuilder::fill();
            play.add_polygon(
                &[
                    center + point(px(-2.), px(-2.5)),
                    center + point(px(2.5), px(0.)),
                    center + point(px(-2.), px(2.5)),
                ],
                true,
            );
            if let Ok(path) = play.build() {
                window.paint_path(path, play_color);
            }
        },
    )
    .w(px(18.))
    .h(px(12.))
    .flex_shrink_0()
    .into_any_element()
}

fn x_icon(color: Hsla) -> AnyElement {
    super::stroke_icon(px(13.), px(1.2), color, |path, origin| {
        path.add_polygon(
            &[
                origin + point(px(1.25), px(1.25)),
                origin + point(px(4.25), px(1.25)),
                origin + point(px(11.75), px(11.75)),
                origin + point(px(8.75), px(11.75)),
            ],
            true,
        );
        path.move_to(origin + point(px(11.35), px(1.25)));
        path.line_to(origin + point(px(7.35), px(5.58)));
        path.move_to(origin + point(px(5.65), px(7.42)));
        path.line_to(origin + point(px(1.65), px(11.75)));
    })
}

fn link_icon(color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let origin = bounds.origin;
            let radius = point(px(2.5), px(2.5));
            let mut path = PathBuilder::stroke(px(1.2));
            path.move_to(origin + point(px(5.5), px(3.5)));
            path.line_to(origin + point(px(3.5), px(3.5)));
            path.arc_to(radius, px(0.), false, false, origin + point(px(3.5), px(8.5)));
            path.line_to(origin + point(px(5.5), px(8.5)));
            path.move_to(origin + point(px(8.5), px(3.5)));
            path.line_to(origin + point(px(10.5), px(3.5)));
            path.arc_to(radius, px(0.), false, true, origin + point(px(10.5), px(8.5)));
            path.line_to(origin + point(px(8.5), px(8.5)));
            path.move_to(origin + point(px(4.75), px(6.)));
            path.line_to(origin + point(px(9.25), px(6.)));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(14.))
    .h(px(12.))
    .flex_shrink_0()
    .into_any_element()
}

pub(super) const DOCUMENT_PADDING_X: f32 = 24.;

fn document_width() -> Div {
    div().w_full().px(px(DOCUMENT_PADDING_X))
}
