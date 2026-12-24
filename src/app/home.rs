//! The Home page's shelves.

use super::*;

/// How long the Home podcast shelf's episodes stay fresh: new episodes come
/// out rarely, and each saved show costs a Web API request.
pub(super) const HOME_PODCASTS_FRESH: Duration = Duration::from_secs(60 * 60);

/// How many plays the Home shelf asks for: it shows sixteen cards.
pub(super) const HOME_RECENTS: u32 = 50;

/// How many saved podcasts Home reads new episodes from, most recently
/// saved first. Each costs one request per Home refresh.
pub(super) const HOME_PODCAST_SHOWS: usize = 8;

/// How many plays the Recents tab asks for at a time. Spotify's own
/// endpoint limit is fifty. A shorter page marks the end.
pub(super) const RECENTS_PAGE: u32 = 50;

impl App {
    /// Fills the Home shelves Spotify has not answered for yet.
    pub(super) fn restore_home(&mut self, cached: HomeSnapshot) {
        let home = &mut self.home;
        if let Some(recent) = cached.recently_played
            && home.recently_played.get().is_none()
        {
            home.recently_played = Loadable::Loaded(recent);
        }
        if let Some(artists) = cached.top_artists
            && home.top_artists.get().is_none()
        {
            home.top_artists = Loadable::Loaded(artists);
        }
        if let Some(tracks) = cached.top_tracks
            && home.top_tracks_by_period[0].get().is_none()
        {
            home.top_tracks_by_period[0] = Loadable::Loaded(tracks);
        }
        if let Some(tracks) = cached.top_tracks_medium
            && home.top_tracks_by_period[1].get().is_none()
        {
            home.top_tracks_by_period[1] = Loadable::Loaded(tracks);
        }
        if let Some(tracks) = cached.top_tracks_long
            && home.top_tracks_by_period[2].get().is_none()
        {
            home.top_tracks_by_period[2] = Loadable::Loaded(tracks);
        }
        if !home.top_period_selected && home.top_tracks.get().is_none() {
            let idx = cached.top_period.index();
            if let Some(tracks) = home.top_tracks_by_period[idx].get().cloned() {
                home.top_period = cached.top_period;
                home.top_tracks = Loadable::Loaded(tracks);
            } else if let Some(tracks) = home.top_tracks_by_period[home.top_period.index()]
                .get()
                .cloned()
            {
                home.top_tracks = Loadable::Loaded(tracks);
            }
        } else if home.top_tracks.get().is_none() {
            let idx = home.top_period.index();
            if let Some(tracks) = home.top_tracks_by_period[idx].get().cloned() {
                home.top_tracks = Loadable::Loaded(tracks);
            }
        }
        if home.made_for_you.get().is_none() {
            let personalized = cached.made_for_you.is_some() && cached.made_for_you_personalized;
            let playlists = cached.made_for_you.or_else(|| {
                (!cached.discover.is_empty()).then(|| {
                    ["Discover Weekly", "Release Radar", "Daily Mix", "daylist"]
                        .iter()
                        .filter_map(|term| cached.discover.get(*term))
                        .flatten()
                        .cloned()
                        .collect()
                })
            });
            if let Some(mut playlists) = playlists {
                playlists
                    .retain(|playlist| playlist.uri != crate::made_for_you::UNSUPPORTED_DJ_URI);
                home.made_for_you = Loadable::Loaded(playlists);
                home.made_for_you_personalized = personalized;
            }
        }
        if let Some(mixes) = cached.top_mixes
            && home.top_mixes.get().is_none()
        {
            home.top_mixes = Loadable::Loaded(mixes);
        }
        if let Some(shelves) = cached.shelves
            && home.shelves.get().is_none()
        {
            home.shelves = Loadable::Loaded(shelves);
        }
        if let Some(albums) = cached.new_releases
            && home.new_releases.get().is_none()
        {
            home.new_releases = Loadable::Loaded(albums);
        }
        if !home.podcasts_answered && home.podcasts.is_empty() {
            home.podcasts = cached.podcasts;
        }
        if matches!(self.page(), Page::TopSongs) {
            let idx = self.home.top_period.index();
            self.home.top_songs = self.home.top_songs_by_period[idx].clone();
            self.home.top_songs_loading = self.home.top_songs_by_period_loading[idx];
            self.home.top_songs_complete = self.home.top_songs_by_period_complete[idx];
            self.home.top_songs_generation += 1;
            self.table_rows.remove(&Page::TopSongs);
            if self.network_reachable
                && !self.home.top_songs_by_period_complete[idx]
                && !self.home.top_songs_by_period_loading[idx]
            {
                self.load_top_songs(false);
            }
        }
    }

    /// Counts one answer of the Home refresh, and saves the shelves when
    /// it brought anything new. Saving each one, rather than the whole
    /// refresh, keeps what arrived even when the shared app never answers.
    pub(super) fn home_answered(&mut self, changed: bool) {
        self.home.awaiting = self.home.awaiting.saturating_sub(1);
        if changed {
            self.store_home_cache();
        }
    }

    /// Saves the visible shelves and their provenance for the verified account.
    pub(super) fn store_home_cache(&mut self) {
        let Some(account) = self.user_id().map(str::to_owned) else {
            return;
        };
        let home = &self.home;
        let snapshot = HomeSnapshot {
            recently_played: home.recently_played.get().cloned(),
            top_artists: home.top_artists.get().cloned(),
            top_tracks: home.top_tracks_by_period[0].get().cloned().or_else(|| {
                (home.top_period == TopPeriod::ShortTerm)
                    .then(|| home.top_tracks.get().cloned())
                    .flatten()
            }),
            top_tracks_medium: home.top_tracks_by_period[1].get().cloned().or_else(|| {
                (home.top_period == TopPeriod::MediumTerm)
                    .then(|| home.top_tracks.get().cloned())
                    .flatten()
            }),
            top_tracks_long: home.top_tracks_by_period[2].get().cloned().or_else(|| {
                (home.top_period == TopPeriod::LongTerm)
                    .then(|| home.top_tracks.get().cloned())
                    .flatten()
            }),
            top_period: home.top_period,
            made_for_you: home.made_for_you.get().cloned(),
            made_for_you_personalized: home.made_for_you_personalized,
            top_mixes: home.top_mixes.get().cloned(),
            shelves: home.shelves.get().cloned(),
            new_releases: home.new_releases.get().cloned(),
            discover: Default::default(),
            podcasts: home.podcasts.clone(),
        };
        self.backend
            .send(Command::StoreHomeCache(crate::account_cache::Cache::new(
                account, snapshot,
            )));
    }

    /// Starts a new Home refresh while preserving cards already on screen.
    pub(super) fn load_home(&mut self, force: bool) {
        if self.home.requested
            && !force
            && self
                .home
                .loaded_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(600))
        {
            return;
        }
        self.home.requested = true;
        self.home.loaded_at = Some(Instant::now());
        // Stay ahead of generations already issued for any period.
        let issued = self
            .home
            .top_tracks_generations
            .iter()
            .copied()
            .max()
            .unwrap_or(0);
        self.home.generation = self.home.generation.max(issued) + 1;
        // Recently played, top artists and top tracks. The shelf adds its
        // own pending answer; podcasts follow saved shows without a wait.
        self.home.awaiting = 3;
        self.home.made_for_you_loading = false;
        self.home.refresh_failed = false;
        let generation = self.home.generation;
        if self.home.recently_played.get().is_none() {
            self.home.recently_played = Loadable::Loading;
        }
        if self.home.top_artists.get().is_none() {
            self.home.top_artists = Loadable::Loading;
        }
        if self.home.top_tracks.get().is_none() {
            self.home.top_tracks = Loadable::Loading;
        }
        self.backend.api(ApiRequest::RecentlyPlayed {
            who: RecentsFor::Home,
            generation,
            before: None,
            limit: HOME_RECENTS,
        });
        self.backend.api(ApiRequest::TopArtists { generation });
        let period = self.home.top_period;
        let idx = period.index();
        self.home.top_tracks_generations[idx] = generation;
        if self.home.top_tracks_by_period[idx].get().is_none() {
            self.home.top_tracks_by_period[idx] = Loadable::Loading;
        }
        self.backend.api(ApiRequest::TopTracks {
            period,
            offset: 0,
            full: false,
            generation,
        });
        self.load_made_for_you(force);
        self.load_new_releases();
        // The podcast shelf reads from the saved shows. The first page of
        // them is the one the Podcasts shelf of the library asks for.
        if self.library.shows.loaded_once {
            self.request_home_episodes(force);
        } else if !self.library.shows.loading && self.library.shows.error.is_none() {
            self.load_more(Page::Podcasts);
        }
    }

    /// Asks for the New releases shelf again, keeping the cards it shows.
    pub(super) fn load_new_releases(&mut self) {
        self.home.new_releases_generation += 1;
        if !self.home.new_releases_loading {
            self.home.awaiting += 1;
        }
        self.home.new_releases_loading = true;
        if self.home.new_releases.get().is_none() {
            self.home.new_releases = Loadable::Loading;
        }
        self.backend.api(ApiRequest::NewReleases {
            generation: self.home.new_releases_generation,
        });
    }

    /// The New releases page: the shelf's releases first, then their songs.
    /// `force` reads the songs again even when they belong to the releases
    /// on the shelf.
    pub(super) fn load_new_release_page(&mut self, force: bool) {
        let Some(albums) = self.home.new_releases.get().cloned() else {
            if !self.home.new_releases_loading {
                self.load_new_releases();
            }
            return;
        };
        let uris: Vec<String> = albums.iter().map(|album| album.uri.clone()).collect();
        let current = self.home.new_release_tracks_for == uris
            && !matches!(
                self.home.new_release_tracks,
                Loadable::NotLoaded | Loadable::Failed(_)
            );
        if current && !force {
            return;
        }
        self.home.new_release_tracks_generation += 1;
        self.home.new_release_tracks_for = uris;
        if self.home.new_release_tracks.get().is_none() {
            self.home.new_release_tracks = Loadable::Loading;
        }
        self.backend.api(ApiRequest::NewReleaseTracks {
            albums,
            generation: self.home.new_release_tracks_generation,
        });
    }

    /// Reads the songs hidden in Spotify's playlists, once per playback
    /// session.
    pub(super) fn load_hidden_songs(&mut self) {
        if self.hidden_songs_requested || !self.local_ready {
            return;
        }
        self.hidden_songs_requested = true;
        self.hidden_songs_generation += 1;
        self.backend.api(ApiRequest::HiddenSongs {
            generation: self.hidden_songs_generation,
        });
    }

    /// Whether `playlist_uri` offers "Hide in this playlist": Spotify offers
    /// it on its own playlists, Discover Weekly and the other mixes made for
    /// the listener, and only the playback session can change it.
    pub fn can_hide_in(&self, playlist_uri: &str) -> bool {
        self.local_ready
            && crate::util::uri_id(playlist_uri)
                .filter(|_| playlist_uri.starts_with("spotify:playlist:"))
                .and_then(|id| self.known_playlist(id))
                .is_some_and(|playlist| playlist.owner.id.as_deref() == Some("spotify"))
    }

    pub fn hidden_in(&self, playlist_uri: &str, track_uri: &str) -> bool {
        self.hidden_songs
            .get(playlist_uri)
            .is_some_and(|songs| songs.contains(track_uri))
    }

    pub(super) fn mark_hidden(&mut self, playlist_uri: &str, track_uri: &str, hidden: bool) {
        let changed = if hidden {
            self.hidden_songs
                .entry(playlist_uri.to_owned())
                .or_default()
                .insert(track_uri.to_owned())
        } else {
            self.hidden_songs
                .get_mut(playlist_uri)
                .is_some_and(|songs| songs.remove(track_uri))
        };
        if changed {
            self.hidden_songs_revision = self.hidden_songs_revision.wrapping_add(1);
        }
    }

    /// Greys the row out at once and lets the session tell Spotify.
    pub(super) fn set_hidden_in_playlist(
        &mut self,
        playlist_uri: String,
        track_uri: String,
        hidden: bool,
    ) {
        self.mark_hidden(&playlist_uri, &track_uri, hidden);
        self.backend.api(ApiRequest::SetHiddenInPlaylist {
            playlist_uri,
            track_uri,
            hidden,
        });
    }

    /// Supersedes an older shelf request without clearing its visible cards.
    pub(super) fn load_made_for_you(&mut self, force: bool) {
        self.home.made_for_you_generation += 1;
        if !self.home.made_for_you_loading {
            self.home.awaiting += 1;
        }
        self.home.made_for_you_loading = true;
        self.home.made_for_you_session_requested = self.local_ready;
        if self.home.made_for_you.get().is_none() {
            self.home.made_for_you = Loadable::Loading;
        }
        self.backend.api(ApiRequest::MadeForYou {
            generation: self.home.made_for_you_generation,
            force,
        });
    }

    /// Asks for the newest episodes of the most recently saved podcasts,
    /// once per Home refresh. Known audiobooks are skipped: librespot cannot
    /// play them.
    pub(super) fn request_home_episodes(&mut self, force: bool) {
        if self.home.podcasts_generation == self.home.generation {
            return;
        }
        self.home.podcasts_generation = self.home.generation;
        let shows: Vec<Show> = self
            .library
            .shows
            .items
            .iter()
            .map(|saved| &saved.show)
            .filter(|show| !show.id.is_empty() && !self.audiobook_shows.contains(&show.uri))
            .take(HOME_PODCAST_SHOWS)
            .cloned()
            .collect();
        if shows.is_empty() {
            self.home.podcasts.clear();
            self.home.podcasts_answered = true;
            // Shows saved again soon are read afresh, not taken as fresh.
            self.home.podcasts_asked = None;
            return;
        }
        let ids: Vec<String> = shows.iter().map(|show| show.id.clone()).collect();
        let fresh = self.home.podcasts_answered
            && self
                .home
                .podcasts_asked
                .as_ref()
                .is_some_and(|(at, asked)| at.elapsed() < HOME_PODCASTS_FRESH && *asked == ids);
        if fresh && !force {
            return;
        }
        self.home.podcasts_asked = Some((Instant::now(), ids));
        self.backend.api(ApiRequest::HomeEpisodes {
            shows,
            generation: self.home.generation,
        });
    }

    pub(super) fn load_top_songs(&mut self, force: bool) {
        let period = self.home.top_period;
        let idx = period.index();
        if self.home.top_songs_by_period_loading[idx]
            || (!force && self.home.top_songs_by_period_complete[idx])
        {
            return;
        }
        self.home.top_songs_by_period_loading[idx] = true;
        self.home.top_songs_by_period_complete[idx] = false;
        self.home.top_songs_generation += 1;
        let generation = self.home.top_songs_generation;
        self.home.top_songs_generations[idx] = generation;

        self.home.top_songs_loading = true;
        self.home.top_songs_complete = false;
        if force || self.home.top_songs_by_period[idx].get().is_none() {
            self.home.top_songs = Loadable::Loading;
            self.home.top_songs_by_period[idx] = Loadable::Loading;
        }
        self.backend.api(ApiRequest::TopTracks {
            period,
            offset: 0,
            full: true,
            generation,
        });
    }

    pub fn set_top_period(&mut self, period: TopPeriod) {
        self.home.top_period_selected = true;
        if self.home.top_period == period {
            return;
        }
        self.home.top_period = period;
        let idx = period.index();

        match &self.home.top_tracks_by_period[idx] {
            Loadable::Loaded(tracks) => {
                self.home.top_tracks = Loadable::Loaded(tracks.clone());
            }
            Loadable::Loading => {
                self.home.top_tracks = Loadable::Loading;
            }
            Loadable::Failed(err) => {
                self.home.top_tracks = Loadable::Failed(err.clone());
                if self.network_reachable {
                    self.home.top_tracks_by_period[idx] = Loadable::Loading;
                    self.home.top_tracks = Loadable::Loading;
                    let current_max = self
                        .home
                        .top_tracks_generations
                        .iter()
                        .copied()
                        .max()
                        .unwrap_or(0)
                        .max(self.home.generation);
                    self.home.top_tracks_generations[idx] = current_max + 1;
                    let generation = self.home.top_tracks_generations[idx];
                    self.backend.api(ApiRequest::TopTracks {
                        period,
                        offset: 0,
                        full: false,
                        generation,
                    });
                }
            }
            Loadable::NotLoaded => {
                if let Some(songs) = self.home.top_songs_by_period[idx].get() {
                    let preview: Vec<Track> = songs.iter().take(20).cloned().collect();
                    self.home.top_tracks_by_period[idx] = Loadable::Loaded(preview.clone());
                    self.home.top_tracks = Loadable::Loaded(preview);
                } else if self.network_reachable {
                    self.home.top_tracks_by_period[idx] = Loadable::Loading;
                    self.home.top_tracks = Loadable::Loading;
                    let current_max = self
                        .home
                        .top_tracks_generations
                        .iter()
                        .copied()
                        .max()
                        .unwrap_or(0)
                        .max(self.home.generation);
                    self.home.top_tracks_generations[idx] = current_max + 1;
                    let generation = self.home.top_tracks_generations[idx];
                    self.backend.api(ApiRequest::TopTracks {
                        period,
                        offset: 0,
                        full: false,
                        generation,
                    });
                }
            }
        }

        self.home.top_songs = self.home.top_songs_by_period[idx].clone();
        self.home.top_songs_loading = self.home.top_songs_by_period_loading[idx];
        self.home.top_songs_complete = self.home.top_songs_by_period_complete[idx];
        self.home.top_songs_generation += 1;
        self.table_rows.remove(&Page::TopSongs);

        if matches!(self.page(), Page::TopSongs)
            && self.network_reachable
            && !self.home.top_songs_by_period_complete[idx]
            && !self.home.top_songs_by_period_loading[idx]
        {
            self.load_top_songs(false);
        }
    }

    pub fn load_recents(&mut self, force: bool) {
        if !self.network_reachable || self.recents.loading {
            return;
        }
        if self.recents.complete && !force {
            return;
        }
        if force {
            self.recents.reset();
        }
        self.recents.loading = true;
        self.recents.error = None;
        self.recents_generation = self.recents_generation.wrapping_add(1);
        let generation = self.recents_generation;
        // This endpoint paginates backwards, so its continuation cursor is
        // named `before`.
        let before = self.recents.after.clone();
        self.backend.api(ApiRequest::RecentlyPlayed {
            who: RecentsFor::Panel,
            generation,
            before,
            limit: RECENTS_PAGE,
        });
    }

    pub fn load_more_recents(&mut self) {
        if !self.recents.can_load_more() {
            return;
        }
        self.load_recents(false);
    }

    pub fn reload_recents(&mut self) {
        self.load_recents(true);
    }
}

#[cfg(test)]
mod tests;
