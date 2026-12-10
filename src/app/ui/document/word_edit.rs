use crate::app::{
    WordEditExpand, Workspace,
    theme::{Palette, Theme},
    ui::text_tooltip,
};
use crate::i18n::Text;
use gpui::{prelude::*, *};

const POPOVER_WIDTH: Pixels = px(284.);
const POPOVER_MIN_WIDTH: Pixels = px(160.);
const POPOVER_HEIGHT: Pixels = px(38.);
const POPOVER_WITH_ALT_HEIGHT: Pixels = px(74.);
const POPOVER_GAP: Pixels = px(6.);
const POPOVER_MARGIN: Pixels = px(8.);
const POPOVER_TOP_MARGIN: Pixels = px(52.);

pub(super) fn popover_bounds(
    anchor: Point<Pixels>,
    line_height: Pixels,
    has_alternative: bool,
    viewport: Size<Pixels>,
) -> Bounds<Pixels> {
    let height = if has_alternative {
        POPOVER_WITH_ALT_HEIGHT
    } else {
        POPOVER_HEIGHT
    };
    popover_bounds_with_height(anchor, line_height, height, viewport)
}

fn popover_bounds_with_height(
    anchor: Point<Pixels>,
    line_height: Pixels,
    height: Pixels,
    viewport: Size<Pixels>,
) -> Bounds<Pixels> {
    let width = POPOVER_WIDTH.min((viewport.width - POPOVER_MARGIN * 2.).max(POPOVER_MIN_WIDTH));
    let max_x = (viewport.width - width - POPOVER_MARGIN).max(POPOVER_MARGIN);
    let x = (anchor.x - width / 2.)
        .clamp(POPOVER_MARGIN, max_x)
        .round();
    let above_y = anchor.y - height - POPOVER_GAP;
    let max_y = (viewport.height - height - POPOVER_MARGIN).max(POPOVER_MARGIN);
    let y = if above_y >= POPOVER_TOP_MARGIN {
        above_y.min(max_y)
    } else {
        (anchor.y + line_height + POPOVER_GAP).min(max_y)
    }
    .round();
    Bounds::new(point(x, y), size(width, height))
}

impl Workspace {
    pub(super) fn word_edit_popover(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let edit = self.editing_word?;
        let palette = self.palette();
        let alternative = self
            .transcript
            .as_ref()
            .and_then(|document| document.alternative_for(edit.span))
            .map(str::to_owned);
        let bounds = popover_bounds(
            edit.anchor,
            edit.line_height,
            alternative.is_some(),
            window.viewport_size(),
        );
        let saving = self.saving_document;

        Some(
            div().absolute().child(deferred(
                anchored().position(bounds.origin).child(
                    div()
                        .id("word-edit-popover")
                        .track_focus(&self.word_edit_focus)
                        .tab_group()
                        .tab_stop(false)
                        .w(bounds.size.width)
                        .h(bounds.size.height)
                        .p_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette.outline))
                        .bg(rgb(palette.surface))
                        .shadow(Theme::radial_shadows_for_darkness(self.theme_darkness()))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap_1()
                        .occlude()
                        .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                            if view.editing_word.is_some() && !view.saving_document {
                                view.cancel_word_edit(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .on_key_down(cx.listener(Self::handle_word_edit_key_down))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(self.word_edit_expand_button(
                                    WordEditExpand::Previous,
                                    !saving && edit.can_expand_left(),
                                    palette,
                                    cx,
                                ))
                                .child(self.word_edit_input_box(palette, cx))
                                .child(self.word_edit_expand_button(
                                    WordEditExpand::Next,
                                    !saving && edit.can_expand_right(),
                                    palette,
                                    cx,
                                )),
                        )
                        .when_some(alternative, |popover, suggestion| {
                            popover
                                .child(div().h(px(1.)).mx_1().bg(rgb(palette.line)))
                                .child(self.word_edit_alternative_row(
                                    suggestion,
                                    !saving,
                                    palette,
                                    cx,
                                ))
                        }),
                ),
            )),
        )
    }

    fn word_edit_alternative_row(
        &self,
        suggestion: String,
        enabled: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let label = self.locale.text(Text::AlternativeSuggestion);
        let display = suggestion.clone();
        div()
            .w_full()
            .px_1()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(rgb(palette.muted))
                    .child(label),
            )
            .child(
                div()
                    .id("word-edit-apply-alternative")
                    .flex_1()
                    .min_w_0()
                    .h(px(24.))
                    .px_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette.outline))
                    .bg(rgb(palette.panel))
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.ink))
                    .cursor_default()
                    .when(enabled, |btn| {
                        btn.tab_index(0)
                            .hover(move |style| style.bg(rgb(palette.hover)))
                            .active(move |style| style.bg(rgb(palette.highlight)))
                            .focus(move |style| style.border_color(rgb(palette.ink)))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.apply_word_edit_suggestion(suggestion.clone(), cx);
                            }))
                    })
                    .when(!enabled, |btn| btn.opacity(0.45))
                    .child(div().min_w_0().truncate().child(display)),
            )
    }

    fn handle_word_edit_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving_document {
            return;
        }
        let key = &event.keystroke;
        if key.key == "escape" {
            self.cancel_word_edit(window, cx);
            cx.stop_propagation();
            return;
        }
        if key.modifiers.alt && !key.modifiers.control && !key.modifiers.platform {
            let direction = match key.key.as_str() {
                "left" => Some(WordEditExpand::Previous),
                "right" => Some(WordEditExpand::Next),
                _ => None,
            };
            if let Some(direction) = direction {
                self.expand_word_edit(direction, window, cx);
                cx.stop_propagation();
            }
        }
    }

    fn word_edit_input_box(&self, palette: Palette, cx: &Context<Self>) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .h(px(28.))
            .px_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(palette.line))
            .bg(rgb(palette.panel))
            .cursor(CursorStyle::IBeam)
            .flex()
            .items_center()
            .text_size(px(14.))
            .text_color(rgb(palette.ink))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    view.word_input.update(cx, |input, cx| input.focus(window, cx));
                }),
            )
            .child(div().flex_1().min_w_0().child(self.word_input.clone()))
    }

    fn word_edit_expand_button(
        &self,
        direction: WordEditExpand,
        enabled: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (id, tooltip_text) = match direction {
            WordEditExpand::Previous => ("word-edit-expand-left", Text::IncludePreviousWord),
            WordEditExpand::Next => ("word-edit-expand-right", Text::IncludeNextWord),
        };
        let tooltip = self.locale.text(tooltip_text);
        div()
            .id(id)
            .size(px(28.))
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .border_color(transparent_black())
            .flex()
            .items_center()
            .justify_center()
            .tooltip(move |_, cx| text_tooltip(tooltip.into(), palette, cx))
            .when(enabled, |btn| {
                btn.tab_index(0)
                    .hover(move |style| style.bg(rgb(palette.hover)))
                    .active(move |style| style.bg(rgb(palette.highlight)))
                    .focus(move |style| style.border_color(rgb(palette.muted)))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.expand_word_edit(direction, window, cx);
                    }))
            })
            .when(!enabled, |btn| btn.opacity(0.35).cursor_default())
            .child(expand_arrow_icon(direction, rgb(palette.ink).into()))
    }
}

fn expand_arrow_icon(direction: WordEditExpand, color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let pt = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let mut path = PathBuilder::stroke(px(1.4));
            match direction {
                WordEditExpand::Previous => {
                    path.move_to(pt(12.5, 8.0));
                    path.line_to(pt(3.5, 8.0));
                    path.move_to(pt(7.25, 4.25));
                    path.line_to(pt(3.5, 8.0));
                    path.line_to(pt(7.25, 11.75));
                }
                WordEditExpand::Next => {
                    path.move_to(pt(3.5, 8.0));
                    path.line_to(pt(12.5, 8.0));
                    path.move_to(pt(8.75, 4.25));
                    path.line_to(pt(12.5, 8.0));
                    path.line_to(pt(8.75, 11.75));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(16.))
    .flex_shrink_0()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{POPOVER_MARGIN, POPOVER_WIDTH, popover_bounds};
    use gpui::{point, px, size};

    #[test]
    fn popover_places_above_word_by_default_and_flips_below_near_top() {
        let viewport = size(px(1000.), px(700.));
        let normal = popover_bounds(point(px(400.), px(220.)), px(26.), false, viewport);
        assert_eq!(normal.origin.y, px(220. - 38. - 6.));
        assert_eq!(normal.size.width, POPOVER_WIDTH);
        assert_eq!(normal.size.height, px(38.));

        let near_top = popover_bounds(point(px(400.), px(64.)), px(26.), false, viewport);
        assert_eq!(near_top.origin.y, px(64. + 26. + 6.));

        let with_alt = popover_bounds(point(px(400.), px(110.)), px(26.), true, viewport);
        assert_eq!(with_alt.size.height, px(74.));
        assert_eq!(with_alt.origin.y, px(110. + 26. + 6.));
    }

    #[test]
    fn popover_clamps_horizontally_and_shrinks_on_narrow_viewports() {
        let viewport = size(px(800.), px(600.));
        let left_edge = popover_bounds(point(px(20.), px(300.)), px(26.), false, viewport);
        assert_eq!(left_edge.origin.x, POPOVER_MARGIN);

        let right_edge = popover_bounds(point(px(790.), px(300.)), px(26.), false, viewport);
        assert_eq!(
            right_edge.origin.x,
            px(800.) - POPOVER_WIDTH - POPOVER_MARGIN
        );

        let narrow = popover_bounds(
            point(px(100.), px(300.)),
            px(26.),
            false,
            size(px(220.), px(600.)),
        );
        assert_eq!(narrow.size.width, px(204.));
        assert_eq!(narrow.origin.x, POPOVER_MARGIN);
    }

    #[test]
    fn popover_clamps_above_y_when_viewport_shrinks_below_anchor() {
        let bounds = popover_bounds(
            point(px(400.), px(620.)),
            px(26.),
            false,
            size(px(800.), px(300.)),
        );
        assert!(bounds.origin.y + bounds.size.height <= px(300.) - POPOVER_MARGIN);
    }
}
