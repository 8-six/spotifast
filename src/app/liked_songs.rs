//! Liked Songs: its cache, paging and changes.

use super::*;

impl App {
    pub(super) fn ensure_liked_songs(&mut self) {
        if self.liked_songs.cache_loading || self.liked_songs.refreshing() {
            return;
        }
        if !self.liked_songs.cache_checked {
            if self.cache_account().is_none() {
                return;
            }
            self.load_generation = self.load_generation.wrapping_add(1);
            self.liked_songs.generation = self.load_generation;
            self.liked_songs.cache_loading = true;
            self.library.liked.loading = true;
            self.backend.send(Command::LoadLikedSongsCache {
                generation: self.load_generation,
                account: self.preview_account.clone(),
            });
        } else if self.previewing() {
            // The network waits for Spotify to confirm the account.
        } else if !self.liked_songs.fresh(jiff::Timestamp::now().as_second())
            && self.library.liked.error.is_none()
            && self.network_reachable
        {
            self.refresh_liked_songs();
        }
    }

    pub(super) fn receive_liked_cache(
        &mut self,
        account: &str,
        generation: u64,
        cache: Option<crate::liked::Cache>,
    ) {
        if self.cache_account() != Some(account)
            || self.liked_songs.generation != generation
            || self.liked_songs.cache_checked
        {
            return;
        }
        self.liked_songs.cache_loading = false;
        self.liked_songs.cache_checked = true;
        if let Some(cache) = cache.filter(|cache| cache.valid_for(account)) {
            self.liked_songs.restore(cache);
        }
        self.sync_liked_songs();
        for item in &self.library.liked.items {
            let uri = &item.track.uri;
            if !self.saved_writes.contains_key(uri) && self.liked_songs.intent(uri).is_none() {
                self.saved.insert(uri.clone(), true);
                if let Some(key) = item.track.recording_key() {
                    link_recording(
                        &mut self.track_recordings,
                        &mut self.recording_uris,
                        uri.clone(),
                        key.clone(),
                    );
                    self.saved_recordings.insert(key);
                }
            }
        }
        if self.previewing() {
            return;
        }
        if (!self.liked_songs.fresh(jiff::Timestamp::now().as_second())
            || self.liked_songs.has_confirmed_changes())
            && self.network_reachable
        {
            self.refresh_liked_songs();
        } else if (self.table_sorts.contains_key(&Page::LikedSongs)
            || matches!(self.page(), Page::Artist(_) | Page::ArtistLikedSongs(_)))
            && self.network_reachable
        {
            self.load_more(Page::LikedSongs);
        }
        self.replay_liked_play();
    }

    pub(super) fn refresh_liked_songs(&mut self) {
        if !self.liked_songs.cache_checked {
            self.ensure_liked_songs();
            return;
        }
        self.load_generation = self.load_generation.wrapping_add(1);
        self.liked_songs.start_refresh(self.load_generation);
        self.library.liked.error = None;
        self.library.liked.loading = true;
        self.load_more(Page::LikedSongs);
    }

    /// Whether the Liked Songs row at `position` has to be read from Spotify.
    pub(crate) fn wants_liked_row(&self, position: u32) -> bool {
        self.liked_songs.wants_row(position)
    }

    /// Whether Liked Songs at `revision` is the rows shown now but for pages
    /// appended to its items.
    pub(crate) fn liked_view_extends(&self, revision: u64) -> bool {
        self.liked_songs.view_extends(&self.library.liked, revision)
    }

    /// Number of loaded Liked Songs crediting `artist_id` (any credited artist).
    /// Cached per `library.liked.revision` so redraws stay O(1).
    pub fn liked_song_count_for_artist(&mut self, artist_id: &str) -> usize {
        if self.liked_artist_counts_rev != self.library.liked.revision {
            self.liked_artist_counts.clear();
            for item in &self.library.liked.items {
                for (index, artist) in item.track.artists.iter().enumerate() {
                    if let Some(id) = artist.id.as_deref().filter(|id| !id.is_empty())
                        && !item.track.artists[..index]
                            .iter()
                            .any(|prev| prev.id.as_deref() == Some(id))
                    {
                        *self.liked_artist_counts.entry(id.to_string()).or_insert(0) += 1;
                    }
                }
            }
            self.liked_artist_counts_rev = self.library.liked.revision;
        }
        self.liked_artist_counts
            .get(artist_id)
            .copied()
            .unwrap_or(0)
    }

    pub(super) fn sync_liked_songs(&mut self) {
        self.liked_songs.sync_view(&mut self.library.liked);
        for (uri, saved) in self.liked_songs.intents() {
            self.set_saved_state(uri, saved);
        }
    }

    pub(super) fn checkpoint_liked_songs(&mut self, force: bool) {
        if let Some(account) = self.user_id().map(str::to_owned)
            && let Some(cache) = self.liked_songs.checkpoint(account, force)
        {
            self.backend.send(Command::StoreLikedSongsCache(cache));
        }
    }

    pub(super) fn change_liked_song(&mut self, uri: &str, saved: bool) -> bool {
        let Some(id) = uri.strip_prefix("spotify:track:") else {
            return false;
        };
        self.liked_songs.seed(&self.library.liked);
        let track = self
            .track_cache
            .get(id)
            .cloned()
            .or_else(|| {
                self.library
                    .liked
                    .loaded()
                    .find(|item| item.track.uri == uri)
                    .map(|item| item.track.clone())
            })
            .or_else(|| {
                self.now_playing_item().and_then(|item| match item {
                    PlayableItem::Track(track) if track.uri == uri => Some(track),
                    _ => None,
                })
            })
            .or_else(|| {
                self.table_rows.values().find_map(|table| {
                    table.items.iter().find_map(|(item, _, _)| match item {
                        PlayableItem::Track(track) if track.uri == uri => Some(track.clone()),
                        _ => None,
                    })
                })
            })
            .or_else(|| {
                self.home
                    .top_tracks
                    .get()
                    .and_then(|tracks| tracks.iter().find(|track| track.uri == uri).cloned())
            })
            .or_else(|| {
                self.search
                    .results
                    .get()
                    .and_then(|results| results.tracks.as_ref())
                    .and_then(|tracks| tracks.items.iter().find(|track| track.uri == uri).cloned())
            })
            .or_else(|| {
                self.artist_pages.values().find_map(|page| {
                    page.top_tracks
                        .get()
                        .and_then(|tracks| tracks.iter().find(|track| track.uri == uri).cloned())
                })
            });
        let missing = track.is_none();
        let track = track.unwrap_or_else(|| Track {
            uri: uri.to_string(),
            id: Some(id.to_string()),
            name: gettext(self.locale, "Loading…").into_owned(),
            ..Default::default()
        });
        self.liked_songs.change(uri.to_string(), saved, track);
        if saved && missing && self.track_requests.insert(id.to_string()) {
            self.backend.api(ApiRequest::Track { id: id.to_string() });
        }
        true
    }
}

#[cfg(test)]
mod tests;
