//! The songs known to be liked, kept per account so their hearts are filled
//! on the first frame instead of a moment after the rows.
//!
//! What is read from disk is only painted: each song is still asked about
//! like any other, and the answer replaces it.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::*;

/// How often a change is written.
const SAVE_EVERY: Duration = Duration::from_secs(10);
/// The most songs kept, well past the size of a very large library.
const KEPT: usize = 50_000;

#[derive(Default)]
pub(super) struct LikedIds {
    account: Option<String>,
    /// Songs painted from disk that Spotify has not answered for yet.
    pub(super) painted: std::collections::HashSet<String>,
    /// Count and combined hash of what the file holds.
    written: (usize, u64),
    checked: Option<Instant>,
}

impl App {
    /// The songs in hand that are liked, and a fingerprint to tell a change.
    fn liked_uris(&self) -> impl Iterator<Item = &String> {
        self.saved
            .iter()
            .filter(|(uri, saved)| **saved && uri.starts_with("spotify:track:"))
            .map(|(uri, _)| uri)
    }

    fn liked_fingerprint(&self) -> (usize, u64) {
        self.liked_uris().fold((0, 0), |(count, combined), uri| {
            let mut hasher = DefaultHasher::new();
            uri.hash(&mut hasher);
            (count + 1, combined ^ hasher.finish())
        })
    }

    /// Paints the account's known hearts when it changes, and writes them
    /// back now and then.
    pub(super) fn sync_liked_ids(&mut self) {
        if self.liked_ids.account != self.last_account {
            self.liked_ids = LikedIds {
                account: self.last_account.clone(),
                checked: Some(Instant::now()),
                ..LikedIds::default()
            };
            let Some(account) = &self.liked_ids.account else {
                return;
            };
            // A small file, read once per account.
            let uris: Vec<String> = std::fs::read_to_string(self.dirs.liked_ids_file(account))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
            for uri in uris {
                if !self.saved.contains_key(&uri) {
                    self.saved.insert(uri.clone(), true);
                    self.liked_ids.painted.insert(uri);
                }
            }
            self.liked_ids.written = self.liked_fingerprint();
            return;
        }
        if self
            .liked_ids
            .checked
            .is_some_and(|at| at.elapsed() >= SAVE_EVERY)
        {
            self.save_liked_ids();
        }
    }

    pub(super) fn save_liked_ids(&mut self) {
        self.liked_ids.checked = Some(Instant::now());
        let Some(account) = &self.liked_ids.account else {
            return;
        };
        let now = self.liked_fingerprint();
        // Nothing in hand is what a sign-out or a fresh start leaves, not a
        // library with no likes, and must not empty the file.
        if now == self.liked_ids.written || now.0 == 0 {
            return;
        }
        let uris: BTreeSet<&String> = self.liked_uris().take(KEPT).collect();
        if let Ok(text) = serde_json::to_string(&uris) {
            self.files.write(
                &self.dirs.liked_ids_file(account),
                text,
                fastframe_file::Access::Private,
            );
            self.liked_ids.written = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::*;

    #[test]
    fn known_likes_are_painted_at_once_and_still_asked_about() {
        let mut app = test_app("liked-ids");
        app.backend.set_offline(true);
        app.last_account = Some("alice".into());
        app.sync_liked_ids();
        app.saved.insert("spotify:track:a".into(), true);
        app.saved.insert("spotify:track:b".into(), false);
        app.saved.insert("spotify:album:c".into(), true);
        app.save_liked_ids();
        assert!(app.files.flush(Duration::from_secs(10)));

        // The next start fills the heart before anything answers.
        app.saved.clear();
        app.liked_ids = Default::default();
        app.sync_liked_ids();
        assert_eq!(app.is_saved("spotify:track:a"), Some(true));
        assert_eq!(app.is_saved("spotify:track:b"), None);
        assert!(app.liked_ids.painted.contains("spotify:track:a"));
        app.request_contains(vec!["spotify:track:a".into()]);
        assert!(app.saved_pending.contains("spotify:track:a"), "still asked");
        app.handle_backend_events(vec![Event::Api(Box::new(ApiResponse::Contains {
            uris: vec!["spotify:track:a".into()],
            result: Ok(vec![false]),
        }))]);
        assert_eq!(app.is_saved("spotify:track:a"), Some(false));
        assert!(app.liked_ids.painted.is_empty());

        // Another account sees none of it.
        app.saved.clear();
        app.last_account = Some("bob".into());
        app.sync_liked_ids();
        assert_eq!(app.is_saved("spotify:track:a"), None);
    }
}
