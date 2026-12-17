use super::{Palette, button, document_width, text_tooltip};
use crate::app::{Workspace, ui::stroke_icon};
use crate::i18n::Text;
use gpui::{prelude::*, *};

fn find_shortcut_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘F"
    } else {
        "Ctrl+F"
    }
}

impl Workspace {
    pub(super) fn find_transcript_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let open = self.transcript_search.is_open();
        let enabled = open || self.can_open_transcript_search();
        let tip: SharedString = self
            .locale
            .with_value(Text::FindInTranscript, find_shortcut_label())
            .into();
        let ink: Hsla = rgb(palette.ink).into();

        button(palette, "transcript-find", search_icon(px(16.), ink), false)
            .w(px(33.))
            .px_0()
            .cursor_default()
            .border_1()
            .border_color(rgb(if open { palette.outline } else { palette.line }))
            .text_color(rgb(palette.ink))
            .track_focus(&self.search_button_focus)
            .tab_index(0)
            .tab_stop(enabled)
            .focus(move |style| style.border_color(rgb(palette.muted)))
            .when(open, |trigger| trigger.bg(rgb(palette.hover)))
            .tooltip(move |_, cx| text_tooltip(tip.clone(), palette, cx))
            .when(!enabled, |trigger| {
                trigger
                    .opacity(0.5)
                    .hover(|style| style.bg(transparent_black()))
            })
            .when(enabled, |trigger| {
                trigger
                    .active(move |style| style.bg(rgb(palette.highlight)))
                    .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
                        let return_focus = if matches!(event, ClickEvent::Keyboard(_)) {
                            view.search_button_focus.clone()
                        } else {
                            view.focus.clone()
                        };
                        view.toggle_transcript_search(return_focus, window, cx);
                    }))
            })
    }

    pub(super) fn transcript_search_bar(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.transcript_search.is_open() {
            return None;
        }
        let palette = self.palette();
        let query_empty = self.transcript_search.query().is_empty();
        let total = self.transcript_search.matches().len();
        let active = self.transcript_search.active_index();
        let has_matches = total > 0;
        let count_text = if query_empty {
            None
        } else if let Some(index) = active {
            Some((format!("{} / {total}", index + 1), false))
        } else {
            Some(("0 / 0".to_owned(), true))
        };

        Some(
            document_width().flex_shrink_0().pb_3().child(
                div()
                    .id("transcript-search-bar")
                    .w_full()
                    .h(px(36.))
                    .px_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette.outline))
                    .bg(rgb(palette.panel))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .pl_1()
                            .flex()
                            .items_center()
                            .child(search_icon(px(14.), rgb(palette.muted).into())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_1()
                            .cursor(CursorStyle::IBeam)
                            .flex()
                            .items_center()
                            .text_size(px(13.5))
                            .text_color(rgb(palette.ink))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|view, _, window, cx| {
                                    view.search_input
                                        .update(cx, |input, cx| input.focus(window, cx));
                                }),
                            )
                            .child(div().flex_1().min_w_0().child(self.search_input.clone())),
                    )
                    .when_some(count_text, |bar, (label, no_matches)| {
                        bar.child(
                            div()
                                .id("transcript-find-count")
                                .flex_shrink_0()
                                .px_1()
                                .text_size(px(12.))
                                .text_color(rgb(if no_matches {
                                    palette.danger
                                } else {
                                    palette.muted
                                }))
                                .child(label),
                        )
                    })
                    .child(
                        div()
                            .w(px(1.))
                            .h(px(16.))
                            .mx(px(2.))
                            .flex_shrink_0()
                            .bg(rgb(palette.line)),
                    )
                    .child(self.search_nav_button(
                        "transcript-find-prev",
                        Text::FindPreviousMatch,
                        false,
                        has_matches,
                        palette,
                        cx,
                    ))
                    .child(self.search_nav_button(
                        "transcript-find-next",
                        Text::FindNextMatch,
                        true,
                        has_matches,
                        palette,
                        cx,
                    ))
                    .child(self.search_close_button(palette, cx)),
            ),
        )
    }

    fn search_nav_button(
        &self,
        id: &'static str,
        tooltip_key: Text,
        forward: bool,
        enabled: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let tooltip: SharedString = self.locale.text(tooltip_key).into();
        let color: Hsla = rgb(palette.ink).into();
        div()
            .id(id)
            .size(px(26.))
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .border_color(transparent_black())
            .flex()
            .items_center()
            .justify_center()
            .cursor_default()
            .tooltip(move |_, cx| text_tooltip(tooltip.clone(), palette, cx))
            .when(enabled, |btn| {
                btn.tab_index(0)
                    .hover(move |style| style.bg(rgb(palette.hover)))
                    .active(move |style| style.bg(rgb(palette.highlight)))
                    .focus(move |style| style.border_color(rgb(palette.muted)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.step_transcript_search(forward, cx);
                    }))
            })
            .when(!enabled, |btn| btn.opacity(0.35))
            .child(chevron_icon(forward, color))
    }

    fn search_close_button(&self, palette: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let tooltip: SharedString = self.locale.text(Text::CloseFind).into();
        let color: Hsla = rgb(palette.muted).into();
        div()
            .id("transcript-find-close")
            .size(px(26.))
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .border_color(transparent_black())
            .flex()
            .items_center()
            .justify_center()
            .cursor_default()
            .tab_index(0)
            .tooltip(move |_, cx| text_tooltip(tooltip.clone(), palette, cx))
            .hover(move |style| style.bg(rgb(palette.hover)))
            .active(move |style| style.bg(rgb(palette.highlight)))
            .focus(move |style| style.border_color(rgb(palette.muted)))
            .on_click(cx.listener(|view, _, window, cx| {
                view.close_transcript_search(window, cx);
            }))
            .child(close_icon(color))
    }
}

fn search_icon(slot: Pixels, color: Hsla) -> AnyElement {
    let scale = f32::from(slot) / 16.;
    stroke_icon(slot, px(1.4), color, move |path, origin| {
        let pt = |x: f32, y: f32| origin + point(px(x * scale), px(y * scale));
        let radius = point(px(4.5 * scale), px(4.5 * scale));
        path.move_to(pt(2.5, 7.0));
        path.arc_to(radius, px(0.), false, true, pt(11.5, 7.0));
        path.arc_to(radius, px(0.), false, true, pt(2.5, 7.0));
        path.move_to(pt(10.3, 10.3));
        path.line_to(pt(13.5, 13.5));
    })
}

fn chevron_icon(down: bool, color: Hsla) -> AnyElement {
    stroke_icon(px(14.), px(1.4), color, move |path, origin| {
        let pt = |x: f32, y: f32| origin + point(px(x), px(y));
        if down {
            path.move_to(pt(3.5, 5.25));
            path.line_to(pt(7.0, 8.75));
            path.line_to(pt(10.5, 5.25));
        } else {
            path.move_to(pt(3.5, 8.75));
            path.line_to(pt(7.0, 5.25));
            path.line_to(pt(10.5, 8.75));
        }
    })
}

fn close_icon(color: Hsla) -> AnyElement {
    stroke_icon(px(14.), px(1.4), color, |path, origin| {
        let pt = |x: f32, y: f32| origin + point(px(x), px(y));
        path.move_to(pt(4.0, 4.0));
        path.line_to(pt(10.0, 10.0));
        path.move_to(pt(10.0, 4.0));
        path.line_to(pt(4.0, 10.0));
    })
}
