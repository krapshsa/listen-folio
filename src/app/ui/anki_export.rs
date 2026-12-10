use super::{
    Palette, button, checkbox_box, outline_button,
    sidebar::SettingsTab,
};
use crate::{
    app::{
        Workspace,
        anki::{BatchTranscriptSummary, ExportSummary},
        history::Entry,
    },
    i18n::Text,
};
use gpui::{prelude::*, *};
use std::{collections::HashSet, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum AnkiExportScope {
    Current,
    Batch,
}

pub(in crate::app) struct AnkiExportModal {
    pub(in crate::app) scope: AnkiExportScope,
    pub(in crate::app) loading_summaries: bool,
    pub(in crate::app) summaries: Vec<BatchTranscriptSummary>,
    pub(in crate::app) selected_folders: HashSet<PathBuf>,
    pub(in crate::app) include_unsaved_current: bool,
    pub(in crate::app) exporting: bool,
    pub(in crate::app) error: Option<String>,
    pub(in crate::app) completed: Option<ExportSummary>,
    pub(in crate::app) focus: FocusHandle,
    pub(in crate::app) return_focus: Option<FocusHandle>,
}

impl AnkiExportModal {
    pub(in crate::app) fn new(
        default_scope: AnkiExportScope,
        include_unsaved_current: bool,
        return_focus: Option<FocusHandle>,
        cx: &mut Context<Workspace>,
    ) -> Self {
        Self {
            scope: default_scope,
            loading_summaries: true,
            summaries: Vec::new(),
            selected_folders: HashSet::new(),
            include_unsaved_current,
            exporting: false,
            error: None,
            completed: None,
            focus: cx.focus_handle(),
            return_focus,
        }
    }

    pub(in crate::app) fn apply_summaries(&mut self, summaries: Vec<BatchTranscriptSummary>) {
        self.loading_summaries = false;
        self.selected_folders = summaries
            .iter()
            .map(|item| item.entry.folder.clone())
            .collect();
        self.summaries = summaries;
    }

    pub(in crate::app) fn reconcile_stored_current(&mut self, entry: Entry, card_count: usize) {
        reconcile_stored_summary(
            &mut self.summaries,
            &mut self.selected_folders,
            &mut self.include_unsaved_current,
            entry,
            card_count,
        );
    }

    pub(in crate::app) fn selected_batch_count(&self, unsaved_current_cards: usize) -> (usize, usize) {
        let mut cards = 0;
        let mut transcripts = 0;
        if self.include_unsaved_current && unsaved_current_cards > 0 {
            cards += unsaved_current_cards;
            transcripts += 1;
        }
        for summary in &self.summaries {
            if self.selected_folders.contains(&summary.entry.folder) {
                cards += summary.card_count;
                transcripts += 1;
            }
        }
        (cards, transcripts)
    }
}

#[derive(Clone, Copy)]
struct ExportSelection {
    has_current: bool,
    current_cards: usize,
    unsaved_current_cards: usize,
    batch_cards: usize,
    selected_cards: usize,
    selected_transcripts: usize,
    can_export: bool,
}

impl Workspace {
    pub(super) fn anki_export_modal(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let modal = self.anki_export_modal.as_ref()?;
        let palette = self.palette();
        let has_current = self.transcript.is_some() && !self.shows_import_page();
        let current_cards = if has_current { self.vocabulary.len() } else { 0 };
        let unsaved_current_cards = if has_current && self.active_entry.is_none() {
            current_cards
        } else {
            0
        };
        let (batch_cards, batch_transcripts) = modal.selected_batch_count(unsaved_current_cards);
        let (selected_cards, selected_transcripts) = match modal.scope {
            AnkiExportScope::Current => (current_cards, usize::from(current_cards > 0)),
            AnkiExportScope::Batch => (batch_cards, batch_transcripts),
        };
        let selection = ExportSelection {
            has_current,
            current_cards,
            unsaved_current_cards,
            batch_cards,
            selected_cards,
            selected_transcripts,
            can_export: !modal.exporting
                && selected_cards > 0
                && (modal.scope == AnkiExportScope::Current || !modal.loading_summaries),
        };

        Some(
            div()
                .id("anki-export-backdrop")
                .absolute()
                .inset_0()
                .bg(Hsla::black().opacity(0.45))
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| view.close_anki_export_modal(window, cx)),
                )
                .child(
                    div()
                        .id("anki-export-dialog")
                        .w(px(560.))
                        .max_w(relative(1.))
                        .max_h(relative(1.))
                        .bg(rgb(palette.surface))
                        .border_1()
                        .border_color(rgb(palette.outline))
                        .rounded_xl()
                        .shadow_lg()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .track_focus(&modal.focus)
                        .tab_index(0)
                        .tab_group()
                        .tab_stop(false)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" {
                                view.close_anki_export_modal(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(self.anki_export_header(palette, modal.exporting, cx))
                        .child(
                            div()
                                .id("anki-export-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .px_5()
                                .py_4()
                                .flex()
                                .flex_col()
                                .gap_4()
                                .child(self.anki_export_scope_picker(palette, modal, selection, cx))
                                .child(match modal.scope {
                                    AnkiExportScope::Current => {
                                        self.anki_export_current_box(palette, selection)
                                    }
                                    AnkiExportScope::Batch => self.anki_export_batch_list(
                                        palette,
                                        modal,
                                        selection.unsaved_current_cards,
                                        cx,
                                    ),
                                })
                                .child(self.anki_export_summary_box(palette, modal.exporting, cx))
                                .when_some(modal.error.as_ref(), |body, message| {
                                    body.child(
                                        div()
                                            .p_3()
                                            .rounded_md()
                                            .bg(rgb(palette.panel))
                                            .border_1()
                                            .border_color(rgb(palette.danger))
                                            .text_size(px(12.5))
                                            .text_color(rgb(palette.danger))
                                            .whitespace_normal()
                                            .child(message.clone()),
                                    )
                                })
                                .when_some(modal.completed.as_ref(), |body, summary| {
                                    body.child(self.anki_export_completed_banner(palette, summary))
                                }),
                        )
                        .child(self.anki_export_footer(palette, modal, selection, cx)),
                ),
        )
    }

    fn anki_export_header(
        &self,
        palette: Palette,
        exporting: bool,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .h(px(44.))
            .flex_shrink_0()
            .pl_5()
            .pr(px(8.))
            .border_b_1()
            .border_color(rgb(palette.line))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.locale.text(Text::AnkiExportTitle)),
            )
            .child(
                div()
                    .id("close-anki-export")
                    .size(px(32.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .text_size(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.muted))
                    .cursor_default()
                    .tab_index(0)
                    .tab_stop(!exporting)
                    .when(exporting, |btn| btn.opacity(0.45))
                    .when(!exporting, |btn| {
                        btn.hover(move |style| {
                            style.bg(rgb(palette.hover)).text_color(rgb(palette.ink))
                        })
                        .active(move |style| style.bg(rgb(palette.highlight)))
                        .focus(move |style| style.border_color(rgb(palette.muted)))
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.close_anki_export_modal(window, cx);
                        }))
                    })
                    .child("×"),
            )
    }

    fn anki_export_scope_picker(
        &self,
        palette: Palette,
        modal: &AnkiExportModal,
        selection: ExportSelection,
        cx: &Context<Self>,
    ) -> Div {
        let current_label = if selection.has_current {
            format!(
                "{} ({})",
                self.locale.text(Text::AnkiScopeCurrent),
                selection.current_cards
            )
        } else {
            self.locale.text(Text::AnkiScopeCurrent).to_owned()
        };
        let batch_label = if modal.loading_summaries {
            self.locale.text(Text::AnkiScopeBatch).to_owned()
        } else {
            format!(
                "{} ({})",
                self.locale.text(Text::AnkiScopeBatch),
                selection.batch_cards
            )
        };

        div()
            .p(px(3.))
            .rounded_md()
            .bg(rgb(palette.panel))
            .border_1()
            .border_color(rgb(palette.line))
            .flex()
            .gap(px(3.))
            .child(
                scope_tab(
                    palette,
                    "anki-scope-current",
                    current_label,
                    TabState {
                        active: modal.scope == AnkiExportScope::Current,
                        disabled: !selection.has_current || modal.exporting,
                    },
                )
                .when(selection.has_current && !modal.exporting, |tab| {
                    tab.on_click(cx.listener(|view, _, _, cx| {
                        if let Some(modal) = &mut view.anki_export_modal {
                            modal.scope = AnkiExportScope::Current;
                            modal.error = None;
                            modal.completed = None;
                            cx.notify();
                        }
                    }))
                }),
            )
            .child(
                scope_tab(
                    palette,
                    "anki-scope-batch",
                    batch_label,
                    TabState {
                        active: modal.scope == AnkiExportScope::Batch,
                        disabled: modal.exporting,
                    },
                )
                .when(!modal.exporting, |tab| {
                    tab.on_click(cx.listener(|view, _, _, cx| {
                        if let Some(modal) = &mut view.anki_export_modal {
                            modal.scope = AnkiExportScope::Batch;
                            modal.error = None;
                            modal.completed = None;
                            cx.notify();
                        }
                    }))
                }),
            )
    }

    fn anki_export_current_box(&self, palette: Palette, selection: ExportSelection) -> Div {
        let title = if selection.has_current {
            self.document_title().to_owned()
        } else {
            self.locale.text(Text::VocabularyNeedsTranscript).to_owned()
        };
        let subtitle = if !selection.has_current || selection.current_cards == 0 {
            self.locale.text(Text::AnkiNoCardsCurrent).to_owned()
        } else {
            self.locale
                .with_value(Text::AnkiCardCount, selection.current_cards)
        };
        div()
            .p_3()
            .rounded_md()
            .bg(rgb(palette.panel))
            .border_1()
            .border_color(rgb(palette.line))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(title),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(rgb(palette.muted))
                    .child(subtitle),
            )
    }

    fn anki_export_batch_list(
        &self,
        palette: Palette,
        modal: &AnkiExportModal,
        unsaved_current_cards: usize,
        cx: &Context<Self>,
    ) -> Div {
        let total_items = modal.summaries.len() + usize::from(unsaved_current_cards > 0);
        let all_selected = total_items > 0
            && modal.selected_folders.len() == modal.summaries.len()
            && (unsaved_current_cards == 0 || modal.include_unsaved_current);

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
                            .text_color(rgb(palette.muted))
                            .child(self.locale.text(Text::AnkiBatchHint)),
                    )
                    .when(total_items > 1 && !modal.loading_summaries, |header| {
                        let action_label = if all_selected {
                            self.locale.text(Text::AnkiDeselectAll)
                        } else {
                            self.locale.text(Text::AnkiSelectAll)
                        };
                        header.child(
                            button(palette, "anki-toggle-select-all", action_label, false)
                                .h(px(24.))
                                .px_2()
                                .text_size(px(12.))
                                .cursor_default()
                                .tab_index(0)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    if let Some(modal) = &mut view.anki_export_modal
                                        && !modal.exporting
                                    {
                                        if all_selected {
                                            modal.selected_folders.clear();
                                            modal.include_unsaved_current = false;
                                        } else {
                                            modal.selected_folders = modal
                                                .summaries
                                                .iter()
                                                .map(|item| item.entry.folder.clone())
                                                .collect();
                                            modal.include_unsaved_current = true;
                                        }
                                        modal.error = None;
                                        modal.completed = None;
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .id("anki-batch-transcripts")
                    .max_h(px(210.))
                    .overflow_y_scroll()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette.line))
                    .bg(rgb(palette.panel))
                    .p_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .when(modal.loading_summaries, |list| {
                        list.child(
                            div()
                                .px_3()
                                .py_4()
                                .text_size(px(12.5))
                                .text_color(rgb(palette.muted))
                                .child(self.locale.text(Text::AnkiScanningTranscripts)),
                        )
                    })
                    .when(!modal.loading_summaries && total_items == 0, |list| {
                        list.child(
                            div()
                                .px_3()
                                .py_4()
                                .text_size(px(12.5))
                                .text_color(rgb(palette.muted))
                                .whitespace_normal()
                                .child(self.locale.text(Text::AnkiNoCardsAnywhere)),
                        )
                    })
                    .when(!modal.loading_summaries && unsaved_current_cards > 0, |list| {
                        let checked = modal.include_unsaved_current;
                        list.child(
                            batch_transcript_row(
                                palette,
                                "anki-batch-unsaved-current".into(),
                                self.document_title().to_owned(),
                                self.locale
                                    .with_value(Text::AnkiCardCount, unsaved_current_cards),
                                checked,
                                modal.exporting,
                            )
                            .when(!modal.exporting, |row| {
                                row.on_click(cx.listener(|view, _, _, cx| {
                                    if let Some(modal) = &mut view.anki_export_modal {
                                        modal.include_unsaved_current =
                                            !modal.include_unsaved_current;
                                        modal.error = None;
                                        modal.completed = None;
                                        cx.notify();
                                    }
                                }))
                            }),
                        )
                    })
                    .when(!modal.loading_summaries, |list| {
                        list.children(modal.summaries.iter().enumerate().map(|(idx, item)| {
                            let folder = item.entry.folder.clone();
                            let checked = modal.selected_folders.contains(&folder);
                            batch_transcript_row(
                                palette,
                                SharedString::from(format!("anki-batch-item-{idx}")),
                                item.entry.title().to_owned(),
                                self.locale.with_value(Text::AnkiCardCount, item.card_count),
                                checked,
                                modal.exporting,
                            )
                            .when(!modal.exporting, |row| {
                                row.on_click(cx.listener(move |view, _, _, cx| {
                                    if let Some(modal) = &mut view.anki_export_modal {
                                        if !modal.selected_folders.remove(&folder) {
                                            modal.selected_folders.insert(folder.clone());
                                        }
                                        modal.error = None;
                                        modal.completed = None;
                                        cx.notify();
                                    }
                                }))
                            })
                        }))
                    }),
            )
    }

    fn anki_export_summary_box(
        &self,
        palette: Palette,
        exporting: bool,
        cx: &Context<Self>,
    ) -> Div {
        let base_deck = self.anki_settings.sanitized_base_deck();
        let deck_preview = if self.anki_settings.subdeck_per_transcript {
            format!("{base_deck}::…")
        } else {
            base_deck
        };
        let style_summary = format!(
            "{} · {}",
            self.locale.text(self.anki_settings.preset.title()),
            self.locale.text(self.anki_settings.theme.title()),
        );
        div()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(rgb(palette.line))
            .bg(rgb(palette.surface))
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
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.ink))
                                    .child(
                                        self.locale
                                            .with_value(Text::AnkiStyleSummary, &style_summary),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.muted))
                                    .child(
                                        self.locale
                                            .with_value(Text::AnkiDeckPreview, &deck_preview),
                                    ),
                            ),
                    )
                    .child(
                        outline_button(
                            palette,
                            "anki-export-customize-style",
                            self.locale.text(Text::AnkiCustomizeStyle),
                        )
                        .h(px(28.))
                        .px_3()
                        .text_size(px(12.))
                        .when(exporting, |btn| btn.opacity(0.45))
                        .when(!exporting, |btn| {
                            btn.on_click(cx.listener(|view, _, window, cx| {
                                let return_focus = view
                                    .anki_export_modal
                                    .as_ref()
                                    .and_then(|modal| modal.return_focus.clone());
                                view.anki_export_modal = None;
                                view.open_settings(SettingsTab::Anki, return_focus, window, cx);
                            }))
                        }),
                    ),
            )
            .child(
                div()
                    .id("anki-export-toggle-subdeck")
                    .pt_1()
                    .border_t_1()
                    .border_color(rgb(palette.line))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_default()
                    .tab_index(0)
                    .tab_stop(!exporting)
                    .when(!exporting, |row| {
                        row.on_click(cx.listener(|view, _, _, cx| {
                            view.update_anki_settings(
                                |settings| {
                                    settings.subdeck_per_transcript =
                                        !settings.subdeck_per_transcript
                                },
                                cx,
                            );
                        }))
                    })
                    .child(checkbox_box(
                        palette,
                        self.anki_settings.subdeck_per_transcript,
                    ))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(palette.ink))
                            .child(self.locale.text(Text::AnkiSubdeckPerTranscript)),
                    ),
            )
    }

    fn anki_export_completed_banner(&self, palette: Palette, summary: &ExportSummary) -> Div {
        let filename = summary
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("listenfolio.apkg");
        let parent = summary.path.parent().map(PathBuf::from);
        let detail = format!(
            "{} · {}",
            self.locale.with_value(Text::AnkiExportedCount, summary.card_count),
            filename
        );
        div()
            .p_3()
            .rounded_md()
            .bg(rgb(palette.panel))
            .border_1()
            .border_color(rgb(palette.ready))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(12.5))
                    .text_color(rgb(palette.ink))
                    .whitespace_normal()
                    .child(detail),
            )
            .when_some(parent, |banner, folder| {
                banner.child(
                    outline_button(
                        palette,
                        "anki-open-export-folder",
                        self.locale.text(Text::OpenFolder),
                    )
                    .h(px(28.))
                    .px_3()
                    .text_size(px(12.))
                    .on_click(move |_, _, cx| cx.open_with_system(&folder)),
                )
            })
    }

    fn anki_export_footer(
        &self,
        palette: Palette,
        modal: &AnkiExportModal,
        selection: ExportSelection,
        cx: &Context<Self>,
    ) -> Div {
        let count_text = if modal.exporting {
            self.locale.text(Text::AnkiExporting).to_owned()
        } else if modal.scope == AnkiExportScope::Batch && selection.selected_transcripts > 0 {
            format!(
                "{} · {}",
                self.locale
                    .with_value(Text::AnkiCardCount, selection.selected_cards),
                self.locale
                    .with_value(Text::AnkiTranscriptCount, selection.selected_transcripts)
            )
        } else {
            self.locale
                .with_value(Text::AnkiCardCount, selection.selected_cards)
        };
        let cancel_label = if modal.completed.is_some() {
            self.locale.text(Text::AnkiDone)
        } else {
            self.locale.text(Text::Cancel)
        };
        div()
            .flex_shrink_0()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(rgb(palette.line))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(palette.muted))
                    .child(count_text),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        outline_button(palette, "anki-export-cancel", cancel_label)
                            .h(px(32.))
                            .px_3()
                            .when(modal.exporting, |btn| btn.opacity(0.45))
                            .when(!modal.exporting, |btn| {
                                btn.on_click(cx.listener(|view, _, window, cx| {
                                    view.close_anki_export_modal(window, cx);
                                }))
                            }),
                    )
                    .child(
                        button(
                            palette,
                            "anki-export-confirm",
                            self.locale.text(Text::AnkiExportAction),
                            true,
                        )
                        .h(px(32.))
                        .px_4()
                        .cursor_default()
                        .tab_index(0)
                        .tab_stop(selection.can_export)
                        .when(!selection.can_export, |btn| btn.opacity(0.45))
                        .when(selection.can_export, |btn| {
                            btn.on_click(cx.listener(|view, _, _, cx| {
                                view.start_anki_export(cx);
                            }))
                        }),
                    ),
            )
    }
}

#[derive(Clone, Copy)]
struct TabState {
    active: bool,
    disabled: bool,
}

fn scope_tab(
    palette: Palette,
    id: &'static str,
    label: String,
    state: TabState,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .h(px(30.))
        .px_3()
        .rounded(px(5.))
        .cursor_default()
        .tab_index(0)
        .tab_stop(!state.disabled)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus(move |style| style.border_color(rgb(palette.muted)))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.5))
        .when(state.disabled, |tab| tab.opacity(0.45))
        .when(state.active, |tab| {
            tab.bg(rgb(palette.surface))
                .text_color(rgb(palette.ink))
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!state.active && !state.disabled, |tab| {
            tab.text_color(rgb(palette.muted))
                .hover(move |style| style.text_color(rgb(palette.ink)))
        })
        .when(!state.active && state.disabled, |tab| {
            tab.text_color(rgb(palette.muted))
        })
        .child(label)
}

fn batch_transcript_row(
    palette: Palette,
    id: SharedString,
    title: String,
    count_label: String,
    checked: bool,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py(px(7.))
        .rounded_md()
        .cursor_default()
        .tab_index(0)
        .tab_stop(!disabled)
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .gap_2()
        .when(disabled, |row| row.opacity(0.5))
        .when(!disabled, |row| {
            row.hover(move |style| style.bg(rgb(palette.hover)))
                .active(move |style| style.bg(rgb(palette.highlight)))
                .focus(move |style| style.border_color(rgb(palette.muted)))
        })
        .child(checkbox_box(palette, checked))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .text_color(rgb(palette.ink))
                .truncate()
                .child(title),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(rgb(palette.muted))
                .child(count_label),
        )
}

fn reconcile_stored_summary(
    summaries: &mut Vec<BatchTranscriptSummary>,
    selected_folders: &mut HashSet<PathBuf>,
    include_unsaved_current: &mut bool,
    entry: Entry,
    card_count: usize,
) {
    let was_included = *include_unsaved_current;
    *include_unsaved_current = false;
    if card_count == 0 {
        return;
    }
    if let Some(existing) = summaries
        .iter_mut()
        .find(|item| item.entry.folder == entry.folder)
    {
        existing.card_count = card_count;
    } else {
        summaries.insert(
            0,
            BatchTranscriptSummary {
                entry: entry.clone(),
                card_count,
            },
        );
    }
    if was_included {
        selected_folders.insert(entry.folder);
    }
}

#[cfg(test)]
mod tests {
    use super::reconcile_stored_summary;
    use crate::{
        app::history,
        import::{Audio, Source},
    };
    use listenfolio_transcription::transcript::Transcript;
    use std::{collections::HashSet, time::Duration};

    #[test]
    fn reconcile_stored_summary_promotes_unsaved_current_without_duplicating() -> anyhow::Result<()> {
        let sandbox = tempfile::tempdir()?;
        let audio = sandbox.path().join("clip.mp3");
        std::fs::write(&audio, b"mp3")?;
        let entry = history::store(
            sandbox.path(),
            &Source::Local {
                path: audio.clone(),
                title: None,
            },
            &Audio::from_path(audio),
            &Transcript {
                duration: Duration::from_secs(2),
                segments: Vec::new(),
            },
        )?;

        let mut summaries = Vec::new();
        let mut selected = HashSet::new();
        let mut include_unsaved = true;

        reconcile_stored_summary(&mut summaries, &mut selected, &mut include_unsaved, entry.clone(), 3);
        assert!(!include_unsaved);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].card_count, 3);
        assert!(selected.contains(&entry.folder));

        reconcile_stored_summary(&mut summaries, &mut selected, &mut include_unsaved, entry.clone(), 4);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].card_count, 4);
        Ok(())
    }
}
