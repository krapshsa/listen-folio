use super::{SettingsTab, Trigger, sidebar_width};
use crate::{
    app::{Cuda, Model, Workspace, theme::Theme},
    app::ui::text_tooltip,
    cuda,
    i18n::Text,
    import::ToolStatus,
};
use gpui::{prelude::*, *};

pub(super) const COUNT: usize = 4;

const ARROW_WIDTH: f32 = 11.;
const ARROW_OVERLAP: f32 = 2.;
const ARROW_HEIGHT: f32 = 16.;
const ARROW_BOTTOM: f32 = 16.;
const BUBBLE_GAP: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SetupCallout {
    ModelAndTools,
    Model,
    Tools,
    Acceleration,
}

impl SetupCallout {
    fn index(self) -> usize {
        self as usize
    }

    fn trigger(self) -> Trigger {
        match self {
            Self::ModelAndTools | Self::Model | Self::Tools => Trigger::Environment,
            Self::Acceleration => Trigger::Acceleration,
        }
    }

    fn target_tab(self) -> SettingsTab {
        match self {
            Self::ModelAndTools | Self::Model | Self::Tools => SettingsTab::Environment,
            Self::Acceleration => SettingsTab::Acceleration,
        }
    }
}

impl Workspace {
    pub(in crate::app::ui) fn setup_callout_bubble(
        &self,
        compact: bool,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let callout = self.active_setup_callout()?;
        let palette = self.theme.palette();
        let fill = rgb(match self.theme {
            Theme::Dark => palette.panel,
            Theme::Light => palette.surface,
        });
        let border = rgb(palette.ink);
        let message = self.callout_message(callout);
        let dismiss_tip = self.locale.text(Text::Later);
        let arrow_center = ARROW_BOTTOM + ARROW_HEIGHT / 2.;
        let bottom = (callout.trigger().center_from_bottom() - arrow_center).max(12.);
        let target_tab = callout.target_tab();

        Some(
            div()
                .id("setup-callout-bubble")
                .absolute()
                .left(px(sidebar_width(compact) + BUBBLE_GAP))
                .bottom(px(bottom))
                .occlude()
                .child(
                    div()
                        .id("setup-callout-card")
                        .w(px(356.))
                        .max_w(px(380.))
                        .bg(fill)
                        .border_1()
                        .border_color(border)
                        .rounded_lg()
                        .shadow_md()
                        .cursor_pointer()
                        .tab_index(0)
                        .focus(move |style| style.border_2().border_color(border))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_settings(target_tab, None, window, cx);
                        }))
                        .pl_3()
                        .pr_2()
                        .py_2()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(18.))
                                        .text_color(rgb(palette.ink))
                                        .whitespace_normal()
                                        .child(message),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.muted))
                                        .child(self.locale.text(Text::OpenSettings)),
                                ),
                        )
                        .child(
                            div()
                                .id("dismiss-setup-callout")
                                .size(px(22.))
                                .flex_shrink_0()
                                .rounded_sm()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_default()
                                .tab_index(0)
                                .text_size(px(14.))
                                .text_color(rgb(palette.muted))
                                .hover(move |style| {
                                    style.bg(rgb(palette.hover)).text_color(rgb(palette.ink))
                                })
                                .focus(move |style| {
                                    style.border_1().border_color(rgb(palette.muted))
                                })
                                .tooltip(move |_, cx| {
                                    text_tooltip(dismiss_tip.into(), palette, cx)
                                })
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.dismiss_setup_callout(callout, cx);
                                }))
                                .child("×"),
                        ),
                )
                .child(bubble_arrow(fill, border)),
        )
    }

    fn active_setup_callout(&self) -> Option<SetupCallout> {
        if self.sidebar_status.active_tab().is_some()
            || !self.shows_import_page()
            || self.source.is_some()
            || self.url_preview.is_some()
            || self.transcribing.is_some()
            || self.history_menu.is_some()
            || self.history_rename.is_some()
            || self.history_deletion.is_some()
            || self.anki_export_modal.is_some()
        {
            return None;
        }
        let cuda_eligible = self.hardware.nvidia_gpu.is_some() && cuda::available();
        let callout = resolve_setup_callout(
            &self.model,
            &self.import_tools,
            cuda_eligible,
            matches!(self.cuda, Cuda::Off | Cuda::Failed(_)),
        )?;
        (!self.sidebar_status.dismissed_callouts[callout.index()]).then_some(callout)
    }

    fn callout_message(&self, callout: SetupCallout) -> SharedString {
        match callout {
            SetupCallout::ModelAndTools => self.locale.text(Text::SetupNoticeModelAndTools).into(),
            SetupCallout::Model => self.locale.text(Text::SetupNoticeModel).into(),
            SetupCallout::Tools => self.locale.text(Text::SetupNoticeTools).into(),
            SetupCallout::Acceleration => {
                let gpu_name = self
                    .hardware
                    .nvidia_gpu
                    .as_ref()
                    .map_or("NVIDIA GPU", |gpu| gpu.name.as_str());
                self.locale
                    .with_value(Text::GpuAccelerationHint, gpu_name)
                    .into()
            }
        }
    }

    fn dismiss_setup_callout(&mut self, callout: SetupCallout, cx: &mut Context<Self>) {
        self.sidebar_status.dismissed_callouts[callout.index()] = true;
        cx.notify();
    }
}

fn resolve_setup_callout(
    model: &Model,
    tools: &[ToolStatus],
    cuda_eligible: bool,
    cuda_needs_setup: bool,
) -> Option<SetupCallout> {
    if matches!(model, Model::Checking | Model::Downloading(_))
        || tools.contains(&ToolStatus::Checking)
    {
        return None;
    }
    let needs_model = matches!(model, Model::Missing | Model::Invalid | Model::Error);
    let tools_busy = tools.iter().any(|status| status.is_busy());
    let needs_tools = !tools_busy
        && tools.iter().any(|status| {
            matches!(
                status,
                ToolStatus::Missing | ToolStatus::Unusable | ToolStatus::Failed
            )
        });
    match (needs_model, needs_tools, cuda_eligible && cuda_needs_setup) {
        (true, true, _) => Some(SetupCallout::ModelAndTools),
        (true, false, _) => Some(SetupCallout::Model),
        (false, true, _) => Some(SetupCallout::Tools),
        (false, false, true) => Some(SetupCallout::Acceleration),
        (false, false, false) => None,
    }
}

fn bubble_arrow(fill_color: Rgba, border_color: Rgba) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let origin = bounds.origin;
            let mid_y = ARROW_HEIGHT / 2.;
            let border_x = ARROW_WIDTH - ARROW_OVERLAP + 0.5;
            let mut fill_path = PathBuilder::fill();
            fill_path.move_to(origin + point(px(ARROW_WIDTH), px(0.)));
            fill_path.line_to(origin + point(px(border_x), px(0.)));
            fill_path.line_to(origin + point(px(1.), px(mid_y)));
            fill_path.line_to(origin + point(px(border_x), px(ARROW_HEIGHT)));
            fill_path.line_to(origin + point(px(ARROW_WIDTH), px(ARROW_HEIGHT)));
            fill_path.close();
            if let Ok(path) = fill_path.build() {
                window.paint_path(path, fill_color);
            }

            let mut stroke_path = PathBuilder::stroke(px(1.));
            stroke_path.move_to(origin + point(px(border_x), px(0.5)));
            stroke_path.line_to(origin + point(px(1.), px(mid_y)));
            stroke_path.line_to(origin + point(px(border_x), px(ARROW_HEIGHT - 0.5)));
            if let Ok(path) = stroke_path.build() {
                window.paint_path(path, border_color);
            }
        },
    )
    .absolute()
    .left(px(-(ARROW_WIDTH - ARROW_OVERLAP)))
    .bottom(px(ARROW_BOTTOM))
    .w(px(ARROW_WIDTH))
    .h(px(ARROW_HEIGHT))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Model, SetupCallout, ToolStatus, resolve_setup_callout};

    #[test]
    fn hides_callout_while_initial_checks_or_model_download_run() {
        assert_eq!(
            resolve_setup_callout(&Model::Checking, &[ToolStatus::Missing], false, false),
            None
        );
        assert_eq!(
            resolve_setup_callout(&Model::Missing, &[ToolStatus::Checking], false, false),
            None
        );
        assert_eq!(
            resolve_setup_callout(&Model::Downloading(1024), &[ToolStatus::Missing], false, false),
            None
        );
    }

    #[test]
    fn prioritizes_model_and_tools_before_acceleration() {
        assert_eq!(
            resolve_setup_callout(&Model::Missing, &[ToolStatus::Missing], true, true),
            Some(SetupCallout::ModelAndTools)
        );
        assert_eq!(
            resolve_setup_callout(&Model::Missing, &[ToolStatus::Ready], true, true),
            Some(SetupCallout::Model)
        );
        assert_eq!(
            resolve_setup_callout(
                &Model::Ready(Default::default()),
                &[ToolStatus::Ready, ToolStatus::Missing, ToolStatus::Ready],
                true,
                true,
            ),
            Some(SetupCallout::Tools)
        );
        assert_eq!(
            resolve_setup_callout(
                &Model::Ready(Default::default()),
                &[ToolStatus::Ready, ToolStatus::Ready, ToolStatus::Ready],
                true,
                true,
            ),
            Some(SetupCallout::Acceleration)
        );
    }

    #[test]
    fn does_not_show_tools_callout_when_only_updates_are_available() {
        assert_eq!(
            resolve_setup_callout(
                &Model::Ready(Default::default()),
                &[
                    ToolStatus::Ready,
                    ToolStatus::UpdateAvailable,
                    ToolStatus::Ready,
                ],
                false,
                false,
            ),
            None
        );
    }

    #[test]
    fn hides_tools_callout_while_tools_are_downloading() {
        assert_eq!(
            resolve_setup_callout(
                &Model::Ready(Default::default()),
                &[
                    ToolStatus::Downloading(100, Some(1000)),
                    ToolStatus::Missing,
                    ToolStatus::Ready,
                ],
                false,
                false,
            ),
            None
        );
    }
}
