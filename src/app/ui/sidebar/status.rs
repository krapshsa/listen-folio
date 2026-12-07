use super::{Tone, Workspace};
use crate::{
    app::{
        Cuda, CudaFailure, Model,
        theme::Palette,
        ui::{DownloadProgress, button, download_progress, format_mb_pair, outline_button, radio_dot},
    },
    cuda,
    i18n::{Locale, Text},
    import::{Tool, ToolStatus},
    model::ModelKind,
};
use gpui::{prelude::*, *};

#[derive(Clone, Copy)]
struct ModelOptionState {
    selected: bool,
    recommended: bool,
    cached: bool,
}

impl Workspace {
    pub(super) fn environment_summary(&self) -> (&'static str, Tone) {
        let (text, tone) = environment_status(&self.model, &self.import_tools);
        (self.locale.text(text), tone)
    }

    pub(super) fn acceleration_summary(&self) -> (&'static str, Tone) {
        match self.cuda {
            Cuda::Ready(_) => ("CUDA", Tone::Ready),
            Cuda::Checking => (self.locale.text(Text::Checking), Tone::Neutral),
            Cuda::Downloading(..) => (self.locale.text(Text::Preparing), Tone::Neutral),
            Cuda::Off | Cuda::Failed(_) => ("CPU", Tone::Neutral),
        }
    }

    pub(in crate::app::ui) fn model_download_button(
        &self,
        id: &'static str,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let label: SharedString = match self.model {
            Model::Missing => self
                .locale
                .with_value(
                    Text::DownloadSelectedModel,
                    format_args!(
                        "{} · {}",
                        self.selected_model.short_label(),
                        self.selected_model.size_label()
                    ),
                )
                .into(),
            Model::Invalid => self.locale.text(Text::DownloadAgain).into(),
            Model::Error => self.locale.text(Text::RetryDownload).into(),
            _ => return None,
        };
        Some(
            outline_button(self.theme.palette(), id, label)
                .on_click(cx.listener(|view, _, _, cx| view.download_model(cx))),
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
            outline_button(self.theme.palette(), id, self.locale.text(label))
                .tab_stop(enabled)
                .when(enabled, |button| {
                    button.on_click(cx.listener(move |view, _, _, cx| view.download_tool(tool, cx)))
                })
                .when(!enabled, |button| button.opacity(0.5)),
        )
    }

    pub(in crate::app::ui) fn model_details(&self, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        let (status, tone, progress) = self.model_status();
        let slow = self
            .hardware
            .may_be_slow(self.selected_model, cuda::available());
        let status_row = match progress {
            Some(state) => {
                labeled_progress_row(palette, self.selected_model.label(), status, state)
            }
            None => div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted))
                        .child(self.selected_model.label()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(tone.color(palette))
                        .child(status),
                ),
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.settings_model_picker(cx))
            .when(slow, |row| {
                row.child(detail_note(palette, self.locale.text(Text::ModelSlowWarning)))
            })
            .child(status_row)
            .when_some(self.model_error, |row, error| {
                row.child(detail_note(palette, self.locale.text(error)))
            })
            .when_some(
                self.model_download_button("settings-model-download", cx),
                |row, button| row.child(div().flex().child(button)),
            )
    }

    fn settings_model_picker(&self, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        let can_switch = self.transcribing.is_none() && !matches!(self.model, Model::Downloading(_));
        let recommended = self.hardware.recommended_model(cuda::available());
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(ModelKind::ALL.into_iter().map(|kind| {
                let selected = kind == self.selected_model;
                let present = kind.is_present();
                let show_remove = !selected && present && self.transcribing.is_none();
                let id = SharedString::from(format!("settings-model-{}", kind.id()));
                let mut row = div()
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
                    .cursor_default()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(model_option_summary(
                        palette,
                        self.locale,
                        kind,
                        ModelOptionState {
                            selected,
                            recommended: kind == recommended,
                            cached: present && !selected,
                        },
                    ));
                if can_switch && !selected {
                    row = row
                        .tab_index(0)
                        .hover(|style| style.bg(rgb(palette.hover)))
                        .on_click(cx.listener(move |view, _, _, cx| view.select_model(kind, cx)));
                } else if !selected {
                    row = row.opacity(0.5);
                }
                row.when(show_remove, |row| {
                    let remove_id = SharedString::from(format!("remove-model-{}", kind.id()));
                    row.child(
                        button(
                            palette,
                            remove_id,
                            self.locale.text(Text::RemoveModel),
                            false,
                        )
                        .h(px(24.))
                        .px_2()
                        .cursor_default()
                        .text_size(px(11.))
                        .text_color(rgb(palette.danger))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.delete_model(kind, cx);
                        })),
                    )
                })
            }))
    }

    fn model_status(&self) -> (String, Tone, Option<DownloadProgress>) {
        let (status, tone) = match self.model {
            Model::Checking => (Text::Checking, Tone::Neutral),
            Model::Missing => (Text::ModelMissing, Tone::Attention),
            Model::Invalid => (Text::VerificationFailed, Tone::Attention),
            Model::Ready(_) => (Text::Ready, Tone::Ready),
            Model::Error => (Text::PreparingFailed, Tone::Attention),
            Model::Downloading(bytes) => {
                let (label, progress) =
                    format_transfer(self.locale, bytes, Some(self.selected_model.byte_len()));
                return (label, Tone::Neutral, Some(progress));
            }
        };
        (self.locale.text(status).into(), tone, None)
    }

    pub(in crate::app::ui) fn tool_details(&self, tool: Tool, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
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
                    self.locale.with_value(Text::ToolFailed, tool.label()),
                ))
            })
    }

    pub(in crate::app::ui) fn acceleration_details(&self, cx: &Context<Self>) -> Div {
        let palette = self.theme.palette();
        let processor = match self.cuda {
            Cuda::Ready(_) => Some("NVIDIA GPU"),
            Cuda::Off | Cuda::Failed(_) => Some("CPU"),
            Cuda::Checking | Cuda::Downloading(..) => None,
        };
        let (status, tone, progress) = self.cuda_status();
        let header_status = if progress.is_some() {
            ""
        } else {
            status.as_str()
        };
        div()
            .when_some(processor, |pane, processor| {
                pane.child(
                    detail_row(
                        palette,
                        self.locale.text(Text::CurrentProcessor),
                        None,
                        (processor, Tone::Neutral),
                    )
                    .border_b_1()
                    .border_color(rgb(palette.line)),
                )
            })
            .child(detail_row(
                palette,
                self.locale.text(Text::GpuAcceleration),
                None,
                (header_status, tone),
            ))
            .when_some(progress, |pane, state| {
                pane.child(labeled_progress_row(
                    palette,
                    self.locale.text(Text::GpuAcceleration),
                    status,
                    state,
                ))
            })
            .when_some(self.cuda_failure_notice(cx), |pane, notice| {
                pane.child(notice)
            })
            .when_some(
                self.cuda_install_button_with_id("settings-cuda-enable", cx),
                |pane, button| pane.child(div().mt_2().mb_2().flex().child(button)),
            )
            .child(self.acceleration_hardware_rows(palette))
    }

    fn acceleration_hardware_rows(&self, palette: Palette) -> Div {
        let not_detected = self.locale.text(Text::NotDetected);
        let Some(gpu) = &self.hardware.nvidia_gpu else {
            return div()
                .child(divided_detail_row(
                    palette,
                    self.locale.text(Text::GraphicsCard),
                    not_detected,
                ))
                .when(self.hardware.ram_bytes > 0, |rows| {
                    rows.child(divided_detail_row(
                        palette,
                        self.locale.text(Text::SystemMemory),
                        &format!("{} GB", self.hardware.ram_gb()),
                    ))
                })
                .child(divided_detail_row(
                    palette,
                    self.locale.text(Text::CpuThreads),
                    &self.hardware.cpu_threads.to_string(),
                ));
        };

        let driver = gpu.driver_version.as_deref().unwrap_or(not_detected);
        let driver_cuda = gpu.cuda_driver_version.as_deref().unwrap_or(not_detected);
        let runtime_installed =
            matches!(self.cuda, Cuda::Ready(_)) || cuda::installed_worker().is_some();
        let cuda_runtime = if runtime_installed {
            cuda::runtime_version().to_owned()
        } else {
            self.locale
                .with_value(Text::NotInstalledVersion, cuda::runtime_version())
        };

        div()
            .child(divided_detail_row(
                palette,
                self.locale.text(Text::GraphicsCard),
                &gpu.name,
            ))
            .child(divided_detail_row(
                palette,
                self.locale.text(Text::VideoMemory),
                &format!("{} GB", gpu.vram_gb()),
            ))
            .child(divided_detail_row(
                palette,
                self.locale.text(Text::NvidiaDriverVersion),
                driver,
            ))
            .child(divided_detail_row(
                palette,
                self.locale.text(Text::CudaRuntimeVersion),
                &cuda_runtime,
            ))
            .child(divided_detail_row(
                palette,
                self.locale.text(Text::DriverCudaVersion),
                driver_cuda,
            ))
    }

    fn cuda_status(&self) -> (String, Tone, Option<DownloadProgress>) {
        let (status, tone) = match self.cuda {
            Cuda::Off if !cuda::available() => (Text::Unavailable, Tone::Neutral),
            Cuda::Off => (Text::NotEnabled, Tone::Neutral),
            Cuda::Checking => (Text::Checking, Tone::Neutral),
            Cuda::Ready(_) => (Text::CudaEnabled, Tone::Ready),
            Cuda::Downloading(0, _) => (Text::Preparing, Tone::Neutral),
            Cuda::Downloading(bytes, Some(total)) if total > 0 && bytes >= total => {
                return (
                    self.locale.text(Text::Installing).into(),
                    Tone::Neutral,
                    Some(DownloadProgress::Determinate(1.)),
                );
            }
            Cuda::Downloading(bytes, total) => {
                let (label, progress) = format_transfer(self.locale, bytes, total);
                return (label, Tone::Neutral, Some(progress));
            }
            Cuda::Failed(CudaFailure::Setup) => (Text::AccelerationSetupFailed, Tone::Attention),
            Cuda::Failed(CudaFailure::Transcription) => {
                (Text::AccelerationRunFailed, Tone::Attention)
            }
        };
        (self.locale.text(status).into(), tone, None)
    }

    fn cuda_failure_notice(&self, cx: &Context<Self>) -> Option<Div> {
        let palette = self.theme.palette();
        let explanation = match self.cuda {
            Cuda::Failed(CudaFailure::Setup) => Text::CpuAfterSetupFailed,
            Cuda::Failed(CudaFailure::Transcription) => Text::CpuAfterRunFailed,
            _ => return None,
        };
        let diagnostics = outline_button(
            palette,
            "view-acceleration-diagnostic-log",
            self.locale.text(Text::ViewDiagnosticLog),
        )
        .on_click(cx.listener(|view, _, window, cx| {
            view.close_settings(window, cx);
            view.terminal = true;
            view.update_terminal();
            cx.notify();
        }));
        Some(
            detail_note(palette, self.locale.text(explanation))
                .child(div().mt_2().flex().child(diagnostics)),
        )
    }

    fn cuda_install_button_with_id(
        &self,
        id: &'static str,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !cuda::available() {
            return None;
        }
        let label = match self.cuda {
            Cuda::Off => Text::InstallAcceleration,
            Cuda::Failed(_) => Text::RetryAcceleration,
            _ => return None,
        };
        let enabled = self.transcribing.is_none();
        Some(
            outline_button(self.theme.palette(), id, self.locale.text(label))
                .tab_stop(enabled)
                .when(enabled, |button| {
                    button.on_click(cx.listener(|view, _, _, cx| view.enable_cuda(cx)))
                })
                .when(!enabled, |button| button.opacity(0.5)),
        )
    }
}

fn model_tier_description(kind: ModelKind) -> Text {
    match kind {
        ModelKind::Small => Text::ModelSmallDesc,
        ModelKind::LargeV3Turbo => Text::ModelTurboDesc,
        ModelKind::LargeV3 => Text::ModelLargeDesc,
    }
}

fn model_option_summary(
    palette: Palette,
    locale: Locale,
    kind: ModelKind,
    state: ModelOptionState,
) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .child(radio_dot(palette, state.selected))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.ink))
                                .child(format!("{} · {}", kind.short_label(), kind.size_label())),
                        )
                        .when(state.recommended, |row| {
                            row.child(model_tag(
                                locale.text(Text::Recommended),
                                Tone::Ready,
                                palette,
                            ))
                        })
                        .when(state.cached, |row| {
                            row.child(model_tag(
                                locale.text(Text::Downloaded),
                                Tone::Neutral,
                                palette,
                            ))
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(palette.muted))
                        .whitespace_normal()
                        .child(locale.text(model_tier_description(kind))),
                ),
        )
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
            locale.with_value(
                Text::Downloading,
                format_args!("{:.1} MB", bytes as f64 / 1e6),
            ),
            DownloadProgress::Indeterminate,
        ),
    }
}

fn environment_status(model: &Model, tools: &[ToolStatus]) -> (Text, Tone) {
    match model {
        Model::Missing => (Text::ModelRequired, Tone::Attention),
        Model::Invalid | Model::Error => (Text::ModelNeedsAttention, Tone::Attention),
        Model::Downloading(_) => (Text::ModelDownloading, Tone::Neutral),
        Model::Checking => (Text::Checking, Tone::Neutral),
        Model::Ready(_) => {
            if tools.iter().any(|status| status.is_downloading()) {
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

fn detail_row(
    palette: Palette,
    title: &'static str,
    description: Option<&'static str>,
    (status, tone): (&str, Tone),
) -> Div {
    div()
        .py_2()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .min_w_0()
                .child(title)
                .when_some(description, |title, description| {
                    title.child(
                        div()
                            .mt_1()
                            .text_size(px(12.))
                            .text_color(rgb(palette.muted))
                            .whitespace_normal()
                            .child(description),
                    )
                }),
        )
        .child(
            div()
                .max_w(relative(0.48))
                .flex_shrink_0()
                .text_right()
                .text_color(tone.color(palette))
                .text_size(px(12.))
                .whitespace_normal()
                .child(status.to_owned()),
        )
}

fn divided_detail_row(palette: Palette, title: &'static str, value: &str) -> Div {
    detail_row(palette, title, None, (value, Tone::Neutral))
        .border_t_1()
        .border_color(rgb(palette.line))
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
    label: &'static str,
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
                        .child(label),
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
    use super::{Model, Text, Tone, ToolStatus, environment_status};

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
    fn formats_download_size_pairs_in_megabytes() {
        assert_eq!(super::format_mb_pair(800_000, 1_400_000), "0.8 / 1.4 MB");
        assert_eq!(
            super::format_mb_pair(2_383_000_000, 3_095_033_483),
            "2383 / 3095 MB"
        );
    }
}
