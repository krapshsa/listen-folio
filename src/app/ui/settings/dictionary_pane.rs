use super::section_heading;
use crate::{
    app::{
        Workspace,
        dictionary::{DictionaryLanguage, DictionaryPack, PackStatus},
        ui::{
            DownloadProgress, button, outline_button,
            preferences::{option_card_base, save_error_text},
            radio_dot,
            sidebar::{
                Tone,
                status::{detail_note, format_transfer, labeled_progress_row},
            },
        },
    },
    i18n::{Locale, Text},
};
use gpui::{prelude::*, *};

impl Workspace {
    pub(super) fn dictionary_settings_pane(&self, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        div()
            .flex()
            .flex_col()
            .gap_7()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section_heading(
                        palette,
                        self.locale.text(Text::DictionaryLanguage),
                        self.locale.text(Text::DictionaryLanguageHint),
                    ))
                    .child(self.dictionary_language_picker(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section_heading(
                        palette,
                        self.locale.text(Text::OfflineDictionaries),
                        self.locale.text(Text::OfflineDictionariesHint),
                    ))
                    .child(
                        div().children(
                            DictionaryPack::ALL
                                .into_iter()
                                .map(|pack| self.dictionary_pack_row(pack, cx)),
                        ),
                    ),
            )
    }

    fn dictionary_language_picker(&self, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(
                DictionaryLanguage::ALL
                    .into_iter()
                    .map(|language| self.dictionary_language_option(language, cx)),
            )
            .when(self.dictionary_language_save_failed, |picker| {
                picker.child(save_error_text(
                    palette,
                    self.locale.text(Text::DictionaryLanguageSaveFailed),
                ))
            })
    }

    fn dictionary_language_option(
        &self,
        language: DictionaryLanguage,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.theme.palette();
        let selected = self.dictionary_language == language;
        let id = SharedString::from(format!("settings-dict-lang-{}", language.id()));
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
                            .when(selected, |label| label.font_weight(FontWeight::MEDIUM))
                            .child(self.locale.text(language.title())),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(palette.muted))
                            .whitespace_normal()
                            .child(self.locale.text(language.hint())),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| view.select_dictionary_language(language, cx)))
    }

    fn dictionary_pack_row(&self, pack: DictionaryPack, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        let status = self.dictionary_packs[pack as usize];
        let (label, tone, progress) = pack_progress_status(self.locale, status);
        let header_status = progress.is_none().then_some(label.as_str());
        let title = self.locale.text(pack.title());
        let action = self.dictionary_pack_action(pack, status, cx);

        div()
            .border_b_1()
            .border_color(rgb(palette.line))
            .child(
                div()
                    .py_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(palette.muted))
                                            .child(pack.size_label()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.muted))
                                    .whitespace_normal()
                                    .child(self.locale.text(pack.description())),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(palette.muted))
                                    .whitespace_normal()
                                    .child(pack.license_label()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .when_some(header_status, |trailing, status_text| {
                                trailing.child(
                                    div()
                                        .text_color(tone.color(palette))
                                        .text_size(px(12.))
                                        .child(status_text.to_owned()),
                                )
                            })
                            .when_some(action, |trailing, control| trailing.child(control)),
                    ),
            )
            .when_some(progress, |row, state| {
                row.child(labeled_progress_row(palette, title, label, state))
            })
            .when(status == PackStatus::Failed, |row| {
                row.child(detail_note(
                    palette,
                    self.locale.with_value(Text::DictionaryPackFailed, title),
                ))
            })
            .when(self.dictionary_pack_remove_error == Some(pack), |row| {
                row.child(detail_note(
                    palette,
                    self.locale
                        .with_value(Text::DictionaryPackRemoveFailed, title),
                ))
            })
    }

    fn dictionary_pack_action(
        &self,
        pack: DictionaryPack,
        status: PackStatus,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let palette = self.theme.palette();
        match status {
            PackStatus::Missing | PackStatus::Failed => {
                let id = SharedString::from(format!("settings-download-dict-{}", pack.id()));
                let text = if status == PackStatus::Failed {
                    Text::RetryDownload
                } else {
                    Text::Download
                };
                Some(
                    outline_button(palette, id, self.locale.text(text))
                        .h(px(28.))
                        .px_3()
                        .text_size(px(12.))
                        .cursor_default()
                        .on_click(
                            cx.listener(move |view, _, _, cx| view.download_dictionary_pack(pack, cx)),
                        ),
                )
            }
            PackStatus::Ready => {
                let id = SharedString::from(format!("settings-remove-dict-{}", pack.id()));
                Some(
                    button(palette, id, self.locale.text(Text::RemoveModel), false)
                        .h(px(26.))
                        .px_2()
                        .cursor_default()
                        .tab_index(0)
                        .focus(move |style| style.bg(rgb(palette.hover)))
                        .text_size(px(12.))
                        .text_color(rgb(palette.danger))
                        .on_click(
                            cx.listener(move |view, _, _, cx| view.remove_dictionary_pack(pack, cx)),
                        ),
                )
            }
            PackStatus::Checking | PackStatus::Downloading(..) | PackStatus::Indexing => None,
        }
    }
}

fn pack_progress_status(
    locale: Locale,
    status: PackStatus,
) -> (String, Tone, Option<DownloadProgress>) {
    let (label, tone) = match status {
        PackStatus::Checking => (Text::Checking, Tone::Neutral),
        PackStatus::Missing => (Text::ModelMissing, Tone::Neutral),
        PackStatus::Ready => (Text::Downloaded, Tone::Ready),
        PackStatus::Failed => (Text::ToolDownloadFailed, Tone::Attention),
        PackStatus::Indexing => {
            return (
                locale.text(Text::Indexing).into(),
                Tone::Neutral,
                Some(DownloadProgress::Indeterminate),
            );
        }
        PackStatus::Downloading(0, None) => {
            return (
                locale.text(Text::Preparing).into(),
                Tone::Neutral,
                Some(DownloadProgress::Indeterminate),
            );
        }
        PackStatus::Downloading(bytes, total) => {
            let (label, progress) = format_transfer(locale, bytes, total);
            return (label, Tone::Neutral, Some(progress));
        }
    };
    (locale.text(label).into(), tone, None)
}
