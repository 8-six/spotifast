//! The sidebar's playlists and folders, and the lists read from the account cache.

use super::*;

/// How long a playlist list Spotify turned away waits before it is asked
/// for again.
pub(super) const PLAYLISTS_RETRY: Duration = Duration::from_secs(60);

/// How often coming back to the window reads the playlist tree again.
pub(super) const ROOTLIST_REFRESH: Duration = Duration::from_secs(5);

pub(super) fn increase_playlist_total(playlist: &mut Playlist, added: u32) {
    if let Some(items) = &mut playlist.items_count {
        items.total = items.total.saturating_add(added);
    } else if let Some(tracks) = &mut playlist.tracks {
        tracks.total = tracks.total.saturating_add(added);
    } else {
        playlist.items_count = Some(TrackCount { total: added });
    }
}

/// A list read before the playback session is up may come from a personal
/// app, which cannot see Spotify's own playlists. The ones shown keep their
/// places until the session's list, which can, replaces it (#1500).
pub(super) fn keep_spotify_playlists(shown: &[Playlist], incoming: &mut Vec<Playlist>) {
    for (index, playlist) in shown.iter().enumerate() {
        if playlist.owner.id.as_deref() == Some("spotify")
            && !incoming.iter().any(|listed| listed.uri == playlist.uri)
        {
            incoming.insert(index.min(incoming.len()), playlist.clone());
        }
    }
}

impl App {
    /// The library list's entry for a playlist, when it holds one.
    /// Fills library playlists the Web API listed blank from the headers
    /// the streaming session read, and asks it once about the rest.
    pub(super) fn fill_blank_playlists(&mut self) {
        let Some(playlists) = self.library.playlists.get_mut() else {
            return;
        };
        let mut unread = Vec::new();
        for playlist in playlists
            .iter_mut()
            .filter(|playlist| playlist.name.is_empty() && !playlist.id.is_empty())
        {
            match self.playlist_headers.get(&playlist.id) {
                Some(header) => playlist.fill_blank_from(header),
                None => {
                    if self.playlist_headers_requested.insert(playlist.id.clone()) {
                        unread.push(playlist.id.clone());
                    }
                }
            }
        }
        if !unread.is_empty() {
            self.backend.send(Command::PlaylistHeaders(unread));
        }
    }

    /// Whether the playlist list still waits for an answer, or failed to
    /// get one and is to be asked again.
    pub(super) fn playlists_unsettled(&self) -> bool {
        self.library.playlists.needs_load()
            || self.library.playlists_retry_at.is_some()
            || self.library.playlists_loading_since.is_some()
    }

    /// Local playback's session reads the whole library without the shared
    /// app's quota. When it comes up while the list still waits on the Web
    /// API, perhaps behind a rate limit, or failed there, the list is read
    /// again through it (#698, #816). So is a list read before it: a
    /// personal app lists only part of the library (#1500).
    pub(super) fn reread_playlists_over_session(&mut self) {
        if self.is_connected()
            && (self.playlists_unsettled() || !self.library.playlists_over_session)
        {
            self.load_playlists();
        }
    }

    /// A playlist page asked for before the playback session was up was
    /// read by the Web API, and a personal app cannot read Spotify's own
    /// playlists, such as Discover Weekly. Once the session is ready, the
    /// part that failed is asked for again over it, once. What was read, or
    /// is still on its way, is left alone (#1643).
    pub(super) fn retry_playlist_over_session(&mut self, id: &str) {
        if !self.local_ready || !self.network_reachable {
            return;
        }
        let Some(page) = self.playlist_pages.get_mut(id) else {
            return;
        };
        if page.pending_writes > 0 {
            // The header is read again when the write is done.
            return;
        }
        if page.header_without_session && matches!(page.playlist, Loadable::Failed(_)) {
            page.header_without_session = false;
            page.playlist = Loadable::Loading;
            self.backend.api(ApiRequest::Playlist {
                id: id.to_owned(),
                generation: page.generation,
            });
        }
        if page.items.error.is_some()
            && let Some(offset) = page.items_without_session.take()
        {
            if page.optimistic_snapshot.is_some() {
                // The write is confirmed before any rows are asked for.
                self.retry_window(Page::Playlist(id.to_owned()));
                return;
            }
            // The rows that failed, which after Refresh are the first ones
            // and not those after the rows still shown.
            page.items.error = None;
            page.items.loading = true;
            self.backend.api(ApiRequest::PlaylistItems {
                id: id.to_owned(),
                offset,
                generation: page.generation,
                bulk: false,
            });
        }
    }

    pub(super) fn retry_playlists_over_session(&mut self) {
        let playlists: Vec<_> = self.playlist_pages.keys().cloned().collect();
        for id in playlists {
            self.retry_playlist_over_session(&id);
        }
    }

    // ---- loading ---------------------------------------------------------------

    pub(super) fn read_rootlist(&mut self) {
        self.rootlist_wanted = false;
        self.rootlist_read_at = Some(Instant::now());
        self.backend.send(Command::Rootlist);
    }

    /// Reads the playlists from the top. A list already shown stays until
    /// the new one is whole. A load already on its way is replaced, not
    /// joined: whatever asked again did so after something changed.
    pub(super) fn load_playlists(&mut self) {
        // Nothing is asked for offline: the list loads once the network is
        // back.
        if !self.network_reachable {
            self.library.playlists_retry_at = Some(Instant::now());
            return;
        }
        let library = &mut self.library;
        library.playlists_over_session = self.local_ready;
        if library.playlists.get().is_some() {
            library.playlists_incoming = Some(Vec::new());
        } else {
            library.playlists = Loadable::Loading;
            library.playlists_incoming = None;
            library.playlists_whole = false;
        }
        library.playlists_next = None;
        library.playlists_asked = None;
        library.playlists_retry_at = None;
        library.playlists_loading_since = Some(Instant::now());
        library.playlists_generation += 1;
        self.backend.api(ApiRequest::MyPlaylists {
            offset: 0,
            generation: library.playlists_generation,
        });
    }

    /// Records a playlist created or removed here, replacing an earlier
    /// change to the same playlist.
    pub(super) fn edit_playlists(&mut self, edit: PlaylistEdit) {
        let edits = &mut self.library.playlists_edits;
        edits.retain(|earlier| earlier.uri != edit.uri);
        edits.push(edit);
        self.apply_playlist_edits();
    }

    /// Marks a removal as confirmed by Spotify: only a load asked for from
    /// now on can show it. A failed one is forgotten, so the next list
    /// shows the playlist again.
    pub(super) fn settle_playlist_edit(&mut self, uri: &str, confirmed: bool) {
        let settled_by = self.library.playlists_generation + 1;
        let edits = &mut self.library.playlists_edits;
        if confirmed {
            if let Some(edit) = edits.iter_mut().find(|edit| edit.uri == uri) {
                edit.settled_by = Some(settled_by);
            }
        } else {
            edits.retain(|edit| edit.uri != uri);
        }
    }

    pub(super) fn apply_playlist_edits(&mut self) {
        let library = &mut self.library;
        let Some(playlists) = library.playlists.get_mut() else {
            return;
        };
        for edit in &library.playlists_edits {
            match &edit.added {
                Some(playlist) => {
                    if !playlists.iter().any(|listed| listed.uri == edit.uri) {
                        playlists.insert(0, playlist.clone());
                    }
                }
                None => playlists.retain(|listed| listed.uri != edit.uri),
            }
        }
    }

    /// Takes what a whole list says about each listed playlist.
    pub(super) fn note_listed_playlists(&mut self) {
        let Some(playlists) = self.library.playlists.get() else {
            return;
        };
        for listed in playlists {
            self.saved.insert(listed.uri.clone(), true);
            // A header read over the streaming session lacks what the list
            // carries; pages that arrived before the list take it now.
            if let Some(playlist) = self
                .playlist_pages
                .get_mut(&listed.id)
                .and_then(|page| page.playlist.get_mut())
            {
                playlist.fill_from(listed);
            }
        }
    }

    /// Saves the shown list for the next start, once it holds nothing
    /// Spotify has yet to confirm.
    pub(super) fn store_library_cache(&mut self) {
        if self.library.playlists_loading_since.is_some()
            || !self.library.playlists_whole
            || self
                .library
                .playlists_edits
                .iter()
                .any(|edit| edit.settled_by.is_none())
        {
            return;
        }
        if let (Some(account), Some(playlists)) = (self.user_id(), self.library.playlists.get()) {
            self.backend.send(Command::StoreLibraryCache(
                crate::account_cache::Cache::new(account.to_owned(), playlists.clone()),
            ));
        }
    }

    /// Asks for the verified account's cached library, replacing any read
    /// still on its way.
    pub(super) fn request_account_caches(&mut self) {
        self.load_generation = self.load_generation.wrapping_add(1);
        self.account_caches_generation = self.load_generation;
        self.backend.send(Command::LoadAccountCaches {
            generation: self.account_caches_generation,
            account: None,
        });
    }

    /// Shows the verified account's last playlist list and Home shelves
    /// while they are read again. What Spotify already answered with wins.
    pub(super) fn receive_account_caches(
        &mut self,
        account: &str,
        generation: u64,
        playlists: Option<Vec<Playlist>>,
        home: Option<HomeSnapshot>,
    ) {
        let previewed = self.user.is_none() && self.preview_account.as_deref() == Some(account);
        if (self.user_id() != Some(account) && !previewed)
            || generation != self.account_caches_generation
        {
            return;
        }
        if let Some(cached) = home {
            self.restore_home(cached);
        }
        if let Some(mut playlists) = playlists
            && self.library.playlists.get().is_none()
        {
            for playlist in &mut playlists {
                self.reconcile_playlist_cover(&playlist.id, &mut playlist.images);
            }
            self.library.playlists = Loadable::Loaded(playlists);
            self.library.playlists_whole = true;
            self.fill_blank_playlists();
            if self.library.playlists_loading_since.is_some() {
                // The load on its way, still before its first page, now
                // refreshes the restored list.
                self.library.playlists_incoming = Some(Vec::new());
            }
            self.apply_playlist_edits();
            self.note_listed_playlists();
        }
        if previewed {
            // The page on screen may have waited for the list its header
            // comes from.
            self.restore_previewed(&self.page().clone());
        }
    }
}

#[cfg(test)]
mod tests;
