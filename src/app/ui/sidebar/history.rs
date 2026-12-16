use super::{Palette, Workspace, button, sidebar_focus};
use crate::app::ui::{
    danger_button, error_banner, local_time::format_creation_time, modal_backdrop, outline_button,
    text_tooltip, timestamp,
};
use crate::app::{
    HistoryDeletion, HistoryMenu, HistoryRename, RenameLocation, RenameState, history::Entry,
};
use crate::i18n::{Locale, Text};
use gpui::{prelude::*, *};

const HISTORY_ROW_GROUP: &str = "history-row";
const HISTORY_MORE_GROUP: &str = "history-more";

impl Workspace {
    pub(super) fn transcript_navigation(&self, cx: &Context<Self>) -> Div {
        div()
            .mb_3()
            .min_h(px(94.))
            .flex_1()
            .flex()
            .flex_col()
            .child(self.new_transcript_button(cx))
            .child(self.history_section(cx))
    }

    fn history_section(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let status = self
            .history_open_error
            .or(self.history_load_error)
            .map(|error| self.locale.text(error));
        let loading = self.history_loading && self.history.is_empty() && status.is_none();
        let sidebar_rename = self
            .history_rename
            .as_ref()
            .filter(|rename| rename.location == RenameLocation::Sidebar);
        let has_content =
            !self.history.is_empty() || status.is_some() || loading || sidebar_rename.is_some();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(has_content, |section| {
                section
                    .mt_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(palette.line))
            })
            .when_some(status, |list, error| {
                list.child(error_banner(palette, error).mt_0().mb_2())
            })
            .when(loading, |list| {
                list.child(
                    div()
                        .mb_2()
                        .px_3()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .child(self.locale.text(Text::LoadingHistory)),
                )
            })
            .when_some(sidebar_rename, |list, rename| {
                list.child(self.history_rename_form(rename, cx))
            })
            .child(
                div()
                    .id("transcript-history")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(self.history.iter().map(|entry| self.history_row(entry, cx))),
            )
    }

    fn new_transcript_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let enabled = self.can_switch_history();
        let active =
            self.shows_import_page() && self.opening_history.is_none() && !self.is_retranscribe_mode();
        button(
            palette,
            "new-task",
            format!("+  {}", self.locale.text(Text::NewTranscript)),
            false,
        )
        .w_full()
        .justify_start()
        .cursor_default()
        .text_color(rgb(palette.ink))
        .track_focus(&self.history_navigation_focus)
        .when(active, |button| {
            button
                .bg(rgb(palette.highlight))
                .hover(|style| style.bg(rgb(palette.highlight)))
        })
        .when(!active && !enabled, |button| {
            button.hover(|style| style.bg(transparent_black()))
        })
        .when(enabled, |button| {
            sidebar_focus(button, palette)
                .when(!active, |button| {
                    button.active(|style| style.bg(rgb(palette.highlight)))
                })
                .on_click(cx.listener(|view, _, _, cx| view.new_transcript(cx)))
        })
        .when(!enabled, |button| button.opacity(0.5))
    }

    fn history_row(&self, entry: &Entry, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let selected = self.is_highlighted_history(&entry.folder);
        let interactive = self.can_switch_history();
        let can_manage = self.can_show_history_actions();
        let id = SharedString::from(entry.folder.to_string_lossy().into_owned());
        let source = SharedString::from(entry.source_name().to_owned());
        let row = div()
            .id(id)
            .group(HISTORY_ROW_GROUP)
            .flex_shrink_0()
            .flex()
            .items_center()
            .rounded_md()
            .tooltip(move |_, cx| text_tooltip(source.clone(), palette, cx));
        sidebar_focus(row, palette)
            .tab_stop(interactive)
            .when(selected, |row| row.bg(rgb(palette.highlight)))
            .when(!selected && self.history_menu_open_for(entry), |row| {
                row.bg(rgb(palette.hover))
            })
            .when(!selected && interactive, |row| {
                row.hover(|style| style.bg(rgb(palette.hover)))
                    .active(|style| style.bg(rgb(palette.highlight)))
            })
            .child(self.history_row_content(entry))
            .child(self.history_more_button(entry, cx))
            .when(interactive, |row| {
                let entry = entry.clone();
                row.on_click(
                    cx.listener(move |view, _, _, cx| view.open_history(entry.clone(), cx)),
                )
            })
            .when(can_manage, |row| {
                let entry = entry.clone();
                row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                        view.open_history_menu(entry.clone(), event.position, window, cx);
                        cx.stop_propagation();
                    }),
                )
            })
    }

    fn history_row_content(&self, entry: &Entry) -> Div {
        let palette = self.palette();
        let opening = self.is_showing_opening_status(&entry.folder);
        let summary = if opening {
            self.locale.text(Text::Opening).to_owned()
        } else if matches!(&self.history_deletion, Some(HistoryDeletion::Deleting(folder)) if folder == &entry.folder)
        {
            self.locale.text(Text::Deleting).to_owned()
        } else {
            format!(
                "{} · {}",
                entry.media_type(self.locale),
                timestamp(entry.duration())
            )
        };
        history_row_label(entry, summary, palette, self.locale)
            .flex_1()
            .px_3()
            .py_2()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.ink))
            .when(
                !self.can_switch_history() && !self.is_highlighted_history(&entry.folder),
                |label| label.opacity(0.5),
            )
    }

    fn history_menu_open_for(&self, entry: &Entry) -> bool {
        self.history_menu
            .as_ref()
            .is_some_and(|menu| menu.target.entry.folder == entry.folder)
    }

    fn history_more_button(&self, entry: &Entry, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let label = SharedString::from(self.locale.with_value(Text::MoreActionsFor, entry.title()));
        let open = self.history_menu_open_for(entry);
        let entry = entry.clone();
        let enabled = self.can_show_history_actions();
        let ink = Hsla::from(rgb(palette.ink));
        let resting_ink = ink.opacity(if open { 1. } else { 0.58 });
        let dots = div().flex().gap(px(2.)).children((0..3).map(|index| {
            div()
                .id(index)
                .size(px(3.))
                .rounded_full()
                .bg(resting_ink)
                .group_hover(HISTORY_MORE_GROUP, move |style| style.bg(ink))
        }));
        button(palette, "more", dots, false)
            .group(HISTORY_MORE_GROUP)
            .w(px(30.))
            .px_0()
            .mr_1()
            .cursor_default()
            .tab_index(0)
            .tab_stop(enabled)
            .border_1()
            .border_color(transparent_black())
            .opacity(if open && enabled { 1. } else { 0. })
            .hover(|style| style.bg(transparent_black()))
            .when(enabled, |button| {
                button
                    .group_hover(HISTORY_ROW_GROUP, |style| style.opacity(1.))
                    .focus(move |style| style.opacity(1.).border_color(rgb(palette.muted)))
                    .tooltip(move |_, cx| text_tooltip(label.clone(), palette, cx))
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        view.open_history_menu(entry.clone(), event.position(), window, cx);
                    }))
            })
    }

    pub(in crate::app::ui) fn history_context_menu(
        &self,
        menu: &HistoryMenu,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette();
        div().absolute().child(deferred(
            anchored()
                .position(menu.position)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .id("history-context-menu")
                        .w(px(160.))
                        .p_1()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(palette.outline))
                        .bg(rgb(palette.surface))
                        .shadow_md()
                        .occlude()
                        .track_focus(&self.history_menu_focus)
                        .tab_group()
                        .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                            view.close_history_menu(window, cx);
                        }))
                        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" {
                                view.close_history_menu(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            history_menu_button(
                                palette,
                                "retranscribe",
                                self.locale.text(Text::RetranscribeMenu),
                                palette.ink,
                            )
                            .on_click(cx.listener(|view, _, window, cx| {
                                if let Some(HistoryMenu { target, .. }) = view.history_menu.take() {
                                    view.open_retranscribe(
                                        target.entry,
                                        target.return_focus,
                                        window,
                                        cx,
                                    );
                                }
                            })),
                        )
                        .child(
                            history_menu_button(
                                palette,
                                "rename",
                                self.locale.text(Text::Rename),
                                palette.ink,
                            )
                            .on_click(cx.listener(
                                |view, _, window, cx| view.start_history_rename(window, cx),
                            )),
                        )
                        .child(
                            history_menu_button(
                                palette,
                                "folder",
                                self.locale.text(Text::OpenFolder),
                                palette.ink,
                            )
                            .on_click(cx.listener(
                                |view, _, window, cx| view.reveal_history_folder(window, cx),
                            )),
                        )
                        .child(div().my_1().h(px(1.)).bg(rgb(palette.line)))
                        .child(
                            history_menu_button(
                                palette,
                                "delete",
                                self.locale.text(Text::DeleteTranscript),
                                palette.danger,
                            )
                            .on_click(cx.listener(
                                |view, _, window, cx| view.confirm_history_delete(window, cx),
                            )),
                        ),
                ),
        ))
    }

    pub(in crate::app::ui) fn history_delete_modal(
        &self,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let Some(HistoryDeletion::Confirming(target)) = &self.history_deletion else {
            return None;
        };
        let palette = self.palette();
        let title = self
            .locale
            .with_value(Text::DeleteTitle, target.entry.title());
        Some(
            modal_backdrop("delete-history-backdrop")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| view.cancel_history_delete(window, cx)),
                )
                .child(self.history_delete_dialog(title, palette, cx)),
        )
    }

    fn history_delete_dialog(
        &self,
        title: String,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id("delete-history-modal")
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
                    view.cancel_history_delete(window, cx);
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
                            .child(self.locale.text(Text::DeleteConsequences)),
                    ),
            )
            .child(self.history_delete_actions(palette, cx))
    }

    fn history_delete_actions(&self, palette: Palette, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(
                outline_button(
                    palette,
                    "cancel-history-delete",
                    self.locale.text(Text::Cancel),
                )
                .px_4()
                .min_w(px(76.))
                .track_focus(&self.history_delete_focus.cancel)
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cancel_history_delete(window, cx);
                })),
            )
            .child(
                danger_button(
                    palette,
                    "confirm-history-delete",
                    self.locale.text(Text::Delete),
                )
                .px_4()
                .min_w(px(76.))
                .track_focus(&self.history_delete_focus.confirm)
                .on_click(cx.listener(|view, _, window, cx| {
                    view.accept_history_delete(window, cx);
                })),
            )
    }

    fn history_rename_form(&self, rename: &HistoryRename, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        div()
            .id("history-rename-form")
            .mb_2()
            .p_2()
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .border_color(rgb(palette.line))
            .bg(rgb(palette.surface))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    view.cancel_history_rename(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div().truncate().text_size(px(13.)).child(
                    self.locale
                        .with_value(Text::RenameTitle, rename.target.entry.title()),
                ),
            )
            .child(
                div()
                    .mt_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette.outline))
                    .child(self.rename_input.clone()),
            )
            .when_some(
                match &rename.state {
                    RenameState::Editing(error) => error.map(|error| self.locale.text(error)),
                    RenameState::Saving => None,
                },
                |form, error| form.child(error_banner(palette, error)),
            )
            .child(self.history_rename_actions(&rename.state, cx))
    }

    fn history_rename_actions(&self, state: &RenameState, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let saving = matches!(state, RenameState::Saving);
        div()
            .mt_2()
            .flex()
            .justify_end()
            .gap_1()
            .child(
                button(palette, "cancel", self.locale.text(Text::Cancel), false)
                    .px_2()
                    .when(!saving, |button| {
                        sidebar_focus(button, palette).on_click(
                            cx.listener(|view, _, window, cx| {
                                view.cancel_history_rename(window, cx)
                            }),
                        )
                    })
                    .when(saving, |button| button.opacity(0.5).cursor_default()),
            )
            .child(
                button(
                    palette,
                    "save",
                    if saving {
                        self.locale.text(Text::Saving)
                    } else {
                        self.locale.text(Text::Save)
                    },
                    true,
                )
                .px_2()
                .when(!saving, |button| {
                    button
                        .tab_index(0)
                        .focus(|style| style.bg(rgb(palette.primary_hover)))
                        .on_click(
                            cx.listener(|view, _, window, cx| {
                                view.commit_history_rename(window, cx)
                            }),
                        )
                })
                .when(saving, |button| button.opacity(0.5).cursor_default()),
            )
    }
}

fn history_row_label(entry: &Entry, summary: String, palette: Palette, locale: Locale) -> Div {
    div()
        .w_full()
        .min_w_0()
        .child(div().truncate().child(entry.title().to_owned()))
        .child(
            div()
                .text_size(px(11.))
                .text_color(rgb(palette.muted))
                .child(div().truncate().child(summary))
                .child(div().child(format_creation_time(entry.created_at(), locale))),
        )
}

fn history_menu_button(
    palette: Palette,
    id: &'static str,
    label: &'static str,
    color: u32,
) -> Stateful<Div> {
    button(palette, id, label, false)
        .w_full()
        .justify_start()
        .text_color(rgb(color))
        .tab_index(0)
        .focus(|style| style.bg(rgb(palette.hover)))
}
