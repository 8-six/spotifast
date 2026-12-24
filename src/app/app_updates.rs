//! Checking for, announcing and installing new versions.

use super::*;

impl App {
    /// What the update helper said when it started this copy again
    /// instead of the new version. Windows Installer can install an update
    /// that only a restart of the computer puts in place (#1055): that is
    /// news, not a failure, so it is shown as information.
    pub fn report_update_failure(&mut self, error: String) {
        if error == fastframe_update::Launch::RESTART_TO_FINISH {
            log::info!("{error}");
            self.toast(gettext(
                self.locale,
                "The update is installed. Restart your computer to finish it.",
            ));
        } else {
            self.toast_error(error);
        }
    }

    pub(super) fn check_for_updates(&mut self, manual: bool) {
        if self.update_checking
            || (self.offline && self.update_source.is_github())
            || !matches!(
                self.update_download,
                crate::updates::DownloadState::Idle | crate::updates::DownloadState::Failed(_)
            )
        {
            return;
        }
        self.update_checking = true;
        self.last_update_check = Some(Instant::now());
        self.backend.send(Command::CheckForUpdates {
            manual,
            source: self.update_source.clone(),
        });
    }

    /// How the release [`App::update`] names reaches this copy, if it can
    /// install it: on its own, or when the person asks.
    pub fn update_offer(&self) -> Option<crate::updates::Offer> {
        self.update.as_ref().map(|release| {
            crate::updates::offer(
                &release.version,
                self.settings.update_automatically,
                self.settings.newest_run.as_deref(),
            )
        })
    }

    /// Remembers the newest version that ran here, for
    /// [`crate::updates::policy`]: a person who went back to an older
    /// version is not updated past the one they left on its own.
    pub fn remember_newest_run(&mut self) {
        let newest = crate::updates::policy::newest_run(
            crate::updates::VERSION,
            self.settings.newest_run.as_deref(),
        );
        if self.settings.newest_run.as_deref() != Some(newest.as_str()) {
            self.settings.newest_run = Some(newest);
            self.mark_settings_dirty();
        }
    }

    /// Takes an automatic update step now, or holds it until the connection
    /// is neither metered nor down.
    pub(super) fn take_update_step(&mut self, step: HeldUpdate) {
        if self.downloads_wait() {
            self.held_update = Some(step);
            return;
        }
        match step {
            HeldUpdate::Download => self.actions.push(Action::DownloadUpdate),
        }
    }
}

#[cfg(test)]
mod tests;
