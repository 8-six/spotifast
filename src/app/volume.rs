//! The volume, here and on another device.

use super::*;

/// Keep the chosen volume until a poll sent after its write completes can
/// replace it. A cached snapshot or an in-flight poll cannot confirm a write.
pub(super) struct PendingRemoteVolume {
    pub(super) percent: u8,
    pub(super) device_id: Option<String>,
    pub(super) request: u64,
    /// Whether this is the level the listener let go at, not one a drag
    /// passed on its way.
    pub(super) settle: bool,
    /// Polls already sent when the write completed still describe the past.
    /// None while the write is waiting for Spotify.
    pub(super) after_poll: Option<u64>,
    /// When Spotify accepted the write.
    pub(super) written_at: Option<Instant>,
    pub(super) mismatches: u8,
}

impl PendingRemoteVolume {
    /// Whether `device`, the one the Web API reports playing, may be the one
    /// this volume was set on. It reports a Sonos without an id.
    pub(super) fn may_be_on(&self, device: Option<&Device>) -> bool {
        device.is_some_and(|device| device.id.is_none() || device.id == self.device_id)
    }
}

/// A volume set here that the device then reported. A speaker may report
/// its level one step from what was set: a Sonos turned to 1% reports 0%
/// a moment later while it still plays. A report that close keeps the
/// chosen volume on screen, so the slider does not slip and the icon does
/// not read muted.
pub(super) struct SettledRemoteVolume {
    pub(super) percent: u8,
    pub(super) device_id: Option<String>,
}

impl SettledRemoteVolume {
    /// Whether `device` may be the one the volume was set on, as
    /// `PendingRemoteVolume::may_be_on` decides.
    pub(super) fn may_be_on(&self, device: &Device) -> bool {
        device.id.is_none() || device.id == self.device_id
    }

    /// The chosen volume, while `device` reports one this close to it.
    pub(super) fn shown_for(&self, device: Option<&Device>) -> Option<u8> {
        let device = device.filter(|device| self.may_be_on(device))?;
        let reported = device.volume_percent?;
        (reported.abs_diff(self.percent) <= 1).then_some(self.percent)
    }

    /// Whether `device` reports another device or a volume set elsewhere.
    pub(super) fn contradicted_by(&self, device: Option<&Device>) -> bool {
        device.is_some_and(|device| {
            !self.may_be_on(device)
                || device
                    .volume_percent
                    .is_some_and(|reported| reported.abs_diff(self.percent) > 1)
        })
    }
}

/// A volume Spotify pushed for the remote device.
pub(super) struct PushedVolume {
    pub(super) percent: u8,
    pub(super) device_id: String,
    /// The last poll sent before the push. Its response, or an older one,
    /// may still carry the volume from before.
    pub(super) poll_seq: u64,
}

/// How long a volume write to another device may go unanswered before the
/// next one stops waiting behind it.
pub(super) const REMOTE_VOLUME_WAIT: Duration = Duration::from_secs(2);

/// Spotify limits volume writes over the Connect link, so a drag on a
/// device driven that way (a Sonos, say) writes at most this often...
pub(super) const REMOTE_VOLUME_PACE: Duration = Duration::from_millis(250);

/// ...and at most this many times in `REMOTE_VOLUME_WINDOW`, about five
/// seconds of steady dragging. Past that the slider still moves and the
/// release still sends the level it ends on.
pub(super) const REMOTE_VOLUME_BUDGET: usize = 20;

pub(super) const REMOTE_VOLUME_WINDOW: Duration = Duration::from_secs(30);

/// How long a drag writes nothing after Spotify refused a volume write.
pub(super) const REMOTE_VOLUME_REFUSED_PAUSE: Duration = Duration::from_secs(30);

pub fn volume_to_percent(volume: u16) -> u8 {
    ((u32::from(volume) * 100 + u32::from(u16::MAX) / 2) / u32::from(u16::MAX)) as u8
}

pub fn percent_to_volume(percent: u8) -> u16 {
    ((u32::from(percent.min(100)) * u32::from(u16::MAX)) / 100) as u16
}

impl App {
    /// Shows a volume Spotify pushed for the device playing elsewhere, such
    /// as one turned on the speaker itself, without asking the Web API. A
    /// volume set here and not yet confirmed still wins. A Web API device
    /// without an id (a restricted one, such as Sonos) is taken to be the
    /// pushed one, since the push names the device that plays.
    pub(super) fn handle_remote_volume(&mut self, device_id: &str, volume: u16) {
        let Some(device) = self
            .remote
            .as_mut()
            .and_then(|remote| remote.state.device.as_mut())
        else {
            return;
        };
        if device.id.as_deref().is_some_and(|id| id != device_id) {
            return;
        }
        let percent = volume_to_percent(volume);
        device.volume_percent = Some(percent);
        // Whether the push may come from the device a volume was set on.
        let pushed_by = |id: Option<&str>| id.is_none_or(|id| id == device_id);
        // A push from another device, or of a level further off, ends a
        // settled volume, as a poll's does.
        if self.settled_remote_volume.as_ref().is_some_and(|settled| {
            !pushed_by(settled.device_id.as_deref()) || settled.percent.abs_diff(percent) > 1
        }) {
            self.settled_remote_volume = None;
        }
        self.pushed_remote_volume = Some(PushedVolume {
            percent,
            device_id: device_id.to_owned(),
            poll_seq: self.remote_poll_seq,
        });
        // Once the hold has run out, a pushed volume is as current as a
        // fresh poll's, and ends it without waiting for one. One a step or
        // less from the volume set here confirms it, as a poll's does.
        let Some(pending) = &self.pending_remote_volume else {
            return;
        };
        let held = pending
            .written_at
            .is_none_or(|at| at.elapsed() < PLAYBACK_HOLD);
        if held {
            return;
        }
        if pushed_by(pending.device_id.as_deref()) && pending.percent.abs_diff(percent) <= 1 {
            self.settled_remote_volume = Some(SettledRemoteVolume {
                percent: pending.percent,
                device_id: pending.device_id.clone(),
            });
        }
        self.pending_remote_volume = None;
    }

    /// The volume this side set that the engine has yet to confirm, if the
    /// hold is still good. Clears itself once the engine agrees or it expires.
    pub(super) fn held_local_volume(&mut self, reported: u16) -> Option<u16> {
        match self.pending_local_volume {
            Some((volume, at)) if volume != reported && at.elapsed() < OPTIMISTIC_HOLD => {
                Some(volume)
            }
            _ => {
                self.pending_local_volume = None;
                None
            }
        }
    }

    /// `settle` is false while the slider is still moving: the level is heard
    /// at once, and Spotify is told where it ended up on release.
    /// Whether the playing device takes volume changes from Spotifast.
    /// Spotify refuses them for some remote devices, so the controls are
    /// disabled for those rather than failing when used.
    pub fn can_set_volume(&self) -> bool {
        self.now_playing().is_none_or(|now| now.can_set_volume)
    }

    pub(super) fn set_volume(&mut self, percent: u8, settle: bool) {
        let percent = percent.min(100);
        // On a Mac, Soloist's player is the audible level until capture takes
        // over and the fader after it. Both keep the level chosen last, so the
        // handover in either direction plays what the slider shows.
        let mac_fader = cfg!(all(target_os = "macos", feature = "soloist-native-audio"))
            && self.settings.soloist_enabled
            && self.targets_own_soloist();
        if self.has_soloist_output_volume() && self.targets_own_soloist() {
            self.backend.soloist_output_volume.set(percent);
            self.backend.soloist_output_volume.remember(percent);
            self.pending_remote_volume = None;
            self.session_dirty = true;
            return;
        }
        if mac_fader {
            self.backend.soloist_output_volume.set(percent);
            self.session_dirty = true;
        }
        if self.soloist_route_volume().is_some()
            && self.targets_own_soloist()
            && self.can_set_volume()
        {
            self.backend.soloist_output_volume.lead(percent);
        }
        if self.targets_own_soloist()
            && self.can_set_volume()
            && self.backend.soloist_output_volume.remember(percent)
        {
            self.session_dirty = true;
        }
        match self.target() {
            Target::Local => {
                let volume = percent_to_volume(percent);
                self.local.volume = volume;
                self.pending_local_volume = Some((volume, Instant::now()));
                // The engine echoes `VolumeChanged` only while this device
                // holds the Connect session, so the snapshot that would
                // otherwise persist this may never arrive.
                if self.settings.volume != volume {
                    self.settings.volume = volume;
                    self.settings_dirty = true;
                }
                self.backend.player(if settle {
                    PlayerCommand::Volume(volume)
                } else {
                    PlayerCommand::VolumePreview(volume)
                });
            }
            Target::Remote(_) if !self.can_set_volume() => {}
            Target::Remote(device_id)
                if self.remote_volume_over_connect() && self.remote_volume_in_flight() =>
            {
                // The level shows and holds at once, and goes out when
                // Spotify answers the write before it, unless that write
                // already carries it. A drag past its writes waits for the
                // release. The release waits even at the level on its way,
                // so it still goes out if Spotify refuses that write.
                if (settle || self.connect_volume_drag_writes())
                    && let Some(pending) = &mut self.pending_remote_volume
                    && (settle || self.queued_remote_volume.is_some() || pending.percent != percent)
                {
                    pending.percent = percent;
                    self.queued_remote_volume = Some((percent, device_id, settle));
                }
            }
            Target::Remote(_) if !settle && !self.previews_remote_volume(percent) => {}
            Target::Remote(device_id) => self.send_remote_volume(percent, device_id, settle),
        }
    }

    pub(super) fn send_remote_volume(
        &mut self,
        percent: u8,
        device_id: Option<String>,
        settle: bool,
    ) {
        let now = Instant::now();
        self.queued_remote_volume = None;
        self.remote_volume_sent_at = Some(now);
        if self.remote_volume_over_connect() {
            while self
                .remote_volume_writes
                .front()
                .is_some_and(|sent| now.duration_since(*sent) >= REMOTE_VOLUME_WINDOW)
            {
                self.remote_volume_writes.pop_front();
            }
            self.remote_volume_writes.push_back(now);
        }
        self.settled_remote_volume = None;
        self.remote_volume_request += 1;
        self.pending_remote_volume = Some(PendingRemoteVolume {
            percent,
            device_id: device_id.clone(),
            request: self.remote_volume_request,
            settle,
            after_poll: None,
            written_at: None,
            mismatches: 0,
        });
        self.backend.api(ApiRequest::Remote {
            action: RemoteAction::Volume {
                request: self.remote_volume_request,
            },
            device_id,
            play: None,
            position_ms: 0,
            percent,
            flag: false,
            repeat: String::new(),
        });
    }

    /// Sends the level a drag left waiting, if it is still for the device
    /// playing now.
    pub(super) fn send_queued_remote_volume(&mut self) {
        let Some((percent, device_id, settle)) = self.queued_remote_volume.take() else {
            return;
        };
        if self.target() == Target::Remote(device_id.clone()) && self.can_set_volume() {
            self.send_remote_volume(percent, device_id, settle);
        }
    }

    /// When a waiting level goes out even though the write before it has
    /// not been answered.
    pub(super) fn queued_remote_volume_due(&self) -> Option<Instant> {
        self.queued_remote_volume.as_ref()?;
        Some(
            self.remote_volume_sent_at
                .map_or_else(Instant::now, |sent| sent + REMOTE_VOLUME_WAIT),
        )
    }

    /// Whether a volume drag may reach the device before the release. Our own
    /// Soloist takes it over its local socket, so unlike a Web API write it
    /// spends no request budget; the pace only keeps the commands in order.
    /// A device the Connect link drives (a Sonos, say) spends none either,
    /// and its writes go one at a time, so each new level goes out as soon
    /// as Spotify has answered the one before, within the link's limits.
    pub(super) fn previews_remote_volume(&self, percent: u8) -> bool {
        if self.targets_own_soloist() {
            return self
                .remote_volume_sent_at
                .is_none_or(|sent| sent.elapsed() >= SOLOIST_VOLUME_PACE);
        }
        self.remote_volume_over_connect()
            && self
                .pending_remote_volume
                .as_ref()
                .is_none_or(|pending| pending.percent != percent)
            && self.connect_volume_drag_writes()
    }

    /// Whether a drag may write to a device the Connect link drives now.
    /// Spotify limits that link, and a drag held for seconds would run into
    /// it, so a drag writes at most every `REMOTE_VOLUME_PACE`, at most
    /// `REMOTE_VOLUME_BUDGET` times in `REMOTE_VOLUME_WINDOW`, and not at
    /// all for a while after a refusal. The slider keeps moving, and the
    /// release always sends the level it ends on.
    pub(super) fn connect_volume_drag_writes(&self) -> bool {
        let now = Instant::now();
        let since = |at: Instant| now.saturating_duration_since(at);
        self.remote_volume_refused_at
            .is_none_or(|at| since(at) >= REMOTE_VOLUME_REFUSED_PAUSE)
            && self
                .remote_volume_sent_at
                .is_none_or(|sent| since(sent) >= REMOTE_VOLUME_PACE)
            && self
                .remote_volume_writes
                .iter()
                .filter(|sent| since(**sent) < REMOTE_VOLUME_WINDOW)
                .count()
                < REMOTE_VOLUME_BUDGET
    }

    /// Whether the playing device takes volume over the playback session's
    /// Connect link, as a restricted one does, rather than the Web API.
    /// Spotify reports such a device as restricted, or without an id.
    /// Right after a switch, the last report is still about the device
    /// playback left, which says nothing about the one volume goes to.
    pub(super) fn remote_volume_over_connect(&self) -> bool {
        let Target::Remote(target) = self.target() else {
            return false;
        };
        self.local_ready
            && !self.targets_own_soloist()
            && self
                .remote
                .as_ref()
                .and_then(|remote| remote.state.device.as_ref())
                .is_some_and(|device| {
                    device.id.is_none() || (device.is_restricted && device.id == target)
                })
    }

    /// Whether a volume write to another device still waits for Spotify.
    pub(super) fn remote_volume_in_flight(&self) -> bool {
        self.pending_remote_volume
            .as_ref()
            .is_some_and(|pending| pending.written_at.is_none())
            && self
                .remote_volume_sent_at
                .is_some_and(|sent| sent.elapsed() < REMOTE_VOLUME_WAIT)
    }

    pub(super) fn reconcile_remote_volume(&mut self, seq: u64, state: Option<&PlaybackState>) {
        if self.settled_remote_volume.as_ref().is_some_and(|settled| {
            settled.contradicted_by(state.and_then(|state| state.device.as_ref()))
        }) {
            self.settled_remote_volume = None;
        }
        let Some(pending) = &mut self.pending_remote_volume else {
            return;
        };
        if pending
            .after_poll
            .is_none_or(|after_poll| seq <= after_poll)
        {
            return;
        }
        let device = state.and_then(|state| state.device.as_ref());
        // A device change ends this intent.
        if !pending.may_be_on(device) {
            self.pending_remote_volume = None;
            return;
        }
        // Polls after a successful write can lag, a Sonos's by seconds.
        // Check once more, and hold the chosen volume as long as play and
        // pause are held, before accepting a volume set elsewhere.
        let held = pending
            .written_at
            .is_some_and(|at| at.elapsed() < PLAYBACK_HOLD);
        // Missing volume on the same device confirms neither the write nor
        // a change made elsewhere, so the hold only runs out.
        let Some(reported) = device.and_then(|device| device.volume_percent) else {
            if !held {
                self.pending_remote_volume = None;
            }
            return;
        };
        if reported.abs_diff(pending.percent) <= 1 {
            // Confirmed, give or take the device's own rounding.
            self.settled_remote_volume = Some(SettledRemoteVolume {
                percent: pending.percent,
                device_id: pending.device_id.clone(),
            });
            self.pending_remote_volume = None;
        } else if pending.mismatches > 0 && !held {
            self.pending_remote_volume = None;
        } else {
            if pending.mismatches == 0 {
                self.remote_recheck_at = Some(Instant::now() + REMOTE_RECHECK);
            }
            pending.mismatches = pending.mismatches.saturating_add(1);
            pending.after_poll = Some(seq);
        }
    }
}

#[cfg(test)]
mod tests;
