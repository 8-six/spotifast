//! Marking podcast episodes as played or unplayed on this computer.

use super::*;

impl App {
    pub(super) fn mark_episode(&mut self, uri: &str, played: bool) {
        let Some(account) = self.user_id().map(str::to_owned) else {
            return;
        };
        self.episode_marks.set(&account, uri, played);
        self.session_dirty = true;
        for page in self.show_pages.values_mut() {
            let windows = page.episodes.windows.values_mut().flatten();
            let shown = page.episodes.items.iter_mut().chain(windows);
            self.episode_marks.apply(Some(&account), shown);
        }
        let home = self.home.podcasts.iter_mut();
        let shown = home.flat_map(|(_, episodes)| episodes);
        self.episode_marks.apply(Some(&account), shown);
        self.store_home_cache();
    }

    /// Playing an episode gives its place back to Spotify.
    pub(super) fn forget_episode_mark(&mut self, uri: &str) {
        if self.episode_marks.forget(uri) {
            self.session_dirty = true;
        }
    }
}
