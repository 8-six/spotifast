//! The queue. docs/_reference/queue.md holds its rules.

use super::*;

/// Delay before checking the queue after a local change.
pub(super) const QUEUE_RECHECK: Duration = Duration::from_millis(700);

/// Number of stale queue responses accepted before trusting Spotify's state.
pub(super) const QUEUE_STALE_RETRIES: u8 = 6;

/// Duplicate queue requests within this window count as one click.
pub(super) const QUEUE_ADD_DEBOUNCE: Duration = Duration::from_millis(1500);

pub(super) struct PendingAlbumQueue {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) target: Target,
    pub(super) offset: u32,
    pub(super) tracks: Vec<Track>,
}

pub(super) struct PendingQueueAdd {
    pub(super) item: PlayableItem,
    pub(super) at: Instant,
    /// Position in `manual_queue`, adjusted whenever an earlier row leaves.
    pub(super) manual_index: usize,
    /// Remote write and position within it, until Spotify accepts this copy.
    pub(super) write: Option<(u64, usize)>,
}

/// An automatic update step put off on a metered connection or without
/// internet, taken once the connection is neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HeldUpdate {
    /// Download the release.
    Download,
}

/// Whether the local engine's own queue takes `uri`: a track, an episode or
/// a local file, which librespot plays from the local files folder.
pub(super) fn engine_queues(uri: &str) -> bool {
    ["spotify:track:", "spotify:episode:", LOCAL_URI_PREFIX]
        .iter()
        .any(|prefix| uri.starts_with(prefix))
}

impl App {
    pub(super) fn refresh_queue(&mut self, force: bool) {
        if !self.is_connected() || !self.network_reachable {
            return;
        }
        if self.resume_only() && matches!(self.queue, Loadable::Loaded(_)) {
            // Nothing is playing anywhere and the queue on show is the
            // remembered one; a fetch could only replace it with less.
            return;
        }
        if self.queue.is_loading() && !force {
            return;
        }
        if !matches!(self.queue, Loadable::Loaded(_)) {
            self.queue = Loadable::Loading;
        }
        self.queue_fetched_at = Some(Instant::now());
        self.queue_seq += 1;
        self.backend.api(ApiRequest::Queue {
            seq: self.queue_seq,
        });
    }

    /// A chosen row of Next up plays at once, and the rows above it go
    /// with it: skips consume the queue, so the playing context and the
    /// songs queued after the chosen one stay intact. Loading the queue's
    /// rows as a fresh list instead used to take seconds, threw the
    /// context away, and left Spotify's copy of the queue to reappear.
    pub(super) fn play_queue_item(&mut self, index: usize, uri: String) {
        self.resume_load = None;
        if self.resume_only() {
            // Nothing is playing anywhere, so there is no live queue to
            // consume: play the shown rows as a plain list.
            let uris: Vec<String> = self
                .queue
                .get()
                .map(|queue| {
                    queue
                        .queue
                        .iter()
                        .map(|item| item.uri().to_string())
                        .collect()
                })
                .unwrap_or_default();
            if uris.is_empty() {
                return;
            }
            let (uris, index) = cap_uris(&uris, index as u32);
            self.play_request(PlayRequest::tracks(uris).starting_at_index(index), false);
            return;
        }
        let local = matches!(self.target(), Target::Local);
        let current = self.current_track_uri();
        let Loadable::Loaded(queue) = &mut self.queue else {
            self.refresh_queue(true);
            return;
        };
        // The engine drops rows by their place in its own queue, so the
        // shown rows must start at the song it is playing. A restored or
        // stale queue does not: fetch the live one instead of guessing.
        if local && current.as_deref() != queue.currently_playing.as_ref().map(PlayableItem::uri) {
            self.refresh_queue(true);
            return;
        }
        // The click names a song; if the rows shifted under the pointer,
        // the song wins over the row number.
        let position = match queue.queue.get(index) {
            Some(item) if item.uri() == uri => Some(index),
            _ => queue.queue.iter().position(|item| item.uri() == uri),
        };
        let Some(position) = position else {
            self.refresh_queue(true);
            return;
        };
        let skips = position + 1;
        let mut items: Vec<_> = queue.queue.drain(..=position).collect();
        let chosen = items.pop().expect("the chosen row was just drained");
        let skipped: Vec<String> = items.iter().map(|item| item.uri().to_string()).collect();
        let mut consumed = skipped.clone();
        consumed.push(chosen.uri().to_string());
        queue.currently_playing = Some(chosen);
        for gone in &consumed {
            if let Some(at) = self.manual_queue.iter().position(|queued| queued == gone) {
                self.remove_manual_queue_row(at);
            }
        }
        self.expect_track(uri.clone(), 0);
        self.queue_start_pending = Some(self.target());
        self.set_play_pending(vec![uri]);
        self.optimistic_playing = Some((true, Instant::now()));
        match self.target() {
            Target::Local => {
                // Every Next loads and starts the next song, so a skip per
                // row played each song in between. The engine drops the
                // rows above the chosen one from its own queue instead, and
                // one skip starts the chosen song.
                for uri in skipped {
                    self.backend
                        .player(PlayerCommand::RemoveNextTrack { index: 0, uri });
                }
                self.backend.player(PlayerCommand::Next);
            }
            Target::Remote(device_id) => {
                // The Web API and Soloist cannot take a song out of a live
                // queue, so another device steps down to the row.
                // With nothing to act on, one call earns the "pick
                // something first" toast; a skip per row would repeat it.
                if device_id.is_none() && self.remote_fresh().is_none() {
                    self.remote(RemoteAction::Next, None);
                    return;
                }
                for _ in 0..skips {
                    self.remote(RemoteAction::Next, device_id.clone());
                }
            }
        }
    }

    /// How many leading rows of Next up are songs the user queued here,
    /// so the view can give them their own section.
    pub fn queued_rows_len(&self) -> usize {
        match &self.queue {
            Loadable::Loaded(queue) => {
                Self::end_of_queued_rows(&queue.queue, self.queued_by_hand())
            }
            _ => 0,
        }
    }

    /// The songs the user queued here. Before resume, the saved manual
    /// queue, which splits the restored rows.
    pub(super) fn queued_by_hand(&self) -> &[String] {
        if self.manual_queue.is_empty() && self.resume_only() {
            &self.resume_queue
        } else {
            &self.manual_queue
        }
    }

    /// Whether the local player is the active target, so its queue can be
    /// rewritten directly. Neither the Web API nor librespot can reorder or
    /// insert into a live queue; the only way to change one is to clear it
    /// and re-add its songs in the new order, which only reaches the
    /// engine actually playing them.
    pub fn queue_locally_reorderable(&self) -> bool {
        self.local.is_active() && matches!(self.target(), Target::Local)
    }

    /// Whether the active local queue has rows that can be cleared.
    pub fn can_clear_queue(&self) -> bool {
        self.queue_locally_reorderable() && self.queued_rows_len() > 0
    }

    /// Whether the queue row at `index` is one of the manually queued
    /// songs the active local queue lets the user take out.
    pub fn can_remove_from_queue(&self, index: usize) -> bool {
        self.queue_locally_reorderable() && index < self.queued_rows_len()
    }

    /// Takes the chosen rows out of Playing next. The Web API cannot remove
    /// one queued song, so like a move this rewrites the local engine's
    /// queue by clearing it and re-adding the rest, and only that one. A
    /// row whose index no longer holds its song is left alone.
    pub(super) fn remove_from_queue(&mut self, rows: Vec<(usize, String)>) {
        if !self.queue_locally_reorderable() {
            return;
        }
        let queued_len = self.queued_rows_len();
        let Loadable::Loaded(queue) = &self.queue else {
            return;
        };
        let mut indexes: Vec<usize> = rows
            .into_iter()
            .filter(|(index, uri)| {
                *index < queued_len
                    && queue
                        .queue
                        .get(*index)
                        .is_some_and(|item| item.uri() == uri)
            })
            .map(|(index, _)| index)
            .collect();
        indexes.sort_unstable();
        indexes.dedup();
        let mut removed = std::collections::HashSet::new();
        // From the bottom up, so the rows still to go keep their indexes.
        for index in indexes.into_iter().rev() {
            let Loadable::Loaded(queue) = &mut self.queue else {
                return;
            };
            let uri = queue.queue[index].uri().to_string();
            // Copies of one song are interchangeable: the shown row's
            // occurrence among the queued rows is the same occurrence in
            // `manual_queue`, whatever order Spotify last reported.
            let occurrence = queue.queue[..index]
                .iter()
                .filter(|item| item.uri() == uri)
                .count();
            let Some(manual) = self
                .manual_queue
                .iter()
                .enumerate()
                .filter(|(_, queued)| **queued == uri)
                .nth(occurrence)
                .map(|(manual, _)| manual)
            else {
                continue;
            };
            queue.queue.remove(index);
            self.remove_manual_queue_row(manual);
            removed.insert(uri);
        }
        if removed.is_empty() {
            return;
        }
        if let Some((earlier, at)) = self.queue_removed.take()
            && at.elapsed() < PLAYBACK_HOLD
        {
            removed.extend(earlier);
        }
        self.queue_removed = Some((removed, Instant::now()));
        self.resync_local_queue();
    }

    /// Clears manually queued tracks while keeping the context's upcoming rows.
    pub(super) fn clear_queue(&mut self) {
        if !matches!(self.target(), Target::Local) {
            return;
        }
        self.pending_album_queues.clear();
        self.last_album_queue = None;
        // `queue_one` writes every queued song to both lists, so they hold
        // the same wishes and adding their counts asks for twice the rows
        // Next up was given. The extra row taken is the context's own copy
        // of that song, which stays. Neither list alone is the count
        // either: a pending add outlives its `manual_queue` entry once the
        // song starts.
        // Take as many rows as the longer of the two holds.
        let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for uri in &self.manual_queue {
            *counts.entry(uri.clone()).or_insert(0) += 1;
        }
        let mut pending: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for addition in &self.pending_queue_adds {
            *pending.entry(addition.item.uri()).or_insert(0) += 1;
        }
        for (uri, count) in pending {
            let held = counts.entry(uri.to_string()).or_insert(0);
            *held = (*held).max(count);
        }
        if let Loadable::Loaded(queue) = &mut self.queue {
            // Remove one row per queued copy, starting at the front.
            queue.queue.retain(|item| match counts.get_mut(item.uri()) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    false
                }
                _ => true,
            });
        }
        let cleared: std::collections::HashSet<String> = counts.into_keys().collect();
        if !self.manual_queue.is_empty() {
            self.session_dirty = true;
        }
        self.manual_queue.clear();
        self.pending_queue_adds.clear();
        if !cleared.is_empty() {
            self.queue_cleared = Some((cleared, Instant::now()));
        }
        self.backend.player(PlayerCommand::ClearQueue);
        // Refresh to remove queued tracks added by another client.
        self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
        self.toast(gettext(self.locale, "Queue cleared"));
    }

    /// Current and upcoming track URIs, deduplicated in playback order.
    pub fn queue_playlist_uris(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut uris = Vec::new();
        let queued = self.queue.get();
        let rows = self.now_playing().map(|now| now.uri).into_iter().chain(
            queued
                .iter()
                .flat_map(|queue| queue.queue.iter().map(|item| item.uri().to_string())),
        );
        for uri in rows {
            if seen.insert(uri.clone()) {
                uris.push(uri);
            }
        }
        uris
    }

    /// Name for a playlist created from the queue.
    pub fn queue_playlist_name(&self) -> String {
        if let Some(context) = self.playing_context_uri()
            && let Some(name) = self.station_name(&context)
        {
            return name;
        }
        let today = jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string();
        // Translators: Keep {date} unchanged. It is a date in YYYY-MM-DD form.
        gettext(self.locale, "Queue {date}").replace("{date}", &today)
    }

    /// Saves the queue as a new playlist.
    pub(super) fn save_queue_as_playlist(&mut self) {
        let uris = self.queue_playlist_uris();
        if uris.is_empty() {
            return;
        }
        let name = self.queue_playlist_name();
        self.actions.push(Action::CreatePlaylist {
            name,
            public: false,
            add_uris: uris,
        });
    }

    /// Shows the head of Next up as playing before the engine confirms it.
    pub(super) fn pop_queue_head(&mut self) {
        // A restored or stale queue has no trustworthy relationship to the
        // current player state. It can stay visible while the live queue is
        // fetched, but must not be used to guess where Next will land.
        let current = self.current_track_uri();
        let Loadable::Loaded(queue) = &mut self.queue else {
            return;
        };
        let anchored =
            current.as_deref() == queue.currently_playing.as_ref().map(PlayableItem::uri);
        if !anchored || queue.queue.is_empty() {
            return;
        }
        let item = queue.queue.remove(0);
        let uri = item.uri().to_string();
        // The queue row already has the song's details, so the player bar
        // can name it now instead of waiting for the engine to load it.
        let track = match &item {
            crate::api::models::PlayableItem::Track(track) => Some(track.clone()),
            crate::api::models::PlayableItem::Episode(_) => None,
        };
        queue.currently_playing = Some(item);
        if let Some(track) = track
            && let Some(id) = util::uri_id(&uri)
        {
            // A local URI's id is its duration, so the entry here may be
            // another song of the same length: the row being played now
            // replaces it, so the song's preview stays findable.
            if self
                .track_cache
                .get(id)
                .is_some_and(|cached| !cached.answers_to(&uri))
            {
                self.track_cache.remove(id);
            }
            self.track_cache.entry(id.to_owned()).or_insert(track);
        }
        self.consume_manual_queue_head(&uri);
        self.queue_start_pending = Some(self.target());
        self.expect_track(uri, 0);
    }

    /// Consume one queued occurrence, retaining any later copy of this song.
    pub(super) fn consume_manual_queue_head(&mut self, uri: &str) {
        if self.manual_queue.first().map(String::as_str) == Some(uri) {
            self.remove_manual_queue_row(0);
        }
    }

    pub(super) fn remove_manual_queue_row(&mut self, index: usize) {
        self.manual_queue.remove(index);
        self.pending_queue_adds.retain_mut(|addition| {
            if addition.manual_index == index {
                return false;
            }
            if addition.manual_index > index {
                addition.manual_index -= 1;
            }
            true
        });
        self.session_dirty = true;
    }

    /// Whether a fetched queue predates the latest local change.
    pub(super) fn queue_fetch_is_stale(&self, fetched: &Queue) -> bool {
        if self.queue_stale_retries >= QUEUE_STALE_RETRIES {
            return false;
        }
        // A recent play or pop must be reflected in the fetched current row.
        if let Some(intent) = &self.intent_track
            && self.intent_held(intent)
            && fetched
                .currently_playing
                .as_ref()
                .is_none_or(|item| item.uri() != intent.uri)
        {
            return true;
        }
        // For local playback, reject a fetched current row that differs from
        // the engine's current track.
        if self.local.is_active()
            && let Some(track) = &self.local.track
            && fetched
                .currently_playing
                .as_ref()
                .is_some_and(|item| item.uri() != track.uri)
        {
            return true;
        }
        // A cleared row still on top means the clear has not landed yet.
        if let Some((cleared, at)) = &self.queue_cleared
            && at.elapsed() < PLAYBACK_HOLD
            && fetched
                .queue
                .first()
                .is_some_and(|item| cleared.contains(item.uri()))
        {
            return true;
        }
        // An unchanged context order right after toggling shuffle means the
        // reordered queue has not landed yet.
        if let Some(pending) = &self.queue_shuffle_pending
            && pending.at.elapsed() < PLAYBACK_HOLD
            && fetched.currently_playing.as_ref().map(|item| item.uri())
                == pending.current_uri.as_deref()
        {
            let at = Self::end_of_queued_rows(&fetched.queue, &self.manual_queue);
            let fetched_context = &fetched.queue[at..];
            if fetched_context.len() == pending.context_uris.len()
                && fetched_context
                    .iter()
                    .map(|item| item.uri())
                    .eq(pending.context_uris.iter().map(String::as_str))
            {
                return true;
            }
        }
        // A local reorder or positional insert is optimistic; reject a
        // fetch whose queued rows have not caught up to it yet.
        if let Some(at) = self.queue_reorder_pending
            && at.elapsed() < PLAYBACK_HOLD
            && !fetched
                .queue
                .iter()
                .take(self.manual_queue.len())
                .map(|item| item.uri())
                .eq(self.manual_queue.iter().map(String::as_str))
        {
            return true;
        }
        // A removed song still right after the queued rows means the
        // removal has not landed yet: the prefix alone cannot tell, since
        // taking out the last queued row leaves the rest of it unchanged.
        if let Some((removed, at)) = &self.queue_removed
            && at.elapsed() < PLAYBACK_HOLD
            && fetched
                .queue
                .get(self.manual_queue.len())
                .is_some_and(|item| removed.contains(item.uri()))
        {
            return true;
        }
        false
    }

    /// Adds a row to Next up immediately, before the context's upcoming rows.
    pub(super) fn add_to_queue(&mut self, uri: String, label: String) {
        if util::uri_kind(&uri) == Some("album") {
            self.queue_album(uri, label);
            return;
        }
        if self.queued_moments_ago(&uri) {
            return;
        }
        self.queue_one(uri, label, true);
    }

    /// Whether `uri` was queued so recently that asking again is the same
    /// click arriving twice. Later duplicates are separate asks.
    pub(super) fn queued_moments_ago(&mut self, uri: &str) -> bool {
        self.expire_pending_queue_adds();
        self.pending_queue_adds
            .iter()
            .any(|pending| pending.item.uri() == uri && pending.at.elapsed() < QUEUE_ADD_DEBOUNCE)
    }

    pub(super) fn queue_album(&mut self, uri: String, label: String) {
        if self
            .last_album_queue
            .as_ref()
            .is_some_and(|(previous, at)| previous == &uri && at.elapsed() < QUEUE_ADD_DEBOUNCE)
        {
            return;
        }
        let Some(id) = util::uri_id(&uri).map(str::to_string) else {
            return;
        };
        self.last_album_queue = Some((uri, Instant::now()));
        if let Some(page) = self.album_pages.get(&id)
            && page.tracks.is_complete()
        {
            self.queue_album_tracks(page.tracks.items.clone(), label);
            return;
        }
        self.album_queue_serial = self.album_queue_serial.wrapping_add(1);
        let request = self.album_queue_serial;
        self.pending_album_queues.insert(
            request,
            PendingAlbumQueue {
                id: id.clone(),
                label: label.clone(),
                target: self.target(),
                offset: 0,
                tracks: Vec::new(),
            },
        );
        self.backend.api(ApiRequest::AlbumQueueTracks {
            id,
            offset: 0,
            request,
        });
        // Translators: {name} is an album name.
        self.toast(gettext(self.locale, "Loading {name} to queue…").replace("{name}", &label));
    }

    pub(super) fn receive_album_queue(
        &mut self,
        request: u64,
        offset: u32,
        result: crate::api::client::Result<crate::api::models::Page<Track>>,
    ) {
        let Some(pending) = self.pending_album_queues.get(&request) else {
            return;
        };
        if pending.offset != offset {
            return;
        }
        let mut pending = self.pending_album_queues.remove(&request).unwrap();
        if pending.target != self.target() {
            self.toast_error(gettext(
                self.locale,
                "Playback device changed. Add the album to queue again",
            ));
            return;
        }
        let page = match result {
            Ok(page) if page.offset == offset => page,
            Ok(_) => {
                self.toast_error(gettext(
                    self.locale,
                    "Couldn't load the album's songs in order. Try again",
                ));
                return;
            }
            Err(error) => {
                self.toast_error(
                    // Translators: {name} is an album name and {error} is an error message.
                    gettext(self.locale, "Couldn't add {name} to queue: {error}")
                        .replace("{name}", &pending.label)
                        .replace("{error}", &error.to_string()),
                );
                return;
            }
        };
        let next = page.next_offset();
        if page.next.is_some() && next.is_none() {
            self.toast_error(gettext(
                self.locale,
                "Couldn't load the album's songs in order. Try again",
            ));
            return;
        }
        pending.tracks.extend(page.items);
        if let Some(next) = next {
            if next <= offset {
                self.toast_error(gettext(
                    self.locale,
                    "Couldn't load the album's songs in order. Try again",
                ));
                return;
            }
            pending.offset = next;
            self.backend.api(ApiRequest::AlbumQueueTracks {
                id: pending.id.clone(),
                offset: next,
                request,
            });
            self.pending_album_queues.insert(request, pending);
        } else {
            self.queue_album_tracks(pending.tracks, pending.label);
        }
    }

    pub(super) fn queue_album_tracks(&mut self, tracks: Vec<Track>, label: String) {
        let pending_start = self.pending_queue_adds.len();
        let mut uris = Vec::new();
        for track in tracks {
            if track.is_local
                || track.is_playable == Some(false)
                || util::uri_kind(&track.uri) != Some("track")
            {
                continue;
            }
            let uri = track.uri.clone();
            let name = track.name.clone();
            if let Some(id) = util::uri_id(&uri) {
                self.remember_track_recording(&track);
                self.track_cache.insert(id.to_string(), track);
            }
            self.show_queued_song(&uri, &name);
            uris.push(uri);
        }
        if uris.is_empty() {
            self.toast_error(gettext(
                self.locale,
                "This album has no playable songs to queue",
            ));
            return;
        }
        let count = uris.len();
        self.toast(
            ngettext(
                self.locale,
                // Translators: {count} is a number of songs and {name} is an album name.
                "{count} song from {name} added to queue",
                "{count} songs from {name} added to queue",
                count as u32,
            )
            .replace("{count}", &count.to_string())
            .replace("{name}", &label),
        );
        if self.local.is_active() && self.target() == Target::Local {
            for uri in uris {
                self.backend.player(PlayerCommand::AddToQueue(uri));
            }
            self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
        } else {
            self.write_queue_adds(uris, pending_start);
        }
    }

    /// Queues several songs after the ones already queued, skipping any
    /// queued again within `QUEUE_ADD_DEBOUNCE`, with one combined toast.
    pub(super) fn queue_many(&mut self, songs: Vec<(String, String)>) {
        // Each picked row is its own ask, so a song picked twice is queued
        // twice. Only an add from an earlier click can make one of them a
        // repeat, so decide that before adding any.
        let songs: Vec<(String, String)> = songs
            .into_iter()
            .filter(|(uri, _)| self.can_queue(uri))
            .collect();
        let repeats: Vec<bool> = songs
            .iter()
            .map(|(uri, _)| self.queued_moments_ago(uri))
            .collect();
        let mut count = 0;
        for ((uri, label), repeat) in songs.into_iter().zip(repeats) {
            if !repeat {
                self.queue_one(uri, label, false);
                count += 1;
            }
        }
        if count > 0 {
            self.queued_toast(count);
        }
    }

    pub(super) fn queued_toast(&mut self, count: usize) {
        self.toast(
            ngettext(
                self.locale,
                // Translators: {count} is a number of songs.
                "{count} song added to queue",
                "{count} songs added to queue",
                count as u32,
            )
            .replace("{count}", &count.to_string()),
        );
    }

    /// Replays the manually queued songs on the local engine in their
    /// current order. A move or positional insert clears the queue and
    /// re-adds every song.
    pub(super) fn resync_local_queue(&mut self) {
        self.backend.player(PlayerCommand::ClearQueue);
        for uri in self.manual_queue.clone() {
            if engine_queues(&uri) {
                self.backend.player(PlayerCommand::AddToQueue(uri));
            }
        }
        // Drop any queue fetch already in flight: it was asked for before
        // the move and would otherwise land with the pre-move order. Each
        // change gets the full allowance of stale answers: the engine
        // reports every step of the clear and re-add, and a budget spent on
        // an earlier move would let one of those half-done answers through.
        self.queue_seq += 1;
        self.queue_stale_retries = 0;
        self.queue_reorder_pending = Some(Instant::now());
        self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
    }

    /// Adds one song after existing manual queue entries.
    ///
    /// `announce` is false when a batch should produce one toast.
    pub(super) fn queue_one(&mut self, uri: String, label: String, announce: bool) {
        if !self.can_queue(&uri) {
            return;
        }
        let pending_start = self.pending_queue_adds.len();
        self.show_queued_song(&uri, &label);
        if announce {
            // Translators: {name} is a song, episode, album, or playlist name.
            self.toast(gettext(self.locale, "{name} added to queue").replace("{name}", &label));
        }
        // Queue tracks, episodes and local files directly on the active
        // local engine. Other targets and item types use the Web API.
        if engine_queues(&uri) && self.queue_locally_reorderable() {
            self.backend.player(PlayerCommand::AddToQueue(uri));
            self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
            return;
        }
        self.write_queue_adds(vec![uri], pending_start);
    }

    pub(super) fn show_queued_song(&mut self, uri: &str, label: &str) {
        let item = self.optimistic_queue_item(uri, label);
        self.pending_queue_adds.push(PendingQueueAdd {
            item: item.clone(),
            at: Instant::now(),
            manual_index: self.manual_queue.len(),
            write: None,
        });
        if let Loadable::Loaded(queue) = &self.queue {
            let at = Self::end_of_queued_rows(&queue.queue, &self.manual_queue);
            if let Loadable::Loaded(queue) = &mut self.queue {
                queue.queue.insert(at, item);
            }
        }
        self.manual_queue.push(uri.to_string());
        self.session_dirty = true;
    }

    pub(super) fn write_queue_adds(&mut self, uris: Vec<String>, pending_start: usize) {
        let target = self.target();
        let device_id = match &target {
            Target::Local => self.local_device_id.clone(),
            Target::Remote(device_id) => device_id.clone(),
        };
        self.album_queue_serial = self.album_queue_serial.wrapping_add(1);
        let request = self.album_queue_serial;
        for (index, addition) in self.pending_queue_adds[pending_start..]
            .iter_mut()
            .enumerate()
        {
            addition.write = Some((request, index));
        }
        self.pending_queue_batches.insert(request, target);
        self.backend.api(ApiRequest::AddManyToQueue {
            request,
            uris,
            device_id,
        });
    }

    /// Roll back only the rejected occurrences, leaving accepted songs,
    /// later additions and matching songs in the playing context intact.
    pub(super) fn remove_failed_queue_adds(&mut self, request: u64, added: usize) {
        let mut indexes: Vec<_> = self
            .pending_queue_adds
            .iter()
            .filter(|addition| {
                addition
                    .write
                    .is_some_and(|(write, index)| write == request && index >= added)
            })
            .map(|addition| addition.manual_index)
            .collect();
        indexes.sort_unstable();
        for index in indexes.into_iter().rev() {
            let Some(uri) = self.manual_queue.get(index) else {
                continue;
            };
            let occurrence = self.manual_queue[..index]
                .iter()
                .filter(|other| *other == uri)
                .count();
            if let Loadable::Loaded(queue) = &mut self.queue {
                let queued_len = Self::end_of_queued_rows(&queue.queue, &self.manual_queue);
                if let Some(row) = queue.queue[..queued_len]
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item.uri() == uri)
                    .nth(occurrence)
                    .map(|(row, _)| row)
                {
                    queue.queue.remove(row);
                }
            }
            self.remove_manual_queue_row(index);
        }
    }

    /// Puts the first `queued_len` rows on show, the Playing next section,
    /// in `manual_queue` order, which is the order the engine is given. A
    /// move works on `manual_queue`; when an accepted answer from Spotify
    /// had those rows in another order, moving the shown row at the same
    /// index would move a different song than the engine does.
    pub(super) fn show_manual_queue_order(&mut self, queued_len: usize) {
        let Loadable::Loaded(queue) = &mut self.queue else {
            return;
        };
        let queued_len = queued_len.min(queue.queue.len());
        let mut shown: Vec<Option<PlayableItem>> =
            queue.queue.drain(..queued_len).map(Some).collect();
        let mut ordered = Vec::with_capacity(shown.len());
        for uri in &self.manual_queue {
            if let Some(item) = shown
                .iter_mut()
                .find(|item| item.as_ref().is_some_and(|item| item.uri() == uri))
                .and_then(Option::take)
            {
                ordered.push(item);
            }
        }
        ordered.extend(shown.into_iter().flatten());
        queue.queue.splice(0..0, ordered);
    }

    /// Index after manual queue rows and before context rows.
    pub(super) fn end_of_queued_rows(rows: &[PlayableItem], manual: &[String]) -> usize {
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for uri in manual {
            *counts.entry(uri.as_str()).or_insert(0) += 1;
        }
        let mut at = 0;
        for item in rows {
            match counts.get_mut(item.uri()) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    at += 1;
                }
                _ => break,
            }
        }
        at
    }

    /// Spotify pads a short queue out to a fixed length by going round it
    /// again, back to the playing song and on, whatever the Repeat mode.
    /// With Repeat off playback stops where the list ends, so a song
    /// started on its own was listed ten times under Next up though it
    /// plays once. Those rows go; songs queued by hand always stay.
    pub(super) fn drop_queue_padding(&self, fetched: &mut Queue) {
        let repeat = self.now_playing().map(|now| now.repeat);
        if repeat.unwrap_or(self.repeat_wanted) != RepeatMode::Off {
            return;
        }
        let Some(current) = &fetched.currently_playing else {
            return;
        };
        let queued = Self::end_of_queued_rows(&fetched.queue, self.queued_by_hand());
        Self::drop_wraparound(&mut fetched.queue, queued, current.uri());
    }

    /// Drops the rows after the first `queued` from where they come back
    /// round to `current`, the playing song, and repeat what came before.
    /// The playing song and the row after it must both come round: one
    /// late copy of the playing song may be the list's own.
    pub(super) fn drop_wraparound(rows: &mut Vec<PlayableItem>, queued: usize, current: &str) {
        let order: Vec<&str> = std::iter::once(current)
            .chain(rows[queued..].iter().map(PlayableItem::uri))
            .collect();
        // From a wrap on, the list lines up with its own start.
        let lines_up = |at: usize| order[at..] == order[..order.len() - at];
        let wrap = (1..order.len().saturating_sub(1)).find(|&at| lines_up(at));
        if let Some(at) = wrap {
            rows.truncate(queued + at - 1);
        }
    }

    /// Queue row built from cached details or a temporary label.
    pub(super) fn optimistic_queue_item(&self, uri: &str, label: &str) -> PlayableItem {
        let cached = util::uri_id(uri)
            .and_then(|id| self.track_cache.get(id))
            .cloned();
        if let Some(track) = cached {
            return PlayableItem::Track(track);
        }
        if let Some(item) = self.queue.get().and_then(|queue| {
            queue
                .currently_playing
                .iter()
                .chain(&queue.queue)
                .find(|item| item.uri() == uri)
        }) {
            return item.clone();
        }
        if let Some(item) = self
            .playlist_pages
            .values()
            .flat_map(|page| &page.items.items)
            .filter_map(PlaylistItem::playable)
            .find(|item| item.uri() == uri)
        {
            return item.clone();
        }
        let known = self
            .album_pages
            .values()
            .flat_map(|page| &page.tracks.items)
            .chain(self.library.liked.loaded().map(|saved| &saved.track))
            .chain(
                self.search
                    .results
                    .get()
                    .into_iter()
                    .flat_map(|results| results.tracks.iter().flat_map(|page| &page.items)),
            )
            .find(|track| track.uri == uri);
        if let Some(track) = known {
            return PlayableItem::Track(track.clone());
        }
        PlayableItem::Track(crate::api::models::Track {
            uri: uri.to_string(),
            name: label.to_string(),
            ..Default::default()
        })
    }

    pub(super) fn expire_pending_queue_adds(&mut self) {
        if !self.pending_queue_batches.is_empty() {
            return;
        }
        self.pending_queue_adds
            .retain(|addition| addition.at.elapsed() < Duration::from_secs(30));
    }

    /// Restores pending additions missing from a stale fetched queue.
    pub(super) fn reconcile_pending_queue(&mut self) {
        self.expire_pending_queue_adds();
        if self.pending_queue_adds.is_empty() {
            return;
        }
        let Loadable::Loaded(queue) = &mut self.queue else {
            return;
        };
        let fetched: std::collections::HashSet<String> = queue
            .queue
            .iter()
            .map(|item| item.uri().to_string())
            .collect();
        // A fetched or currently playing addition is no longer pending.
        let current = self.current_track_uri();
        self.pending_queue_adds.retain(|addition| {
            !fetched.contains(addition.item.uri())
                && current.as_deref() != Some(addition.item.uri())
        });
        let missing: Vec<PlayableItem> = self
            .pending_queue_adds
            .iter()
            .map(|addition| addition.item.clone())
            .collect();
        let at = match &self.queue {
            Loadable::Loaded(queue) => Self::end_of_queued_rows(&queue.queue, &self.manual_queue),
            _ => 0,
        };
        if let Loadable::Loaded(queue) = &mut self.queue {
            for item in missing.into_iter().rev() {
                queue.queue.insert(at, item);
            }
        }
    }

    /// Whether the song at `uri` can be queued. Spotify's queue refuses a
    /// `spotify:local:` URI, so a local file queues only on this computer's
    /// active player, which plays it from the local files folder, and only
    /// when the folder holds it (#1002).
    pub fn can_queue(&self, uri: &str) -> bool {
        !uri.starts_with(LOCAL_URI_PREFIX)
            || (self.queue_locally_reorderable() && self.local_file(uri).is_some())
    }
}

#[cfg(test)]
mod tests;
