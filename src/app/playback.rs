//! Transport: what the engine and Connect report, and play, seek, shuffle and repeat.

use super::*;

/// How far into a song Previous restarts it rather than stepping back,
/// matching what librespot does during playback.
pub(super) const RESTART_BEFORE_PREVIOUS: u32 = 3_000;

/// A repeat mode just chosen for another device, shown while polls may still
/// tell of the one before.
pub(super) struct ChosenRepeat {
    pub(super) mode: RepeatMode,
    pub(super) device_id: Option<String>,
    pub(super) at: Instant,
    /// Writes Spotify has not answered. An earlier one that fails must not
    /// undo a later choice.
    pub(super) unanswered: usize,
}

/// Upcoming context order before shuffle was toggled, used to detect lagging responses.
#[derive(Clone, Debug)]
pub(super) struct QueueShufflePending {
    pub(super) current_uri: Option<String>,
    pub(super) context_uris: Vec<String>,
    pub(super) at: Instant,
}

impl App {
    /// Retries the Home shelf when local playback becomes ready after Home.
    pub(super) fn handle_playback(&mut self, status: LocalPlayback) {
        match &status {
            LocalPlayback::Ready { device_id } => {
                self.local_device_id = Some(device_id.clone());
                let became_ready = !self.local_ready;
                self.local_ready = true;
                if became_ready
                    && self.home.requested
                    && (!self.home.made_for_you_personalized
                        || !self.home.made_for_you_session_requested)
                {
                    self.load_made_for_you(false);
                }
                if became_ready {
                    self.reread_playlists_over_session();
                    let artists: Vec<_> = self
                        .artist_pages
                        .iter()
                        .filter(|(_, page)| {
                            page.top_tracks_without_session
                                && matches!(page.top_tracks, Loadable::Failed(_))
                        })
                        .map(|(id, _)| id.clone())
                        .collect();
                    for id in artists {
                        self.request_artist_top_tracks(&id);
                    }
                    self.retry_playlists_over_session();
                    // The session reads Spotify's own feed of new releases,
                    // which the Web API stand-in only approximates.
                    if self.home.requested {
                        self.load_new_releases();
                    }
                    self.load_hidden_songs();
                    if self.settings.soloist_enabled {
                        // Reads made before this separate approval could not
                        // use Spotify's session. Retry visible missing data.
                        if self.show_friends_panel {
                            self.friends_generation += 1;
                            self.friends_in_flight = false;
                            self.refresh_friends();
                        }
                        if matches!(self.lyrics, Loadable::Loaded(None) | Loadable::Failed(_)) {
                            self.lyrics = Loadable::NotLoaded;
                            if self.show_lyrics_panel || self.lyrics_fullscreen.is_some() {
                                self.request_lyrics();
                            }
                        }
                    }
                }
                self.replay_queued_play();
            }
            LocalPlayback::Unavailable => {
                self.local_ready = false;
                self.local_device_id = None;
            }
            LocalPlayback::Failed(message) => {
                self.local_ready = false;
                if self.queued_play.take().is_some() {
                    self.clear_play_pending();
                    self.intent_track = None;
                }
                self.toast_error(
                    // Translators: {error} is an error message from the playback engine.
                    if self.settings.soloist_enabled {
                        gettext(self.locale, "Spotify connection: {error}")
                    } else {
                        gettext(self.locale, "Local playback: {error}")
                    }
                    .replace("{error}", message),
                );
            }
            LocalPlayback::Authorizing => {
                if !matches!(self.local_playback, LocalPlayback::Authorizing) {
                    self.toast(if self.settings.soloist_enabled {
                        gettext(self.locale, "Opening your browser to connect Spotify")
                    } else {
                        gettext(self.locale, "Opening your browser to set up local playback")
                    });
                }
            }
            LocalPlayback::Connecting | LocalPlayback::WaitingForNetwork => {}
        }
        self.local_playback = status;
    }

    pub(super) fn handle_local(&mut self, state: LocalState) {
        if self
            .local_transfer_sequence
            .is_some_and(|sequence| sequence != state.track_sequence)
        {
            self.local_transfer_sequence = None;
        }
        if state.track_sequence != self.local.track_sequence
            && matches!(self.target(), Target::Local)
        {
            self.finish_listening();
            self.listening = None;
        }
        let track_changed =
            state.track != self.local.track || state.track_sequence != self.local.track_sequence;
        let reconnected = state.connected && !self.local.connected;
        if state.shuffle != self.local.shuffle
            && self
                .shuffle_set_at
                .is_none_or(|at| at.elapsed() > Duration::from_secs(5))
        {
            // Accept shuffle changes made by another client.
            self.shuffle_wanted = state.shuffle;
        }
        if state.playback != self.local.playback {
            self.optimistic_playing = None;
            if matches!(state.playback, Playback::Playing | Playback::Loading) {
                self.clear_play_pending();
            }
        }
        if state.track != self.local.track {
            self.clear_play_pending();
        }
        self.reconcile_local_track_intent(
            track_changed,
            state.track.as_ref().map(|track| track.uri.as_str()),
        );
        let held_volume = self.held_local_volume(state.volume);
        if held_volume.is_none() && state.volume != self.settings.volume {
            self.settings.volume = state.volume;
            self.settings_dirty = true;
        }
        if state.seek_sequence != self.local.seek_sequence || track_changed {
            self.pending_local_position = None;
        }
        if state.seek_sequence != self.local.seek_sequence
            && let Some(controls) = &self.media_controls
        {
            controls.seeked(Duration::from_millis(u64::from(state.position_ms)));
        }
        if let Some(error) = &state.error
            && self.local.error.as_deref() != Some(error.as_str())
        {
            if error == crate::player::AUDIO_KEY_REFUSED && !self.audio_key_banner_closed {
                // The banner explains it and says what still works.
                self.audio_key_banner = true;
            } else {
                self.toast_error(engine_error_text(self.locale, error));
            }
            // One unavailable track is Spotify's catalogue; several in a
            // row is the session's audio-key service gone bad, which
            // leaves librespot feeding the decoder encrypted bytes and
            // skipping through the whole album. A fresh session cures it.
            if error.starts_with("This item isn't available") {
                let now = Instant::now();
                self.unavailable_at
                    .retain(|at| now.duration_since(*at) < Duration::from_secs(20));
                self.unavailable_at.push(now);
                if self.unavailable_at.len() >= 3
                    && self
                        .last_unavailable_reconnect
                        .is_none_or(|at| at.elapsed() > Duration::from_secs(60))
                {
                    self.unavailable_at.clear();
                    self.last_unavailable_reconnect = Some(now);
                    self.backend.send(Command::Reconnect);
                    self.toast(gettext(
                        self.locale,
                        "Spotify audio disconnected. Reconnecting local playback",
                    ));
                }
            }
        }
        if let Some(seed) = autoplay_seed(
            self.local_list.as_deref(),
            self.settings.autoplay,
            &self.local,
            &state,
        ) {
            log::info!("the list ended; playing what Spotify follows {seed} with");
            self.local_list = None;
            self.backend.player(PlayerCommand::Load(LoadSpec {
                context_uri: Some(seed),
                play: true,
                autoplay: true,
                ..LoadSpec::default()
            }));
        }
        // Another device may have taken over while the last poll still
        // names this one.
        if self.local.is_active() && !state.is_active() {
            self.poll_remote_soon();
        }
        self.local = state;
        if self.local.playback == Playback::Playing
            && !self.local.loading
            && self.local.error.is_none()
        {
            // A song plays here again: the next refusal is news.
            self.audio_key_banner = false;
            self.audio_key_banner_closed = false;
        }
        if let Some(volume) = held_volume {
            self.local.volume = volume;
        }
        if track_changed {
            self.on_now_playing_changed();
        }
        if reconnected {
            self.replay_queued_play();
            // Retry names requested before the session connected.
            let unresolved: Vec<String> = self
                .user_names
                .iter()
                .filter(|(_, name)| name.is_none())
                .map(|(id, _)| id.clone())
                .collect();
            for id in &unresolved {
                self.user_names.remove(id);
            }
            // A new session starts the tries afresh.
            self.user_name_failures.clear();
            self.request_user_names(unresolved);
        }
    }

    pub(super) fn toggle_play(&mut self) {
        // A press now replaces a play waiting for the device list.
        self.drop_held_requests();
        self.soloist_handback = false;
        let playing = self.now_playing().map(|now| now.playing);
        match self.target() {
            Target::Local => {
                if self.local.is_active() {
                    if playing == Some(true) {
                        // A pause cancels a play still waiting for the engine.
                        self.cancel_queued_play();
                        // A retained paused song must stay paused; toggling it
                        // would start it when the engine reconnects. A recent
                        // local Play, though, is still pending and must be
                        // reversed before the engine reports it started.
                        let pending_local_play = self
                            .optimistic_playing
                            .is_some_and(|(playing, at)| playing && at.elapsed() < PLAYBACK_HOLD);
                        if self.local.playback == Playback::Playing || pending_local_play {
                            self.backend.player(PlayerCommand::Toggle);
                        }
                    } else {
                        self.backend.player(PlayerCommand::Toggle);
                    }
                } else if playing == Some(true) && self.queued_play.is_some() {
                    // A queued cold-start request shows as playing, but this
                    // engine is not active yet: Pause cancels it instead of
                    // resuming it again.
                    self.cancel_queued_play();
                    return;
                } else {
                    // Nothing is playing locally: resume on this computer.
                    if !self.resume_snapshot() && !self.resume_last() {
                        self.toast(gettext(self.locale, "Pick something to play"));
                    }
                    return;
                }
            }
            Target::Remote(device_id) => {
                let nothing_loaded = match device_id {
                    None => self.remote_fresh().is_none(),
                    Some(_) => {
                        self.selected_device.is_none()
                            && self.remote_elsewhere().is_none()
                            && playing != Some(true)
                    }
                };
                if nothing_loaded {
                    // Nothing is known to be playing anywhere, which is how
                    // a fresh start looks before the local engine is ready,
                    // or Soloist as the fallback, which holds no song yet:
                    // pick up where the last run left off, the way the
                    // local branch does. The engine plays it once it is up.
                    if playing == Some(true) && self.queued_play.is_some() {
                        // The cached restored track made the transport offer
                        // Pause. Cancel that wait instead of resuming it again.
                        self.cancel_queued_play();
                        return;
                    }
                    self.resume_on_soloist = self.targets_own_soloist();
                    if !self.resume_snapshot() && !self.resume_last() {
                        self.toast(gettext(self.locale, "Pick a song, album, or playlist"));
                    }
                    return;
                }
                if playing == Some(true) {
                    // A pause cancels a play still waiting for the engine,
                    // so the engine connecting afterwards must not start it.
                    self.cancel_queued_play();
                    self.set_play_pending(vec!["::toggle".into()]);
                    self.remote(RemoteAction::Pause, device_id);
                } else {
                    self.set_play_pending(vec!["::toggle".into()]);
                    if device_id.is_some() || self.remote_fresh().is_some() {
                        self.remember_remote_play(device_id.as_deref(), None);
                    }
                    self.remote(RemoteAction::Play, device_id);
                }
            }
        }
        if let Some(playing) = playing {
            self.optimistic_playing = Some((!playing, Instant::now()));
        }
    }

    pub(super) fn seek(&mut self, position_ms: u32) {
        // Dragging the bar under the remembered song moves the point a press
        // of play will resume from; there is no stream to seek yet.
        if self.now_playing_live().is_none() && self.resume_track.is_some() {
            self.resume_position_ms = position_ms;
            self.session_dirty = true;
            return;
        }
        match self.target() {
            Target::Local => {
                self.pending_local_position = Some((position_ms, Instant::now()));
                self.backend.player(PlayerCommand::Seek(position_ms));
            }
            Target::Remote(device_id) => {
                self.pending_remote_position = Some((position_ms, Instant::now()));
                self.backend.api(ApiRequest::Remote {
                    action: RemoteAction::Seek,
                    device_id,
                    play: None,
                    position_ms,
                    percent: 0,
                    flag: false,
                    repeat: String::new(),
                });
            }
        }
    }

    pub(super) fn note_shuffle_pending(&mut self) {
        if let Loadable::Loaded(queue) = &self.queue {
            let at = Self::end_of_queued_rows(&queue.queue, &self.manual_queue);
            let context_uris: Vec<String> = queue.queue[at..]
                .iter()
                .map(|item| item.uri().to_string())
                .collect();
            if context_uris.len() > 1 && context_uris.iter().any(|uri| uri != &context_uris[0]) {
                self.queue_shuffle_pending = Some(QueueShufflePending {
                    current_uri: self.current_track_uri(),
                    context_uris,
                    at: Instant::now(),
                });
            } else {
                self.queue_shuffle_pending = None;
            }
        }
    }

    pub(super) fn set_shuffle(&mut self, shuffle: bool) {
        // A Shuffle Play still waiting for Liked Songs follows this newer
        // choice, which `shuffle_wanted` now holds, rather than turning
        // shuffle back on when it starts.
        if let Some((_, shuffle_first)) = &mut self.liked_play_wait {
            *shuffle_first = false;
        }
        self.shuffle_wanted = shuffle;
        self.shuffle_set_at = Some(Instant::now());
        self.session_dirty = true;
        if let Some(assumed) = &mut self.assumed_context {
            assumed.shuffle = Some(shuffle);
        }
        self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
        self.note_shuffle_pending();
        match self.target() {
            Target::Local => {
                self.local.shuffle = shuffle;
                self.backend.player(PlayerCommand::Shuffle(shuffle));
            }
            Target::Remote(None) if self.remote_fresh().is_none() => {
                // Keep the mode for Play without requesting an absent device.
            }
            Target::Remote(device_id) => {
                if let Some(remote) = self.remote.as_mut() {
                    remote.state.shuffle_state = shuffle;
                }
                self.backend.api(ApiRequest::Remote {
                    action: RemoteAction::Shuffle,
                    device_id,
                    play: None,
                    position_ms: 0,
                    percent: 0,
                    flag: shuffle,
                    repeat: String::new(),
                });
            }
        }
    }

    /// The repeat mode local playback follows: the engine's once it has a
    /// song, until then the one the last run saved.
    pub(super) fn local_repeat(&self) -> RepeatMode {
        if self.local.track.is_some() {
            self.local.repeat
        } else {
            self.repeat_wanted
        }
    }

    /// Whether `action` is the listener choosing another song: Next, a
    /// Previous that steps back rather than restarting, or starting
    /// something to play. A play-search only counts once its match plays.
    pub(super) fn changes_song_by_hand(&self, action: &Action) -> bool {
        match action {
            Action::Next
            | Action::PlayContext { .. }
            | Action::PlayUris { .. }
            | Action::PlayEpisode { .. }
            | Action::PlayFromRow { .. }
            | Action::ShufflePlay(_) => true,
            Action::PlaySearchMatch { serial, .. } => *serial == self.play_search_serial,
            Action::Previous => {
                let position = if self.resume_only() {
                    self.resume_position_ms
                } else {
                    self.now_playing().map_or(0, |now| now.position_ms)
                };
                position <= RESTART_BEFORE_PREVIOUS
            }
            _ => false,
        }
    }

    /// Choosing another song ends Repeat One and keeps repeating the rest,
    /// as Spotify's own clients do (#1022). Repeat All and Off stay as they
    /// are.
    pub(super) fn leave_repeat_one(&mut self) {
        let mode = match self.now_playing() {
            Some(now) => now.repeat,
            None if self.target() == Target::Local => self.local_repeat(),
            None => return,
        };
        if mode == RepeatMode::Track {
            self.set_repeat(RepeatMode::Context);
        }
    }

    pub(super) fn set_repeat(&mut self, mode: RepeatMode) {
        // Next up leaves Spotify's padding out only with Repeat off.
        self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
        match self.target() {
            Target::Local => {
                self.local.repeat = mode;
                self.repeat_wanted = mode;
                self.session_dirty = true;
                self.backend.player(PlayerCommand::Repeat(mode));
            }
            Target::Remote(device_id) => {
                let unanswered = self
                    .chosen_repeat
                    .take()
                    .map_or(0, |chosen| chosen.unanswered);
                self.chosen_repeat = Some(ChosenRepeat {
                    mode,
                    device_id: device_id.clone(),
                    at: Instant::now(),
                    unanswered: unanswered + 1,
                });
                self.backend.api(ApiRequest::Remote {
                    action: RemoteAction::Repeat,
                    device_id,
                    play: None,
                    position_ms: 0,
                    percent: 0,
                    flag: false,
                    repeat: mode.api_name().to_string(),
                });
            }
        }
    }

    /// The repeat mode to show for another device that reports `reported`:
    /// the one just chosen, until reports have had time to catch up or
    /// commands go to a different device.
    pub(super) fn remote_repeat(&self, reported: &str) -> RepeatMode {
        self.chosen_repeat
            .as_ref()
            .filter(|chosen| {
                chosen.at.elapsed() < PLAYBACK_HOLD
                    && match (self.target(), &chosen.device_id) {
                        (Target::Remote(Some(target)), Some(chosen)) => target == *chosen,
                        // Spotify reports a Sonos without its id.
                        (Target::Remote(_), _) => true,
                        (Target::Local, _) => false,
                    }
            })
            .map_or_else(|| RepeatMode::from_api(reported), |chosen| chosen.mode)
    }
}

#[cfg(test)]
mod tests;
