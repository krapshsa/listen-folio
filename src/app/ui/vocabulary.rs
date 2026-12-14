use super::{
    Palette, button, outline_button, sidebar::SettingsTab, text_tooltip, timestamp,
    toolbar_icon_button,
};
use crate::app::{
    Workspace,
    dictionary::{OnlineDictionary, PhraseSuggestion},
    vocabulary::{Card, StorageError},
};
use crate::i18n::Text;
use gpui::{prelude::*, *};

pub(super) const fn panel_width(compact: bool) -> f32 {
    if compact { 252. } else { 340. }
}

pub(super) fn drawer_width(compact: bool, progress: f32) -> f32 {
    (panel_width(compact) * progress.clamp(0., 1.)).round()
}

fn vocabulary_toggle_icon(palette: Palette, fill_progress: f32) -> Div {
    let fill_progress = fill_progress.clamp(0., 1.);
    div()
        .size(px(16.))
        .flex()
        .justify_end()
        .rounded(px(3.))
        .overflow_hidden()
        .border_1()
        .border_color(rgb(palette.ink))
        .child(
            div()
                .w(px(6.5))
                .h_full()
                .flex()
                .justify_end()
                .border_l_1()
                .border_color(rgb(palette.ink))
                .when(fill_progress > 0., |panel| {
                    panel.child(
                        div()
                            .w(relative(fill_progress))
                            .h_full()
                            .bg(Hsla::from(rgb(palette.ink)).opacity(0.35 + 0.65 * fill_progress)),
                    )
                }),
        )
}

impl Workspace {
    pub(super) fn vocabulary_toggle(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let available = !self.shows_import_page();
        let open = available && self.vocabulary_open;
        let fill_progress = if available {
            self.vocabulary_progress()
        } else {
            0.
        };
        let label = self.locale.text(if !available {
            Text::VocabularyNeedsTranscript
        } else if open {
            Text::HideVocabulary
        } else {
            Text::ShowVocabulary
        });
        toolbar_icon_button(palette, "toggle-vocabulary", label)
            .child(vocabulary_toggle_icon(palette, fill_progress))
            .when(!available, |button| button.opacity(0.5).cursor_default())
            .when(available, |button| {
                button
                    .track_focus(&self.vocabulary_toggle_focus)
                    .tab_index(0)
                    .hover(move |style| style.bg(rgb(palette.hover)))
                    .active(move |style| style.bg(rgb(palette.highlight)))
                    .focus(move |style| style.border_1().border_color(rgb(palette.ink)))
                    .on_click(cx.listener(|view, event, window, cx| {
                        view.toggle_vocabulary_panel(window, cx);
                        if matches!(event, ClickEvent::Mouse(_)) {
                            window.focus(&view.focus, cx);
                        }
                    }))
            })
    }

    pub(super) fn vocabulary_drawer(&self, compact: bool, progress: f32, cx: &Context<Self>) -> Div {
        div()
            .w(px(drawer_width(compact, progress)))
            .h_full()
            .flex_shrink_0()
            .flex()
            .overflow_hidden()
            .child(self.vocabulary_panel(compact, cx))
    }

    fn vocabulary_panel(&self, compact: bool, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let primary_missing = self.primary_dictionary_missing();
        let primary_preparing = self.primary_dictionary_preparing();
        div()
            .w(px(panel_width(compact)))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(palette.panel))
            .border_l_1()
            .border_color(rgb(palette.line))
            .child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .py_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.locale.text(Text::Vocabulary)),
                    )
                    .child(
                        outline_button(
                            palette,
                            "vocabulary-export-anki",
                            self.locale.text(Text::ExportAnki),
                        )
                        .h(px(26.))
                        .px(px(8.))
                        .text_size(px(12.))
                        .on_click(cx.listener(|view, _, window, cx| {
                            let return_focus = Some(view.vocabulary_toggle_focus.clone());
                            view.open_anki_export_modal(return_focus, window, cx);
                        })),
                    ),
            )
            .when_some(self.vocabulary_error, |panel, error| {
                panel.child(self.vocabulary_storage_error(error, cx))
            })
            .when(primary_missing && !self.vocabulary.is_empty(), |panel| {
                panel.child(self.vocabulary_missing_dictionary_banner(cx))
            })
            .when(primary_preparing && !self.vocabulary.is_empty(), |panel| {
                panel.child(
                    div()
                        .mx_3()
                        .mb_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(palette.surface))
                        .border_1()
                        .border_color(rgb(palette.line))
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .child(self.locale.text(Text::DictionaryPreparing)),
                )
            })
            .child(
                div()
                    .id("vocabulary-cards")
                    .track_scroll(&self.vocabulary_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .pb_3()
                    .when(self.vocabulary.is_empty(), |cards| {
                        cards.child(
                            div()
                                .px_1()
                                .text_color(rgb(palette.muted))
                                .whitespace_normal()
                                .child(self.locale.text(Text::VocabularyEmpty)),
                        )
                    })
                    .children(
                        self.vocabulary
                            .iter()
                            .enumerate()
                            .map(|(index, card)| self.vocabulary_card(index, card, cx)),
                    ),
            )
    }

    fn vocabulary_missing_dictionary_banner(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let pack_title = self
            .locale
            .text(self.dictionary_language.primary_pack().title());
        div()
            .mx_3()
            .mb_2()
            .p_3()
            .rounded_md()
            .bg(rgb(palette.surface))
            .border_1()
            .border_color(rgb(palette.line))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.muted))
                    .whitespace_normal()
                    .child(
                        self.locale
                            .with_value(Text::DictionaryNotInstalledHint, pack_title),
                    ),
            )
            .child(
                div().flex().child(
                    outline_button(
                        palette,
                        "vocabulary-open-dict-settings",
                        self.locale.text(Text::OpenDictionarySettings),
                    )
                    .h(px(28.))
                    .px_3()
                    .text_size(px(12.))
                    .cursor_default()
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.open_settings(SettingsTab::Dictionary, None, window, cx);
                    })),
                ),
            )
    }

    fn vocabulary_card(&self, index: usize, card: &Card, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let entry = &card.entry;
        let lookup_term = entry.lookup_term();
        let position = card.lookup.position();
        let start = self
            .transcript
            .as_ref()
            .and_then(|doc| doc.word_at(position.0, position.1))
            .map(|word| word.start);
        let can_play = self.audio.is_some() && !self.history_media_in_use();
        let online_links = self.dictionary_language.online_dictionaries();

        div()
            .id(SharedString::from(format!(
                "vocabulary-card-{}-{}",
                position.0, position.1
            )))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(rgb(if self.vocabulary_selection == Some(position) {
                palette.outline
            } else {
                palette.line
            }))
            .bg(rgb(palette.surface))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .pt_1()
                            .text_size(px(12.))
                            .text_color(rgb(palette.vocabulary_number))
                            .child((index + 1).to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_normal()
                            .child(entry.word.clone()),
                    )
                    .child(self.vocabulary_delete_button(position, cx)),
            )
            .when_some(entry.matched_headword(), |card, headword| {
                card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .child(self.locale.with_value(Text::Headword, headword)),
                )
            })
            .child(match &entry.definition {
                Some(definition) => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(
                        definition
                            .senses
                            .iter()
                            .map(|sense| div().whitespace_normal().child(sense.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(palette.muted))
                            .whitespace_normal()
                            .child(definition.source_label),
                    ),
                None => {
                    let message = if self.primary_dictionary_loading() {
                        Text::DictionaryLoading
                    } else if self.primary_dictionary_missing() {
                        Text::DictionaryNotDownloaded
                    } else {
                        Text::NoDefinition
                    };
                    div()
                        .text_color(rgb(palette.muted))
                        .whitespace_normal()
                        .child(self.locale.text(message))
                }
            })
            .when(!card.suggestions.is_empty(), |card_el| {
                card_el.child(self.vocabulary_phrase_suggestions(
                    position,
                    &card.suggestions,
                    cx,
                ))
            })
            .when_some(start, |card, start| {
                card.child(
                    outline_button(
                        palette,
                        "play-vocabulary-word",
                        self.locale.with_value(Text::PlayAt, timestamp(start)),
                    )
                    .tab_stop(can_play)
                    .when(!can_play, |button| button.opacity(0.5))
                    .when(can_play, |button| {
                        button.on_click(cx.listener(move |view, _, _, cx| {
                            view.play_vocabulary_word(position, cx);
                        }))
                    }),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(online_links.iter().filter_map(|&dict| {
                        let url = dict.url_for(lookup_term)?;
                        Some(self.online_dictionary_link(position, dict, url.to_string()))
                    })),
            )
    }

    fn vocabulary_phrase_suggestions(
        &self,
        position: (usize, usize),
        suggestions: &[PhraseSuggestion],
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette();
        let can_upgrade = self.can_import() && !self.saving_document;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.muted))
                    .child(self.locale.text(Text::PhraseSuggestions)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(suggestions.iter().enumerate().map(|(chip_index, suggestion)| {
                        self.vocabulary_phrase_chip(
                            position,
                            chip_index,
                            suggestion,
                            can_upgrade,
                            cx,
                        )
                    })),
            )
    }

    fn vocabulary_phrase_chip(
        &self,
        position: (usize, usize),
        chip_index: usize,
        suggestion: &PhraseSuggestion,
        can_upgrade: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette();
        let span = suggestion.span;
        let id = SharedString::from(format!(
            "phrase-suggestion-{}-{}-{}",
            position.0, position.1, chip_index
        ));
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
            .tab_stop(can_upgrade)
            .tooltip(move |_, cx| text_tooltip(tip.clone(), palette, cx))
            .when(!can_upgrade, |chip| chip.opacity(0.5))
            .when(can_upgrade, |chip| {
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
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.upgrade_vocabulary_to_phrase(position, span, window, cx);
                    cx.notify();
                }))
            })
            .child(suggestion.label())
    }

    fn online_dictionary_link(
        &self,
        position: (usize, usize),
        dict: OnlineDictionary,
        url: String,
    ) -> Stateful<Div> {
        let palette = self.palette();
        let id = SharedString::from(format!(
            "open-dict-{}-{}-{}",
            dict.id, position.0, position.1
        ));
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(5.))
            .px(px(7.))
            .py(px(3.))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(palette.line))
            .bg(rgb(palette.surface))
            .cursor_pointer()
            .tab_index(0)
            .hover(move |style| {
                style
                    .bg(rgb(palette.hover))
                    .border_color(rgb(palette.outline))
            })
            .focus(move |style| style.border_color(rgb(palette.ink)))
            .on_click(move |_, _, cx| cx.open_url(&url))
            .child(
                div()
                    .px(px(4.))
                    .py(px(1.))
                    .rounded(px(3.))
                    .bg(rgb(palette.panel))
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.ink))
                    .child(dict.badge(self.locale)),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.muted))
                    .child(self.locale.text(dict.name)),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(palette.muted))
                    .child("↗"),
            )
    }

    fn vocabulary_delete_button(
        &self,
        position: (usize, usize),
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette();
        let can_delete = self.can_import();
        let label = self.locale.text(Text::DeleteVocabularyCard);
        button(palette, "delete-vocabulary-word", "×", false)
            .size(px(24.))
            .px_0()
            .text_size(px(17.))
            .text_color(rgb(palette.danger))
            .tab_index(0)
            .tab_stop(can_delete)
            .focus(|style| style.bg(rgb(palette.hover)))
            .tooltip(move |_, cx| text_tooltip(label.into(), palette, cx))
            .when(!can_delete, |button| button.opacity(0.5).cursor_default())
            .when(can_delete, |button| {
                button.on_click(cx.listener(move |view, _, window, cx| {
                    if view.can_import() {
                        view.delete_vocabulary(position, window, cx);
                        cx.notify();
                    }
                }))
            })
    }

    fn vocabulary_storage_error(&self, error: StorageError, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        div()
            .mx_4()
            .text_color(rgb(palette.danger))
            .child(self.locale.text(error.message()))
            .when(!matches!(error, StorageError::Delete), |notice| {
                notice.child(
                    button(
                        palette,
                        "retry-vocabulary",
                        self.locale.text(Text::Retry),
                        false,
                    )
                    .tab_index(0)
                    .focus(|style| style.bg(rgb(palette.hover)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        match error {
                            StorageError::Load => view.load_vocabulary(cx),
                            StorageError::Save => view.save_vocabulary(cx),
                            StorageError::Delete => {}
                        }
                        cx.notify();
                    })),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{drawer_width, panel_width};

    #[test]
    fn drawer_width_scales_and_clamps_panel_width() {
        assert_eq!(drawer_width(false, 0.), 0.);
        assert_eq!(drawer_width(false, -0.2), 0.);
        assert_eq!(drawer_width(false, 0.5), panel_width(false) / 2.);
        assert_eq!(drawer_width(false, 1.), panel_width(false));
        assert_eq!(drawer_width(false, 1.4), panel_width(false));
        assert_eq!(drawer_width(true, 1.), panel_width(true));
    }
}
