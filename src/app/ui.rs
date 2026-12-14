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

actions!(workspace, [FocusNext, FocusPrevious]);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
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
                if view.is_confirming_history_delete() {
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
                if view.is_confirming_history_delete() {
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
                    if view.is_confirming_history_delete() {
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
                    } else if view.is_fullscreen_video() {
                        view.exit_fullscreen_video(window, cx);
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
            660.
        } else if self.has_video() {
            560.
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
    }
}

impl Workspace {
    fn active_modal_focus(&self) -> Option<FocusHandle> {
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
                        // Workspace focus would prevent GPUI's default non-client mouse handling.
                        area.block_mouse_except_scroll()
                            .window_control_area(WindowControlArea::Drag)
                    }),
            )
            .child(
                theme_button(
                    palette,
                    self.theme,
                    self.theme_icon_angle(),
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
        .text_color(rgb(palette.danger_ink))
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

fn progress(palette: Palette, ratio: f32) -> Div {
    download_progress(palette, DownloadProgress::Determinate(ratio))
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

fn toolbar_icon_button(
    palette: Palette,
    id: &'static str,
    label: impl Into<SharedString>,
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
        .cursor_pointer()
        .tooltip(move |_, cx| text_tooltip(label.clone(), palette, cx))
}

fn theme_button(palette: Palette, theme: Theme, angle: f32, locale: Locale) -> Stateful<Div> {
    let label = match theme {
        Theme::Light => locale.text(Text::DarkTheme),
        Theme::Dark => locale.text(Text::LightTheme),
    };
    toolbar_icon_button(palette, "toggle-theme", label)
        .tab_index(0)
        .focus(move |style| style.border_1().border_color(rgb(palette.ink)))
        .hover(move |style| style.bg(rgb(palette.hover)))
        .active(move |style| style.bg(rgb(palette.highlight)))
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
