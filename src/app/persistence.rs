//! Saving settings and the session, and the proxy settings.

use super::*;

/// How long a suspend or the end of the session waits for pending file
/// writes. fastframe-power holds the system back for 1.5 s before a
/// suspend (3 s at the end of a session), so a longer wait would only
/// answer after the system has gone ahead without us.
pub(super) const SUSPEND_FLUSH_TIMEOUT: Duration = Duration::from_millis(1500);

/// How old the saved resume point may grow while music plays.
pub(super) const SESSION_REFRESH: Duration = Duration::from_secs(30);

impl App {
    /// Note that a setting changed, so the file is saved shortly.
    pub fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
    }

    /// Note that the restorable session changed, so it is saved shortly.
    pub fn note_session_change(&mut self) {
        self.session_dirty = true;
    }

    pub(super) fn handle_proxy_restored(
        &mut self,
        config: crate::settings::ProxyConfig,
        password: Option<crate::credentials::ProxyPassword>,
    ) {
        if self.last_proxy_applied == 0 {
            self.applied_proxy = config;
        }
        if !self.proxy_form_edited
            && self.proxy_request == 0
            && let Some(password) = password
        {
            self.settings.restore_proxy_password(&password);
        }
    }

    pub(super) fn handle_proxy_password_stored(&mut self) {
        if self.settings.proxy_password_legacy {
            self.settings.proxy_password_legacy = false;
            self.save_settings();
        }
    }

    pub(super) fn request_proxy(&mut self, sign_in: bool) {
        let config = match self.settings.proxy_config() {
            Ok(config) => config,
            Err(error) => {
                self.toast_error(error);
                return;
            }
        };
        self.proxy_request = self.proxy_request.wrapping_add(1);
        let request = self.proxy_request;
        self.pending_proxy_preferences
            .insert(request, self.settings.proxy_preferences());
        self.backend.send(if sign_in {
            Command::SignIn {
                request,
                config,
                client_id: self.settings.web_client_id.clone(),
            }
        } else {
            Command::ApplyProxy { request, config }
        });
    }

    pub(super) fn handle_proxy_applied(
        &mut self,
        request: u64,
        config: crate::settings::ProxyConfig,
        result: Result<bool, String>,
    ) {
        let Some(preferences) = self.pending_proxy_preferences.remove(&request) else {
            return;
        };
        if request < self.last_proxy_applied {
            return;
        }
        match result {
            Ok(restarted) => {
                self.last_proxy_applied = request;
                self.applied_proxy = config;
                self.applied_proxy_preferences = preferences;
                self.save_settings();
                if restarted && self.local_ready {
                    self.toast(gettext(self.locale, "Proxy applied. Restarting local playback."));
                } else {
                    self.toast(gettext(self.locale, "Proxy settings applied"));
                }
            }
            Err(error) => self.toast_error(
                gettext(
                    self.locale,
                    // Translators: {error} is an error message.
                    "Proxy could not be applied: {error}. Previous connection settings are still in use.",
                )
                .replace("{error}", &error.to_string()),
            ),
        }
    }

    pub(super) fn save_settings(&mut self) {
        if self.settings.proxy_password_legacy {
            self.settings_dirty = false;
            self.last_settings_save = Instant::now();
            // Do not erase the sole surviving legacy password when the native
            // store is locked. Its successful callback owns retrying this save.
            return;
        }
        self.settings_dirty = false;
        self.last_settings_save = Instant::now();
        if self.offline {
            // Demo data must never overwrite the person's real preferences.
            return;
        }
        let mut saved = self.settings.clone();
        self.applied_proxy_preferences.apply_to(&mut saved);
        if let Some(text) = saved.encode() {
            self.files.write(
                &self.dirs.settings_file(),
                text,
                fastframe_file::Access::Default,
            );
        }
    }

    /// Persist state when a window closes (to the tray or for good).
    pub fn save_state(&mut self) {
        self.save_settings();
        self.save_session();
        self.finish_listening();
        self.receive_stats(Duration::from_secs(5));
        self.save_stats();
        self.save_liked_ids();
    }

    /// Write the restorable session: page, recents, resume point, sorts.
    pub(super) fn save_session(&mut self) {
        self.session_dirty = false;
        self.last_session_save = Instant::now();
        if let Some(now) = self.now_playing() {
            // A paused song from a sorted view has no context to report, but
            // its playlist is still what it plays from (#1013).
            let same_song = self.resume_track.as_deref() == Some(now.uri.as_str());
            self.resume_context = self
                .playing_context_uri()
                .or_else(|| self.resume_context.clone().filter(|_| same_song));
            self.resume_track = Some(now.uri.clone());
            self.resume_position_ms = now.position_ms;
        }
        if !self.offline {
            let session = SessionState {
                soloist_onboarding: self.soloist_onboarding,
                soloist_output_volume: Some(self.backend.soloist_output_volume.percent()),
                soloist_volume: self.backend.soloist_output_volume.remembered(),
                lyrics_translation_hidden: self.lyrics_translation_hidden,
                device_history: self.device_history.clone(),
                episode_marks: self.episode_marks.clone(),
                last_page: Some(self.page().encode()),
                recent_contexts: self.recent_contexts.clone(),
                last_context: self.resume_context.clone(),
                last_track: self.resume_track.clone(),
                last_position_ms: self.resume_position_ms,
                collapsed_folders: self.collapsed_folders.clone(),
                rootlist: self.rootlist_cache.clone(),
                last_account: self.last_account.clone(),
                last_added_queue: if self.resume_queue.is_empty() {
                    self.manual_queue.clone()
                } else {
                    // Never resumed this session; the owed queue carries over.
                    self.resume_queue.clone()
                },
                last_queue_rows: self
                    .queue
                    .get()
                    .map(|queue| queue.queue.iter().take(30).cloned().collect())
                    .unwrap_or_default(),
                shuffle_on: self.shuffle_wanted,
                repeat: self.local_repeat().api_name().into(),
                sorts: self
                    .table_sorts
                    .iter()
                    .map(|(page, sort)| (page.encode(), *sort))
                    .collect(),
                window_size: self.window_geometry.size,
                window_pos: self.window_geometry.position,
                window_maximized: self.window_geometry.maximized,
                queue_open: Some(self.show_queue_panel),
                queue_tab: Some(self.queue_tab.encode().to_string()),
                lyrics_fullscreen_from: self.lyrics_fullscreen.map(|fullscreen| {
                    crate::settings::WindowMode {
                        fullscreen,
                        maximized: self.lyrics_restore_maximized,
                    }
                }),
            };
            if let Some(text) = session.encode() {
                self.files.write(
                    &self.dirs.session_file(),
                    text,
                    fastframe_file::Access::Default,
                );
            }
        }
    }

    /// Waits, for a bounded time, until every handed-over file write is on
    /// the disk. Exit calls it; nothing else should. A timeout is logged.
    pub fn flush_files(&self) -> bool {
        let statistics = self.stats_disk.flush(fastframe_file::FLUSH_TIMEOUT);
        self.files.flush(fastframe_file::FLUSH_TIMEOUT) && statistics
    }

    /// Final teardown at real quit.
    pub fn shutdown(&mut self) {
        self.save_state();
        self.flush_files();
        self.backend.shutdown();
    }
}

#[cfg(test)]
mod tests;
