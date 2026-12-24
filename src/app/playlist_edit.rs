//! Changing playlists: adding, pasting and removing songs, and their details.

use super::*;

/// What saving the edit dialog sends: only the details that changed.
pub(super) struct PlaylistDetailChanges {
    pub(super) name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) public: Option<bool>,
    pub(super) collaborative: Option<bool>,
    /// The description was cleared, which Spotify doesn't allow.
    pub(super) kept_description: bool,
}

/// Song links pasted into a playlist, in clipboard order, while some of
/// the songs are still being looked up.
pub(super) struct PendingPaste {
    pub(super) playlist_id: String,
    pub(super) playlist_name: String,
    pub(super) uris: Vec<String>,
    /// The songs known so far, by the pasted URI.
    pub(super) found: HashMap<String, PlayableItem>,
    /// Links Spotify had no song for, or that name an unknown episode.
    pub(super) missing: HashSet<String>,
}

impl PendingPaste {
    pub(super) fn settled(&self) -> bool {
        self.uris
            .iter()
            .all(|uri| self.found.contains_key(uri) || self.missing.contains(uri))
    }
}

impl App {
    /// Answer from the rows already held locally. A found duplicate is
    /// definitive even for a partial playlist; an empty answer is definitive
    /// only when the whole playlist is present.
    /// Whether a playlist holds the song at `uri`, as last read or edited.
    /// None when that is not known.
    pub(crate) fn playlist_holds(&self, id: &str, uri: &str) -> Option<bool> {
        (uri == self.song_playlists_uri)
            .then(|| self.song_playlists.get(id).copied().flatten())
            .flatten()
    }

    /// Looks for a song in the playlists not read in full, the one playing
    /// first, a bounded number at a time. The playback session answers
    /// without Web API quota; without it they stay unknown (#1583).
    pub(super) fn find_in_playlists(&mut self, uri: String) {
        // Spotify writes a local file's link in more ways than one.
        if !self.local_ready || self.offline || uri.starts_with(LOCAL_URI_PREFIX) {
            return;
        }
        if self.song_playlists_uri != uri {
            self.song_playlists.clear();
            self.song_playlists_uri.clone_from(&uri);
        }
        let playing = self.playing_context_uri();
        let mut unread: Vec<String> = self
            .editable_playlists()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| {
                !self.song_playlists.contains_key(id)
                    && self
                        .playlist_pages
                        .get(id)
                        .is_none_or(|page| !page.items.is_complete())
            })
            .collect();
        unread.sort_by_key(|id| {
            playing
                .as_deref()
                .and_then(|uri| uri.strip_prefix("spotify:playlist:"))
                != Some(id.as_str())
        });
        for id in unread.into_iter().take(SONG_PLAYLIST_READS) {
            self.song_playlists.insert(id.clone(), None);
            self.backend.api(ApiRequest::PlaylistHolds {
                id,
                uri: uri.clone(),
            });
        }
    }

    pub(crate) fn local_playlist_duplicates(
        &self,
        id: &str,
        items: &[PlayableItem],
    ) -> Option<Vec<String>> {
        let page = self.playlist_pages.get(id)?;
        let existing: HashSet<&str> = page
            .items
            .items
            .iter()
            .filter_map(PlaylistItem::playable)
            .map(PlayableItem::uri)
            .chain(page.local_additions.iter().map(String::as_str))
            .collect();
        let duplicates: Vec<String> = items
            .iter()
            .map(PlayableItem::uri)
            .filter(|uri| existing.contains(*uri))
            .map(str::to_string)
            .collect();
        if !duplicates.is_empty() || page.items.is_complete() {
            Some(duplicates)
        } else {
            None
        }
    }

    /// The rows to remove through Spotify's playlist service instead of the Web
    /// API: when the removal includes a song the loaded rows hold more than
    /// once (by URI, the Web API would remove every copy, #937) or a
    /// `spotify:local:` file (which the Web API rejects with "Invalid base62
    /// id", #1535).
    pub(super) fn session_rows_to_remove(
        &self,
        playlist_id: &str,
        uris: &[String],
        positions: &[u32],
    ) -> Option<Vec<crate::session_reads::RemovedRow>> {
        if uris.is_empty() {
            return None;
        }
        let has_local = uris.iter().any(|uri| uri.starts_with(LOCAL_URI_PREFIX));
        let items = self.playlist_pages.get(playlist_id).map(|page| &page.items);
        let holds = |row: &crate::api::models::PlaylistItem, uri: &str| {
            row.playable().is_some_and(|item| item.uri() == uri)
        };
        let exact_rows = items.and_then(|items| {
            if positions.is_empty() || positions.len() != uris.len() {
                return None;
            }
            uris.iter()
                .zip(positions)
                .map(|(uri, &position)| {
                    let local_index = position.checked_sub(items.base_offset)? as usize;
                    let row = items.items.get(local_index)?;
                    holds(row, uri).then(|| crate::session_reads::RemovedRow {
                        uri: uri.clone(),
                        position: Some(position),
                        copy: (items.base_offset == 0).then(|| {
                            items.items[..local_index]
                                .iter()
                                .filter(|row| {
                                    row.playable().is_some_and(|item| {
                                        crate::session_reads::same_playlist_uri(item.uri(), uri)
                                    })
                                })
                                .count() as u32
                        }),
                    })
                })
                .collect::<Option<Vec<_>>>()
        });
        if has_local {
            if let Some(rows) = exact_rows {
                return Some(rows);
            }
            if !positions.is_empty() && positions.len() == uris.len() {
                return Some(
                    uris.iter()
                        .zip(positions)
                        .map(|(uri, &position)| crate::session_reads::RemovedRow {
                            uri: uri.clone(),
                            position: Some(position),
                            copy: None,
                        })
                        .collect(),
                );
            }
            if positions.is_empty() {
                return Some(
                    uris.iter()
                        .map(|uri| crate::session_reads::RemovedRow {
                            uri: uri.clone(),
                            position: None,
                            copy: None,
                        })
                        .collect(),
                );
            }
            return None;
        }
        let items = items.filter(|items| items.base_offset == 0)?;
        let repeated = uris
            .iter()
            .any(|uri| items.items.iter().filter(|row| holds(row, uri)).count() > 1);
        if !repeated {
            return None;
        }
        exact_rows
    }

    /// Removes `rows` from the screen now and from Spotify through the
    /// session; the answer is the usual playlist change.
    pub(super) fn remove_playlist_rows(
        &mut self,
        playlist_id: String,
        mut rows: Vec<crate::session_reads::RemovedRow>,
    ) {
        let by_position = rows.iter().all(|row| row.position.is_some());
        if by_position {
            rows.sort_by_key(|row| std::cmp::Reverse(row.position));
            rows.dedup_by_key(|row| row.position);
        } else {
            let mut seen = HashSet::new();
            rows.retain(|row| seen.insert(row.uri.clone()));
        }
        // An unpositioned removal deletes every copy of the URI, including any
        // before a partial window's `base_offset`, so reload the window once
        // Spotify confirms the write.
        if !by_position
            && let Some(page) = self.playlist_pages.get_mut(&playlist_id)
            && page.items.base_offset > 0
        {
            page.refresh_after_write = true;
        }
        self.prepare_playlist_mutation(&playlist_id);
        if let Some(page) = self.playlist_pages.get_mut(&playlist_id) {
            let before = page.items.items.len();
            if by_position {
                let base = page.items.base_offset;
                for row in &rows {
                    if let Some(index) = row.position.and_then(|pos| pos.checked_sub(base))
                        && page.items.items.get(index as usize).is_some_and(|item| {
                            item.playable().is_some_and(|playable| {
                                crate::session_reads::same_playlist_uri(&row.uri, playable.uri())
                            })
                        })
                    {
                        page.items.items.remove(index as usize);
                    }
                }
                page.items.revision = page.items.revision.wrapping_add(1);
            } else {
                page.items.retain(|item| {
                    item.playable().is_none_or(|playable| {
                        !rows.iter().any(|row| {
                            crate::session_reads::same_playlist_uri(&row.uri, playable.uri())
                        })
                    })
                });
            }
            let removed = (before - page.items.items.len()) as u32;
            let items = &page.items.items;
            page.local_additions.retain(|uri| {
                !rows
                    .iter()
                    .any(|row| crate::session_reads::same_playlist_uri(&row.uri, uri))
                    || (by_position
                        && items.iter().any(|row| {
                            row.playable().is_some_and(|item| {
                                crate::session_reads::same_playlist_uri(item.uri(), uri)
                            })
                        }))
            });
            page.items.total = page.items.total.map(|total| total.saturating_sub(removed));
            page.items.next_offset = page
                .items
                .next_offset
                .map(|offset| offset.saturating_sub(removed));
            if let Loadable::Loaded(playlist) = &mut page.playlist
                && let Some(count) = playlist.items_count.as_mut().or(playlist.tracks.as_mut())
            {
                count.total = count.total.saturating_sub(removed);
            }
        }
        self.playlist_busy = true;
        self.backend
            .send(Command::RemovePlaylistRows { playlist_id, rows });
    }

    pub(super) fn prepare_playlist_mutation(&mut self, id: &str) {
        let Some(page) = self.playlist_pages.get_mut(id) else {
            return;
        };
        page.pending_writes += 1;
        self.load_generation += 1;
        page.generation = self.load_generation;
        page.items_generation = page.generation;
        // Reads issued before the edit describe the old snapshot and must not
        // be allowed to replace the optimistic rows when they arrive.
        page.items.loading = page.refresh_after_write;
        page.items.clear_windows();
        page.cache_saved_through = None;
        page.cache_saved_rows = 0;
        page.cache_saved_total = None;
        // Let the old write finish before checkpointing the edited snapshot.
        page.cache_append_valid = false;
        page.cache_restored_through = None;
        page.pending_cache = None;
    }

    pub(super) fn request_playlist_add(
        &mut self,
        playlist_id: String,
        playlist_name: String,
        items: Vec<PlayableItem>,
        position: Option<u32>,
    ) {
        // A dragged selection can hold local files, which Spotify refuses.
        let mut items = items;
        let asked = items.len();
        items.retain(|item| !crate::util::is_local_file(item.uri()));
        if items.is_empty() {
            if asked > 0 {
                self.toast(gettext(
                    self.locale,
                    "Spotify can't add local files to a playlist from here.",
                ));
            }
            return;
        }
        match self.local_playlist_duplicates(&playlist_id, &items) {
            Some(duplicate_uris) if duplicate_uris.is_empty() => {
                self.add_to_playlist_now(playlist_id, playlist_name, items, position);
            }
            Some(duplicate_uris) => {
                self.confirm_duplicates(Dialog::ConfirmPlaylistDuplicates {
                    playlist_id,
                    playlist_name,
                    items,
                    position,
                    duplicate_uris,
                });
            }
            None => {
                self.playlist_busy = true;
                self.backend.api(ApiRequest::CheckPlaylistDuplicates {
                    playlist_id,
                    playlist_name,
                    items,
                    position,
                });
            }
        }
    }

    /// Asks before adding songs a playlist already holds. A dialog still
    /// open, such as an earlier question or New playlist, is finished first;
    /// this one follows it.
    pub(super) fn confirm_duplicates(&mut self, prompt: Dialog) {
        if self.dialog.is_some() {
            self.duplicate_prompts.push_back(prompt);
        } else {
            self.dialog = Some(prompt);
        }
    }

    pub(super) fn add_to_playlist_now(
        &mut self,
        playlist_id: String,
        playlist_name: String,
        items: Vec<PlayableItem>,
        position: Option<u32>,
    ) {
        if items.is_empty() {
            return;
        }
        self.playlist_busy = true;
        for item in &items {
            if let PlayableItem::Track(track) = item {
                self.remember_track_recording(track);
            }
        }

        self.prepare_playlist_mutation(&playlist_id);
        if items
            .iter()
            .any(|item| item.uri() == self.song_playlists_uri)
        {
            self.song_playlists.insert(playlist_id.clone(), Some(true));
        }
        let added = items.len().try_into().unwrap_or(u32::MAX);
        let added_by = self.user_id().map(|id| UserRef {
            id: Some(id.to_string()),
        });
        let added_at = Some(jiff::Timestamp::now().to_string());
        if let Some(page) = self.playlist_pages.get_mut(&playlist_id) {
            let current_total = page.items.total.unwrap_or_else(|| {
                page.items
                    .base_offset
                    .saturating_add(page.items.items.len() as u32)
            });
            let at = position.unwrap_or(current_total);
            let start = page.items.base_offset;
            let end = start.saturating_add(page.items.items.len() as u32);
            for item in &items {
                page.local_additions.insert(item.uri().to_string());
            }
            if page.items.loaded_once && (start..=end).contains(&at) {
                let relative = (at - start) as usize;
                page.items.items.splice(
                    relative..relative,
                    items.iter().cloned().map(|item| PlaylistItem {
                        added_at: added_at.clone(),
                        added_by: added_by.clone(),
                        is_local: false,
                        item: Some(item),
                        track: None,
                    }),
                );
            } else if at < start {
                // A delayed confirmation can arrive after the user opened a
                // different slice. Keep that slice attached to the same rows.
                page.items.base_offset = start.saturating_add(added);
            }
            if page.items.loaded_once
                && at <= end
                && let Some(next) = &mut page.items.next_offset
            {
                *next = next.saturating_add(added);
            }
            page.items.total = Some(current_total.saturating_add(added));
            page.items.revision = page.items.revision.wrapping_add(1);
            if let Some(playlist) = page.playlist.get_mut() {
                increase_playlist_total(playlist, added);
            }
        }
        if let Some(playlists) = self.library.playlists.get_mut()
            && let Some(playlist) = playlists
                .iter_mut()
                .find(|playlist| playlist.id == playlist_id)
        {
            increase_playlist_total(playlist, added);
        }

        self.backend.api(ApiRequest::AddToPlaylist {
            playlist_id,
            playlist_name,
            uris: items.iter().map(|item| item.uri().to_string()).collect(),
            position,
        });
    }

    /// Appends the songs linked in pasted text to an editable playlist.
    /// Songs this app already knows add their rows at once; the rest are
    /// asked of Spotify first, so that every row has its name.
    pub(super) fn paste_songs(&mut self, playlist_id: String, text: &str) {
        let Some(playlist_name) = self
            .playlist_pages
            .get(&playlist_id)
            .and_then(|page| page.playlist.get())
            .filter(|playlist| self.can_edit_playlist(playlist))
            .map(|playlist| playlist.name.clone())
        else {
            return;
        };
        let uris: Vec<String> = text
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter_map(crate::link::parse)
            .filter(|uri| matches!(util::uri_kind(uri), Some("track" | "episode")))
            .collect();
        if uris.is_empty() {
            self.toast(gettext(
                self.locale,
                "The clipboard has no Spotify song links",
            ));
            return;
        }
        let mut paste = PendingPaste {
            playlist_id,
            playlist_name,
            uris,
            found: HashMap::new(),
            missing: HashSet::new(),
        };
        let mut unread = Vec::new();
        for uri in paste.uris.clone() {
            if paste.found.contains_key(&uri) || paste.missing.contains(&uri) {
                continue;
            }
            if let Some(item) = self.known_song(&uri) {
                paste.found.insert(uri, item);
            } else if let Some(id) = uri.strip_prefix("spotify:track:").map(str::to_string) {
                if self.track_requests.insert(id.clone()) {
                    unread.push(id);
                }
            } else {
                // Episodes are only added from what this app has shown.
                paste.missing.insert(uri);
            }
        }
        if !unread.is_empty() {
            self.backend.api(ApiRequest::Tracks { ids: unread });
        }
        self.pending_pastes.push(paste);
        self.finish_pastes();
    }

    /// A song this app has already shown, by its URI.
    pub(super) fn known_song(&mut self, uri: &str) -> Option<PlayableItem> {
        if let Some(item) = self.copied_songs.iter().find(|item| item.uri() == uri) {
            return Some(item.clone());
        }
        let id = uri.strip_prefix("spotify:track:")?;
        self.read_cached_track(id).map(PlayableItem::Track)
    }

    /// Records Spotify's answer for a pasted song link: the song, or `None`
    /// when there is no such song.
    pub(super) fn resolve_pasted_song(&mut self, uri: &str, item: Option<PlayableItem>) {
        if self.pending_pastes.is_empty() {
            return;
        }
        for paste in &mut self.pending_pastes {
            if !paste.uris.iter().any(|pasted| pasted == uri) {
                continue;
            }
            match &item {
                Some(item) => {
                    paste.found.insert(uri.to_string(), item.clone());
                }
                None => {
                    paste.missing.insert(uri.to_string());
                }
            }
        }
        self.finish_pastes();
    }

    /// Adds every paste whose songs are all known, or known to be missing.
    pub(super) fn finish_pastes(&mut self) {
        let mut index = 0;
        while index < self.pending_pastes.len() {
            if !self.pending_pastes[index].settled() {
                index += 1;
                continue;
            }
            let paste = self.pending_pastes.remove(index);
            let items: Vec<PlayableItem> = paste
                .uris
                .iter()
                .filter_map(|uri| paste.found.get(uri).cloned())
                .collect();
            let skipped = paste.uris.len() - items.len();
            if skipped > 0 {
                self.toast_error(
                    ngettext(
                        self.locale,
                        // Translators: {count} is the number of pasted links that failed.
                        "{count} pasted link could not be added",
                        "{count} pasted links could not be added",
                        skipped as u32,
                    )
                    .replace("{count}", &skipped.to_string()),
                );
            }
            if !items.is_empty() {
                self.request_playlist_add(paste.playlist_id, paste.playlist_name, items, None);
            }
        }
    }

    /// The details the edit dialog actually changed, compared with the
    /// playlist it was opened from. Spotify rejects an empty description
    /// with "Attribute description is empty", so clearing one sends nothing
    /// for it rather than failing the rename saved alongside. The dialog
    /// shows the description without its HTML, so an untouched one is not
    /// sent back stripped either.
    pub(super) fn changed_playlist_details(
        &self,
        id: &str,
        name: String,
        description: String,
        public: Option<bool>,
        collaborative: Option<bool>,
    ) -> PlaylistDetailChanges {
        let original = self
            .playlist_pages
            .get(id)
            .and_then(|page| page.playlist.get())
            .or_else(|| {
                self.library
                    .playlists
                    .get()
                    .and_then(|playlists| playlists.iter().find(|playlist| playlist.id == id))
            });
        let original_description = original
            .and_then(|playlist| playlist.description.as_deref())
            .map(util::strip_html)
            .unwrap_or_default();
        let cleared = description.is_empty();
        let shared = original.is_some_and(|playlist| playlist.collaborative);
        let collaborative = collaborative
            .filter(|on| original.is_none_or(|playlist| playlist.collaborative != *on));
        let public = if collaborative.is_some() {
            // Spotify refuses (403) a collaborative playlist that is public,
            // and calls it public once it is shared, so both are said.
            Some(public == Some(true) && collaborative != Some(true))
        } else {
            public.filter(|public| {
                original.is_none_or(|playlist| playlist.public != Some(*public))
                    && (*public || !shared)
            })
        };
        PlaylistDetailChanges {
            name: original
                .is_none_or(|playlist| playlist.name != name)
                .then_some(name),
            kept_description: cleared && !original_description.is_empty(),
            description: (!cleared && description != original_description).then_some(description),
            public,
            collaborative,
        }
    }

    /// Whether songs may be added to `playlist` from here: the account
    /// owns it, Spotify flags it collaborative, or the rootlist says the
    /// account was invited to it.
    pub fn can_edit_playlist(&self, playlist: &Playlist) -> bool {
        let owned = self.user_id().is_some_and(|user| playlist.owned_by(user));
        owned || playlist.collaborative || self.editable_by_grant.contains(&playlist.uri)
    }

    /// The playing playlist as a row context, when the now-playing track
    /// comes from a playlist the account may edit. The player bar menu
    /// uses this so removal matches a row's URI-based entry; moves need
    /// a row index and stay in the playlist view.
    pub fn editable_context_playlist(&self) -> Option<RowContext> {
        let uri = self.playing_context_uri()?;
        if !uri.starts_with("spotify:playlist:") {
            return None;
        }
        let id = util::uri_id(&uri)?.to_string();
        let playlist = self
            .library_entry(&id)
            .or_else(|| self.playlist_pages.get(&id)?.playlist.get())?;
        if !self.can_edit_playlist(playlist) {
            return None;
        }
        Some(RowContext::Context {
            uri,
            editable_playlist: Some((id, playlist.snapshot_id.clone())),
        })
    }

    /// The library's playlists that take songs, as id and name pairs.
    pub fn editable_playlists(&self) -> Vec<(String, String)> {
        if self.user_id().is_none() {
            return Vec::new();
        }
        self.library
            .playlists
            .get()
            .map(|playlists| {
                playlists
                    .iter()
                    .filter(|playlist| self.can_edit_playlist(playlist))
                    .map(|playlist| (playlist.id.clone(), playlist.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
