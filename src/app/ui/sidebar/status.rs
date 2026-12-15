use super::{Tone, Workspace};
use crate::{
    app::{
        GpuState, Model,
        theme::Palette,
        ui::{DownloadProgress, button, download_progress, format_mb_pair, outline_button},
    },
    i18n::{Locale, Text},
    import::{Tool, ToolStatus},
    model::ModelKind,
};
use gpui::{prelude::*, *};

impl Workspace {
    pub(super) fn environment_summary(&self) -> (SharedString, Tone) {
        let model_status = self.aggregate_model_status();
        let any_model_failed = self
            .models
            .iter()
            .any(|state| matches!(state, Model::Invalid | Model::Error));
        let (text, tone) =
            environment_status_with_failures(&model_status, any_model_failed, &self.import_tools);
        (self.locale.text(text).into(), tone)
    }

    pub(in crate::app::ui) fn model_download_button(
        &self,
        kind: ModelKind,
        id: &'static str,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let label: SharedString = match self.models[kind as usize] {
            Model::Missing => self
                .locale
                .with_value(
                    Text::DownloadSelectedModel,
                    format_args!("{} · {}", kind.short_label(), kind.size_label()),
                )
                .into(),
            Model::Invalid => self.locale.text(Text::DownloadAgain).into(),
            Model::Error => self.locale.text(Text::RetryDownload).into(),
            _ => return None,
        };
        Some(
            outline_button(self.palette(), id, label)
                .on_click(cx.listener(move |view, _, _, cx| view.download_model(kind, cx))),
        )
    }

    pub(in crate::app::ui) fn tool_download_button(
        &self,
        tool: Tool,
        id: &'static str,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let status = self.import_tools[tool as usize];
        let label = match status {
            ToolStatus::Missing | ToolStatus::Unusable => match tool {
                Tool::Ffmpeg => Text::DownloadFfmpeg,
                Tool::YtDlp => Text::DownloadYtDlp,
                Tool::QuickJs => Text::DownloadQuickJs,
            },
            ToolStatus::Ready | ToolStatus::UpdateAvailable => Text::Update,
            ToolStatus::Failed => Text::RetryDownload,
            _ => return None,
        };
        let enabled = !status.is_ready() || self.transcribing.is_none();
        Some(
            outline_button(self.palette(), id, self.locale.text(label))
                .tab_stop(enabled)
                .when(enabled, |button| {
                    button.on_click(cx.listener(move |view, _, _, cx| view.download_tool(tool, cx)))
                })
                .when(!enabled, |button| button.opacity(0.5)),
        )
    }

    pub(in crate::app::ui) fn model_details(&self, cx: &Context<Self>) -> Div {
        let recommended = self
            .hardware
            .recommended_model(matches!(self.gpu, GpuState::Ready));
        div().children(
            ModelKind::ALL
                .into_iter()
                .map(|kind| self.model_row(kind, kind == recommended, cx)),
        )
    }

    fn model_row(&self, kind: ModelKind, recommended: bool, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let state = &self.models[kind as usize];
        let (status_label, tone, progress) = self.model_row_status(kind, state);
        let header_status = progress.is_none().then_some(status_label.as_str());
        let action = self.model_row_action(kind, state, cx);
        let error = self.model_errors[kind as usize];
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
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(kind.label())
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(palette.muted))
                                            .child(format!("· {}", kind.size_label())),
                                    )
                                    .when(recommended, |row| {
                                        row.child(model_tag(
                                            self.locale.text(Text::Recommended),
                                            Tone::Ready,
                                            palette,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .mt_0p5()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.muted))
                                    .whitespace_normal()
                                    .child(self.locale.text(model_tier_description(kind))),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .when_some(header_status, |trailing, status| {
                                trailing.child(
                                    div()
                                        .text_color(tone.color(palette))
                                        .text_size(px(12.))
                                        .child(status.to_owned()),
                                )
                            })
                            .when_some(action, |trailing, button| trailing.child(button)),
                    ),
            )
            .when_some(progress, |row, progress_state| {
                row.child(labeled_progress_row(
                    palette,
                    kind.label(),
                    status_label,
                    progress_state,
                ))
            })
            .when_some(error, |row, err| {
                row.child(detail_note(palette, self.locale.text(err)))
            })
    }

    fn model_row_action(
        &self,
        kind: ModelKind,
        state: &Model,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let palette = self.palette();
        match state {
            Model::Ready(_) => {
                let enabled = self.transcribing.is_none();
                let id = SharedString::from(format!("settings-remove-model-{}", kind.id()));
                Some(
                    button(palette, id, self.locale.text(Text::RemoveModel), false)
                        .h(px(28.))
                        .px_3()
                        .cursor_default()
                        .text_size(px(12.))
                        .text_color(rgb(palette.danger))
                        .tab_index(0)
                        .tab_stop(enabled)
                        .when(enabled, |btn| {
                            btn.focus(move |style| style.border_1().border_color(rgb(palette.ink)))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.delete_model(kind, cx);
                                }))
                        })
                        .when(!enabled, |btn| btn.opacity(0.5)),
                )
            }
            Model::Missing | Model::Invalid | Model::Error => {
                let label = match state {
                    Model::Missing => Text::DownloadModel,
                    Model::Invalid => Text::DownloadAgain,
                    Model::Error => Text::RetryDownload,
                    _ => unreachable!(),
                };
                let id = SharedString::from(format!("settings-download-model-{}", kind.id()));
                Some(
                    outline_button(palette, id, self.locale.text(label))
                        .h(px(28.))
                        .px_3()
                        .text_size(px(12.))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.download_model(kind, cx);
                        })),
                )
            }
            Model::Checking | Model::Downloading(_) => None,
        }
    }

    fn model_row_status(
        &self,
        kind: ModelKind,
        state: &Model,
    ) -> (String, Tone, Option<DownloadProgress>) {
        let (status, tone) = match state {
            Model::Checking => (Text::Checking, Tone::Neutral),
            Model::Missing => (Text::ModelNotDownloaded, Tone::Neutral),
            Model::Invalid => (Text::VerificationFailed, Tone::Attention),
            Model::Ready(_) => (Text::Ready, Tone::Ready),
            Model::Error => (Text::PreparingFailed, Tone::Attention),
            Model::Downloading(bytes) => {
                let total = kind.download_bytes(self.hardware.vulkan_supported());
                let (label, progress) = format_transfer(self.locale, *bytes, Some(total));
                return (label, Tone::Neutral, Some(progress));
            }
        };
        (self.locale.text(status).into(), tone, None)
    }

    pub(in crate::app::ui) fn tool_details(&self, tool: Tool, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let status = self.import_tools[tool as usize];
        let (label, tone, progress) = tool_progress_status(self.locale, status);
        let description = match (tool, status) {
            (Tool::Ffmpeg, ToolStatus::Missing) => Text::FfmpegMissing,
            (Tool::YtDlp, ToolStatus::Missing) => Text::YtDlpMissing,
            (Tool::QuickJs, ToolStatus::Missing) => Text::QuickJsMissing,
            (Tool::Ffmpeg, _) => Text::FfmpegDescription,
            (Tool::YtDlp, _) => Text::YtDlpDescription,
            (Tool::QuickJs, _) => Text::QuickJsDescription,
        };
        let button_id = match tool {
            Tool::Ffmpeg => "settings-download-ffmpeg",
            Tool::YtDlp => "settings-download-yt-dlp",
            Tool::QuickJs => "settings-download-quickjs",
        };
        let header_status = if progress.is_some() {
            None
        } else {
            Some(label.as_str())
        };
        let action = self.tool_download_button(tool, button_id, cx).map(|btn| {
            btn.h(px(28.)).px_3().text_size(px(12.))
        });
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
                            .child(tool.label())
                            .child(
                                div()
                                    .mt_0p5()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.muted))
                                    .whitespace_normal()
                                    .child(self.locale.text(description)),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .when_some(header_status, |trailing, status| {
                                trailing.child(
                                    div()
                                        .text_color(tone.color(palette))
                                        .text_size(px(12.))
                                        .child(status.to_owned()),
                                )
                            })
                            .when_some(action, |trailing, button| trailing.child(button)),
                    ),
            )
            .when_some(progress, |row, state| {
                row.child(labeled_progress_row(palette, tool.label(), label, state))
            })
            .when(status == ToolStatus::Failed, |row| {
                row.child(detail_note(
                    palette,
                    self.locale.with_value(Text::DownloadItemFailed, tool.label()),
                ))
            })
    }

    pub(in crate::app::ui) fn compute_device_badge(&self, palette: Palette) -> Div {
        let (label, tone) = compute_device_status(&self.gpu, self.gpu_display_name());
        let color = tone.color(palette);
        div()
            .h(px(24.))
            .px_2()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(4.))
            .bg(tone.badge_bg(palette))
            .when(tone.has_dot(), |badge| {
                badge.child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(color))
            })
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(label),
            )
    }

    pub(in crate::app::ui) fn gpu_failure_banner(&self, cx: &Context<Self>) -> Option<Div> {
        if !matches!(self.gpu, GpuState::Failed) {
            return None;
        }
        let palette = self.palette();
        let retry_action = self
            .gpu_outline_retry_button("settings-gpu-retry", cx)
            .map(|control| control.h(px(28.)).px_3().text_size(px(12.)));
        let diagnostics = outline_button(
            palette,
            "view-acceleration-diagnostic-log",
            self.locale.text(Text::ViewDiagnosticLog),
        )
        .h(px(28.))
        .px_3()
        .text_size(px(12.))
        .on_click(cx.listener(|view, _, window, cx| {
            view.close_settings(window, cx);
            view.open_terminal(cx);
        }));
        Some(
            div()
                .px_3()
                .py_2p5()
                .rounded_md()
                .bg(Hsla::from(rgb(palette.review)).opacity(0.08))
                .border_1()
                .border_color(Hsla::from(rgb(palette.review)).opacity(0.35))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .whitespace_normal()
                        .child(self.locale.text(Text::CpuAfterRunFailed)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .when_some(retry_action, |row, control| row.child(control))
                        .child(diagnostics),
                ),
        )
    }

    fn can_retry_gpu(&self) -> bool {
        matches!(self.gpu, GpuState::Failed)
    }

    pub(in crate::app::ui) fn gpu_outline_retry_button(
        &self,
        id: &'static str,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.can_retry_gpu() {
            return None;
        }
        let control = outline_button(
            self.palette(),
            id,
            self.locale.text(Text::RetryAcceleration),
        );
        Some(self.wire_gpu_retry_button(control, cx))
    }

    fn wire_gpu_retry_button(
        &self,
        control: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let enabled = self.transcribing.is_none();
        control
            .tab_stop(enabled)
            .when(enabled, |button| {
                button.on_click(cx.listener(|view, _, _, cx| view.retry_gpu(cx)))
            })
            .when(!enabled, |button| button.opacity(0.5))
    }
}

fn model_tier_description(kind: ModelKind) -> Text {
    match kind {
        ModelKind::Transcribe2Nano => Text::ModelTranscribe2NanoDesc,
        ModelKind::Transcribe2 => Text::ModelTranscribe2Desc,
    }
}

fn model_tag(label: &'static str, tone: Tone, palette: Palette) -> Div {
    div()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(tone.badge_bg(palette))
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tone.color(palette))
        .child(label)
}

fn tool_progress_status(
    locale: Locale,
    status: ToolStatus,
) -> (String, Tone, Option<DownloadProgress>) {
    let (label, tone) = match status {
        ToolStatus::Checking => (Text::Checking, Tone::Neutral),
        ToolStatus::Ready => (Text::Ready, Tone::Ready),
        ToolStatus::UpdateAvailable => (Text::UpdateAvailable, Tone::Attention),
        ToolStatus::Missing => (Text::ToolMissing, Tone::Attention),
        ToolStatus::Unusable => (Text::ToolUnusable, Tone::Attention),
        ToolStatus::Failed => (Text::ToolDownloadFailed, Tone::Attention),
        ToolStatus::Installing => {
            return (
                locale.text(Text::Installing).into(),
                Tone::Neutral,
                Some(DownloadProgress::Determinate(1.)),
            );
        }
        ToolStatus::Downloading(0, None) => {
            return (
                locale.text(Text::Preparing).into(),
                Tone::Neutral,
                Some(DownloadProgress::Indeterminate),
            );
        }
        ToolStatus::Downloading(bytes, total) => {
            let (label, progress) = format_transfer(locale, bytes, total);
            return (label, Tone::Neutral, Some(progress));
        }
    };
    (locale.text(label).into(), tone, None)
}

pub(in crate::app::ui) fn format_transfer(
    locale: Locale,
    bytes: u64,
    total: Option<u64>,
) -> (String, DownloadProgress) {
    match total.filter(|&total| total > 0) {
        Some(total) => {
            let fraction = (bytes as f32 / total as f32).clamp(0., 1.);
            let percent =
                locale.with_value(Text::Downloading, format_args!("{:.0}%", fraction * 100.));
            let label = format!("{percent} · {}", format_mb_pair(bytes, total));
            (label, DownloadProgress::Determinate(fraction))
        }
        None => (
            locale.with_value(Text::Downloading, super::super::format_mb(bytes)),
            DownloadProgress::Indeterminate,
        ),
    }
}

fn compute_device_status(gpu: &GpuState, gpu_name: Option<&str>) -> (SharedString, Tone) {
    match gpu {
        GpuState::Ready => {
            let label = match gpu_name {
                Some(name) => SharedString::from(format!("Vulkan · {name}")),
                None => SharedString::new_static("Vulkan"),
            };
            (label, Tone::Ready)
        }
        GpuState::Failed => (SharedString::new_static("CPU"), Tone::Attention),
        GpuState::Unavailable => (SharedString::new_static("CPU"), Tone::Neutral),
    }
}

#[cfg(test)]
fn environment_status(model: &Model, tools: &[ToolStatus]) -> (Text, Tone) {
    environment_status_with_failures(model, false, tools)
}

fn environment_status_with_failures(
    model: &Model,
    any_model_failed: bool,
    tools: &[ToolStatus],
) -> (Text, Tone) {
    match model {
        Model::Missing => (Text::ModelRequired, Tone::Attention),
        Model::Invalid | Model::Error => (Text::ModelNeedsAttention, Tone::Attention),
        Model::Downloading(_) => (Text::ModelDownloading, Tone::Neutral),
        Model::Checking => (Text::Checking, Tone::Neutral),
        Model::Ready(_) => {
            if any_model_failed {
                (Text::ModelNeedsAttention, Tone::Attention)
            } else if tools.iter().any(|status| status.is_downloading()) {
                (Text::ModelDownloading, Tone::Neutral)
            } else if tools.iter().any(|status| {
                matches!(
                    status,
                    ToolStatus::Missing | ToolStatus::Unusable | ToolStatus::Failed
                )
            }) {
                (Text::ImportLimited, Tone::Attention)
            } else if tools.iter().all(|status| status.is_ready()) {
                if tools.contains(&ToolStatus::UpdateAvailable) {
                    (Text::UpdatesAvailable, Tone::Attention)
                } else {
                    (Text::Ready, Tone::Ready)
                }
            } else {
                (Text::Checking, Tone::Neutral)
            }
        }
    }
}

pub(in crate::app::ui) fn detail_note(palette: Palette, note: impl Into<SharedString>) -> Div {
    div()
        .pb_2()
        .text_size(px(12.))
        .text_color(rgb(palette.muted))
        .whitespace_normal()
        .child(note.into())
}

pub(in crate::app::ui) fn labeled_progress_row(
    palette: Palette,
    label: impl Into<SharedString>,
    status: String,
    state: DownloadProgress,
) -> Div {
    div()
        .pb_2()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label.into()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .child(status),
                ),
        )
        .child(download_progress(palette, state))
}

#[cfg(test)]
mod tests {
    use super::{
        GpuState, Model, Text, Tone, ToolStatus, compute_device_status, environment_status,
    };

    #[test]
    fn compute_device_status_reflects_vulkan_cpu_and_failures() {
        let (cpu, tone) = compute_device_status(&GpuState::Unavailable, Some("Intel UHD 770"));
        assert_eq!(cpu.as_ref(), "CPU");
        assert!(matches!(tone, Tone::Neutral));

        let (ready, tone) =
            compute_device_status(&GpuState::Ready, Some("NVIDIA GeForce RTX 4080"));
        assert_eq!(ready.as_ref(), "Vulkan · NVIDIA GeForce RTX 4080");
        assert!(matches!(tone, Tone::Ready));

        let (failed, tone) =
            compute_device_status(&GpuState::Failed, Some("NVIDIA GeForce RTX 4080"));
        assert_eq!(failed.as_ref(), "CPU");
        assert!(matches!(tone, Tone::Attention));
    }

    #[test]
    fn missing_model_takes_priority_over_missing_tools() {
        assert!(matches!(
            environment_status(
                &Model::Missing,
                &[ToolStatus::Missing, ToolStatus::Missing, ToolStatus::Missing],
            ),
            (Text::ModelRequired, Tone::Attention)
        ));
    }

    #[test]
    fn missing_yt_dlp_limits_youtube_import() {
        assert!(matches!(
            environment_status(
                &Model::Ready(Default::default()),
                &[ToolStatus::Ready, ToolStatus::Missing, ToolStatus::Ready],
            ),
            (Text::ImportLimited, Tone::Attention)
        ));
    }

    #[test]
    fn updatable_tool_changes_ready_environment_to_updates_available() {
        assert!(matches!(
            environment_status(
                &Model::Ready(Default::default()),
                &[
                    ToolStatus::Ready,
                    ToolStatus::UpdateAvailable,
                    ToolStatus::Ready,
                ],
            ),
            (Text::UpdatesAvailable, Tone::Attention)
        ));
    }

    #[test]
    fn ready_environment_depends_on_model_and_tools() {
        assert!(matches!(
            environment_status(
                &Model::Ready(Default::default()),
                &[ToolStatus::Ready, ToolStatus::Ready, ToolStatus::Ready],
            ),
            (Text::Ready, Tone::Ready)
        ));
    }

    #[test]
    fn downloading_tool_surfaces_downloading_summary() {
        assert!(matches!(
            environment_status(
                &Model::Ready(Default::default()),
                &[
                    ToolStatus::Downloading(1024, Some(4096)),
                    ToolStatus::Missing,
                    ToolStatus::Ready,
                ],
            ),
            (Text::ModelDownloading, Tone::Neutral)
        ));
    }

    #[test]
    fn failed_tool_download_marks_environment_limited() {
        assert!(matches!(
            environment_status(
                &Model::Ready(Default::default()),
                &[ToolStatus::Ready, ToolStatus::Ready, ToolStatus::Failed],
            ),
            (Text::ImportLimited, Tone::Attention)
        ));
    }

    #[test]
    fn failed_secondary_model_surfaces_attention_even_when_another_model_is_ready() {
        assert!(matches!(
            super::environment_status_with_failures(
                &Model::Ready(Default::default()),
                true,
                &[ToolStatus::Ready, ToolStatus::Ready, ToolStatus::Ready],
            ),
            (Text::ModelNeedsAttention, Tone::Attention)
        ));
    }

    #[test]
    fn formats_download_size_pairs_in_megabytes() {
        assert_eq!(super::format_mb_pair(800_000, 1_400_000), "0.8 / 1.4 MB");
        assert_eq!(
            super::format_mb_pair(2_383_000_000, 3_095_033_483),
            "2383 / 3095 MB"
        );
    }
}
