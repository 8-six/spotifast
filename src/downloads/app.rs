//! What the app tells the queue: whose downloads these are and what the
//! settings allow.

use crate::app::App;
use crate::i18n::gettext;
use crate::model::Page;

use super::index::LIKED;

const MIB: u64 = 1024 * 1024;

/// What a control asks of the downloads.
#[derive(Clone, Debug, PartialEq)]
pub enum DownloadAction {
    Add {
        uri: String,
        name: String,
    },
    Remove(String),
    Pause(String),
    Resume(String),
    Retry(String),
    PauseAll,
    ResumeAll,
    RetryAll,
    RemoveAll,
    /// Fetch again at the streaming quality; `None` for everything.
    Update(Option<String>),
}

impl App {
    /// Shown at once: the queue changes its list before this returns.
    pub(crate) fn apply_download(&mut self, action: DownloadAction) {
        let downloads = self.backend.downloads();
        let mut freed = 0;
        match action {
            DownloadAction::Add { uri, name } => downloads.add(&uri, &name, None),
            DownloadAction::Remove(uri) => freed = downloads.remove(&uri),
            DownloadAction::Pause(uri) => downloads.pause(&uri),
            DownloadAction::Resume(uri) => downloads.resume(&uri),
            DownloadAction::Retry(uri) => downloads.retry(&uri),
            DownloadAction::PauseAll => downloads.pause_all(),
            DownloadAction::ResumeAll => downloads.resume_all(),
            DownloadAction::RetryAll => downloads.retry_all(),
            DownloadAction::RemoveAll => freed = downloads.remove_all(),
            DownloadAction::Update(uri) => downloads.update(uri.as_deref()),
        }
        if freed > 0 {
            self.toast(
                // Translators: {size} is a size, such as "12 MB".
                gettext(self.locale, "Download removed. {size} freed.")
                    .replace("{size}", &crate::storage::format_bytes(freed)),
            );
        }
        // The Storage page's cache size counts what downloads no longer hold.
        self.storage_usage.invalidate();
    }

    /// Whether download controls can be shown: they work for this account
    /// with the player in use.
    pub(crate) fn can_download(&self) -> bool {
        self.downloads_account().is_some() && self.backend.downloads().ready()
    }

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

    /// The quality downloads are fetched at, in kbit/s.
    pub(crate) fn download_quality(&self) -> u16 {
        match self.settings.download_quality {
            0 => self.settings.bitrate,
            kbps => kbps,
        }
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
        let quality = self.download_quality();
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
