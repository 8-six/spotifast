//! Building the app: state read at startup, the start in the tray, autostart.

use super::*;

/// How the application is being started.
#[derive(Clone, Copy, Debug)]
pub struct AppOptions {
    /// Demo and isolated tests must not read or migrate real Spotify grants.
    pub restore_sign_in: bool,
    /// Register the MPRIS media-control service, follow the desktop's light
    /// or dark preference (Linux) and the system's power and session state.
    pub media_controls: bool,
    /// Register the system-tray item (Linux).
    pub tray: bool,
    /// Read and change the real login registration. Tests and demo runs
    /// leave it alone.
    pub autostart: bool,
}

impl Default for AppOptions {
    fn default() -> Self {
        Self {
            restore_sign_in: true,
            media_controls: true,
            tray: true,
            autostart: true,
        }
    }
}

pub fn engine_config(
    dirs: &AppDirs,
    settings: &Settings,
    proxy: crate::settings::ProxyConfig,
    tap: std::sync::Arc<crate::vis::AudioTap>,
    eq: crate::eq::SharedEq,
    mix: crate::crossfade::SharedMix,
) -> EngineConfig {
    EngineConfig {
        tap,
        eq,
        mix,
        device_name: settings.device_name.trim().to_string(),
        bitrate_kbps: settings.bitrate,
        normalisation: settings.normalisation,
        autoplay: settings.autoplay,
        // A crossfade needs the output left running between songs.
        gapless: settings.gapless || settings.crossfade_seconds > 0,
        buffer_ms: settings.audio_buffer_ms,
        audio_device: settings
            .audio_device
            .clone()
            .filter(|device| !device.trim().is_empty()),
        initial_volume: settings.volume,
        volume_dir: dirs.volume_dir(),
        // Always set, so downloads play whether or not streaming is cached.
        audio_cache_dir: Some(dirs.audio_cache_dir()),
        downloads_dir: Some(dirs.downloads_audio_dir()),
        proxy,
        local_files: settings.local_folders(),
    }
}

/// The equalizer as the settings describe it.
pub fn eq_settings(settings: &Settings) -> crate::eq::EqSettings {
    crate::eq::EqSettings {
        on: settings.eq_on,
        preamp_db: settings.eq_preamp_db,
        bands_db: settings.eq_bands_db,
        balance: settings.balance,
        mono: settings.mono,
    }
    .clamped()
}

impl App {
    pub fn new(waker: &Waker, dirs: AppDirs, mut settings: Settings, options: AppOptions) -> Self {
        // The legacy password file has no endpoint of its own. Keep the old
        // settings beside it until migration binds that password in the store.
        settings.proxy_password_legacy |= dirs.proxy_secret_file().try_exists().unwrap_or(true);
        let plays = crate::history::History::load(&dirs.history_file());
        let tap = crate::vis::AudioTap::new();
        let mix = crate::crossfade::SharedMix::default();
        mix.set_crossfade_seconds(settings.crossfade_seconds);
        mix.set_podcast_speed(settings.podcast_speed);
        let eq = crate::eq::shared();
        if let Ok(mut shared) = eq.lock() {
            *shared = eq_settings(&settings);
        }
        let applied_proxy_preferences = settings.proxy_preferences();
        let applied_proxy = match settings.proxy_config() {
            Ok(proxy) => proxy,
            Err(error) => crate::settings::ProxyConfig::Invalid(error),
        };
        let engine_config = engine_config(
            &dirs,
            &settings,
            applied_proxy.clone(),
            std::sync::Arc::clone(&tap),
            std::sync::Arc::clone(&eq),
            std::sync::Arc::clone(&mix),
        );
        let backend = Backend::spawn(
            dirs.clone(),
            engine_config,
            settings.web_client_id.clone(),
            waker.clone(),
            options.restore_sign_in,
        );
        let locale = settings.language.resolve();
        let applied_proxy = if options.restore_sign_in {
            crate::settings::ProxyConfig::Invalid(
                gettext(locale, "Restoring proxy settings").into_owned(),
            )
        } else {
            applied_proxy
        };
        let session = SessionState::load(&dirs.session_file());
        backend
            .soloist_output_volume
            .set(session.soloist_output_volume.unwrap_or(100));
        if let Some(volume) = session.soloist_volume {
            backend.soloist_output_volume.remember(volume);
        }
        let soloist_onboarding = session.soloist_onboarding.restore(settings.soloist_enabled);
        let wake = waker.clone();
        let media_controls = options
            .media_controls
            .then(|| MediaControls::start(media_app(), move || wake.wake()));
        #[cfg(target_os = "linux")]
        let system_appearance = {
            let wake = waker.clone();
            options
                .media_controls
                .then(|| crate::appearance::SystemAppearance::spawn(move || wake.wake()))
        };
        #[cfg(target_os = "macos")]
        let media_controls = {
            let mut media_controls = media_controls;
            if let (Some(controls), Some(track)) =
                (&mut media_controls, session.last_track.as_deref())
            {
                controls.claim(
                    track,
                    Duration::from_millis(u64::from(session.last_position_ms)),
                );
            }
            media_controls
        };
        let wake = waker.clone();
        let mut tray = options
            .tray
            .then(|| fastframe_tray::Tray::spawn(tray_config(), move || wake.wake()))
            .flatten();
        if let Some(tray) = &mut tray {
            tray.set_icon_colour(tray_icon_colour(settings.tray_icon));
        }
        let power = if options.media_controls {
            let wake = waker.clone();
            crate::power::Power::spawn(move || wake.wake())
        } else {
            crate::power::Power::fixed(crate::power::Conditions::default())
        };

        let first_page = session
            .last_page
            .as_deref()
            .and_then(Page::decode)
            .filter(|page| !matches!(page, Page::Settings | Page::Queue))
            .unwrap_or(Page::Home);

        let palette = settings.fixed_palette().unwrap_or_else(Palette::dark);
        let mut app = Self {
            custom_themes: theme::Catalog::default(),
            storage_usage: crate::storage::Usage::default(),
            clearing_audio_cache: false,
            downloads_page_seen: None,
            dirs,
            settings,
            applied_proxy,
            applied_proxy_preferences,
            pending_proxy_preferences: HashMap::new(),
            proxy_request: 0,
            last_proxy_applied: 0,
            proxy_form_edited: false,
            settings_dirty: false,
            last_settings_save: Instant::now(),
            backend,
            media_controls,
            #[cfg(target_os = "linux")]
            system_appearance,
            media_art: None,
            tray,
            tray_wait: None,
            autostart: None,
            autostart_wanted: None,
            autostart_busy: false,
            autostart_live: options.autostart,
            #[cfg(test)]
            autostart_sent: Vec::new(),
            tray_playing: false,
            power,
            follows_reachability: cfg!(target_os = "macos"),
            reachable: true,
            playback_activity: None,
            keep_awake: None,
            budget: crate::power::Budget::default(),
            screen_hz: 0,
            motion: crate::motion::Motion::default(),
            #[cfg(target_os = "macos")]
            dock_icon_shown: None,
            window_hidden: false,
            hide_intent: false,
            wants_show: false,
            switch_intent: false,
            control_commands: None,
            control_now_playing: None,
            control_devices: None,
            control_devices_stale: true,
            offline: false,
            network_reachable: true,
            palette,
            locale,
            #[cfg(any(test, feature = "demo"))]
            demo_windows_controls: false,
            applied_dark: None,
            theme_transition: fastframe_theme::Transition::default(),
            reveal_theme_changes: true,
            auth: AuthStatus::Starting,
            user: None,
            local_device_id: None,
            local_transfer_sequence: None,
            transferring_to: None,
            switch_retry: None,
            soloist_handback: false,
            local_ready: false,
            local_history: Default::default(),
            previous_step: None,
            local_playback: LocalPlayback::Unavailable,
            soloist_status: crate::soloist::Status::Off,
            soloist_audio: false,
            soloist_streams: Vec::new(),
            soloist_prefs_changed: None,
            soloist_onboarding,
            lyrics_translation_hidden: session.lyrics_translation_hidden,
            liked_ids: Default::default(),
            local_index: Loadable::NotLoaded,
            local_scan: None,
            local_view: Default::default(),
            local_filter: String::new(),
            track_credits: HashMap::new(),
            enable_playback_after_sign_in: false,
            soloist_key: String::new(),
            soloist_device_id: None,
            soloist_update: None,
            soloist_select: false,
            soloist_status_at: Instant::now(),
            soloist_settled: false,
            soloist_retry_at: None,
            soloist_retries: 0,
            soloist_bound_at: None,
            soloist_resume: false,
            soloist_setup_chosen: false,
            soloist_setup_optional: false,
            local: LocalState::default(),
            remote: None,
            remote_polled_at: Instant::now(),
            remote_poll_wanted: true,
            remote_poll_pending: false,
            remote_end_polled_at: None,
            remote_command_at: None,
            remote_started_at: None,
            shown_clock: None,
            remote_poll_seq: 0,
            session_dirty: false,
            last_session_save: Instant::now(),
            page_scroll: None,
            settings_area: Default::default(),
            restore_scroll: None,
            devices: Vec::new(),
            receivers: Vec::new(),
            device_history: session.device_history.clone(),
            episode_marks: session.episode_marks.clone(),
            activating_receiver: None,
            activating_play: false,
            devices_loading: false,
            output_devices: Loadable::NotLoaded,
            devices_fetched_at: None,
            devices_failed: false,
            devices_failure: None,
            devices_failed_at: None,
            selected_device: None,
            deferred_takeover: None,
            transfer_started: None,
            takeover_origin: None,
            takeover_after_poll: None,
            queue: match &session.last_track {
                Some(current) if !session.last_queue_rows.is_empty() => {
                    // The queue as it was at close, shown until something
                    // plays; then the live queue takes over. One saved by
                    // an earlier version may still hold Spotify's padding.
                    let mut rows = session.last_queue_rows.clone();
                    if RepeatMode::from_api(&session.repeat) == RepeatMode::Off {
                        let queued = Self::end_of_queued_rows(&rows, &session.last_added_queue);
                        Self::drop_wraparound(&mut rows, queued, current);
                    }
                    Loadable::Loaded(Queue {
                        currently_playing: None,
                        queue: rows,
                    })
                }
                _ => Loadable::NotLoaded,
            },
            queue_fetched_at: None,
            queue_seq: 0,
            queue_recheck_at: None,
            queue_stale_retries: 0,
            queue_cleared: None,
            queue_shuffle_pending: None,
            queue_reorder_pending: None,
            queue_removed: None,
            window_title: String::new(),
            library: Library::default(),
            liked_songs: crate::liked::LikedSongs::default(),
            liked_artist_counts: HashMap::new(),
            liked_artist_counts_rev: u64::MAX,
            liked_recheck_at: None,
            home: HomeData::default(),
            plays,
            files: fastframe_file::Writer::new(),
            listening: None,
            stats: Default::default(),
            stats_account: None,
            stats_disk: Default::default(),
            stats_loading: None,
            stats_seeded: false,
            stats_clear_armed: false,
            stats_period: crate::stats::Period::default(),
            smart: None,
            recents: crate::model::CursorList::default(),
            recents_view: std::sync::Arc::from([]),
            recents_generation: 0,
            queue_tab: session
                .queue_tab
                .as_deref()
                .and_then(QueueTab::decode)
                .unwrap_or_default(),
            search: SearchState::default(),
            playlist_pages: HashMap::new(),
            playlist_cache_write_in_flight: false,
            load_generation: 0,
            album_pages: HashMap::new(),
            artist_pages: HashMap::new(),
            artist_top_tracks_generation: 0,
            show_pages: HashMap::new(),
            radio_pages: HashMap::new(),
            hidden_songs: HashMap::new(),
            hidden_songs_revision: 0,
            song_playlists_uri: String::new(),
            song_playlists: HashMap::new(),
            hidden_songs_generation: 0,
            hidden_songs_requested: false,
            track_cache: HashMap::new(),
            track_requests: HashSet::new(),
            album_types_requested: HashSet::new(),
            audiobook_shows: HashSet::new(),
            audiobooks_requested: HashSet::new(),
            playlist_headers: HashMap::new(),
            playlist_headers_requested: HashSet::new(),
            confirmed_ep_albums: HashSet::new(),
            table_rows: HashMap::new(),
            page_used: HashMap::new(),
            track_used: HashMap::new(),
            history: vec![first_page],
            history_index: 0,
            saved: HashMap::new(),
            saved_pending: HashSet::new(),
            track_recordings: HashMap::new(),
            recording_uris: HashMap::new(),
            playlist_availability: HashMap::new(),
            saved_recordings: HashSet::new(),
            saved_writes: HashMap::new(),
            accents: HashMap::new(),
            art_palettes: HashMap::new(),
            accent_pending: HashSet::new(),
            accent_missing: HashSet::new(),
            accent_failed: HashMap::new(),
            dialog: None,
            duplicate_prompts: Default::default(),
            cover_request: 0,
            cover_uploads: HashMap::new(),
            uploaded_covers: Default::default(),
            show_queue_panel: session.queue_open.unwrap_or(false),
            show_lyrics_panel: false,
            show_friends_panel: false,
            now_playing_open: false,
            friends: Loadable::NotLoaded,
            friends_in_flight: false,
            friends_fetched_at: None,
            friends_generation: 0,
            lyrics_fullscreen: None,
            lyrics_fullscreen_seen: false,
            lyrics_fullscreen_restoring: None,
            lyrics_restore_maximized: false,
            lyrics_backdrop: Default::default(),
            flow: Default::default(),
            softened_covers: Default::default(),
            lyrics_uri: None,
            lyrics_retries: 0,
            lyrics_retry_at: None,
            lyrics: Loadable::NotLoaded,
            lyrics_following: true,
            lyrics_line_shown: None,
            show_devices: false,
            toasts: Vec::new(),
            actions: Vec::new(),
            volume_before_mute: None,
            pending_play_keys: Vec::new(),
            pending_play_at: None,
            queued_play: None,
            play_sent: None,
            remote_plays_pending: 0,
            gone_device_check: None,
            waking_device: None,
            liked_play_wait: None,
            local_list: None,
            pending_transfer_to: None,
            remote_recheck_at: None,
            remote_pushed_at: None,
            seek_preview: None,
            volume_preview: None,
            window_geometry: fastframe_shell::window::Geometry {
                size: crate::window::usable_size(session.window_size),
                position: session.window_pos,
                maximized: session.window_maximized,
            },
            session_lyrics_fullscreen_from: session.lyrics_fullscreen_from,
            dialog_rect: None,
            last_eviction: Instant::now(),
            eviction_owed: false,
            #[cfg(test)]
            menu_picks: Vec::new(),
            frame_now: None,
            sign_in_url: None,
            web_app: None,
            shared_grant: false,
            pending_remote_position: None,
            pending_remote_volume: None,
            settled_remote_volume: None,
            chosen_repeat: None,
            remote_volume_sent_at: None,
            queued_remote_volume: None,
            remote_volume_writes: VecDeque::new(),
            remote_volume_refused_at: None,
            remote_volume_request: 0,
            pushed_remote_volume: None,
            pending_local_volume: None,
            pending_local_position: None,
            optimistic_playing: None,
            intent_track: None,
            played_row: None,
            local_files: None,
            shuffle_wanted: session.shuffle_on,
            repeat_wanted: RepeatMode::from_api(&session.repeat),
            shuffle_set_at: None,
            unavailable_at: Vec::new(),
            last_unavailable_reconnect: None,
            premium_notice_shown: false,
            slow_banner: false,
            audio_key_banner: false,
            audio_key_banner_closed: false,
            shared_rate_limits_seen: 0,
            shared_rate_limited_at: None,
            assumed_context: None,
            last_now_playing_uri: None,
            last_now_playing_sequence: 0,
            queue_start_pending: None,
            playlist_busy: false,
            quit_requested: false,
            scrolling: fastframe_scroll::Scrolling::default(),
            autoscroll: crate::autoscroll::Autoscroll::default(),
            selection: None,
            table_sorts: session
                .sorts
                .iter()
                .filter_map(|(page, sort)| Some((Page::decode(page)?, *sort)))
                .collect(),
            user_names: HashMap::new(),
            play_counts: HashMap::new(),
            album_unplayable: HashSet::new(),
            play_count_reads: HashMap::new(),
            artist_prereleases: HashMap::new(),
            artist_biographies: HashMap::new(),
            artist_metadata_reads: HashMap::new(),
            play_count_generation: 0,
            user_names_revision: 0,
            user_name_failures: HashMap::new(),
            user_images: HashMap::new(),
            recent_contexts: session.recent_contexts.clone(),
            // Older versions saved the name Soloist makes up for a plain
            // list, which nothing can play (#1585).
            resume_context: session
                .last_context
                .clone()
                .filter(|context| !context.starts_with("spotify:webapi:")),
            resume_track: session.last_track.clone(),
            resume_position_ms: session.last_position_ms,
            resume_load: None,
            resume_queue: session.last_added_queue.clone(),
            resume_on_soloist: false,
            manual_queue: Vec::new(),
            pending_queue_adds: Vec::new(),
            pending_album_queues: HashMap::new(),
            pending_queue_batches: HashMap::new(),
            album_queue_serial: 0,
            play_search_serial: 0,
            last_album_queue: None,
            rootlist: Vec::new(),
            rootlist_cache: session.rootlist.clone(),
            last_account: session.last_account.clone(),
            preview_account: None,
            account_caches_generation: 0,
            account_caches_due: false,
            rootlist_read_at: None,
            window_focused: true,
            rootlist_wanted: false,
            editable_by_grant: std::collections::BTreeSet::new(),
            pending_link: None,
            linked_song: None,
            prerelease_request: None,
            prerelease_serial: 0,
            copied_songs: Vec::new(),
            pending_pastes: Vec::new(),
            collapsed_folders: session.collapsed_folders.clone(),
            update: None,
            last_update_check: None,
            update_checking: false,
            show_update: false,
            update_download: crate::updates::DownloadState::Idle,
            update_source: crate::updates::Source::default(),
            update_support: None,
            update_restart_arguments: Vec::new(),
            update_receipt: None,
            held_update: None,
            tap,
            eq,
            mix,
            #[cfg(feature = "demo")]
            #[cfg(feature = "demo")]
            demo_settings_filter: None,
            player_bar_analyser: crate::vis::WideAnalyser::default(),
            pixels_per_point: 1.0,
        };
        app.local.volume = app.settings.volume;
        app.sync_liked_ids();
        app.scan_local_files();
        // What was played here is on disk and needs nothing from the
        // network, so the tab has rows before Spotify has answered.
        app.rebuild_recents();
        if options.restore_sign_in
            && let Some(account) = app.last_account.clone()
        {
            app.start_preview(account);
        }
        // Whether Spotifast starts at login, for its Settings row; the
        // answer comes from the backend's thread.
        if app.autostart_live {
            app.send_autostart(crate::backend::AutostartRequest::Read);
        }
        app
    }

    /// Watches the queue control clients fill and keeps the snapshots they
    /// read -- now playing, and the device list -- fresh.
    pub fn set_remote_control(&mut self, guard: &crate::single_instance::Guard) {
        self.control_commands = Some(guard.commands());
        self.control_now_playing = Some(guard.now_playing_slot());
        self.control_devices = Some(guard.devices_slot());
    }

    /// Per-window setup: fonts, icons, loaders, theme. Called every time a
    /// window is (re)created around this long-lived application state.
    pub fn attach(&mut self, ctx: &egui::Context) {
        theme::install(ctx);
        ctx.add_bytes_loader(std::sync::Arc::new(self.backend.art().clone()));
        ctx.add_image_loader(std::sync::Arc::new(self.backend.art().scaler()));
        // The covers the last window's egui held are gone with it.
        self.backend.art().forget_textures();
        ctx.set_theme(self.theme_preference());
        self.applied_dark = None;
        self.window_hidden = false;
        self.hide_intent = false;
        self.wants_show = false;
        self.switch_intent = false;
        // A window is here, so a hidden start's wait for a panel is over.
        self.tray_wait = None;
        // egui's memory went with the last window, the scroll position with it.
        self.restore_scroll = self.page_scroll.clone();
        // A new window starts titled "Spotifast"; name the playing song
        // again rather than trust what the replaced window was told.
        self.window_title.clear();
        // An unbundled run is put back in the Dock as AppKit finishes
        // launching, after main hid it; the window's first pass hides it
        // again.
        #[cfg(target_os = "macos")]
        {
            self.dock_icon_shown = None;
        }
        if let Some(tray) = &mut self.tray {
            tray.attach();
        }
    }

    pub fn leave_restored_full_screen(&mut self, ctx: &egui::Context) {
        // eframe restores the full screen fullscreen lyrics left behind when
        // the app closed in them, without the lyrics. The mode they came
        // from is known. Otherwise, away from macOS's full-screen button, it
        // was an ordinary window: on Windows only fullscreen lyrics make the
        // frameless window full screen, and on Linux a compositor's would
        // come back with no title bar and nothing in the app to leave it
        // (#1127).
        let lyrics_left = self.session_lyrics_fullscreen_from.take();
        let restored_full_screen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
        let lyrics_left = lyrics_left.or_else(|| {
            (STARTS_WINDOWED && restored_full_screen).then(crate::settings::WindowMode::default)
        });
        if let Some(mode) = lyrics_left
            && restored_full_screen
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(mode.fullscreen));
            if mode.maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
    }

    /// Runs without a window from the start. The macOS menu-bar item is
    /// otherwise made when a window attaches the tray, so it is made now;
    /// a tray no panel shows yet gets [`TRAY_WAIT`] to appear.
    pub(super) fn begin_hidden_start(&mut self, now: Instant) {
        self.window_hidden = true;
        if let Some(tray) = &mut self.tray {
            tray.create_item();
            if !tray.is_shown() {
                self.tray_wait = Some(now + TRAY_WAIT);
            }
        }
    }

    /// Ends a hidden start's wait for a panel: a panel showing the tray
    /// item keeps the window hidden, and none by the deadline shows it.
    pub(super) fn check_tray_wait(&mut self, now: Instant, tray_shown: bool) {
        let Some(deadline) = self.tray_wait else {
            return;
        };
        if tray_shown {
            self.tray_wait = None;
        } else if now >= deadline {
            log::info!("no panel showed the tray item; showing the window");
            self.tray_wait = None;
            self.wants_show = true;
        }
    }

    /// How the Settings row shows the login registration: the person's
    /// pick while the system catches up, then what the system has.
    pub fn start_with_computer(&self) -> Option<fastframe_autostart::Start> {
        match self.autostart_wanted {
            Some(wanted) => wanted,
            None => self.autostart.and_then(fastframe_autostart::State::start),
        }
    }

    /// Reads the login registration again, so a change made in the
    /// system's own settings shows, unless a change of ours is on its way.
    pub fn refresh_autostart(&mut self) {
        if !self.autostart_busy && self.autostart_wanted.is_none() {
            self.send_autostart(crate::backend::AutostartRequest::Read);
        }
    }

    pub(super) fn send_autostart(&mut self, request: crate::backend::AutostartRequest) {
        self.autostart_busy = true;
        if self.autostart_live {
            self.backend.send(Command::Autostart(request));
        } else {
            #[cfg(test)]
            self.autostart_sent.push(request);
        }
    }

    /// Local playback opened on the device an older build saved by `name`:
    /// the setting holds its id from now on, unless another output was
    /// chosen meanwhile. Nothing restarts; the device is already playing.
    pub(crate) fn on_audio_device_found(&mut self, name: &str, id: String) {
        if self.settings.audio_device.as_deref() == Some(name) {
            self.settings.audio_device = Some(id);
            self.mark_settings_dirty();
        }
    }

    /// Takes the registration's answer, then sends the person's newer pick
    /// if one came while it was on its way.
    pub(super) fn on_autostart(
        &mut self,
        request: crate::backend::AutostartRequest,
        result: Result<fastframe_autostart::State, String>,
    ) {
        use crate::backend::AutostartRequest;
        self.autostart_busy = false;
        match result {
            Ok(state) => {
                self.autostart = Some(state);
                if let AutostartRequest::Set(asked) = request
                    && self.autostart_wanted == Some(asked)
                {
                    self.autostart_wanted = None;
                }
            }
            Err(error) => {
                log::warn!("couldn't change how Spotifast starts at login: {error}");
                self.toast_error(gettext(
                    self.locale,
                    "Couldn't change how Spotifast starts with your computer.",
                ));
                // Show what the system really has.
                self.autostart_wanted = None;
                self.send_autostart(AutostartRequest::Read);
                return;
            }
        }
        if let Some(wanted) = self.autostart_wanted {
            self.send_autostart(AutostartRequest::Set(wanted));
        }
    }
}

#[cfg(test)]
mod tests;
