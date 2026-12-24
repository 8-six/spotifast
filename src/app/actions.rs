//! Applying the actions views ask for.

use super::*;

impl App {
    // ---- actions -----------------------------------------------------------------

    pub(super) fn apply_actions(&mut self, ctx: &egui::Context) {
        for cover in self.uploaded_covers.values() {
            ctx.include_bytes(cover.cover.uri.clone(), cover.cover.jpeg.clone());
        }
        self.frame_now = None;
        let mut actions = std::mem::take(&mut self.actions);
        while !actions.is_empty() {
            for action in actions.drain(..) {
                self.apply(action, ctx);
            }
            actions = std::mem::take(&mut self.actions);
        }
        // A waiting duplicate question shows once no other dialog is open,
        // however that one closed.
        if self.dialog.is_none() {
            self.dialog = self.duplicate_prompts.pop_front();
        }
    }

    pub(super) fn leave_lyrics_fullscreen(&mut self, ctx: &egui::Context) {
        if let Some(was_fullscreen) = self.lyrics_fullscreen.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(was_fullscreen));
            if self.lyrics_restore_maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
            self.lyrics_fullscreen_restoring = Some(was_fullscreen);
            self.lyrics_fullscreen_seen = false;
            self.lyrics_line_shown = None;
        }
    }

    /// Apply one queued UI action after drawing, updating optimistic local state
    /// and scheduling any backend work or preference persistence it requires.
    pub(crate) fn apply(&mut self, action: Action, ctx: &egui::Context) {
        // Covers buttons, row double-clicks, keyboard/media shortcuts and IPC
        // before any optimistic state or queued request can change.
        let held = self.soloist_recovering()
            && matches!(
                &action,
                Action::PlayContext { .. }
                    | Action::PlayEpisode { .. }
                    | Action::PlayUris { .. }
                    | Action::PlayFromRow { .. }
                    | Action::ShufflePlay(_)
            );
        // A queued play shows as playing, so Pause must reach the cancellation
        // even while Soloist verifies playback. Any other toggle cancels the
        // queued play without sending a Play command.
        let queued_toggle = self.queued_play.is_some() && matches!(&action, Action::TogglePlay);
        let cancels_queued_play =
            queued_toggle && self.now_playing().is_some_and(|now| now.playing);
        if self.soloist_waiting()
            && !held
            && !cancels_queued_play
            && matches!(
                &action,
                Action::PlayContext { .. }
                    | Action::PlaySearch { .. }
                    | Action::PlaySearchMatch { .. }
                    | Action::PlayEpisode { .. }
                    | Action::PlayUris { .. }
                    | Action::PlayFromRow { .. }
                    | Action::ShufflePlay(_)
                    | Action::TogglePlay
                    | Action::Next
                    | Action::Previous
                    | Action::Seek(_)
                    | Action::SeekBy(_)
                    | Action::SetVolume(_)
                    | Action::PreviewVolume(_)
                    | Action::VolumeBy(_)
                    | Action::ToggleMute
                    | Action::ToggleShuffle
                    | Action::CycleRepeat
                    | Action::SetShuffle(_)
                    | Action::SetRepeat(_)
                    | Action::Transfer(_)
                    | Action::ActivateReceiver(_)
                    | Action::AddToQueue { .. }
                    | Action::QueueMany { .. }
                    | Action::PlayNext { .. }
                    | Action::MoveInQueue { .. }
                    | Action::InsertInQueue { .. }
                    | Action::RemoveFromQueue { .. }
                    | Action::ClearQueue
            )
        {
            if queued_toggle {
                // Pressing Play while a paused remote song holds the bar
                // cancels the queued album without playing that song.
                self.cancel_queued_play();
            }
            return;
        }
        if matches!(
            &action,
            Action::Open(_)
                | Action::OpenSongRadio { .. }
                | Action::OpenUri(_)
                | Action::OpenLink(_)
                | Action::FocusSearch
                | Action::Back
                | Action::Forward
                | Action::SignOut
                | Action::ToggleFriendsPanel
        ) {
            // ToggleQueuePanel is deliberately absent: in lyrics fullscreen
            // it flips the queue column instead of leaving the view.
            self.leave_lyrics_fullscreen(ctx);
        }
        if self.changes_song_by_hand(&action) {
            self.leave_repeat_one();
        }
        // Pausing or skipping while a play-search is in flight is a newer
        // choice; seeking and volume leave the search to play its match.
        if matches!(
            &action,
            Action::TogglePlay | Action::Next | Action::Previous
        ) {
            self.supersede_play_search();
        }
        // Pausing, skipping or choosing a device is a newer choice than a
        // Liked Songs play still waiting for its songs: it must not start
        // later and undo it.
        if matches!(
            &action,
            Action::TogglePlay
                | Action::Next
                | Action::Previous
                | Action::Transfer(_)
                | Action::SetSoloist(_)
        ) && self.liked_play_wait.take().is_some()
        {
            self.clear_play_pending();
        }
        match action {
            Action::Open(page) => self.open(page),
            Action::OpenSongRadio { uri, track } => self.open_song_radio(&uri, &track),
            Action::PrepareTint(url) => {
                if self.settings.accent_from_art {
                    self.tint_for(Some(&url));
                }
            }
            Action::OpenUri(uri) => {
                if let Some(page) = Page::from_uri(&uri) {
                    self.open(page);
                }
            }
            Action::OpenLink(uri) => {
                // The window first: a link is the user asking for the
                // app, signed in or not, and the page follows when it can.
                self.prerelease_request = None;
                self.pending_link = Some(uri);
                self.open_pending_link();
                self.actions.push(Action::ShowWindow);
            }
            Action::Back => {
                if self.can_go_back() {
                    self.pending_link = None;
                    self.linked_song = None;
                    self.prerelease_request = None;
                    self.history_index -= 1;
                    let page = self.page().clone();
                    self.touch_page(&page);
                    self.ensure_loaded(page.clone());
                    self.retain_table_rows(&page);
                    self.evict_stale_pages();
                }
            }
            Action::Forward => {
                if self.can_go_forward() {
                    self.pending_link = None;
                    self.linked_song = None;
                    self.prerelease_request = None;
                    self.history_index += 1;
                    let page = self.page().clone();
                    self.touch_page(&page);
                    self.ensure_loaded(page.clone());
                    self.retain_table_rows(&page);
                    self.evict_stale_pages();
                }
            }
            Action::PlayContext {
                uri,
                offset_uri,
                offset_index,
            } => {
                let mut request = PlayRequest::context(uri);
                request.offset_uri = offset_uri;
                request.offset_position = offset_index;
                self.play_request(request, false);
            }
            // Answered by the search's response, which plays the match.
            // Taking the serial here, not when the command arrives, keeps
            // a play queued before it from superseding it.
            Action::PlaySearch { kind, query } => {
                self.play_search_serial = self.play_search_serial.wrapping_add(1);
                self.backend.api(ApiRequest::PlaySearch {
                    kind,
                    query,
                    serial: self.play_search_serial,
                });
            }
            Action::PlaySearchMatch { uri, serial } => {
                if serial == self.play_search_serial {
                    self.play_request(PlayRequest::context(uri), false);
                }
            }
            Action::PlayUris { uris, index } => {
                if uris.is_empty() {
                    return;
                }
                let (uris, index) = cap_uris(&uris, index);
                let request = PlayRequest::tracks(uris).starting_at_index(index);
                self.play_request(request, false);
            }
            Action::PlayEpisode { uri, resume_ms } => {
                // A started episode continues from the place the row or card
                // showed as time left. The playing episode is left where it
                // is playing, not sent back to a saved position older than it.
                self.forget_episode_mark(&uri);
                let mut request = PlayRequest::tracks(vec![uri.clone()]).starting_at_index(0);
                if self.now_playing().is_none_or(|now| now.uri != uri)
                    && let Some(position_ms) = resume_ms
                {
                    request.position_ms = position_ms;
                }
                self.play_request(request, false);
            }
            Action::PlayFromRow {
                context,
                uri,
                index,
            } => match context {
                RowContext::Context {
                    uri: context_uri, ..
                } => {
                    // A song in the playlist more than once starts at the
                    // chosen copy; by URI Spotify would start the first.
                    let request = match self.repeated_row_position(&context_uri, &uri, index) {
                        Some(position) => {
                            PlayRequest::context(context_uri.clone()).starting_at_index(position)
                        }
                        None => PlayRequest::context(context_uri.clone()).starting_at_uri(&uri),
                    };
                    self.play_request(request, false);
                    self.played_row = Some(PlayedRow {
                        context: context_uri,
                        view: false,
                        index,
                        uri,
                    });
                }
                RowContext::Uris(uris) => {
                    // The click names a song. A row that plays a list of its
                    // own, as each Recent row does, still hands over its
                    // place in the list on screen; when that place holds
                    // another song, the song wins, as it does in Next up.
                    let index = if uris.get(index as usize).is_some_and(|held| *held == uri) {
                        index
                    } else {
                        uris.iter()
                            .position(|held| *held == uri)
                            .map_or(index, |position| position as u32)
                    };
                    let (uris, index) = cap_uris(uris.as_ref(), index);
                    let request = PlayRequest::tracks(uris).starting_at_index(index);
                    self.play_request(request, false);
                }
                RowContext::Queue => self.play_queue_item(index as usize, uri),
                RowContext::View {
                    uris, context_uri, ..
                } => {
                    // The header's Play names no song. With shuffle on it
                    // starts at a random row, as a whole context does in
                    // `shuffle_start`; a clicked row still plays first.
                    let shuffled_start = uri.is_empty() && self.shuffle_wanted && !uris.is_empty();
                    let index = if shuffled_start {
                        rand::random_range(0..uris.len()) as u32
                    } else {
                        index
                    };
                    let played = uris.get(index as usize).cloned().map(|uri| PlayedRow {
                        context: context_uri.clone(),
                        view: true,
                        index,
                        uri,
                    });
                    let (uris, index) = if shuffled_start {
                        // Any row may start, with a full list around it.
                        cap_uris_around(uris.as_ref(), index)
                    } else {
                        cap_uris(uris.as_ref(), index)
                    };
                    if let Some(uri) = uris.get(index as usize) {
                        self.cache_track_from_context(&context_uri, uri);
                    }
                    let request = PlayRequest::tracks(uris).starting_at_index(index);
                    self.play_request(request, false);
                    self.played_row = played;
                    self.note_recent_context(&context_uri);
                    self.assumed_context = Some(AssumedContext {
                        uri: context_uri,
                        shuffle: self.shuffle_wanted.then_some(true),
                        at: Instant::now(),
                    });
                }
            },
            Action::ShufflePlay(uri) => {
                // The random starting song is picked in `play_request`,
                // which every shuffled play goes through.
                self.play_request(PlayRequest::context(uri), true);
            }
            Action::TogglePlay => self.toggle_play(),
            Action::Next if self.resume_only() => {
                self.drop_held_play_for_resume();
                self.step_resume(true);
            }
            Action::Next => {
                self.drop_held_play();
                self.resume_load = None;
                // Move the queue head to the playing row immediately. Do not
                // pop when there is no active playback target.
                let target = self.target();
                if !matches!(target, Target::Remote(None)) || self.remote_fresh().is_some() {
                    self.pop_queue_head();
                }
                match target {
                    Target::Local => self.backend.player(PlayerCommand::Next),
                    Target::Remote(device_id) => self.remote(RemoteAction::Next, device_id),
                }
            }
            // Previous restarts after three seconds and otherwise steps back,
            // matching librespot.
            Action::Previous if self.resume_only() => {
                self.drop_held_play_for_resume();
                if self.resume_position_ms > RESTART_BEFORE_PREVIOUS {
                    self.resume_position_ms = 0;
                    self.session_dirty = true;
                } else {
                    self.step_resume(false);
                }
            }
            Action::Previous => {
                self.drop_held_play();
                self.resume_load = None;
                let previous = self.local_previous();
                // A quick Next then Previous must also discard Next's marker.
                // A press past the start of the history keeps the song an
                // earlier press already shows.
                if !self.previewing_local_previous() {
                    self.intent_track = None;
                    self.previous_step = None;
                }
                self.queue_start_pending = Some(self.target());
                match self.target() {
                    Target::Local => {
                        if let Some(step) = previous {
                            let uri = self.local_history.previous[step].clone();
                            self.expect_track(uri, 0);
                            self.previous_step = Some(step);
                        }
                        self.backend.player(PlayerCommand::Previous);
                    }
                    Target::Remote(device_id) => self.remote(RemoteAction::Previous, device_id),
                }
            }
            Action::Seek(position_ms) => self.seek(position_ms),
            Action::SeekBy(offset) => {
                if let Some(now) = self.now_playing() {
                    let target = (i64::from(now.position_ms) + offset)
                        .clamp(0, i64::from(now.duration_ms))
                        as u32;
                    self.seek(target);
                }
            }
            Action::SetVolume(percent) => {
                self.volume_before_mute = None;
                self.set_volume(percent, true);
            }
            Action::PreviewVolume(percent) => self.set_volume(percent, false),
            Action::VolumeBy(delta) => {
                if let Some(now) = self.now_playing() {
                    let next =
                        (i16::from(now.volume_percent) + i16::from(delta)).clamp(0, 100) as u8;
                    self.volume_before_mute = None;
                    self.set_volume(next, true);
                } else if self.is_connected() {
                    let current = volume_to_percent(self.local.volume);
                    let next = (i16::from(current) + i16::from(delta)).clamp(0, 100) as u8;
                    self.set_volume(next, true);
                }
            }
            Action::ToggleMute => {
                if !self.can_set_volume() {
                    return;
                }
                let current = self
                    .now_playing()
                    .map(|now| now.volume_percent)
                    .unwrap_or_else(|| volume_to_percent(self.local.volume));
                if current == 0 {
                    let restore = self.volume_before_mute.take().unwrap_or(50).max(5);
                    self.set_volume(restore, true);
                } else {
                    self.volume_before_mute = Some(current);
                    self.set_volume(0, true);
                }
            }
            Action::ToggleShuffle => {
                let shuffle = self
                    .now_playing()
                    .map_or(self.shuffle_wanted, |now| now.shuffle);
                self.set_shuffle(!shuffle);
            }
            Action::SetShuffle(shuffle) => self.set_shuffle(shuffle),
            Action::CycleRepeat => {
                let mode = self.now_playing().map(|now| now.repeat).unwrap_or_default();
                self.set_repeat(mode.next());
            }
            Action::SetRepeat(mode) => self.set_repeat(mode),
            Action::AddToQueue { uri, label } => self.add_to_queue(uri, label),
            Action::QueueMany { songs } => self.queue_many(songs),
            Action::PlayNext { items } => {
                // Unlike a positional drop, Play next must never fall back
                // to appending if the playback target has changed.
                if self.queue_locally_reorderable() {
                    self.apply(Action::InsertInQueue { items, position: 0 }, ctx);
                }
            }
            Action::MoveInQueue { from, to } => {
                if !self.queue_locally_reorderable() {
                    return;
                }
                let queued_len = self.queued_rows_len();
                if from >= queued_len || to > queued_len || from == to || to == from + 1 {
                    return;
                }
                if from < self.manual_queue.len() {
                    let uri = self.manual_queue.remove(from);
                    let at = (if to > from { to - 1 } else { to }).min(self.manual_queue.len());
                    self.manual_queue.insert(at, uri);
                    // Pending additions are tracked by manual_queue index;
                    // shift them the same way the move just shifted the row
                    // they point at, or they end up naming a different song.
                    for addition in &mut self.pending_queue_adds {
                        if addition.manual_index == from {
                            addition.manual_index = at;
                        } else if from < addition.manual_index && addition.manual_index <= at {
                            addition.manual_index -= 1;
                        } else if at <= addition.manual_index && addition.manual_index < from {
                            addition.manual_index += 1;
                        }
                    }
                    self.show_manual_queue_order(queued_len);
                }
                self.session_dirty = true;
                self.resync_local_queue();
            }
            Action::RemoveFromQueue { rows } => self.remove_from_queue(rows),
            Action::InsertInQueue { items, position } => {
                if !self.queue_locally_reorderable() {
                    let songs = items
                        .into_iter()
                        .map(|item| (item.uri().to_string(), item.name().to_string()))
                        .collect();
                    self.queue_many(songs);
                    return;
                }
                let position = position.min(self.queued_rows_len());
                let items: Vec<PlayableItem> = items
                    .into_iter()
                    .filter(|item| self.can_queue(item.uri()))
                    .collect();
                let repeats: Vec<bool> = items
                    .iter()
                    .map(|item| self.queued_moments_ago(item.uri()))
                    .collect();
                let mut inserted = 0;
                for (item, repeat) in items.into_iter().zip(repeats) {
                    if repeat {
                        continue;
                    }
                    let uri = item.uri().to_string();
                    let at = (position + inserted).min(self.manual_queue.len());
                    // Inserting here shifts every later manual_queue row
                    // right by one; keep pending additions pointing at their
                    // own song rather than the one now sitting in their slot.
                    for addition in &mut self.pending_queue_adds {
                        if addition.manual_index >= at {
                            addition.manual_index += 1;
                        }
                    }
                    self.pending_queue_adds.push(PendingQueueAdd {
                        item: item.clone(),
                        at: Instant::now(),
                        manual_index: at,
                        write: None,
                    });
                    if let Loadable::Loaded(queue) = &mut self.queue {
                        queue.queue.insert(at.min(queue.queue.len()), item);
                    }
                    self.manual_queue.insert(at, uri);
                    inserted += 1;
                }
                if inserted > 0 {
                    self.session_dirty = true;
                    self.queued_toast(inserted);
                    self.resync_local_queue();
                }
            }
            Action::SetSavedMany { uris, saved } => {
                let mut changed_tracks = false;
                for uri in &uris {
                    self.set_saved_state(uri.clone(), saved);
                    self.saved_writes.insert(uri.clone(), saved);
                    changed_tracks |= self.change_liked_song(uri, saved);
                }
                if changed_tracks {
                    self.sync_liked_songs();
                    self.ensure_liked_songs();
                }
                if !uris.is_empty() {
                    self.backend.api(ApiRequest::SetSaved { uris, saved });
                }
            }
            // The shortcut and the command line name whatever plays.
            Action::ToggleSaved(uri) if crate::util::is_local_file(&uri) => {}
            Action::ToggleSaved(uri) => {
                let saved = self.is_saved(&uri).unwrap_or(false);
                let targets = if saved {
                    self.saved_toggle_targets(&uri)
                } else {
                    vec![uri]
                };
                for target in targets {
                    self.set_saved(target, !saved);
                }
            }
            Action::AddToPlaylist {
                playlist_id,
                playlist_name,
                items,
            } => {
                self.request_playlist_add(playlist_id, playlist_name, items, None);
            }
            Action::InsertInPlaylist {
                playlist_id,
                position,
                items,
            } => {
                let name = self
                    .playlist_pages
                    .get(&playlist_id)
                    .and_then(|page| page.playlist.get())
                    .filter(|playlist| self.can_edit_playlist(playlist))
                    .map(|playlist| playlist.name.clone());
                if let Some(name) = name {
                    self.request_playlist_add(playlist_id, name, items, Some(position));
                }
            }
            Action::ConfirmAddToPlaylist {
                playlist_id,
                playlist_name,
                items,
                position,
            } => {
                // Answering one question opens the next. An add that needed
                // none leaves whatever dialog is open alone.
                self.dialog = self.duplicate_prompts.pop_front();
                self.add_to_playlist_now(playlist_id, playlist_name, items, position);
            }
            Action::FindInPlaylists(uri) => self.find_in_playlists(uri),
            Action::UpdatePlaylists { item, add, remove } => {
                let item = *item;
                let uris = vec![item.uri().to_string()];
                for playlist_id in remove {
                    let removal = Action::RemoveFromPlaylist {
                        playlist_id,
                        uris: uris.clone(),
                        positions: Vec::new(),
                    };
                    self.apply(removal, ctx);
                }
                for (playlist_id, playlist_name) in add {
                    self.request_playlist_add(playlist_id, playlist_name, vec![item.clone()], None);
                }
            }
            Action::RemoveFromPlaylist {
                playlist_id,
                uris,
                positions,
            } => {
                if uris.contains(&self.song_playlists_uri) {
                    if positions.is_empty() {
                        self.song_playlists.insert(playlist_id.clone(), Some(false));
                    } else {
                        // Another copy may stay.
                        self.song_playlists.remove(&playlist_id);
                    }
                }
                if let Some(rows) = self.session_rows_to_remove(&playlist_id, &uris, &positions) {
                    self.remove_playlist_rows(playlist_id, rows);
                    return;
                }
                let snapshot_id = self
                    .playlist_pages
                    .get(&playlist_id)
                    .and_then(|page| page.playlist.get())
                    .and_then(|playlist| playlist.snapshot_id.clone());
                self.prepare_playlist_mutation(&playlist_id);
                if let Some(page) = self.playlist_pages.get_mut(&playlist_id) {
                    page.local_additions
                        .retain(|uri| !uris.iter().any(|removed| removed == uri));
                    let before = page.items.items.len();
                    page.items.retain(|item| {
                        item.playable()
                            .is_none_or(|playable| !uris.iter().any(|uri| uri == playable.uri()))
                    });
                    let removed = (before - page.items.items.len()) as u32;
                    page.items.total = page.items.total.map(|total| total.saturating_sub(removed));
                    page.items.next_offset = page
                        .items
                        .next_offset
                        .map(|offset| offset.saturating_sub(removed));
                    if let Loadable::Loaded(playlist) = &mut page.playlist
                        && let Some(count) =
                            playlist.items_count.as_mut().or(playlist.tracks.as_mut())
                    {
                        count.total = count.total.saturating_sub(removed);
                    }
                }
                self.playlist_busy = true;
                self.backend.api(ApiRequest::RemoveFromPlaylist {
                    playlist_id,
                    uris,
                    snapshot_id,
                });
            }
            Action::MoveInPlaylist {
                playlist_id,
                from,
                to,
            } => {
                let snapshot_id = self
                    .playlist_pages
                    .get(&playlist_id)
                    .and_then(|page| page.playlist.get())
                    .and_then(|playlist| playlist.snapshot_id.clone());
                self.prepare_playlist_mutation(&playlist_id);
                if let Some(page) = self.playlist_pages.get_mut(&playlist_id) {
                    let base = page.items.base_offset;
                    if from >= base && to >= base {
                        page.items
                            .reorder((from - base) as usize, (to - base) as usize);
                    }
                }
                self.playlist_busy = true;
                self.backend.api(ApiRequest::ReorderPlaylist {
                    playlist_id,
                    range_start: from,
                    insert_before: to,
                    snapshot_id,
                });
            }
            Action::ChoosePlaylistCover(id) => {
                if self.cover_uploads.contains_key(&id) {
                    return;
                }
                if let Some(Dialog::EditPlaylist {
                    id: current, cover, ..
                }) = &mut self.dialog
                    && *current == id
                    && cover.request.is_none()
                    && cover.uploading.is_none()
                {
                    self.cover_request = self.cover_request.wrapping_add(1);
                    cover.request = Some(self.cover_request);
                    cover.error = None;
                    self.backend.choose_playlist_cover(id, self.cover_request);
                }
            }
            Action::UploadPlaylistCover(id) => {
                if self.cover_uploads.contains_key(&id) {
                    return;
                }
                let previous_urls = self
                    .uploaded_covers
                    .get(&id)
                    .map(|pending| pending.previous_urls.clone())
                    .unwrap_or_else(|| {
                        self.playlist_pages
                            .get(&id)
                            .and_then(|page| page.playlist.get())
                            .into_iter()
                            .chain(
                                self.library
                                    .playlists
                                    .get()
                                    .into_iter()
                                    .flatten()
                                    .filter(|playlist| playlist.id == id),
                            )
                            .flat_map(|playlist| {
                                playlist.images.iter().map(|image| image.url.clone())
                            })
                            .collect()
                    });
                if let Some(Dialog::EditPlaylist {
                    id: current, cover, ..
                }) = &mut self.dialog
                    && *current == id
                    && cover.uploading.is_none()
                    && cover.request.is_none()
                    && let Some(selected) = cover.selection.clone()
                {
                    self.cover_request = self.cover_request.wrapping_add(1);
                    cover.uploading = Some(self.cover_request);
                    self.cover_uploads.insert(id.clone(), self.cover_request);
                    cover.error = None;
                    self.backend.api(ApiRequest::UploadPlaylistCover {
                        id,
                        request: self.cover_request,
                        previous_urls,
                        cover: selected,
                    });
                }
            }
            Action::ShowDialog(mut dialog) => {
                if let Dialog::EditPlaylist { id, cover, .. } = &mut dialog
                    && let Some(request) = self.cover_uploads.get(id)
                {
                    cover.uploading = Some(*request);
                }
                self.dialog = Some(dialog);
            }
            Action::CloseDialog => {
                if matches!(self.dialog, Some(Dialog::PersonalAppIntro)) {
                    self.intro_answered(jiff::Timestamp::now());
                }
                self.dialog = self.duplicate_prompts.pop_front();
            }
            Action::CloseAudioKeyBanner => {
                self.audio_key_banner = false;
                self.audio_key_banner_closed = true;
            }
            Action::PlayOnAnotherDevice => {
                if !self.show_devices {
                    self.apply(Action::ToggleDevicesPopup, ctx);
                }
            }
            Action::CloseSlowBanner => {
                self.slow_banner = false;
                let banner = &mut self.settings.slow_app_banner;
                banner.dismissals = banner.dismissals.saturating_add(1);
                self.settings_dirty = true;
            }
            Action::CreatePlaylist {
                name,
                public,
                add_uris,
            } => {
                self.playlist_busy = true;
                self.dialog = Some(Dialog::CreatePlaylist {
                    name: name.clone(),
                    public,
                    add_uris,
                });
                self.backend.api(ApiRequest::CreatePlaylist {
                    name,
                    public,
                    description: String::new(),
                });
            }
            Action::UpdatePlaylist {
                id,
                name,
                description,
                public,
                collaborative,
            } => {
                self.dialog = None;
                let changes =
                    self.changed_playlist_details(&id, name, description, public, collaborative);
                if changes.kept_description {
                    self.toast_error(gettext(
                        self.locale,
                        "Spotify doesn't let apps remove a playlist description, so it was kept",
                    ));
                }
                if changes.name.is_some()
                    || changes.description.is_some()
                    || changes.public.is_some()
                    || changes.collaborative.is_some()
                {
                    self.playlist_busy = true;
                    self.backend.api(ApiRequest::UpdatePlaylist {
                        id,
                        name: changes.name,
                        description: changes.description,
                        public: changes.public,
                        collaborative: changes.collaborative,
                    });
                }
            }
            Action::DeletePlaylist(id) => {
                self.dialog = None;
                let uri = format!("spotify:playlist:{id}");
                self.saved.insert(uri.clone(), false);
                self.edit_playlists(PlaylistEdit {
                    uri,
                    added: None,
                    settled_by: None,
                });
                self.backend
                    .api(ApiRequest::FollowPlaylist { id, follow: false });
            }
            Action::Transfer(device_id) => {
                // The listener chose where to play instead.
                self.audio_key_banner = false;
                self.remember_device_choice(&device_id);
                self.transfer(device_id);
            }
            Action::ActivateReceiver(receiver) => {
                self.audio_key_banner = false;
                if self.activating_receiver.is_none() {
                    // The new choice replaces what waits for the old device.
                    self.drop_held_requests();
                    if let Some(key) = receiver.preference_key() {
                        self.remember_device_choice(&key);
                    }
                    self.activating_receiver = Some(receiver.name.clone());
                    self.activating_play = self.now_playing().is_some_and(|now| now.playing);
                    self.backend.send(Command::ActivateReceiver(receiver));
                }
            }
            Action::RefreshDevices => {
                self.devices_fetched_at = None;
                self.refresh_devices();
                self.backend.send(Command::DiscoverReceivers);
            }
            Action::ClearQueue => self.clear_queue(),
            Action::SaveQueueAsPlaylist => self.save_queue_as_playlist(),
            Action::SaveRadio(seed) => self.save_radio(&seed),
            Action::SetHiddenInPlaylist {
                playlist_uri,
                track_uri,
                hidden,
            } => self.set_hidden_in_playlist(playlist_uri, track_uri, hidden),
            Action::CopyLink(uri) => {
                if let Some(url) = util::open_spotify_url(&uri) {
                    ctx.copy_text(url);
                    self.toast(gettext(self.locale, "Link copied"));
                }
            }
            Action::MarkEpisode { uri, played } => self.mark_episode(&uri, played),
            Action::CopyText(text) => {
                if !text.is_empty() {
                    ctx.copy_text(text);
                    self.toast(gettext(self.locale, "Copied"));
                }
            }
            Action::CopySongs(items) => {
                let links: Vec<String> = items
                    .iter()
                    .filter_map(|item| util::open_spotify_url(item.uri()))
                    .collect();
                if !links.is_empty() {
                    // One link a line, in the platform's own line breaks.
                    let newline = if cfg!(windows) { "\r\n" } else { "\n" };
                    ctx.copy_text(links.join(newline));
                    self.toast(match links.len() {
                        1 => gettext(self.locale, "Link copied").into_owned(),
                        count => ngettext(
                            self.locale,
                            // Translators: {count} is a number of song links, always more than one.
                            "{count} link copied",
                            "{count} links copied",
                            count as u32,
                        )
                        .replace("{count}", &count.to_string()),
                    });
                    self.copied_songs = items;
                }
            }
            Action::PasteSongs { playlist_id, text } => self.paste_songs(playlist_id, &text),
            Action::OpenInSpotify(uri) => {
                if let Some(url) = util::open_spotify_url(&uri) {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
            }
            Action::Search(query) => {
                // Enter submits what was typed; a recent search or a link
                // starts afresh.
                let typed = query == self.search.query;
                self.search.query = query.clone();
                self.search.typed_at = None;
                // A link pasted into the field opens what it points at.
                if typed && let Some(uri) = crate::link::parse(&query) {
                    self.actions.push(Action::OpenLink(uri));
                    return;
                }
                self.open(Page::Search);
                if typed {
                    self.submit_typed_search(query.trim().to_string());
                } else {
                    self.search.edit_run += 1;
                    self.run_search(query.trim().to_string());
                }
            }
            Action::EndSearchRun => self.search.edit_run += 1,
            Action::ForgetSearch(query) => {
                self.settings.search_history.retain(|entry| entry != &query);
                self.settings_dirty = true;
            }
            Action::SetSearchFilter(filter) => self.search.filter = filter,
            Action::SetTopPeriod(period) => self.set_top_period(period),
            Action::FocusSearch => {
                self.search.focus_requested = true;
                if !matches!(self.page(), Page::Search) {
                    self.open(Page::Search);
                }
            }
            Action::LoadMore(page) => self.load_more(page),
            Action::LoadWindow { page, position } => self.load_window(page, position),
            Action::RetryWindow(page) => self.retry_window(page),
            Action::LoadMoreRecents => self.load_more_recents(),
            Action::ReloadRecents => self.reload_recents(),
            Action::SetQueueTab(tab) => {
                self.queue_tab = tab;
                self.session_dirty = true;
                if tab == QueueTab::Recents
                    && self.recents.items.is_empty()
                    && !self.recents.loading
                {
                    self.load_recents(false);
                }
            }
            Action::LoadMoreArtistAlbums(id) => {
                let Some(page) = self.artist_pages.get_mut(&id) else {
                    return;
                };
                let groups = page.filter.groups().to_string();
                let list = page.albums.entry(groups.clone()).or_default();
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend
                        .api(ApiRequest::ArtistAlbums { id, groups, offset });
                }
            }
            Action::SetDiscographyFilter { artist_id, filter } => {
                if let Some(page) = self.artist_pages.get_mut(&artist_id) {
                    page.filter = filter;
                }
                self.load_artist_albums(&artist_id, filter);
            }
            Action::ToggleShowAllTop(id) => {
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    page.show_all_top = !page.show_all_top;
                }
            }
            Action::Reload(page) => self.reload(page),
            Action::SignIn => {
                self.enable_playback_after_sign_in = true;
                // The Client ID typed on the sign-in screen is kept for the
                // next sign-in, as Settings keeps it.
                self.save_settings();
                self.request_proxy(true);
            }
            Action::ApplyProxy => self.request_proxy(false),
            Action::ProxyEdited => self.proxy_form_edited = true,
            Action::CancelSignIn => {
                self.enable_playback_after_sign_in = false;
                self.backend.send(Command::CancelSignIn);
                self.sign_in_url = None;
                self.auth = AuthStatus::SignedOut;
            }
            Action::ConfigurePersonalWebApp => {
                self.save_settings();
                self.backend.send(Command::ConfigurePersonalWebApp(
                    self.settings.web_client_id.clone(),
                ));
            }
            Action::OpenPersonalAppSetup => {
                if matches!(self.dialog, Some(Dialog::PersonalAppIntro)) {
                    self.intro_answered(jiff::Timestamp::now());
                }
                self.settings.personal_app_intro_seen = true;
                self.settings_dirty = true;
                self.slow_banner = false;
                self.dialog = None;
                self.open(Page::Settings);
                // A saved search could be hiding the Client ID field the
                // flow is about to focus, so drop it before landing.
                crate::ui::settings::clear_search(ctx);
                self.settings_area = crate::ui::settings::Area::Account;
                ctx.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique(crate::ui::settings::PERSONAL_APP_FOCUS_ID),
                        true,
                    );
                });
            }
            Action::SignOut => {
                self.backend.send(Command::SignOut);
                self.show_friends_panel = false;
                self.history = vec![Page::Home];
                self.history_index = 0;
            }
            Action::ToggleSidebar => {
                self.settings.sidebar_visible = !self.settings.sidebar_visible;
                self.settings_dirty = true;
            }
            Action::ToggleQueuePanel => {
                self.show_queue_panel = !self.show_queue_panel;
                if self.show_queue_panel {
                    self.show_lyrics_panel = false;
                    self.show_friends_panel = false;
                    self.refresh_queue(true);
                }
            }
            Action::ToggleLyricsPanel => {
                self.leave_lyrics_fullscreen(ctx);
                self.show_lyrics_panel = !self.show_lyrics_panel;
                if self.show_lyrics_panel {
                    self.show_queue_panel = false;
                    self.show_friends_panel = false;
                    self.lyrics_following = true;
                    self.lyrics_line_shown = None;
                    self.request_lyrics();
                }
            }
            Action::ToggleFriendsPanel => {
                self.show_friends_panel = !self.show_friends_panel;
                if self.show_friends_panel {
                    self.show_queue_panel = false;
                    self.show_lyrics_panel = false;
                    self.refresh_friends();
                }
            }
            Action::SetLyricsFullscreen(fullscreen) => {
                if fullscreen && self.lyrics_fullscreen.is_none() {
                    self.lyrics_fullscreen =
                        Some(self.lyrics_fullscreen_restoring.take().unwrap_or_else(|| {
                            ctx.input(|input| input.viewport().fullscreen.unwrap_or(false))
                        }));
                    #[cfg(windows)]
                    {
                        // Winit's undecorated maximized Windows client area is
                        // constrained to the work area, even in fullscreen.
                        // Clear maximization before entering, then restore it
                        // together with the original window mode on exit.
                        self.lyrics_restore_maximized |= self.lyrics_fullscreen == Some(false)
                            && ctx.input(|input| input.viewport().maximized.unwrap_or(false));
                        if self.lyrics_restore_maximized {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                        }
                    }
                    self.lyrics_fullscreen_seen = false;
                    // The queue flag is preserved: an open side panel becomes
                    // the fullscreen queue column instead of vanishing. The
                    // lyrics panel yields, so normal mode never shows both.
                    if !self.show_queue_panel {
                        self.show_lyrics_panel = true;
                    }
                    self.show_friends_panel = false;
                    self.lyrics_following = true;
                    self.lyrics_line_shown = None;
                    self.request_lyrics();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                } else if !fullscreen {
                    self.leave_lyrics_fullscreen(ctx);
                }
            }
            Action::LyricsLineShown(position) => {
                // Escape or navigation may already have left the view earlier
                // in this frame. The returning panel still needs to reposition.
                if self.lyrics_fullscreen.is_some() {
                    self.lyrics_line_shown = Some(position);
                }
            }
            Action::FollowLyrics => {
                self.lyrics_following = true;
                self.lyrics_line_shown = None;
            }
            Action::PauseLyricsFollow => self.lyrics_following = false,
            Action::ToggleLyricsTranslation => {
                self.lyrics_translation_hidden = !self.lyrics_translation_hidden;
                self.lyrics_line_shown = None;
                self.note_session_change();
            }
            Action::RetryLyrics => {
                self.lyrics_retries = 0;
                self.request_lyrics();
            }
            Action::ToggleDevicesPopup => {
                self.show_devices = !self.show_devices;
                if self.show_devices {
                    self.refresh_devices();
                    // Receivers waiting on the network are invisible to the
                    // Web API, so look for them ourselves.
                    self.backend.send(Command::DiscoverReceivers);
                }
            }
            Action::CheckForUpdates => self.check_for_updates(true),
            Action::ShowUpdate => {
                self.show_update = true;
                // The check that finds a release says whether this copy can
                // install it; one that didn't (a demo badge) checks again.
                if self.update_support.is_none() {
                    self.check_for_updates(false);
                }
            }
            Action::DownloadUpdate => {
                if matches!(
                    self.update_download,
                    crate::updates::DownloadState::Idle | crate::updates::DownloadState::Failed(_)
                ) && let Some(release) = self.update.clone()
                {
                    self.update_download = crate::updates::DownloadState::Downloading {
                        received: 0,
                        total: 0,
                    };
                    self.backend.send(Command::DownloadUpdate {
                        release,
                        source: self.update_source.clone(),
                    });
                }
            }
            Action::InstallUpdate => {
                if matches!(
                    self.update_download,
                    crate::updates::DownloadState::Ready(_)
                ) && let crate::updates::DownloadState::Ready(prepared) = std::mem::replace(
                    &mut self.update_download,
                    crate::updates::DownloadState::Installing,
                ) {
                    self.backend.send(Command::InstallUpdate {
                        prepared,
                        arguments: self.update_restart_arguments.clone(),
                    });
                }
            }
            Action::SetLibraryDownloaded(downloaded) => {
                self.settings.library_downloaded = downloaded;
                self.mark_settings_dirty();
            }
            Action::SetLibraryByYou(by_you) => {
                self.settings.library_by_you = by_you;
                self.mark_settings_dirty();
            }
            Action::SetLibraryMixedSort(sort) => {
                self.settings.library_mixed_sort = sort;
                self.mark_settings_dirty();
            }
            Action::SetLibrarySort { shelf, sort } => {
                if sort.supports(shelf) {
                    self.settings.library_sort.insert(shelf, sort);
                    match shelf {
                        crate::settings::LibraryShelf::Albums => self.library.albums.error = None,
                        crate::settings::LibraryShelf::Artists => self.library.artists.error = None,
                        crate::settings::LibraryShelf::Podcasts => self.library.shows.error = None,
                        crate::settings::LibraryShelf::Playlists => {}
                    }
                    self.mark_settings_dirty();
                }
            }
            Action::SetLibraryGrid(grid) => {
                self.settings.sidebar_grid = grid;
                self.mark_settings_dirty();
            }
            Action::ToggleLibraryFolder(id) => {
                if self.collapsed_folders.contains(&id) {
                    self.collapsed_folders.retain(|held| held != &id);
                } else {
                    self.collapsed_folders.push(id);
                }
                self.session_dirty = true;
            }
            Action::ArrangeLibrary {
                pinned,
                playlist_order,
            } => {
                self.settings.liked_songs_pinned = pinned
                    .iter()
                    .any(|key| key == crate::settings::LIKED_SONGS_KEY);
                self.settings.pinned_contexts = pinned;
                if let Some(order) = playlist_order {
                    // Spotify doesn't let apps change the playlist order it
                    // keeps, so a drag in that order starts a local one.
                    if crate::ui::sidebar::selected_sort(
                        self,
                        crate::settings::LibraryShelf::Playlists,
                    ) == crate::settings::LibrarySort::Spotify
                    {
                        self.toast(gettext(
                            self.locale,
                            "Spotify doesn't let apps reorder your playlists, so this order is saved on this computer",
                        ));
                    }
                    self.settings.sidebar_order = order;
                    self.settings.library_sort.insert(
                        crate::settings::LibraryShelf::Playlists,
                        crate::settings::LibrarySort::Local,
                    );
                }
                self.settings
                    .sidebar_order
                    .retain(|key| !self.settings.pinned_contexts.contains(key));
                self.mark_settings_dirty();
            }
            Action::SetTheme(choice) => {
                self.settings.theme = choice;
                self.settings.custom_theme = None;
                self.settings.custom_theme_cache = None;
                self.settings.dynamic_theme = false;
                self.mark_settings_dirty();
                ctx.set_theme(self.theme_preference());
                self.apply_theme(ctx);
            }
            Action::SetCoverTheme => {
                // Light or dark stays as last chosen: the cover only colours
                // it.
                self.settings.custom_theme = None;
                self.settings.custom_theme_cache = None;
                self.settings.dynamic_theme = true;
                self.mark_settings_dirty();
                ctx.set_theme(self.theme_preference());
                self.apply_theme(ctx);
            }
            Action::SetLanguage(choice) => {
                self.settings.language = choice;
                self.locale = choice.resolve();
                self.mark_settings_dirty();
                ctx.request_repaint();
            }
            Action::SetCustomTheme(filename) => {
                if let Some(theme) = self.custom_themes.find(&filename) {
                    self.settings.custom_theme_cache = Some(theme.clone());
                    self.settings.custom_theme = Some(filename);
                    self.settings.dynamic_theme = false;
                    self.mark_settings_dirty();
                    ctx.set_theme(self.theme_preference());
                    self.apply_theme(ctx);
                }
            }
            Action::SetPairTheme(base, filename) => {
                // A file that is no longer listed changes nothing.
                let listed = filename
                    .as_deref()
                    .map(|filename| self.custom_themes.find(filename));
                if listed.is_none_or(|theme| theme.is_some())
                    && self.settings.theme_pair.set(base, listed.flatten())
                {
                    self.mark_settings_dirty();
                    self.apply_theme(ctx);
                }
            }
            Action::ReloadThemes => {
                let waker = Waker::default();
                waker.attach(ctx);
                self.load_custom_themes(&waker);
            }
            Action::OpenThemesFolder => {
                self.backend.send(Command::OpenThemesFolder);
            }
            Action::SettingsChanged => {
                self.settings_dirty = true;
                ctx.set_theme(self.theme_preference());
            }
            Action::SetStartWithComputer(start) => {
                self.autostart_wanted = Some(start);
                if !self.autostart_busy {
                    self.send_autostart(crate::backend::AutostartRequest::Set(start));
                }
            }
            Action::ListOutputDevices => {
                // An earlier list stays on screen until the new one arrives.
                if !self.output_devices.is_loading() {
                    if self.output_devices.get().is_none() {
                        self.output_devices = Loadable::Loading;
                    }
                    self.backend.send(Command::ListOutputDevices);
                }
            }
            Action::SetAudioDevice(device) => {
                if self.settings.audio_device != device {
                    self.settings.audio_device = device;
                    self.mark_settings_dirty();
                    // The output is chosen when local playback starts, so
                    // it restarts on the new one, keeping its place.
                    self.apply(Action::RestartEngine, ctx);
                }
            }
            Action::StartSoloistSetup => {
                self.soloist_setup_optional = self.settings.soloist_enabled
                    && self.soloist_onboarding == crate::settings::SoloistOnboarding::Complete;
                self.soloist_onboarding = crate::settings::SoloistOnboarding::Setup;
                self.soloist_setup_chosen = true;
                self.soloist_give_up();
                self.save_session();
            }
            Action::LeaveSoloistSetup => {
                self.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
                self.soloist_setup_optional = false;
                self.save_session();
            }
            Action::EnableSoloist => {
                self.apply(Action::StartSoloistSetup, ctx);
                self.apply(Action::SetSoloist(true), ctx);
            }
            Action::FinishSoloistSetup => {
                if self.settings.soloist_enabled
                    && matches!(self.soloist_status, crate::soloist::Status::Ready { .. })
                    && self.soloist_device_id.is_some()
                {
                    self.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
                    self.save_session();
                }
            }
            Action::UseBuiltInPlayer => {
                if self.settings.soloist_enabled {
                    self.apply(Action::SetSoloist(false), ctx);
                }
                self.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
                self.save_session();
                self.apply(Action::EnablePlayback, ctx);
            }
            Action::SetSoloist(enabled) => {
                if enabled && self.settings.soloist_enabled && !self.soloist_waiting() {
                    return;
                }
                self.clear_soloist_target();
                self.queued_play = None;
                self.clear_play_pending();
                self.supersede_play_search();
                self.settings.soloist_enabled = enabled;
                self.soloist_audio = false;
                // The old process's formats must not outlive it.
                self.soloist_streams.clear();
                self.mark_settings_dirty();
                self.soloist_select = enabled;
                self.soloist_update = None;
                self.soloist_retries = 0;
                self.soloist_resume &= enabled;
                self.soloist_give_up();
                self.soloist_status_at = Instant::now();
                let key = if enabled {
                    self.soloist_key.trim().to_owned()
                } else {
                    std::mem::take(&mut self.soloist_key)
                };
                self.soloist_status = if enabled {
                    crate::soloist::Status::Starting
                } else {
                    crate::soloist::Status::Off
                };
                self.backend.send(Command::Soloist {
                    enabled,
                    key: (!key.trim().is_empty()).then_some(key),
                    prefs: self.soloist_prefs(),
                });
            }
            Action::RetrySoloist => {
                // Stops whatever is left first: a player that is only slow
                // still runs, and starting it again would change nothing.
                self.soloist_streams.clear();
                self.backend.send(Command::Soloist {
                    enabled: false,
                    key: None,
                    prefs: self.soloist_prefs(),
                });
                self.apply(Action::SetSoloist(true), ctx);
            }
            Action::RestartEngine => {
                self.save_settings();
                let config = engine_config(
                    &self.dirs,
                    &self.settings,
                    self.applied_proxy.clone(),
                    std::sync::Arc::clone(&self.tap),
                    std::sync::Arc::clone(&self.eq),
                    std::sync::Arc::clone(&self.mix),
                );
                self.backend.send(Command::RestartEngine(config));
                if self.local_ready {
                    self.toast(gettext(self.locale, "Restarting local playback"));
                }
            }
            Action::ShowWindow => {
                if self.window_hidden {
                    // No window exists; the outer loop creates one.
                    self.wants_show = true;
                } else if fastframe_shell::window::raise_on_compositor() {
                    // Wayland drops a window's own request for focus; niri
                    // focuses it on request, switching to its workspace.
                } else {
                    // A minimized window has to be restored before it can be
                    // focused: Focus alone leaves it in the Dock, and the
                    // platform draws no frames while it is down there, so
                    // nothing arrives to ask a second time.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
            Action::HideWindow => {
                if self
                    .tray
                    .as_ref()
                    .is_some_and(fastframe_tray::Tray::is_shown)
                {
                    self.hide_intent = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Action::EnablePlayback => {
                let free = self
                    .user
                    .as_ref()
                    .and_then(|user| user.product.as_deref())
                    .is_some_and(|product| product != "premium");
                if free {
                    self.toast_error(gettext(self.locale, "Local playback needs Spotify Premium"));
                } else if !self.local_ready
                    && !matches!(
                        self.local_playback,
                        LocalPlayback::Authorizing
                            | LocalPlayback::Connecting
                            | LocalPlayback::WaitingForNetwork
                    )
                {
                    self.settings.playback_authorized = true;
                    self.settings_dirty = true;
                    // The backend tries a saved grant first; the browser
                    // toast follows `LocalPlayback::Authorizing` (#818).
                    self.backend.send(Command::AuthorizePlayback);
                }
            }
            Action::RequestPlayCounts(uri) => self.request_play_counts(&uri),
            Action::SetPrereleaseSaved { uri, saved } => {
                if self.local_ready {
                    for page in self.album_pages.values_mut() {
                        if let Some(data) = &mut page.prerelease
                            && data.uri == uri
                            && data.saved.is_some()
                            && !data.saving
                        {
                            data.saved = Some(saved);
                            data.saving = true;
                            data.save_error = None;
                            self.backend.send(Command::SetPrereleaseSaved {
                                uri: data.album.uri.clone(),
                                saved,
                                generation: page.generation,
                            });
                            break;
                        }
                    }
                }
            }
            Action::OpenUrl(url) => {
                // Open links off the UI thread with the platform-specific
                // launcher used elsewhere in the app.
                std::thread::spawn(move || {
                    if let Err(error) = crate::opener::open(&url) {
                        log::warn!("unable to open {url}: {error}");
                    }
                });
            }
            Action::SetStatsPeriod(period) => {
                self.stats_period = period;
                self.stats_clear_armed = false;
            }
            Action::ClearStats(confirmed) => {
                if confirmed && self.stats_clear_armed {
                    // A play still counting must not come back after this.
                    self.listening = None;
                    self.stats_loading = None;
                    self.stats.clear();
                    self.save_stats();
                }
                self.stats_clear_armed = !confirmed && !self.stats_clear_armed;
            }
            Action::ShowCredits { uri, title } => self.show_credits(uri, title),
            Action::SmartShuffle(source) => self.start_smart_shuffle(source, true),
            Action::SmartShuffleAgain => self.shuffle_again(),
            Action::SmartShufflePlay(index) => self.play_smart_shuffle(index),
            Action::SmartShuffleRemove(uri) => self.remove_from_smart_shuffle(uri),
            Action::ClearPlayHistory => {
                self.storage_usage.invalidate();
                self.plays.clear();
                self.plays.save(&self.files, &self.dirs.history_file());
                // A play still counting must not come back after this.
                self.listening = None;
                self.stats_loading = None;
                self.stats.clear();
                self.save_stats();
                self.rebuild_recents();
                self.toast(gettext(self.locale, "Play history cleared"));
            }
            Action::Downloads(action) => self.apply_download(action),
            Action::ClearAudioCache => {
                if !self.clearing_audio_cache {
                    self.clearing_audio_cache = true;
                    self.backend.send(Command::ClearAudioCache);
                }
            }
            Action::ClearArtCache => {
                self.storage_usage.invalidate();
                match self.backend.art().clear_disk_cache() {
                    Ok(bytes) => {
                        ctx.forget_all_images();
                        // The media controls hold a path into what was just
                        // deleted; forget it, or the next sync hands the system
                        // a file that is no longer there.
                        self.media_art = None;
                        self.toast(
                            // Translators: {size} is a size in megabytes, such as 12.5.
                            gettext(self.locale, "Cleared {size} MB of artwork")
                                .replace("{size}", &format!("{:.1}", bytes as f64 / 1_048_576.0)),
                        );
                    }
                    Err(error) => self.toast_error(
                        // Translators: {error} is an error message.
                        gettext(self.locale, "Couldn't clear artwork: {error}")
                            .replace("{error}", &error.to_string()),
                    ),
                }
            }
            Action::SetCustomTitlebar(custom) => {
                if self.settings.custom_titlebar != custom {
                    self.settings.custom_titlebar = custom;
                    fastframe_titlebar::set_enabled(custom);
                    self.mark_settings_dirty();
                    // Decorations are fixed at creation. Replace only the
                    // native window, keeping the page and playback.
                    self.switch_intent = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Action::SetPodcastSpeed(percent) => self.set_podcast_speed(percent),
            Action::SetSleepTimer(sleep) => self.mix.set_sleep(sleep),
            Action::ToggleEq => {
                self.settings.eq_on = !self.settings.eq_on;
                self.push_eq();
            }
            Action::SetEqBand(band, gain_db) => {
                if let Some(slot) = self.settings.eq_bands_db.get_mut(band) {
                    *slot = gain_db.clamp(-crate::eq::RANGE_DB, crate::eq::RANGE_DB);
                    self.push_eq();
                }
            }
            Action::SetEqPreamp(gain_db) => {
                self.settings.eq_preamp_db =
                    gain_db.clamp(-crate::eq::RANGE_DB, crate::eq::RANGE_DB);
                self.push_eq();
            }
            Action::ApplyUserEqPreset(name) => {
                if let Some(preset) = self
                    .settings
                    .eq_user_presets
                    .iter()
                    .find(|preset| preset.name == name)
                    .cloned()
                {
                    // A preset edited by hand in settings.json stays within
                    // what the equalizer can do.
                    let range = -crate::eq::RANGE_DB..=crate::eq::RANGE_DB;
                    self.settings.eq_preamp_db =
                        preset.preamp_db.clamp(*range.start(), *range.end());
                    self.settings.eq_bands_db = preset
                        .bands_db
                        .map(|band| band.clamp(*range.start(), *range.end()));
                    self.settings.eq_on = true;
                    self.push_eq();
                }
            }
            Action::SaveEqPreset(name) => {
                let name = name.trim();
                if !name.is_empty() {
                    let preset = crate::settings::UserEqPreset {
                        name: name.to_string(),
                        preamp_db: self.settings.eq_preamp_db,
                        bands_db: self.settings.eq_bands_db,
                    };
                    match self
                        .settings
                        .eq_user_presets
                        .iter_mut()
                        .find(|saved| saved.name == name)
                    {
                        Some(saved) => *saved = preset,
                        None => self.settings.eq_user_presets.push(preset),
                    }
                    self.mark_settings_dirty();
                }
            }
            Action::DeleteEqPreset(name) => {
                self.settings
                    .eq_user_presets
                    .retain(|preset| preset.name != name);
                self.mark_settings_dirty();
            }
            Action::ApplyEqPreset(index) => {
                if let Some(preset) = crate::eq::PRESETS.get(index) {
                    self.settings.eq_bands_db = preset.bands_db;
                    self.settings.eq_on = true;
                    self.push_eq();
                }
            }
            Action::SetBalance(balance) => {
                self.settings.balance = balance.clamp(-1.0, 1.0);
                self.push_eq();
            }
            Action::ToggleMono => {
                self.settings.mono = !self.settings.mono;
                self.push_eq();
            }
            // The same request the window's own close button makes, so the
            // close-to-tray setting decides what follows.
            Action::CloseWindow => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::CyclePlayerBarVis => {
                self.settings.player_bar_vis = self.settings.player_bar_vis.next();
                self.settings_dirty = true;
            }
            Action::ChooseLocalFilesFolder => self.backend.choose_local_files_folder(),
            Action::ForgetLocalFilesFolder => self.remove_local_folder(None),
            Action::RemoveLocalFolder(folder) => self.remove_local_folder(Some(&folder)),
            Action::OpenLocalFilesFolder => {
                if let Some(folder) = self.settings.local_folders().into_iter().next() {
                    self.open_folder(folder);
                }
            }
            Action::OpenLocalLibrary(view) => {
                self.local_view = view;
                self.load_local_library();
                self.open(Page::LocalFiles);
            }
            Action::ShowLocal(view) => self.local_view = view,
            Action::Quit => {
                self.quit_requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

#[cfg(test)]
mod tests;
