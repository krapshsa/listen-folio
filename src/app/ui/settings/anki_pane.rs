use super::section_heading;
use crate::{
    app::{
        Workspace,
        anki::{
            AnkiSettings, CardAccent, CardFontSize, CardPreset, CardStyleTheme, PreviewCard,
            SentenceParts,
        },
        theme::{Palette, Theme},
        ui::{
            checkbox_box, outline_button,
            preferences::{option_card_base, save_error_text},
            radio_dot,
        },
    },
    i18n::Text,
};
use gpui::{prelude::*, *};

impl Workspace {
    pub(super) fn anki_settings_pane(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let is_default = self.anki_settings == AnkiSettings::default();
        let preview_card = self.anki_preview_card();

        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(section_heading(
                        palette,
                        self.locale.text(Text::AnkiCardStyle),
                        self.locale.text(Text::AnkiCardStyleHint),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(!is_default, |actions| {
                                actions.child(
                                    outline_button(
                                        palette,
                                        "anki-reset-defaults",
                                        self.locale.text(Text::AnkiResetDefaults),
                                    )
                                    .h(px(28.))
                                    .px_3()
                                    .text_size(px(12.))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.reset_anki_settings(cx);
                                    })),
                                )
                            })
                            .child(
                                outline_button(
                                    palette,
                                    "anki-settings-export-now",
                                    self.locale.text(Text::ExportAnki),
                                )
                                .h(px(28.))
                                .px_3()
                                .text_size(px(12.))
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.commit_anki_deck_name(cx);
                                    view.close_settings(window, cx);
                                    view.open_anki_export_modal(
                                        Some(view.settings_button_focus.clone()),
                                        window,
                                        cx,
                                    );
                                })),
                            ),
                    ),
            )
            .when(self.anki_settings_save_failed, |pane| {
                pane.child(save_error_text(
                    palette,
                    self.locale.text(Text::AnkiSettingsSaveFailed),
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap_5()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.))
                            .flex()
                            .flex_col()
                            .gap_5()
                            .child(self.anki_preset_section(palette, cx))
                            .child(self.anki_fields_section(palette, cx))
                            .child(self.anki_appearance_section(palette, cx))
                            .child(self.anki_deck_section(palette, cx)),
                    )
                    .child(self.anki_preview_column(palette, &preview_card, cx)),
            )
    }

    fn anki_preview_card(&self) -> PreviewCard {
        if let (Some(card), Some(document)) = (self.vocabulary.first(), self.transcript.as_deref()) {
            PreviewCard::from_vocabulary(card, document, self.document_title())
        } else {
            PreviewCard::sample(self.locale)
        }
    }

    fn anki_preset_section(&self, palette: Palette, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(group_label(palette, self.locale.text(Text::AnkiCardPreset)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(CardPreset::ALL.into_iter().map(|preset| {
                        let selected = self.anki_settings.preset == preset;
                        let id = SharedString::from(format!("anki-preset-{}", preset.id()));
                        option_card_base(palette, id, selected)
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
                                            .when(selected, |label| {
                                                label.font_weight(FontWeight::MEDIUM)
                                            })
                                            .child(self.locale.text(preset.title())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(palette.muted))
                                            .whitespace_normal()
                                            .child(self.locale.text(preset.hint())),
                                    ),
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.update_anki_settings(
                                    |settings| settings.preset = preset,
                                    cx,
                                );
                            }))
                    })),
            )
    }

    fn anki_fields_section(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let sentence_locked = self.anki_settings.preset.requires_sentence();
        let show_sentence = self.anki_settings.show_sentence || sentence_locked;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(group_label(palette, self.locale.text(Text::AnkiCardFields)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        toggle_row(
                            palette,
                            "anki-toggle-sentence",
                            self.locale.text(Text::AnkiShowSentence),
                            show_sentence,
                            sentence_locked,
                        )
                        .when(!sentence_locked, |row| {
                            row.on_click(cx.listener(|view, _, _, cx| {
                                view.update_anki_settings(
                                    |settings| settings.show_sentence = !settings.show_sentence,
                                    cx,
                                );
                            }))
                        }),
                    )
                    .child(
                        toggle_row(
                            palette,
                            "anki-toggle-highlight",
                            self.locale.text(Text::AnkiHighlightWord),
                            self.anki_settings.highlight_word,
                            false,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.update_anki_settings(
                                |settings| settings.highlight_word = !settings.highlight_word,
                                cx,
                            );
                        })),
                    )
                    .child(
                        toggle_row(
                            palette,
                            "anki-toggle-headword",
                            self.locale.text(Text::AnkiShowHeadword),
                            self.anki_settings.show_headword,
                            false,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.update_anki_settings(
                                |settings| settings.show_headword = !settings.show_headword,
                                cx,
                            );
                        })),
                    )
                    .child(
                        toggle_row(
                            palette,
                            "anki-toggle-source",
                            self.locale.text(Text::AnkiShowSource),
                            self.anki_settings.show_source,
                            false,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.update_anki_settings(
                                |settings| settings.show_source = !settings.show_source,
                                cx,
                            );
                        })),
                    ),
            )
    }

    fn anki_appearance_section(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let preview_dark = self.anki_preview_dark();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(group_label(palette, self.locale.text(Text::AnkiAppearance)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(field_sublabel(palette, self.locale.text(Text::AnkiLayoutTheme)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(CardStyleTheme::ALL.into_iter().map(|theme| {
                                let selected = self.anki_settings.theme == theme;
                                pill_choice(
                                    palette,
                                    SharedString::from(format!("anki-theme-{}", theme.id())),
                                    self.locale.text(theme.title()),
                                    selected,
                                    None,
                                )
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.update_anki_settings(
                                        |settings| settings.theme = theme,
                                        cx,
                                    );
                                }))
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(field_sublabel(palette, self.locale.text(Text::AnkiFontSize)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(CardFontSize::ALL.into_iter().map(|size| {
                                let selected = self.anki_settings.font_size == size;
                                pill_choice(
                                    palette,
                                    SharedString::from(format!("anki-font-{}", size.id())),
                                    self.locale.text(size.title()),
                                    selected,
                                    None,
                                )
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.update_anki_settings(
                                        |settings| settings.font_size = size,
                                        cx,
                                    );
                                }))
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(field_sublabel(palette, self.locale.text(Text::AnkiAccentColor)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(CardAccent::ALL.into_iter().map(|accent| {
                                let selected = self.anki_settings.accent == accent;
                                let swatch = if preview_dark {
                                    accent.dark_hex()
                                } else {
                                    accent.light_hex()
                                };
                                pill_choice(
                                    palette,
                                    SharedString::from(format!("anki-accent-{}", accent.id())),
                                    self.locale.text(accent.title()),
                                    selected,
                                    Some(swatch),
                                )
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.update_anki_settings(
                                        |settings| settings.accent = accent,
                                        cx,
                                    );
                                }))
                            })),
                    ),
            )
    }

    fn anki_deck_section(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let draft = self.anki_deck_input.read(cx).text().trim();
        let dirty = draft != self.anki_settings.effective_deck_name();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(group_label(palette, self.locale.text(Text::AnkiDeckSection)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(32.))
                            .px_3()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(palette.outline))
                            .bg(rgb(palette.surface))
                            .flex()
                            .items_center()
                            .child(self.anki_deck_input.clone()),
                    )
                    .when(dirty, |row| {
                        row.child(
                            outline_button(
                                palette,
                                "anki-save-deck-name",
                                self.locale.text(Text::Save),
                            )
                            .h(px(32.))
                            .px_3()
                            .text_size(px(12.))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.commit_anki_deck_name(cx);
                            })),
                        )
                    }),
            )
            .child(
                toggle_row(
                    palette,
                    "anki-toggle-subdeck",
                    self.locale.text(Text::AnkiSubdeckPerTranscript),
                    self.anki_settings.subdeck_per_transcript,
                    false,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.update_anki_settings(
                        |settings| {
                            settings.subdeck_per_transcript = !settings.subdeck_per_transcript
                        },
                        cx,
                    );
                })),
            )
    }

    fn anki_preview_column(
        &self,
        palette: Palette,
        sample: &PreviewCard,
        cx: &Context<Self>,
    ) -> Div {
        let dark = self.anki_preview_dark();
        let showing_back = self.anki_preview_back;
        let deck_example = self.anki_settings.deck_for_transcript(&sample.source_title);

        div()
            .w(px(300.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(group_label(palette, self.locale.text(Text::AnkiPreview)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(segmented_pair(
                                palette,
                                ("anki-preview-front", self.locale.text(Text::AnkiFront)),
                                ("anki-preview-back", self.locale.text(Text::AnkiBack)),
                                showing_back,
                                cx.listener(|view, _, _, cx| {
                                    view.anki_preview_back = false;
                                    cx.notify();
                                }),
                                cx.listener(|view, _, _, cx| {
                                    view.anki_preview_back = true;
                                    cx.notify();
                                }),
                            ))
                            .child(segmented_pair(
                                palette,
                                ("anki-preview-light", self.locale.text(Text::AnkiLight)),
                                ("anki-preview-dark", self.locale.text(Text::AnkiDark)),
                                dark,
                                cx.listener(|view, _, _, cx| {
                                    view.anki_preview_dark = Some(false);
                                    cx.notify();
                                }),
                                cx.listener(|view, _, _, cx| {
                                    view.anki_preview_dark = Some(true);
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(render_card_preview(
                &self.anki_settings,
                sample,
                PreviewState {
                    showing_back,
                    dark,
                },
            ))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.muted))
                    .whitespace_normal()
                    .child(self.locale.with_value(Text::AnkiDeckPreview, &deck_example)),
            )
    }

    fn anki_preview_dark(&self) -> bool {
        self.anki_preview_dark
            .unwrap_or(matches!(self.theme, Theme::Dark))
    }
}

#[derive(Clone, Copy)]
struct PreviewState {
    showing_back: bool,
    dark: bool,
}

#[derive(Clone, Copy)]
struct PreviewStyle {
    palette: Palette,
    accent_hex: u32,
    tint: Hsla,
    centered: bool,
    compact: bool,
    dark: bool,
    highlight_word: bool,
    base_px: f32,
    word_px: f32,
}

impl PreviewStyle {
    fn from_settings(settings: &AnkiSettings, dark: bool) -> Self {
        let palette = if dark {
            Theme::Dark.palette()
        } else {
            Theme::Light.palette()
        };
        let accent_hex = if dark {
            settings.accent.dark_hex()
        } else {
            settings.accent.light_hex()
        };
        let scale = 0.82;
        Self {
            palette,
            accent_hex,
            tint: Hsla::from(rgb(accent_hex)).opacity(if dark { 0.18 } else { 0.12 }),
            centered: settings.theme == CardStyleTheme::Classic,
            compact: settings.theme == CardStyleTheme::Compact,
            dark,
            highlight_word: settings.highlight_word,
            base_px: settings.font_size.base_px() * scale,
            word_px: settings.font_size.word_px() * scale,
        }
    }

    fn sub_word_px(self) -> f32 {
        (self.word_px * 0.75).max(14.)
    }
}

fn render_card_preview(
    settings: &AnkiSettings,
    sample: &PreviewCard,
    state: PreviewState,
) -> Div {
    let style = PreviewStyle::from_settings(settings, state.dark);
    let show_source = settings.show_source && !sample.source_title.is_empty();
    let show_headword = settings.show_headword && sample.headword.is_some();

    let mut card = div()
        .w_full()
        .p(px(if style.compact { 14. } else { 18. }))
        .rounded(px(if style.compact { 8. } else { 12. }))
        .bg(rgb(if style.dark {
            style.palette.panel
        } else {
            style.palette.surface
        }))
        .border_1()
        .border_color(rgb(style.palette.line))
        .text_color(rgb(style.palette.ink))
        .text_size(px(style.base_px))
        .flex()
        .flex_col()
        .when(style.centered, |card| card.items_center().text_center());

    match (settings.preset, state.showing_back) {
        (CardPreset::WordFirst, false) => {
            card = card.child(preview_word(&sample.word, style.word_px, style.accent_hex));
            if settings.show_sentence {
                card = card.child(preview_sentence(&sample.sentence, style, false, false));
            }
        }
        (CardPreset::WordFirst, true) => {
            card = card.child(preview_word(&sample.word, style.word_px, style.accent_hex));
            if show_headword && let Some(headword) = &sample.headword {
                card = card.child(preview_headword(headword, style.palette));
            }
            card = card
                .child(preview_divider(style.palette))
                .child(preview_definitions(sample, style.palette));
            if settings.show_sentence {
                card = card.child(preview_sentence(&sample.sentence, style, false, false));
            }
            if show_source {
                card = card.child(preview_source(sample, style.palette));
            }
        }
        (CardPreset::SentenceFirst, false) => {
            card = card.child(preview_sentence(&sample.sentence, style, false, true));
            if show_source {
                card = card.child(preview_source(sample, style.palette));
            }
        }
        (CardPreset::Cloze, false) => {
            card = card.child(preview_sentence(&sample.sentence, style, true, true));
            if show_source {
                card = card.child(preview_source(sample, style.palette));
            }
        }
        (CardPreset::SentenceFirst | CardPreset::Cloze, true) => {
            card = card
                .child(preview_sentence(&sample.sentence, style, false, true))
                .child(preview_divider(style.palette))
                .child(preview_word(&sample.word, style.sub_word_px(), style.accent_hex));
            if show_headword && let Some(headword) = &sample.headword {
                card = card.child(preview_headword(headword, style.palette));
            }
            card = card.child(div().mt_2().w_full().child(preview_definitions(sample, style.palette)));
            if show_source {
                card = card.child(preview_source(sample, style.palette));
            }
        }
    }

    div()
        .w_full()
        .min_h(px(230.))
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(rgb(style.palette.line))
        .bg(rgb(if style.dark {
            style.palette.surface
        } else {
            style.palette.panel
        }))
        .flex()
        .items_center()
        .justify_center()
        .child(card)
}

fn preview_word(word: &str, size_px: f32, accent_hex: u32) -> Div {
    div()
        .text_size(px(size_px))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(accent_hex))
        .whitespace_normal()
        .child(word.to_owned())
}

fn preview_headword(headword: &str, palette: Palette) -> Div {
    div()
        .mt_1()
        .text_size(px(11.5))
        .text_color(rgb(palette.muted))
        .child(format!("→ {headword}"))
}

fn preview_divider(palette: Palette) -> Div {
    div().w_full().h(px(1.)).my_3().bg(rgb(palette.line))
}

fn preview_sentence(parts: &SentenceParts, style: PreviewStyle, cloze: bool, main: bool) -> Div {
    let mut sentence = div()
        .w_full()
        .when(!main, |el| {
            el.mt_3()
                .p_2()
                .rounded_md()
                .bg(rgb(if style.dark {
                    style.palette.surface
                } else {
                    style.palette.panel
                }))
        })
        .text_size(px(if main {
            style.base_px * 1.08
        } else {
            style.base_px * 0.94
        }))
        .flex()
        .flex_wrap()
        .when(style.centered, |el| el.justify_center())
        .items_baseline();

    if !parts.before.is_empty() {
        sentence = sentence.child(div().whitespace_normal().child(parts.before.clone()));
    }
    if cloze {
        sentence = sentence.child(
            div()
                .px_2()
                .mx(px(2.))
                .border_b_2()
                .border_color(rgb(style.accent_hex))
                .text_color(rgb(style.accent_hex))
                .font_weight(FontWeight::SEMIBOLD)
                .child("_____"),
        );
    } else if style.highlight_word {
        sentence = sentence.child(
            div()
                .px(px(4.))
                .rounded(px(4.))
                .bg(style.tint)
                .text_color(rgb(style.accent_hex))
                .font_weight(FontWeight::SEMIBOLD)
                .child(parts.target.clone()),
        );
    } else {
        sentence = sentence.child(div().child(parts.target.clone()));
    }
    if !parts.after.is_empty() {
        sentence = sentence.child(div().whitespace_normal().child(parts.after.clone()));
    }
    sentence
}

fn preview_definitions(sample: &PreviewCard, palette: Palette) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .children(
            sample
                .senses
                .iter()
                .take(3)
                .map(|sense| div().whitespace_normal().child(sense.clone())),
        )
        .when_some(sample.dictionary_source, |defs, src| {
            defs.child(
                div()
                    .mt_1()
                    .text_size(px(11.))
                    .text_color(rgb(palette.muted))
                    .child(src),
            )
        })
}

fn preview_source(sample: &PreviewCard, palette: Palette) -> Div {
    let text = if sample.timestamp.is_empty() {
        sample.source_title.clone()
    } else {
        format!("{} · {}", sample.source_title, sample.timestamp)
    };
    div()
        .mt_3()
        .text_size(px(11.))
        .text_color(rgb(palette.muted))
        .whitespace_normal()
        .child(text)
}

fn group_label(palette: Palette, text: &'static str) -> Div {
    div()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.ink))
        .child(text)
}

fn field_sublabel(palette: Palette, text: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(palette.muted))
        .child(text)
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

fn pill_choice(
    palette: Palette,
    id: SharedString,
    label: &'static str,
    selected: bool,
    swatch_hex: Option<u32>,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px_3()
        .rounded_md()
        .border_1()
        .border_color(rgb(if selected {
            palette.outline
        } else {
            palette.line
        }))
        .bg(rgb(if selected {
            palette.panel
        } else {
            palette.surface
        }))
        .text_size(px(12.))
        .text_color(rgb(if selected { palette.ink } else { palette.muted }))
        .when(selected, |pill| pill.font_weight(FontWeight::MEDIUM))
        .when(!selected, |pill| {
            pill.hover(move |style| style.bg(rgb(palette.hover)))
        })
        .cursor_default()
        .tab_index(0)
        .focus(move |style| style.border_color(rgb(palette.ink)))
        .flex()
        .items_center()
        .gap(px(6.))
        .when_some(swatch_hex, |pill, hex| {
            pill.child(div().size(px(8.)).rounded_full().bg(rgb(hex)))
        })
        .child(label)
}

fn segmented_pair(
    palette: Palette,
    left: (&'static str, &'static str),
    right: (&'static str, &'static str),
    right_selected: bool,
    on_left: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_right: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let segment = |id: &'static str, label: &'static str, active: bool| {
        div()
            .id(id)
            .h(px(24.))
            .px_2()
            .rounded(px(4.))
            .cursor_default()
            .tab_index(0)
            .text_size(px(11.5))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(gpui::transparent_black())
            .focus(move |style| style.border_color(rgb(palette.muted)))
            .when(active, |btn| {
                btn.bg(rgb(palette.surface))
                    .text_color(rgb(palette.ink))
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |btn| {
                btn.text_color(rgb(palette.muted))
                    .hover(move |style| style.text_color(rgb(palette.ink)))
            })
            .child(label)
    };
    div()
        .p(px(2.))
        .rounded_md()
        .bg(rgb(palette.panel))
        .border_1()
        .border_color(rgb(palette.line))
        .flex()
        .items_center()
        .child(segment(left.0, left.1, !right_selected).on_click(on_left))
        .child(segment(right.0, right.1, right_selected).on_click(on_right))
}
