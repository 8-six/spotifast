//! The desktop around the window: tray, menus, remote-control commands, window geometry and title.

use super::*;

pub(super) const TRAY_SHOW: &str = "show";

pub(super) const TRAY_PLAY_PAUSE: &str = "play-pause";

pub(super) const TRAY_NEXT: &str = "next";

pub(super) const TRAY_PREVIOUS: &str = "previous";

pub(super) const TRAY_QUIT: &str = "quit";

/// What the shell around `eframe::run_native` does with the app between
/// windows.
impl fastframe_shell::Resident for App {
    /// Quit wins; switching between the main window and the mini player
    /// opens the other at once; closing to the tray runs without a window.
    fn closed(&self) -> fastframe_shell::Closed {
        use fastframe_shell::Closed;
        if self.quit_requested {
            Closed::Quit
        } else if self.switch_intent {
            Closed::Reopen
        } else if self.hide_intent {
            Closed::Hide
        } else {
            Closed::Quit
        }
    }

    fn window_gone(&mut self) {
        App::window_gone(self);
    }

    /// Audio, MPRIS, the tray and polling keep running until Show or Quit.
    fn headless_frame(&mut self, ctx: &egui::Context) -> fastframe_shell::Headless {
        use fastframe_shell::Headless;
        self.background_frame(ctx);
        let tray_shown = self
            .tray
            .as_ref()
            .is_some_and(fastframe_tray::Tray::is_shown);
        self.check_tray_wait(Instant::now(), tray_shown);
        if self.quit_requested {
            Headless::Quit
        } else if self.wants_show {
            Headless::Show
        } else if self.tray_wait.is_some() {
            // Look for the panel each tick until it shows the item or the
            // wait ends.
            Headless::WaitFor(fastframe_shell::HEADLESS_TICK)
        } else {
            self.headless_wait()
        }
    }

    /// A start at login in the tray (`--start-hidden`). Without a tray, or
    /// with "Keep music playing when the window closes" off, closing the
    /// window would quit, so there is no way back to a hidden one: the
    /// window opens instead.
    fn start_hidden(&mut self) -> bool {
        if self.tray.is_none() || !self.settings.keep_playing_in_background {
            log::info!("starting with the window: nothing would keep Spotifast in the tray");
            return false;
        }
        self.begin_hidden_start(Instant::now());
        true
    }

    fn shutdown(&mut self) {
        App::shutdown(self);
    }
}

/// How long a hidden start waits for a panel to show the tray item before it
/// opens the window. GNOME's AppIndicator extension, for one, loads after
/// the session's autostart apps.
pub(super) const TRAY_WAIT: Duration = Duration::from_secs(30);

/// Whether a main window eframe restores full screen, with no fullscreen
/// lyrics to explain it, opens as an ordinary window. Demo shots open full
/// screen on purpose.
pub(super) const STARTS_WINDOWED: bool =
    cfg!(windows) || (cfg!(target_os = "linux") && !cfg!(feature = "demo"));

/// The tray menu's Play or Pause entry, for what is playing.
pub(super) fn play_pause_label(playing: bool) -> &'static str {
    if playing { "Pause" } else { "Play" }
}

/// macOS: whether the Dock shows Spotifast. Settings can take it out, but
/// only while the menu-bar item exists, which is then the way back to a
/// closed window (#837). There is no setting to hide that item, so in
/// practice only a capture run, which has no item, keeps the icon anyway.
pub fn shows_in_dock(setting: bool, menu_bar_item: bool) -> bool {
    setting || !menu_bar_item
}

/// The tray icon's rendition for the Tray icon setting (#128). The macOS
/// menu bar keeps the template image, which it already draws black or white
/// to match itself, so the setting is not offered there.
pub(super) fn tray_icon_colour(choice: crate::settings::TrayIcon) -> fastframe_tray::IconColour {
    use crate::settings::TrayIcon;
    use fastframe_tray::IconColour;
    if cfg!(target_os = "macos") {
        return IconColour::Original;
    }
    match choice {
        TrayIcon::Colour => IconColour::Original,
        TrayIcon::White => IconColour::White,
        TrayIcon::Black => IconColour::Black,
    }
}

/// The tray item: Spotifast's icon, and a menu that shows or hides the
/// window, controls playback and quits.
pub(super) fn tray_config() -> fastframe_tray::Config {
    use fastframe_tray::MenuItem;
    fastframe_tray::Config {
        id: "spotifast",
        title: "Spotifast".into(),
        icon: util::app_icon_rgba,
        template_icon: Some(util::tray_template_rgba),
        themed_icon: true,
        menu: vec![
            MenuItem::action(TRAY_SHOW, "Show or hide Spotifast"),
            MenuItem::Separator,
            MenuItem::action(TRAY_PLAY_PAUSE, play_pause_label(false)),
            MenuItem::action(TRAY_NEXT, "Next"),
            MenuItem::action(TRAY_PREVIOUS, "Previous"),
            MenuItem::Separator,
            MenuItem::action(TRAY_QUIT, "Quit"),
        ],
    }
}

/// Files `uri` under the recording `key` in `track_recordings` and in its
/// reverse index, `recording_uris`, so the two always agree.
pub(super) fn link_recording(
    track_recordings: &mut HashMap<String, String>,
    recording_uris: &mut HashMap<String, HashSet<String>>,
    uri: String,
    key: String,
) {
    if let Some(previous) = track_recordings.insert(uri.clone(), key.clone())
        && previous != key
        && let Some(uris) = recording_uris.get_mut(&previous)
    {
        uris.remove(&uri);
        if uris.is_empty() {
            recording_uris.remove(&previous);
        }
    }
    recording_uris.entry(key).or_default().insert(uri);
}

impl App {
    /// The window is gone but the process stays: audio, the tray, and the
    /// media controls keep running until Show or Quit.
    pub fn window_gone(&mut self) {
        self.window_hidden = true;
        self.hide_intent = false;
        self.wants_show = false;
        // Showing it again is coming back to it.
        self.window_focused = false;
    }

    /// Whether closing the window keeps the app in the tray rather than
    /// quitting.
    pub fn hides_to_tray(&self) -> bool {
        self.tray
            .as_ref()
            .is_some_and(fastframe_tray::Tray::is_shown)
            && self.settings.keep_playing_in_background
    }

    pub(super) fn handle_tray(&mut self) {
        use fastframe_tray::Event;
        let Some(events) = self.tray.as_ref().map(fastframe_tray::Tray::events) else {
            return;
        };
        for event in events {
            let action = match event {
                Event::Show => Action::ShowWindow,
                Event::Toggle | Event::Menu(TRAY_SHOW) => {
                    if self.window_hidden {
                        Action::ShowWindow
                    } else {
                        Action::HideWindow
                    }
                }
                Event::Menu(TRAY_PLAY_PAUSE) => Action::TogglePlay,
                Event::Menu(TRAY_NEXT) => Action::Next,
                Event::Menu(TRAY_PREVIOUS) => Action::Previous,
                Event::Menu(TRAY_QUIT) => Action::Quit,
                Event::Menu(_) | _ => continue,
            };
            self.actions.push(action);
        }
    }

    /// The Dock menu's playback items, read with or without a window.
    #[cfg(target_os = "macos")]
    pub(super) fn handle_dock_menu(&mut self) {
        use crate::mac_menu::MenuCommand;
        for command in crate::mac_menu::drain_dock_commands() {
            match command {
                MenuCommand::PlayPause => self.actions.push(Action::TogglePlay),
                MenuCommand::Next => self.actions.push(Action::Next),
                MenuCommand::Previous => self.actions.push(Action::Previous),
                _ => {}
            }
        }
    }

    /// The menu bar's picks, read with or without a window, so an item
    /// chosen while Spotifast runs in the tray is not held until a window
    /// opens. Without a window, the items that go somewhere in it (a page,
    /// a panel, a dialog) open it, and editing, which belongs to a text
    /// field, has nothing to act on.
    pub(super) fn handle_app_menu(&mut self, ctx: &egui::Context) {
        use crate::mac_menu::MenuCommand;
        // Tests hand each app its own picks: the menu's queue is shared by
        // every test running at once.
        #[cfg(not(test))]
        let commands = crate::mac_menu::drain_commands();
        #[cfg(test)]
        let commands = std::mem::take(&mut self.menu_picks);
        for command in commands {
            let (action, in_window) = match command {
                MenuCommand::PlayPause => (Action::TogglePlay, false),
                MenuCommand::Next => (Action::Next, false),
                MenuCommand::Previous => (Action::Previous, false),
                MenuCommand::SeekForward => (Action::SeekBy(10_000), false),
                MenuCommand::SeekBackward => (Action::SeekBy(-10_000), false),
                MenuCommand::ToggleShuffle => (Action::ToggleShuffle, false),
                MenuCommand::CycleRepeat => (Action::CycleRepeat, false),
                MenuCommand::VolumeUp => (Action::VolumeBy(5), false),
                MenuCommand::VolumeDown => (Action::VolumeBy(-5), false),
                MenuCommand::ToggleMute => (Action::ToggleMute, false),
                MenuCommand::CheckForUpdates => (Action::CheckForUpdates, false),
                MenuCommand::OpenRepo => (
                    Action::OpenUrl("https://github.com/crmne/spotifast".into()),
                    false,
                ),
                MenuCommand::Home => (Action::Open(Page::Home), true),
                MenuCommand::Search => (Action::FocusSearch, true),
                MenuCommand::LikedSongs => (Action::Open(Page::LikedSongs), true),
                MenuCommand::Sidebar => (Action::ToggleSidebar, true),
                MenuCommand::Queue => (Action::ToggleQueuePanel, true),
                MenuCommand::Settings => (Action::Open(Page::Settings), true),
                MenuCommand::Shortcuts => (Action::ShowDialog(Dialog::Shortcuts), true),
                MenuCommand::Back => (Action::Back, true),
                MenuCommand::Forward => (Action::Forward, true),
                // Editing goes through egui, which owns the text field and
                // the clipboard.
                MenuCommand::Cut
                | MenuCommand::Copy
                | MenuCommand::Paste
                | MenuCommand::SelectAll
                    if self.window_hidden =>
                {
                    continue;
                }
                MenuCommand::Cut => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestCut);
                    continue;
                }
                MenuCommand::Copy => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestCopy);
                    continue;
                }
                MenuCommand::Paste => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    continue;
                }
                MenuCommand::SelectAll => {
                    ctx.input_mut(|input| {
                        input.events.push(egui::Event::Key {
                            key: egui::Key::A,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::COMMAND,
                        });
                    });
                    continue;
                }
            };
            if in_window && self.window_hidden {
                self.actions.push(Action::ShowWindow);
            }
            self.actions.push(action);
        }
    }

    /// The MacBook notch widget items, read with or without a window.
    #[cfg(target_os = "macos")]
    pub(super) fn handle_notch_commands(&mut self) {
        for command in crate::notch::drain_commands() {
            self.actions.push(command.action());
        }
    }

    pub(super) fn handle_control_commands(&mut self) {
        let Some(queue) = &self.control_commands else {
            return;
        };
        let commands: Vec<ControlCommand> =
            std::mem::take(&mut *queue.lock().unwrap_or_else(|p| p.into_inner()));
        for command in commands {
            let playing = self.now_playing().is_some_and(|now| now.playing);
            let action = match command {
                ControlCommand::Show => Some(Action::ShowWindow),
                ControlCommand::ReloadThemes => Some(Action::ReloadThemes),
                ControlCommand::PlayPause => Some(Action::TogglePlay),
                ControlCommand::Play => (!playing).then_some(Action::TogglePlay),
                ControlCommand::Pause => playing.then_some(Action::TogglePlay),
                ControlCommand::Next => Some(Action::Next),
                ControlCommand::Previous => Some(Action::Previous),
                ControlCommand::SeekBy(offset) => Some(Action::SeekBy(offset)),
                ControlCommand::VolumeBy(delta) => Some(Action::VolumeBy(delta)),
                ControlCommand::SetVolume(volume) => Some(Action::SetVolume(volume.min(100))),
                ControlCommand::ToggleMute => Some(Action::ToggleMute),
                ControlCommand::ToggleShuffle => Some(Action::ToggleShuffle),
                ControlCommand::CycleRepeat => Some(Action::CycleRepeat),
                ControlCommand::SetShuffle(shuffle) => Some(Action::SetShuffle(shuffle)),
                ControlCommand::SetRepeat(mode) => Some(Action::SetRepeat(mode)),
                ControlCommand::SeekTo(position) => Some(Action::Seek(position)),
                // Nothing playing is nothing to save, so the verb is a
                // no-op rather than an error the client has to handle.
                ControlCommand::ToggleSaved => {
                    self.now_playing().map(|now| Action::ToggleSaved(now.uri))
                }
                ControlCommand::PlayUri(uri) => Some(Action::PlayContext {
                    uri,
                    offset_uri: None,
                    offset_index: None,
                }),
                ControlCommand::OpenLink(uri) => Some(Action::OpenLink(uri)),
                ControlCommand::Transfer(device_id) => Some(Action::Transfer(device_id)),
                ControlCommand::PlaySearch { kind, query } => {
                    Some(Action::PlaySearch { kind, query })
                }
                ControlCommand::RefreshDevices => Some(Action::RefreshDevices),
            };
            if let Some(action) = action {
                self.actions.push(action);
            }
        }
    }

    /// A SIGTERM, SIGINT or SIGHUP quits as the Quit command does, so the
    /// shutdown stops Soloist and saves the state (`crate::terminate`).
    pub(super) fn quit_when_asked(&mut self, asked: bool) {
        if asked && !self.quit_requested {
            self.actions.push(Action::Quit);
        }
    }

    /// One line for the control channel's `nowplaying` verb: tab-separated
    /// `state, title, artists, album, position_ms, duration_ms, volume,
    /// shuffle, repeat, art_url, saved, device`, or
    /// [`crate::single_instance::NOTHING_PLAYING`].
    ///
    /// The last three are what a Stream Deck key needs and a media key does
    /// not: something to draw, whether the heart is filled, and where the
    /// sound is coming out. They are appended rather than woven in, so a
    /// script written against the older nine fields still reads correctly.
    pub(super) fn control_snapshot(&self) -> String {
        let Some(now) = self.now_playing() else {
            return crate::single_instance::NOTHING_PLAYING.to_owned();
        };
        let state = if now.playing { "playing" } else { "paused" };
        // Not every track has been looked up yet; say so rather than
        // claiming an unsaved track the client would draw as a hollow heart
        // and then watch fill in a moment later.
        let saved = match self.is_saved(&now.uri) {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        };
        // Local playback is this computer, which Spotify has not named in
        // the snapshot because it is not a remote device.
        let device = match (&now.device_name, now.local) {
            (Some(name), _) => name.as_str(),
            (None, true) => self.settings.device_name.as_str(),
            (None, false) => "",
        };
        // Tabs separate the fields, so a tab inside one would shift the rest.
        // This runs every frame, and titles almost never contain one, so the
        // usual answer borrows rather than allocating a copy per field.
        fn clean(text: &str) -> std::borrow::Cow<'_, str> {
            match text.contains('\t') {
                true => std::borrow::Cow::Owned(text.replace('\t', " ")),
                false => std::borrow::Cow::Borrowed(text),
            }
        }
        format!(
            "{state}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{saved}\t{}",
            clean(&now.title),
            clean(&now.subtitle),
            clean(&now.album_name),
            now.position_ms,
            now.duration_ms,
            now.volume_percent,
            if now.shuffle { "on" } else { "off" },
            now.repeat.api_name(),
            clean(now.art_url.as_deref().unwrap_or_default()),
            clean(device),
        )
    }

    /// Last Spotify Connect device list as one JSON line.
    ///
    /// JSON safely carries multiple records and free-text device names.
    pub(super) fn control_devices_snapshot(&self) -> String {
        let devices: Vec<_> = self
            .devices
            .iter()
            .filter_map(|device| {
                Some(serde_json::json!({
                    "id": device.id.as_deref()?,
                    "name": device.name,
                    "kind": device.kind,
                    "active": device.is_active,
                }))
            })
            .collect();
        serde_json::to_string(&devices)
            .unwrap_or_else(|_| crate::single_instance::NO_DEVICES.to_owned())
    }

    /// Spotify's own apps can reorder playlists and folders while Spotifast
    /// waits behind them, so coming back reads the tree again. The read
    /// goes over the playback session and spends no Web API quota. A return
    /// soon after the last read waits out the rest of `ROOTLIST_REFRESH`,
    /// and the time left is returned so the caller can wake up for it.
    ///
    /// `focused` is `None` on a frame that does not say, such as one run
    /// without a window; that frame neither leaves nor comes back.
    pub(super) fn window_focus(&mut self, focused: Option<bool>) -> Option<Duration> {
        // Frames without a window have no focus to report.
        if self.window_hidden {
            return None;
        }
        if let Some(focused) = focused {
            if focused && !self.window_focused {
                self.rootlist_wanted = true;
            }
            self.window_focused = focused;
        }
        // Until every playlist has arrived, the first read is still to come.
        if !self.rootlist_wanted
            || !self.is_connected()
            || !matches!(self.library.playlists, Loadable::Loaded(_))
            || self.library.playlists_next.is_some()
            || self.library.playlists_asked.is_some()
            || self.library.playlists_loading_since.is_some()
        {
            return None;
        }
        let wait = self.rootlist_read_at.map_or(Duration::ZERO, |at| {
            ROOTLIST_REFRESH.saturating_sub(at.elapsed())
        });
        if wait.is_zero() {
            self.read_rootlist();
            return None;
        }
        Some(wait)
    }

    /// Runs background work with or without a main window.
    pub fn background_frame(&mut self, ctx: &egui::Context) {
        if self.autoscroll.cancel_if_unfocused(ctx) {
            self.scrolling.stop();
        }
        self.handle_control_commands();
        self.quit_when_asked(crate::terminate::requested());
        self.handle_events();
        self.open_pending_link();
        self.handle_media_commands();
        self.sync_power(ctx);
        self.sync_motion(ctx);
        self.handle_tray();
        self.handle_app_menu(ctx);
        #[cfg(target_os = "macos")]
        self.handle_dock_menu();
        #[cfg(target_os = "macos")]
        self.handle_notch_commands();
        self.tick(ctx);
        self.note_listening();
        self.apply_actions(ctx);
        self.sync_media_controls(ctx);
        self.sync_window_title(ctx);
        self.remember_geometry(ctx);
        #[cfg(windows)]
        self.refit_undersized_window(ctx);
        #[cfg(target_os = "macos")]
        self.sync_notch_widget(ctx);
        #[cfg(target_os = "macos")]
        self.sync_dock_icon(ctx);
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        self.note_close_request(close_requested, self.hides_to_tray());
        self.schedule_next_pass(ctx);
    }

    /// Closing the window keeps the process running in the tray when the
    /// tray is shown and the setting asks for it.
    ///
    /// This runs with the logic, not the drawing: eframe runs only the logic
    /// of a minimised window, and a close decided while drawing let closing a
    /// minimised window quit the app instead.
    pub(super) fn note_close_request(&mut self, close_requested: bool, hides_to_tray: bool) {
        if close_requested && !self.quit_requested && !self.switch_intent && hides_to_tray {
            self.hide_intent = true;
        }
    }

    /// Follows the open window's size, position and maximized state, so the
    /// next window of its kind opens as it was left. Not while one window
    /// switches to the other, whose closing frames describe the window going
    /// away, nor while fullscreen lyrics own the main window.
    pub(super) fn remember_geometry(&mut self, ctx: &egui::Context) {
        if self.window_hidden || self.switch_intent {
            return;
        }
        if self.lyrics_fullscreen.is_none() && self.lyrics_fullscreen_restoring.is_none() {
            self.window_geometry.remember(ctx);
        }
    }

    /// Gives the main window back its minimum size when the system has left
    /// it far under it, as Windows does when the monitor it was on goes away
    /// (#704). Once for each size the system leaves it at, so a window the
    /// system keeps that small is not asked again every frame. Not for the
    /// mini player, which sizes itself, nor a window that is minimized,
    /// maximized, full screen or switching to the other one.
    #[cfg(any(windows, test))]
    pub(super) fn refit_undersized_window(&mut self, ctx: &egui::Context) {
        if self.window_hidden
            || self.switch_intent
            || self.lyrics_fullscreen.is_some()
            || self.lyrics_fullscreen_restoring.is_some()
            || crate::window::fixed_size()
        {
            return;
        }
        let refit = ctx.input(|input| {
            let viewport = input.viewport();
            let placed = viewport.minimized == Some(true)
                || viewport.maximized == Some(true)
                || viewport.fullscreen == Some(true);
            let inner = viewport.inner_rect?.size();
            (!placed).then_some(inner)
        });
        let id = egui::Id::unique("refit-undersized-window");
        let Some(inner) = refit else {
            return;
        };
        let Some(size) = crate::window::refit_size(inner, ctx.zoom_factor()) else {
            ctx.data_mut(|data| data.remove::<egui::Vec2>(id));
            return;
        };
        if ctx.data(|data| data.get_temp::<egui::Vec2>(id)) == Some(inner) {
            return;
        }
        ctx.data_mut(|data| data.insert_temp(id, inner));
        log::info!(
            "the main window was left at {} by {} points, under its minimum; resizing it",
            inner.x.round(),
            inner.y.round()
        );
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
    }

    /// Puts Spotifast in the Dock or takes it out, as Settings asks, on a
    /// window's first pass and whenever the setting changes (#837).
    #[cfg(target_os = "macos")]
    pub(super) fn sync_dock_icon(&mut self, ctx: &egui::Context) {
        let shown = shows_in_dock(self.settings.mac_show_in_dock, self.tray.is_some());
        let applied = self.dock_icon_shown.replace(shown);
        if applied == Some(shown) {
            return;
        }
        // fastframe activates the app again after the switch; asking for
        // the focus too keeps this window the key one when the setting was
        // changed in it.
        if fastframe_dock::set_dock_icon_visible(shown) && applied.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn sync_notch_widget(&mut self, _ctx: &egui::Context) {
        let is_background = _ctx.input(|i| i.viewport().minimized.unwrap_or(false))
            || self.window_hidden
            || !_ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let enabled = self.settings.mac_notch_widget;
        let active = crate::notch::is_active();
        let now_opt = self.now_playing();

        let track_info = now_opt.map(|now| {
            let art_path = now
                .art_url
                .as_deref()
                .or(now.art_small.as_deref())
                .and_then(|url| self.media_art_file(_ctx, url));
            let artist = now
                .artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let saved = self.is_saved(&now.uri).unwrap_or(false);
            let tint = self.now_playing_tint().unwrap_or(self.palette.accent);
            let accent = Some([tint.r(), tint.g(), tint.b()]);
            crate::notch::NotchTrackInfo {
                playing: now.playing,
                title: now.title,
                artist,
                album: now.album_name,
                duration_ms: now.duration_ms,
                position_ms: now.position_ms,
                art_path,
                uri: now.uri,
                saved,
                accent,
                is_episode: now.is_episode,
                is_remote: !now.local,
                shuffle: now.shuffle,
                repeat: now.repeat,
            }
        });
        crate::notch::sync_state(enabled, is_background, track_info.as_ref());
        // Only schedule a fast repaint while the card is actively expanded or
        // animating. Hover and state-change callbacks already call notch::wake()
        // which triggers a repaint via the waker, so idle frames are not needed.
        // One frame at 60 Hz.
        if enabled && active {
            _ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// Keeps the current track in the window and taskbar title (#94).
    pub(super) fn sync_window_title(&mut self, ctx: &egui::Context) {
        let title = match self.now_playing().filter(|now| now.playing) {
            Some(now) if now.subtitle.is_empty() => format!("{} - Spotifast", now.title),
            Some(now) => format!("{} - {}", now.subtitle, now.title),
            None => "Spotifast".to_string(),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }
}

#[cfg(test)]
mod tests;
