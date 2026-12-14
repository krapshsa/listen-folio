use crate::app::{
    Workspace,
    dictionary::PhraseSuggestion,
    theme::Theme,
    ui::text_tooltip,
};
use crate::i18n::Text;
use gpui::{prelude::*, *};

const POPOVER_GAP: Pixels = px(6.);
const POPOVER_MARGIN: Pixels = px(8.);
const POPOVER_TOP_MARGIN: Pixels = px(52.);
const POPOVER_MIN_WIDTH: Pixels = px(160.);
const POPOVER_MAX_WIDTH: Pixels = px(460.);
const POPOVER_HEIGHT: Pixels = px(38.);
const POPOVER_PADDING_AND_BORDER: f32 = 18.;
const CHIP_PADDING_AND_BORDER: f32 = 16.;
const ITEM_GAP: f32 = 6.;

pub(super) fn popover_origin(
    anchor: Point<Pixels>,
    line_height: Pixels,
    width: Pixels,
    height: Pixels,
    viewport: Size<Pixels>,
) -> Point<Pixels> {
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
    point(x, y)
}

fn estimate_text_width(text: &str, font_size: f32) -> f32 {
    text.chars()
        .map(|ch| {
            if ch.is_ascii() {
                font_size * 0.58
            } else {
                font_size
            }
        })
        .sum()
}

fn estimate_popover_width(
    label: &str,
    chip_labels: &[String],
    viewport_width: Pixels,
) -> (Pixels, Pixels) {
    let max_width = (viewport_width - POPOVER_MARGIN * 2.)
        .min(POPOVER_MAX_WIDTH)
        .max(px(0.));
    let label_width = estimate_text_width(label, 11.5);
    let chips_width: f32 = chip_labels
        .iter()
        .map(|chip| CHIP_PADDING_AND_BORDER + estimate_text_width(chip, 12.))
        .sum();
    let gaps_width = ITEM_GAP * chip_labels.len() as f32;
    let raw = px((POPOVER_PADDING_AND_BORDER + label_width + chips_width + gaps_width).ceil());
    let min_width = POPOVER_MIN_WIDTH.min(max_width);
    (raw.clamp(min_width, max_width), max_width)
}

impl Workspace {
    pub(super) fn phrase_popover(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let (popover, suggestions) = self.active_phrase_popover()?;
        let palette = self.palette();
        let label = self.locale.text(Text::PhraseSuggestions);
        let chip_labels: Vec<String> = suggestions.iter().map(PhraseSuggestion::label).collect();
        let viewport = window.viewport_size();
        let (estimated_width, max_width) =
            estimate_popover_width(label, &chip_labels, viewport.width);
        let origin = popover_origin(
            popover.anchor,
            popover.line_height,
            estimated_width,
            POPOVER_HEIGHT,
            viewport,
        );
        let card_position = popover.card_position;

        Some(
            div().absolute().child(deferred(
                anchored().position(origin).child(
                    div()
                        .id("phrase-popover")
                        .max_w(max_width)
                        .px(px(8.))
                        .py(px(5.))
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette.outline))
                        .bg(rgb(palette.surface))
                        .shadow(Theme::radial_shadows_for_darkness(self.theme_darkness()))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .occlude()
                        .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                            view.dismiss_phrase_popover(cx);
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.muted))
                                .child(label),
                        )
                        .children(
                            suggestions
                                .iter()
                                .zip(chip_labels)
                                .enumerate()
                                .map(|(chip_index, (suggestion, chip_label))| {
                                    self.phrase_popover_chip(
                                        card_position,
                                        chip_index,
                                        suggestion,
                                        chip_label,
                                        cx,
                                    )
                                }),
                        ),
                ),
            )),
        )
    }

    fn phrase_popover_chip(
        &self,
        card_position: (usize, usize),
        chip_index: usize,
        suggestion: &PhraseSuggestion,
        chip_label: String,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette();
        let span = suggestion.span;
        let detail = if suggestion.headword != suggestion.surface.to_ascii_lowercase() {
            format!("{} ({})", suggestion.surface, suggestion.headword)
        } else {
            suggestion.surface.clone()
        };
        let tip: SharedString = self
            .locale
            .with_value(Text::PhraseSuggestionTip, detail)
            .into();
        div()
            .id(("phrase-popover-chip", chip_index))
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
            .tooltip(move |_, cx| text_tooltip(tip.clone(), palette, cx))
            .hover(move |style| {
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
            .on_hover(cx.listener(move |view, hovered, _, cx| {
                if *hovered {
                    view.set_phrase_popover_hover(Some(span), cx);
                } else if view
                    .phrase_popover
                    .is_some_and(|popover| popover.hovered_span == Some(span))
                {
                    view.set_phrase_popover_hover(None, cx);
                }
            }))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.upgrade_vocabulary_to_phrase(card_position, span, window, cx);
                cx.notify();
            }))
            .child(chip_label)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        POPOVER_GAP, POPOVER_HEIGHT, POPOVER_MARGIN, POPOVER_MAX_WIDTH, POPOVER_MIN_WIDTH,
        estimate_popover_width, popover_origin,
    };
    use gpui::{point, px, size};

    #[test]
    fn popover_origin_places_above_word_when_room_exists() {
        let viewport = size(px(1000.), px(700.));
        let origin = popover_origin(
            point(px(400.), px(220.)),
            px(26.),
            px(240.),
            POPOVER_HEIGHT,
            viewport,
        );
        assert_eq!(origin.x, px(400. - 120.));
        assert_eq!(origin.y, px(220.) - POPOVER_HEIGHT - POPOVER_GAP);
    }

    #[test]
    fn popover_origin_flips_below_when_near_top_margin() {
        let viewport = size(px(1000.), px(700.));
        let origin = popover_origin(
            point(px(400.), px(64.)),
            px(26.),
            px(240.),
            POPOVER_HEIGHT,
            viewport,
        );
        assert_eq!(origin.y, px(64. + 26.) + POPOVER_GAP);
    }

    #[test]
    fn popover_origin_clamps_horizontally_and_vertically_on_narrow_viewports() {
        let viewport = size(px(800.), px(600.));
        let left_edge = popover_origin(
            point(px(20.), px(300.)),
            px(26.),
            px(240.),
            POPOVER_HEIGHT,
            viewport,
        );
        assert_eq!(left_edge.x, POPOVER_MARGIN);

        let right_edge = popover_origin(
            point(px(790.), px(300.)),
            px(26.),
            px(240.),
            POPOVER_HEIGHT,
            viewport,
        );
        assert_eq!(right_edge.x, px(800.) - px(240.) - POPOVER_MARGIN);

        let narrow = popover_origin(
            point(px(100.), px(620.)),
            px(26.),
            px(204.),
            POPOVER_HEIGHT,
            size(px(220.), px(300.)),
        );
        assert_eq!(narrow.x, POPOVER_MARGIN);
        assert!(narrow.y + POPOVER_HEIGHT <= px(300.) - POPOVER_MARGIN);
    }

    #[test]
    fn estimate_popover_width_clamps_between_min_and_viewport_max() {
        let (short_width, wide_max) =
            estimate_popover_width("Phrases", &["go on".to_owned()], px(1000.));
        assert_eq!(wide_max, POPOVER_MAX_WIDTH);
        assert_eq!(short_width, POPOVER_MIN_WIDTH);

        let long_chips = vec![
            "take into consideration".to_owned(),
            "take advantage of".to_owned(),
            "take for granted".to_owned(),
        ];
        let (long_width, _) = estimate_popover_width("Phrases", &long_chips, px(1000.));
        assert_eq!(long_width, POPOVER_MAX_WIDTH);

        let (narrow_width, narrow_max) = estimate_popover_width("Phrases", &long_chips, px(260.));
        assert_eq!(narrow_max, px(244.));
        assert_eq!(narrow_width, px(244.));
    }
}
