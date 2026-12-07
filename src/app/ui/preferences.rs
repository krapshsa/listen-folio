use super::{Palette, Workspace, radio_dot};
use crate::{
    app_dirs,
    i18n::{Locale, Text},
};
use gpui::{prelude::*, *};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum RadialStyle {
    #[default]
    Labeled,
    Compact,
}

impl RadialStyle {
    pub(super) const ALL: [Self; 2] = [Self::Labeled, Self::Compact];

    const fn id(self) -> &'static str {
        match self {
            Self::Labeled => "labeled",
            Self::Compact => "compact",
        }
    }

    const fn title(self) -> Text {
        match self {
            Self::Labeled => Text::RadialLabeled,
            Self::Compact => Text::RadialCompact,
        }
    }

    const fn hint(self) -> Text {
        match self {
            Self::Labeled => Text::RadialLabeledHint,
            Self::Compact => Text::RadialCompactHint,
        }
    }

    pub(in crate::app) fn preferred() -> Self {
        match app_dirs::config_dir().and_then(|dir| Self::load(&dir)) {
            Ok(style) => style,
            Err(error) => {
                log::warn!(target: "settings", "Could not read radial menu style: {error}");
                Self::default()
            }
        }
    }

    fn save(self) -> io::Result<()> {
        self.save_to(&app_dirs::config_dir()?)
    }

    fn load(directory: &Path) -> io::Result<Self> {
        match fs::read_to_string(directory.join("radial-menu")) {
            Ok(saved) => Ok(Self::ALL
                .into_iter()
                .find(|style| style.id() == saved.trim())
                .unwrap_or_default()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn save_to(self, directory: &Path) -> io::Result<()> {
        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(self.id().as_bytes())?;
        file.persist(directory.join("radial-menu"))?;
        Ok(())
    }
}

impl Workspace {
    pub(super) fn language_settings_picker(&self, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(Locale::ALL.into_iter().map(|locale| self.language_option(locale, cx)))
            .when(self.language_save_failed, |picker| {
                picker.child(save_error_text(
                    palette,
                    self.locale.text(Text::LanguageSaveFailed),
                ))
            })
    }

    pub(super) fn radial_style_settings_picker(&self, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(
                RadialStyle::ALL
                    .into_iter()
                    .map(|style| self.radial_style_option(style, cx)),
            )
            .when(self.radial_style_save_failed, |picker| {
                picker.child(save_error_text(
                    palette,
                    self.locale.text(Text::RadialStyleSaveFailed),
                ))
            })
    }

    fn language_option(&self, locale: Locale, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.theme.palette();
        let selected = self.locale == locale;
        let id = SharedString::from(format!("settings-language-{}", locale.tag()));
        option_card_base(palette, id, selected)
            .items_center()
            .child(radio_dot(palette, selected))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(palette.ink))
                    .when(selected, |label| label.font_weight(FontWeight::MEDIUM))
                    .child(locale.name()),
            )
            .on_click(cx.listener(move |view, _, _, cx| view.select_locale(locale, cx)))
    }

    fn radial_style_option(&self, style: RadialStyle, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.theme.palette();
        let selected = self.radial_style == style;
        let id = SharedString::from(format!("settings-radial-style-{}", style.id()));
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
                            .child(self.locale.text(style.title())),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(palette.muted))
                            .whitespace_normal()
                            .child(self.locale.text(style.hint())),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| view.select_radial_style(style, cx)))
    }

    fn select_locale(&mut self, locale: Locale, cx: &mut Context<Self>) {
        if locale == self.locale {
            if self.language_save_failed {
                self.language_save_failed = false;
                cx.notify();
            }
            return;
        }
        if let Err(error) = locale.save() {
            log::warn!(target: "settings", "Could not save interface language: {error}");
            self.language_save_failed = true;
            cx.notify();
            return;
        }
        self.locale = locale;
        self.language_save_failed = false;
        for (input, message) in [
            (&self.url_input, Text::UrlPlaceholder),
            (&self.preview_title_input, Text::PreviewTitlePlaceholder),
            (&self.word_input, Text::CorrectionPlaceholder),
            (&self.rename_input, Text::RenamePlaceholder),
            (&self.anki_deck_input, Text::AnkiDeckPlaceholder),
        ] {
            input.update(cx, |input, cx| {
                input.set_placeholder(locale.text(message), cx)
            });
        }
        cx.notify();
    }

    fn select_radial_style(&mut self, style: RadialStyle, cx: &mut Context<Self>) {
        if style == self.radial_style {
            if self.radial_style_save_failed {
                self.radial_style_save_failed = false;
                cx.notify();
            }
            return;
        }
        if let Err(error) = style.save() {
            log::warn!(target: "settings", "Could not save radial menu style: {error}");
            self.radial_style_save_failed = true;
            cx.notify();
            return;
        }
        self.radial_style = style;
        self.radial_style_save_failed = false;
        cx.notify();
    }
}

pub(super) fn option_card_base(palette: Palette, id: SharedString, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(if selected {
            palette.outline
        } else {
            palette.line
        }))
        .when(selected, |row| row.bg(rgb(palette.panel)))
        .when(!selected, |row| {
            row.hover(move |style| style.bg(rgb(palette.hover)))
                .active(move |style| style.bg(rgb(palette.highlight)))
        })
        .cursor_default()
        .tab_index(0)
        .focus(move |style| style.border_color(rgb(palette.ink)))
        .flex()
        .gap_2()
}

pub(super) fn save_error_text(palette: Palette, message: &'static str) -> Div {
    div()
        .pt_1()
        .text_size(px(12.))
        .text_color(rgb(palette.danger))
        .whitespace_normal()
        .child(message)
}

#[cfg(test)]
mod tests {
    use super::RadialStyle;
    use std::{fs, io};

    #[test]
    fn radial_style_preference_round_trips_all_variants() -> io::Result<()> {
        let sandbox = tempfile::tempdir()?;
        let config = sandbox.path().join("config");
        for style in RadialStyle::ALL {
            style.save_to(&config)?;
            assert_eq!(RadialStyle::load(&config)?, style);
        }
        Ok(())
    }

    #[test]
    fn missing_or_unknown_radial_style_defaults_to_labeled() -> io::Result<()> {
        let config = tempfile::tempdir()?;
        assert_eq!(RadialStyle::load(config.path())?, RadialStyle::Labeled);
        fs::write(config.path().join("radial-menu"), "unknown")?;
        assert_eq!(RadialStyle::load(config.path())?, RadialStyle::Labeled);
        Ok(())
    }
}
