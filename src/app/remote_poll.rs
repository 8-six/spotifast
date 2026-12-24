//! Asking Spotify what is playing on other devices.

use super::*;

pub(super) const REMOTE_POLL_ACTIVE: Duration = Duration::from_secs(4);

pub(super) const REMOTE_POLL_IDLE: Duration = Duration::from_secs(20);

/// The shortest regular gap between playback polls, which spend the Web API
/// quota.
pub(super) const REMOTE_POLL_MIN: Duration = Duration::from_secs(15);

/// The regular gap between playback polls while the playback session is up:
/// Spotify then pushes every change on another device, each of which polls
/// at once, so the regular poll is only a safety net.
pub(super) const REMOTE_POLL_PUSHED: Duration = Duration::from_secs(60);

/// How long after a command to another device, or a switch to one, polls are
/// not held to `REMOTE_POLL_MIN`, so the result is confirmed before the
/// optimistic holds run out.
pub(super) const REMOTE_COMMAND_WINDOW: Duration = Duration::from_secs(10);

/// With nobody able to see the window and nothing playing anywhere.
pub(super) const REMOTE_POLL_UNSEEN: Duration = Duration::from_secs(30);

/// How long an answer about another device is believed. Longer than
/// `REMOTE_POLL_PUSHED` with room for a slow answer, or a song playing
/// there would vanish for a moment before each regular poll.
pub(super) const REMOTE_FRESH: Duration = Duration::from_secs(90);

/// Delay before checking playback again after a command.
pub(super) const REMOTE_RECHECK: Duration = Duration::from_millis(1200);

/// Least time between polls that Spotify's pushes ask for. Turning another
/// device's volume knob pushes several changes a second; this answers the
/// first at once and folds the rest into one poll a second later.
pub(super) const REMOTE_PUSH_SPACING: Duration = Duration::from_secs(1);

impl App {
    pub(super) fn poll_remote(&mut self, _immediate: bool) {
        if !self.is_connected() {
            return;
        }
        // This read covers every push received before it starts. A push
        // arriving while it is pending remains for a follow-up.
        self.remote_pushed_at = None;
        self.remote_poll_pending = true;
        self.remote_polled_at = Instant::now();
        self.remote_poll_wanted = false;
        self.remote_poll_seq += 1;
        if self.takeover_held() {
            self.takeover_after_poll = Some(self.remote_poll_seq);
        }
        self.backend.api(ApiRequest::PlaybackState {
            seq: self.remote_poll_seq,
        });
    }

    /// Makes the next poll due now, whatever the interval, so a window
    /// hidden meanwhile, or the session's longer pace, does not put a
    /// follow-up poll off. A flag rather than a time counted back from now:
    /// on Windows that panics while the computer has been up for less.
    pub(super) fn poll_remote_soon(&mut self) {
        self.remote_poll_wanted = true;
    }

    /// The regular gap between playback polls: never shorter than
    /// `REMOTE_POLL_MIN`, or `REMOTE_POLL_PUSHED` while the playback session
    /// pushes other devices' changes, except within `REMOTE_COMMAND_WINDOW`
    /// of a command or a switch to another device.
    pub(super) fn regular_poll_interval(&self) -> Duration {
        let floor = if self
            .remote_command_at
            .is_some_and(|at| at.elapsed() < REMOTE_COMMAND_WINDOW)
        {
            Duration::ZERO
        } else if self.local_ready {
            REMOTE_POLL_PUSHED
        } else {
            REMOTE_POLL_MIN
        };
        self.connected_repaint_interval().max(floor)
    }

    /// How long after the last playback poll the next one is due, and
    /// whether that is early for the end of a song on another device.
    pub(super) fn remote_poll_interval(&self) -> (Duration, bool) {
        let interval = self.regular_poll_interval();
        match self.remote_song_end() {
            Some(end) if end < interval => (end, true),
            _ => (interval, false),
        }
    }

    pub(super) fn poll_remote_if_due(&mut self) {
        let (interval, song_end) = self.remote_poll_interval();
        let elapsed = self.remote_polled_at.elapsed();
        if self.remote_poll_pending || (!self.remote_poll_wanted && elapsed < interval) {
            return;
        }
        if song_end && !self.remote_poll_wanted && elapsed < self.regular_poll_interval() {
            self.remote_end_polled_at = Some(Instant::now());
        }
        self.poll_remote(false);
    }

    /// A second after the song playing on another device should be over,
    /// counted from the last poll. At most one early poll goes out for it
    /// every `REMOTE_POLL_MIN`.
    pub(super) fn remote_song_end(&self) -> Option<Duration> {
        if matches!(self.target(), Target::Local)
            || self
                .remote_end_polled_at
                .is_some_and(|at| at.elapsed() < REMOTE_POLL_MIN)
        {
            return None;
        }
        let remote = self
            .remote_fresh()
            .filter(|remote| remote.state.is_playing)?;
        let left = remote
            .state
            .item
            .as_ref()?
            .duration_ms()
            .checked_sub(remote.state.progress_ms?)
            .filter(|left| *left > 0)?;
        let due = remote.received_at + Duration::from_millis(left.into()) + Duration::from_secs(1);
        due.checked_duration_since(self.remote_polled_at)
    }
}

#[cfg(test)]
mod tests;
