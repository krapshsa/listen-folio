use super::Workspace;
use crate::diagnostics;
use crate::i18n::{Locale, Text};
use gpui::{prelude::*, *};
use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use super::theme::{Palette, Theme};

static PRODUCT_LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../assets/windows/app-mark.png").to_vec(),
    ))
});

mod anki_export;
mod document;
mod import;
mod local_time;
mod preferences;
mod settings;
mod sidebar;
mod vocabulary;

pub(super) use anki_export::{AnkiExportModal, AnkiExportScope};
pub(super) use document::{TranscriptScrollbarState, WordCopyBubble, WordGesture};
pub(super) use preferences::RadialStyle;
pub(super) use sidebar::SidebarStatus;

actions!(
    workspace,
    [
        FocusNext,
        FocusPrevious,
        FindInTranscript,
        FindNext,
        FindPrevious
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
        KeyBinding::new("ctrl-f", FindInTranscript, None),
        KeyBinding::new("cmd-f", FindInTranscript, None),
        KeyBinding::new("f3", FindNext, None),
        KeyBinding::new("shift-f3", FindPrevious, None),
        KeyBinding::new("ctrl-g", FindNext, None),
        KeyBinding::new("ctrl-shift-g", FindPrevious, None),
        KeyBinding::new("cmd-g", FindNext, None),
        KeyBinding::new("cmd-shift-g", FindPrevious, None),
    ]);
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette();
        let show_import = self.shows_import_page();
        let fullscreen_document = self
            .is_fullscreen_video()
            .then(|| self.transcript.clone())
            .flatten();
        if self.video_fullscreen_window && fullscreen_document.is_none() {
            self.exit_window_fullscreen(window);
        }

        let root = div()
            .id("workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|view, _: &FocusNext, window, cx| {
                if view.is_retranscribe_confirming() {
                    view.focus_next_retranscribe_confirm_action(window, cx);
                } else if view.is_confirming_history_delete() {
                    view.focus_next_history_delete_action(window, cx);
                } else if let Some(modal_focus) = view.active_modal_focus() {
                    window.focus_next(cx);
                    if !modal_focus.contains_focused(window, cx) {
                        window.focus(&modal_focus, cx);
                    }
                } else {
                    window.focus_next(cx);
                }
            }))
            .on_action(cx.listener(|view, _: &FocusPrevious, window, cx| {
                if view.is_retranscribe_confirming() {
                    view.focus_previous_retranscribe_confirm_action(window, cx);
                } else if view.is_confirming_history_delete() {
                    view.focus_previous_history_delete_action(window, cx);
                } else if let Some(modal_focus) = view.active_modal_focus() {
                    window.focus_prev(cx);
                    if !modal_focus.contains_focused(window, cx) {
                        window.focus(&modal_focus, cx);
                    }
                } else {
                    window.focus_prev(cx);
                }
            }))
            .on_action(cx.listener(|view, _: &FindInTranscript, window, cx| {
                view.open_transcript_search(view.focus.clone(), window, cx);
            }))
            .on_action(cx.listener(|view, _: &FindNext, _, cx| {
                view.step_transcript_search(true, cx);
            }))
            .on_action(cx.listener(|view, _: &FindPrevious, _, cx| {
                view.step_transcript_search(false, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(palette.surface))
            .text_color(rgb(palette.ink))
            .text_size(px(14.))
            .when(!show_import, |workspace| {
                workspace.child(self.word_gesture_events(cx))
            })
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if view.is_retranscribe_confirming() {
                        view.cancel_retranscribe_confirm(window, cx);
                        cx.stop_propagation();
                    } else if view.is_confirming_history_delete() {
                        view.cancel_history_delete(window, cx);
                        cx.stop_propagation();
                    } else if view.anki_export_modal.is_some() {
                        view.close_anki_export_modal(window, cx);
                        cx.stop_propagation();
                    } else if view.sidebar_status.active_tab().is_some() {
                        view.close_settings(window, cx);
                        cx.stop_propagation();
                    } else if view.history_menu.is_some() {
                        view.close_history_menu(window, cx);
                        cx.stop_propagation();
                    } else if view.document_menu_open {
                        view.document_menu_open = false;
                        window.focus(&view.document_more_button_focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                    } else if view.export_menu_open {
                        view.export_menu_open = false;
                        window.focus(&view.export_button_focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                    } else if view.word_menu.is_some() || view.word_gesture.is_some() {
                        view.dismiss_word_radial(window, cx);
                        cx.stop_propagation();
                    } else if view.phrase_popover.is_some() {
                        view.dismiss_phrase_popover(cx);
                        cx.stop_propagation();
                    } else if view.speed_menu_open {
                        view.close_speed_menu(window, cx);
                        cx.stop_propagation();
                    } else if view.editing_word.is_some() {
                        view.cancel_word_edit(window, cx);
                        cx.stop_propagation();
                    } else if view.history_rename.is_some() {
                        view.cancel_history_rename(window, cx);
                        cx.stop_propagation();
                    } else if view.transcript_search.is_open() {
                        view.close_transcript_search(window, cx);
                        cx.stop_propagation();
                    } else if view.is_fullscreen_video() {
                        view.exit_fullscreen_video(window, cx);
                        cx.stop_propagation();
                    } else if view.is_retranscribe_preview_open() {
                        view.cancel_retranscribe(Some(window), cx);
                        cx.stop_propagation();
                    }
                }
            }));

        if let Some(document) = fullscreen_document {
            return root.child(self.fullscreen_video(&document, window, cx));
        }

        let vocabulary_progress = if show_import {
            0.
        } else {
            self.vocabulary_progress()
        };
        let show_vocabulary = !show_import && (self.vocabulary_open || vocabulary_progress > 0.);
        let compact = show_vocabulary && window.viewport_size().width < px(1030.);
        let vocabulary_width = if show_vocabulary {
            vocabulary::drawer_width(compact, vocabulary_progress)
        } else {
            0.
        };
        let content_width = (f32::from(window.viewport_size().width)
            - sidebar::sidebar_width(compact)
            - vocabulary_width
            - document::DOCUMENT_PADDING_X * 2.)
            .max(200.);
        let min_single_row_player = if self.has_video() && !self.is_overlay_video() {
            720.
        } else if self.has_video() {
            620.
        } else {
            500.
        };
        let content = match self.transcript.as_ref().filter(|_| !show_import) {
            Some(document) => self.document(
                document,
                document::DocumentLayout {
                    content_width,
                    stack_player: content_width < min_single_row_player,
                },
                window,
                cx,
            ),
            None => self.import_page(cx),
        };

        root
            .child(self.toolbar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.sidebar(compact, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(content)
                            .when(self.terminal, |pane| pane.child(self.terminal_panel())),
                    )
                    .when(vocabulary_width > 0., |body| {
                        body.child(self.vocabulary_drawer(compact, vocabulary_progress, cx))
                    }),
            )
            .when_some(
                self.history_menu
                    .as_ref()
                    .filter(|_| self.can_manage_history()),
                |workspace, menu| workspace.child(self.history_context_menu(menu, cx)),
            )
            .when_some(self.setup_callout_bubble(compact, cx), |workspace, bubble| {
                workspace.child(bubble)
            })
            .when_some(self.settings_modal(cx), |workspace, modal| {
                workspace.child(modal)
            })
            .when_some(self.anki_export_modal(cx), |workspace, modal| {
                workspace.child(modal)
            })
            .when_some(self.history_delete_modal(cx), |workspace, modal| {
                workspace.child(modal)
            })
            .when_some(self.retranscribe_confirm_modal(cx), |workspace, modal| {
                workspace.child(modal)
            })
    }
}

impl Workspace {
    pub(super) fn active_modal_focus(&self) -> Option<FocusHandle> {
        if let Some(modal) = &self.anki_export_modal {
            return Some(modal.focus.clone());
        }
        if self.sidebar_status.active_tab().is_some() {
            return Some(self.sidebar_status.panel_focus().clone());
        }
        None
    }

    fn toolbar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        div()
            .h(px(44.))
            .flex_shrink_0()
            .pl_3()
            .flex()
            .items_center()
            .gap_2()
            .bg(rgb(palette.panel))
            .border_b_1()
            .border_color(rgb(palette.line))
            .child(
                div()
                    .id("window-drag")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(img(Arc::clone(&PRODUCT_LOGO)).size(px(24.)).flex_shrink_0())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::app_dirs::NAME),
                    )
                    .flex_1()
                    .h_full()
                    .when(cfg!(windows), |area| {
                        // GPUI dispatches WM_NCLBUTTONDOWN as MouseDown; block hover propagation so window drag keeps input focus.
                        area.block_mouse_except_scroll()
                            .window_control_area(WindowControlArea::Drag)
                    }),
            )
            .child(
                theme_button(
                    palette,
                    self.theme,
                    super::theme::icon_angle(self.theme_motion.value()),
                    self.locale,
                )
                .on_click(cx.listener(|view, _, window, cx| {
                    view.toggle_theme(window, cx);
                })),
            )
            .child(self.vocabulary_toggle(cx))
            .child(self.settings_button(cx))
            .when(cfg!(windows), |bar| {
                bar.child(caption_controls(palette, window.is_maximized()))
            })
    }

    fn terminal_panel(&self) -> Div {
        let palette = self.palette();
        let log_file = diagnostics::path();
        div()
            .h(px(194.))
            .flex_shrink_0()
            .px_6()
            .py_3()
            .bg(rgb(palette.panel))
            .border_t_1()
            .border_color(rgb(palette.line))
            .flex()
            .flex_col()
            .child(
                div()
                    .mb_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.locale.text(Text::DiagnosticLog)),
                    )
                    .child(match log_file {
                        Some(path) => div().child(
                            button(
                                palette,
                                "open-diagnostic-log",
                                self.locale.text(Text::OpenLog),
                                false,
                            )
                            .h(px(28.))
                            .px_2()
                            .text_size(px(12.))
                            .on_click(move |_, _, cx| cx.open_with_system(&path)),
                        ),
                        None => div()
                            .px_2()
                            .text_size(px(12.))
                            .text_color(rgb(palette.muted))
                            .child(self.locale.text(Text::LogUnavailable)),
                    }),
            )
            .child(
                list(self.terminal_list.clone(), move |row, _, _| {
                    div()
                        .py(px(2.))
                        .whitespace_normal()
                        .when_some(diagnostics::entry(row), |line, entry| {
                            let color = match entry.level {
                                log::Level::Error => palette.danger,
                                log::Level::Warn => palette.review,
                                _ => palette.muted,
                            };
                            line.child(div().text_color(rgb(color)).child(entry.prefix))
                                .child(div().child(entry.text))
                        })
                        .into_any_element()
                })
                .flex_1()
                .min_h_0()
                .text_size(px(12.)),
            )
    }
}

fn button(
    palette: Palette,
    id: impl Into<ElementId>,
    content: impl IntoElement,
    primary: bool,
) -> Stateful<Div> {
    button_base(id, content)
        .cursor_pointer()
        .when(primary, |style| {
            style
                .bg(rgb(palette.ink))
                .text_color(rgb(palette.surface))
                .hover(|style| style.bg(rgb(palette.primary_hover)))
        })
        .when(!primary, |style| {
            style
                .text_color(rgb(palette.muted))
                .hover(|style| style.bg(rgb(palette.hover)))
        })
}

fn button_base(id: impl Into<ElementId>, content: impl IntoElement) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(33.))
        .px_3()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .child(content)
}

fn outline_button(
    palette: Palette,
    id: impl Into<ElementId>,
    content: impl IntoElement,
) -> Stateful<Div> {
    button(palette, id, content, false)
        .bg(rgb(palette.panel))
        .border_1()
        .border_color(rgb(palette.outline))
        .text_color(rgb(palette.ink))
        .cursor_default()
        .active(|style| style.bg(rgb(palette.highlight)))
        .tab_index(0)
        .focus(|style| style.border_color(rgb(palette.ink)))
}

fn danger_button(
    palette: Palette,
    id: impl Into<ElementId>,
    content: impl IntoElement,
) -> Stateful<Div> {
    button_base(id, content)
        .bg(rgb(palette.danger_fill))
        .border_2()
        .border_color(gpui::transparent_black())
        .text_color(rgb(Palette::DANGER_INK))
        .cursor_default()
        .hover(move |style| style.bg(rgb(palette.danger_hover)))
        .active(move |style| style.bg(rgb(palette.danger_active)))
        .tab_index(0)
        .focus(move |style| style.border_color(rgb(palette.ink)))
}

fn error_banner(palette: Palette, message: &str) -> Div {
    div()
        .mt_3()
        .p_3()
        .rounded_md()
        .bg(rgb(palette.panel))
        .border_1()
        .border_color(rgb(palette.line))
        .text_color(rgb(palette.ink))
        .child(message.to_owned())
}

#[derive(Clone, Copy)]
pub(super) enum DownloadProgress {
    Determinate(f32),
    Indeterminate,
}

fn download_progress(palette: Palette, state: DownloadProgress) -> Div {
    let (width, color) = match state {
        DownloadProgress::Determinate(ratio) => (ratio.clamp(0., 1.), Hsla::from(rgb(palette.muted))),
        DownloadProgress::Indeterminate => (0.25, Hsla::from(rgb(palette.muted)).opacity(0.45)),
    };
    div()
        .w_full()
        .h(px(5.))
        .bg(rgb(palette.line))
        .rounded_full()
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(width))
                .bg(color)
                .rounded_full(),
        )
}

fn radio_dot(palette: Palette, selected: bool) -> Div {
    div()
        .size(px(14.))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(rgb(if selected { palette.ink } else { palette.outline }))
        .flex()
        .items_center()
        .justify_center()
        .when(selected, |dot| {
            dot.child(div().size(px(6.)).rounded_full().bg(rgb(palette.ink)))
        })
}

fn checkbox_box(palette: Palette, checked: bool) -> Div {
    div()
        .size(px(14.))
        .flex_shrink_0()
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(if checked { palette.ink } else { palette.outline }))
        .when(checked, |box_div| {
            box_div
                .bg(rgb(palette.ink))
                .text_color(rgb(palette.surface))
        })
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .when(checked, |box_div| box_div.child("✓"))
}

fn radio_option_card(
    palette: Palette,
    id: SharedString,
    selected: bool,
    title: &'static str,
    hint: &'static str,
) -> Stateful<Div> {
    preferences::option_card_base(palette, id, selected)
        .items_start()
        .child(div().mt(px(3.)).child(radio_dot(palette, selected)))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(palette.ink))
                        .when(selected, |label| label.font_weight(FontWeight::MEDIUM))
                        .child(title),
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

fn toggle_row(
    palette: Palette,
    id: &'static str,
    label: &'static str,
    checked: bool,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py(px(6.))
        .rounded_md()
        .flex()
        .items_center()
        .gap_2()
        .cursor_default()
        .tab_index(0)
        .tab_stop(!disabled)
        .border_1()
        .border_color(gpui::transparent_black())
        .when(disabled, |row| row.opacity(0.55))
        .when(!disabled, |row| {
            row.hover(move |style| style.bg(rgb(palette.hover)))
                .active(move |style| style.bg(rgb(palette.highlight)))
                .focus(move |style| style.border_color(rgb(palette.muted)))
        })
        .child(checkbox_box(palette, checked))
        .child(
            div()
                .text_size(px(13.))
                .text_color(rgb(palette.ink))
                .child(label),
        )
}

fn modal_backdrop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .bg(Hsla::black().opacity(0.45))
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .occlude()
}

fn modal_header(
    palette: Palette,
    title: &'static str,
    close_id: &'static str,
    close_disabled: bool,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .h(px(44.))
        .flex_shrink_0()
        .pl_4()
        .pr(px(6.))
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
                .child(title),
        )
        .child(
            div()
                .id(close_id)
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
                .tab_stop(!close_disabled)
                .when(close_disabled, |btn| btn.opacity(0.45))
                .when(!close_disabled, |btn| {
                    btn.hover(move |style| {
                        style.bg(rgb(palette.hover)).text_color(rgb(palette.ink))
                    })
                    .active(move |style| style.bg(rgb(palette.highlight)))
                    .focus(move |style| style.border_color(rgb(palette.muted)))
                    .on_click(on_close)
                })
                .child("×"),
        )
}

fn stroke_icon(
    slot: Pixels,
    stroke: Pixels,
    color: Hsla,
    draw: impl Fn(&mut PathBuilder, Point<Pixels>) + 'static,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(stroke);
            draw(&mut path, bounds.origin);
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(slot)
    .flex_shrink_0()
    .into_any_element()
}

fn phrase_suggestion_chip_base(
    palette: Palette,
    id: impl Into<ElementId>,
    locale: Locale,
    suggestion: &super::dictionary::PhraseSuggestion,
    enabled: bool,
) -> Stateful<Div> {
    let same_lower = suggestion.headword.len() == suggestion.surface.len()
        && suggestion
            .surface
            .bytes()
            .zip(suggestion.headword.bytes())
            .all(|(s, h)| s.to_ascii_lowercase() == h);
    let detail = if !same_lower {
        format!("{} ({})", suggestion.surface, suggestion.headword)
    } else {
        suggestion.surface.clone()
    };
    let tip: SharedString = locale.with_value(Text::PhraseSuggestionTip, detail).into();
    div()
        .id(id)
        .max_w_full()
        .px(px(7.))
        .py(px(3.))
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(palette.line))
        .bg(rgb(palette.panel))
        .text_size(px(12.))
        .text_color(rgb(palette.vocabulary_number))
        .whitespace_normal()
        .cursor_default()
        .tab_index(0)
        .tab_stop(enabled)
        .tooltip(move |_, cx| text_tooltip(tip.clone(), palette, cx))
        .when(!enabled, |chip| chip.opacity(0.5))
        .when(enabled, |chip| {
            chip.hover(move |style| {
                style
                    .bg(rgb(palette.hover))
                    .border_color(rgb(palette.outline))
            })
            .active(move |style| {
                style
                    .bg(rgb(palette.highlight))
                    .border_color(rgb(palette.outline))
            })
            .focus(move |style| style.border_color(rgb(palette.ink)))
        })
}

fn toolbar_icon_button(
    palette: Palette,
    id: &'static str,
    label: impl Into<SharedString>,
    interactive: bool,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .size(px(32.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .tooltip(move |_, cx| text_tooltip(label.clone(), palette, cx))
        .when(!interactive, |btn| btn.opacity(0.5).cursor_default())
        .when(interactive, |btn| {
            btn.cursor_pointer()
                .tab_index(0)
                .focus(move |style| style.border_1().border_color(rgb(palette.ink)))
                .hover(move |style| style.bg(rgb(palette.hover)))
                .active(move |style| style.bg(rgb(palette.highlight)))
        })
}

fn theme_button(palette: Palette, theme: Theme, angle: f32, locale: Locale) -> Stateful<Div> {
    let label = match theme {
        Theme::Light => locale.text(Text::DarkTheme),
        Theme::Dark => locale.text(Text::LightTheme),
    };
    toolbar_icon_button(palette, "toggle-theme", label, true)
        .child(
            div()
                .size(px(16.))
                .rounded_full()
                .border_1()
                .border_color(rgb(palette.ink))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            if let Some(path) = theme_semicircle_path(bounds, angle) {
                                window.paint_path(path, rgb(palette.ink));
                            }
                        },
                    )
                    .size_full(),
                ),
        )
}

fn theme_semicircle_path(bounds: Bounds<Pixels>, angle: f32) -> Option<Path> {
    let radius = bounds.size.width.min(bounds.size.height) / 2.;
    if radius <= px(0.) {
        return None;
    }
    let center = bounds.center();
    let (sin, cos) = angle.sin_cos();
    let offset = point(radius * sin, -radius * cos);
    let mut path = PathBuilder::fill();
    path.move_to(center + offset);
    path.arc_to(
        point(radius, radius),
        px(0.),
        false,
        false,
        center - offset,
    );
    path.close();
    path.build().ok()
}

fn text_tooltip(label: SharedString, palette: Palette, cx: &mut App) -> AnyView {
    cx.new(|_| TextTooltip { palette, label }).into()
}

struct TextTooltip {
    palette: Palette,
    label: SharedString,
}

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(self.palette.line))
            .bg(rgb(self.palette.surface))
            .text_color(rgb(self.palette.ink))
            .text_size(px(12.))
            .max_w(px(420.))
            .child(self.label.clone())
    }
}

fn caption_controls(palette: Palette, maximized: bool) -> Div {
    let item = |id, area: WindowControlArea| {
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .block_mouse_except_scroll()
            .window_control_area(area)
            .hover(move |style| {
                if matches!(area, WindowControlArea::Close) {
                    style.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
                } else {
                    style.bg(rgb(palette.hover))
                }
            })
    };
    div()
        .h_full()
        .flex()
        .flex_shrink_0()
        .child(
            item("minimize", WindowControlArea::Min)
                .child(div().w(px(10.)).h(px(1.)).bg(rgb(palette.ink))),
        )
        .child(
            item("maximize", WindowControlArea::Max).child(if maximized {
                div()
                    .relative()
                    .size(px(12.))
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .top_0()
                            .size(px(9.))
                            .border_1()
                            .border_color(rgb(palette.ink)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .bottom_0()
                            .size(px(9.))
                            .bg(rgb(palette.panel))
                            .border_1()
                            .border_color(rgb(palette.ink)),
                    )
            } else {
                div()
                    .size(px(10.))
                    .border_1()
                    .border_color(rgb(palette.ink))
            }),
        )
        .child(
            item("close", WindowControlArea::Close)
                .text_size(px(21.))
                .child("×"),
        )
}

fn format_mb(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 100. {
        format!("{mb:.1} MB")
    } else {
        format!("{mb:.0} MB")
    }
}

fn format_mb_pair(downloaded: u64, total: u64) -> String {
    let done = downloaded as f64 / 1e6;
    let all = total as f64 / 1e6;
    if all < 100. {
        format!("{done:.1} / {all:.1} MB")
    } else {
        format!("{done:.0} / {all:.0} MB")
    }
}

pub(super) fn polar(center: Point<Pixels>, radius: f32, angle: f32) -> Point<Pixels> {
    center + point(px(radius * angle.cos()), px(radius * angle.sin()))
}

fn timestamp(time: Duration) -> String {
    let seconds = time.as_secs();
    if seconds >= 3600 {
        format!(
            "{:02}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::theme_semicircle_path;
    use gpui::{Bounds, point, px, size};
    use std::f32::consts::{FRAC_PI_2, PI};

    #[test]
    fn theme_semicircle_path_builds_across_rotation_angles() {
        let bounds = Bounds::new(point(px(1.), px(1.)), size(px(14.), px(14.)));
        for angle in [0., FRAC_PI_2 * 0.5, FRAC_PI_2, PI * 0.75, PI] {
            assert!(
                theme_semicircle_path(bounds, angle).is_some(),
                "expected valid semicircle path at angle {angle}"
            );
        }
        let empty = Bounds::new(point(px(0.), px(0.)), size(px(0.), px(0.)));
        assert!(theme_semicircle_path(empty, 0.).is_none());
    }
}
