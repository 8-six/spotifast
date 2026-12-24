//! Carrying on where the last session left off, and Previous before anything has played.

use super::*;

impl App {
    /// Loads details for the remembered track before playback starts.
    pub(super) fn request_resume_track(&mut self) {
        if self.now_playing_live().is_some() {
            return;
        }
        let Some(uri) = self.resume_track.clone() else {
            return;
        };
        // Episodes are not in the track endpoint; the preview skips them.
        if !uri.starts_with("spotify:track:") {
            return;
        }
        let Some(id) = util::uri_id(&uri).map(str::to_string) else {
            return;
        };
        if self.track_cache.contains_key(&id) {
            self.track_used.insert(id, Instant::now());
            return;
        }
        if !self.track_requests.insert(id.clone()) {
            return;
        }
        self.backend.api(ApiRequest::Track { id });
    }

    /// Whether the player bar shows the remembered track without live playback.
    pub(super) fn resume_only(&self) -> bool {
        self.resume_track.is_some() && self.now_playing_live().is_none()
    }

    /// Loads the remembered context so Previous and Next work before playback.
    pub(super) fn ensure_resume_context_loaded(&mut self) {
        if !self.resume_only() {
            return;
        }
        let Some(context) = self.resume_context.clone() else {
            return;
        };
        if self.context_track_uris(&context).is_some() {
            return;
        }
        if let Some(page) = Page::decode(&Self::context_page(&context)) {
            self.ensure_loaded(page);
        }
    }

    /// Where the playing songs come from, for the queue's header: the
    /// playlist, album, artist, or podcast with its page, Liked Songs, or
    /// a song radio as plain text because a station has no page. A context
    /// whose name has not loaded is still named by kind so it can open.
    pub fn playing_from(&self) -> Option<PlayingFrom> {
        let context = self.playing_context_uri()?;
        if context.ends_with(":collection") {
            return Some(PlayingFrom {
                name: gettext(self.locale, "Liked Songs").into_owned(),
                page: Some(Page::LikedSongs),
            });
        }
        if context.starts_with("spotify:station:") {
            return Some(PlayingFrom {
                name: self
                    .station_name(&context)
                    .unwrap_or_else(|| gettext(self.locale, "Radio").into_owned()),
                page: util::station_seed(&context).map(Page::Radio),
            });
        }
        let kind = util::uri_kind(&context)?;
        let id = util::uri_id(&context)?.to_string();
        let (name, page) = match kind {
            "playlist" => {
                let name = self
                    .library_entry(&id)
                    .map(|playlist| playlist.name.clone())
                    .or_else(|| {
                        self.playlist_pages
                            .get(&id)
                            .and_then(|page| page.playlist.get())
                            .map(|playlist| playlist.name.clone())
                    });
                (
                    name.unwrap_or_else(|| gettext(self.locale, "Playlist").into_owned()),
                    Page::Playlist(id),
                )
            }
            "album" => {
                let name = self
                    .album_pages
                    .get(&id)
                    .and_then(|page| page.album.get())
                    .map(|album| album.name.clone())
                    .or_else(|| {
                        self.now_playing()
                            .filter(|now| now.album_id.as_deref() == Some(id.as_str()))
                            .map(|now| now.album_name)
                    });
                (
                    name.unwrap_or_else(|| gettext(self.locale, "Album").into_owned()),
                    Page::Album(id),
                )
            }
            "artist" => {
                let name = self
                    .artist_pages
                    .get(&id)
                    .and_then(|page| page.artist.get())
                    .map(|artist| artist.name.clone())
                    .or_else(|| {
                        self.now_playing().and_then(|now| {
                            now.artists
                                .into_iter()
                                .find(|artist| artist.id.as_deref() == Some(id.as_str()))
                                .map(|artist| artist.name)
                        })
                    });
                (
                    name.unwrap_or_else(|| gettext(self.locale, "Artist").into_owned()),
                    Page::Artist(id),
                )
            }
            "show" => {
                let name = self
                    .show_pages
                    .get(&id)
                    .and_then(|page| page.show.get())
                    .map(|show| show.name.clone())
                    .or_else(|| {
                        self.library
                            .shows
                            .items
                            .iter()
                            .find(|saved| saved.show.id == id)
                            .map(|saved| saved.show.name.clone())
                    });
                (
                    name.unwrap_or_else(|| gettext(self.locale, "Podcast").into_owned()),
                    Page::Show(id),
                )
            }
            _ => return None,
        };
        Some(PlayingFrom {
            name,
            page: Some(page),
        })
    }

    /// "<Name> Radio" for a station whose seed's name is known.
    pub(super) fn station_name(&self, context: &str) -> Option<String> {
        self.radio_name(&util::station_seed(context)?)
    }

    /// Encodes a context as a value accepted by `Page::decode`.
    pub(super) fn context_page(context_uri: &str) -> String {
        if context_uri.ends_with(":collection") {
            return "liked".to_owned();
        }
        match (util::uri_kind(context_uri), util::uri_id(context_uri)) {
            (Some(kind), Some(id)) => format!("{kind}:{id}"),
            _ => String::new(),
        }
    }

    /// Moves the paused remembered track within its context without playing.
    /// Returns `false` when the context is unavailable.
    pub(super) fn step_resume(&mut self, forward: bool) -> bool {
        let Some(context) = self.resume_context.clone() else {
            return false;
        };
        let Some(uris) = self.context_track_uris(&context) else {
            return false;
        };
        let current = self.resume_track.clone().unwrap_or_default();
        let next = if self.shuffle_wanted && forward {
            // Preserve shuffle behavior before playback resumes.
            let choices: Vec<&String> = uris.iter().filter(|uri| **uri != current).collect();
            if choices.is_empty() {
                return false;
            }
            choices[rand::random_range(0..choices.len())].clone()
        } else {
            let Some(index) = uris.iter().position(|uri| *uri == current) else {
                return false;
            };
            let last = uris.len() - 1;
            let target = match (forward, index) {
                (true, i) if i == last => 0,
                (true, i) => i + 1,
                // The first song has none before it, so it starts again.
                (false, 0) => 0,
                (false, i) => i - 1,
            };
            uris[target].clone()
        };
        self.cache_track_from_context(&context, &next);
        self.resume_track = Some(next);
        self.resume_position_ms = 0;
        self.session_dirty = true;
        true
    }

    /// Caches track details from a loaded context for immediate display.
    pub(super) fn cache_track_from_context(&mut self, context_uri: &str, uri: &str) {
        let Some(id) = util::uri_id(uri) else {
            return;
        };
        // A local URI's id is its duration, so the entry under it may be
        // another song of the same length: keep it only while it is this
        // very song, and let the row found below replace it otherwise.
        if self
            .track_cache
            .get(id)
            .is_some_and(|cached| cached.answers_to(uri))
        {
            // Another list may have cached it without its album. Give it this
            // one only when the album lists the song: a queued or resumed
            // song can play under an album it is not on.
            if lacks_album(&self.track_cache[id])
                && let Some(aid) = context_uri.strip_prefix("spotify:album:")
                && self
                    .album_pages
                    .get(aid)
                    .is_some_and(|page| page.tracks.items.iter().any(|track| track.uri == uri))
                && let Some(album) = self.context_album(context_uri)
                && let Some(track) = self.track_cache.get_mut(id)
            {
                track.album = Some(album);
            }
            self.track_used.insert(id.to_owned(), Instant::now());
            return;
        }
        let found = if let Some(pid) = context_uri.strip_prefix("spotify:playlist:") {
            self.playlist_pages.get(pid).and_then(|page| {
                page.items
                    .items
                    .iter()
                    .find_map(|item| match item.playable() {
                        Some(PlayableItem::Track(track)) if track.uri == uri => Some(track.clone()),
                        _ => None,
                    })
            })
        } else if let Some(aid) = context_uri.strip_prefix("spotify:album:") {
            let mut track = self.album_pages.get(aid).and_then(|page| {
                page.tracks
                    .items
                    .iter()
                    .find(|track| track.uri == uri)
                    .cloned()
            });
            // An album's track list leaves out each song's album. Give it
            // this one, so the player bar links the title to it.
            if let Some(track) = track.as_mut()
                && track.album.is_none()
            {
                track.album = self.context_album(context_uri);
            }
            track
        } else if context_uri.ends_with(":collection") {
            self.library
                .liked
                .loaded()
                .find(|item| item.track.uri == uri)
                .map(|item| item.track.clone())
        } else {
            None
        };
        if let Some(track) = found {
            self.remember_track_recording(&track);
            self.track_cache.insert(id.to_owned(), track);
            self.track_used.insert(id.to_owned(), Instant::now());
        }
    }

    /// The album an album context plays, without its track list: the loaded
    /// album, or its ID and URI while the page is still loading.
    pub(super) fn context_album(&self, context_uri: &str) -> Option<Album> {
        let aid = context_uri.strip_prefix("spotify:album:")?;
        let mut album = self
            .album_pages
            .get(aid)
            .and_then(|page| page.album.get().cloned())
            .unwrap_or_else(|| Album {
                id: aid.to_owned(),
                uri: context_uri.to_owned(),
                ..Album::default()
            });
        album.tracks = None;
        Some(album)
    }

    /// Older playlist caches predate recording identities. Once the current
    /// track supplies an ISRC, refresh only plausible aliases so Spotify can
    /// confirm which market-specific URI is the same recording.
    pub(super) fn request_recording_candidates(&mut self, track: &Track) {
        if track.recording_key().is_none() {
            return;
        }
        let mut candidates = HashSet::new();
        for page in self.playlist_pages.values() {
            for item in &page.items.items {
                let Some(PlayableItem::Track(candidate)) = item.playable() else {
                    continue;
                };
                if same_recording_hint(track, candidate)
                    && let Some(id) = candidate.id.as_ref()
                    && self
                        .track_cache
                        .get(id)
                        .is_none_or(|known| known.recording_key().is_none())
                {
                    candidates.insert(id.clone());
                }
            }
        }
        let ids: Vec<String> = candidates
            .into_iter()
            .filter(|id| self.track_requests.insert(id.clone()))
            .collect();
        if !ids.is_empty() {
            self.backend.api(ApiRequest::Tracks { ids });
        }
    }

    /// Play what was playing when the app last closed. `false` when
    /// nothing is known to resume.
    pub(super) fn resume_last(&mut self) -> bool {
        let Some(track) = self.resume_track.clone() else {
            return false;
        };
        let mut request = match self.resume_context.clone() {
            Some(context) => PlayRequest::context(context).starting_at_uri(track),
            None => PlayRequest::tracks(vec![track]),
        };
        request.position_ms = self.resume_position_ms;
        self.play_resumed(request);
        true
    }

    /// Plays a song at its old place, watching that its context can start it.
    pub(super) fn play_resumed(&mut self, request: PlayRequest) {
        let expected = request
            .context_uri
            .as_ref()
            .and(request.offset_uri.clone())
            .map(|uri| (uri, request.position_ms));
        self.play_request(request, false);
        self.resume_load = expected;
    }

    /// Plays the song in Spotify's last state from where it stopped.
    pub(super) fn resume_snapshot(&mut self) -> bool {
        let Some(remote) = self.remote_fresh() else {
            return false;
        };
        let Some(uri) = remote
            .state
            .item
            .as_ref()
            .map(|item| item.uri().to_string())
        else {
            return false;
        };
        let position = remote.state.progress_ms.unwrap_or(0);
        // Spotify's last state can lose the context of the song this
        // computer remembers playing from one.
        let context = remote
            .state
            .context
            .as_ref()
            .map(|context| context.uri.clone())
            .filter(|context| !context.is_empty())
            .or_else(|| {
                self.resume_context
                    .clone()
                    .filter(|_| self.resume_track.as_ref() == Some(&uri))
            });
        let mut request = match context {
            Some(context) => PlayRequest::context(context).starting_at_uri(uri),
            None => PlayRequest::tracks(vec![uri]),
        };
        request.position_ms = position;
        self.play_resumed(request);
        true
    }

    /// The step an earlier Previous on this computer shows ahead of the
    /// engine, while it still does.
    pub(super) fn previewed_step(&self) -> Option<usize> {
        let step = self.previous_step?;
        let shown = &self.intent_track.as_ref()?.uri;
        (self.local_history.previous.get(step) == Some(shown)).then_some(step)
    }

    /// Only preview a step the engine's own history can account for.
    /// After three seconds Previous restarts the current song.
    pub(super) fn local_previous(&self) -> Option<usize> {
        if self.target() != Target::Local || self.local.position_now() >= RESTART_BEFORE_PREVIOUS {
            return None;
        }
        if let Some(step) = self.previewed_step() {
            return step.checked_sub(1);
        }
        let history = &self.local_history;
        if self.current_track_uri()? != history.track {
            return None;
        }
        history.previous.len().checked_sub(1)
    }

    /// Whether the song shown is one an earlier Previous on this computer
    /// stepped back to, whether or not the engine has reached it.
    pub(super) fn previewing_local_previous(&self) -> bool {
        self.target() == Target::Local
            && (self.previewed_step().is_some()
                || self.previous_step.is_some()
                    && self
                        .intent_track
                        .as_ref()
                        .is_some_and(|intent| intent.uri == self.local_history.track))
    }
}

#[cfg(test)]
mod tests;
