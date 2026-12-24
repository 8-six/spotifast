//! Search, recent searches and pasted Spotify links in the search box.

use super::*;

pub(super) const SEARCH_DEBOUNCE: Duration = Duration::from_millis(280);

/// Spotify's search answers offsets up to 1000 and no further.
pub(super) const MAX_SEARCH_OFFSET: u32 = 1000;

impl App {
    /// The next page of the kind of result the search page is filtered to.
    /// It waits for both halves of the search, so a late half cannot replace
    /// pages already added, and stops at an error or Spotify's last offset.
    pub(crate) fn can_load_more_search(&self) -> Option<(&'static str, u32)> {
        let search = &self.search;
        if search.more.is_some()
            || search.error.is_some()
            || search.catalogue_pending
            || search.playlists_pending
            || search.results_serial != search.serial
        {
            return None;
        }
        let kind = search.filter.kind()?;
        let offset = search.results.get()?.next_offset(kind)?;
        (offset < MAX_SEARCH_OFFSET).then_some((kind, offset))
    }

    pub(super) fn load_more_search(&mut self) {
        let Some((kind, offset)) = self.can_load_more_search() else {
            return;
        };
        self.search.more = Some((kind, offset));
        self.backend.api(ApiRequest::SearchMore {
            query: self.search.committed.clone(),
            kind: kind.to_string(),
            offset,
            serial: self.search.serial,
        });
    }

    pub(super) fn run_search(&mut self, query: String) {
        if !query.is_empty()
            && query == self.search.committed
            && !self.search.results.needs_load()
            && self.search.error.is_none()
        {
            return;
        }
        self.search.serial += 1;
        self.search.committed = query.clone();
        self.search.committed_run = None;
        self.search.playlists = None;
        self.search.error = None;
        self.search.catalogue_pending = !query.is_empty();
        self.search.playlists_pending = false;
        self.search.more = None;
        // Results and their query change together. In particular, a failed
        // new query must never inherit the previous query's songs.
        self.search.results = if query.is_empty() {
            Loadable::NotLoaded
        } else {
            Loadable::Loading
        };
        // An empty query also cancels requests waiting on Spotify's quota.
        self.backend.api(ApiRequest::Search {
            query,
            serial: self.search.serial,
        });
    }

    /// A search the debounce started while the user may still be typing.
    pub(super) fn run_typed_search(&mut self, query: String) {
        let serial = self.search.serial;
        self.run_search(query);
        if self.search.serial != serial {
            self.search.committed_run = Some((self.search.edit_run, true));
        }
    }

    /// Searches for what the field holds, ending its run of typing.
    pub(super) fn submit_typed_search(&mut self, query: String) {
        let run = self.search.edit_run;
        self.search.edit_run += 1;
        let serial = self.search.serial;
        self.run_search(query);
        if self.search.serial != serial
            || self.search.catalogue_pending
            || self.search.playlists_pending
        {
            self.search.committed_run = Some((run, false));
        }
    }

    /// Records a query that found results. While typing, a pause commits
    /// each prefix in turn, so a query that extends or shortens the one the
    /// same run recorded takes its place instead of adding another. Only an
    /// entry the run itself added is replaced.
    pub(super) fn remember_search(&mut self, query: &str) {
        let query = query.trim();
        if let Some((run, typing)) = self.search.committed_run
            && self.search.typed_entry != Some((run, query.to_string()))
        {
            if let Some((entry_run, entry)) = self.search.typed_entry.take()
                && entry_run == run
                && (query.starts_with(entry.as_str()) || entry.starts_with(query))
                && self.settings.search_history.first() == Some(&entry)
            {
                self.settings.search_history.remove(0);
            }
            let added = !self
                .settings
                .search_history
                .iter()
                .any(|entry| entry == query);
            self.search.typed_entry = (typing && added).then(|| (run, query.to_string()));
        }
        self.settings.remember_search(query);
        self.settings_dirty = true;
    }

    pub(super) fn show_search_playlists(&mut self) {
        let Some((serial, page)) = self.search.playlists.as_ref() else {
            return;
        };
        if *serial != self.search.serial {
            return;
        }
        if self.search.results_serial != *serial || self.search.results.get().is_none() {
            self.search.results = Loadable::Loaded(Default::default());
            self.search.results_serial = *serial;
        }
        if let Some(results) = self.search.results.get_mut() {
            results.playlists = Some(page.clone());
        }
    }

    pub(super) fn search_failed(&mut self, part: &str, error: impl std::fmt::Display) {
        let message = format!("{part}: {error}");
        self.search.error = Some(match self.search.error.take() {
            Some(previous) => format!("{previous}\n{message}"),
            None => message,
        });
        if self.search.results_serial != self.search.serial
            && !self.search.catalogue_pending
            && !self.search.playlists_pending
        {
            self.search.results = Loadable::Failed(self.search.error.clone().unwrap());
        }
    }
}

#[cfg(test)]
mod tests;
