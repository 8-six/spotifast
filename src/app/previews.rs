//! Previewing a song without moving what plays.

use super::*;

impl App {
    /// Shows the last confirmed account's sidebar, library and Home from
    /// disk while the stored sign-in is checked, rather than a sign-in
    /// screen that waits on the network. Spotify's answer replaces them.
    pub(super) fn start_preview(&mut self, account: String) {
        if let Some(cached) = &self.rootlist_cache
            && cached.account_id == account
        {
            self.rootlist = cached.entries.clone();
        }
        self.load_generation = self.load_generation.wrapping_add(1);
        self.account_caches_generation = self.load_generation;
        self.backend.send(Command::LoadAccountCaches {
            generation: self.account_caches_generation,
            account: Some(account.clone()),
        });
        self.preview_account = Some(account);
    }

    /// Drops what the preview showed, when the sign-in it waited on did
    /// not bring back the same account.
    pub(super) fn end_preview(&mut self) -> bool {
        let shown = self.preview_account.take().is_some() && self.user.is_none();
        if shown {
            self.rootlist.clear();
            self.reset_data();
        }
        shown
    }

    /// Whether the main window shows the last account's cached library
    /// while its sign-in is checked.
    pub fn previewing(&self) -> bool {
        self.preview_account.is_some()
            && self.user.is_none()
            && matches!(
                self.auth,
                AuthStatus::Starting | AuthStatus::Connecting | AuthStatus::Connected { .. }
            )
    }
}

#[cfg(test)]
mod tests;
