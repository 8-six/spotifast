//! Opening pages, loading what they show a window at a time, and letting go of those no longer shown.

use super::*;

/// How many playlists one look at the heart's checklist reads for the song.
pub(super) const SONG_PLAYLIST_READS: usize = 20;

/// How often the playlist on screen is checked for changes made on Spotify:
/// one read of its header, which costs no Web API quota for a playlist the
/// playback session reads.
pub(super) const PLAYLIST_CHECK: Duration = Duration::from_secs(5 * 60);

/// The same for the account's own playlists, which its app reads.
pub(super) const OWN_PLAYLIST_CHECK: Duration = Duration::from_secs(15 * 60);

/// A header this recent is current enough to play from.
pub(super) const PLAYLIST_PLAY_CHECK: Duration = Duration::from_secs(60);

/// Delay before reading a playlist's metadata again while Spotify still
/// reports the snapshot from before a write.
pub(super) const PLAYLIST_SNAPSHOT_RECHECK: Duration = Duration::from_secs(1);

pub(super) fn page_related_needs_load(pages: &HashMap<String, ArtistPage>, id: &str) -> bool {
    pages.get(id).is_some_and(|page| page.related.needs_load())
}

pub(super) fn friendly_page_error(locale: Locale, error: &crate::api::ApiError) -> String {
    if error.is_network() {
        return gettext(locale, "Network connection error. Check your connection.").into_owned();
    }
    match error.status() {
        Some(403) | Some(404) => gettext(
            locale,
            "Spotify doesn't make this playlist's songs available to third-party apps.",
        )
        .into_owned(),
        _ => error.to_string(),
    }
}

pub(super) fn friendly_api_error(locale: Locale, error: &crate::api::ApiError) -> String {
    if error.is_network() {
        gettext(locale, "Network connection error. Check your connection.").into_owned()
    } else {
        error.to_string()
    }
}

pub(super) fn evict_lru_map<V>(
    map: &mut HashMap<String, V>,
    used: &HashMap<Page, Instant>,
    to_page: impl Fn(&str) -> Page,
    protected: &HashSet<String>,
    max: usize,
) {
    if map.len() <= max {
        return;
    }
    let overflow = map.len() - max;
    let mut victims: Vec<(Option<Instant>, String)> = map
        .keys()
        .filter(|id| !protected.contains(*id))
        .map(|id| {
            let used = used.get(&to_page(id)).copied();
            (used, id.clone())
        })
        .collect();
    victims.sort();
    for (_, id) in victims.into_iter().take(overflow) {
        map.remove(&id);
    }
}

impl App {
    // ---- derived state -----------------------------------------------------

    pub fn page(&self) -> &Page {
        &self.history[self.history_index]
    }

    pub fn is_connected(&self) -> bool {
        matches!(self.auth, AuthStatus::Connected { .. })
    }

    pub fn ensure_loaded(&mut self, page: Page) {
        if !self.is_connected() {
            if self.previewing() {
                self.restore_previewed(&page);
            }
            return;
        }
        match page {
            Page::Home => {
                if self.network_reachable {
                    // A refresh that failed behind cached shelves is read
                    // again on opening Home, without waiting ten minutes.
                    self.load_home(self.home.refresh_failed);
                }
            }
            Page::TopSongs => {
                if self.network_reachable {
                    self.load_top_songs(false);
                }
            }
            Page::NewReleases => {
                if self.network_reachable {
                    self.load_new_release_page(false);
                }
            }
            Page::Search | Page::Stats | Page::SmartShuffle => {}
            Page::LocalFiles => self.load_local_library(),
            Page::LikedSongs => self.ensure_liked_songs(),
            // The playlists come with the account.
            Page::Playlists => {}
            Page::Albums => {
                if self.network_reachable && !self.library.albums.loaded_once {
                    self.load_more(Page::Albums);
                }
            }
            Page::Artists => {
                if self.network_reachable && !self.library.artists.loaded_once {
                    self.load_more(Page::Artists);
                }
            }
            Page::Podcasts => {
                if self.network_reachable && !self.library.shows.loaded_once {
                    self.load_more(Page::Podcasts);
                }
            }
            Page::Episodes => {
                if self.network_reachable && !self.library.episodes.loaded_once {
                    self.load_more(Page::Episodes);
                }
            }
            Page::Playlist(id) => {
                let needs_generation = self
                    .playlist_pages
                    .get(&id)
                    .is_none_or(|page| page.generation == 0);
                if needs_generation {
                    self.load_generation += 1;
                    self.playlist_pages
                        .entry(id.clone())
                        .or_default()
                        .generation = self.load_generation;
                }
                let page = self.playlist_pages.entry(id.clone()).or_default();
                let generation = page.generation;
                if page.playlist.needs_load() && self.network_reachable {
                    page.playlist = Loadable::Loading;
                    page.header_without_session = !self.local_ready;
                    self.backend.api(ApiRequest::Playlist {
                        id: id.clone(),
                        generation,
                    });
                }
                if !page.items.loaded_once && page.items.can_load_more() {
                    if self.network_reachable {
                        page.items.loading = true;
                        page.items_without_session = (!self.local_ready).then_some(0);
                        self.backend.api(ApiRequest::PlaylistItems {
                            id: id.clone(),
                            offset: 0,
                            generation,
                            bulk: false,
                        });
                    }
                    // Disk progress is adopted only if Spotify's snapshot
                    // still matches.
                    let page = self.playlist_pages.entry(id.clone()).or_default();
                    if !page.cache_checked && page.cache_requested != Some(generation) {
                        page.cache_requested = Some(generation);
                        self.backend.send(Command::LoadPlaylistCache {
                            id: id.clone(),
                            generation,
                            account: None,
                        });
                    }
                }
                if self.network_reachable {
                    self.request_contains(vec![format!("spotify:playlist:{id}")]);
                }
            }
            Page::Album(id) => {
                // A countdown read before the release still greys out the
                // songs once they are out. Read the album as it is now (#1494).
                let now = jiff::Timestamp::now().as_second();
                if self.network_reachable
                    && self.album_pages.get(&id).is_some_and(|page| {
                        page.prerelease
                            .as_ref()
                            .is_some_and(|data| data.released_since_read(now))
                    })
                {
                    self.album_pages.remove(&id);
                }
                if !self.album_pages.contains_key(&id) {
                    self.load_generation = self.load_generation.wrapping_add(1);
                    self.album_pages.insert(
                        id.clone(),
                        AlbumPage {
                            generation: self.load_generation,
                            ..Default::default()
                        },
                    );
                }
                let page = self.album_pages.entry(id.clone()).or_default();
                if page.album.needs_load() && self.network_reachable {
                    page.album = Loadable::Loading;
                    self.backend.api(ApiRequest::Album { id: id.clone() });
                }
                if self.network_reachable {
                    self.request_contains(vec![format!("spotify:album:{id}")]);
                }
            }
            Page::Artist(id) => {
                self.ensure_liked_songs();
                if self.liked_songs.cache_checked
                    && self.library.liked.can_load_more()
                    && self.network_reachable
                {
                    self.load_more(Page::LikedSongs);
                }
                let page = self.artist_pages.entry(id.clone()).or_default();
                if self.network_reachable {
                    if page.artist.needs_load() {
                        page.artist = Loadable::Loading;
                        self.backend.api(ApiRequest::Artist { id: id.clone() });
                    }
                    let filter = page.filter;
                    self.load_artist_albums(&id, filter);
                    if page_related_needs_load(&self.artist_pages, &id) {
                        if let Some(page) = self.artist_pages.get_mut(&id) {
                            page.related = Loadable::Loading;
                        }
                        self.backend
                            .api(ApiRequest::RelatedArtists { id: id.clone() });
                    }
                    self.request_artist_playlists(&id);
                    self.request_contains(vec![format!("spotify:artist:{id}")]);
                }
            }
            Page::ArtistLikedSongs(id) => {
                self.ensure_liked_songs();
                if self.liked_songs.cache_checked
                    && self.library.liked.can_load_more()
                    && self.network_reachable
                {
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
            Page::Show(id) => {
                let page = self.show_pages.entry(id.clone()).or_default();
                if page.show.needs_load() && self.network_reachable {
                    page.show = Loadable::Loading;
                    self.backend.api(ApiRequest::Show { id: id.clone() });
                }
                if self.network_reachable {
                    self.request_contains(vec![format!("spotify:show:{id}")]);
                }
            }
            Page::Radio(seed) => {
                if self.network_reachable {
                    self.load_radio(&seed);
                }
            }
            Page::Queue => {
                if self.network_reachable {
                    self.refresh_queue(true);
                }
            }
            Page::Downloads => {}
            Page::Settings => self.refresh_autostart(),
        }
    }

    pub(super) fn request_artist_top_tracks(&mut self, id: &str) {
        let Some(page) = self.artist_pages.get_mut(id) else {
            return;
        };
        self.artist_top_tracks_generation = self.artist_top_tracks_generation.wrapping_add(1);
        let generation = self.artist_top_tracks_generation;
        page.top_tracks_generation = generation;
        page.top_tracks = Loadable::Loading;
        page.top_tracks_without_session = !self.local_ready;
        self.backend.api(ApiRequest::ArtistTopTracks {
            id: id.to_owned(),
            generation,
        });
    }

    pub(super) fn load_artist_albums(&mut self, id: &str, filter: DiscographyFilter) {
        let Some(page) = self.artist_pages.get_mut(id) else {
            return;
        };
        let list = page.albums.entry(filter.groups().to_string()).or_default();
        if !list.loaded_once && list.can_load_more() {
            list.loading = true;
            self.backend.api(ApiRequest::ArtistAlbums {
                id: id.to_string(),
                groups: filter.groups().to_string(),
                offset: 0,
            });
        }
    }

    pub fn load_more(&mut self, page: Page) {
        if !self.network_reachable {
            if matches!(page, Page::LikedSongs | Page::ArtistLikedSongs(_))
                && !self.liked_songs.cache_checked
            {
                self.ensure_liked_songs();
            }
            return;
        }
        match page {
            Page::LikedSongs | Page::ArtistLikedSongs(_) => {
                if !self.liked_songs.cache_checked {
                    self.ensure_liked_songs();
                } else if let Some(offset) = self.liked_songs.request_offset() {
                    self.request_liked_page(offset);
                }
            }
            Page::Albums => {
                let list = &mut self.library.albums;
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend.api(ApiRequest::SavedAlbums { offset });
                }
            }
            Page::Artists => {
                let list = &mut self.library.artists;
                if list.can_load_more() {
                    list.loading = true;
                    self.backend.api(ApiRequest::FollowedArtists {
                        after: list.after.clone(),
                    });
                }
            }
            Page::Podcasts => {
                let list = &mut self.library.shows;
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend.api(ApiRequest::SavedShows { offset });
                }
            }
            Page::Episodes => {
                let list = &mut self.library.episodes;
                if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                    list.loading = true;
                    self.backend.api(ApiRequest::SavedEpisodes { offset });
                }
            }
            Page::Playlist(id) => {
                self.report_lagging_snapshot(&id);
                if self.playlist_pages.get(&id).is_some_and(|page| {
                    page.pending_writes > 0
                        || page.optimistic_snapshot.is_some()
                        || page.items.error.is_some()
                }) {
                    return;
                }
                let restart_from_top = self.playlist_pages.get(&id).is_some_and(|page| {
                    page.items.base_offset > 0
                        && (!page.filter.trim().is_empty()
                            || self.table_sorts.contains_key(&Page::Playlist(id.clone())))
                });
                if restart_from_top {
                    self.load_playlist_items_at(&id, 0);
                    return;
                }
                let bulk = self.wants_whole_playlist(&id);
                if let Some(page) = self.playlist_pages.get_mut(&id) {
                    let list = &mut page.items;
                    if let Some(offset) = list
                        .window_request
                        .or(list.next_offset)
                        .filter(|_| list.can_load_more())
                    {
                        list.loading = true;
                        page.items_without_session = (!self.local_ready).then_some(offset);
                        self.backend.api(ApiRequest::PlaylistItems {
                            id,
                            offset,
                            generation: page.generation,
                            bulk,
                        });
                    }
                }
            }
            Page::Album(id) => {
                if let Some(page) = self.album_pages.get_mut(&id) {
                    let list = &mut page.tracks;
                    if list.base_offset > 0
                        && self.table_sorts.contains_key(&Page::Album(id.clone()))
                    {
                        self.load_generation = self.load_generation.wrapping_add(1);
                        page.generation = self.load_generation;
                        let total = list.total;
                        list.reset();
                        list.total = total;
                    }
                    if let Some(offset) = list
                        .window_request
                        .or(list.next_offset)
                        .filter(|_| list.can_load_more())
                    {
                        list.loading = true;
                        self.backend.api(ApiRequest::AlbumTracks {
                            id,
                            offset,
                            generation: page.generation,
                        });
                    }
                }
            }
            Page::Show(id) => {
                if let Some(page) = self.show_pages.get_mut(&id) {
                    let list = &mut page.episodes;
                    if let Some(offset) = list.next_offset.filter(|_| list.can_load_more()) {
                        list.loading = true;
                        self.backend.api(ApiRequest::ShowEpisodes { id, offset });
                    }
                }
            }
            Page::Home => {
                if let Some(offset) = self.library.playlists_next.take() {
                    self.library.playlists_asked = Some(offset);
                    self.backend.api(ApiRequest::MyPlaylists {
                        offset,
                        generation: self.library.playlists_generation,
                    });
                }
            }
            Page::Search => self.load_more_search(),
            _ => {}
        }
    }

    /// Scrolling for rows that can't be read until Spotify's snapshot catches
    /// up, after the rechecks gave up, says so rather than just stopping.
    pub(super) fn report_lagging_snapshot(&mut self, id: &str) {
        let locale = self.locale;
        if let Some(page) = self.playlist_pages.get_mut(id)
            && page.optimistic_snapshot.is_some()
            && page.pending_writes == 0
            && page.snapshot_rechecks > 3
            && page.items.error.is_none()
        {
            page.items.fail(
                gettext(
                    locale,
                    "Spotify hasn't confirmed your playlist changes yet. Try refreshing again.",
                )
                .into_owned(),
            );
        }
    }

    pub(super) fn load_window(&mut self, page: Page, position: u32) {
        match page {
            Page::LikedSongs => {
                if self.network_reachable
                    && let Some(offset) = self.liked_songs.request_window(position)
                {
                    self.request_liked_page(offset);
                }
            }
            Page::Playlist(id) => {
                self.report_lagging_snapshot(&id);
                let Some(page) = self.playlist_pages.get_mut(&id) else {
                    return;
                };
                if page.pending_writes > 0
                    || page.optimistic_snapshot.is_some()
                    || !page.filter.trim().is_empty()
                    || self.table_sorts.contains_key(&Page::Playlist(id.clone()))
                {
                    return;
                }
                let offset = page.items.window_at(position, PLAYLIST_PAGE_SIZE);
                if let Some(offset) = offset {
                    page.items_without_session = (!self.local_ready).then_some(offset);
                    self.backend.api(ApiRequest::PlaylistItems {
                        id,
                        offset,
                        generation: page.generation,
                        bulk: false,
                    });
                }
            }
            Page::Album(id) => {
                let Some(page) = self.album_pages.get_mut(&id) else {
                    return;
                };
                if self.table_sorts.contains_key(&Page::Album(id.clone())) {
                    return;
                }
                if let Some(offset) = page.tracks.window_at(position, 50) {
                    self.backend.api(ApiRequest::AlbumTracks {
                        id,
                        offset,
                        generation: page.generation,
                    });
                }
            }
            _ => {}
        }
    }

    /// Reads the header of an open playlist again when the last read is
    /// older than `after`, or than the usual spacing. Spotify changes some
    /// playlists by itself, such as Release Radar, and others are edited
    /// elsewhere; a changed snapshot in the answer reads the rows again.
    pub(super) fn check_playlist(&mut self, id: &str, after: Option<Duration>) {
        if !self.network_reachable || self.offline || !self.is_connected() {
            return;
        }
        let own = self.playlist_pages.get(id).is_some_and(|page| {
            let owner = page
                .playlist
                .get()
                .and_then(|list| list.owner.id.as_deref());
            owner.is_some() && owner == self.user_id()
        });
        let after = match after {
            Some(after) if !own => after,
            _ if own => OWN_PLAYLIST_CHECK,
            _ => PLAYLIST_CHECK,
        };
        let session = self.local_ready;
        let Some(page) = self.playlist_pages.get_mut(id) else {
            return;
        };
        if page.playlist.get().is_none()
            || !page.items.loaded_once
            || page.items.loading
            || page.items.error.is_some()
            || page.pending_writes > 0
            || page.optimistic_snapshot.is_some()
            || page.header_checked_at.is_none_or(|at| at.elapsed() < after)
        {
            return;
        }
        page.header_checked_at = Some(Instant::now());
        page.header_check = true;
        page.header_without_session = !session;
        self.backend.api(ApiRequest::Playlist {
            id: id.to_string(),
            generation: page.generation,
        });
    }

    pub(super) fn request_liked_page(&mut self, offset: u32) {
        self.backend.api(ApiRequest::SavedTracks {
            offset,
            generation: self.liked_songs.generation,
        });
        self.library.liked.loading = true;
    }

    pub(super) fn retry_window(&mut self, page: Page) {
        match &page {
            Page::LikedSongs => {
                if self.library.liked.error.is_none()
                    || self.library.liked.loading
                    || !self.network_reachable
                {
                    return;
                }
                self.library.liked.error = None;
                match self.liked_songs.retry(jiff::Timestamp::now().as_second()) {
                    Some(offset) => self.request_liked_page(offset),
                    None => self.refresh_liked_songs(),
                }
                return;
            }
            Page::Playlist(id) => {
                let Some(playlist) = self.playlist_pages.get_mut(id) else {
                    return;
                };
                if playlist.pending_writes > 0 || playlist.optimistic_snapshot.is_some() {
                    // A failed snapshot confirmation must retry that confirmation
                    // before any replacement rows can be requested.
                    self.reload(page);
                    return;
                }
                if playlist.items.error.is_none() || !playlist.items.can_load_more() {
                    return;
                }
                playlist.items.error = None;
            }
            Page::Album(id) => {
                let Some(album) = self.album_pages.get_mut(id) else {
                    return;
                };
                if album.tracks.error.is_none() || !album.tracks.can_load_more() {
                    return;
                }
                album.tracks.error = None;
            }
            _ => return,
        }
        self.load_more(page);
    }

    /// Whether a playlist's table waits on every row: a sort is not final,
    /// and a filter may not have found its songs, until the last row is in.
    pub(super) fn wants_whole_playlist(&self, id: &str) -> bool {
        self.table_sorts
            .contains_key(&Page::Playlist(id.to_string()))
            || self
                .playlist_pages
                .get(id)
                .is_some_and(|page| !page.filter.trim().is_empty())
    }

    pub(super) fn load_playlist_items_at(&mut self, id: &str, offset: u32) {
        let generation = {
            let Some(page) = self.playlist_pages.get_mut(id) else {
                return;
            };
            self.load_generation += 1;
            page.generation = self.load_generation;
            let total = page.items.total;
            page.items.reset_at(offset);
            page.items.total = total;
            page.items.loading = true;
            page.tail_checked = false;
            page.cache_restored_through = None;
            page.pending_cache = None;
            page.cache_checked = true;
            page.cache_append_valid = false;
            page.local_additions.clear();
            page.optimistic_snapshot = None;
            page.snapshot_rechecks = 0;
            page.snapshot_recheck_at = None;
            page.refresh_after_write = false;
            page.items_without_session = (!self.local_ready).then_some(offset);
            page.generation
        };
        self.clear_picked_rows();
        let bulk = self.wants_whole_playlist(id);
        self.backend.api(ApiRequest::PlaylistItems {
            id: id.to_string(),
            offset,
            generation,
            bulk,
        });
    }

    pub(super) fn reload(&mut self, page: Page) {
        match &page {
            Page::Home => self.load_home(true),
            Page::TopSongs => self.load_top_songs(true),
            Page::NewReleases => {
                self.load_new_releases();
                self.load_new_release_page(true);
            }
            Page::LikedSongs | Page::ArtistLikedSongs(_) => {
                self.refresh_liked_songs();
                return;
            }
            Page::Playlists => self.load_playlists(),
            Page::Albums => self.library.albums.reset(),
            Page::Artists => self.library.artists.reset(),
            Page::Podcasts => self.library.shows.reset(),
            Page::Episodes => self.library.episodes.reset(),
            Page::Playlist(id) => {
                if let Some(playlist) = self.playlist_pages.get_mut(id) {
                    playlist.items.loading = true;
                    playlist.items.error = None;
                    if playlist.pending_writes > 0 || playlist.optimistic_snapshot.is_some() {
                        // A refresh must not turn pre-write rows into a new,
                        // apparently current generation. Wait for the write's
                        // metadata confirmation before asking for rows.
                        playlist.refresh_after_write = true;
                        playlist.snapshot_rechecks = 0;
                        playlist.snapshot_recheck_at = None;
                        if playlist.pending_writes == 0 {
                            playlist.header_without_session = !self.local_ready;
                            self.backend.api(ApiRequest::Playlist {
                                id: id.clone(),
                                generation: playlist.generation,
                            });
                        }
                        return;
                    }
                    playlist.refresh_after_write = false;
                    playlist.header_check = false;
                    self.load_generation += 1;
                    playlist.generation = self.load_generation;
                    playlist.items.clear_windows();
                    playlist.cache_checked = true;
                    playlist.cache_restored_through = None;
                    playlist.pending_cache = None;
                    playlist.cache_append_valid = false;
                    playlist.local_additions.clear();
                    playlist.optimistic_snapshot = None;
                    playlist.snapshot_rechecks = 0;
                    playlist.snapshot_recheck_at = None;
                    playlist.header_without_session = !self.local_ready;
                    playlist.items_without_session = (!self.local_ready).then_some(0);
                    self.backend.api(ApiRequest::Playlist {
                        id: id.clone(),
                        generation: playlist.generation,
                    });
                    self.backend.api(ApiRequest::PlaylistItems {
                        id: id.clone(),
                        offset: 0,
                        generation: playlist.generation,
                        bulk: false,
                    });
                    return;
                }
            }
            Page::Album(id) => {
                self.album_pages.remove(id);
            }
            Page::Artist(id) => {
                self.artist_pages.remove(id);
                let uri = format!("spotify:artist:{id}");
                if self.play_count_reads.get(&uri) != Some(&PlayCountRead::Asked) {
                    self.play_count_reads.remove(&uri);
                }
            }
            Page::Show(id) => {
                // Refresh keeps the podcast and its episodes on screen; the
                // new episode list replaces them when it arrives.
                if self.network_reachable
                    && let Some(page) = self.show_pages.get_mut(id)
                    && matches!(page.show, Loadable::Loaded(_))
                {
                    page.episodes.loading = true;
                    page.episodes.error = None;
                    page.episodes.window_request = None;
                    self.backend.api(ApiRequest::Show { id: id.clone() });
                    return;
                }
                self.show_pages.remove(id);
            }
            Page::Radio(seed) => {
                // A new mix replaces the songs on screen when it arrives.
                if self.refresh_radio(seed) {
                    return;
                }
                self.radio_pages.remove(seed);
            }
            Page::Queue => self.queue = Loadable::NotLoaded,
            _ => {}
        }
        self.ensure_loaded(page);
    }

    /// An endpoint denial is not an empty recommendation response. Keep any
    /// recommendations already shown; without a usable result, omit the shelf.
    /// Do not remember a permanent capability verdict: Home refresh tries again.
    pub(crate) fn receive_recommendations(
        &mut self,
        result: Result<Vec<Track>, crate::api::ApiError>,
    ) {
        if result
            .as_ref()
            .is_err_and(|error| matches!(error.status(), Some(403 | 404)))
            && self.home.recommendations.get().is_none_or(Vec::is_empty)
        {
            self.home.recommendations = Loadable::Loaded(Vec::new());
        } else if self.home.recommendations.get().is_some_and(Vec::is_empty) {
            self.home.recommendations = Loadable::from_result(result);
        } else {
            self.home.recommendations.refresh(result);
        }
    }

    // ---- navigation ------------------------------------------------------------

    pub fn open(&mut self, page: Page) {
        self.pending_link = None;
        self.linked_song = None;
        self.prerelease_request = None;
        self.touch_page(&page);
        if *self.page() == page {
            self.ensure_loaded(page.clone());
            self.retain_table_rows(&page);
            return;
        }
        self.history.truncate(self.history_index + 1);
        self.history.push(page.clone());
        if self.history.len() > 60 {
            self.history.remove(0);
        }
        self.history_index = self.history.len() - 1;
        self.show_devices = false;
        self.ensure_loaded(page.clone());
        self.retain_table_rows(&page);
        self.evict_stale_pages();
    }

    pub fn can_go_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    pub(super) fn touch_page(&mut self, page: &Page) {
        self.page_used.insert(page.clone(), Instant::now());
    }

    pub(super) fn read_cached_track(&mut self, id: &str) -> Option<Track> {
        let track = self.track_cache.get(id).cloned()?;
        self.track_used.insert(id.to_owned(), Instant::now());
        Some(track)
    }

    /// Drops page caches that exceed the cap, keeping the open page, the
    /// playing context, and the most recently used pages. History does not
    /// protect a page from the cap. Track metadata is an LRU of 800.
    /// Table-row copies of dropped playlist and album pages go with them.
    pub(super) fn evict_stale_pages(&mut self) {
        const MAX_PLAYLIST_PAGES: usize = 12;
        const MAX_ALBUM_PAGES: usize = 16;
        const MAX_ARTIST_PAGES: usize = 10;
        const MAX_SHOW_PAGES: usize = 8;
        const MAX_RADIO_PAGES: usize = 6;
        const MAX_TRACK_CACHE: usize = 800;

        let mut protected_playlists = HashSet::new();
        for (id, page) in &self.playlist_pages {
            if page.pending_writes > 0
                || page.optimistic_snapshot.is_some()
                || page.cover_read_at.is_some()
            {
                protected_playlists.insert(id.clone());
            }
        }
        let mut protected_albums = HashSet::new();
        let mut protected_artists = HashSet::new();
        let mut protected_shows = HashSet::new();
        let mut protected_radios = HashSet::new();
        if let Some(seed) = self
            .playing_context_uri()
            .and_then(|uri| util::station_seed(&uri))
        {
            protected_radios.insert(seed);
        }
        match self.page() {
            Page::Playlist(id) => {
                protected_playlists.insert(id.clone());
            }
            Page::Album(id) => {
                protected_albums.insert(id.clone());
            }
            Page::Artist(id) | Page::ArtistLikedSongs(id) => {
                protected_artists.insert(id.clone());
            }
            Page::Show(id) => {
                protected_shows.insert(id.clone());
            }
            Page::Radio(seed) => {
                protected_radios.insert(seed.clone());
            }
            _ => {}
        }
        if let Some(uri) = self.playing_context_uri()
            && let Some(kind) = util::uri_kind(&uri)
            && let Some(id) = util::uri_id(&uri)
        {
            match kind {
                "playlist" => {
                    protected_playlists.insert(id.to_string());
                }
                "album" => {
                    protected_albums.insert(id.to_string());
                }
                "artist" => {
                    protected_artists.insert(id.to_string());
                }
                "show" => {
                    protected_shows.insert(id.to_string());
                }
                _ => {}
            }
        }
        evict_lru_map(
            &mut self.playlist_pages,
            &self.page_used,
            |id| Page::Playlist(id.to_string()),
            &protected_playlists,
            MAX_PLAYLIST_PAGES,
        );
        evict_lru_map(
            &mut self.album_pages,
            &self.page_used,
            |id| Page::Album(id.to_string()),
            &protected_albums,
            MAX_ALBUM_PAGES,
        );
        evict_lru_map(
            &mut self.artist_pages,
            &self.page_used,
            |id| Page::Artist(id.to_string()),
            &protected_artists,
            MAX_ARTIST_PAGES,
        );
        evict_lru_map(
            &mut self.show_pages,
            &self.page_used,
            |id| Page::Show(id.to_string()),
            &protected_shows,
            MAX_SHOW_PAGES,
        );
        evict_lru_map(
            &mut self.radio_pages,
            &self.page_used,
            |seed| Page::Radio(seed.to_string()),
            &protected_radios,
            MAX_RADIO_PAGES,
        );
        self.page_used.retain(|page, _| match page {
            Page::Playlist(id) => self.playlist_pages.contains_key(id),
            Page::Album(id) => self.album_pages.contains_key(id),
            Page::Artist(id) => self.artist_pages.contains_key(id),
            Page::Show(id) => self.show_pages.contains_key(id),
            Page::Radio(seed) => self.radio_pages.contains_key(seed),
            _ => true,
        });
        if self.track_cache.len() > MAX_TRACK_CACHE {
            let playing = self.now_playing().and_then(|now| now.id);
            let overflow = self.track_cache.len() - MAX_TRACK_CACHE;
            let mut victims: Vec<(Option<Instant>, String)> = self
                .track_cache
                .keys()
                .filter(|id| playing.as_ref() != Some(*id))
                .map(|id| {
                    let used = self.track_used.get(id).copied();
                    (used, id.clone())
                })
                .collect();
            victims.sort();
            for (_, id) in victims.into_iter().take(overflow) {
                self.track_cache.remove(&id);
                self.track_used.remove(&id);
            }
        }
        let current = self.page().clone();
        self.retain_table_rows(&current);
    }

    /// Asks for the playlists made around an artist once its name is known,
    /// for its page's Featuring shelf.
    pub(super) fn request_artist_playlists(&mut self, id: &str) {
        if !self.network_reachable || !self.is_connected() {
            return;
        }
        let Some(page) = self.artist_pages.get_mut(id) else {
            return;
        };
        let Some(name) = page.artist.get().map(|artist| artist.name.clone()) else {
            return;
        };
        if name.trim().is_empty() || !page.playlists.needs_load() {
            return;
        }
        page.playlists = Loadable::Loading;
        self.backend.api(ApiRequest::ArtistPlaylists {
            id: id.to_string(),
            name,
        });
    }
}

#[cfg(test)]
mod tests;
