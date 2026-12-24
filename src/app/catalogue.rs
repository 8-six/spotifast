//! Looking up what the app already knows: albums, artists, shows, playlists, availability, play counts and users.

use super::*;

/// Where the play counts of one album or artist stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayCountRead {
    Asked,
    Answered,
    /// An artist's valid overview with no counts at all; it may still have a
    /// prerelease, and is revalidated with it. An album with no counts, or an
    /// artist with listeners but no songs' counts, counts as `Failed`.
    Empty,
    /// The read failed then; it is asked again after `PLAY_COUNT_RETRY`.
    Failed(Instant),
}

/// How long a failed play count read waits before a visit asks again.
pub(super) const PLAY_COUNT_RETRY: Duration = Duration::from_secs(60);

/// How long a user name lookup that failed waits before it is asked again,
/// as for a rate limit; each further wait doubles.
pub(super) const USER_NAME_RETRY: Duration = Duration::from_secs(60);

/// How many times in all a user name is asked for before the bare id stays.
pub(super) const USER_NAME_TRIES: u32 = 5;

/// Successful artist overviews are revalidated while viewed, at most every ten minutes.
pub(super) const ARTIST_METADATA_REFRESH: Duration = Duration::from_secs(10 * 60);

/// Last successful artist overview, retained while a refresh is pending or fails.
pub(super) struct ArtistMetadataRead {
    pub(super) received_at: Instant,
    pub(super) has_counts: bool,
}

/// Availability explicitly reported for a song; session-only rows are unknown.
pub(super) fn known_availability(items: &[PlaylistItem]) -> impl Iterator<Item = (&str, bool)> {
    items.iter().filter_map(|item| match item.playable()? {
        PlayableItem::Track(track) => Some((track.uri.as_str(), track.is_playable?)),
        _ => None,
    })
}

/// A fresh Web API answer takes precedence over anything remembered from disk.
pub(super) fn note_availability(availability: &mut HashMap<String, bool>, items: &[PlaylistItem]) {
    availability
        .extend(known_availability(items).map(|(uri, playable)| (uri.to_string(), playable)));
}

/// Grey out the songs the Web API has said this account cannot play,
/// among rows that do not say. A page read over the streaming session
/// says nothing of the account's market; a song the Web API had greyed
/// out stays so wherever it recurs, and rows it never described stay
/// unknown.
pub(super) fn fill_availability(
    availability: &HashMap<String, bool>,
    items: &mut [PlaylistItem],
) -> bool {
    let mut changed = false;
    for item in items {
        if let Some(PlayableItem::Track(track)) = item.item.as_mut()
            && track.is_playable.is_none()
            && availability.get(&track.uri) == Some(&false)
        {
            track.is_playable = Some(false);
            changed = true;
        }
    }
    changed
}

impl App {
    pub fn user_id(&self) -> Option<&str> {
        self.user.as_ref().map(|user| user.id.as_str())
    }

    /// The signed-in account's display name, when `owner` is that account.
    pub(super) fn own_name(&self, owner: Option<&str>) -> Option<String> {
        self.user
            .as_ref()
            .filter(|user| Some(user.id.as_str()) == owner)?
            .display_name
            .clone()
    }

    /// Album, Single, EP, Compilation or Appears On, in the interface language.
    pub(crate) fn album_kind_label(&self, album: &Album) -> Cow<'static, str> {
        if album.is_single_release() && self.confirmed_ep_albums.contains(&album.uri) {
            Cow::Borrowed("EP")
        } else {
            album.kind_label(self.locale)
        }
    }

    /// Records who is behind a user id. A lookup that found nothing never
    /// replaces a name already known: when the session connects, names
    /// still being looked up are asked for again, and the lookup that
    /// failed may answer after the one that found the name.
    pub fn set_user_name(&mut self, id: String, name: Option<String>) {
        if name.is_none() && self.user_names.get(&id).is_some_and(Option::is_some) {
            return;
        }
        if self.user_names.get(&id) != Some(&name) {
            self.user_names.insert(id, name);
            self.user_names_revision = self.user_names_revision.wrapping_add(1);
        }
    }

    /// Records the picture behind a user id, under the same rule as the
    /// name: a lookup that found nothing never replaces one already known.
    pub fn set_user_image(&mut self, id: String, image: Option<String>) {
        if image.is_none() && self.user_images.get(&id).is_some_and(Option::is_some) {
            return;
        }
        if self.user_images.get(&id) != Some(&image) {
            self.user_images.insert(id, image);
        }
    }

    /// Records the names and pictures a Blend's header carries, so its
    /// Added by column needs no profile lookup. A member the header names
    /// is no longer waiting on a failed lookup; an image alone names nobody.
    pub(super) fn learn_blend_members(&mut self, members: &[BlendMember]) {
        for member in members {
            if let Some(name) = member.name.as_deref().filter(|name| !name.is_empty()) {
                self.user_name_failures.remove(&member.id);
                self.set_user_name(member.id.clone(), Some(name.to_string()));
            }
            if let Some(image) = member.image.clone() {
                self.set_user_image(member.id.clone(), Some(image));
            }
        }
    }

    /// Finds a playlist already loaded in the library, search, or a Home shelf.
    pub fn known_playlist(&self, id: &str) -> Option<&Playlist> {
        self.library
            .playlists
            .get()
            .and_then(|playlists| playlists.iter().find(|playlist| playlist.id == id))
            .or_else(|| {
                self.search
                    .results
                    .get()
                    .and_then(|results| results.playlists.as_ref())
                    .and_then(|playlists| playlists.items.iter().find(|playlist| playlist.id == id))
            })
            .or_else(|| {
                self.home
                    .made_for_you
                    .get()
                    .and_then(|playlists| playlists.iter().find(|playlist| playlist.id == id))
            })
            .or_else(|| {
                self.home
                    .top_mixes
                    .get()
                    .and_then(|playlists| playlists.iter().find(|playlist| playlist.id == id))
            })
    }

    pub fn known_album(&self, id: &str) -> Option<&Album> {
        self.library
            .albums
            .items
            .iter()
            .find(|saved| saved.album.id == id)
            .map(|saved| &saved.album)
            .or_else(|| {
                self.home
                    .new_releases
                    .get()
                    .and_then(|albums| albums.iter().find(|album| album.id == id))
            })
            .or_else(|| {
                let results = self.search.results.get()?;
                results
                    .albums
                    .as_ref()
                    .and_then(|albums| albums.items.iter().find(|album| album.id == id))
                    .or_else(|| {
                        results.tracks.as_ref().and_then(|tracks| {
                            tracks
                                .items
                                .iter()
                                .filter_map(|track| track.album.as_ref())
                                .find(|album| album.id == id)
                        })
                    })
            })
            .or_else(|| {
                self.library
                    .liked
                    .items
                    .iter()
                    .filter_map(|saved| saved.track.album.as_ref())
                    .find(|album| album.id == id)
            })
            .or_else(|| {
                self.playlist_pages.values().find_map(|page| {
                    page.items
                        .items
                        .iter()
                        .find_map(|item| match item.playable() {
                            Some(PlayableItem::Track(track)) => {
                                track.album.as_ref().filter(|album| album.id == id)
                            }
                            _ => None,
                        })
                })
            })
            .or_else(|| {
                self.artist_pages.values().find_map(|page| {
                    page.albums
                        .values()
                        .find_map(|albums| albums.items.iter().find(|album| album.id == id))
                })
            })
            .or_else(|| {
                [
                    &self.home.top_tracks,
                    &self.home.top_songs,
                    &self.home.recommendations,
                ]
                .into_iter()
                .find_map(|tracks| {
                    tracks.get().and_then(|tracks| {
                        tracks
                            .iter()
                            .filter_map(|track| track.album.as_ref())
                            .find(|album| album.id == id)
                    })
                })
            })
    }

    pub fn known_artist(&self, id: &str) -> Option<&Artist> {
        self.library
            .artists
            .items
            .iter()
            .find(|artist| artist.id == id)
            .or_else(|| {
                self.search
                    .results
                    .get()
                    .and_then(|results| results.artists.as_ref())
                    .and_then(|artists| artists.items.iter().find(|artist| artist.id == id))
            })
            .or_else(|| {
                self.home
                    .top_artists
                    .get()
                    .and_then(|artists| artists.iter().find(|artist| artist.id == id))
            })
            .or_else(|| {
                self.artist_pages.values().find_map(|page| {
                    page.related
                        .get()
                        .and_then(|artists| artists.iter().find(|artist| artist.id == id))
                })
            })
    }

    pub fn known_show(&self, id: &str) -> Option<&Show> {
        self.library
            .shows
            .items
            .iter()
            .find(|saved| saved.show.id == id)
            .map(|saved| &saved.show)
            .or_else(|| {
                self.search
                    .results
                    .get()
                    .and_then(|results| results.shows.as_ref())
                    .and_then(|shows| shows.items.iter().find(|show| show.id == id))
            })
            .or_else(|| {
                self.library
                    .episodes
                    .items
                    .iter()
                    .filter_map(|saved| saved.episode.show.as_ref())
                    .find(|show| show.id == id)
            })
            .or_else(|| {
                self.search
                    .results
                    .get()
                    .and_then(|results| results.episodes.as_ref())
                    .and_then(|episodes| {
                        episodes
                            .items
                            .iter()
                            .filter_map(|episode| episode.show.as_ref())
                            .find(|show| show.id == id)
                    })
            })
    }

    /// Resolves user IDs that do not have a cached display name.
    pub fn request_user_names(&mut self, ids: Vec<String>) {
        let unknown: Vec<String> = ids
            .into_iter()
            .filter(|id| !self.user_names.contains_key(id))
            .collect();
        if unknown.is_empty() {
            return;
        }
        for id in &unknown {
            self.user_names.insert(id.clone(), None);
        }
        self.backend.send(Command::UserNames(unknown));
    }

    /// Asks again for the user names whose lookup failed, each after a wait
    /// that doubles from `USER_NAME_RETRY`, up to `USER_NAME_TRIES` asks in
    /// all. Until then the id stays shown, and scrolling in more rows by
    /// the same adder does not ask. Returns when the next ask is due.
    pub(super) fn retry_user_names_when_due(&mut self, now: Instant) -> Option<Instant> {
        if !self.local_ready || !self.network_reachable {
            return None;
        }
        let wait = |asked: u32| USER_NAME_RETRY * 2u32.pow(asked - 1);
        let (mut due, mut next) = (Vec::new(), None::<Instant>);
        for (id, (asked, failed_at)) in &mut self.user_name_failures {
            if *asked < USER_NAME_TRIES && now >= *failed_at + wait(*asked) {
                // Restarting the clock keeps the next tick from asking
                // again while this lookup is still out.
                (*asked, *failed_at) = (*asked + 1, now);
                due.push(id.clone());
            }
            if *asked < USER_NAME_TRIES {
                let at = *failed_at + wait(*asked);
                next = Some(next.map_or(at, |next| next.min(at)));
            }
        }
        if !due.is_empty() {
            self.backend.send(Command::UserNames(due));
        }
        next
    }

    /// Asks for the play counts of the album or artist `uri`, while
    /// the playback session can read them. A read that failed is asked
    /// again on a visit a minute later. Successful artist overviews are
    /// revalidated after ten minutes to discover newly announced countdowns.
    pub fn request_play_counts(&mut self, uri: &str) {
        if !self.local_ready || !self.network_reachable {
            return;
        }
        let due = match self.play_count_reads.get(uri) {
            None => true,
            Some(PlayCountRead::Failed(at)) => at.elapsed() >= PLAY_COUNT_RETRY,
            Some(PlayCountRead::Answered | PlayCountRead::Empty) => self
                .artist_metadata_reads
                .get(uri)
                .is_some_and(|read| read.received_at.elapsed() >= ARTIST_METADATA_REFRESH),
            Some(PlayCountRead::Asked) => false,
        };
        if due {
            self.play_count_reads
                .insert(uri.to_string(), PlayCountRead::Asked);
            self.backend.send(Command::PlayCounts {
                uri: uri.to_string(),
                generation: self.play_count_generation,
            });
        }
    }

    /// Whether Spotify's play counts for the album or artist `uri` arrived,
    /// so its list shows them.
    pub fn has_play_counts(&self, uri: &str) -> bool {
        self.play_count_reads.get(uri) == Some(&PlayCountRead::Answered)
            || self
                .artist_metadata_reads
                .get(uri)
                .is_some_and(|read| read.has_counts)
    }

    pub(super) fn receive_play_counts(
        &mut self,
        uri: String,
        generation: u64,
        result: Result<crate::session_reads::PageMetadata, String>,
    ) {
        if generation != self.play_count_generation {
            return;
        }
        let artist = uri.starts_with("spotify:artist:");
        // Monthly listeners share the map, under the artist's URI, but only a
        // song's count gives the plays column anything to show.
        let songs = result.as_ref().is_ok_and(|data| {
            data.play_counts
                .keys()
                .any(|uri| uri.starts_with("spotify:track:"))
        });
        if let Ok(data) = &result
            && artist
        {
            self.artist_metadata_reads.insert(
                uri.clone(),
                ArtistMetadataRead {
                    received_at: Instant::now(),
                    has_counts: songs,
                },
            );
            if let Some(biography) = &data.biography {
                self.artist_biographies
                    .insert(uri.clone(), biography.clone());
            }
            if let Some(upcoming) = &data.upcoming {
                self.artist_prereleases
                    .insert(uri.clone(), upcoming.clone());
            } else {
                self.artist_prereleases.remove(&uri);
            }
        }
        let read = match result {
            Ok(data) => {
                let nothing = data.play_counts.is_empty();
                self.play_counts.extend(data.play_counts);
                // An upcoming album's songs cannot play until it is out, which
                // says nothing of this account, and it is not read again then.
                let upcoming = util::uri_id(&uri)
                    .and_then(|id| self.album_pages.get(id))
                    .is_some_and(|page| page.prerelease.is_some());
                if !upcoming {
                    self.album_unplayable.extend(data.unplayable);
                }
                if songs {
                    PlayCountRead::Answered
                } else if artist && nothing {
                    PlayCountRead::Empty
                } else {
                    // Songs' counts are missing, even if an artist's monthly
                    // listeners came: asked again on a visit a minute later.
                    PlayCountRead::Failed(Instant::now())
                }
            }
            Err(_) => PlayCountRead::Failed(Instant::now()),
        };
        if !artist && let Some(id) = util::uri_id(&uri) {
            self.fill_album_availability(id);
        }
        self.play_count_reads.insert(uri, read);
    }

    /// Grey out the songs of album page `id` that Spotify said this account
    /// cannot play, whichever of the songs and that answer arrives first.
    /// Rows that already say are left alone.
    pub(super) fn fill_album_availability(&mut self, id: &str) {
        let Some(page) = self.album_pages.get_mut(id) else {
            return;
        };
        let mut changed = false;
        let tracks = page.tracks.windows.values_mut().flatten();
        for track in page.tracks.items.iter_mut().chain(tracks) {
            if track.is_playable.is_none() && self.album_unplayable.contains(&track.uri) {
                track.is_playable = Some(false);
                changed = true;
            }
        }
        if changed {
            page.tracks.revision = page.tracks.revision.wrapping_add(1);
        }
    }

    pub(super) fn request_album_types<'a>(&mut self, albums: impl IntoIterator<Item = &'a Album>) {
        let mut uris = Vec::new();
        for album in albums {
            if album.is_single_release()
                && !album.uri.is_empty()
                && self.album_types_requested.insert(album.uri.clone())
            {
                uris.push(album.uri.clone());
            }
        }
        if !uris.is_empty() {
            self.backend.album_types(uris);
        }
    }
}

#[cfg(test)]
mod tests;
