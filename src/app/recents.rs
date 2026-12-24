//! Recently played contexts, which order the sidebar.

use super::*;

/// How many played contexts the sidebar's Recently played order keeps.
pub(super) const RECENT_CONTEXTS_KEPT: usize = 60;

impl App {
    /// Remembers `uri` as the most recently played context, for the
    /// sidebar's order.
    pub(super) fn note_recent_context(&mut self, uri: &str) {
        self.session_dirty = true;
        if !Self::is_sidebar_context(uri) {
            return;
        }
        self.recent_contexts.retain(|held| held != uri);
        self.recent_contexts.insert(0, uri.to_string());
        self.recent_contexts.truncate(RECENT_CONTEXTS_KEPT);
    }

    /// Whether the sidebar lists `uri`, so its order has a place for it.
    pub(super) fn is_sidebar_context(uri: &str) -> bool {
        uri.contains(":playlist:") || uri.contains(":album:") || uri.contains(":collection")
    }

    /// Notes the contexts of a page of history older than every play the
    /// order already holds. They go after it, newest first, and a context
    /// already in the order keeps the place a newer play gave it.
    pub(super) fn note_older_contexts(&mut self, history: &[crate::api::models::PlayHistory]) {
        for play in history {
            let Some(uri) = play.context.as_ref().map(|context| context.uri.as_str()) else {
                continue;
            };
            if self.recent_contexts.len() >= RECENT_CONTEXTS_KEPT {
                break;
            }
            if Self::is_sidebar_context(uri) && !self.recent_contexts.iter().any(|held| held == uri)
            {
                self.recent_contexts.push(uri.to_string());
                self.session_dirty = true;
            }
        }
    }

    /// Notes every context in a page of play history, oldest first, so
    /// the newest ends up at the front of the sidebar's order.
    pub(super) fn note_recent_contexts(&mut self, history: &[crate::api::models::PlayHistory]) {
        let contexts: Vec<String> = history
            .iter()
            .rev()
            .filter_map(|play| play.context.as_ref().map(|context| context.uri.clone()))
            .collect();
        for context in contexts {
            self.note_recent_context(&context);
        }
    }

    /// Merges local and Spotify history for the Recent tab.
    pub(super) fn rebuild_recents(&mut self) {
        self.recents_view = crate::history::merged(self.plays.plays(), &self.recents.items).into();
    }

    /// Adds a page of play history to the Recents tab.
    ///
    /// Repeated plays remain separate. Only identical track-and-time entries
    /// are deduplicated across page boundaries.
    ///
    /// Spotify paginates backwards with `before`; a short page ends the list.
    pub(super) fn absorb_recents(
        &mut self,
        page: crate::api::models::CursorPage<crate::api::models::PlayHistory>,
        limit: u32,
    ) {
        // A page asked for with a cursor is older than the pages before it.
        if self.recents.after.is_some() {
            self.note_older_contexts(&page.items);
        } else {
            self.note_recent_contexts(&page.items);
        }
        self.recents.error = None;
        let short_page = (page.items.len() as u32) < limit;
        let cursor = page.cursors.as_ref().and_then(|c| c.before.clone());
        let mut seen: std::collections::HashSet<(String, Option<String>)> = self
            .recents
            .items
            .iter()
            .map(|play| (play.track.uri.clone(), play.played_at.clone()))
            .collect();
        let fresh: Vec<crate::api::models::PlayHistory> = page
            .items
            .into_iter()
            .filter(|play| seen.insert((play.track.uri.clone(), play.played_at.clone())))
            .collect();
        let uris: Vec<String> = fresh.iter().map(|play| play.track.uri.clone()).collect();
        self.recents.items.extend(fresh);
        match cursor {
            Some(cursor) if !short_page => self.recents.after = Some(cursor),
            _ => {
                self.recents.complete = true;
                self.recents.after = None;
            }
        }
        // Request saved state only for newly added rows.
        if !uris.is_empty() {
            self.request_contains(uris);
        }
        self.rebuild_recents();
    }
}

#[cfg(test)]
mod tests;
