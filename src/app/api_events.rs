//! Answers to Web API requests, applied to the app's state.

use super::*;

impl App {
    /// Applies an API response to the current page and ignores stale Home data.
    pub(super) fn handle_api(&mut self, mut response: ApiResponse) {
        match &mut response {
            ApiResponse::Playlist {
                id,
                result: Ok(playlist),
                generation,
            } => {
                if self
                    .playlist_pages
                    .get(id)
                    .is_some_and(|page| page.generation == *generation)
                {
                    self.reconcile_playlist_cover(id, &mut playlist.images);
                }
            }
            ApiResponse::MyPlaylists {
                result: Ok(page), ..
            } => {
                for playlist in &mut page.items {
                    self.reconcile_playlist_cover(&playlist.id, &mut playlist.images);
                    // A list read over the playback session names no
                    // owners it could not look up and has no mosaic covers;
                    // the list it replaces keeps showing what it had.
                    if let Some(listed) = self.library_entry(&playlist.id) {
                        playlist.fill_from(listed);
                    }
                }
            }
            _ => {}
        }
        match response {
            ApiResponse::Me(result) => match result {
                Ok(user) => {
                    // Spotify only takes playback commands from Premium
                    // accounts, here or on any device, so a Free account
                    // is told once rather than left pressing play.
                    let free = user
                        .product
                        .as_deref()
                        .is_some_and(|product| product != "premium");
                    if free && !self.premium_notice_shown {
                        self.premium_notice_shown = true;
                        self.dialog = Some(Dialog::PremiumNeeded);
                    }
                    // A new sign-in goes on to this computer's player,
                    // which takes its own approval in the same browser.
                    if std::mem::take(&mut self.enable_playback_after_sign_in)
                        && !free
                        && !self.settings.playback_authorized
                    {
                        self.actions.push(Action::EnablePlayback);
                    }
                    if self.preview_account.as_deref() != Some(user.id.as_str())
                        && self.end_preview()
                        && self.is_connected()
                    {
                        // The list asked for when the session connected
                        // went with the preview.
                        self.load_playlists();
                    }
                    self.preview_account = None;
                    if self.last_account.as_deref() != Some(user.id.as_str()) {
                        self.last_account = Some(user.id.clone());
                        self.session_dirty = true;
                    }
                    let due = std::mem::take(&mut self.account_caches_due);
                    let changed = self.user_id() != Some(user.id.as_str());
                    if changed {
                        self.rootlist = self
                            .rootlist_cache
                            .as_ref()
                            .filter(|cached| cached.account_id == user.id)
                            .map(|cached| cached.entries.clone())
                            .unwrap_or_default();
                        self.editable_by_grant.clear();
                    }
                    if changed || due {
                        self.request_account_caches();
                    }
                    self.user = Some(user);
                    let page = self.page().clone();
                    self.ensure_loaded(page);
                    self.confirm_previewed_pages();
                    if let Some(now) = self.now_playing() {
                        self.request_contains(vec![now.uri]);
                    }
                }
                Err(error) => {
                    if matches!(
                        error,
                        crate::api::ApiError::SignInExpired {
                            api_source: crate::api::ApiSource::Shared
                        }
                    ) && self.web_app.is_some()
                    {
                        // Spotify refused the shared grant; the personal app
                        // carries the session on its own.
                    } else if matches!(error, crate::api::ApiError::SignInExpired { .. }) {
                        self.auth = AuthStatus::Failed(
                            gettext(
                                self.locale,
                                "Your Spotify sign-in expired. Please sign in again.",
                            )
                            .into_owned(),
                        );
                    } else {
                        self.toast_error(
                            // Translators: {error} is an error message.
                            gettext(self.locale, "Couldn't load your profile: {error}")
                                .replace("{error}", &error.to_string()),
                        );
                    }
                }
            },
            ApiResponse::Devices(result) => {
                self.devices_loading = false;
                self.devices_fetched_at = Some(Instant::now());
                self.devices_failed = result.is_err();
                self.devices_failure = result.as_ref().err().map(DeviceReadFailure::from_error);
                self.devices_failed_at = result.as_ref().err().map(|_| Instant::now());
                match result {
                    Ok(devices) => {
                        self.devices = devices;
                        self.bind_soloist_device();
                        self.control_devices_stale = true;
                        if let Some((name, since)) = self.pending_transfer_to.clone() {
                            // The receiver's own id keeps another device of the
                            // same name from taking over. A rescan can drop the
                            // receiver; then the name has to do.
                            let ids: Vec<_> = self
                                .receivers
                                .iter()
                                .filter(|receiver| receiver.name == name)
                                .filter_map(|receiver| receiver.device_id.clone())
                                .collect();
                            let matching = self
                                .devices
                                .iter()
                                .find(|device| {
                                    device.name == name
                                        && (ids.is_empty()
                                            || device
                                                .id
                                                .as_ref()
                                                .is_some_and(|id| ids.contains(id)))
                                })
                                .and_then(|device| device.id.clone());
                            if let Some(id) = matching {
                                self.pending_transfer_to = None;
                                let play = self.activating_play
                                    || self.now_playing().is_some_and(|now| now.playing);
                                self.transfer_remote(id, play);
                            } else if since.elapsed() > Duration::from_secs(20) {
                                self.pending_transfer_to = None;
                            } else {
                                self.devices_fetched_at = None;
                            }
                        }
                        self.check_waking_device_listed();
                        if self.waking_device.is_none()
                            && self
                                .selected_device
                                .as_deref()
                                .is_some_and(|selected| !self.device_offered(selected))
                        {
                            self.selected_device = self.soloist_when_idle();
                        }
                        if let Some(check) = self.gone_device_check.take() {
                            self.settle_gone_device_check(check);
                        }
                    }
                    Err(error) => match self.gone_device_check.take() {
                        // A play waiting on this list fails with its own
                        // error, which now carries the failed list's hint.
                        Some(check) => self.play_failed(check.error),
                        // The switch is tried again whatever the list says.
                        None if self.waking_device.is_some() => {}
                        None => self.toast_error(
                            // Translators: {error} is an error message.
                            gettext(self.locale, "Couldn't list devices: {error}")
                                .replace("{error}", &error.to_string()),
                        ),
                    },
                }
            }
            ApiResponse::PlaybackState { seq, result } => {
                if seq != self.remote_poll_seq {
                    // An older poll finishing late describes the past.
                    return;
                }
                self.remote_poll_pending = false;
                match result {
                    Ok(mut state) => {
                        if let Some(pushed) = &self.pushed_remote_volume
                            && state
                                .as_ref()
                                .and_then(|state| state.device.as_ref())
                                .and_then(|device| device.id.as_deref())
                                .is_some_and(|id| id != pushed.device_id)
                        {
                            self.pushed_remote_volume = None;
                        }
                        // A poll sent before the push read the volume from
                        // before it, and a volume-only push asks for no poll.
                        if let Some(pushed) = &self.pushed_remote_volume
                            && seq <= pushed.poll_seq
                            && let Some(device) =
                                state.as_mut().and_then(|state| state.device.as_mut())
                        {
                            device.volume_percent = Some(pushed.percent);
                        }
                        self.reconcile_remote_volume(seq, state.as_ref());
                        let previous_uri = self.remote.as_ref().and_then(|remote| {
                            remote
                                .state
                                .item
                                .as_ref()
                                .map(|item| item.uri().to_string())
                        });
                        let previous_shuffle = self
                            .remote
                            .as_ref()
                            .map(|remote| remote.state.shuffle_state);
                        // Not where it already played when the wait began: a
                        // poll from before the switch says no more than that.
                        if let Some(device) = state.as_ref().and_then(playing_device)
                            && self
                                .waking_device
                                .as_ref()
                                .is_some_and(|waking| waking.playing_on.as_deref() != Some(device))
                        {
                            self.stop_waking_for(device);
                        }
                        if self.takeover_after_poll.is_none_or(|before| seq > before) {
                            self.check_takeover(state.as_ref());
                        }
                        self.remote = state.map(|state| RemoteSnapshot {
                            state,
                            received_at: Instant::now(),
                        });
                        if let (Some(previous), Some(current)) = (
                            previous_shuffle,
                            self.remote
                                .as_ref()
                                .map(|remote| remote.state.shuffle_state),
                        ) && previous != current
                            && self
                                .shuffle_set_at
                                .is_none_or(|at| at.elapsed() > Duration::from_secs(5))
                        {
                            // Accept shuffle changes from another device.
                            self.shuffle_wanted = current;
                        }
                        if let Some(context) = self
                            .remote
                            .as_ref()
                            .and_then(|remote| remote.state.context.as_ref())
                            .map(|context| context.uri.clone())
                        {
                            // Ignore the old context while a takeover settles.
                            let stale = self.assumed_context.as_ref().is_some_and(|assumed| {
                                assumed.at.elapsed() < ASSUMED_CONTEXT_HOLD
                                    && assumed.uri != context
                            });
                            if !stale {
                                self.note_recent_context(&context);
                            }
                        }
                        let uri = self.remote.as_ref().and_then(|remote| {
                            remote
                                .state
                                .item
                                .as_ref()
                                .map(|item| item.uri().to_string())
                        });
                        self.reconcile_remote_track_intent(seq, uri.as_deref());
                        if let Some(remote) = &self.remote
                            && let Some(device) = &remote.state.device
                            && device.id.is_some()
                            && let Some(known) =
                                self.devices.iter_mut().find(|known| known.id == device.id)
                        {
                            known.is_active = true;
                            known.volume_percent = device.volume_percent;
                        }
                        if let Some((wanted, _)) = self.optimistic_playing
                            && self
                                .remote
                                .as_ref()
                                .is_some_and(|remote| remote.state.is_playing == wanted)
                        {
                            self.optimistic_playing = None;
                        }
                        if uri != previous_uri {
                            self.on_now_playing_changed();
                        }
                    }
                    Err(error) => log::debug!("playback state unavailable: {error}"),
                }
            }
            ApiResponse::Queue { seq, mut result } => {
                if seq != self.queue_seq {
                    // A newer request supersedes this response.
                    return;
                }
                if let Ok(fetched) = &mut result {
                    self.drop_queue_padding(fetched);
                }
                // Partial reads and read failures must preserve optimistic
                // additions while Spotify is still accepting their writes.
                let writing_queue = self
                    .pending_queue_batches
                    .values()
                    .any(|target| *target == self.target());
                if writing_queue
                    || result
                        .as_ref()
                        .is_ok_and(|fetched| self.queue_fetch_is_stale(fetched))
                {
                    // Keep the optimistic queue and retry after a stale
                    // response. Accept Spotify's state after the retry limit.
                    self.queue_stale_retries = self.queue_stale_retries.saturating_add(1);
                    self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
                    return;
                }
                self.queue_stale_retries = 0;
                if result.is_ok() {
                    self.queue_cleared = None;
                    self.queue_shuffle_pending = None;
                    self.queue_reorder_pending = None;
                    self.queue_removed = None;
                }
                self.queue = Loadable::from_result(result);
                self.reconcile_pending_queue();
                if let Some(queue) = self.queue.get() {
                    let uris: Vec<String> = queue
                        .queue
                        .iter()
                        .map(|item| item.uri().to_string())
                        .collect();
                    self.request_contains(uris);
                }
            }
            ApiResponse::RecentlyPlayed {
                who,
                generation,
                limit,
                result,
            } => match who {
                RecentsFor::Home => {
                    if generation != self.home.generation {
                        return;
                    }
                    if let Ok(page) = &result {
                        self.note_recent_contexts(&page.items);
                    }
                    let items = result
                        .as_ref()
                        .map(|page| page.items.clone())
                        .map_err(|error| error.to_string());
                    let changed = items.is_ok();
                    self.home.refresh_failed |= !changed;
                    self.home.recently_played.refresh(items);
                    self.home_answered(changed);
                }
                RecentsFor::Panel => {
                    if generation != self.recents_generation {
                        return;
                    }
                    self.recents.loading = false;
                    self.recents.loaded_once = true;
                    match result {
                        Ok(page) => self.absorb_recents(page, limit),
                        Err(error) => self.recents.error = Some(error.to_string()),
                    }
                }
            },
            ApiResponse::TopTracks {
                period,
                offset,
                full,
                generation,
                result,
            } => {
                let idx = period.index();
                if full {
                    if generation != self.home.top_songs_generations[idx] {
                        return;
                    }
                    match result {
                        Ok(page) => {
                            let received = page.items.len() as u32;
                            let tracks = page.items;
                            let uris: Vec<String> =
                                tracks.iter().map(|track| track.uri.clone()).collect();
                            self.request_contains(uris);
                            if offset == 0 {
                                self.home.top_songs_by_period[idx] = Loadable::Loaded(tracks);
                            } else if let Some(current) =
                                self.home.top_songs_by_period[idx].get_mut()
                            {
                                current.extend(tracks);
                            }
                            if self.home.top_tracks_by_period[idx].get().is_none()
                                && let Some(loaded) = self.home.top_songs_by_period[idx].get()
                            {
                                let preview = loaded.iter().take(20).cloned().collect();
                                self.home.top_tracks_by_period[idx] = Loadable::Loaded(preview);
                                if self.home.top_period == period {
                                    self.home.top_tracks =
                                        self.home.top_tracks_by_period[idx].clone();
                                }
                            }
                            if page.next.is_some() && received > 0 && offset + received < 100 {
                                self.backend.api(ApiRequest::TopTracks {
                                    period,
                                    offset: offset + received,
                                    full: true,
                                    generation,
                                });
                            } else {
                                self.home.top_songs_by_period_loading[idx] = false;
                                self.home.top_songs_by_period_complete[idx] = true;
                            }
                            if self.home.top_period == period {
                                self.home.top_songs = self.home.top_songs_by_period[idx].clone();
                                self.home.top_songs_loading =
                                    self.home.top_songs_by_period_loading[idx];
                                self.home.top_songs_complete =
                                    self.home.top_songs_by_period_complete[idx];
                            }
                        }
                        Err(error) => {
                            self.home.top_songs_by_period[idx].refresh(Err::<Vec<Track>, _>(error));
                            self.home.top_songs_by_period_loading[idx] = false;
                            if self.home.top_period == period {
                                self.home.top_songs = self.home.top_songs_by_period[idx].clone();
                                self.home.top_songs_loading = false;
                            }
                        }
                    }
                } else {
                    if generation != self.home.top_tracks_generations[idx] {
                        return;
                    }
                    match result {
                        Ok(page) => {
                            let tracks = page.items;
                            let seeds: Vec<String> = tracks
                                .iter()
                                .filter_map(|track| track.id.clone())
                                .take(5)
                                .collect();
                            if seeds.is_empty() {
                                // Nothing to seed recommendations with: an empty
                                // shelf is hidden, where one never asked for would
                                // show its loading rows for good.
                                if generation == self.home.generation
                                    && self.home.recommendations.get().is_none()
                                {
                                    self.home.recommendations = Loadable::Loaded(Vec::new());
                                }
                            } else if generation == self.home.generation {
                                if self.home.recommendations.get().is_none() {
                                    self.home.recommendations = Loadable::Loading;
                                }
                                self.backend.api(ApiRequest::Recommendations {
                                    seed_tracks: seeds,
                                    seed_artists: Vec::new(),
                                    generation,
                                });
                            }
                            let uris: Vec<String> =
                                tracks.iter().map(|track| track.uri.clone()).collect();
                            self.request_contains(uris);
                            self.home.top_tracks_by_period[idx] = Loadable::Loaded(tracks.clone());
                            if self.home.top_period == period {
                                self.home.top_tracks = Loadable::Loaded(tracks);
                            }
                            if generation == self.home.generation {
                                self.home_answered(true);
                            } else {
                                self.store_home_cache();
                            }
                        }
                        Err(error) => {
                            self.home.top_tracks_by_period[idx]
                                .refresh(Err::<Vec<Track>, _>(error.to_string()));
                            if self.home.top_period == period
                                && offset == 0
                                && self.home.top_tracks.get().is_none()
                            {
                                self.home.top_tracks = Loadable::Failed(error.to_string());
                            }
                            if generation == self.home.generation {
                                self.home.refresh_failed = true;
                                self.home_answered(false);
                            }
                        }
                    }
                }
            }
            ApiResponse::TopArtists { generation, result } => {
                if generation != self.home.generation {
                    return;
                }
                let changed = result.is_ok();
                self.home.refresh_failed |= !changed;
                self.home.top_artists.refresh(result);
                self.home_answered(changed);
            }
            ApiResponse::Recommendations { generation, result } => {
                if generation != self.home.generation {
                    return;
                }
                if let Ok(tracks) = &result {
                    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
                    self.request_contains(uris);
                }
                self.receive_recommendations(result);
            }
            ApiResponse::MadeForYou {
                generation,
                personalized,
                result,
                top_mixes,
                home,
            } => {
                if generation != self.home.made_for_you_generation {
                    return;
                }
                let changed = result.is_ok();
                self.home.refresh_failed |= !changed;
                if changed {
                    self.home.made_for_you_personalized = personalized;
                }
                self.home.made_for_you.refresh(result);
                self.home.top_mixes.refresh(top_mixes);
                self.home.shelves.refresh(home);
                if self.home.made_for_you_loading {
                    self.home.made_for_you_loading = false;
                    self.home_answered(changed);
                }
            }
            ApiResponse::NewReleases { generation, result } => {
                if generation != self.home.new_releases_generation {
                    return;
                }
                let changed = result.is_ok();
                self.home.refresh_failed |= !changed;
                self.home.new_releases.refresh(result);
                if self.home.new_releases_loading {
                    self.home.new_releases_loading = false;
                    self.home_answered(changed);
                }
                if *self.page() == Page::NewReleases {
                    self.load_new_release_page(false);
                }
            }
            ApiResponse::NewReleaseTracks { generation, result } => {
                if generation != self.home.new_release_tracks_generation {
                    return;
                }
                if let Ok(tracks) = &result {
                    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
                    self.request_contains(uris);
                }
                self.home.new_release_tracks.refresh(result);
            }
            ApiResponse::HiddenSongs { generation, result } => {
                if generation != self.hidden_songs_generation {
                    return;
                }
                match result {
                    Ok(pairs) => {
                        let mut hidden: HashMap<String, HashSet<String>> = HashMap::new();
                        for (playlist, track) in pairs {
                            hidden.entry(playlist).or_default().insert(track);
                        }
                        self.hidden_songs = hidden;
                        self.hidden_songs_revision = self.hidden_songs_revision.wrapping_add(1);
                    }
                    Err(error) => {
                        log::warn!("could not read the hidden songs: {error}");
                        self.hidden_songs_requested = false;
                    }
                }
            }
            ApiResponse::HiddenInPlaylistSet {
                playlist_uri,
                track_uri,
                hidden,
                result: Err(error),
            } => {
                // Spotify turned the change away: the row goes back.
                self.mark_hidden(&playlist_uri, &track_uri, !hidden);
                self.toast_error(error.to_string());
            }
            ApiResponse::HiddenInPlaylistSet { .. } => {}
            // A reload reads the playlists from the top again under a new
            // generation, so a page any earlier load asked for no longer
            // continues the list, whatever its offset. Within one load, only
            // the later page on its way is taken, and only once.
            ApiResponse::MyPlaylists {
                offset, generation, ..
            } if generation != self.library.playlists_generation
                || (offset > 0 && self.library.playlists_asked != Some(offset)) => {}
            ApiResponse::MyPlaylists { offset, result, .. } => match result {
                Ok(page) => {
                    self.library.playlists_asked = None;
                    let next_offset = page.next_offset();
                    let shown = match &mut self.library.playlists_incoming {
                        Some(incoming) => {
                            incoming.extend(page.items);
                            false
                        }
                        None => {
                            match &mut self.library.playlists {
                                Loadable::Loaded(existing) if offset > 0 => {
                                    existing.extend(page.items)
                                }
                                slot => *slot = Loadable::Loaded(page.items),
                            }
                            true
                        }
                    };
                    self.library.playlists_next = next_offset;
                    if next_offset.is_some() {
                        self.load_more(Page::Home);
                        if self.library.playlists_asked.is_none() {
                            // Offline, the next page was not asked for. The
                            // load ends with what is shown, and the network
                            // coming back reads the list again.
                            let library = &mut self.library;
                            library.playlists_incoming = None;
                            library.playlists_loading_since = None;
                            library.playlists_retry_at = Some(Instant::now());
                        }
                    } else {
                        let generation = self.library.playlists_generation;
                        let library = &mut self.library;
                        if let Some(mut incoming) = library.playlists_incoming.take() {
                            if !library.playlists_over_session
                                && let Some(shown) = library.playlists.get()
                            {
                                keep_spotify_playlists(shown, &mut incoming);
                            }
                            library.playlists = Loadable::Loaded(incoming);
                        }
                        library.playlists_whole = true;
                        library.playlists_loading_since = None;
                        // This load was asked for after these changes were
                        // confirmed, so its list tells of them itself.
                        library
                            .playlists_edits
                            .retain(|edit| edit.settled_by.is_none_or(|by| by > generation));
                        // Load folder order after all playlists arrive.
                        self.read_rootlist();
                    }
                    if shown || next_offset.is_none() {
                        self.apply_playlist_edits();
                        self.fill_blank_playlists();
                        self.note_listed_playlists();
                    }
                    if next_offset.is_none() {
                        self.store_library_cache();
                    }
                }
                Err(error) => {
                    let library = &mut self.library;
                    library.playlists_asked = None;
                    library.playlists_loading_since = None;
                    let refreshing = library.playlists_incoming.take().is_some();
                    if matches!(
                        error,
                        crate::api::ApiError::RateLimited | crate::api::ApiError::Network(_)
                    ) || error.status().is_some_and(|status| status >= 500)
                    {
                        library.playlists_retry_at = Some(Instant::now() + PLAYLISTS_RETRY);
                    }
                    if refreshing {
                        // The list shown stays; it is read again later.
                        log::warn!("could not refresh the playlist list: {error}");
                    } else if offset == 0 {
                        library.playlists = Loadable::Failed(error.to_string());
                    } else {
                        self.toast_error(
                            // Translators: {error} is an error message.
                            gettext(self.locale, "Couldn't load more playlists: {error}")
                                .replace("{error}", &error.to_string()),
                        );
                    }
                }
            },
            ApiResponse::Playlist {
                id,
                generation,
                mut result,
            } => {
                if self
                    .playlist_pages
                    .get(&id)
                    .is_none_or(|page| page.generation != generation || page.pending_writes > 0)
                {
                    return;
                }
                let stale_write_snapshot = self.playlist_pages.get_mut(&id).is_some_and(|page| {
                    let Some(expected) = page.optimistic_snapshot.as_deref() else {
                        return false;
                    };
                    let reported = result
                        .as_ref()
                        .ok()
                        .and_then(|playlist| playlist.snapshot_id.as_deref());
                    if reported == Some(expected) {
                        page.optimistic_snapshot = None;
                        page.snapshot_rechecks = 0;
                        page.snapshot_recheck_at = None;
                        false
                    } else if result.is_ok() {
                        page.snapshot_rechecks = page.snapshot_rechecks.saturating_add(1);
                        true
                    } else {
                        false
                    }
                });
                if stale_write_snapshot {
                    let page = self.playlist_pages.get_mut(&id).unwrap();
                    if page.snapshot_rechecks <= 3 {
                        // Spotify's metadata lags a write by a moment: ask
                        // again shortly rather than at once.
                        page.snapshot_recheck_at = Some(Instant::now() + PLAYLIST_SNAPSHOT_RECHECK);
                        return;
                    }
                    if !page.items.items.is_empty() || page.playlist.get().is_some() {
                        // Still lagging: keep the rows the write shows.
                        page.refresh_after_write = false;
                        page.items.loading = false;
                        return;
                    }
                    // A page that shows neither rows nor a header, such as a
                    // playlist just created with its songs, has nothing to
                    // keep: stop waiting and show what Spotify reports.
                    page.optimistic_snapshot = None;
                    page.snapshot_rechecks = 0;
                    page.snapshot_recheck_at = None;
                }
                if let Ok(playlist) = &mut result {
                    self.learn_blend_members(&playlist.blend_members);
                    // A header read over the streaming session lacks what
                    // the Web API gave: the account's own name, and the
                    // library list's public flag, owner name, and cover.
                    if playlist.owner.display_name.is_none() {
                        playlist.owner.display_name = self.own_name(playlist.owner.id.as_deref());
                    }
                    // The owner's avatar comes from the profile view only
                    // the session can ask, so whoever owns the page shown
                    // is asked about once, next to the names already being
                    // resolved for the songs' adders.
                    if let Some(owner) = playlist.owner.id.clone().filter(|owner| !owner.is_empty())
                    {
                        self.request_user_names(vec![owner]);
                    }
                    if let Some(listed) = self.library_entry(&id) {
                        playlist.fill_from(listed);
                    }
                    if let Some(image) = pick_image(&playlist.images, 64) {
                        self.tint_for(Some(image));
                    }
                    // A new playlist's cover is Spotify's mosaic of its first
                    // songs, made once they are in. The library list, which
                    // had none to show at its creation, takes it too, also in
                    // a refresh still coming in. A cover being uploaded waits
                    // for its confirmation: until then the header can show the
                    // upload's temporary copy.
                    if !playlist.images.is_empty()
                        && !self.cover_uploads.contains_key(id.as_str())
                        && !self.uploaded_covers.contains_key(id.as_str())
                    {
                        self.fill_blank_library_cover(&id, &playlist.images);
                    }
                    // The session's header never carries that mosaic, and
                    // Spotify makes it a moment after the songs are in, so a
                    // playlist of one's own with songs and no cover asks the
                    // Web API for it, a few times.
                    let own = playlist
                        .owner
                        .id
                        .as_deref()
                        .is_some_and(|owner| Some(owner) == self.user_id());
                    if own
                        && playlist.images.is_empty()
                        && playlist.track_total() > 0
                        && !self.cover_uploads.contains_key(id.as_str())
                        && !self.uploaded_covers.contains_key(id.as_str())
                    {
                        self.schedule_cover_read(&id);
                    }
                }
                let mut refresh_rows = false;
                if let Some(page) = self.playlist_pages.get_mut(&id) {
                    page.header_checked_at = Some(Instant::now());
                    let checked = std::mem::take(&mut page.header_check);
                    if page.refresh_after_write || page.optimistic_snapshot.is_some() {
                        match &result {
                            Ok(_) => refresh_rows = page.refresh_after_write,
                            Err(error) => {
                                page.refresh_after_write = false;
                                page.items.fail(friendly_page_error(self.locale, error));
                            }
                        }
                    }
                    let old_snapshot = page
                        .playlist
                        .get()
                        .and_then(|playlist| playlist.snapshot_id.as_deref());
                    let new_snapshot = result
                        .as_ref()
                        .ok()
                        .and_then(|playlist| playlist.snapshot_id.as_deref());
                    if old_snapshot.is_some() && old_snapshot != new_snapshot {
                        // The rows shown, and any page on its way, are of
                        // the list as it was.
                        refresh_rows |= checked && new_snapshot.is_some();
                        page.items.clear_windows();
                        page.cache_saved_through = None;
                        page.cache_saved_rows = 0;
                        page.cache_saved_total = None;
                        page.cache_append_valid = false;
                        page.cache_restored_through = None;
                    }
                    if let Ok(playlist) = &result
                        && page.items.loaded_once
                    {
                        page.items.total = Some(playlist.track_total());
                    }
                    page.playlist.refresh(result);
                }
                self.try_adopt_playlist_cache(&id);
                self.checkpoint_playlist_cache(&id);
                self.retry_playlist_over_session(&id);
                if refresh_rows {
                    self.reload(Page::Playlist(id));
                }
            }
            ApiResponse::PlaylistItems {
                id,
                offset,
                generation,
                result,
            } => {
                if self.playlist_pages.get(&id).is_none_or(|page| {
                    page.generation != generation
                        || page.pending_writes > 0
                        || page.optimistic_snapshot.is_some()
                }) {
                    return;
                }
                let mut uris = Vec::new();
                let mut adders: Vec<String> = Vec::new();
                let mut tracks = Vec::new();
                let cache_key = Page::Playlist(id.clone());
                if let Some(page) = self.playlist_pages.get_mut(&id) {
                    match result {
                        _ if page
                            .cache_restored_through
                            .is_some_and(|cached| offset < cached)
                            && page.items.window_request != Some(offset) =>
                        {
                            // The initial request was already in flight when
                            // a longer cached prefix was restored.
                        }
                        Ok(mut items) => {
                            note_availability(&mut self.playlist_availability, &items.items);
                            fill_availability(&self.playlist_availability, &mut items.items);
                            tracks = items
                                .items
                                .iter()
                                .filter_map(|item| match item.playable() {
                                    Some(PlayableItem::Track(track)) => Some(track.clone()),
                                    _ => None,
                                })
                                .collect();
                            uris = items
                                .items
                                .iter()
                                .filter_map(|item| item.playable())
                                .map(|item| item.uri().to_string())
                                .collect();
                            adders = items
                                .items
                                .iter()
                                .filter_map(|item| item.added_by.as_ref()?.id.clone())
                                .filter(|id| !id.is_empty())
                                .collect();
                            page.contributors.extend(adders.iter().cloned());
                            let extends_checkpoint = offset > 0
                                && page.items.base_offset == 0
                                && page.items.loaded_once
                                && page.items.window_request.is_none()
                                && page.items.windows.is_empty()
                                && page.items.next_offset == Some(offset)
                                && page.items.total == Some(items.total)
                                && page.items.items.len() <= offset as usize
                                && page.items_generation == generation;
                            let extends_cached_rows = offset > 0
                                && page.items.loaded_once
                                && page.items.window_request.is_none()
                                && page.items.windows.is_empty()
                                && page.items.next_offset == Some(offset)
                                && page.items.total == Some(items.total)
                                && u32::try_from(page.items.items.len())
                                    .ok()
                                    .and_then(|len| page.items.base_offset.checked_add(len))
                                    == Some(offset)
                                && self.table_rows.get(&cache_key).is_some_and(|cache| {
                                    cache.generation == generation
                                        && cache.items_revision == page.items.revision
                                        && cache.user_names_revision == self.user_names_revision
                                        && cache.playlist_positions.is_some()
                                        && cache.playlist_raw_count == page.items.items.len()
                                });
                            if !extends_checkpoint {
                                page.cache_append_valid = false;
                            }
                            page.items.absorb(offset, items);
                            page.items_generation = generation;
                            if extends_cached_rows
                                && let Some(cache) = self.table_rows.get_mut(&cache_key)
                            {
                                cache.playlist_append_revision = Some(page.items.revision);
                            }
                        }
                        Err(error) => page.items.fail(friendly_page_error(self.locale, &error)),
                    }
                }
                for track in &tracks {
                    self.remember_track_recording(track);
                }
                self.request_contains(uris);
                self.request_user_names(adders);
                self.sample_playlist_tail(&id);
                self.checkpoint_playlist_cache(&id);
                self.retry_playlist_over_session(&id);
                // A sorted table means the whole list, not the loaded part.
                if self.table_sorts.contains_key(&Page::Playlist(id.clone())) {
                    self.load_more(Page::Playlist(id));
                }
            }
            ApiResponse::PlaylistSample {
                id,
                generation,
                result,
            } => {
                if self
                    .playlist_pages
                    .get(&id)
                    .is_none_or(|page| page.generation != generation)
                {
                    return;
                }
                let mut adders: Vec<String> = Vec::new();
                if let Ok(items) = result
                    && let Some(page) = self.playlist_pages.get_mut(&id)
                {
                    adders = items
                        .items
                        .iter()
                        .filter_map(|item| item.added_by.as_ref()?.id.clone())
                        .filter(|id| !id.is_empty())
                        .collect();
                    page.contributors.extend(adders.iter().cloned());
                }
                self.request_user_names(adders);
            }
            ApiResponse::PlaylistCreated(result) => {
                self.playlist_busy = false;
                match result {
                    Ok(playlist) => {
                        self.toast(
                            // Translators: {name} is a playlist name.
                            gettext(self.locale, "Created {name}")
                                .replace("{name}", &playlist.name),
                        );
                        let settled_by = self.library.playlists_generation + 1;
                        self.edit_playlists(PlaylistEdit {
                            uri: playlist.uri.clone(),
                            added: Some(playlist.clone()),
                            settled_by: Some(settled_by),
                        });
                        self.saved.insert(playlist.uri.clone(), true);
                        self.store_library_cache();
                        self.open(Page::Playlist(playlist.id.clone()));
                        if let Some(Dialog::CreatePlaylist { add_uris, .. }) = self.dialog.take()
                            && !add_uris.is_empty()
                        {
                            // The page has no rows for these songs, so it
                            // reads them once Spotify confirms the write.
                            if let Some(page) = self.playlist_pages.get_mut(&playlist.id) {
                                page.refresh_after_write = true;
                            }
                            self.prepare_playlist_mutation(&playlist.id);
                            self.backend.api(ApiRequest::AddToPlaylist {
                                playlist_id: playlist.id,
                                playlist_name: playlist.name,
                                uris: add_uris,
                                position: None,
                            });
                        }
                    }
                    Err(error) => {
                        self.toast_error(
                            // Translators: {error} is an error message.
                            gettext(self.locale, "Couldn't create the playlist: {error}")
                                .replace("{error}", &error.to_string()),
                        )
                    }
                }
            }
            ApiResponse::PlaylistCover { id, result } => self.receive_playlist_cover(&id, result),
            ApiResponse::PlaylistCoverUploaded {
                id,
                request,
                previous_urls,
                cover,
                result,
            } => {
                if self.cover_uploads.get(&id) != Some(&request) {
                    return;
                }
                self.cover_uploads.remove(&id);
                if let Some(Dialog::EditPlaylist {
                    id: current,
                    cover: draft,
                    ..
                }) = &mut self.dialog
                    && *current == id
                    && draft.uploading == Some(request)
                {
                    draft.uploading = None;
                    draft.error = result
                        .as_ref()
                        .err()
                        .map(|error| cover_error(self.locale, error));
                    if result.is_ok() {
                        draft.selection = None;
                    }
                }
                match result {
                    Ok(()) => {
                        self.set_playlist_cover(&id, &cover);
                        self.uploaded_covers.insert(
                            id.clone(),
                            crate::playlist_cover::PendingCover {
                                cover,
                                previous_urls,
                                request,
                                checking: None,
                                next_images: None,
                                rechecks_left: 3,
                            },
                        );
                        if let Some(page) = self.playlist_pages.get(&id) {
                            self.backend.api(ApiRequest::Playlist {
                                id,
                                generation: page.generation,
                            });
                        }
                        self.toast(gettext(self.locale, "Playlist cover updated"));
                    }
                    Err(error) => self.toast_error(cover_error(self.locale, &error)),
                }
            }
            ApiResponse::PlaylistUpdated { id, result } => {
                self.playlist_busy = false;
                match result {
                    Ok(()) => {
                        self.toast(gettext(self.locale, "Playlist updated"));
                        self.playlist_pages.remove(&id);
                        self.load_playlists();
                        if matches!(self.page(), Page::Playlist(current) if *current == id) {
                            self.ensure_loaded(Page::Playlist(id));
                        }
                    }
                    Err(error) => {
                        self.toast_error(
                            // Translators: {error} is an error message.
                            gettext(self.locale, "Couldn't update the playlist: {error}")
                                .replace("{error}", &error.to_string()),
                        )
                    }
                }
            }
            ApiResponse::PlaylistHolds { id, uri, result } => {
                // An edit made meanwhile knows better than this read.
                if uri == self.song_playlists_uri && self.song_playlists.get(&id) == Some(&None) {
                    match result {
                        Ok(holds) => {
                            self.song_playlists.insert(id, Some(holds));
                        }
                        Err(error) => {
                            log::debug!("could not look for a song in a playlist: {error}");
                            self.song_playlists.remove(&id);
                        }
                    }
                }
            }
            ApiResponse::PlaylistDuplicatesChecked {
                playlist_id,
                playlist_name,
                items,
                position,
                result,
            } => match result {
                Ok(duplicate_uris) if duplicate_uris.is_empty() => {
                    self.add_to_playlist_now(playlist_id, playlist_name, items, position)
                }
                Ok(duplicate_uris) => {
                    self.playlist_busy = false;
                    self.confirm_duplicates(Dialog::ConfirmPlaylistDuplicates {
                        playlist_id,
                        playlist_name,
                        items,
                        position,
                        duplicate_uris,
                    });
                }
                Err(error) => {
                    // A failed read must not take away an edit the account is
                    // still allowed to make. The write reports its own error.
                    log::debug!("could not check playlist for duplicates: {error}");
                    self.add_to_playlist_now(playlist_id, playlist_name, items, position);
                }
            },
            ApiResponse::PlaylistItemsChanged {
                id,
                message,
                added,
                result,
            } => {
                self.playlist_busy = false;
                if let Some(page) = self.playlist_pages.get_mut(&id) {
                    page.pending_writes = page.pending_writes.saturating_sub(1);
                }
                match result {
                    Ok(snapshot) => {
                        if !message.is_empty() {
                            self.toast(message);
                        }
                        let mut generation = None;
                        if let Some(page) = self.playlist_pages.get_mut(&id) {
                            if let Some(playlist) = page.playlist.get_mut() {
                                playlist.snapshot_id = snapshot.clone();
                            }
                            if snapshot.is_some() {
                                page.optimistic_snapshot = snapshot.clone();
                                page.snapshot_rechecks = 0;
                                page.snapshot_recheck_at = None;
                            }
                            generation = Some(page.generation);
                        }
                        if let Some(playlists) = self.library.playlists.get_mut() {
                            for playlist in playlists.iter_mut().filter(|p| p.id == id) {
                                playlist.snapshot_id = snapshot.clone();
                            }
                        }
                        self.cover_after_write(&id, added);
                        self.checkpoint_playlist_cache(&id);
                        // Reconcile metadata in the background. The mutation
                        // response and local rows are enough to keep the page;
                        // no item page is discarded or downloaded again.
                        if let Some(generation) = generation {
                            self.backend.api(ApiRequest::Playlist { id, generation });
                        }
                    }
                    Err(error) => {
                        self.song_playlists.remove(&id);
                        self.toast_error(
                            // Translators: {error} is an error message.
                            gettext(self.locale, "Playlist change failed: {error}")
                                .replace("{error}", &error.to_string()),
                        );
                        if let Some(page) = self.playlist_pages.get_mut(&id) {
                            page.optimistic_snapshot = None;
                            page.snapshot_rechecks = 0;
                            page.snapshot_recheck_at = None;
                        }
                        self.load_playlist_items_at(&id, 0);
                        if let Some(page) = self.playlist_pages.get(&id) {
                            self.backend.api(ApiRequest::Playlist {
                                id,
                                generation: page.generation,
                            });
                        }
                    }
                }
            }
            ApiResponse::PlaylistFollowChanged {
                id,
                followed,
                result,
            } => match result {
                Ok(()) => {
                    self.settle_playlist_edit(&format!("spotify:playlist:{id}"), true);
                    self.saved
                        .insert(format!("spotify:playlist:{id}"), followed);
                    self.toast(if followed {
                        gettext(self.locale, "Added to Your Library")
                    } else {
                        gettext(self.locale, "Removed from Your Library")
                    });
                    self.load_playlists();
                    if !followed && matches!(self.page(), Page::Playlist(current) if *current == id)
                    {
                        self.open(Page::Home);
                    }
                }
                Err(error) => {
                    self.settle_playlist_edit(&format!("spotify:playlist:{id}"), false);
                    self.saved
                        .insert(format!("spotify:playlist:{id}"), !followed);
                    self.toast_error(
                        // Translators: {error} is an error message.
                        gettext(self.locale, "Couldn't update the playlist: {error}")
                            .replace("{error}", &error.to_string()),
                    );
                }
            },
            ApiResponse::SavedTracks {
                offset,
                generation,
                account_id,
                result,
            } => {
                if generation != self.liked_songs.generation
                    || self.user_id() != account_id.as_deref()
                {
                    return;
                }
                let mut more = false;
                let succeeded = result.is_ok();
                match result {
                    Ok(page) => {
                        for item in &page.items {
                            let uri = item.track.uri.clone();
                            self.remember_track_recording(&item.track);
                            if !self.saved_writes.contains_key(&uri)
                                && self.liked_songs.intent(&uri).is_none()
                            {
                                self.set_saved_state(uri, true);
                            }
                        }
                        more = self.liked_songs.absorb(
                            offset,
                            page,
                            jiff::Timestamp::now().as_second(),
                        );
                    }
                    Err(error) => self
                        .liked_songs
                        .fail(friendly_api_error(self.locale, &error)),
                }
                if !more {
                    self.sync_liked_songs();
                    self.checkpoint_liked_songs(false);
                    if self.liked_songs.take_moved() && self.network_reachable {
                        self.refresh_liked_songs();
                    }
                    self.replay_liked_play();
                }
                if succeeded
                    && (more
                        || self.table_sorts.contains_key(&Page::LikedSongs)
                        || matches!(self.page(), Page::Artist(_) | Page::ArtistLikedSongs(_)))
                {
                    self.load_more(Page::LikedSongs);
                }
                if more {
                    // A refresh page that needs another page can reach here
                    // offline without `load_more` sending one: let a waiting
                    // play end with the offline message instead of staying
                    // pending with stale loading.
                    self.replay_liked_play();
                }
            }
            // A reset shelf is read again from the top, so a page asked for
            // before the reset no longer continues it.
            ApiResponse::SavedAlbums { offset, .. }
                if self.library.albums.next_offset != Some(offset) => {}
            ApiResponse::SavedAlbums { offset, result } => match result {
                Ok(page) => {
                    self.request_album_types(page.items.iter().map(|item| &item.album));
                    for item in &page.items {
                        self.saved.insert(item.album.uri.clone(), true);
                    }
                    self.library.albums.absorb(offset, page);
                }
                Err(error) => self
                    .library
                    .albums
                    .fail(friendly_api_error(self.locale, &error)),
            },
            ApiResponse::FollowedArtists { after, result } => {
                let list = &mut self.library.artists;
                // A reset shelf is read again from the top, so a page asked
                // for before the reset no longer continues it.
                if after != list.after {
                    return;
                }
                list.loading = false;
                list.loaded_once = true;
                match result {
                    Ok(page) => {
                        if after.is_none() {
                            list.items.clear();
                        }
                        let received = page.items.len();
                        for artist in &page.items {
                            self.saved.insert(artist.uri.clone(), true);
                        }
                        list.items.extend(page.items);
                        let next = page.cursors.and_then(|cursors| cursors.after);
                        list.complete = next.is_none() || received == 0;
                        list.after = next;
                        list.error = None;
                    }
                    Err(error) => list.error = Some(friendly_api_error(self.locale, &error)),
                }
            }
            ApiResponse::SavedShows { offset, .. }
                if self.library.shows.next_offset != Some(offset) => {}
            ApiResponse::SavedShows { offset, result } => match result {
                Ok(page) => {
                    for item in &page.items {
                        self.saved.insert(item.show.uri.clone(), true);
                    }
                    let unknown: Vec<String> = page
                        .items
                        .iter()
                        .map(|item| item.show.uri.clone())
                        .filter(|uri| self.audiobooks_requested.insert(uri.clone()))
                        .collect();
                    if !unknown.is_empty() {
                        self.backend.send(Command::AudiobookShows(unknown));
                    }
                    self.library.shows.absorb(offset, page);
                    if offset == 0 && self.home.requested {
                        self.request_home_episodes(false);
                    }
                }
                Err(error) => self
                    .library
                    .shows
                    .fail(friendly_api_error(self.locale, &error)),
            },
            ApiResponse::HomeEpisodes { generation, .. } if generation != self.home.generation => {}
            ApiResponse::HomeEpisodes { result, .. } => match result {
                Ok(mut podcasts) => {
                    let account = self.user_id();
                    let episodes = podcasts.iter_mut().flat_map(|(_, episodes)| episodes);
                    self.episode_marks.apply(account, episodes);
                    // A show missing from the answer failed to load: keep
                    // what did, and ask again on the next refresh.
                    let complete = self.home.podcasts_asked.as_ref().is_some_and(|(_, asked)| {
                        asked
                            .iter()
                            .all(|id| podcasts.iter().any(|(show, _)| show.id == *id))
                    });
                    if !complete {
                        self.home.podcasts_asked = None;
                    }
                    self.home.podcasts = podcasts;
                    self.home.podcasts_answered = true;
                    self.store_home_cache();
                }
                // The shelf is an extra: without an answer it keeps what it
                // showed, or stays hidden.
                Err(error) => {
                    // A failed read is not fresh: the next refresh asks again.
                    self.home.podcasts_asked = None;
                    log::debug!("podcast episodes for Home unavailable: {error}");
                }
            },
            ApiResponse::SavedEpisodes { offset, .. }
                if self.library.episodes.next_offset != Some(offset) => {}
            ApiResponse::SavedEpisodes { offset, result } => match result {
                Ok(page) => {
                    for item in &page.items {
                        self.saved.insert(item.episode.uri.clone(), true);
                    }
                    self.library.episodes.absorb(offset, page);
                }
                Err(error) => self
                    .library
                    .episodes
                    .fail(friendly_api_error(self.locale, &error)),
            },
            ApiResponse::SavedChanged {
                uris,
                saved,
                result,
            } => {
                let current_uris: Vec<String> = uris
                    .iter()
                    .filter(|uri| {
                        self.saved_writes
                            .get(*uri)
                            .is_none_or(|wanted| *wanted == saved)
                    })
                    .cloned()
                    .collect();
                for uri in &uris {
                    if self.saved_writes.get(uri) == Some(&saved) {
                        self.saved_writes.remove(uri);
                    }
                }
                match result {
                    Ok(()) => {
                        for uri in &current_uris {
                            self.set_saved_state(uri.clone(), saved);
                            match util::uri_kind(uri) {
                                Some("track") => {
                                    if self.liked_songs.intent(uri).is_some() {
                                        self.liked_songs.confirm(uri, saved, true);
                                    } else if !saved {
                                        self.library.liked.retain(|item| item.track.uri != *uri);
                                        if let Some(total) = self.library.liked.total.as_mut() {
                                            *total = total.saturating_sub(1);
                                        }
                                    }
                                }
                                Some("album") => self.library.albums.reset(),
                                Some("artist") => self.library.artists.reset(),
                                Some("show") => self.library.shows.reset(),
                                Some("episode") => self.library.episodes.reset(),
                                _ => {}
                            }
                        }
                        let message = match (
                            current_uris.first().and_then(|uri| util::uri_kind(uri)),
                            saved,
                        ) {
                            (Some("track"), true) => gettext(self.locale, "Added to Liked Songs"),
                            (Some("track"), false) => {
                                gettext(self.locale, "Removed from Liked Songs")
                            }
                            (Some("artist"), true) => gettext(self.locale, "Following artist"),
                            (Some("artist"), false) => gettext(self.locale, "Unfollowed artist"),
                            (_, true) => gettext(self.locale, "Saved to Your Library"),
                            (_, false) => gettext(self.locale, "Removed from Your Library"),
                        };
                        if !current_uris.is_empty() {
                            self.toast(message);
                        }
                    }
                    Err(error) => {
                        for uri in &current_uris {
                            self.set_saved_state(uri.clone(), !saved);
                            self.liked_songs.confirm(uri, saved, false);
                        }
                        if !current_uris.is_empty() {
                            self.toast_error(
                                // Translators: {error} is an error message.
                                gettext(self.locale, "Couldn't update your library: {error}")
                                    .replace("{error}", &error.to_string()),
                            );
                        }
                    }
                }
                if self.liked_songs.cache_checked && self.liked_songs.has_confirmed_changes() {
                    self.sync_liked_songs();
                    self.checkpoint_liked_songs(true);
                    self.liked_recheck_at = Some(Instant::now() + Duration::from_secs(5));
                }
            }
            ApiResponse::Contains { uris, result } => {
                for uri in &uris {
                    self.saved_pending.remove(uri);
                }
                if let Ok(flags) = result {
                    for (uri, flag) in uris.into_iter().zip(flags) {
                        if !self.saved_writes.contains_key(&uri)
                            && self.liked_songs.intent(&uri).is_none()
                        {
                            self.set_saved_state(uri, flag);
                        }
                    }
                }
            }
            ApiResponse::SearchStarted {
                query,
                serial,
                split,
            } => {
                if serial == self.search.serial && query == self.search.committed {
                    self.search.catalogue_pending = true;
                    self.search.playlists_pending = split;
                }
            }
            ApiResponse::PlaySearch {
                query,
                serial,
                result,
            } => {
                if serial != self.play_search_serial {
                    // Superseded by a newer search or by something the
                    // user played meanwhile.
                    return;
                }
                match result {
                    Ok(Some(uri)) => self.actions.push(Action::PlaySearchMatch { uri, serial }),
                    Ok(None) => self.toast(
                        gettext(
                            self.locale,
                            // Translators: {query} is the words someone searched for.
                            "Nothing on Spotify matches \u{201c}{query}\u{201d}",
                        )
                        .replace("{query}", &query),
                    ),
                    Err(error) => self.toast_error(
                        gettext(
                            self.locale,
                            // Translators: {query} is the words someone searched for; {error} is an error message.
                            "Couldn't search for \u{201c}{query}\u{201d}: {error}",
                        )
                        .replace("{query}", &query)
                        .replace("{error}", &error.to_string()),
                    ),
                }
            }
            ApiResponse::SearchPlaylists {
                query,
                serial,
                result,
            } => {
                if serial != self.search.serial || query != self.search.committed {
                    return;
                }
                self.search.playlists_pending = false;
                match result {
                    Ok(page) => {
                        self.search.playlists = Some((serial, page));
                        self.show_search_playlists();
                        self.remember_search(&query);
                    }
                    Err(error) => self.search_failed(&gettext(self.locale, "Playlists"), error),
                }
            }
            ApiResponse::SearchMore {
                query,
                kind,
                offset,
                serial,
                result,
            } => {
                if serial != self.search.serial
                    || query != self.search.committed
                    || self
                        .search
                        .more
                        .is_none_or(|more| more != (kind.as_str(), offset))
                {
                    return;
                }
                self.search.more = None;
                match result {
                    Ok(more) => {
                        let uris = more
                            .tracks
                            .iter()
                            .flat_map(|page| page.items.iter())
                            .map(|track| track.uri.clone())
                            .collect();
                        self.request_contains(uris);
                        if let Some(results) = self.search.results.get_mut()
                            && results.next_offset(&kind) == Some(offset)
                        {
                            results.append(&kind, more);
                        }
                    }
                    Err(error) => self.search_failed(&gettext(self.locale, "Search"), error),
                }
            }
            ApiResponse::Search {
                query,
                serial,
                result,
            } => {
                if serial != self.search.serial || query != self.search.committed {
                    return;
                }
                self.search.catalogue_pending = false;
                match result {
                    Ok(results) => {
                        let uris = results
                            .tracks
                            .iter()
                            .flat_map(|page| page.items.iter())
                            .map(|track| track.uri.clone())
                            .collect();
                        self.request_contains(uris);
                        self.remember_search(&query);
                        self.search.results = Loadable::Loaded(results);
                        self.search.results_serial = serial;
                        self.show_search_playlists();
                    }
                    Err(error) => self.search_failed(&gettext(self.locale, "Search"), error),
                }
            }
            ApiResponse::Artist { id, result } => {
                if let Ok(artist) = &result {
                    if let Some(image) = pick_image(&artist.images, 64) {
                        self.tint_for(Some(image));
                    }
                    if self
                        .artist_pages
                        .get(&id)
                        .is_some_and(|page| page.top_tracks.needs_load())
                    {
                        self.request_artist_top_tracks(&id);
                    }
                }
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    page.artist = match result {
                        Ok(artist) => Loadable::Loaded(artist),
                        Err(error) => Loadable::Failed(friendly_api_error(self.locale, &error)),
                    };
                }
                self.request_artist_playlists(&id);
            }
            ApiResponse::ArtistTopTracks {
                id,
                generation,
                result,
            } => {
                if self
                    .artist_pages
                    .get(&id)
                    .is_none_or(|page| page.top_tracks_generation != generation)
                {
                    return;
                }
                // The old Web API request may finish after the session became ready.
                // Retry only reads started without it, so a persistent failure stops.
                if result.is_err()
                    && self.local_ready
                    && self
                        .artist_pages
                        .get(&id)
                        .is_some_and(|page| page.top_tracks_without_session)
                {
                    self.request_artist_top_tracks(&id);
                    return;
                }
                if let Ok(tracks) = &result {
                    let uris: Vec<String> = tracks.iter().map(|track| track.uri.clone()).collect();
                    self.request_contains(uris);
                }
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    if result.is_ok() {
                        page.top_tracks_without_session = false;
                    }
                    page.top_tracks = match result {
                        Ok(tracks) => Loadable::Loaded(tracks),
                        Err(error) => Loadable::Failed(friendly_api_error(self.locale, &error)),
                    };
                }
            }
            ApiResponse::ArtistAlbums {
                id,
                groups,
                offset,
                result,
            } => {
                if let Ok(albums) = &result {
                    self.request_album_types(albums.items.iter());
                }
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    let list = page.albums.entry(groups).or_default();
                    match result {
                        Ok(albums) => list.absorb(offset, albums),
                        Err(error) => list.fail(friendly_api_error(self.locale, &error)),
                    }
                }
            }
            ApiResponse::ArtistPlaylists { id, result } => {
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    page.playlists = match result {
                        Ok(playlists) => Loadable::Loaded(playlists),
                        Err(error) => Loadable::Failed(friendly_api_error(self.locale, &error)),
                    };
                }
            }
            ApiResponse::RelatedArtists { id, result } => {
                if let Some(page) = self.artist_pages.get_mut(&id) {
                    page.related = match result {
                        Ok(artists) => Loadable::Loaded(artists),
                        Err(error) => Loadable::Failed(friendly_api_error(self.locale, &error)),
                    };
                }
            }
            ApiResponse::Album { id, result } => {
                // An earlier Web API header has no page generation. Once the
                // session resolves a countdown page, its preview and playable
                // cache own this album; a late generic header cannot replace it.
                if self
                    .album_pages
                    .get(&id)
                    .is_some_and(|page| page.prerelease.is_some())
                {
                    return;
                }
                let mut uris = Vec::new();
                if let Ok(album) = &result {
                    self.request_album_types(std::iter::once(album));
                }
                if let Ok(album) = &result
                    && let Some(image) = pick_image(&album.images, 64)
                {
                    self.tint_for(Some(image));
                }
                if let Some(page) = self.album_pages.get_mut(&id) {
                    match result {
                        Ok(mut album) => {
                            if let Some(tracks) = album.tracks.take() {
                                uris = tracks.items.iter().map(|track| track.uri.clone()).collect();
                                page.tracks.absorb(0, tracks);
                            }
                            page.album = Loadable::Loaded(album);
                            if !page.tracks.loaded_once {
                                page.tracks.loading = true;
                                self.backend.api(ApiRequest::AlbumTracks {
                                    id: id.clone(),
                                    offset: 0,
                                    generation: page.generation,
                                });
                            }
                        }
                        Err(error) => {
                            page.album = Loadable::Failed(friendly_api_error(self.locale, &error))
                        }
                    }
                }
                // Songs that come with the album, as after Refresh, which
                // does not ask for the play counts again.
                self.fill_album_availability(&id);
                self.request_contains(uris);
            }
            ApiResponse::AlbumTracks {
                id,
                offset,
                generation,
                result,
            } => {
                if self
                    .album_pages
                    .get(&id)
                    .is_none_or(|page| page.generation != generation)
                {
                    return;
                }
                let mut uris = Vec::new();
                if let Some(page) = self.album_pages.get_mut(&id) {
                    match result {
                        Ok(tracks) => {
                            uris = tracks.items.iter().map(|track| track.uri.clone()).collect();
                            page.tracks.absorb(offset, tracks);
                        }
                        Err(error) => page.tracks.fail(friendly_api_error(self.locale, &error)),
                    }
                }
                self.fill_album_availability(&id);
                self.request_contains(uris);
                // A sorted table means the whole list, not the loaded part.
                if self.table_sorts.contains_key(&Page::Album(id.clone())) {
                    self.load_more(Page::Album(id));
                }
            }
            ApiResponse::AlbumQueueTracks {
                request,
                offset,
                result,
            } => {
                self.receive_album_queue(request, offset, result);
            }
            ApiResponse::Show { id, result } => {
                if let Ok(show) = &result
                    && let Some(image) = pick_image(&show.images, 64)
                {
                    self.tint_for(Some(image));
                }
                if let Some(page) = self.show_pages.get_mut(&id) {
                    match result {
                        Ok(mut show) => {
                            if let Some(episodes) = show.episodes.take() {
                                page.episodes.absorb(0, episodes);
                            }
                            page.show = Loadable::Loaded(show);
                            // A first load, or a refresh whose answer carried
                            // no episodes, asks for the list from the start.
                            if !page.episodes.loaded_once || page.episodes.loading {
                                page.episodes.loading = true;
                                self.backend.api(ApiRequest::ShowEpisodes { id, offset: 0 });
                            }
                        }
                        // A failed refresh keeps the podcast on screen.
                        Err(error) if matches!(page.show, Loadable::Loaded(_)) => {
                            page.episodes.fail(friendly_api_error(self.locale, &error));
                        }
                        Err(error) => {
                            page.show = Loadable::Failed(friendly_api_error(self.locale, &error))
                        }
                    }
                }
            }
            ApiResponse::ShowEpisodes {
                id,
                offset,
                mut result,
            } => {
                if let Ok(episodes) = &mut result {
                    self.episode_marks
                        .apply(self.user_id(), &mut episodes.items);
                }
                if let Some(page) = self.show_pages.get_mut(&id) {
                    match result {
                        Ok(episodes) => page.episodes.absorb(offset, episodes),
                        Err(error) => page.episodes.fail(friendly_api_error(self.locale, &error)),
                    }
                }
            }
            ApiResponse::Tracks(answers) => {
                for (id, result) in answers {
                    self.handle_api(ApiResponse::Track { id, result });
                }
            }
            ApiResponse::Track { id, result } => {
                self.track_requests.remove(&id);
                match result {
                    Ok(track) => {
                        self.remember_track_recording(&track);
                        self.request_recording_candidates(&track);
                        if self.liked_songs.update_track(&track) {
                            self.sync_liked_songs();
                        }
                        self.resolve_pasted_song(
                            &format!("spotify:track:{id}"),
                            Some(PlayableItem::Track(track.clone())),
                        );
                        self.track_cache.insert(id.clone(), track);
                        self.track_used.insert(id, Instant::now());
                    }
                    Err(error) => {
                        self.resolve_pasted_song(&format!("spotify:track:{id}"), None);
                        if self.pending_link.as_deref()
                            == Some(format!("spotify:track:{id}").as_str())
                        {
                            self.pending_link = None;
                            self.toast_error(
                                // Translators: {error} is an error message.
                                gettext(self.locale, "Cannot open this song: {error}")
                                    .replace("{error}", &error.to_string()),
                            );
                        }
                    }
                }
            }
            // Only a link asks for an episode; its podcast's page is the
            // nearest thing to a page for it.
            ApiResponse::Episode { result, .. } => match result {
                Ok(episode) => match episode.show.filter(|show| !show.id.is_empty()) {
                    Some(show) => self.open(Page::Show(show.id)),
                    None => self.toast_error(gettext(
                        self.locale,
                        "This episode's podcast is not on Spotify",
                    )),
                },
                Err(error) => self.toast_error(
                    // Translators: {error} is an error message.
                    gettext(self.locale, "Cannot open this episode: {error}")
                        .replace("{error}", &error.to_string()),
                ),
            },
            ApiResponse::Remote { action, result } => {
                if action == RemoteAction::Play {
                    self.remote_plays_pending = self.remote_plays_pending.saturating_sub(1);
                    let sent = self.play_sent.take();
                    if let Err(error) = &result
                        && error.status() == Some(404)
                        && let Some(play) = sent
                        && self.is_connected()
                    {
                        // Spotify answers 404 for a device it has dropped,
                        // and now and then for one still there. Its device
                        // list tells which before anything moves, and the
                        // play shows as asked meanwhile.
                        self.gone_device_check = Some(GoneDeviceCheck {
                            play,
                            error: error.clone(),
                        });
                        self.devices_fetched_at = None;
                        self.refresh_devices();
                        return;
                    }
                }
                let mut drag_step = false;
                if let RemoteAction::Volume { request } = action {
                    let Some(pending) = &mut self.pending_remote_volume else {
                        return;
                    };
                    if pending.request != request {
                        // An earlier write must not settle a newer adjustment.
                        return;
                    }
                    if result.is_ok() {
                        drag_step = !pending.settle;
                        pending.after_poll = Some(self.remote_poll_seq);
                        pending.written_at = Some(Instant::now());
                        // The level a drag reached meanwhile goes next.
                        self.send_queued_remote_volume();
                    } else {
                        self.remote_volume_refused_at = Some(Instant::now());
                        // A release may already be waiting behind the refused preview.
                        if matches!(self.queued_remote_volume, Some((_, _, true))) {
                            self.send_queued_remote_volume();
                            if self.remote_volume_request != request {
                                return;
                            }
                        }
                        self.queued_remote_volume = None;
                    }
                }
                if matches!(action, RemoteAction::Play | RemoteAction::Pause) {
                    self.clear_play_pending();
                }
                if action == RemoteAction::Repeat
                    && let Some(chosen) = &mut self.chosen_repeat
                {
                    chosen.unanswered = chosen.unanswered.saturating_sub(1);
                    if result.is_err() && chosen.unanswered == 0 {
                        self.chosen_repeat = None;
                    }
                }
                match result {
                    Ok(()) => {
                        self.remote_recheck_at = Some(Instant::now() + REMOTE_RECHECK);
                        self.remote_command_at = Some(Instant::now());
                        if matches!(
                            action,
                            RemoteAction::Play | RemoteAction::Next | RemoteAction::Previous
                        ) {
                            self.remote_started_at = Some(Instant::now());
                        }
                        if action == RemoteAction::Shuffle {
                            self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
                            if let Some(pending) = &mut self.queue_shuffle_pending {
                                pending.at = Instant::now();
                            } else {
                                self.note_shuffle_pending();
                            }
                        }
                    }
                    Err(error) => self.remote_failed(action, &error),
                }
                // A drag sends several levels a second. The recheck planned
                // above reads playback once it pauses, not after each step.
                if !drag_step {
                    self.poll_remote_soon();
                }
            }
            ApiResponse::Transferred { device_id, result } => match result {
                // Soloist cannot carry on a plain list it no longer knows:
                // Spotify answers with a server error. The song and what it
                // plays from are remembered here, so start those (#1585).
                Err(crate::api::ApiError::Status { .. })
                    if std::mem::take(&mut self.soloist_handback)
                        && self.transferring_to.as_ref() == Some(&device_id)
                        && self.targets_own_soloist()
                        && self.resume_last() =>
                {
                    self.transferring_to = None;
                }
                Ok(()) => {
                    self.soloist_handback = false;
                    if self
                        .waking_device
                        .as_ref()
                        .is_some_and(|waking| waking.id == device_id)
                    {
                        self.waking_device = None;
                    }
                    // A device list may have dropped the selection meanwhile.
                    // A late answer must not undo a choice made since.
                    if self.transferring_to.as_ref() == Some(&device_id) {
                        self.transferring_to = None;
                        self.selected_device = Some(device_id);
                        self.show_devices = false;
                    }
                    self.remote_command_at = Some(Instant::now());
                    self.poll_remote_soon();
                    self.refresh_devices();
                }
                // The listener has chosen another device since: this failure
                // is not news.
                Err(_) if self.transferring_to.as_ref() != Some(&device_id) => {}
                Err(error) => self.switch_refused(device_id, error),
            },
            ApiResponse::QueueAdded { label: _, result } => match result {
                Ok(()) => {
                    // Refresh the queue after the optimistic update.
                    self.refresh_queue(true);
                }
                Err(error) => self.toast_error(
                    // Translators: {error} is an error message.
                    gettext(self.locale, "Couldn't add to queue: {error}")
                        .replace("{error}", &error.to_string()),
                ),
            },
            ApiResponse::QueueBatchAdded {
                request,
                added,
                result,
            } => {
                if self.pending_queue_batches.remove(&request).as_ref() != Some(&self.target()) {
                    return;
                }
                if result.is_err() {
                    self.remove_failed_queue_adds(request, added);
                }
                for addition in &mut self.pending_queue_adds {
                    if addition.write.is_some_and(|(write, _)| write == request) {
                        addition.write = None;
                        addition.at = Instant::now();
                    }
                }
                if let Err(error) = result {
                    self.toast_error(
                        // Translators: {error} is an error message.
                        gettext(self.locale, "Couldn't add to queue: {error}")
                            .replace("{error}", &error.to_string()),
                    );
                }
                self.refresh_queue(true);
            }
        }
    }
}

#[cfg(test)]
mod tests;
