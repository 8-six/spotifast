//! The frame loop: what each pass does, and when the next one is due.

use super::*;

/// How long a change to the settings or the session waits to be saved, so
/// that a burst of changes is written once.
pub(super) const SAVE_SETTLE: Duration = Duration::from_secs(2);

/// How often artwork and pages that are no longer shown are let go.
pub(super) const EVICT_EVERY: Duration = Duration::from_secs(20);

/// How soon a timer that was due but did not run is tried again.
pub(super) const OVERDUE_RETRY: Duration = Duration::from_secs(4);

/// How far past a timer in `tick` its pass is asked for: more than the
/// 1/60 s egui takes off a delayed repaint, so the pass finds it due.
pub(super) const PASS_SLACK: Duration = Duration::from_millis(30);

/// How long background work goes on before the top bar's spinner shows it,
/// so fast answers never flash it.
pub(super) const BACKGROUND_QUIET: Duration = Duration::from_secs(1);

impl App {
    pub(super) fn refresh_frame_now(&mut self) {
        let mut now = self
            .requested_track_preview()
            .or_else(|| self.now_playing_live())
            .or_else(|| self.resume_preview());
        match &mut now {
            Some(now) => self.ease_remote_clock(now),
            None => self.shown_clock = None,
        }
        self.frame_now = now;
    }

    pub(super) fn tick(&mut self, ctx: &egui::Context) {
        self.sync_stats_account();
        self.sync_liked_ids();
        self.tick_smart_shuffle(ctx);
        self.poll_local_library(ctx);
        self.poll_custom_themes(ctx);
        self.sync_downloads();
        self.retry_soloist_when_due(ctx);
        self.apply_soloist_prefs_when_due(ctx);
        if self.queued_play.is_some() && self.soloist_waiting() && !self.soloist_recovering() {
            self.soloist_give_up();
        }
        if self.soloist_view() == SoloistView::Loading {
            let waited = self.soloist_status_at.elapsed();
            if self.is_connected() && waited >= SOLOIST_LOADING_GRACE {
                self.soloist_settled = true;
            } else {
                ctx.request_repaint_after(SOLOIST_LOADING_GRACE.saturating_sub(waited));
            }
        } else if self.soloist_recovering()
            && self.soloist_status_at.elapsed() < SOLOIST_PAIRING_GRACE
        {
            ctx.request_repaint_after(
                SOLOIST_PAIRING_GRACE.saturating_sub(self.soloist_status_at.elapsed()),
            );
        }
        if let Some(wait) = self.window_focus(ctx.input(|input| {
            // A minimised window is away even where it keeps focus.
            let viewport = input.viewport();
            if viewport.minimized == Some(true) {
                Some(false)
            } else {
                viewport.focused
            }
        })) {
            ctx.request_repaint_after(wait);
        }
        let now = Instant::now();
        // A pass without a window neither applies nor saves the zoom.
        let main_window = !self.window_hidden;
        // Each new main window takes the saved zoom; Ctrl+plus/minus is
        // remembered for the next start.
        if main_window
            && let Some(zoom) = fastframe_shell::window::keep_zoom(ctx, self.settings.zoom)
        {
            self.settings.zoom = zoom;
            self.settings_dirty = true;
        }
        self.toasts
            .retain(|toast| toast.created.elapsed() < TOAST_LIFETIME);
        // The chosen row stays marked only while its song is the current
        // one; a later return to that song may be another copy.
        if self
            .played_row
            .as_ref()
            .is_some_and(|played| self.current_track_uri().as_ref() != Some(&played.uri))
        {
            self.played_row = None;
        }
        self.maybe_suggest_personal_app();
        let rate_limits = self.backend.activity().shared_rate_limits();
        if rate_limits != self.shared_rate_limits_seen {
            self.shared_rate_limits_seen = rate_limits;
            self.shared_rate_limited_at = Some(Instant::now());
        }
        self.maybe_show_slow_banner(jiff::Timestamp::now());

        // Not on a metered connection or without internet: the check waits
        // for a connection that will do, and checking by hand still works.
        if self.settings.check_for_updates
            && !self.offline
            && !self.downloads_wait()
            && self
                .last_update_check
                .is_none_or(|at| at.elapsed() >= crate::updates::CHECK_INTERVAL)
        {
            self.check_for_updates(false);
        }
        // The step stays held while automatic updates are off, so turning
        // them back on picks it up.
        if !self.downloads_wait()
            && self.update_offer() == Some(crate::updates::Offer::Automatic)
            && matches!(self.update_download, crate::updates::DownloadState::Idle)
            && let Some(step) = self.held_update.take()
        {
            self.take_update_step(step);
        }

        if self.is_connected() && !self.offline {
            self.request_resume_track();
            self.ensure_resume_context_loaded();
        }

        // The spinner appears once background work outlasts the quiet
        // spell, even when nothing else repaints by then.
        if let Some(remaining) = self
            .background_work_since()
            .into_iter()
            .flatten()
            .map(|since| since.elapsed())
            .filter(|elapsed| *elapsed < BACKGROUND_QUIET)
            .map(|elapsed| BACKGROUND_QUIET - elapsed)
            .min()
        {
            ctx.request_repaint_after(remaining);
        }

        if let Some(at) = self.library.playlists_retry_at {
            if !self.is_connected() || self.offline {
                self.library.playlists_retry_at = None;
            } else if !self.network_reachable {
                // The network coming back asks again.
            } else if Instant::now() >= at {
                self.load_playlists();
            } else {
                ctx.request_repaint_after(at - Instant::now());
            }
        }

        if self.is_connected() && !self.offline {
            self.retry_waking_device(ctx);
            self.poll_remote_if_due();
            if let Some(due) = self.remote_recheck_at
                && Instant::now() >= due
            {
                self.remote_recheck_at = None;
                self.poll_remote(true);
            }
            // A write Spotify has not answered stops holding up the next.
            if let Some(due) = self.queued_remote_volume_due() {
                if Instant::now() >= due {
                    self.send_queued_remote_volume();
                } else {
                    ctx.request_repaint_after(due - Instant::now());
                }
            }
            if self
                .remote_push_due()
                .is_some_and(|due| Instant::now() >= due)
            {
                // A change Spotify pushed after a command's recheck was
                // planned makes this read the confirming look.
                if let (Some(recheck), Some(pushed)) =
                    (self.remote_recheck_at, self.remote_pushed_at)
                    && pushed + REMOTE_RECHECK >= recheck
                {
                    self.remote_recheck_at = None;
                }
                self.poll_remote(true);
            }
            let awaited = self.soloist_device_awaited();
            let fresh = if self.soloist_device_retry_soon() {
                SOLOIST_DEVICE_RETRY
            } else {
                DEVICES_FRESH
            };
            if (self.show_devices || awaited)
                && !self.devices_loading
                && self
                    .devices_fetched_at
                    .is_none_or(|at| at.elapsed() > fresh)
            {
                self.refresh_devices();
            }
            if (self.show_queue_panel || matches!(self.page(), Page::Queue))
                && !self.queue.is_loading()
                && self
                    .queue_fetched_at
                    .is_none_or(|at| at.elapsed() > Duration::from_secs(20))
            {
                self.refresh_queue(false);
            }
            if self.show_friends_panel && !self.friends_in_flight {
                match self.friends_fetched_at.map(|at| at.elapsed()) {
                    Some(elapsed) if elapsed < FRIENDS_POLL => {
                        ctx.request_repaint_after(FRIENDS_POLL - elapsed);
                    }
                    _ => self.refresh_friends(),
                }
            }
            if let Some(due) = self.liked_recheck_at {
                if Instant::now() >= due && !self.liked_songs.refreshing() {
                    self.liked_recheck_at = None;
                    self.refresh_liked_songs();
                } else {
                    ctx.request_repaint_after(
                        due.saturating_duration_since(Instant::now())
                            .max(Duration::from_millis(100)),
                    );
                }
            }
            if let Some(due) = self.queue_recheck_at {
                if Instant::now() >= due {
                    self.queue_recheck_at = None;
                    self.refresh_queue(true);
                } else {
                    ctx.request_repaint_after(
                        (due - Instant::now()).max(Duration::from_millis(50)),
                    );
                }
            }
            if main_window
                && ctx.input(|input| input.viewport().minimized) != Some(true)
                && let Page::Playlist(id) = self.page().clone()
            {
                self.check_playlist(&id, None);
            }
            for (id, page) in &mut self.playlist_pages {
                if let Some(due) = page.cover_read_at {
                    if Instant::now() >= due {
                        page.cover_read_at = None;
                        self.backend.api(ApiRequest::PlaylistCover {
                            id: id.clone(),
                            from_library: page.cover_reads == 2,
                        });
                    } else {
                        ctx.request_repaint_after(due - Instant::now());
                    }
                }
                let Some(due) = page.snapshot_recheck_at else {
                    continue;
                };
                if Instant::now() >= due {
                    page.snapshot_recheck_at = None;
                    self.backend.api(ApiRequest::Playlist {
                        id: id.clone(),
                        generation: page.generation,
                    });
                } else {
                    ctx.request_repaint_after(due - Instant::now());
                }
            }
        }

        if let Some(typed) = self.search.typed_at {
            if typed.elapsed() >= SEARCH_DEBOUNCE {
                self.search.typed_at = None;
                let query = self.search.query.trim().to_string();
                // A pasted link waits for Enter rather than being searched
                // for as words.
                if crate::link::parse(&query).is_none() {
                    self.run_typed_search(query);
                }
            } else {
                ctx.request_repaint_after(SEARCH_DEBOUNCE - typed.elapsed());
            }
        }

        if self.last_eviction.elapsed() > EVICT_EVERY {
            self.last_eviction = now;
            self.eviction_owed = false;
            self.backend.art().evict(ctx);
            self.evict_stale_pages();
        } else {
            self.eviction_owed = true;
        }
        self.retry_lyrics_when_due(Instant::now());
        if let Some(at) = self.lyrics_retry_at {
            ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
        }
        if let Some(at) = self.retry_user_names_when_due(Instant::now()) {
            ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
        }
        if self.settings_dirty && self.last_settings_save.elapsed() > SAVE_SETTLE {
            self.save_settings();
        }
        // The resume point moves while music plays, and nothing else marks the
        // session for saving then. Refresh it now and again so a session that
        // ends without a goodbye (a shutdown, a crash) resumes close by.
        if self.now_playing().is_some_and(|now| now.playing)
            && self.last_session_save.elapsed() > SESSION_REFRESH
        {
            self.session_dirty = true;
        }
        if self.session_dirty && self.last_session_save.elapsed() > SAVE_SETTLE {
            self.save_session();
        }
    }

    /// How many frames a second the player bar's visualizer draws now, from the user's rate and the power budget;
    /// `None` draws none.
    pub fn visualiser_fps(&self) -> Option<u32> {
        crate::power::visualiser_fps(
            self.budget,
            self.power.conditions(),
            self.settings.visualizer_fps,
        )
    }

    /// The screen rate the visualizer's frame-rate dial offers: the one
    /// showing the main window; 0 until it is known.
    pub fn visualiser_screen_hz(&self) -> u32 {
        self.screen_hz
    }

    /// When each kind of background work under way began: refreshing the
    /// library, then checking for updates.
    pub(super) fn background_work_since(&self) -> [Option<Instant>; 2] {
        let home = self.home.loaded_at.filter(|_| self.home.awaiting > 0);
        [
            self.library
                .playlists_loading_since
                .into_iter()
                .chain(home)
                .min(),
            self.last_update_check.filter(|_| self.update_checking),
        ]
    }

    /// What the top bar's spinner shows, once background work has gone on
    /// for a while. Refreshing the library comes first, as the work people
    /// wait on; other requests to Spotify come last.
    pub fn background_activity(&self) -> Option<BackgroundActivity> {
        if self.offline {
            return None;
        }
        let long =
            |since: Option<Instant>| since.is_some_and(|at| at.elapsed() >= BACKGROUND_QUIET);
        let [library, updates] = self.background_work_since();
        if long(library) {
            Some(BackgroundActivity::Library)
        } else if long(updates) {
            Some(BackgroundActivity::Updates)
        } else if self.backend.activity().busy(BACKGROUND_QUIET) {
            Some(BackgroundActivity::Spotify)
        } else {
            None
        }
    }

    /// Whether the system reports the connection as metered or charged by
    /// use, so automatic downloads and fetching ahead wait.
    pub(crate) fn metered(&self) -> bool {
        self.power.conditions().metered
    }

    /// Whether automatic downloads wait: on a metered connection, or while
    /// the system reports no way to the internet, where a download would
    /// only fail and stop the next automatic one. That report counts only
    /// where the app follows it (macOS): Windows's hint can say there is no
    /// internet where Spotify and GitHub still answer.
    pub(super) fn downloads_wait(&self) -> bool {
        let conditions = self.power.conditions();
        conditions.metered || (self.follows_reachability && !conditions.online)
    }

    /// Follows the desktop's wish for less motion, which egui's easing and
    /// the interface's own animations then honour.
    pub(super) fn sync_motion(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "linux")]
        let desktop = self
            .system_appearance
            .as_ref()
            .and_then(crate::appearance::SystemAppearance::animations);
        #[cfg(not(target_os = "linux"))]
        let desktop = None;
        if self.motion.refresh(Instant::now(), desktop) {
            log::debug!("reduce motion: {}", self.motion.reduced());
            crate::motion::apply(ctx, self.motion.reduced());
        }
    }

    /// Follows the system's power and session state: works out the budget
    /// for drawing and polling, tells the backend whether the internet can
    /// be reached, keeps local playback out of App Nap, and answers what the
    /// system is about to do.
    pub(super) fn sync_power(&mut self, ctx: &egui::Context) {
        let conditions = self.power.conditions();
        let shown =
            !self.window_hidden && !ctx.input(|input| input.viewport().minimized.unwrap_or(false));
        let focused = ctx.input(|input| input.viewport().focused.unwrap_or(true));
        let budget = crate::power::budget(conditions, shown, focused);
        if budget != self.budget {
            log::debug!("budget: {budget:?}");
            self.budget = budget;
            self.power
                .set_background(budget == crate::power::Budget::Background);
        }
        if self.follows_reachability && conditions.online != self.reachable {
            self.reachable = conditions.online;
            self.backend.network_status(conditions.online);
        }
        if crate::power::playback_needs_activity(&self.local) || self.own_soloist_plays() {
            self.playback_activity
                .get_or_insert_with(|| crate::power::Activity::begin("Spotify playback"));
            let power = &self.power;
            self.keep_awake
                .get_or_insert_with(|| power.keep_awake("Playing music"));
        } else {
            self.playback_activity = None;
            self.keep_awake = None;
        }
        for event in self.power.events() {
            use crate::power::Event;
            match event {
                Event::Suspending(ack) | Event::EndingSession(ack) => {
                    self.save_state();
                    self.plays.save(&self.files, &self.dirs.history_file());
                    // The system may stop for good after this: the writes
                    // reach the disk before it is told to go ahead, within
                    // the time the system is held for.
                    let deadline = std::time::Instant::now() + SUSPEND_FLUSH_TIMEOUT;
                    self.files.flush(SUSPEND_FLUSH_TIMEOUT);
                    self.stats_disk
                        .flush(deadline.saturating_duration_since(std::time::Instant::now()));
                    ack.done();
                }
                Event::Resumed | _ => {}
            }
        }
    }

    /// Asks for the next pass that playback, pending plays and polling need.
    ///
    /// This runs with the logic, not the drawing: eframe skips drawing a
    /// hidden, minimised or occluded window but still runs its logic, so
    /// a hidden window keeps polling and keeps media controls current.
    pub(super) fn schedule_next_pass(&self, ctx: &egui::Context) {
        if let Some(due) = self.next_pass() {
            ctx.request_repaint_after(due);
        }
    }

    /// The soonest that playback, a pending play or polling needs the logic
    /// to run again, if any of them does.
    pub(super) fn next_pass(&self) -> Option<Duration> {
        let playing = self
            .now_playing()
            .is_some_and(|now| now.playing)
            .then_some(Duration::from_millis(250));
        let pending = self
            .any_play_pending()
            .then_some(Duration::from_millis(120));
        let polling = self
            .is_connected()
            .then(|| self.connected_repaint_interval());
        let timers = self
            .tick_deadline()
            .map(|due| due.saturating_duration_since(Instant::now()) + PASS_SLACK);
        let pushed = self
            .remote_push_due()
            .map(|due| due.saturating_duration_since(Instant::now()));
        // No wait while a list is on its way: its answer wakes the logic.
        let soloist = (self.soloist_device_retry_soon()
            && self.is_connected()
            && !self.offline
            && !self.devices_loading)
            .then(|| {
                self.devices_fetched_at.map_or(Duration::ZERO, |at| {
                    SOLOIST_DEVICE_RETRY.saturating_sub(at.elapsed())
                })
            });
        [playing, pending, polling, timers, pushed, soloist]
            .into_iter()
            .flatten()
            .min()
    }

    /// The earliest of the timers `tick` runs on its own, rather than on a
    /// wake of their own: saving, eviction, the update check and a planned
    /// recheck of playback. `None` when none is waiting, so an app in the
    /// tray sleeps until something happens. Each condition matches the one
    /// in `tick`.
    pub(super) fn tick_deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        let mut deadlines: Vec<Instant> = Vec::new();
        if self.settings_dirty {
            deadlines.push(self.last_settings_save + SAVE_SETTLE);
        }
        if self.session_dirty {
            deadlines.push(self.last_session_save + SAVE_SETTLE);
        }
        if self.now_playing().is_some_and(|now| now.playing) {
            deadlines.push(self.last_session_save + SESSION_REFRESH);
        }
        if self.eviction_owed {
            deadlines.push(self.last_eviction + EVICT_EVERY);
        }
        // A check or a download on its way wakes the app when it answers.
        if self.settings.check_for_updates
            && !self.offline
            && !self.downloads_wait()
            && !self.update_checking
            && matches!(
                self.update_download,
                crate::updates::DownloadState::Idle | crate::updates::DownloadState::Failed(_)
            )
        {
            deadlines.push(
                self.last_update_check
                    .map_or(now, |at| at + crate::updates::CHECK_INTERVAL),
            );
        }
        if self.is_connected() && !self.offline {
            deadlines.extend(self.remote_recheck_at);
        }
        // A timer still due after the pass that should have run it could
        // not start (no route to Spotify yet, say): try again shortly
        // rather than spin.
        deadlines
            .into_iter()
            .map(|due| if due <= now { now + OVERDUE_RETRY } else { due })
            .min()
    }

    /// How long the headless loop may sleep after this tick. The shell
    /// sleeps until the soonest repaint the tick asked for, and
    /// `schedule_next_pass` asks for the next pass, the timers in `tick`
    /// among them. Tray clicks, menu picks, media keys and backend events
    /// wake the loop at once.
    pub(super) fn headless_wait(&self) -> fastframe_shell::Headless {
        fastframe_shell::Headless::Wait
    }

    pub fn frame_ui(&mut self, ui: &mut egui::Ui) {
        // The native close can take another frame. Settings already describe
        // the replacement window, but drawing it here would resize this one
        // before eframe saves its geometry. attach clears the switch intent
        // only once the replacement exists.
        if self.switch_intent {
            return;
        }
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        // Taken before the toasts are drawn, so the ages their next frame is
        // planned from are never later than the ones they were drawn at: a
        // slow frame cannot leave a fade unfinished until the next one.
        let drawn_from = Instant::now();
        self.pixels_per_point = ctx.pixels_per_point();
        self.refresh_frame_now();
        self.apply_theme(ctx);
        let autoscroll_on = crate::autoscroll::enabled(self.settings.middle_click_autoscroll);
        self.autoscroll.begin(ctx, autoscroll_on);
        if self.autoscroll.active() {
            self.scrolling.stop();
            ctx.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
        } else {
            self.scrolling.apply(ctx);
        }
        if self.lyrics_fullscreen_restoring.is_some()
            && self.lyrics_fullscreen_restoring == ctx.input(|input| input.viewport().fullscreen)
            && (!self.lyrics_restore_maximized
                || ctx.input(|input| input.viewport().maximized == Some(true)))
        {
            self.lyrics_fullscreen_restoring = None;
            self.lyrics_restore_maximized = false;
        }
        if self.lyrics_fullscreen.is_some() {
            if ctx.input(|input| input.viewport().fullscreen.unwrap_or(false)) {
                self.lyrics_fullscreen_seen = true;
            } else if self.lyrics_fullscreen_seen {
                self.leave_lyrics_fullscreen(ctx);
            }
        }
        crate::ui::show(self, ui);
        self.apply_actions(ctx);
        let autoscroll = self.autoscroll.finish(
            ctx,
            crate::autoscroll::enabled(self.settings.middle_click_autoscroll),
        );
        if autoscroll.scrolling {
            self.scrolling.stop();
        }
        if autoscroll.stop_following_lyrics {
            self.lyrics_following = false;
        }
        self.refresh_frame_now();
        self.sync_media_controls(ctx);

        let ages = self.toasts.iter().map(|toast| {
            drawn_from
                .saturating_duration_since(toast.created)
                .as_secs_f32()
        });
        // A fade's frames come at the visualizers' frame rate, and none
        // while nobody can see the window.
        match crate::ui::toast_wake(ages) {
            Some(Duration::ZERO) => theme::visualiser_frame(ctx, self.visualiser_fps()),
            Some(wait) => theme::repaint_after(ctx, wait),
            None => {}
        }
        if let Some(wait) = self.next_accent_retry(Instant::now()) {
            ctx.request_repaint_after(wait);
        }
        self.theme_transition.paint(ctx);
        self.frame_now = None;
    }

    /// How soon the window asks for another frame while signed in.
    ///
    /// API polling already uses 20s during local playback. This only changes
    /// the UI deadline. While a track is playing, the 250ms progress refresh
    /// still wins, so the saving is idle-local frames: 4s -> 20s, 80% fewer
    /// wakeups when paused on this device.
    ///
    /// With nobody able to see the window and nothing playing anywhere, the
    /// poll only keeps a hidden device list fresh, so it runs every 30s.
    ///
    /// Playback polls start from this interval too, but outside a command
    /// window they go out no more often than `REMOTE_POLL_MIN`.
    pub(super) fn connected_repaint_interval(&self) -> Duration {
        let unseen = self.budget == crate::power::Budget::Background
            && !self.now_playing().is_some_and(|now| now.playing);
        match self.target() {
            Target::Local if self.local.is_active() => REMOTE_POLL_IDLE,
            _ if unseen => REMOTE_POLL_UNSEEN,
            _ => REMOTE_POLL_ACTIVE,
        }
    }
}

#[cfg(test)]
mod tests;
