//! What the account has saved.

use super::*;

pub(super) const CONTAINS_BATCH: usize = 40;

/// Whether a cached song still needs its album: none at all, or the
/// placeholder an album page gives while its details load, which has no
/// name or cover.
pub(super) fn lacks_album(track: &Track) -> bool {
    track
        .album
        .as_ref()
        .is_none_or(|album| album.name.is_empty())
}

pub(super) fn same_recording_hint(left: &Track, right: &Track) -> bool {
    left.uri != right.uri
        && !left.name.is_empty()
        && left.name == right.name
        && left.duration_ms > 0
        && left.duration_ms == right.duration_ms
        && !left.artists.is_empty()
        && left.artists.len() == right.artists.len()
        && left
            .artists
            .iter()
            .zip(&right.artists)
            .all(|(left, right)| match (&left.id, &right.id) {
                (Some(left), Some(right)) => left == right,
                _ => left.name == right.name,
            })
}

impl App {
    pub(super) fn library_entry(&self, id: &str) -> Option<&Playlist> {
        self.library
            .playlists
            .get()?
            .iter()
            .find(|playlist| playlist.id == id)
    }

    pub fn is_saved(&self, uri: &str) -> Option<bool> {
        let exact = self.saved.get(uri).copied();
        if exact == Some(true)
            || self
                .track_recordings
                .get(uri)
                .is_some_and(|key| self.saved_recordings.contains(key))
        {
            Some(true)
        } else {
            exact
        }
    }

    /// Whether any URI of the recording is saved.
    pub(super) fn recording_saved(&self, key: &str) -> bool {
        self.recording_uris
            .get(key)
            .is_some_and(|uris| uris.iter().any(|uri| self.saved.get(uri) == Some(&true)))
    }

    pub(super) fn remember_track_recording(&mut self, track: &Track) {
        let Some(key) = track.recording_key() else {
            return;
        };
        link_recording(
            &mut self.track_recordings,
            &mut self.recording_uris,
            track.uri.clone(),
            key.clone(),
        );
        if let Some(linked) = &track.linked_from
            && !linked.uri.is_empty()
        {
            link_recording(
                &mut self.track_recordings,
                &mut self.recording_uris,
                linked.uri.clone(),
                key.clone(),
            );
        }
        if self.recording_saved(&key) {
            self.saved_recordings.insert(key);
        }
    }

    pub(super) fn set_saved_state(&mut self, uri: String, saved: bool) {
        self.liked_ids.painted.remove(&uri);
        self.saved.insert(uri.clone(), saved);
        let Some(key) = self.track_recordings.get(&uri).cloned() else {
            return;
        };
        if saved {
            self.saved_recordings.insert(key);
        } else if !self.recording_saved(&key) {
            self.saved_recordings.remove(&key);
        }
    }

    pub(super) fn saved_toggle_targets(&self, uri: &str) -> Vec<String> {
        let Some(key) = self.track_recordings.get(uri) else {
            return vec![uri.to_string()];
        };
        let equivalents: Vec<String> = self
            .recording_uris
            .get(key)
            .into_iter()
            .flatten()
            .filter(|candidate| self.saved.get(*candidate) == Some(&true))
            .cloned()
            .collect();
        if equivalents.is_empty() {
            vec![uri.to_string()]
        } else {
            equivalents
        }
    }

    pub fn request_contains(&mut self, uris: Vec<String>) {
        let mut batch = Vec::new();
        for uri in uris {
            if uri.is_empty()
                || (self.saved.contains_key(&uri) && !self.liked_ids.painted.contains(&uri))
                || self.saved_pending.contains(&uri)
                || uri.starts_with("spotify:local")
            {
                continue;
            }
            self.saved_pending.insert(uri.clone());
            batch.push(uri);
            if batch.len() == CONTAINS_BATCH {
                self.backend.api(ApiRequest::Contains {
                    uris: std::mem::take(&mut batch),
                });
            }
        }
        if !batch.is_empty() {
            self.backend.api(ApiRequest::Contains { uris: batch });
        }
    }

    pub(super) fn set_saved(&mut self, uri: String, saved: bool) {
        if uri.starts_with("spotify:playlist:") {
            self.saved.insert(uri.clone(), saved);
            let id = util::uri_id(&uri).unwrap_or_default().to_string();
            self.backend
                .api(ApiRequest::FollowPlaylist { id, follow: saved });
            return;
        }
        self.set_saved_state(uri.clone(), saved);
        self.saved_writes.insert(uri.clone(), saved);
        if self.change_liked_song(&uri, saved) {
            self.sync_liked_songs();
            self.ensure_liked_songs();
        }
        self.backend.api(ApiRequest::SetSaved {
            uris: vec![uri],
            saved,
        });
    }
}

#[cfg(test)]
mod tests;
