//! Starting playback of a song or a context.

use super::*;

/// The playback engine reports in English from its own thread. The
/// messages the interface recognises are shown in the user's language.
pub(super) fn engine_error_text(locale: Locale, error: &str) -> String {
    if error == crate::player::AUDIO_KEY_REFUSED {
        return gettext(
            locale,
            "Spotify won't let this computer play this song right now.",
        )
        .into_owned();
    }
    if error == crate::sink::NO_DEVICE {
        return gettext(
            locale,
            "No audio output device was found. Connect or enable one, then press play again.",
        )
        .into_owned();
    }
    error.to_owned()
}

/// Whether a play asks for Liked Songs as a context.
pub(super) fn plays_liked_songs(request: &PlayRequest) -> bool {
    request
        .context_uri
        .as_deref()
        .is_some_and(|context| context.ends_with(":collection"))
}

/// A Liked Songs play rewritten as a list of every loaded Liked Songs track
/// for Soloist, which cannot load the `spotify:user:<id>:collection` context
/// (Spotify answers its lookup with 404). Unlike the capped plain lists,
/// this has no 500-song cap; Soloist's caller waits until every page has
/// loaded first. Its offset names the chosen song: without it, a shuffled
/// play would start on a random one. With no song chosen, or one that
/// cannot be found, it names none. `loaded` holds the loaded rows, the
/// first at Spotify position `base_offset`. Any other play is returned
/// unchanged.
pub(super) fn liked_songs_as_list(
    request: PlayRequest,
    loaded: &[&str],
    base_offset: u32,
) -> PlayRequest {
    if !plays_liked_songs(&request) {
        return request;
    }
    let is_track = |uri: &str| uri.starts_with("spotify:track:");
    let tracks: Vec<String> = loaded
        .iter()
        .filter(|uri| is_track(uri))
        .map(|uri| (*uri).to_owned())
        .collect();
    // The chosen song, if any. Positions count every loaded row; find that
    // row's song.
    let start = match (&request.offset_uri, request.offset_position) {
        (Some(uri), _) => tracks.iter().position(|track| track == uri),
        (None, Some(position)) => position
            .checked_sub(base_offset)
            .and_then(|index| loaded.get(index as usize))
            .and_then(|row| tracks.iter().position(|track| track == row)),
        (None, None) => None,
    };
    if start.is_none()
        && let Some(uri) = request.offset_uri.clone().filter(|uri| is_track(uri))
    {
        // The chosen song is not among the loaded rows: play it alone
        // rather than not at all.
        return PlayRequest {
            context_uri: None,
            uris: vec![uri],
            offset_uri: None,
            offset_position: None,
            position_ms: request.position_ms,
        };
    }
    if tracks.is_empty() {
        // Nothing loaded to play: the request goes as it came.
        return request;
    }
    let uris = tracks;
    PlayRequest {
        context_uri: None,
        // With no song chosen, none is named, so that Spotify picks the
        // start as it does for the context: at random when shuffle is on.
        offset_uri: start.and_then(|index| uris.get(index).cloned()),
        uris,
        offset_position: None,
        position_ms: request.position_ms,
    }
}

/// What the engine is told to play. A single song goes as a context of
/// its own rather than a list of one: Spotify resolves a track's URI as a
/// context, and a context with a URI is what librespot's autoplay carries
/// on from when it ends, the way one song from a search does in Spotify.
pub(super) fn local_load(request: &PlayRequest, shuffle: bool) -> LoadSpec {
    let single_song = request.context_uri.is_none()
        && request.uris.len() == 1
        && request.uris[0].contains(":track:");
    if single_song {
        return LoadSpec {
            context_uri: Some(request.uris[0].clone()),
            position_ms: request.position_ms,
            play: true,
            ..LoadSpec::default()
        };
    }
    // A plain track list must not load shuffled when a row was chosen:
    // librespot shuffles the list first and then cannot find the chosen
    // row in it, falls back to nowhere, and replays what was on. The list
    // loads straight and shuffle is switched on right after the load,
    // which also matches Spotify: the chosen song plays, the rest shuffle.
    let chosen = request.offset_uri.is_some() || request.offset_position.is_some();
    let list = request.context_uri.is_none();
    LoadSpec {
        context_uri: request.context_uri.clone(),
        uris: request.uris.clone(),
        offset_uri: request.offset_uri.clone(),
        offset_index: request.offset_position,
        position_ms: request.position_ms,
        play: true,
        shuffle: (shuffle && !(list && chosen)).then_some(true),
        repeat: None,
        autoplay: false,
    }
}

/// What autoplay follows if a load ends with nothing after it. librespot
/// cannot continue a plain list, which has no context URI. A song on its
/// own is a context, and librespot asks Spotify what follows it as it
/// starts; but it asks once, and when that request fails (#1393: Spotify
/// answered 502 Bad Gateway every time) the song ends in silence. Its end
/// asks again, as a list's end does.
pub(super) fn autoplay_list(load: &LoadSpec) -> Option<Vec<String>> {
    match &load.context_uri {
        None => Some(load.uris.clone()),
        Some(uri) if uri.starts_with("spotify:track:") => Some(vec![uri.clone()]),
        Some(_) => None,
    }
}

/// Returns the final track as the autoplay seed when a plain list, or a
/// song on its own, ends.
pub(super) fn autoplay_seed(
    list: Option<&[String]>,
    autoplay: bool,
    before: &LocalState,
    after: &LocalState,
) -> Option<String> {
    if !autoplay
        || !after.connected
        || after.playback != Playback::Stopped
        || before.playback != Playback::Playing
    {
        return None;
    }
    let track = before.track.as_ref()?;
    if list?.last() != Some(&track.uri) || track.duration_ms == 0 {
        return None;
    }
    let near_end = before.position_now() + 3_000 >= track.duration_ms;
    near_end.then(|| track.uri.clone())
}

/// The most songs a capped plain track list hands the player. Liked Songs
/// sent to Soloist is not capped (`liked_songs_as_list`).
pub(super) const MAX_PLAYED_URIS: usize = 500;

/// Caps large track lists at 500 items starting from the selected row.
pub(super) fn cap_uris(uris: &[String], index: u32) -> (Vec<String>, u32) {
    if uris.len() <= MAX_PLAYED_URIS {
        return (uris.to_vec(), index);
    }
    let start = (index as usize).min(uris.len().saturating_sub(1));
    let end = (start + MAX_PLAYED_URIS).min(uris.len());
    (uris[start..end].to_vec(), 0)
}

/// Caps large track lists at 500 items that include the selected row,
/// moving the window back near the end so it stays full.
pub(super) fn cap_uris_around(uris: &[String], index: u32) -> (Vec<String>, u32) {
    let start = (index as usize).min(uris.len().saturating_sub(MAX_PLAYED_URIS));
    let end = (start + MAX_PLAYED_URIS).min(uris.len());
    (uris[start..end].to_vec(), index - start as u32)
}

impl App {
    /// Loaded track URIs for a context, in display order.
    pub(super) fn context_track_uris(&self, context_uri: &str) -> Option<Vec<String>> {
        let uris: Vec<String> = if let Some(id) = context_uri.strip_prefix("spotify:playlist:") {
            self.playlist_pages
                .get(id)?
                .items
                .items
                .iter()
                .filter_map(|item| item.playable())
                .map(|item| item.uri().to_string())
                .collect()
        } else if let Some(id) = context_uri.strip_prefix("spotify:album:") {
            self.album_pages
                .get(id)?
                .tracks
                .items
                .iter()
                .filter(|track| !track.uri.is_empty())
                .map(|track| track.uri.clone())
                .collect()
        } else if context_uri.ends_with(":collection") {
            self.library
                .liked
                .items
                .iter()
                .map(|item| item.track.uri.clone())
                .collect()
        } else {
            return None;
        };
        (!uris.is_empty()).then_some(uris)
    }

    pub(super) fn random_track_in(&self, context_uri: &str) -> Option<String> {
        let uris = self.context_track_uris(context_uri)?;
        Some(uris[rand::random_range(0..uris.len())].clone())
    }

    /// The full length of a context whose open page holds only some rows.
    pub(super) fn partly_loaded_len(&self, context_uri: &str) -> Option<u32> {
        fn missing<T>(list: &PagedList<T>) -> Option<u32> {
            list.total
                .filter(|total| *total as usize > list.items.len())
        }
        if let Some(id) = context_uri.strip_prefix("spotify:playlist:") {
            missing(&self.playlist_pages.get(id)?.items)
        } else if let Some(id) = context_uri.strip_prefix("spotify:album:") {
            missing(&self.album_pages.get(id)?.tracks)
        } else if context_uri.ends_with(":collection") {
            missing(&self.library.liked)
        } else {
            None
        }
    }

    /// Last known context length from the library.
    /// Used to choose a random shuffle offset before rows are loaded.
    pub(super) fn context_len(&self, context_uri: &str) -> Option<u32> {
        if context_uri.ends_with(":collection") {
            return self.library.liked.total;
        }
        match util::uri_kind(context_uri)? {
            "playlist" => self
                .library
                .playlists
                .get()?
                .iter()
                .find(|playlist| playlist.uri == context_uri)
                .map(Playlist::track_total),
            "album" => {
                self.library
                    .albums
                    .items
                    .iter()
                    .find(|saved| saved.album.uri == context_uri)?
                    .album
                    .total_tracks
            }
            "show" => {
                self.library
                    .shows
                    .items
                    .iter()
                    .find(|saved| saved.show.uri == context_uri)?
                    .show
                    .total_episodes
            }
            _ => None,
        }
    }

    /// Where a shuffled play of `context_uri` begins, as an offset by
    /// track URI or by position: a random one of the rows the app holds,
    /// or, when it holds none or only some of them, a random position
    /// within the known length. Neither, and the play carries no offset at
    /// all: librespot then picks its own random track, and only the Web
    /// API, which would start at track one, needs telling where to go.
    pub(super) fn shuffle_start(&self, context_uri: &str) -> (Option<String>, Option<u32>) {
        // Soloist gets Liked Songs as a list of the loaded rows, so its
        // start is always one of them.
        let listed = context_uri.ends_with(":collection") && self.targets_own_soloist();
        // A long list loads its rows as it is scrolled. Drawing from those
        // would only ever start among its first songs.
        let partial = !listed && self.partly_loaded_len(context_uri).is_some();
        if !partial && let Some(uri) = self.random_track_in(context_uri) {
            return (Some(uri), None);
        }
        // A remote device without an id, a Sonos, plays through the Web API
        // too; with neither, the play waits for this computer's player.
        let web_api = match self.target() {
            Target::Local => false,
            Target::Remote(device_id) => device_id.is_some() || self.remote_elsewhere().is_some(),
        };
        if web_api
            && let Some(len) = self
                .partly_loaded_len(context_uri)
                .or_else(|| self.context_len(context_uri))
            && len > 0
        {
            return (None, Some(rand::random_range(0..len)));
        }
        (None, None)
    }

    /// Start a playlist at its first available row, not an unspecified place
    /// in the player's resolved context. A loaded range from the middle is
    /// not the playlist's beginning; without its prefix, request position zero.
    pub(super) fn playlist_start(&self, id: &str) -> (Option<String>, Option<u32>) {
        let first = self
            .playlist_pages
            .get(id)
            .filter(|page| page.items.base_offset == 0)
            .and_then(|page| {
                page.items.items.iter().find_map(|row| {
                    let item = row.playable()?;
                    if row.is_local
                        || item.uri().is_empty()
                        || matches!(item, PlayableItem::Track(track)
                            if track.is_local || track.is_playable == Some(false))
                    {
                        return None;
                    }
                    Some(item.uri().to_string())
                })
            });
        match first {
            Some(uri) => (Some(uri), None),
            None => (None, Some(0)),
        }
    }

    /// With `shuffle_first`, shuffle is turned on before playback starts,
    /// in one ordered exchange: two independent requests race, and shuffle
    /// sometimes lost.
    pub(super) fn play_request(&mut self, request: PlayRequest, shuffle_first: bool) {
        if self.soloist_waiting() && !self.soloist_recovering() {
            return;
        }
        // Whatever starts now outranks a play-search still in flight.
        self.supersede_play_search();
        // A play from a row names its row again after this.
        self.played_row = None;
        self.resume_load = None;
        self.start_play(request, shuffle_first);
    }

    /// Soloist plays Liked Songs from the loaded rows (`liked_songs_as_list`).
    /// Until every page has loaded, as when Liked Songs starts from the
    /// sidebar or Home before its page was opened, this loads the remaining
    /// pages and holds the play until they arrive (`replay_liked_play`).
    /// Returns whether it held it.
    pub(super) fn wait_for_liked_songs(
        &mut self,
        request: &PlayRequest,
        shuffle_first: bool,
    ) -> bool {
        if !plays_liked_songs(request)
            || !self.targets_own_soloist()
            || self.library.liked.is_complete()
        {
            return false;
        }
        self.ensure_liked_songs();
        self.clear_stalled_offline_liked_loading();
        if self.network_reachable
            && !self.library.liked.loading
            && self.library.liked.error.is_none()
            && self.library.liked.next_offset.is_some()
        {
            self.load_more(Page::LikedSongs);
        }
        if !self.library.liked.loading {
            // Nothing more is coming: `start_play` plays what there is.
            return false;
        }
        if let Some(context) = request.context_uri.clone() {
            self.set_play_pending(vec![context]);
        }
        self.liked_play_wait = Some((request.clone(), shuffle_first));
        true
    }

    /// Drops an unfinished Liked Songs refresh that cannot continue offline
    /// when no request is in flight, keeping the rows already loaded, so
    /// loading does not stay shown forever.
    pub(super) fn clear_stalled_offline_liked_loading(&mut self) {
        if self.liked_songs.cache_checked
            && !self.network_reachable
            && !self.liked_songs.request_pending()
            && (self.library.liked.loading || self.liked_songs.refreshing())
        {
            self.liked_songs.cancel_refresh();
            self.sync_liked_songs();
        }
    }

    /// Why the rest of Liked Songs could not be loaded, if known.
    pub(super) fn liked_songs_shortfall(&self) -> Option<String> {
        self.library.liked.error.clone().or_else(|| {
            (!self.network_reachable).then(|| {
                gettext(self.locale, "You're offline. Reconnect to load more songs.").into_owned()
            })
        })
    }

    /// Refuses a Soloist Liked Songs play with no song loaded to list.
    pub(super) fn refuse_liked_songs_play(&mut self) {
        self.queue_start_pending = None;
        self.clear_play_pending();
        self.assumed_context = None;
        self.intent_track = None;
        let message = self
            .liked_songs_shortfall()
            .unwrap_or_else(|| gettext(self.locale, "Nothing here yet.").into_owned());
        self.toast(message);
    }

    /// Starts the Liked Songs play held by `wait_for_liked_songs` once every
    /// page has loaded, loading the next page as each arrives. If loading
    /// cannot finish, `start_play` plays what did load and says why.
    pub(super) fn replay_liked_play(&mut self) {
        self.clear_stalled_offline_liked_loading();
        if self.liked_play_wait.is_none() {
            return;
        }
        if !self.library.liked.is_complete() {
            if self.library.liked.loading {
                return;
            }
            if self.network_reachable
                && self.library.liked.error.is_none()
                && self.library.liked.next_offset.is_some()
            {
                self.load_more(Page::LikedSongs);
                if self.library.liked.loading {
                    return;
                }
            }
        }
        if let Some((request, shuffle_first)) = self.liked_play_wait.take() {
            self.start_play(request, shuffle_first);
        }
    }

    /// A playback choice made now: a play-search still in flight must not
    /// undo it when it answers.
    pub(super) fn supersede_play_search(&mut self) {
        self.play_search_serial = self.play_search_serial.wrapping_add(1);
    }

    /// Replays a play that waited for the engine or the session. It keeps
    /// the precedence it took when it was asked for, so a play-search sent
    /// while it waited still plays its match.
    pub(super) fn replay_queued_play(&mut self) {
        if let Some(request) = self.queued_play.take() {
            self.start_play(request, false);
        }
    }

    /// Whether this computer's player is still connecting.
    pub(super) fn local_player_coming(&self) -> bool {
        matches!(
            self.local_playback,
            LocalPlayback::Connecting
                | LocalPlayback::Authorizing
                | LocalPlayback::WaitingForNetwork
        ) || (self.settings.playback_authorized
            && matches!(self.auth, AuthStatus::Starting | AuthStatus::Connecting))
    }

    pub(super) fn start_play(&mut self, request: PlayRequest, shuffle_first: bool) {
        self.soloist_handback = false;
        // Whatever starts now replaces a play still waiting for Liked Songs,
        // or for the device list after a 404.
        self.liked_play_wait = None;
        self.drop_held_requests();
        // Spotify plays the playlist as it is now; the rows shown must be too.
        if let Some(id) = request
            .context_uri
            .as_deref()
            .and_then(|uri| uri.strip_prefix("spotify:playlist:"))
        {
            let id = id.to_string();
            self.check_playlist(&id, Some(PLAYLIST_PLAY_CHECK));
        }
        if self.soloist_waiting() && !self.soloist_recovering() {
            self.clear_play_pending();
            return;
        }
        if self.wait_for_liked_songs(&request, shuffle_first) {
            return;
        }
        // Shuffle applies across contexts until disabled. A selected row still
        // starts first; otherwise choose a random starting track.
        let mut request = request;
        self.queue_shuffle_pending = None;
        if shuffle_first {
            self.shuffle_wanted = true;
            self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
        }
        let shuffle = shuffle_first || self.shuffle_wanted;
        if shuffle {
            // Starting a plain list turns shuffle off until the request
            // after it turns it on again. A poll answered in between must
            // not read as the listener having turned it off.
            self.shuffle_set_at = Some(Instant::now());
        }
        if request.offset_uri.is_none()
            && request.offset_position.is_none()
            && request.uris.is_empty()
            && let Some(context) = request.context_uri.as_deref()
        {
            if shuffle {
                (request.offset_uri, request.offset_position) = self.shuffle_start(context);
            } else if let Some(id) = context.strip_prefix("spotify:playlist:") {
                (request.offset_uri, request.offset_position) = self.playlist_start(id);
            }
        }
        let mut keys: Vec<String> = Vec::new();
        if let Some(context) = &request.context_uri {
            keys.push(context.clone());
        }
        if let Some(offset) = &request.offset_uri {
            keys.push(offset.clone());
        } else if request.uris.is_empty()
            && let Some(position) = request.offset_position
            && let Some(uri) = request
                .context_uri
                .as_deref()
                .and_then(|context| self.playlist_track_at(context, position))
        {
            // A playlist started at a position names no song; the loaded
            // row there is the one starting.
            keys.push(uri);
        }
        match request.offset_position {
            // The play starts at a chosen row; only that row is starting.
            Some(position) => {
                if let Some(uri) = request.uris.get(position as usize) {
                    keys.push(uri.clone());
                }
            }
            // No chosen row: the list starts at its first song.
            None if request.offset_uri.is_none() => {
                if let Some(first) = request.uris.first() {
                    keys.push(first.clone());
                }
            }
            None => {}
        }
        let expected_track = keys.iter().find(|key| key.contains(":track:")).cloned();
        if let Some(uri) = expected_track {
            if let Some(context) = &request.context_uri {
                self.cache_track_from_context(context, &uri);
            }
            // A speaker still switching to an earlier pick reports no song
            // yet; that pick is then the stale answer to hold out against.
            let replaced = self.intent_track.take().map(|intent| intent.uri);
            self.expect_track(uri, request.position_ms);
            if let Some(remote) = self.remote_fresh()
                && remote
                    .state
                    .device
                    .as_ref()
                    .is_some_and(|device| device.is_restricted || device.id.is_none())
                && let Some(previous) = remote
                    .state
                    .item
                    .as_ref()
                    .map(|item| item.uri().to_owned())
                    .or(replaced)
                && let Some(intent) = &mut self.intent_track
                && matches!(intent.confirmation, TrackConfirmation::Remote { .. })
                && previous != intent.uri
            {
                intent.previous_remote = Some(previous);
            }
        } else {
            self.intent_track = None;
        }
        self.set_play_pending(keys);
        if let Some(context) = request.context_uri.clone() {
            self.note_recent_context(&context);
        }
        // Show a context as playing at once, or clear the previous context
        // for a plain track list. Spotify's state catches up behind it.
        self.assumed_context = Some(AssumedContext {
            uri: request.context_uri.clone().unwrap_or_default(),
            shuffle: shuffle.then_some(true),
            at: Instant::now(),
        });
        self.queue_start_pending = Some(self.target());
        // Held for Soloist, never handed to the built-in player meanwhile.
        if self.soloist_waiting() {
            self.queued_play = Some(request);
            return;
        }
        match self.target() {
            Target::Local if !self.local.connected => {
                // Hold the request while the local engine reconnects.
                self.queued_play = Some(request);
            }
            Target::Local => {
                self.queued_play = None;
                let mut load = local_load(&request, shuffle);
                load.repeat = Some(self.local_repeat());
                self.local_list = autoplay_list(&load);
                let shuffle_after = shuffle && load.shuffle.is_none() && !load.uris.is_empty();
                self.backend.player(PlayerCommand::Load(load));
                if shuffle_after {
                    self.backend.player(PlayerCommand::Shuffle(true));
                }
                self.optimistic_playing = Some((true, Instant::now()));
            }
            // Wait for this computer's connecting player. With no remote
            // device the play goes to it, and a device the Web API reports
            // without an id, a Sonos, may take the play only over its
            // session.
            Target::Remote(None) if !self.local_ready && self.local_player_coming() => {
                self.queued_play = Some(request);
            }
            Target::Remote(None) if self.remote_elsewhere().is_none() => {
                // No remote device is active, and this computer's player is
                // not coming. Never ask Spotify to play "nowhere": ask for a
                // device.
                self.queue_start_pending = None;
                self.clear_play_pending();
                self.queued_play = None;
                self.toast(gettext(
                    self.locale,
                    "Choose a device, or enable playback on this computer",
                ));
                self.show_devices = true;
                self.refresh_devices();
            }
            // With no id, the play names no device and goes to the one
            // playing, which a Sonos is.
            Target::Remote(device_id) => {
                self.queued_play = None;
                self.note_playback_choice(device_id.as_deref());
                // Soloist cannot load Liked Songs as a context: Spotify
                // answers its lookup of the collection with 404, and it
                // stops. Hand it the loaded songs as a list instead: all of
                // them, unless the rest could not be loaded, which is said.
                if self.targets_own_soloist()
                    && plays_liked_songs(&request)
                    && !self.library.liked.items.is_empty()
                    && !self.library.liked.is_complete()
                    && let Some(reason) = self.liked_songs_shortfall()
                {
                    self.toast(reason);
                }
                let request = if self.targets_own_soloist() && plays_liked_songs(&request) {
                    let liked = &self.library.liked;
                    let uris: Vec<&str> = liked
                        .items
                        .iter()
                        .map(|item| item.track.uri.as_str())
                        .collect();
                    liked_songs_as_list(request, &uris, liked.base_offset)
                } else {
                    request
                };
                if self.targets_own_soloist() && plays_liked_songs(&request) {
                    // No Liked Songs could be loaded to list: sending the
                    // context would only fail in Soloist. Say why instead.
                    self.refuse_liked_songs_play();
                    return;
                }
                self.remember_remote_play(device_id.as_deref(), Some(&request));
                if shuffle {
                    self.backend.api(ApiRequest::ShufflePlay {
                        device_id,
                        play: request,
                    });
                } else {
                    self.backend.api(ApiRequest::Remote {
                        action: RemoteAction::Play,
                        device_id,
                        play: Some(request),
                        position_ms: 0,
                        percent: 0,
                        flag: false,
                        repeat: String::new(),
                    });
                }
                self.optimistic_playing = Some((true, Instant::now()));
            }
        }
    }
}

#[cfg(test)]
mod tests;
