//! How fast podcast episodes play in the built-in player.

use std::time::Instant;

use super::*;

/// The speeds the player bar offers, in percent.
pub const PODCAST_SPEEDS: [u32; 9] = [50, 80, 100, 120, 150, 170, 200, 250, 300];

impl App {
    /// Whether `now` is something whose speed can be chosen: an episode the
    /// built-in player on this computer plays.
    pub fn speed_applies(&self, now: &NowPlaying) -> bool {
        now.local && now.is_episode && !now.resuming && !self.settings.soloist_enabled
    }

    /// How fast `now` moves, in percent of normal speed.
    pub fn playback_speed(&self, now: &NowPlaying) -> u32 {
        if self.speed_applies(now) {
            self.settings.podcast_speed
        } else {
            100
        }
    }

    /// Takes up a new speed at once, keeping the position shown where it is.
    pub(super) fn set_podcast_speed(&mut self, percent: u32) {
        let range = crate::stretch::SPEED_RANGE;
        let percent = percent.clamp(*range.start(), *range.end());
        if self.settings.podcast_speed == percent {
            return;
        }
        // The position so far was reached at the old speed.
        self.local.position_ms = self.local.position_now();
        if self.local.position_at.is_some() {
            self.local.position_at = Some(Instant::now());
        }
        if self
            .local
            .track
            .as_ref()
            .is_some_and(|track| track.is_episode)
        {
            self.local.speed = percent;
        }
        self.settings.podcast_speed = percent;
        self.mix.set_podcast_speed(percent);
        self.settings_dirty = true;
    }
}
