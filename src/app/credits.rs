//! Song credits for the views that show them. See [`crate::credits`].

use super::*;

/// The most songs whose credits are kept.
const KEPT: usize = 200;

impl App {
    /// Asks who made the song at `uri`, once. The answer, or why there is
    /// none, is in [`App::track_credits`].
    pub fn request_credits(&mut self, uri: &str) {
        if !uri.starts_with("spotify:track:")
            || !self.local_ready
            || self.track_credits.contains_key(uri)
        {
            return;
        }
        if self.track_credits.len() >= KEPT {
            self.track_credits.clear();
        }
        self.track_credits
            .insert(uri.to_string(), Loadable::Loading);
        self.backend.send(Command::Credits(uri.to_string()));
    }

    pub(super) fn receive_credits(
        &mut self,
        uri: String,
        result: Result<crate::credits::TrackCredits, String>,
    ) {
        let credits = match result {
            Ok(credits) => Loadable::Loaded(credits),
            Err(error) => Loadable::Failed(error),
        };
        self.track_credits.insert(uri, credits);
    }
}
