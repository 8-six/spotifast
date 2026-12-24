//! Playlist cover images: showing, uploading and re-reading them.

use super::*;

/// When to ask the Web API again for the mosaic Spotify makes of a playlist
/// without a cover of its own, while it has not made one yet.
pub(super) const PLAYLIST_COVER_READS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(8),
    Duration::from_secs(30),
];

pub(super) fn cover_images(cover: &crate::playlist_cover::Cover) -> Vec<crate::api::models::Image> {
    vec![crate::api::models::Image {
        url: cover.uri.clone(),
        width: None,
        height: None,
    }]
}

pub(super) fn cover_error(locale: Locale, error: &crate::api::client::ApiError) -> String {
    match error.status() {
        Some(401) => gettext(
            locale,
            "Spotify sign-in expired. Sign in again, then retry the cover upload.",
        )
        .into_owned(),
        Some(403) => gettext(
            locale,
            "Spotify refused this cover. Check that you own the playlist, then sign in again to grant image upload permission. If you use your own Client ID, authorize it again in Settings too.",
        )
        .into_owned(),
        Some(413) => {
            gettext(locale, "Spotify rejected the image size. Choose a smaller image.").into_owned()
        }
        // Translators: {error} is an error message.
        _ => gettext(locale, "Couldn't upload the cover: {error}. Try again.")
            .replace("{error}", &error.to_string()),
    }
}

impl App {
    // ---- api responses -------------------------------------------------------

    pub(super) fn cover_chosen(
        &mut self,
        id: &str,
        request: u64,
        result: Result<Option<crate::playlist_cover::Cover>, String>,
    ) {
        if let Some(Dialog::EditPlaylist {
            id: current, cover, ..
        }) = &mut self.dialog
            && current == id
            && cover.request == Some(request)
        {
            cover.request = None;
            match result {
                Ok(Some(selected)) => {
                    cover.selection = Some(selected);
                    cover.error = None;
                }
                Ok(None) => {}
                Err(error) => cover.error = Some(error),
            }
        }
    }

    pub(super) fn set_playlist_cover(&mut self, id: &str, cover: &crate::playlist_cover::Cover) {
        if let Some(page) = self.playlist_pages.get_mut(id)
            && let Some(playlist) = page.playlist.get_mut()
        {
            playlist.images = cover_images(cover);
        }
        if let Some(playlists) = self.library.playlists.get_mut() {
            for playlist in playlists.iter_mut().filter(|playlist| playlist.id == id) {
                playlist.images = cover_images(cover);
            }
        }
    }

    pub(super) fn reconcile_playlist_cover(
        &mut self,
        id: &str,
        images: &mut Vec<crate::api::models::Image>,
    ) {
        let Some(pending) = self.uploaded_covers.get_mut(id) else {
            return;
        };
        let new_urls = !images.is_empty()
            && images
                .iter()
                .all(|image| !pending.previous_urls.contains(&image.url));
        if new_urls {
            if pending.checking.is_none() {
                pending.checking = Some(images.clone());
                self.backend.send(Command::CheckPlaylistCover {
                    id: id.into(),
                    request: pending.request,
                    cover: pending.cover.clone(),
                    images: images.clone(),
                });
            } else if pending.checking.as_ref() != Some(images) {
                // Keep the latest candidate while one image is being checked.
                // Do not start parallel downloads for every metadata reply.
                pending.next_images = Some(images.clone());
            }
        }
        *images = cover_images(&pending.cover);
        if !new_urls {
            self.recheck_playlist_cover(id);
        }
    }

    /// Plans the next Web API read of a cover the playlist's header lacked,
    /// unless one is planned already or the few allowed since the last
    /// write here are spent.
    pub(super) fn schedule_cover_read(&mut self, id: &str) {
        if let Some(page) = self.playlist_pages.get_mut(id)
            && page.cover_read_at.is_none()
            && let Some(wait) = PLAYLIST_COVER_READS.get(usize::from(page.cover_reads))
        {
            page.cover_reads += 1;
            page.cover_read_at = Some(Instant::now() + *wait);
        }
    }

    /// A confirmed add can precede the new header by several reads. Start
    /// looking for the mosaic even if every one of those headers is stale.
    /// A write that `added` songs counts on its own: a new playlist gets its
    /// first songs while every count read so far still says none.
    pub(super) fn cover_after_write(&mut self, id: &str, added: bool) {
        let page = self.playlist_pages.get(id);
        let header = page.and_then(|page| page.playlist.get());
        let listed = self.library_entry(id);
        // Save as playlist can finish while the Library still loads: its
        // pending addition tells whose the playlist is.
        let adding = self
            .library
            .playlists_edits
            .iter()
            .filter_map(|edit| edit.added.as_ref())
            .find(|p| p.id == id);
        let Some(me) = self.user_id() else {
            return;
        };
        let mut sources = header.into_iter().chain(listed).chain(adding);
        if !sources.clone().any(|p| p.owned_by(me))
            || sources.clone().any(|p| !p.images.is_empty())
            || self.cover_uploads.contains_key(id)
            || self.uploaded_covers.contains_key(id)
        {
            return;
        }
        // A saved queue can contain songs whose details are still loading.
        if added
            || sources.any(|p| p.track_total() > 0)
            || page.is_some_and(|p| p.refresh_after_write || p.items.total.unwrap_or(0) > 0)
        {
            let page = self.playlist_pages.entry(id.to_owned()).or_default();
            page.cover_reads = 0;
            page.cover_read_at = None;
            self.schedule_cover_read(id);
        }
    }

    /// Gives a playlist's library rows a cover where they have none: the
    /// list shown, a refresh still coming in and a pending addition, so a
    /// finishing refresh does not put the bare row back.
    pub(super) fn fill_blank_library_cover(
        &mut self,
        id: &str,
        images: &[crate::api::models::Image],
    ) {
        if let Some(incoming) = &mut self.library.playlists_incoming
            && let Some(row) = incoming
                .iter_mut()
                .find(|p| p.id == id && p.images.is_empty())
        {
            row.images = images.to_vec();
        }
        for edit in &mut self.library.playlists_edits {
            if let Some(row) = &mut edit.added
                && row.id == id
                && row.images.is_empty()
            {
                row.images = images.to_vec();
            }
        }
        if let Some(playlists) = self.library.playlists.get_mut()
            && let Some(listed) = playlists
                .iter_mut()
                .find(|listed| listed.id == id && listed.images.is_empty())
        {
            listed.images = images.to_vec();
            self.store_library_cache();
        }
    }

    /// Take a generated cover only while the playlist still needs one.
    /// Keep a refresh already in flight from putting the bare row back.
    pub(super) fn receive_playlist_cover(
        &mut self,
        id: &str,
        result: Result<Vec<crate::api::models::Image>, crate::api::ApiError>,
    ) {
        if self.uploaded_covers.contains_key(id) || self.cover_uploads.contains_key(id) {
            return;
        }
        let images = match result {
            Ok(images) if !images.is_empty() => images,
            Err(crate::api::ApiError::RateLimited | crate::api::ApiError::QuotaExhausted) => return,
            _ => {
                // A just-created playlist may briefly be missing or unreadable.
                self.schedule_cover_read(id);
                return;
            }
        };
        if let Some(page) = self.playlist_pages.get_mut(id) {
            page.cover_read_at = None;
            if let Some(playlist) = page.playlist.get_mut()
                && playlist.images.is_empty()
            {
                playlist.images = images.clone();
            }
        }
        self.fill_blank_library_cover(id, &images);
        if let Some(image) = pick_image(&images, 64) {
            self.tint_for(Some(image));
        }
    }

    pub(super) fn recheck_playlist_cover(&mut self, id: &str) {
        if let Some(pending) = self.uploaded_covers.get_mut(id)
            && pending.rechecks_left > 0
            && let Some(page) = self.playlist_pages.get(id)
        {
            pending.rechecks_left -= 1;
            self.backend.api(ApiRequest::Playlist {
                id: id.into(),
                generation: page.generation,
            });
        }
    }

    pub(super) fn cover_checked(
        &mut self,
        id: &str,
        request: u64,
        images: Vec<crate::api::models::Image>,
        result: Result<bool, String>,
    ) {
        let Some(pending) = self.uploaded_covers.get_mut(id) else {
            return;
        };
        if pending.request != request || pending.checking.as_ref() != Some(&images) {
            return;
        }
        pending.checking = None;
        let next_images = pending.next_images.take();
        let should_recheck = matches!(result, Ok(false));
        match result {
            Ok(true) => {
                self.uploaded_covers.remove(id);
                if let Some(page) = self.playlist_pages.get_mut(id)
                    && let Some(playlist) = page.playlist.get_mut()
                {
                    playlist.images = images.clone();
                }
                if let Some(playlists) = self.library.playlists.get_mut() {
                    for playlist in playlists.iter_mut().filter(|playlist| playlist.id == id) {
                        playlist.images = images.clone();
                    }
                }
                // A refresh still coming in, and a pending addition, take it
                // too: either can replace the rows shown.
                let incoming = self.library.playlists_incoming.iter_mut().flatten();
                let adding = self
                    .library
                    .playlists_edits
                    .iter_mut()
                    .filter_map(|edit| edit.added.as_mut());
                for playlist in incoming.chain(adding).filter(|playlist| playlist.id == id) {
                    playlist.images = images.clone();
                }
            }
            Ok(false) => {
                pending
                    .previous_urls
                    .extend(images.into_iter().map(|image| image.url));
            }
            // The successful upload stays visible if its artwork cannot be
            // checked. A later metadata refresh can try that URL again.
            Err(_) => {}
        }
        if self.uploaded_covers.contains_key(id) {
            if let Some(mut next) = next_images {
                self.reconcile_playlist_cover(id, &mut next);
            } else if should_recheck {
                self.recheck_playlist_cover(id);
            }
        }
    }
}

#[cfg(test)]
mod tests;
