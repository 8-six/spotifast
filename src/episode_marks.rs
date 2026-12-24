//! Episodes marked as played or unplayed here. Spotify has no request that
//! saves one, so the marks stay on this computer, scoped to the account.

use serde::{Deserialize, Serialize};

use crate::api::models::{Episode, ResumePoint};

/// The oldest marks beyond this make room for new ones.
const KEPT: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodeMarks {
    account_id: String,
    /// Episode URI and whether it counts as played, newest mark first.
    marks: Vec<(String, bool)>,
}

impl EpisodeMarks {
    pub fn set(&mut self, account: &str, uri: &str, played: bool) {
        if account.is_empty() || uri.is_empty() {
            return;
        }
        if self.account_id != account {
            self.account_id = account.to_owned();
            self.marks.clear();
        }
        self.marks.retain(|(marked, _)| marked != uri);
        self.marks.insert(0, (uri.to_owned(), played));
        self.marks.truncate(KEPT);
    }

    /// Forgets a mark, so Spotify's own place in the episode counts again.
    pub fn forget(&mut self, uri: &str) -> bool {
        let before = self.marks.len();
        self.marks.retain(|(marked, _)| marked != uri);
        self.marks.len() != before
    }

    /// Lays the account's marks over what Spotify says of `episodes`.
    pub fn apply<'a>(
        &self,
        account: Option<&str>,
        episodes: impl IntoIterator<Item = &'a mut Episode>,
    ) {
        if self.marks.is_empty() || account != Some(self.account_id.as_str()) {
            return;
        }
        for episode in episodes {
            if let Some((_, played)) = self.marks.iter().find(|(uri, _)| *uri == episode.uri) {
                episode.resume_point = Some(ResumePoint {
                    fully_played: *played,
                    resume_position_ms: 0,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(position: u32) -> Episode {
        Episode {
            uri: "spotify:episode:a".into(),
            resume_point: Some(ResumePoint {
                fully_played: false,
                resume_position_ms: position,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_mark_wins_over_spotifys_place_until_it_is_forgotten() {
        let mut marks = EpisodeMarks::default();
        for played in [true, false] {
            marks.set("ana", "spotify:episode:a", played);
            let mut marked = episode(9);
            marks.apply(Some("ana"), [&mut marked]);
            let resume = marked.resume_point.unwrap();
            assert_eq!(
                (resume.fully_played, resume.resume_position_ms),
                (played, 0)
            );
        }
        assert_eq!(marks.marks.len(), 1);
        let mut other = episode(9);
        marks.apply(Some("rui"), [&mut other]);
        assert_eq!(other, episode(9));
        assert!(marks.forget("spotify:episode:a"));
        let mut asked = episode(9);
        marks.apply(Some("ana"), [&mut asked]);
        assert_eq!(asked, episode(9));
    }

    #[test]
    fn another_accounts_mark_starts_afresh() {
        let mut marks = EpisodeMarks::default();
        marks.set("ana", "spotify:episode:a", true);
        marks.set("rui", "spotify:episode:b", true);
        assert_eq!(marks.marks, [("spotify:episode:b".to_owned(), true)]);
    }
}
