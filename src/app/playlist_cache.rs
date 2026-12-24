//! The on-disk cache of long playlists.

use super::*;

impl App {
    /// A playlist's disk cache has been read. Whether or not the page
    /// still matches it, what the Web API said about each song's
    /// availability holds, for rows already shown and rows to come.
    pub(super) fn receive_playlist_cache(
        &mut self,
        account_id: &str,
        id: &str,
        generation: u64,
        mut cache: Option<PlaylistCache>,
    ) {
        if self.cache_account() != Some(account_id) {
            return;
        }
        if self.previewing()
            && let Some(cache) = &cache
        {
            self.head_previewed_playlist(id, &cache.snapshot, cache.total);
        }
        if let Some(page) = self.playlist_pages.get_mut(id) {
            if page.generation != generation {
                return;
            }
            page.cache_checked = true;
            if let Some(cache) = &mut cache {
                for (uri, playable) in known_availability(&cache.items) {
                    self.playlist_availability
                        .entry(uri.to_string())
                        .or_insert(playable);
                }
                // A cache may arrive after a fresh answer from another page.
                // Correct its flags before this prefix can be adopted.
                for row in &mut cache.items {
                    if let Some(PlayableItem::Track(track)) = row.item.as_mut()
                        && let Some(playable) = self.playlist_availability.get(&track.uri)
                    {
                        if track.is_playable != Some(*playable) {
                            cache.appendable = false;
                        }
                        track.is_playable = Some(*playable);
                    }
                }
                if fill_availability(&self.playlist_availability, &mut page.items.items) {
                    page.items.revision = page.items.revision.wrapping_add(1);
                    page.cache_append_valid = false;
                }
            }
            page.pending_cache = cache;
        }
        self.try_adopt_playlist_cache(id);
        if !self.previewing() {
            self.checkpoint_playlist_cache(id);
        }
    }

    pub(super) fn receive_playlist_cache_stored(
        &mut self,
        account_id: &str,
        id: &str,
        generation: u64,
        snapshot: &str,
        success: bool,
    ) {
        self.playlist_cache_write_in_flight = false;
        let same_account = self.user_id() == Some(account_id);
        let should_check_again = same_account
            && self.playlist_pages.get_mut(id).is_some_and(|page| {
                let Some(pending) = page.cache_write_pending.take() else {
                    return false;
                };
                if pending.generation != generation || pending.snapshot != snapshot {
                    page.cache_write_pending = Some(pending);
                    return false;
                }
                let current = page.generation == generation
                    && page.items_generation == generation
                    && page.pending_writes == 0
                    && page
                        .playlist
                        .get()
                        .and_then(|playlist| playlist.snapshot_id.as_deref())
                        == Some(snapshot);
                if !current {
                    page.cache_append_valid = false;
                    return true;
                }
                if success && page.cache_append_valid {
                    page.cache_saved_through = Some(pending.through);
                    page.cache_saved_rows = pending.rows;
                    page.cache_saved_total = Some(pending.total);
                } else if !success {
                    page.cache_append_valid = false;
                }
                success || !pending.replacing
            });
        if should_check_again {
            self.checkpoint_playlist_cache(id);
        }
        if !self.playlist_cache_write_in_flight {
            let waiting: Vec<_> = self
                .playlist_pages
                .keys()
                .filter(|waiting| !same_account || waiting.as_str() != id)
                .cloned()
                .collect();
            for waiting in waiting {
                self.checkpoint_playlist_cache(&waiting);
                if self.playlist_cache_write_in_flight {
                    break;
                }
            }
        }
    }

    /// Adopt a playlist's cached prefix once Spotify confirms its snapshot.
    pub(super) fn try_adopt_playlist_cache(&mut self, id: &str) {
        let mut uris = Vec::new();
        let mut adders: Vec<String> = Vec::new();
        let mut tracks = Vec::new();
        if let Some(page) = self.playlist_pages.get_mut(id) {
            if page.pending_writes > 0 {
                return;
            }
            let Some(snapshot_now) = page
                .playlist
                .get()
                .and_then(|playlist| playlist.snapshot_id.clone())
            else {
                return;
            };
            let confirmed_total = page.playlist.get().and_then(|playlist| {
                playlist
                    .items_count
                    .as_ref()
                    .or(playlist.tracks.as_ref())
                    .map(|count| count.total)
            });
            match &page.pending_cache {
                Some(cache)
                    if cache.snapshot == snapshot_now
                        && confirmed_total.is_none_or(|total| cache.total == total) => {}
                Some(_) => {
                    // A revision alone cannot validate an inconsistent cache.
                    // Let the live item request establish the rows and order.
                    page.pending_cache = None;
                    return;
                }
                None => return,
            }
            let Some(cache) = page.pending_cache.take() else {
                return;
            };
            let cached_through = cache.next_offset.unwrap_or(cache.total);
            let cached_rows = cache.items.len();
            let cached_total = cache.total;
            let cache_appendable = cache.appendable;
            let loaded_through = if page.items.base_offset == 0 {
                page.items.items.len() as u32
            } else {
                page.items
                    .windows
                    .get(&0)
                    .map_or(0, |items| items.len() as u32)
            };
            if loaded_through >= cached_through {
                page.cache_saved_through = Some(cached_through);
                page.cache_saved_rows = cached_rows;
                page.cache_saved_total = Some(cached_total);
                page.cache_append_valid = false;
                page.pending_cache = None;
                return;
            }
            uris = cache
                .items
                .iter()
                .filter_map(|item| item.playable())
                .map(|item| item.uri().to_string())
                .collect();
            tracks = cache
                .items
                .iter()
                .filter_map(|item| match item.playable() {
                    Some(PlayableItem::Track(track)) => Some(track.clone()),
                    _ => None,
                })
                .collect();
            adders = cache
                .items
                .iter()
                .filter_map(|item| item.added_by.as_ref()?.id.clone())
                .filter(|id| !id.is_empty())
                .collect();
            page.contributors.extend(adders.iter().cloned());
            page.items
                .adopt_cached_prefix(cache.items, cache.total, cache.next_offset);
            page.items_generation = page.generation;
            page.cache_saved_through = Some(cached_through);
            page.cache_saved_rows = cached_rows;
            page.cache_saved_total = Some(cached_total);
            page.cache_append_valid = cache_appendable;
            page.cache_restored_through = Some(cached_through);
        }
        for track in &tracks {
            self.remember_track_recording(track);
        }
        if self.previewing() {
            // Asked once Spotify confirms the account
            // (`confirm_previewed_pages`).
            return;
        }
        self.request_contains(uris);
        self.request_user_names(adders);
        self.sample_playlist_tail(id);
        if self
            .table_sorts
            .contains_key(&Page::Playlist(id.to_string()))
        {
            self.load_more(Page::Playlist(id.to_string()));
        }
    }

    /// Read the final page once for collaborators when the loaded rows do not
    /// already include it. This also runs after a disk cache wins startup.
    pub(super) fn sample_playlist_tail(&mut self, id: &str) {
        let request = self.playlist_pages.get_mut(id).and_then(|page| {
            if page.tail_checked || !page.items.loaded_once {
                return None;
            }
            page.tail_checked = true;
            let loaded_end = page
                .items
                .base_offset
                .saturating_add(page.items.items.len().try_into().unwrap_or(u32::MAX));
            let total = page.items.total.filter(|total| *total > loaded_end)?;
            Some(ApiRequest::PlaylistSample {
                id: id.to_string(),
                offset: total.saturating_sub(PLAYLIST_PAGE_SIZE),
                generation: page.generation,
            })
        });
        if let Some(request) = request {
            self.backend.api(request);
        }
    }

    /// Save the first page, every ten pages after that, and the completed list.
    /// Only rows added since the confirmed checkpoint are copied on appends.
    pub(super) fn checkpoint_playlist_cache(&mut self, id: &str) {
        const CHECKPOINT_ITEMS: u32 = PLAYLIST_PAGE_SIZE * 10;

        if self.playlist_cache_write_in_flight {
            return;
        }
        let command = self.playlist_pages.get_mut(id).and_then(|page| {
            let snapshot = page
                .playlist
                .get()
                .and_then(|playlist| playlist.snapshot_id.clone())?;
            if !page.items.loaded_once
                || page.items.items.is_empty()
                || page.items.base_offset != 0
                || page.items_generation != page.generation
                || page.pending_writes > 0
                || page.cache_write_pending.is_some()
            {
                return None;
            }
            if !page.cache_checked {
                return None;
            }
            let total = page.items.total?;
            let next_offset = page.items.next_offset;
            let through = next_offset.unwrap_or(total);
            let previous = page.cache_saved_through.unwrap_or(0);
            let complete = next_offset.is_none();
            let row_count = page.items.items.len();
            if page.cache_append_valid
                && page.cache_saved_through == Some(through)
                && page.cache_saved_rows == row_count
                && page.cache_saved_total == Some(total)
            {
                return None;
            }
            if previous > 0 && through.saturating_sub(previous) < CHECKPOINT_ITEMS && !complete {
                return None;
            }
            let replacing = !page.cache_append_valid
                || page.cache_saved_through.is_none()
                || page.cache_saved_total != Some(total)
                || page.cache_saved_rows > row_count;
            let rows = if replacing {
                PlaylistCacheRows::Replace(page.items.items.clone())
            } else {
                PlaylistCacheRows::Append {
                    previous_rows: page.cache_saved_rows,
                    previous_offset: previous,
                    items: page.items.items[page.cache_saved_rows..].to_vec(),
                }
            };
            page.cache_write_pending = Some(PlaylistCachePending {
                generation: page.generation,
                snapshot: snapshot.clone(),
                through,
                rows: row_count,
                total,
                replacing,
            });
            if replacing {
                page.cache_append_valid = true;
            }
            Some(Command::StorePlaylistCache {
                id: id.to_string(),
                generation: page.generation,
                snapshot,
                rows,
                total,
                next_offset,
            })
        });
        if let Some(command) = command {
            self.playlist_cache_write_in_flight = true;
            self.backend.send(command);
        }
    }
}

#[cfg(test)]
mod tests;
