//! Where playback happens: this computer or another Connect device, and moving between them.

use super::*;

pub(super) const DEVICES_FRESH: Duration = Duration::from_secs(12);

/// How long a failed device read still explains a "Device not found" 404.
/// Spotify's answer after a cooldown describes the request it turned away,
/// not the device list read a minute earlier.
pub(super) const DEVICE_FAILURE_FRESH: Duration = Duration::from_secs(30);

/// How long a device Spotify lists but refuses with "not found" (an Echo that
/// has gone quiet) gets to wake before the switch is reported as failed, and
/// how often the switch is tried again meanwhile.
pub(super) const DEVICE_WAKE_TIMEOUT: Duration = Duration::from_secs(20);

pub(super) const DEVICE_WAKE_RETRY: Duration = Duration::from_secs(2);

pub struct RemoteSnapshot {
    pub state: PlaybackState,
    pub received_at: Instant,
}

/// A play sent to another device by its id, kept until Spotify answers.
pub(super) struct PlaySent {
    pub(super) device: String,
    /// The play to start, or `None` for Play resuming what the device holds.
    pub(super) request: Option<PlayRequest>,
}

/// A play Spotify refused with 404, held while its device list says whether
/// the device is still there.
pub(super) struct GoneDeviceCheck {
    pub(super) play: PlaySent,
    pub(super) error: crate::api::ApiError,
}

/// The id of the device `state` says is playing.
pub(super) fn playing_device(state: &PlaybackState) -> Option<&str> {
    state
        .is_playing
        .then(|| state.device.as_ref()?.id.as_deref())
        .flatten()
}

/// A switch Spotify refused with 404, tried again while its device list still
/// has the device.
pub(super) struct WakingDevice {
    pub(super) id: String,
    pub(super) play: bool,
    pub(super) since: Instant,
    /// When to try again, or `None` while a try is on its way.
    pub(super) retry_at: Option<Instant>,
    /// Device lists in a row that no longer had it.
    pub(super) missing: u8,
    /// Where music was playing when the wait began, if anywhere.
    pub(super) playing_on: Option<String>,
    pub(super) error: crate::api::ApiError,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Local,
    Remote(Option<String>),
}

pub(super) fn remote_action_label(locale: Locale, action: RemoteAction) -> Cow<'static, str> {
    match action {
        RemoteAction::Play => gettext(locale, "Couldn't start playback"),
        RemoteAction::Pause => gettext(locale, "Couldn't pause"),
        RemoteAction::Next => gettext(locale, "Couldn't skip"),
        RemoteAction::Previous => gettext(locale, "Couldn't go back"),
        RemoteAction::Seek => gettext(locale, "Couldn't seek"),
        RemoteAction::Volume { .. } => gettext(locale, "Couldn't change the volume"),
        RemoteAction::Shuffle => gettext(locale, "Couldn't change shuffle"),
        RemoteAction::Repeat => gettext(locale, "Couldn't change repeat"),
    }
}

/// Why the last device list read failed. Only Spotify turning the request
/// away, or its own server failing, explains a "Device not found" answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeviceReadFailure {
    RateLimited,
    Status(u16),
    Network,
    Other,
}

impl DeviceReadFailure {
    pub(super) fn from_error(error: &crate::api::ApiError) -> Self {
        match error {
            crate::api::ApiError::RateLimited | crate::api::ApiError::QuotaExhausted => {
                Self::RateLimited
            }
            crate::api::ApiError::Status { status, .. } => Self::Status(*status),
            crate::api::ApiError::Network(_) => Self::Network,
            _ => Self::Other,
        }
    }

    pub(super) fn explains_outage(self) -> bool {
        matches!(self, Self::RateLimited | Self::Status(429 | 500..=599))
    }
}

/// What a failed remote action adds after Spotify's answer. A 404 usually
/// means the chosen device is gone, but right after the device list itself
/// was rate limited or failed, the 404 is Spotify's answer about that
/// request, not a device the listener failed to choose (#1292).
pub(super) fn remote_error_hint(
    status: Option<u16>,
    devices_failure: Option<DeviceReadFailure>,
    devices_failed_at: Option<Instant>,
    locale: Locale,
) -> String {
    if status != Some(404) {
        return String::new();
    }
    let device_list_outage = devices_failure.is_some_and(DeviceReadFailure::explains_outage)
        && devices_failed_at.is_some_and(|at| at.elapsed() <= DEVICE_FAILURE_FRESH);
    let hint = if device_list_outage {
        gettext(
            locale,
            "Spotify is rate limiting requests or having an outage; try again in a moment.",
        )
    } else {
        gettext(locale, "Choose a device from the devices menu first.")
    };
    format!(" {hint}")
}

impl App {
    pub(super) fn remote_fresh(&self) -> Option<&RemoteSnapshot> {
        self.remote
            .as_ref()
            .filter(|remote| remote.received_at.elapsed() < REMOTE_FRESH)
    }

    /// Playback on another device, playing or holding a song to resume. The
    /// Web API reports a Sonos without its device id.
    pub(super) fn remote_elsewhere(&self) -> Option<&RemoteSnapshot> {
        self.remote_fresh().filter(|remote| {
            let device = remote.state.device.as_ref();
            let is_local = device
                .and_then(|device| device.id.as_deref())
                .is_some_and(|id| Some(id) == self.local_device_id.as_deref());
            !is_local && (remote.state.is_playing || remote.state.item.is_some())
        })
    }

    /// Where playback commands go: this computer's player or a remote device.
    pub fn target(&self) -> Target {
        if self.local_ready && self.local.is_active() {
            return Target::Local;
        }
        if let Some(selected) = &self.selected_device
            && Some(selected.as_str()) != self.local_device_id.as_deref()
        {
            return Target::Remote(Some(selected.clone()));
        }
        if let Some(remote) = self.remote_elsewhere() {
            let device = remote.state.device.as_ref();
            return Target::Remote(device.and_then(|device| device.id.clone()));
        }
        // With Soloist chosen, the built-in player is never the fallback. A
        // transfer to it still on its way is a choice, not a fallback.
        if let Some(soloist) = &self.soloist_device_id
            && self.local_transfer_sequence.is_none()
        {
            return Target::Remote(Some(soloist.clone()));
        }
        if self.local_ready {
            Target::Local
        } else {
            Target::Remote(None)
        }
    }

    pub(super) fn refresh_devices(&mut self) {
        if !self.is_connected() || self.devices_loading {
            return;
        }
        self.devices_loading = true;
        self.backend.api(ApiRequest::Devices);
    }

    // ---- playback --------------------------------------------------------------

    /// Undoes what a refused remote action showed and says why.
    pub(super) fn remote_failed(&mut self, action: RemoteAction, error: &crate::api::ApiError) {
        self.optimistic_playing = None;
        self.pending_remote_position = None;
        if matches!(action, RemoteAction::Volume { .. }) {
            self.pending_remote_volume = None;
            self.settled_remote_volume = None;
        }
        if matches!(
            action,
            RemoteAction::Play | RemoteAction::Next | RemoteAction::Previous
        ) && self
            .intent_track
            .as_ref()
            .is_some_and(|intent| matches!(intent.confirmation, TrackConfirmation::Remote { .. }))
        {
            self.intent_track = None;
        }
        let hint = remote_error_hint(
            error.status(),
            self.devices_failure,
            self.devices_failed_at,
            self.locale,
        );
        self.toast_error(format!(
            "{}: {error}.{hint}",
            remote_action_label(self.locale, action)
        ));
    }

    /// A play held for the device list fails after all.
    pub(super) fn play_failed(&mut self, error: crate::api::ApiError) {
        self.clear_play_pending();
        self.remote_failed(RemoteAction::Play, &error);
        self.poll_remote_soon();
    }

    /// Whether a device can still take commands: Spotify lists it, or it is
    /// a Sonos on the network, which Spotify leaves off its list while idle.
    pub(super) fn device_offered(&self, id: &str) -> bool {
        let listed = self
            .devices
            .iter()
            .any(|device| device.id.as_deref() == Some(id));
        let sonos = self.receivers.iter().any(|receiver| {
            crate::sonos::is_sonos(receiver) && receiver.device_id.as_deref() == Some(id)
        });
        listed || sonos
    }

    pub(super) fn remember_remote_play(
        &mut self,
        device: Option<&str>,
        request: Option<&PlayRequest>,
    ) {
        self.remote_plays_pending += 1;
        self.play_sent = device
            .filter(|_| self.remote_plays_pending == 1)
            .map(|device| PlaySent {
                device: device.to_owned(),
                request: request.cloned(),
            });
    }

    /// Forgets a play waiting for Spotify's answer or for the device list,
    /// so it cannot start after the listener asked for something newer.
    /// Says whether one was waiting.
    pub(super) fn drop_held_play(&mut self) -> bool {
        let sent = self.play_sent.take().is_some();
        self.gone_device_check.take().is_some() || sent
    }

    /// A new play, a Play press or another device chosen replaces whatever a
    /// 404 left waiting: a play, or a switch to a device yet to wake.
    pub(super) fn drop_held_requests(&mut self) {
        self.drop_held_play();
        self.waking_device = None;
        self.switch_retry = None;
    }

    /// Next or Previous through the saved song replaces a held play. The
    /// song that play showed is not coming, so the saved song shows again.
    pub(super) fn drop_held_play_for_resume(&mut self) {
        if self.drop_held_play() {
            self.intent_track = None;
            self.optimistic_playing = None;
        }
    }

    /// Soloist, when it is this computer's player and nothing else plays:
    /// where playback goes once the chosen device has left. Without it, the
    /// built-in player would take over from Soloist.
    pub(super) fn soloist_when_idle(&self) -> Option<String> {
        let elsewhere = self
            .remote_fresh()
            .is_some_and(|remote| remote.state.is_playing);
        self.soloist_device_id
            .clone()
            .filter(|_| !self.local.is_active() && !elsewhere)
    }

    /// Settles a play Spotify answered 404 for, now that its device list is
    /// in. A device still listed keeps the listener's choice, and the play
    /// fails as Spotify said. A device gone from the list is forgotten, and
    /// the play starts where playback goes now: this computer when its
    /// player is ready, as after a fresh start.
    pub(super) fn settle_gone_device_check(&mut self, check: GoneDeviceCheck) {
        let GoneDeviceCheck { play, error } = check;
        // Never send the failed play to a different remote device or
        // loop back to one still named by Spotify's playback state.
        let here = match self.target() {
            Target::Local => true,
            Target::Remote(Some(id)) => self.targets_own_soloist() && id != play.device,
            Target::Remote(None) => false,
        };
        if !here || self.device_offered(&play.device) {
            self.play_failed(error);
            return;
        }
        log::info!("Play: the chosen device left Spotify's list; playing here");
        self.clear_play_pending();
        // The resume decides afresh from what is really playing.
        self.optimistic_playing = None;
        match play.request {
            Some(request) => self.start_play(request, false),
            None => self.toggle_play(),
        }
    }

    pub(super) fn remote(&mut self, action: RemoteAction, device_id: Option<String>) {
        if device_id.is_none() && self.remote_fresh().is_none() {
            // Spotify would only answer "no active device found".
            self.clear_play_pending();
            self.toast(gettext(
                self.locale,
                "Nothing is playing. Pick something first",
            ));
            return;
        }
        self.backend.api(ApiRequest::Remote {
            action,
            device_id,
            play: None,
            position_ms: 0,
            percent: 0,
            flag: false,
            repeat: String::new(),
        });
    }

    /// Records only explicit choices for the currently verified account.
    pub(super) fn remember_device_choice(&mut self, device_id: &str) {
        if let Some(account) = self.user_id().map(str::to_owned) {
            self.device_history.record(&account, device_id);
            self.session_dirty = true;
        }
    }

    pub(super) fn transfer(&mut self, device_id: String) {
        self.note_playback_choice(Some(&device_id));
        self.transfer_started = Some(Instant::now());
        self.drop_held_requests();
        self.soloist_handback = false;
        self.queued_remote_volume = None;
        if self
            .pending_remote_volume
            .as_ref()
            .is_some_and(|pending| pending.device_id.as_deref() != Some(device_id.as_str()))
        {
            self.pending_remote_volume = None;
        }
        if self
            .settled_remote_volume
            .as_ref()
            .is_some_and(|settled| settled.device_id.as_deref() != Some(device_id.as_str()))
        {
            self.settled_remote_volume = None;
        }
        if Some(device_id.as_str()) == self.local_device_id.as_deref() {
            self.selected_device = None;
            self.transferring_to = None;
            self.show_devices = false;
            if !self.local.is_active() {
                // Connect transfers the active device's full playback state.
                // A Web API snapshot may be stale and cannot recreate its queue.
                self.queue_start_pending = Some(Target::Local);
                self.resume_load = None;
                self.local_transfer_sequence = Some(self.local.track_sequence);
                self.local_list = None;
                self.resume_queue.clear();
                self.queued_play = None;
                self.intent_track = None;
                self.assumed_context = None;
                self.optimistic_playing = None;
                self.clear_play_pending();
                self.backend.player(PlayerCommand::Transfer);
            }
            self.poll_remote_soon();
            return;
        }
        let play = self.now_playing().is_some_and(|now| now.playing);
        self.transfer_remote(device_id, play);
    }

    /// Only follow a change away from the selected device. A running
    /// speaker elsewhere is not enough to undo an explicit choice.
    pub(super) fn follow_takeover(&mut self, from: &str, device: &str) {
        if self.selected_device.as_deref() != Some(from)
            || from == device
            || device.is_empty()
            || self.local_device_id.as_deref() == Some(device)
        {
            return;
        }
        if self.takeover_held() {
            self.deferred_takeover = Some((from.to_owned(), device.to_owned()));
            return;
        }
        self.deferred_takeover = None;
        self.selected_device = Some(device.to_owned());
        self.queue_recheck_at = Some(Instant::now());
    }

    /// Whether our own play or transfer is still settling, so a switch
    /// waits for a fresh report.
    pub(super) fn takeover_held(&self) -> bool {
        (self.local_ready && self.local.is_active())
            || self.local_transfer_sequence.is_some()
            || self.queued_play.is_some()
            || self.activating_receiver.is_some()
            || self.pending_transfer_to.is_some()
            || self.any_play_pending()
            || self
                .transfer_started
                .is_some_and(|at| at.elapsed() < PLAYBACK_HOLD)
    }

    /// The listener chose where playback goes. A switch seen before that,
    /// or reported by a poll sent before it, must not undo the choice.
    pub(super) fn note_playback_choice(&mut self, device: Option<&str>) {
        self.deferred_takeover = None;
        self.takeover_after_poll = Some(self.remote_poll_seq);
        if let Some(device) = device {
            // Playback goes there now: a later switch counts from it, even
            // when the poll that would report it playing is skipped.
            self.takeover_origin = Some(device.to_owned());
        }
    }

    /// Polls also catch a switch when there is no Connect session. A
    /// deferred switch needs a fresh report of playback on that device.
    /// A paused report, common while another app starts a transfer, says
    /// nothing about where playback went: it keeps the origin and the
    /// deferred switch for the report that the new device plays.
    pub(super) fn check_takeover(&mut self, state: Option<&PlaybackState>) {
        if self.takeover_origin.is_none() {
            self.takeover_origin = self
                .remote_fresh()
                .and_then(|remote| remote.state.device.as_ref()?.id.clone());
        }
        let Some(device) = state
            .filter(|state| state.is_playing)
            .and_then(|state| state.device.as_ref()?.id.as_deref())
        else {
            return;
        };
        let from = self
            .deferred_takeover
            .take()
            .filter(|(_, pending)| pending == device)
            .map(|(from, _)| from)
            .or_else(|| self.takeover_origin.clone());
        self.takeover_origin = Some(device.to_owned());
        if let Some(from) = from {
            self.follow_takeover(&from, device);
        }
    }

    /// Spotify refuses a switch to a device it lists but cannot reach yet,
    /// an Echo that went quiet, with 404. As for a refused play, its device
    /// list decides: a device still listed is tried again until it wakes,
    /// one gone from the list is reported. Any other error is reported now.
    pub(super) fn switch_refused(&mut self, device_id: String, error: crate::api::ApiError) {
        let now = Instant::now();
        let waking = self
            .waking_device
            .take()
            .filter(|waking| waking.id == device_id);
        let since = waking.as_ref().map_or(now, |waking| waking.since);
        let play = match self.switch_retry {
            Some(play)
                if error.status() == Some(404)
                    && now.duration_since(since) < DEVICE_WAKE_TIMEOUT =>
            {
                play
            }
            _ => {
                self.switch_failed(&error);
                return;
            }
        };
        self.waking_device = Some(WakingDevice {
            id: device_id,
            play,
            since,
            retry_at: Some(now + DEVICE_WAKE_RETRY),
            missing: waking.as_ref().map_or(0, |waking| waking.missing),
            playing_on: match waking {
                Some(waking) => waking.playing_on,
                None => self
                    .remote
                    .as_ref()
                    .and_then(|remote| playing_device(&remote.state))
                    .map(str::to_owned),
            },
            error,
        });
        self.devices_fetched_at = None;
        self.refresh_devices();
    }

    /// Music started on a third device while a chosen one was being woken: the
    /// listener moved on, and another try would pull it back from there.
    pub(super) fn stop_waking_for(&mut self, device: &str) {
        if self
            .waking_device
            .as_ref()
            .is_none_or(|waking| waking.id == device || device.is_empty())
        {
            return;
        }
        self.waking_device = None;
        self.switch_retry = None;
        // The answer to a try still on its way is not news.
        self.transferring_to = None;
        self.deferred_takeover = None;
        self.takeover_origin = Some(device.to_owned());
        self.selected_device = Some(device.to_owned());
        self.queue_recheck_at = Some(Instant::now());
    }

    pub(super) fn switch_failed(&mut self, error: &crate::api::ApiError) {
        self.waking_device = None;
        // The answer to a try still on its way must not start over.
        self.transferring_to = None;
        self.toast_error(
            // Translators: {error} is an error message.
            gettext(self.locale, "Couldn't switch device: {error}")
                .replace("{error}", &error.to_string()),
        );
    }

    /// Two device lists in a row without a device that is being woken mean
    /// it has left. A single one can miss it while it signs back in.
    pub(super) fn check_waking_device_listed(&mut self) {
        let Some(waking) = &mut self.waking_device else {
            return;
        };
        if self
            .devices
            .iter()
            .any(|device| device.id.as_deref() == Some(waking.id.as_str()))
        {
            waking.missing = 0;
            return;
        }
        waking.missing += 1;
        if waking.missing >= 2 {
            let error = waking.error.clone();
            self.switch_failed(&error);
        }
    }

    pub(super) fn retry_waking_device(&mut self, ctx: &egui::Context) {
        let Some(waking) = &mut self.waking_device else {
            return;
        };
        // The answer to a try on its way plans the next one.
        let Some(due) = waking.retry_at else {
            return;
        };
        let now = Instant::now();
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }
        waking.retry_at = None;
        let (id, play) = (waking.id.clone(), waking.play);
        self.transfer_remote(id, play);
    }

    pub(super) fn transfer_remote(&mut self, device_id: String, play: bool) {
        self.note_playback_choice(Some(&device_id));
        self.transfer_started = Some(Instant::now());
        self.drop_held_play();
        self.soloist_handback = false;
        self.selected_device = Some(device_id.clone());
        self.transferring_to = Some(device_id.clone());
        self.switch_retry = Some(play);
        if self
            .waking_device
            .as_ref()
            .is_some_and(|waking| waking.id != device_id)
        {
            self.waking_device = None;
        }
        self.backend.api(ApiRequest::Transfer { device_id, play });
    }
}

#[cfg(test)]
mod tests;
