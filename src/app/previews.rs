//! Previewing a song without moving what plays.

use super::*;

impl App {
    /// Shows the last confirmed account's sidebar, library and Home from
    /// disk while the stored sign-in is checked, rather than a sign-in
    /// screen that waits on the network. Spotify's answer replaces them.
    pub(super) fn start_preview(&mut self, account: String) {
        if let Some(cached) = &self.rootlist_cache
            && cached.account_id == account
        {
            self.rootlist = cached.entries.clone();
        }
        self.load_generation = self.load_generation.wrapping_add(1);
        self.account_caches_generation = self.load_generation;
        self.preview_account = Some(account.clone());
        // Read here, not on the backend, so the first frame has them: a few
        // milliseconds for a large library.
        let playlists =
            crate::account_cache::read_blocking(&self.dirs.library_cache_file(&account), &account);
        let home =
            crate::account_cache::read_blocking(&self.dirs.home_cache_file(&account), &account);
        self.receive_account_caches(&account, self.account_caches_generation, playlists, home);
        // A page that opens on the songs is read now, beside the lists.
        self.restore_previewed(&self.page().clone());
    }

    /// The account whose disk caches to read: the verified one, or the one
    /// being previewed.
    pub(super) fn cache_account(&self) -> Option<&str> {
        self.user_id().or_else(|| {
            self.previewing()
                .then_some(self.preview_account.as_deref())
                .flatten()
        })
    }

    /// Before Spotify has confirmed the account, a page shows what the disk
    /// holds for it and asks the network for nothing.
    pub(super) fn restore_previewed(&mut self, page: &Page) {
        match page {
            Page::LikedSongs => self.ensure_liked_songs(),
            Page::Playlist(id) => {
                if self
                    .playlist_pages
                    .get(id)
                    .is_none_or(|p| p.generation == 0)
                {
                    self.load_generation += 1;
                    self.playlist_pages
                        .entry(id.clone())
                        .or_default()
                        .generation = self.load_generation;
                }
                let account = self.preview_account.clone();
                let page = self.playlist_pages.entry(id.clone()).or_default();
                let generation = page.generation;
                // The rows were read before the list their header comes from.
                if let Some((snapshot, total)) = page
                    .pending_cache
                    .as_ref()
                    .map(|cache| (cache.snapshot.clone(), cache.total))
                {
                    self.head_previewed_playlist(id, &snapshot, total);
                    self.try_adopt_playlist_cache(id);
                    return;
                }
                if !page.cache_checked && page.cache_requested != Some(generation) {
                    page.cache_requested = Some(generation);
                    self.backend.send(Command::LoadPlaylistCache {
                        id: id.clone(),
                        generation,
                        account,
                    });
                }
            }
            _ => {}
        }
    }

    /// Heads a previewed playlist from the library list on disk, at the
    /// snapshot its rows were saved at, so the rows can be shown.
    pub(super) fn head_previewed_playlist(&mut self, id: &str, snapshot: &str, total: u32) {
        let Some(mut header) = self.known_playlist(id).cloned() else {
            return;
        };
        header.snapshot_id = Some(snapshot.to_owned());
        header.items_count = Some(crate::api::models::TrackCount { total });
        if let Some(page) = self.playlist_pages.get_mut(id)
            && page.playlist.needs_load()
        {
            page.playlist = Loadable::Loaded(header);
            page.previewed = true;
        }
    }

    /// Spotify has confirmed the previewed account: reads what the previewed
    /// rows could not ask for, and the headers again, so a playlist changed
    /// meanwhile is reloaded.
    pub(super) fn confirm_previewed_pages(&mut self) {
        let previewed: Vec<String> = self
            .playlist_pages
            .iter_mut()
            .filter_map(|(id, page)| std::mem::take(&mut page.previewed).then(|| id.clone()))
            .collect();
        for id in previewed {
            let Some(page) = self.playlist_pages.get_mut(&id) else {
                continue;
            };
            let mut uris = Vec::new();
            let mut adders = Vec::new();
            for item in &page.items.items {
                uris.extend(item.playable().map(|item| item.uri().to_string()));
                adders.extend(item.added_by.as_ref().and_then(|user| user.id.clone()));
            }
            adders.retain(|id| !id.is_empty());
            page.header_checked_at = Some(Instant::now());
            page.header_check = true;
            page.header_without_session = !self.local_ready;
            let generation = page.generation;
            self.backend.api(ApiRequest::Playlist {
                id: id.clone(),
                generation,
            });
            self.request_contains(uris);
            self.request_user_names(adders);
            self.sample_playlist_tail(&id);
            let page = Page::Playlist(id);
            if self.table_sorts.contains_key(&page) {
                self.load_more(page);
            }
        }
        // Liked Songs shown from disk are refreshed now.
        if self.liked_songs.cache_checked {
            self.ensure_liked_songs();
        }
    }

    /// Drops what the preview showed, when the sign-in it waited on did
    /// not bring back the same account.
    pub(super) fn end_preview(&mut self) -> bool {
        let shown = self.preview_account.take().is_some() && self.user.is_none();
        if shown {
            self.rootlist.clear();
            self.reset_data();
        }
        shown
    }

    /// Whether the main window shows the last account's cached library
    /// while its sign-in is checked.
    pub fn previewing(&self) -> bool {
        self.preview_account.is_some()
            && self.user.is_none()
            && matches!(
                self.auth,
                AuthStatus::Starting | AuthStatus::Connecting | AuthStatus::Connected { .. }
            )
    }
}

#[cfg(test)]
mod tests;
