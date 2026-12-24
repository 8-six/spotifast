//! Spotify links and pre-release pages.

use super::*;

impl App {
    /// Hands the app a Spotify link from outside, a canonical URI as
    /// [`crate::link::parse`] makes it: the window comes forward and the
    /// page opens once the account is signed in.
    pub fn open_link(&mut self, uri: String) {
        self.actions.push(Action::OpenLink(uri));
    }

    #[cfg(test)]
    pub(crate) fn link_song_for_test(&mut self, page: Page, uris: [String; 2]) {
        self.linked_song = Some((page, uris));
    }

    #[cfg(test)]
    pub(crate) fn pending_spotify_link(&self) -> Option<&str> {
        self.pending_link.as_deref()
    }

    /// Opens the page behind the pending link once the account is signed
    /// in. A song and an episode have no page of their own here, so the
    /// album's and the podcast's open, once Spotify has said which, with a
    /// song's row picked on its album.
    pub(super) fn open_pending_link(&mut self) {
        let Some(uri) = self.pending_link.clone() else {
            return;
        };
        if self.user.is_none() {
            return;
        }
        if let Some(query) = crate::link::search_query(&uri) {
            self.pending_link = None;
            self.actions.push(Action::Search(query));
            self.actions.push(Action::FocusSearch);
            return;
        }
        if let Some(page) = Page::from_uri(&uri) {
            self.pending_link = None;
            self.open(page);
            return;
        }
        let id = util::uri_id(&uri).unwrap_or_default().to_string();
        match util::uri_kind(&uri) {
            Some("prerelease") => {
                if self.prerelease_request.is_none() {
                    self.prerelease_serial = self.prerelease_serial.wrapping_add(1);
                    self.prerelease_request = Some(self.prerelease_serial);
                    self.backend.send(Command::Prerelease {
                        uri,
                        generation: self.prerelease_serial,
                    });
                }
            }
            Some("track") => {
                if let Some(track) = self.read_cached_track(&id) {
                    self.pending_link = None;
                    let album = track
                        .album
                        .as_ref()
                        .map(|album| album.id.clone())
                        .filter(|id| !id.is_empty());
                    match album {
                        Some(album) => {
                            let page = Page::Album(album);
                            self.open(page.clone());
                            self.linked_song = Some((page, [uri, track.uri]));
                        }
                        None => self.toast_error(gettext(
                            self.locale,
                            "This song's album is not on Spotify",
                        )),
                    }
                } else if self.track_requests.insert(id.clone()) {
                    // The answer lands in the cache, and the link waits
                    // for the next frame to find it there.
                    self.backend.api(ApiRequest::Track { id });
                }
            }
            Some("episode") => {
                self.pending_link = None;
                self.backend.api(ApiRequest::Episode { id });
            }
            _ => {
                self.pending_link = None;
                self.toast_error(gettext(
                    self.locale,
                    "Spotifast cannot open this kind of Spotify link",
                ));
            }
        }
    }

    pub(super) fn receive_prerelease(
        &mut self,
        uri: &str,
        generation: u64,
        result: Result<crate::prerelease::Prerelease, String>,
    ) {
        if self.user.is_none()
            || self.pending_link.as_deref() != Some(uri)
            || self.prerelease_request != Some(generation)
        {
            return;
        }
        self.pending_link = None;
        self.prerelease_request = None;
        match result {
            Ok(mut data) => {
                data.read_unix = Some(jiff::Timestamp::now().as_second());
                let id = data.album.id.clone();
                self.load_generation = self.load_generation.wrapping_add(1);
                let mut tracks = PagedList::default();
                tracks.absorb(
                    0,
                    crate::api::models::Page {
                        items: data
                            .tracks
                            .iter()
                            .flatten()
                            .filter(|track| track.is_playable == Some(true))
                            .cloned()
                            .collect(),
                        total: data
                            .tracks
                            .iter()
                            .flatten()
                            .filter(|track| track.is_playable == Some(true))
                            .count() as u32,
                        ..Default::default()
                    },
                );
                self.album_pages.insert(
                    id.clone(),
                    AlbumPage {
                        generation: self.load_generation,
                        album: Loadable::Loaded(data.album.clone()),
                        prerelease: Some(data),
                        tracks,
                    },
                );
                self.open(Page::Album(id));
            }
            Err(error) => self.toast_error(error),
        }
    }

    pub(super) fn receive_prerelease_saved(
        &mut self,
        uri: &str,
        saved: bool,
        generation: u64,
        result: Result<(), String>,
    ) {
        for page in self
            .album_pages
            .values_mut()
            .filter(|page| page.generation == generation)
        {
            if let Some(data) = &mut page.prerelease
                && data.album.uri == uri
                && data.saving
                && data.saved == Some(saved)
            {
                data.saving = false;
                match result {
                    Ok(()) => data.save_error = None,
                    Err(error) => {
                        // A timeout may have committed remotely. Unknown is
                        // more honest than guessing or silently sending again.
                        data.saved = None;
                        data.save_error = Some(error);
                    }
                }
                break;
            }
        }
    }

    /// The song `page`'s list should pick for the link that opened it.
    pub fn linked_song(&self, page: &Page) -> Option<&[String; 2]> {
        self.linked_song
            .as_ref()
            .filter(|(owner, _)| owner == page)
            .map(|(_, uris)| uris)
    }

    /// The linked song is picked, or is not on the page after all.
    pub fn finish_linked_song(&mut self) {
        self.linked_song = None;
    }
}

#[cfg(test)]
mod tests;
