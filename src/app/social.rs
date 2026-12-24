//! Friend activity and lyrics.

use super::*;

/// How often the open Friend activity panel asks for news.
pub(super) const FRIENDS_POLL: Duration = Duration::from_secs(15);

/// Listening time for the current track.
///
/// `listened` stores completed intervals. `playing_since` starts the current
/// interval and is `None` while paused.
pub(super) struct Listening {
    pub(super) uri: String,
    pub(super) listened: std::time::Duration,
    pub(super) playing_since: Option<Instant>,
    pub(super) recorded: bool,
    /// The play in the statistics, once it counted.
    pub(super) stat: Option<crate::stats::PlayId>,
}

impl Listening {
    /// How long the song has been heard so far.
    fn heard(&self) -> std::time::Duration {
        self.listened
            + self
                .playing_since
                .map(|since| since.elapsed())
                .unwrap_or_default()
    }

    fn heard_ms(&self) -> u32 {
        u32::try_from(self.heard().as_millis()).unwrap_or(u32::MAX)
    }
}

/// How long to wait before each new try at lyrics that failed.
pub(super) const LYRICS_RETRIES: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(45),
    Duration::from_secs(120),
];

impl App {
    /// Asks what friends last played, unless an answer is on the way. The
    /// panel keeps showing the last answer meanwhile.
    pub(super) fn refresh_friends(&mut self) {
        if self.friends_in_flight {
            return;
        }
        self.friends_in_flight = true;
        if !matches!(self.friends, Loadable::Loaded(_)) {
            self.friends = Loadable::Loading;
        }
        self.backend
            .send(Command::FriendActivity(self.friends_generation));
    }

    /// A failed refresh keeps the friends already shown; only a first read
    /// that fails says so.
    pub(super) fn receive_friends(
        &mut self,
        generation: u64,
        result: Result<Vec<crate::session_reads::FriendActivity>, String>,
    ) {
        if generation != self.friends_generation {
            return;
        }
        self.friends_in_flight = false;
        self.friends_fetched_at = Some(Instant::now());
        match result {
            Ok(friends) => self.friends = Loadable::Loaded(friends),
            Err(error) => {
                if !matches!(self.friends, Loadable::Loaded(_)) {
                    self.friends = Loadable::Failed(error);
                }
            }
        }
    }

    /// LRCLIB's outages come in short bursts, so a failure stays "looking"
    /// and is asked again a few times before it is shown.
    pub(super) fn lyrics_failed(
        &mut self,
        error: String,
        now: Instant,
    ) -> Loadable<Option<crate::lyrics::Lyrics>> {
        let Some(wait) = LYRICS_RETRIES.get(self.lyrics_retries) else {
            return Loadable::Failed(error);
        };
        self.lyrics_retries += 1;
        self.lyrics_retry_at = Some(now + *wait);
        Loadable::Loading
    }

    /// Asks again once the wait is over, if the song is still the one waiting.
    pub(super) fn retry_lyrics_when_due(&mut self, now: Instant) {
        if self.lyrics_retry_at.is_none_or(|at| now < at) {
            return;
        }
        self.lyrics_retry_at = None;
        self.lyrics = Loadable::NotLoaded;
        self.request_lyrics();
    }

    /// Asks for the playing track's lyrics unless they are here or on the
    /// way. Podcasts have no lyrics to ask for.
    pub fn request_lyrics(&mut self) {
        let Some(now) = self.now_playing() else {
            return;
        };
        if self.lyrics_uri.as_deref() == Some(now.uri.as_str())
            && !matches!(self.lyrics, Loadable::NotLoaded | Loadable::Failed(_))
        {
            return;
        }
        if self.lyrics_uri.as_deref() != Some(now.uri.as_str()) {
            self.lyrics_retries = 0;
            self.lyrics_retry_at = None;
        }
        self.lyrics_uri = Some(now.uri.clone());
        self.lyrics_following = true;
        self.lyrics_line_shown = None;
        if now.is_episode || self.offline {
            self.lyrics = Loadable::Loaded(None);
            return;
        }
        self.lyrics = Loadable::Loading;
        let local_file = self.local_file(&now.uri).map(std::path::Path::to_path_buf);
        self.backend.send(Command::Lyrics(Box::new(LyricsRequest {
            uri: now.uri,
            query: crate::lyrics::Query {
                artist: now
                    .artists
                    .first()
                    .map(|artist| artist.name.clone())
                    .unwrap_or_default(),
                title: now.title,
                album: now.album_name,
                duration_ms: now.duration_ms,
            },
            local_file,
        })));
    }

    /// Records a track after enough active listening time.
    ///
    /// Paused time and seeking do not count. Each track is recorded once.
    pub(super) fn note_listening(&mut self) {
        let Some(now) = self.now_playing_live() else {
            self.finish_listening();
            self.listening = None;
            return;
        };
        if self
            .listening
            .as_ref()
            .is_some_and(|held| held.uri != now.uri)
        {
            self.finish_listening();
        }
        let listening = match &mut self.listening {
            Some(held) if held.uri == now.uri => held,
            _ => {
                self.listening = Some(Listening {
                    uri: now.uri.clone(),
                    listened: std::time::Duration::ZERO,
                    playing_since: now.playing.then(Instant::now),
                    recorded: false,
                    stat: None,
                });
                return;
            }
        };
        match (now.playing, listening.playing_since) {
            // Add the completed interval when playback pauses.
            (false, Some(since)) => {
                listening.listened += since.elapsed();
                listening.playing_since = None;
            }
            (true, None) => listening.playing_since = Some(Instant::now()),
            _ => {}
        }
        if listening.recorded {
            return;
        }
        if listening.heard() < crate::history::counts_after(now.duration_ms) {
            return;
        }
        listening.recorded = true;
        let track = crate::history::played_track(&now);
        let at = jiff::Timestamp::now();
        listening.stat = self
            .stats
            .record(&track, at.as_second(), listening.heard_ms());
        self.plays.record(track, at);
        self.plays.save(&self.files, &self.dirs.history_file());
        self.save_stats();
        self.rebuild_recents();
    }

    /// Gives the statistics the whole time the song in hand was heard.
    pub(super) fn finish_listening(&mut self) {
        if let Some(listening) = &self.listening
            && let Some(id) = &listening.stat
        {
            self.stats.finish(id, listening.heard_ms());
            self.save_stats();
        }
    }

    /// The statistics page's rankings at `now`, and whether newer ones are
    /// coming; see [`crate::stats::Stats::ranking`]. While the file is read,
    /// none are given.
    pub fn stats_ranking(
        &mut self,
        now: i64,
    ) -> (Option<std::sync::Arc<crate::stats::Summary>>, bool) {
        if self.stats_loading.is_some() {
            return (None, true);
        }
        self.stats.ranking(&self.stats_disk, self.stats_period, now)
    }

    pub(super) fn save_stats(&mut self) {
        // What is in hand while loading is not the whole of it.
        if self.stats_loading.is_some() {
            return;
        }
        if let Some(account) = &self.stats_account {
            let path = self.dirs.stats_file(account);
            self.stats.save(&self.stats_disk, &path);
        }
    }

    /// Takes the account's statistics once they are read, waiting up to
    /// `wait` for them, and adds the plays made meanwhile.
    pub(super) fn receive_stats(&mut self, wait: Duration) {
        let Some(loading) = &self.stats_loading else {
            return;
        };
        match loading.recv_timeout(wait) {
            Ok(mut read) => {
                read.absorb(std::mem::take(&mut self.stats));
                self.stats = read;
                self.stats_loading = None;
                self.save_stats();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            // Without the thread, nothing may be written over the file.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                self.stats_loading = None;
                self.stats_account = None;
            }
        }
    }

    /// Keeps the statistics in hand those of the signed-in account. The
    /// first account to have any starts from the play history.
    pub(super) fn sync_stats_account(&mut self) {
        self.receive_stats(Duration::ZERO);
        if self.stats_account == self.last_account {
            return;
        }
        self.finish_listening();
        self.listening = None;
        // A load still on its way belongs to the account being left.
        self.receive_stats(Duration::from_secs(5));
        self.save_stats();
        self.stats_loading = None;
        self.stats_account = self.last_account.clone();
        self.stats = Default::default();
        if let Some(account) = &self.stats_account {
            // The history belongs to no account: only one may count it.
            // The folder is written off this thread, so the run remembers
            // having made it.
            let first = !self.stats_seeded && !self.dirs.stats_dir().exists();
            self.stats_seeded = true;
            let history = if first { self.plays.plays() } else { &[] };
            let path = self.dirs.stats_file(account);
            self.stats_loading = Some(self.stats_disk.load(&path, history));
        }
    }
}

#[cfg(test)]
mod tests;
