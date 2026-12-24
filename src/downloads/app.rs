//! What the app tells the queue: whose downloads these are and what the
//! settings allow.

use crate::app::App;
use crate::model::Page;

use super::index::LIKED;

const MIB: u64 = 1024 * 1024;

impl App {
    /// Downloads belong to the signed-in Premium account and play through the
    /// built-in player, so there are none while Soloist plays instead.
    pub(crate) fn downloads_account(&self) -> Option<String> {
        if self.settings.soloist_enabled {
            return None;
        }
        self.user
            .as_ref()
            .filter(|user| {
                user.product
                    .as_deref()
                    .is_none_or(|product| product == "premium")
            })
            .map(|user| user.id.clone())
    }

    /// Keeps the queue in step with the app; cheap enough for every pass.
    pub(crate) fn sync_downloads(&mut self) {
        let account = self.downloads_account();
        let settings = &self.settings;
        let cache = if settings.audio_cache {
            settings.audio_cache_mb.max(64) * MIB
        } else {
            0
        };
        let limit = (settings.download_limit_mb > 0).then(|| settings.download_limit_mb * MIB);
        let quality = settings.bitrate;
        let page = self.page().clone();
        let opened = self.downloads_page_seen.as_ref() != Some(&page);
        let downloads = self.backend.downloads();
        downloads.set_account(account);
        downloads.set_cache_limit(cache);
        downloads.set_limit(limit);
        downloads.set_quality(quality);
        if opened {
            // Opening a downloaded collection reads its songs again.
            if let Some(uri) = collection_uri(&page) {
                downloads.refresh(&uri);
            }
            self.downloads_page_seen = Some(page);
        }
    }
}

/// The uri a page's songs are downloaded as, if it can be downloaded.
pub(crate) fn collection_uri(page: &Page) -> Option<String> {
    Some(match page {
        Page::LikedSongs => LIKED.into(),
        Page::Playlist(id) => format!("spotify:playlist:{id}"),
        Page::Album(id) => format!("spotify:album:{id}"),
        Page::Show(id) => format!("spotify:show:{id}"),
        _ => return None,
    })
}
