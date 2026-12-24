//! Soloist: its connection, preferences, retries and Connect device.

use super::*;

/// What Soloist's state does to the window: see `App::soloist_view`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoloistView {
    App,
    Loading,
    Setup,
}

/// How long a returning listener may see the loading screen for one step of
/// Soloist's start. Past this the app opens and a banner carries on.
pub(super) const SOLOIST_LOADING_GRACE: Duration = Duration::from_secs(10);

/// How soon to look again for a Soloist that just signed in: Spotify lists it
/// about a second later.
pub(super) const SOLOIST_DEVICE_RETRY: Duration = Duration::from_secs(1);

/// Every start reports pairing until Soloist answers, and a dropped session
/// usually comes back. Only past this does it need the listener.
pub(crate) const SOLOIST_PAIRING_GRACE: Duration = Duration::from_secs(20);

/// The waits before Spotifast starts a stopped player again by itself.
pub(super) const SOLOIST_RETRIES: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(10),
    Duration::from_secs(30),
];

/// A player that ran this long starts its retries from the first again.
pub(super) const SOLOIST_STABLE: Duration = Duration::from_secs(60);

/// How long Soloist's preferences settle before it restarts with them, so
/// several changes in a row cost one restart.
pub(super) const SOLOIST_PREFS_SETTLE: Duration = Duration::from_millis(600);

/// How many of Soloist's format reports to keep: it opens the next song's
/// file before the current one ends, so they are matched by track URI.
pub(super) const SOLOIST_STREAMS_KEPT: usize = 3;

/// How often a volume drag updates our own Soloist.
pub(super) const SOLOIST_VOLUME_PACE: Duration = Duration::from_millis(100);

impl App {
    pub fn show_soloist_onboarding(&self) -> bool {
        self.soloist_onboarding != crate::settings::SoloistOnboarding::Complete
            && crate::soloist::install::supported()
            && self.is_connected()
            && self.user.as_ref().is_some_and(|user| {
                user.product
                    .as_deref()
                    .is_none_or(|product| product == "premium")
            })
    }

    /// What Soloist's state does to the window. Setup belongs to people who
    /// have not finished it. Once they have, nothing Soloist does takes the
    /// app away: a stopped player is a banner over a working library.
    pub fn soloist_view(&self) -> SoloistView {
        use crate::soloist::Status;
        if self.show_soloist_onboarding() {
            SoloistView::Setup
        } else if !self.soloist_waiting()
            || self.soloist_settled
            || matches!(self.soloist_status, Status::NeedsKey | Status::Failed(_))
        {
            SoloistView::App
        } else {
            SoloistView::Loading
        }
    }

    /// Spotifast is bringing the player back and needs nothing from the
    /// listener, so a song chosen now waits for it.
    pub fn soloist_recovering(&self) -> bool {
        use crate::soloist::Status;
        self.soloist_waiting()
            && self.soloist_view() == SoloistView::App
            && match self.soloist_status {
                Status::NeedsKey => false,
                Status::Failed(_) => self.soloist_retry_at.is_some(),
                Status::Pairing { .. } | Status::Ready { .. } => {
                    self.soloist_status_at.elapsed() < SOLOIST_PAIRING_GRACE
                }
                _ => true,
            }
    }

    /// Soloist's own local process still uses the remote command path and
    /// queue capabilities. Its private audio route is tracked separately.
    pub fn targets_own_soloist(&self) -> bool {
        matches!(self.target(), Target::Remote(Some(id)) if self.soloist_device_id.as_ref() == Some(&id))
    }

    /// Whether our own Soloist plays: music on this computer, though it is
    /// followed as a Connect device rather than through `local`.
    pub(super) fn own_soloist_plays(&self) -> bool {
        let Some(own) = self.soloist_device_id.as_deref() else {
            return false;
        };
        let Some(remote) = self.remote_fresh() else {
            return false;
        };
        let device = remote.state.device.as_ref();
        device.and_then(|device| device.id.as_deref()) == Some(own)
            && match self.optimistic_playing {
                Some((playing, at)) if at.elapsed() < PLAYBACK_HOLD => playing,
                _ => remote.state.is_playing,
            }
    }

    pub fn soloist_stream(&self, uri: &str) -> Option<&crate::soloist::quality::Stream> {
        if !self.targets_own_soloist() {
            return None;
        }
        self.soloist_streams
            .iter()
            .rev()
            .find(|stream| stream.uri == uri || stream.uri.is_empty())
    }

    pub(super) fn soloist_prefs(&self) -> crate::soloist::quality::Prefs {
        crate::soloist::quality::Prefs {
            quality: self.settings.soloist_quality,
            normalize: self.settings.soloist_normalize,
        }
    }

    /// Only the Mac rerenderer owns a fader after capture. Windows observes
    /// Soloist's output; Linux already applies synchronized Connect volume.
    pub(super) fn has_soloist_output_volume(&self) -> bool {
        cfg!(all(target_os = "macos", feature = "soloist-native-audio"))
            && self.settings.soloist_enabled
            && self.soloist_audio
    }

    /// The level Linux's route plays our Soloist at. A change is heard from
    /// here at once; Soloist is told, and its report catches up behind.
    pub(super) fn soloist_route_volume(&self) -> Option<u8> {
        (cfg!(target_os = "linux") && self.settings.soloist_enabled && self.soloist_audio)
            .then(|| self.backend.soloist_output_volume.route_percent())
            .flatten()
    }

    /// The built-in sink or an audible processing route from our Soloist child.
    pub fn audio_processing_available(&self) -> bool {
        !self.settings.soloist_enabled || (self.soloist_audio && !cfg!(target_os = "windows"))
    }

    /// Windows process capture can observe audio without processing its output.
    pub fn visualizers_available(&self) -> bool {
        !self.settings.soloist_enabled || self.soloist_audio
    }

    pub fn visualizer_sounding(&self, now: Option<&NowPlaying>) -> bool {
        now.is_some_and(|now| {
            (now.playing || now.loading)
                && (now.local || (self.soloist_audio && self.targets_own_soloist()))
        })
    }

    pub fn visualizer_lag(&self) -> usize {
        if self.soloist_audio && self.targets_own_soloist() {
            0
        } else {
            crate::vis::LAG
        }
    }

    /// A running child is not usable until its Connect device has been
    /// verified against the signed-in account. Never fall through to the
    /// built-in player while the chosen player is starting or needs help.
    pub fn soloist_waiting(&self) -> bool {
        self.settings.soloist_enabled
            && !(matches!(self.soloist_status, crate::soloist::Status::Ready { .. })
                && self.soloist_device_id.is_some())
    }

    pub fn soloist_wait_message(&self) -> Cow<'static, str> {
        use crate::soloist::Status;
        match self.soloist_status {
            Status::Starting | Status::Off => gettext(self.locale, "Starting Soloist…"),
            Status::Downloading { .. } => gettext(self.locale, "Downloading Soloist from Spotify…"),
            Status::Ready { .. } => gettext(self.locale, "Verifying Soloist…"),
            Status::Pairing { .. } | Status::NeedsKey | Status::Failed(_) => {
                gettext(self.locale, "Connecting to Spotify…")
            }
        }
    }

    pub(super) fn clear_soloist_target(&mut self) {
        self.soloist_handback = false;
        let Some(id) = self.soloist_device_id.take() else {
            return;
        };
        if self.selected_device.as_deref() == Some(id.as_str()) {
            self.selected_device = None;
        }
        if self.transferring_to.as_deref() == Some(id.as_str()) {
            self.transferring_to = None;
        }
        if self
            .remote
            .as_ref()
            .and_then(|remote| remote.state.device.as_ref())
            .and_then(|device| device.id.as_deref())
            == Some(id.as_str())
        {
            self.remote = None;
            self.remote_poll_seq += 1;
            self.remote_poll_pending = false;
        }
    }

    pub(super) fn on_soloist(&mut self, update: crate::soloist::Update) {
        use crate::soloist::{Status, Update};
        match update {
            Update::Status(status) => {
                let ready = matches!(status, Status::Ready { .. });
                if matches!(status, Status::Ready { .. } | Status::Pairing { .. }) { self.soloist_key.clear(); }
                if std::mem::discriminant(&status) != std::mem::discriminant(&self.soloist_status) {
                    self.soloist_status_at = Instant::now();
                }
                if !ready {
                    // Remembered before the target goes: the player may stop
                    // mid-song, and its song should carry on when it is back.
                    if self.soloist_device_id.is_some()
                        && self.targets_own_soloist()
                        && self.now_playing().is_some_and(|now| now.playing)
                    {
                        self.soloist_resume = true;
                        // Where the song has got to, should it have to be
                        // started again rather than carried on.
                        self.save_session();
                    }
                    self.soloist_audio = false;
                    self.clear_soloist_target();
                    self.backend.send(Command::SoloistDevice(None));
                }
                if let Status::Ready { version, .. } = &status && self.soloist_update.as_ref() == Some(version) { self.soloist_update = None; }
                if let Status::Failed(failure) = &status {
                    self.schedule_soloist_retry(&failure.clone());
                }
                if matches!(status, Status::NeedsKey) {
                    self.soloist_give_up();
                }
                self.soloist_status = status;
                if ready {
                    self.devices_fetched_at = None;
                    self.refresh_devices();
                }
            }
            Update::Audio(available) => self.soloist_audio = available && self.settings.soloist_enabled && matches!(self.soloist_status, Status::Ready { .. }),
            Update::OutputVolume => self.session_dirty = true,
            Update::Changed { queue } => {
                if self.soloist_device_id.is_some() {
                    self.poll_remote_soon();
                    if queue { self.queue_fetched_at = None; }
                }
            }
            Update::UpdateReady(version) => self.soloist_update = Some(version),
            Update::UpdateFailed => self.toast_error(gettext(self.locale, "Soloist could not download its renewal. It will retry tomorrow; the current build is still installed.")),
            Update::RolledBack => self.toast(gettext(self.locale, "Spotify's new Soloist build kept crashing on this computer, so Spotifast went back to the previous one.")),
            Update::Stream(Some(stream)) => {
                self.soloist_streams.retain(|kept| kept.uri != stream.uri);
                self.soloist_streams.push(stream);
                if self.soloist_streams.len() > SOLOIST_STREAMS_KEPT {
                    self.soloist_streams.remove(0);
                }
            }
            Update::Stream(None) => self.soloist_streams.clear(),
            Update::KeyNotKept => {
                let message = if crate::credentials::sealed_by_portal() {
                    gettext(self.locale, "Soloist will use this key until Spotifast quits, but can't save it: no Secret portal backend answered. Enable one, such as GNOME Keyring or KWallet, to keep the key.")
                } else {
                    gettext(self.locale, "Soloist will use this key until Spotifast quits, but can't save it: the system credential store is unavailable. Unlock or enable it to keep the key.")
                };
                self.toast_error(message);
            }
            Update::Registered => {
                // Read the device list now rather than on the next retry.
                if self.soloist_device_id.is_none() {
                    self.devices_fetched_at = None;
                }
            }
        }
    }

    /// Decides what a failure does next. Someone who finished setup gets
    /// their player back by itself a few times. During setup only a sign-in
    /// still being verified retries: anything else needs them to read it.
    pub(super) fn schedule_soloist_retry(&mut self, failure: &crate::soloist::Failure) {
        self.soloist_settled = true;
        if self
            .soloist_bound_at
            .take()
            .is_some_and(|at| at.elapsed() >= SOLOIST_STABLE)
        {
            self.soloist_retries = 0;
        }
        let returning = self.soloist_onboarding == crate::settings::SoloistOnboarding::Complete;
        let due = (self.settings.soloist_enabled
            && failure.retries()
            && (returning || *failure == crate::soloist::Failure::NotSignedIn))
            .then(|| SOLOIST_RETRIES.get(self.soloist_retries))
            .flatten();
        self.soloist_retry_at = due.map(|wait| Instant::now() + *wait);
        if due.is_none() {
            self.soloist_give_up();
        }
    }

    /// Nothing will bring the player back unasked: a song held for it would
    /// only start at some surprising later moment.
    pub(super) fn soloist_give_up(&mut self) {
        self.soloist_retry_at = None;
        if self.queued_play.take().is_some() {
            self.clear_play_pending();
        }
    }

    pub(super) fn apply_soloist_prefs_when_due(&mut self, ctx: &egui::Context) {
        let Some(changed) = self.soloist_prefs_changed else {
            return;
        };
        let due = changed + SOLOIST_PREFS_SETTLE;
        let now = Instant::now();
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }
        self.soloist_prefs_changed = None;
        self.save_settings();
        if self.settings.soloist_enabled {
            // New preferences are no request to play here: Soloist takes
            // playback back only if it had it, never from another device.
            let selected = self.targets_own_soloist();
            self.on_soloist(crate::soloist::Update::Status(
                crate::soloist::Status::Starting,
            ));
            self.apply(Action::RetrySoloist, ctx);
            self.soloist_select = selected;
        }
    }

    pub(super) fn retry_soloist_when_due(&mut self, ctx: &egui::Context) {
        let Some(at) = self.soloist_retry_at else {
            return;
        };
        let now = Instant::now();
        if now < at {
            ctx.request_repaint_after(at - now);
            return;
        }
        self.soloist_retry_at = None;
        self.soloist_retries += 1;
        self.soloist_status = crate::soloist::Status::Starting;
        self.soloist_status_at = now;
        self.backend.send(Command::Soloist {
            enabled: true,
            key: None,
            prefs: self.soloist_prefs(),
        });
    }

    pub(super) fn bind_soloist_device(&mut self) {
        let crate::soloist::Status::Ready { name, .. } = &self.soloist_status else {
            return;
        };
        // Authenticated Web API discovery proves the paired player belongs to
        // the account signed in here. Reject ambiguous names and missing IDs.
        let matching: Vec<_> = self
            .devices
            .iter()
            .filter(|device| device.name == *name && device.id.is_some())
            .collect();
        // Spotify's list leaves out a quiet device now and then. Soloist is
        // still running and signed in, so one short list changes nothing.
        if matching.is_empty() && self.soloist_device_id.is_some() {
            return;
        }
        let device = (matching.len() == 1).then(|| matching[0].clone());
        let newly_bound = self.soloist_device_id.is_none();
        self.soloist_device_id = device.as_ref().and_then(|device| device.id.clone());
        self.backend.send(Command::SoloistDevice(device));
        if newly_bound && let Some(id) = self.soloist_device_id.clone() {
            self.soloist_settled = true;
            self.soloist_retry_at = None;
            self.soloist_bound_at = Some(Instant::now());
            // A setup resumed from an earlier run has nothing left to show.
            if self.soloist_onboarding == crate::settings::SoloistOnboarding::Setup
                && !self.soloist_setup_chosen
            {
                self.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
                self.save_session();
            }
            let playing_on = self
                .remote_fresh()
                .filter(|remote| remote.state.is_playing)
                .map(|remote| remote.state.device.as_ref().and_then(|d| d.id.as_deref()));
            // librespot connects first and may take the last session over by
            // itself. That is no other device the listener chose, and a song
            // whose key Spotify refuses never makes `local` active.
            let built_in_playing = self.local_device_id.is_some()
                && playing_on == Some(self.local_device_id.as_deref());
            let elsewhere =
                !built_in_playing && playing_on.is_some_and(|device| device != Some(id.as_str()));
            // A song paused on another device is that device's too.
            let built_in_has_it =
                built_in_playing || (self.local.is_active() && self.remote_elsewhere().is_none());
            let resume = std::mem::take(&mut self.soloist_resume) && !elsewhere;
            if self.queued_play.is_some() {
                // A song chosen while the player was away outranks what it
                // was playing before.
                self.soloist_select = false;
                self.selected_device = Some(id);
                self.replay_queued_play();
            } else if std::mem::take(&mut self.soloist_select) {
                let play = resume || self.now_playing().is_some_and(|now| now.playing);
                self.transfer_remote(id, play);
                self.soloist_handback = resume;
            } else if resume {
                self.transfer_remote(id, true);
                self.soloist_handback = true;
            } else if built_in_has_it && self.selected_device.is_none() {
                let play = built_in_playing || self.now_playing().is_some_and(|now| now.playing);
                self.transfer_remote(id, play);
            } else if !self.local.is_active() && self.selected_device.is_none() && !elsewhere {
                self.selected_device = Some(id);
            }
            self.poll_remote_soon();
        }
    }

    /// Soloist is signed in and Spotify's account has yet to list it.
    pub(super) fn soloist_device_awaited(&self) -> bool {
        matches!(self.soloist_status, crate::soloist::Status::Ready { .. })
            && self.soloist_device_id.is_none()
    }

    /// Whether to look again within `SOLOIST_DEVICE_RETRY` for a Soloist
    /// that just signed in: during the pairing grace, while the last read
    /// of the list worked.
    pub(super) fn soloist_device_retry_soon(&self) -> bool {
        self.soloist_device_awaited()
            && !self.devices_failed
            && self.soloist_status_at.elapsed() < SOLOIST_PAIRING_GRACE
    }
}

#[cfg(test)]
mod tests;
