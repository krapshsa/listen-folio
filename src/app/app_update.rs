use super::{Message, Model, Workspace, dictionary};
use crate::update;
use gpui::Context;

pub(super) enum AppUpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(Box<update::ReleaseInfo>),
    Downloading {
        release: Box<update::ReleaseInfo>,
        downloaded: u64,
        total: Option<u64>,
    },
    Extracting(Box<update::ReleaseInfo>),
    ReadyToRestart {
        staged: update::StagedUpdate,
        apply_failed: bool,
    },
    Failed {
        failure: update::UpdateFailure,
        release: Option<Box<update::ReleaseInfo>>,
    },
}

impl AppUpdateState {
    pub(super) fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading { .. } | Self::Extracting(_)
        )
    }

    pub(super) fn needs_attention(&self) -> bool {
        matches!(
            self,
            Self::Available(_) | Self::ReadyToRestart { .. } | Self::Failed { .. }
        )
    }

    pub(super) fn take_release(&mut self) -> Option<Box<update::ReleaseInfo>> {
        match std::mem::replace(self, Self::Idle) {
            Self::Available(release)
            | Self::Downloading { release, .. }
            | Self::Extracting(release) => Some(release),
            Self::Failed { release, .. } => release,
            other => {
                *self = other;
                None
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UpdateCheckTrigger {
    Automatic,
    Manual,
}

impl Workspace {
    pub(super) fn can_apply_app_update(&self) -> bool {
        self.can_import()
            && !self.vocabulary_sync.in_flight
            && !self
                .models
                .iter()
                .any(|state| matches!(state, Model::Downloading(_)))
            && !self.import_tools.iter().any(|status| status.is_downloading())
            && !self.dictionary_packs.iter().any(|status| {
                matches!(
                    status,
                    dictionary::PackStatus::Downloading(..) | dictionary::PackStatus::Indexing
                )
            })
    }

    pub(super) fn check_app_updates(&mut self, cx: &mut Context<Self>) {
        if !update::supports_updates() || self.app_update.is_busy() {
            return;
        }
        self.app_update_generation = self.app_update_generation.wrapping_add(1);
        let generation = self.app_update_generation;
        self.app_update = AppUpdateState::Checking;
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = update::check_for_updates();
                let _ = sender.try_send(Message::AppUpdateChecked(
                    generation,
                    UpdateCheckTrigger::Manual,
                    result,
                ));
            })
            .detach();
        cx.notify();
    }

    pub(super) fn download_app_update(&mut self, cx: &mut Context<Self>) {
        if !update::supports_updates() || self.app_update.is_busy() {
            return;
        }
        let Some(release) = self.app_update.take_release() else {
            return;
        };
        self.app_update_generation = self.app_update_generation.wrapping_add(1);
        let generation = self.app_update_generation;
        let total = release.asset_size;
        let release_for_task = release.clone();
        self.app_update = AppUpdateState::Downloading {
            release,
            downloaded: 0,
            total,
        };
        let sender = self.sender.clone();
        cx.background_executor()
            .spawn(async move {
                let result = update::download_and_stage(&release_for_task, |progress| {
                    let _ = sender.try_send(Message::AppUpdateProgress(generation, progress));
                });
                let _ = sender.try_send(Message::AppUpdateStaged(generation, result));
            })
            .detach();
        cx.notify();
    }

    pub(super) fn restart_and_apply_update(&mut self, cx: &mut Context<Self>) {
        if !update::supports_updates() || !self.can_apply_app_update() {
            return;
        }
        let AppUpdateState::ReadyToRestart {
            staged,
            apply_failed,
        } = &mut self.app_update
        else {
            return;
        };
        match update::launch_updater(staged) {
            Ok(()) => cx.quit(),
            Err(error) => {
                log::error!(target: "Update", "Failed to launch updater: {:#}", error.detail);
                *apply_failed = true;
                cx.notify();
            }
        }
    }

    pub(super) fn toggle_auto_check_updates(&mut self, cx: &mut Context<Self>) {
        if !update::supports_updates() {
            return;
        }
        let next = !self.auto_check_updates;
        if let Err(error) = update::save_auto_check(next) {
            log::warn!(target: "Update", "Failed to save auto-update preference: {error}");
            self.save_errors.auto_check_updates = true;
            cx.notify();
            return;
        }
        self.auto_check_updates = next;
        self.save_errors.auto_check_updates = false;
        cx.notify();
    }

    pub(super) fn handle_app_update_checked(
        &mut self,
        generation: u64,
        trigger: UpdateCheckTrigger,
        result: std::result::Result<update::CheckOutcome, update::UpdateError>,
    ) {
        if generation != self.app_update_generation {
            return;
        }
        match result {
            Ok(update::CheckOutcome::UpToDate) => {
                self.app_update = AppUpdateState::UpToDate;
                log::info!(
                    target: "Update",
                    "ListenFolio is up to date (v{}).",
                    update::CURRENT_VERSION
                );
            }
            Ok(update::CheckOutcome::Available(release)) => {
                log::info!(
                    target: "Update",
                    "Update available: ListenFolio v{}.",
                    release.version
                );
                self.app_update = AppUpdateState::Available(release);
            }
            Err(error) => {
                log::warn!(
                    target: "Update",
                    "Failed to check for updates: {:#}",
                    error.detail
                );
                self.app_update = if trigger == UpdateCheckTrigger::Manual {
                    AppUpdateState::Failed {
                        failure: error.kind,
                        release: None,
                    }
                } else {
                    AppUpdateState::Idle
                };
            }
        }
    }

    pub(super) fn handle_app_update_progress(
        &mut self,
        generation: u64,
        progress: update::UpdateProgress,
    ) {
        if generation != self.app_update_generation {
            return;
        }
        match progress {
            update::UpdateProgress::Downloading { downloaded, total } => {
                if let AppUpdateState::Downloading {
                    downloaded: current,
                    total: current_total,
                    ..
                } = &mut self.app_update
                {
                    *current = downloaded;
                    *current_total = total;
                }
            }
            update::UpdateProgress::Extracting => {
                if let Some(release) = self.app_update.take_release() {
                    self.app_update = AppUpdateState::Extracting(release);
                }
            }
        }
    }

    pub(super) fn handle_app_update_staged(
        &mut self,
        generation: u64,
        result: std::result::Result<update::StagedUpdate, update::UpdateError>,
    ) {
        if generation != self.app_update_generation {
            return;
        }
        match result {
            Ok(staged) => {
                self.app_update = AppUpdateState::ReadyToRestart {
                    staged,
                    apply_failed: false,
                };
            }
            Err(error) => {
                log::error!(
                    target: "Update",
                    "Failed to download or verify update: {:#}",
                    error.detail
                );
                let release = self.app_update.take_release();
                self.app_update = AppUpdateState::Failed {
                    failure: error.kind,
                    release,
                };
            }
        }
    }
}
