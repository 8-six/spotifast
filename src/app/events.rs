//! Events from the backend: sign-in, the network coming back, and account resets.

use super::*;

impl App {
    // ---- frame ---------------------------------------------------------------

    pub(super) fn handle_events(&mut self) {
        let events = self.backend.poll();
        self.handle_backend_events(events);
    }

    pub(super) fn handle_backend_events(&mut self, events: Vec<Event>) {
        for event in events {
            // Offline, as in demo mode, disk-only audio clearing, colours
            // read from cover art and local update checks still come through.
            if self.offline
                && !matches!(&event, Event::Accent { .. } | Event::AudioCacheCleared(_))
                && (self.update_source.is_github()
                    || !matches!(
                        &event,
                        Event::UpdateChecked { .. }
                            | Event::UpdateSupport(_)
                            | Event::UpdateProgress { .. }
                            | Event::UpdateDownloaded(_)
                            | Event::UpdateInstalling(_)
                    ))
            {
                continue;
            }
            match event {
                Event::AudioCacheCleared(result) => {
                    self.clearing_audio_cache = false;
                    self.storage_usage.invalidate();
                    match result {
                        Ok(cleared) => {
                            self.toast(
                                // Translators: {size} includes its unit, such as 12.5 MB.
                                gettext(self.locale, "Cleared {size} of audio").replace(
                                    "{size}",
                                    &crate::storage::format_bytes(cleared.bytes),
                                ),
                            );
                            if cleared.skipped > 0 {
                                self.toast(
                                    ngettext(
                                        self.locale,
                                        // Translators: Files in the audio cache that Spotifast did not put there, such as .DS_Store. They were not deleted.
                                        "{count} unrecognized file was left in place.",
                                        "{count} unrecognized files were left in place.",
                                        cleared.skipped as u32,
                                    )
                                    .replace("{count}", &cleared.skipped.to_string()),
                                );
                            }
                        }
                        Err(error) => {
                            use crate::storage::ClearAudioError;
                            let error = match error {
                                ClearAudioError::Reconnecting => gettext(
                                    self.locale,
                                    "Playback is reconnecting. Try again once it is ready.",
                                )
                                .into_owned(),
                                ClearAudioError::FolderIsLink => gettext(
                                    self.locale,
                                    "The audio cache folder is a symbolic link.",
                                )
                                .into_owned(),
                                ClearAudioError::Failed(error) => error,
                            };
                            self.toast_error(
                                // Translators: {error} describes a filesystem or playback error.
                                gettext(self.locale, "Couldn't clear audio cache: {error}")
                                    .replace("{error}", &error),
                            );
                        }
                    }
                }
                Event::PlaylistCoverChecked {
                    id,
                    request,
                    images,
                    result,
                } => {
                    self.cover_checked(&id, request, images, result);
                }
                Event::LocalFilesFolderChosen(Some(folder)) => {
                    self.add_local_folder(&folder);
                }
                Event::LocalFilesFolderChosen(None) => {}
                Event::LocalFiles { folders, uris } => {
                    // A scan of folders since changed says nothing now.
                    if self.settings.local_folders() == folders {
                        self.local_files = Some((folders, uris));
                    }
                }
                Event::PlaylistCoverChosen {
                    id,
                    request,
                    result,
                } => {
                    self.cover_chosen(&id, request, result);
                }
                Event::Soloist(update) => self.on_soloist(update),
                Event::Auth(status) => self.handle_auth(status),
                Event::Playback(status) => self.handle_playback(status),
                Event::NetworkStatus(reachable) => {
                    let became_reachable = !self.network_reachable && reachable;
                    self.network_reachable = reachable;
                    if became_reachable {
                        self.on_network_restored();
                    }
                }
                Event::Receivers(receivers) => self.receivers = receivers,
                Event::Autostart { request, result } => self.on_autostart(request, result),
                Event::AudioDeviceFound { name, id } => self.on_audio_device_found(&name, id),
                Event::OutputDevices(result) => {
                    self.output_devices = match result {
                        Ok(devices) => Loadable::Loaded(devices),
                        Err(error) => {
                            log::warn!("couldn't list audio outputs: {error}");
                            Loadable::Failed(error)
                        }
                    };
                }
                Event::ReceiversProgress(updates) => {
                    if let Some(receivers) = updates.take() {
                        crate::zeroconf::merge_discovered(&mut self.receivers, receivers);
                    }
                }
                Event::ReceiverActivated { name, result } => {
                    self.activating_receiver = None;
                    match result {
                        Ok(()) => {
                            self.toast(
                                // Translators: {name} is the name of a speaker or other playback device.
                                gettext(self.locale, "{name} is ready").replace("{name}", &name),
                            );
                            // It takes a moment to appear in the device list.
                            self.pending_transfer_to = Some((name, Instant::now()));
                            self.devices_fetched_at = None;
                            self.refresh_devices();
                        }
                        Err(error) => self.toast_error(format!("{name}: {error}")),
                    }
                }
                Event::Local(state) => self.handle_local(*state),
                Event::RemoteTakeover { from, device } => {
                    self.stop_waking_for(&device);
                    self.follow_takeover(&from, &device);
                    self.remote_pushed_at.get_or_insert_with(Instant::now);
                }
                Event::LocalHistory(history) => self.local_history = history,
                Event::RemoteChanged => {
                    self.remote_pushed_at.get_or_insert_with(Instant::now);
                }
                Event::RemoteVolume { device_id, volume } => {
                    self.handle_remote_volume(&device_id, volume);
                }
                Event::Api(response) => self.handle_api(*response),
                Event::Accent { url, palette } => {
                    self.accent_pending.remove(&url);
                    match palette {
                        Ok(palette) => {
                            self.accent_failed.remove(&url);
                            if let Some(&color) = palette.first() {
                                let tint = self.palette.tint_from_art(color);
                                self.art_palettes.insert(url.clone(), palette);
                                self.accents.insert(url, tint);
                            } else {
                                self.accent_missing.insert(url);
                            }
                        }
                        Err(_) => {
                            let failed = self.accent_failed.entry(url).or_insert(AccentFailure {
                                failures: 0,
                                retry_at: Instant::now(),
                            });
                            failed.failures += 1;
                            failed.retry_at =
                                Instant::now() + ACCENT_RETRY * 2u32.pow(failed.failures - 1);
                        }
                    }
                }
                Event::ProxyRestored { config, password } => {
                    self.handle_proxy_restored(config, password)
                }
                Event::ProxyPasswordStored => self.handle_proxy_password_stored(),
                Event::ProxyStorageFailed(error) => {
                    let message = if self.settings.proxy_password_legacy {
                        gettext(
                            self.locale,
                            // Translators: {error} is a sentence saying why the proxy password could not be stored.
                            "{error} The original settings file is kept intact; changed preferences are not saved yet.",
                        )
                        .replace("{error}", error.proxy_message())
                    } else {
                        error.proxy_message().to_string()
                    };
                    self.toast_error(message);
                }
                Event::ProxyApplied {
                    request,
                    config,
                    result,
                } => self.handle_proxy_applied(request, config, result),
                Event::Error(message) => self.toast_error(message),
                Event::FolderNotOpened { folder, error } => self.folder_not_opened(&folder, &error),
                Event::Rootlist { result } => match result {
                    Ok(rootlist) => {
                        let account_id = self.user_id().map(str::to_owned).or_else(|| {
                            if let AuthStatus::Connected { username } = &self.auth {
                                Some(username.clone())
                            } else {
                                None
                            }
                        });
                        self.rootlist = rootlist.entries;
                        self.editable_by_grant = rootlist.editable;
                        if let Some(account_id) = account_id {
                            self.rootlist_cache = Some(CachedRootlist {
                                account_id,
                                entries: self.rootlist.clone(),
                            });
                            self.session_dirty = true;
                        }
                    }
                    Err(error) => log::warn!("rootlist unavailable: {error}"),
                },
                Event::Lyrics { uri, result } => {
                    if self.lyrics_uri.as_deref() == Some(uri.as_str()) {
                        self.lyrics = match result {
                            Ok(found) => Loadable::Loaded(found),
                            Err(error) => self.lyrics_failed(error, Instant::now()),
                        };
                    }
                }
                Event::PlaylistCache {
                    account_id,
                    id,
                    generation,
                    cache,
                } => {
                    self.receive_playlist_cache(&account_id, &id, generation, cache);
                }
                Event::PlaylistCacheStored {
                    account_id,
                    id,
                    generation,
                    snapshot,
                    success,
                } => {
                    self.receive_playlist_cache_stored(
                        &account_id,
                        &id,
                        generation,
                        &snapshot,
                        success,
                    );
                }
                Event::LikedSongsCache {
                    account_id,
                    generation,
                    cache,
                } => {
                    self.receive_liked_cache(&account_id, generation, cache);
                }
                Event::AccountCaches {
                    account_id,
                    generation,
                    playlists,
                    home,
                } => {
                    self.receive_account_caches(&account_id, generation, playlists, home);
                }
                Event::FriendActivity { generation, result } => {
                    self.receive_friends(generation, result)
                }
                Event::UserName { id, name, image } => {
                    self.user_name_failures.remove(&id);
                    self.set_user_name(id.clone(), name);
                    self.set_user_image(id, image);
                }
                Event::UserNameFailed { id } => {
                    // The first ask counts as one; later ones are counted
                    // when they are sent.
                    let now = Instant::now();
                    self.user_name_failures.entry(id).or_insert((1, now)).1 = now;
                }
                Event::PlayCounts {
                    uri,
                    generation,
                    result,
                } => self.receive_play_counts(uri, generation, result),
                Event::AudiobookShows(uris) => {
                    self.audiobook_shows.extend(uris);
                }
                Event::PlaylistHeader(header) => {
                    self.learn_blend_members(&header.blend_members);
                    self.playlist_headers.insert(header.id.clone(), *header);
                    self.fill_blank_playlists();
                }
                Event::Radio {
                    seed,
                    generation,
                    result,
                } => self.receive_radio(&seed, generation, result),
                Event::Credits { uri, result } => self.receive_credits(uri, result),
                Event::Prerelease {
                    uri,
                    generation,
                    result,
                } => self.receive_prerelease(&uri, generation, result.map(|data| *data)),
                Event::PrereleaseSaved {
                    uri,
                    saved,
                    generation,
                    result,
                } => self.receive_prerelease_saved(&uri, saved, generation, result),
                Event::AlbumType { uri, result } => match result {
                    Ok(true) => {
                        self.confirmed_ep_albums.insert(uri);
                    }
                    Ok(false) => {}
                    Err(error) => log::debug!("album type unavailable for {uri}: {error}"),
                },
                Event::WebApp { client_id } => self.web_app = client_id,
                Event::SharedGrant(signed_in) => self.shared_grant = signed_in,
                Event::UpdateSupport(result) => {
                    // A release that installs on its own downloads in the
                    // background; a new major version, the setting off or a
                    // person who went back waits for the update window.
                    if result.is_ok()
                        && self.update_offer() == Some(crate::updates::Offer::Automatic)
                        && matches!(self.update_download, crate::updates::DownloadState::Idle)
                    {
                        self.take_update_step(HeldUpdate::Download);
                    }
                    // A download the release turned out not to sign for this
                    // copy is no failure: the window says how to update.
                    if result.is_err()
                        && matches!(
                            self.update_download,
                            crate::updates::DownloadState::Downloading { .. }
                        )
                    {
                        self.update_download = crate::updates::DownloadState::Idle;
                    }
                    self.update_support = Some(result);
                }
                Event::UpdateProgress { received, total } => {
                    self.update_download =
                        crate::updates::DownloadState::Downloading { received, total };
                }
                Event::UpdateDownloaded(result) => {
                    self.update_download = match result {
                        Ok(prepared) => crate::updates::DownloadState::Ready(prepared),
                        // UpdateSupport already turned it into the notice.
                        Err(_)
                            if matches!(
                                self.update_download,
                                crate::updates::DownloadState::Idle
                            ) && matches!(self.update_support, Some(Err(_))) =>
                        {
                            crate::updates::DownloadState::Idle
                        }
                        Err(error) => crate::updates::DownloadState::Failed(error),
                    };
                }
                Event::UpdateInstalling(result) => match result {
                    Ok(()) => self.actions.push(Action::Quit),
                    Err(error) => {
                        self.update_download = crate::updates::DownloadState::Failed(error)
                    }
                },
                Event::UpdateChecked { manual, result } => {
                    self.update_checking = false;
                    match result {
                        Ok(Some(notice)) => {
                            if manual || self.update.as_ref() != Some(&notice) {
                                self.toast(
                                    // Translators: {version} is a version number such as 1.4.0.
                                    gettext(self.locale, "Spotifast {version} is available")
                                        .replace("{version}", &notice.version.to_string()),
                                );
                            }
                            // Whether it can be downloaded follows in
                            // UpdateSupport, from the same check.
                            self.update = Some(notice);
                        }
                        Ok(None) => {
                            self.update = None;
                            if manual {
                                self.toast(gettext(self.locale, "Spotifast is up to date"));
                            } else {
                                log::debug!("this is the newest release");
                            }
                        }
                        Err(error) if manual => {
                            self.toast_error(
                                // Translators: {error} is an error message.
                                gettext(self.locale, "Couldn't check for updates: {error}")
                                    .replace("{error}", &error.to_string()),
                            );
                        }
                        Err(error) => {
                            log::debug!("could not check for a newer release: {error}");
                        }
                    }
                }
            }
        }
    }

    pub(super) fn handle_auth(&mut self, status: AuthStatus) {
        match &status {
            AuthStatus::Connected { .. } => {
                self.sign_in_url = None;
                if self.settings.soloist_enabled {
                    self.soloist_status_at = Instant::now();
                    self.backend.send(Command::Soloist {
                        enabled: true,
                        key: None,
                        prefs: self.soloist_prefs(),
                    });
                }
                // A preview shows the account still to be confirmed; `Me`
                // keeps it or replaces it.
                if !self.previewing() {
                    self.reset_data();
                }
                // `Me` follows and reads the cache, even for the same
                // account signing in again.
                self.account_caches_due = true;
                self.load_playlists();
                self.ensure_loaded(self.page().clone());
                self.poll_remote(true);
            }
            AuthStatus::WaitingForBrowser { url } => self.sign_in_url = Some(url.clone()),
            AuthStatus::SignedOut => {
                self.soloist_key.clear();
                self.soloist_device_id = None;
                self.soloist_status = crate::soloist::Status::Off;
                self.soloist_audio = false;
                self.soloist_update = None;
                self.soloist_select = false;
                self.soloist_settled = false;
                self.soloist_retries = 0;
                self.soloist_resume = false;
                self.soloist_give_up();
                if matches!(self.dialog, Some(Dialog::PersonalAppIntro)) {
                    self.dialog = None;
                }
                self.slow_banner = false;
                self.audio_key_banner = false;
                self.audio_key_banner_closed = false;
                self.uploaded_covers.clear();
                self.sign_in_url = None;
                self.web_app = None;
                self.shared_grant = false;
                self.user = None;
                self.premium_notice_shown = false;
                self.local = LocalState::default();
                self.local_ready = false;
                self.local_device_id = None;
                self.local_playback = LocalPlayback::Unavailable;
                self.remote = None;
                self.drop_held_requests();
                self.rootlist.clear();
                self.rootlist_cache = None;
                self.last_account = None;
                self.preview_account = None;
                self.device_history = Default::default();
                self.episode_marks = Default::default();
                self.editable_by_grant.clear();
                self.account_caches_due = false;
                self.session_dirty = true;
                self.reset_data();
            }
            AuthStatus::Failed(message) => {
                self.sign_in_url = None;
                let _ = self.end_preview();
                self.toast_error(message.clone());
            }
            // The sign-in screen explains it; a toast would say it twice.
            AuthStatus::Refused(_) => {
                self.sign_in_url = None;
                let _ = self.end_preview();
            }
            _ => {}
        }
        self.auth = status;
    }

    pub(super) fn on_network_restored(&mut self) {
        // Covers that could not be read while offline can be read now.
        self.accent_failed.clear();
        if !self.is_connected() {
            return;
        }
        if self.playlists_unsettled() {
            self.load_playlists();
        }
        self.retry_playlists_over_session();
        let page = self.page().clone();
        match page {
            Page::Home => {
                // A failed answer may have left cached shelves showing.
                let incomplete = self.home.recently_played.get().is_none()
                    || self.home.top_artists.get().is_none()
                    || self.home.top_tracks.get().is_none()
                    || self.home.refresh_failed;
                if incomplete {
                    self.load_home(true);
                }
            }
            Page::TopSongs => {
                if self.home.top_songs.get().is_none() {
                    self.load_top_songs(true);
                }
            }
            Page::NewReleases => {
                if self.home.new_release_tracks.get().is_none() {
                    self.load_new_release_page(true);
                }
            }
            Page::Search | Page::Stats | Page::SmartShuffle => {}
            Page::LocalFiles => self.load_local_library(),
            Page::LikedSongs => {
                if !self.liked_songs.cache_checked {
                    self.ensure_liked_songs();
                } else if !self.library.liked.loaded_once || self.library.liked.error.is_some() {
                    self.library.liked.error = None;
                    self.load_more(Page::LikedSongs);
                }
            }
            Page::ArtistLikedSongs(id) => {
                if !self.liked_songs.cache_checked {
                    self.ensure_liked_songs();
                } else if !self.library.liked.loaded_once
                    || self.library.liked.error.is_some()
                    || self.library.liked.can_load_more()
                {
                    self.library.liked.error = None;
                    self.load_more(Page::LikedSongs);
                }
                if self
                    .artist_pages
                    .get(&id)
                    .is_none_or(|page| page.artist.needs_load())
                {
                    self.ensure_loaded(Page::Artist(id));
                }
            }
            // Retried above, with the Library's own list.
            Page::Playlists => {}
            Page::Albums => {
                if !self.library.albums.loaded_once || self.library.albums.error.is_some() {
                    self.library.albums.error = None;
                    self.load_more(Page::Albums);
                }
            }
            Page::Artists => {
                if !self.library.artists.loaded_once || self.library.artists.error.is_some() {
                    self.library.artists.error = None;
                    self.load_more(Page::Artists);
                }
            }
            Page::Podcasts => {
                if !self.library.shows.loaded_once || self.library.shows.error.is_some() {
                    self.library.shows.error = None;
                    self.load_more(Page::Podcasts);
                }
            }
            Page::Episodes => {
                if !self.library.episodes.loaded_once || self.library.episodes.error.is_some() {
                    self.library.episodes.error = None;
                    self.load_more(Page::Episodes);
                }
            }
            Page::Playlist(id) => {
                let incomplete = match self.playlist_pages.get(&id) {
                    None => true,
                    Some(page) => {
                        page.playlist.needs_load()
                            || !page.items.loaded_once
                            || page.items.error.is_some()
                    }
                };
                if incomplete {
                    if let Some(page) = self.playlist_pages.get_mut(&id) {
                        page.items.error = None;
                    }
                    self.ensure_loaded(Page::Playlist(id));
                }
            }
            Page::Album(id) => {
                let incomplete = match self.album_pages.get(&id) {
                    None => true,
                    Some(page) => {
                        page.album.needs_load()
                            || !page.tracks.loaded_once
                            || page.tracks.error.is_some()
                    }
                };
                if incomplete {
                    if let Some(page) = self.album_pages.get_mut(&id) {
                        page.tracks.error = None;
                    }
                    self.ensure_loaded(Page::Album(id));
                }
            }
            Page::Artist(id) => {
                let incomplete = match self.artist_pages.get(&id) {
                    None => true,
                    Some(page) => {
                        let filter = page.filter;
                        let albums_need = page
                            .albums
                            .get(filter.groups())
                            .is_none_or(|list| !list.loaded_once || list.error.is_some());
                        page.artist.needs_load() || albums_need || page.related.needs_load()
                    }
                };
                if incomplete {
                    if let Some(page) = self.artist_pages.get_mut(&id) {
                        let filter = page.filter;
                        if let Some(list) = page.albums.get_mut(filter.groups()) {
                            list.error = None;
                        }
                    }
                    self.ensure_loaded(Page::Artist(id));
                } else if !self.liked_songs.cache_checked {
                    self.ensure_liked_songs();
                } else if self.library.liked.error.is_some() || self.library.liked.can_load_more() {
                    self.library.liked.error = None;
                    self.load_more(Page::LikedSongs);
                }
            }
            Page::Show(id) => {
                let incomplete = match self.show_pages.get(&id) {
                    None => true,
                    Some(page) => {
                        page.show.needs_load()
                            || !page.episodes.loaded_once
                            || page.episodes.error.is_some()
                    }
                };
                if incomplete {
                    if let Some(page) = self.show_pages.get_mut(&id) {
                        page.episodes.error = None;
                    }
                    self.ensure_loaded(Page::Show(id));
                }
            }
            Page::Radio(seed) => {
                let incomplete = self
                    .radio_pages
                    .get(&seed)
                    .is_none_or(|page| page.songs.needs_load());
                if incomplete {
                    self.ensure_loaded(Page::Radio(seed));
                }
            }
            Page::Queue => {
                if self.queue.needs_load() {
                    self.refresh_queue(true);
                }
            }
            Page::Downloads => {}
            Page::Settings => {}
        }
    }

    /// Clears account data while preserving request serials that reject late answers.
    pub(super) fn reset_data(&mut self) {
        self.deferred_takeover = None;
        self.transfer_started = None;
        self.takeover_origin = None;
        self.drop_held_requests();
        self.transferring_to = None;
        self.remote_plays_pending = 0;
        self.local_history = Default::default();
        // A held Liked Songs play belongs to the signed-out account.
        self.liked_play_wait = None;
        self.liked_artist_counts.clear();
        self.liked_artist_counts_rev = u64::MAX;
        self.pending_remote_volume = None;
        self.settled_remote_volume = None;
        self.chosen_repeat = None;
        self.queued_remote_volume = None;
        self.remote_volume_writes.clear();
        self.remote_volume_refused_at = None;
        self.local_transfer_sequence = None;
        self.queue_start_pending = None;
        self.pending_album_queues.clear();
        self.pending_queue_batches.clear();
        self.last_album_queue = None;
        self.cover_uploads.clear();
        self.uploaded_covers.clear();
        // Questions about the signed-out account's playlists go with it.
        self.duplicate_prompts.clear();
        if matches!(self.dialog, Some(Dialog::ConfirmPlaylistDuplicates { .. })) {
            self.dialog = None;
        }
        // Pages still on their way belong to the signed-out account's load.
        self.library = Library {
            playlists_generation: self.library.playlists_generation,
            ..Library::default()
        };
        self.liked_songs = crate::liked::LikedSongs::default();
        self.liked_recheck_at = None;
        // Friends belong to the signed-out account; an answer still on its
        // way is dropped.
        self.friends = Loadable::NotLoaded;
        self.friends_in_flight = false;
        self.friends_fetched_at = None;
        self.friends_generation += 1;
        // Answers still on their way belong to the signed-out account's
        // Home.
        self.home = HomeData {
            generation: self.home.generation,
            top_songs_generation: self.home.top_songs_generation,
            top_tracks_generations: [
                self.home.top_tracks_generations[0] + 1,
                self.home.top_tracks_generations[1] + 1,
                self.home.top_tracks_generations[2] + 1,
            ],
            top_songs_generations: [
                self.home.top_songs_generations[0] + 1,
                self.home.top_songs_generations[1] + 1,
                self.home.top_songs_generations[2] + 1,
            ],
            made_for_you_generation: self.home.made_for_you_generation,
            new_releases_generation: self.home.new_releases_generation,
            new_release_tracks_generation: self.home.new_release_tracks_generation,
            ..HomeData::default()
        };
        self.playlist_pages.clear();
        self.album_pages.clear();
        self.song_playlists.clear();
        self.hidden_songs.clear();
        self.hidden_songs_revision = self.hidden_songs_revision.wrapping_add(1);
        self.hidden_songs_requested = false;
        self.prerelease_request = None;
        self.artist_pages.clear();
        self.artist_prereleases.clear();
        self.artist_biographies.clear();
        self.artist_metadata_reads.clear();
        self.play_counts.clear();
        self.album_unplayable.clear();
        self.play_count_reads.clear();
        self.play_count_generation = self.play_count_generation.wrapping_add(1);
        self.show_pages.clear();
        self.album_types_requested.clear();
        self.audiobook_shows.clear();
        self.audiobooks_requested.clear();
        self.playlist_headers.clear();
        self.playlist_headers_requested.clear();
        self.confirmed_ep_albums.clear();
        self.track_credits.clear();
        self.saved.clear();
        self.saved_pending.clear();
        self.track_recordings.clear();
        self.recording_uris.clear();
        self.playlist_availability.clear();
        self.saved_recordings.clear();
        self.saved_writes.clear();
        self.queue = Loadable::NotLoaded;
        self.queue_shuffle_pending = None;
        self.queue_reorder_pending = None;
        self.queue_removed = None;
        self.devices.clear();
        self.control_devices_stale = true;
        self.devices_fetched_at = None;
        self.devices_failed = false;
        self.devices_failure = None;
        self.devices_failed_at = None;
        self.search.results = Loadable::NotLoaded;
        self.search.committed.clear();
        self.search.committed_run = None;
        self.search.typed_entry = None;
        self.search.playlists = None;
        self.search.serial += 1;
        self.search.catalogue_pending = false;
        self.search.playlists_pending = false;
        self.search.error = None;
        self.table_rows.clear();
        self.page_used.clear();
        self.track_used.clear();
        self.copied_songs.clear();
        self.pending_pastes.clear();
    }

    /// Drop table-row caches whose pages are gone, and cap what remains.
    pub fn retain_table_rows(&mut self, current: &Page) {
        const MAX_TABLE_ROW_CACHES: usize = 2;
        self.table_rows.retain(|page, _| {
            page == current
                || match page {
                    Page::Playlist(id) => self.playlist_pages.contains_key(id),
                    Page::Album(id) => self.album_pages.contains_key(id),
                    Page::LikedSongs | Page::TopSongs | Page::NewReleases => true,
                    _ => false,
                }
        });
        if self.table_rows.len() <= MAX_TABLE_ROW_CACHES {
            return;
        }
        let mut keep = HashSet::from([current.clone()]);
        if let Some(page) = self.history.get(self.history_index) {
            keep.insert(page.clone());
        }
        if self.history_index > 0
            && let Some(page) = self.history.get(self.history_index - 1)
        {
            keep.insert(page.clone());
        }
        self.table_rows.retain(|page, _| keep.contains(page));
        while self.table_rows.len() > MAX_TABLE_ROW_CACHES {
            let drop = self
                .table_rows
                .keys()
                .find(|page| *page != current)
                .cloned();
            match drop {
                Some(page) => {
                    self.table_rows.remove(&page);
                }
                None => break,
            }
        }
    }

    pub fn table_rows_retained_bytes(&self) -> usize {
        self.table_rows
            .values()
            .map(TableRowsCache::retained_bytes)
            .sum()
    }
}

#[cfg(test)]
mod tests;
