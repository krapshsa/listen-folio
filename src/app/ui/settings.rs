mod anki_pane;
mod dictionary_pane;
mod update_pane;

use super::{
    Palette, modal_backdrop, modal_header, outline_button,
    sidebar::{SettingsTab, Tone},
    toolbar_icon_button,
};
use crate::{
    app::{AppUpdateState, Model, Workspace},
    i18n::Text,
    import::{Tool, ToolStatus},
};
use gpui::{prelude::*, *};

impl Workspace {
    pub(super) fn settings_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let (tooltip, dot_color): (SharedString, Option<u32>) = match &self.app_update {
            AppUpdateState::Available(release) => (
                self.locale
                    .with_value(Text::SettingsUpdateAvailableTip, &release.version)
                    .into(),
                Some(palette.review),
            ),
            AppUpdateState::ReadyToRestart { staged, .. } => (
                self.locale
                    .with_value(Text::SettingsUpdateReadyTip, &staged.version)
                    .into(),
                Some(palette.ready),
            ),
            _ => (self.locale.text(Text::OpenSettings).into(), None),
        };
        toolbar_icon_button(palette, "open-settings", tooltip, true)
            .relative()
            .track_focus(&self.settings_button_focus)
            .child(menu_icon(palette))
            .when_some(dot_color, |button, color| {
                button.child(
                    div()
                        .absolute()
                        .top(px(5.))
                        .right(px(5.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(color)),
                )
            })
            .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
                let return_focus = matches!(event, ClickEvent::Keyboard(_))
                    .then(|| view.settings_button_focus.clone());
                view.open_settings(SettingsTab::General, return_focus, window, cx);
            }))
    }

    pub(super) fn settings_modal(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let active_tab = self.sidebar_status.active_tab()?;
        let palette = self.palette();
        Some(
            modal_backdrop("settings-backdrop")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| view.close_settings(window, cx)),
                )
                .child(self.settings_dialog(active_tab, palette, cx)),
        )
    }

    fn settings_dialog(
        &self,
        active_tab: SettingsTab,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let content = match active_tab {
            SettingsTab::General => self.general_settings_pane(cx),
            SettingsTab::Dictionary => self.dictionary_settings_pane(cx),
            SettingsTab::Anki => self.anki_settings_pane(cx),
            SettingsTab::Environment => self.environment_settings_pane(cx),
        };
        div()
            .id("settings-modal")
            .w(px(1000.))
            .max_w(relative(1.))
            .h(px(720.))
            .max_h(relative(1.))
            .bg(rgb(palette.surface))
            .border_1()
            .border_color(rgb(palette.outline))
            .rounded_xl()
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .track_focus(self.sidebar_status.panel_focus())
            .tab_index(0)
            .tab_group()
            .tab_stop(false)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    view.close_settings(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(modal_header(
                palette,
                self.locale.text(Text::Settings),
                "close-settings",
                false,
                cx.listener(|view, _, window, cx| view.close_settings(window, cx)),
            ))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.settings_nav(active_tab, palette, cx))
                    .child(
                        div()
                            .id(("settings-content", active_tab as usize))
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .px_5()
                            .py_4()
                            .child(content),
                    ),
            )
    }

    fn settings_nav(
        &self,
        active_tab: SettingsTab,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .w(px(196.))
            .flex_shrink_0()
            .p_2()
            .bg(rgb(palette.panel))
            .border_r_1()
            .border_color(rgb(palette.line))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(SettingsTab::ALL.into_iter().map(|tab| {
                let selected = tab == active_tab;
                let tone = self.settings_tab_tone(tab);
                div()
                    .id(tab.id())
                    .w_full()
                    .h(px(32.))
                    .px_3()
                    .rounded_md()
                    .cursor_default()
                    .tab_index(0)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus(move |style| style.border_color(rgb(palette.muted)))
                    .hover(|style| style.bg(rgb(palette.hover)))
                    .when(selected, |item| {
                        item.bg(rgb(palette.highlight))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.ink))
                    })
                    .when(!selected, |item| item.text_color(rgb(palette.muted)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_size(px(13.))
                    .child(self.locale.text(tab.title()))
                    .when(matches!(tone, Tone::Attention), |item| {
                        item.child(
                            div()
                                .size(px(6.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(tone.color(palette)),
                        )
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.select_settings_tab(tab, cx);
                    }))
            }))
    }

    fn settings_tab_tone(&self, tab: SettingsTab) -> Tone {
        match tab {
            SettingsTab::General => {
                if self.language_save_failed
                    || self.radial_style_save_failed
                    || self.video_ocr_save_failed
                    || self.auto_check_updates_save_failed
                    || self.app_update.needs_attention()
                {
                    Tone::Attention
                } else {
                    Tone::Neutral
                }
            }
            SettingsTab::Dictionary => {
                if self
                    .dictionary_packs
                    .contains(&crate::app::dictionary::PackStatus::Failed)
                    || self.dictionary_language_save_failed
                    || self.dictionary_pack_remove_error.is_some()
                {
                    Tone::Attention
                } else {
                    Tone::Neutral
                }
            }
            SettingsTab::Anki => {
                if self.anki_settings_save_failed {
                    Tone::Attention
                } else {
                    Tone::Neutral
                }
            }
            SettingsTab::Environment => {
                let model_attention = matches!(
                    self.aggregate_model_status(),
                    Model::Missing | Model::Invalid | Model::Error
                ) || self
                    .models
                    .iter()
                    .any(|state| matches!(state, Model::Invalid | Model::Error));
                let tools_attention = self.import_tools.iter().any(|s| {
                    matches!(
                        s,
                        ToolStatus::UpdateAvailable
                            | ToolStatus::Missing
                            | ToolStatus::Unusable
                            | ToolStatus::Failed
                    )
                });
                if model_attention || tools_attention || self.gpu_needs_attention() {
                    Tone::Attention
                } else {
                    Tone::Neutral
                }
            }
        }
    }

    fn general_settings_pane(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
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
                        self.locale.text(Text::InterfaceLanguage),
                        self.locale.text(Text::InterfaceLanguageHint),
                    ))
                    .child(self.language_settings_picker(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section_heading(
                        palette,
                        self.locale.text(Text::ClickBehavior),
                        self.locale.text(Text::ClickBehaviorHint),
                    ))
                    .child(self.radial_style_settings_picker(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section_heading(
                        palette,
                        self.locale.text(Text::VideoOcrSection),
                        self.locale.text(Text::VideoOcrSectionHint),
                    ))
                    .child(self.video_ocr_settings_toggle(cx)),
            )
            .child(self.update_settings_section(cx))
    }

    fn environment_settings_pane(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_7()
            .child(self.model_settings_pane(cx))
            .child(self.tools_settings_pane(cx))
    }

    fn model_settings_pane(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(section_heading(
                        palette,
                        self.locale.text(Text::SpeechModel),
                        self.locale.text(Text::ModelSetupHint),
                    ))
                    .child(self.compute_device_badge(palette)),
            )
            .child(self.model_details(cx))
            .when_some(self.gpu_failure_banner(cx), |pane, banner| {
                pane.child(banner)
            })
    }

    fn tools_settings_pane(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let has_missing = self.import_tools.iter().any(|status| {
            matches!(
                status,
                ToolStatus::Missing | ToolStatus::Unusable | ToolStatus::Failed
            )
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(section_heading(
                        palette,
                        self.locale.text(Text::MediaTools),
                        self.locale.text(Text::MediaToolsHint),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(has_missing, |actions| {
                                actions.child(
                                    outline_button(
                                        palette,
                                        "settings-download-all-tools",
                                        self.locale.text(Text::DownloadAllTools),
                                    )
                                    .h(px(30.))
                                    .px_3()
                                    .text_size(px(12.))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.download_missing_tools(cx);
                                    })),
                                )
                            })
                            .child(self.recheck_tools_button(cx)),
                    ),
            )
            .child(div().children(Tool::ALL.map(|tool| self.tool_details(tool, cx))))
    }
}

fn menu_icon(palette: Palette) -> AnyElement {
    let color = rgb(palette.ink);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.25));
            for y in [3., 8., 13.] {
                path.move_to(bounds.origin + point(px(1.), px(y)));
                path.line_to(bounds.origin + point(px(15.), px(y)));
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

fn section_heading(palette: Palette, title: &'static str, subtitle: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(rgb(palette.muted))
                .whitespace_normal()
                .child(subtitle.into()),
        )
}
