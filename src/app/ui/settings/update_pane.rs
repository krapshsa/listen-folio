use super::section_heading;
use crate::{
    app::{
        AppUpdateState, Workspace,
        theme::Palette,
        ui::{
            DownloadProgress, button, checkbox_box, format_mb, outline_button,
            preferences::save_error_text,
            sidebar::{
                Tone,
                status::{format_transfer, labeled_progress_row},
            },
        },
    },
    i18n::Text,
    update::{self, UpdateFailure},
};
use gpui::{prelude::*, *};

impl Workspace {
    pub(super) fn update_settings_section(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        if !update::supports_updates() {
            return self.local_build_updates_section(palette);
        }
        let busy = self.app_update.is_busy()
            || matches!(self.app_update, AppUpdateState::ReadyToRestart { .. });
        let check_label = if matches!(self.app_update, AppUpdateState::Checking) {
            Text::Checking
        } else {
            Text::CheckForUpdates
        };
        let check_button = outline_button(
            palette,
            "settings-check-updates",
            self.locale.text(check_label),
        )
        .h(px(28.))
        .px_3()
        .text_size(px(12.))
        .tab_stop(!busy)
        .when(busy, |control| control.opacity(0.5))
        .when(!busy, |control| {
            control.on_click(cx.listener(|view, _, _, cx| view.check_app_updates(cx)))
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
                        self.locale.text(Text::AppUpdates),
                        self.locale.text(Text::AppUpdatesHint),
                    ))
                    .child(check_button),
            )
            .child(self.update_status_panel(palette, cx))
            .child(self.auto_check_updates_row(palette, cx))
            .when(self.auto_check_updates_save_failed, |section| {
                section.child(save_error_text(
                    palette,
                    self.locale.text(Text::AutoCheckUpdatesSaveFailed),
                ))
            })
    }

    fn local_build_updates_section(&self, palette: Palette) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_heading(
                palette,
                self.locale.text(Text::AppUpdates),
                self.locale.text(Text::AppUpdatesHint),
            ))
            .child(
                status_panel_frame(palette)
                    .child(status_header_row(
                        palette,
                        self.current_version_label(),
                        Some(self.locale.text(Text::LocalBuildBadge).into()),
                        Tone::Neutral,
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(palette.muted))
                            .whitespace_normal()
                            .child(self.locale.text(Text::LocalBuildUpdatesDisabled)),
                    )
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .child(external_release_link(
                                palette,
                                "settings-open-github-releases",
                                self.locale.text(Text::OpenGitHubReleases),
                                update::RELEASES_PAGE_URL.to_owned(),
                            )),
                    ),
            )
    }

    fn current_version_label(&self) -> String {
        self.locale
            .with_value(Text::CurrentVersion, update::CURRENT_VERSION)
    }

    fn update_status_panel(&self, palette: Palette, cx: &Context<Self>) -> Div {
        match &self.app_update {
            AppUpdateState::Idle => status_panel_frame(palette).child(status_header_row(
                palette,
                self.current_version_label(),
                None,
                Tone::Neutral,
            )),
            AppUpdateState::Checking => status_panel_frame(palette).child(status_header_row(
                palette,
                self.current_version_label(),
                Some(self.locale.text(Text::CheckingForUpdates).into()),
                Tone::Neutral,
            )),
            AppUpdateState::UpToDate => status_panel_frame(palette).child(status_header_row(
                palette,
                self.current_version_label(),
                Some(self.locale.text(Text::UpToDate).into()),
                Tone::Ready,
            )),
            AppUpdateState::Available(release) => self.available_panel(release, cx),
            AppUpdateState::Downloading {
                release,
                downloaded,
                total,
            } => {
                let title = self
                    .locale
                    .with_value(Text::DownloadingUpdate, &release.version);
                let (status, progress) = format_transfer(self.locale, *downloaded, *total);
                status_panel_frame(palette).child(labeled_progress_row(palette, title, status, progress))
            }
            AppUpdateState::Extracting(release) => {
                let title = self
                    .locale
                    .with_value(Text::DownloadingUpdate, &release.version);
                let status = self.locale.text(Text::ExtractingUpdate).to_owned();
                status_panel_frame(palette).child(labeled_progress_row(
                    palette,
                    title,
                    status,
                    DownloadProgress::Indeterminate,
                ))
            }
            AppUpdateState::ReadyToRestart {
                staged,
                apply_failed,
            } => self.ready_to_restart_panel(staged, *apply_failed, cx),
            AppUpdateState::Failed { failure, release } => {
                self.failed_panel(*failure, release.as_deref(), cx)
            }
        }
    }

    fn available_panel(&self, release: &update::ReleaseInfo, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let mut headline = self
            .locale
            .with_value(Text::NewVersionAvailable, &release.version);
        if let Some(size) = release.asset_size {
            headline.push_str(" · ");
            headline.push_str(&format_mb(size));
        }
        let download_btn = primary_action_button(
            palette,
            "settings-download-update",
            self.locale.text(Text::DownloadUpdate),
            true,
        )
        .on_click(cx.listener(|view, _, _, cx| view.download_app_update(cx)));

        status_panel_frame(palette)
            .child(status_header_row(
                palette,
                headline,
                Some(self.current_version_label().into()),
                Tone::Neutral,
            ))
            .when_some(release.notes.as_deref(), |panel, notes| {
                panel.child(release_notes_preview(palette, notes))
            })
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .child(download_btn)
                    .child(external_release_link(
                        palette,
                        "settings-view-release-notes",
                        self.locale.text(Text::ViewReleaseNotes),
                        release.html_url.clone(),
                    )),
            )
    }

    fn ready_to_restart_panel(
        &self,
        staged: &update::StagedUpdate,
        apply_failed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette();
        let can_apply = self.can_apply_app_update();
        let headline = self
            .locale
            .with_value(Text::UpdateReadyToRestart, &staged.version);
        let restart_btn = primary_action_button(
            palette,
            "settings-restart-update",
            self.locale.text(Text::RestartAndUpdate),
            can_apply,
        )
        .when(can_apply, |control| {
            control.on_click(cx.listener(|view, _, _, cx| view.restart_and_apply_update(cx)))
        });

        status_panel_frame(palette)
            .child(status_header_row(
                palette,
                headline,
                Some(self.locale.text(Text::Ready).into()),
                Tone::Ready,
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.muted))
                    .whitespace_normal()
                    .child(self.locale.text(Text::UpdateReadyHint)),
            )
            .when(!can_apply, |panel| {
                panel.child(
                    div()
                        .text_size(px(12.))
                        .text_color(Tone::Attention.color(palette))
                        .whitespace_normal()
                        .child(self.locale.text(Text::UpdateBusyHint)),
                )
            })
            .when(apply_failed, |panel| {
                panel.child(save_error_text(
                    palette,
                    self.locale.text(Text::UpdateFailedApply),
                ))
            })
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .child(restart_btn)
                    .child(external_release_link(
                        palette,
                        "settings-staged-release-notes",
                        self.locale.text(Text::ViewReleaseNotes),
                        staged.html_url.clone(),
                    )),
            )
    }

    fn failed_panel(
        &self,
        failure: UpdateFailure,
        release: Option<&update::ReleaseInfo>,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette();
        let has_release = release.is_some();
        let link_url = release.map_or_else(
            || update::RELEASES_PAGE_URL.to_owned(),
            |r| r.html_url.clone(),
        );
        let retry_btn = outline_button(
            palette,
            "settings-retry-update",
            self.locale.text(Text::RetryUpdate),
        )
        .h(px(28.))
        .px_3()
        .text_size(px(12.))
        .on_click(cx.listener(move |view, _, _, cx| {
            if has_release {
                view.download_app_update(cx);
            } else {
                view.check_app_updates(cx);
            }
        }));

        status_panel_frame(palette)
            .child(status_header_row(
                palette,
                self.current_version_label(),
                None,
                Tone::Attention,
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(palette.danger))
                    .whitespace_normal()
                    .child(self.locale.text(failure_text(failure))),
            )
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .child(retry_btn)
                    .child(external_release_link(
                        palette,
                        "settings-open-github-releases",
                        self.locale.text(Text::OpenGitHubReleases),
                        link_url,
                    )),
            )
    }

    fn auto_check_updates_row(&self, palette: Palette, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("settings-auto-check-updates")
            .px_2()
            .py(px(6.))
            .rounded_md()
            .flex()
            .items_center()
            .gap_2()
            .cursor_default()
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .hover(move |style| style.bg(rgb(palette.hover)))
            .active(move |style| style.bg(rgb(palette.highlight)))
            .focus(move |style| style.border_color(rgb(palette.muted)))
            .child(checkbox_box(palette, self.auto_check_updates))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(palette.ink))
                    .child(self.locale.text(Text::AutoCheckUpdates)),
            )
            .on_click(cx.listener(|view, _, _, cx| view.toggle_auto_check_updates(cx)))
    }
}

fn status_panel_frame(palette: Palette) -> Div {
    div()
        .p_3()
        .rounded_md()
        .bg(rgb(palette.panel))
        .border_1()
        .border_color(rgb(palette.line))
        .flex()
        .flex_col()
        .gap_2()
}

fn status_header_row(
    palette: Palette,
    primary: impl Into<SharedString>,
    trailing: Option<SharedString>,
    trailing_tone: Tone,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.ink))
                .child(primary.into()),
        )
        .when_some(trailing, |row, status| {
            row.child(
                div()
                    .text_size(px(12.))
                    .text_color(trailing_tone.color(palette))
                    .child(status),
            )
        })
}

fn release_notes_preview(palette: Palette, notes: &str) -> Div {
    div()
        .pt_2()
        .border_t_1()
        .border_color(rgb(palette.line))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(rgb(palette.muted))
        .whitespace_normal()
        .child(notes.to_owned())
}

fn primary_action_button(
    palette: Palette,
    id: &'static str,
    label: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    button(palette, id, label, true)
        .h(px(28.))
        .px_3()
        .text_size(px(12.))
        .cursor_default()
        .tab_index(0)
        .tab_stop(enabled)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus(move |style| style.border_color(rgb(palette.muted)))
        .when(!enabled, |control| control.opacity(0.5))
}

fn external_release_link(
    palette: Palette,
    id: &'static str,
    label: &'static str,
    url: String,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_1()
        .py(px(2.))
        .rounded_sm()
        .border_1()
        .border_color(gpui::transparent_black())
        .text_size(px(12.))
        .text_color(rgb(palette.muted))
        .cursor_pointer()
        .tab_index(0)
        .hover(move |style| style.text_color(rgb(palette.ink)).underline())
        .focus(move |style| style.border_color(rgb(palette.muted)))
        .on_click(move |_, _, cx| cx.open_url(&url))
        .child(label)
}

const fn failure_text(failure: UpdateFailure) -> Text {
    match failure {
        UpdateFailure::Network => Text::UpdateCheckFailedNetwork,
        UpdateFailure::RateLimited => Text::UpdateCheckFailedRateLimited,
        UpdateFailure::NotWritable => Text::UpdateFailedNotWritable,
        UpdateFailure::Integrity => Text::UpdateFailedIntegrity,
        UpdateFailure::ApplyFailed => Text::UpdateFailedApply,
        UpdateFailure::Generic => Text::UpdateFailedGeneric,
    }
}
