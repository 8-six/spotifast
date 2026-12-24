//! The operating system's media controls and Windows' taskbar buttons.

use super::*;

/// Who the desktop's media controls belong to. Links to Spotify, as
/// `spotify:` URIs or web addresses, are what they may ask Spotifast to open.
pub(super) fn media_app() -> fastframe_now_playing::App {
    let mut app = fastframe_now_playing::App::new("spotifast", "Spotifast");
    app.uri_schemes = vec!["spotify".into(), "https".into(), "http".into()];
    app
}

impl App {
    pub(super) fn handle_media_commands(&mut self) {
        let Some(commands) = self.media_controls.as_ref().map(MediaControls::commands) else {
            return;
        };
        for command in commands {
            let playing = self.now_playing().is_some_and(|now| now.playing);
            let action = match command {
                MediaCommand::Play => (!playing).then_some(Action::TogglePlay),
                MediaCommand::Pause | MediaCommand::Stop => playing.then_some(Action::TogglePlay),
                MediaCommand::PlayPause => Some(Action::TogglePlay),
                MediaCommand::Next => Some(Action::Next),
                MediaCommand::Previous => Some(Action::Previous),
                MediaCommand::SeekBy(offset) => Some(Action::SeekBy(offset)),
                MediaCommand::SetPosition { track_id, position } => self
                    .now_playing()
                    .filter(|now| now.uri == track_id)
                    .map(|_| Action::Seek(u32::try_from(position.as_millis()).unwrap_or(u32::MAX))),
                MediaCommand::SetVolume(volume) => Some(Action::SetVolume(
                    (volume.clamp(0.0, 1.0) * 100.0).round() as u8,
                )),
                MediaCommand::SetShuffle(shuffle) => Some(Action::SetShuffle(shuffle)),
                MediaCommand::SetRepeat(mode) => Some(Action::SetRepeat(match mode {
                    MediaRepeat::Off => RepeatMode::Off,
                    MediaRepeat::Track => RepeatMode::Track,
                    MediaRepeat::Playlist => RepeatMode::Context,
                })),
                MediaCommand::OpenUri(uri) => {
                    if crate::link::search_query(&uri).is_some() {
                        crate::link::parse(&uri).map(Action::OpenLink)
                    } else {
                        Some(Action::PlayContext {
                            uri,
                            offset_uri: None,
                            offset_index: None,
                        })
                    }
                }
                MediaCommand::Raise => Some(Action::ShowWindow),
                MediaCommand::Quit => Some(Action::Quit),
                _ => None,
            };
            if let Some(action) = action {
                self.actions.push(action);
            }
        }
    }

    /// The downloaded file for `url`, once the art cache has it.
    ///
    /// Windows and macOS are handed a file rather than the URL, so the disk
    /// is asked until the download lands and the answer remembered after
    /// that; macOS aborts on a remote image that fails to load. The
    /// player bar only ever draws the small cover, so on a miss the full-size
    /// artwork is fetched here -- the one request the controls add.
    ///
    /// MPRIS passes `art_url` to the desktop, which fetches whatever it
    /// wants: Linux needs no file and downloads nothing extra. A local
    /// file's cover has no URL the desktop can fetch, so every platform
    /// gets the copy the art loader keeps of it.
    pub(super) fn media_art_file(&mut self, ctx: &egui::Context, url: &str) -> Option<PathBuf> {
        let local = url.starts_with(crate::local_tags::ART_SCHEME);
        if cfg!(target_os = "linux") && !local {
            return None;
        }
        if let Some((known, file)) = &self.media_art
            && known == url
        {
            return Some(file.clone());
        }
        match self.backend.art().cached_file(url) {
            Some(file) => {
                self.media_art = Some((url.to_owned(), file.clone()));
                Some(file)
            }
            // On a metered connection the controls go without the large
            // cover rather than download one for every song.
            None => {
                if local || !self.metered() {
                    self.backend.art().prefetch(ctx, url);
                }
                None
            }
        }
    }

    pub fn thumb_state(&self, dark: bool) -> crate::thumbbar::ThumbState {
        let now = self.now_playing();
        crate::thumbbar::ThumbState {
            has_track: now.is_some(),
            playing: now.as_ref().is_some_and(|now| now.playing),
            can_control: now.as_ref().is_some_and(|now| now.can_control),
            dark,
        }
    }

    pub fn windows_controls_visible(&self) -> bool {
        #[cfg(any(test, feature = "demo"))]
        {
            cfg!(windows) || self.demo_windows_controls
        }
        #[cfg(not(any(test, feature = "demo")))]
        {
            cfg!(windows)
        }
    }

    pub(super) fn sync_media_controls(&mut self, ctx: &egui::Context) {
        let art_file = self
            .now_playing()
            .and_then(|now| now.art_url)
            .and_then(|url| self.media_art_file(ctx, &url));
        let state = match self.now_playing() {
            Some(now) => MediaState {
                // Still loading reads as paused: Play resumes it.
                playback: if now.playing {
                    MediaPlayback::Playing
                } else {
                    MediaPlayback::Paused
                },
                track: Some(MediaTrack {
                    id: now.uri.clone(),
                    title: now.title.clone(),
                    artists: now
                        .artists
                        .iter()
                        .map(|artist| artist.name.clone())
                        .collect(),
                    album: now.album_name.clone(),
                    duration: Some(Duration::from_millis(u64::from(now.duration_ms))),
                    art_file,
                    art_url: now
                        .art_url
                        .clone()
                        .filter(|url| !url.starts_with(crate::local_tags::ART_SCHEME)),
                    url: Some(now.uri.clone()),
                    ..MediaTrack::default()
                }),
                position: Duration::from_millis(u64::from(now.position_ms)),
                rate: f64::from(self.playback_speed(&now)) / 100.0,
                volume: Some(f64::from(now.volume_percent) / 100.0),
                shuffle: Some(now.shuffle),
                repeat: Some(match now.repeat {
                    RepeatMode::Off => MediaRepeat::Off,
                    RepeatMode::Track => MediaRepeat::Track,
                    RepeatMode::Context => MediaRepeat::Playlist,
                }),
                ..MediaState::default()
            },
            None => MediaState {
                volume: Some(1.0),
                shuffle: Some(false),
                repeat: Some(MediaRepeat::Off),
                ..MediaState::default()
            },
        };
        if let Some(controls) = &mut self.media_controls {
            controls.update(state);
        }
        let playing = self.now_playing().is_some_and(|now| now.playing);
        if let Some(tray) = &mut self.tray
            && self.tray_playing != playing
        {
            self.tray_playing = playing;
            tray.set_label(TRAY_PLAY_PAUSE, play_pause_label(playing));
        }
        if let Some(tray) = &mut self.tray {
            // Changes the item only when the setting did.
            tray.set_icon_colour(tray_icon_colour(self.settings.tray_icon));
        }
        #[cfg(target_os = "macos")]
        crate::mac_menu::set_playing(playing);
        if let Some(slot) = &self.control_now_playing {
            let snapshot = self.control_snapshot();
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = snapshot;
        }
        if self.control_devices_stale
            && let Some(slot) = self.control_devices.clone()
        {
            let snapshot = self.control_devices_snapshot();
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = snapshot;
            self.control_devices_stale = false;
        }
    }
}

#[cfg(test)]
mod tests;
