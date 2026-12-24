use super::*;
use crate::app::testing::*;

/// Full-screen lyrics show no sidebar or side panel, so the window stops
/// asking for their room while they are up: a portrait screen narrower
/// than that room must still hold the full-screen window (#783). The
/// panels' minimum comes back when full screen ends.
#[test]
fn full_screen_lyrics_drop_the_side_panels_minimum_width() {
    fn draw(ctx: &egui::Context, app: &mut App, fullscreen: bool) -> Option<f32> {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 1700.0),
            )),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .fullscreen = Some(fullscreen);
        let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
        output.textures_delta.clear();
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .rev()
            .find_map(|command| match command {
                egui::ViewportCommand::MinInnerSize(size) => Some(size.x),
                _ => None,
            })
    }
    let ctx = egui::Context::default();
    let mut app = test_app("full-screen-lyrics-min-width");
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.settings.sidebar_visible = true;
    app.show_lyrics_panel = true;

    let base = crate::window::MAIN_MIN_SIZE[0];
    let library = draw(&ctx, &mut app, false).expect("the minimum is set on the first frame");

    app.actions.push(Action::SetLyricsFullscreen(true));
    draw(&ctx, &mut app, false);
    assert!(app.lyrics_fullscreen.is_some());
    let full = draw(&ctx, &mut app, true);
    assert!(
        full.is_none_or(|width| width == base),
        "full screen asks for no room for a library it does not show: {full:?}"
    );
    assert_eq!(draw(&ctx, &mut app, true), None, "sent once");

    app.actions.push(Action::SetLyricsFullscreen(false));
    draw(&ctx, &mut app, true);
    assert!(app.lyrics_fullscreen.is_none());
    let restored = draw(&ctx, &mut app, false);
    assert!(
        restored.is_none_or(|width| width == library),
        "{restored:?}"
    );
    app.backend.shutdown();
}

/// A track change requests fresh lyrics while fullscreen shows the
/// queue column: the lyrics panel flag stays off there, so gating on
/// it alone would leave the previous track's words up.
#[test]
fn a_busy_lyrics_service_is_asked_again_before_the_failure_shows() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.request_lyrics();
    let mut now = Instant::now();
    for wait in LYRICS_RETRIES {
        app.lyrics = app.lyrics_failed("503".into(), now);
        assert!(matches!(app.lyrics, Loadable::Loading));
        app.retry_lyrics_when_due(now + wait - Duration::from_millis(1));
        assert!(app.lyrics_retry_at.is_some(), "not before its time");
        now += wait;
        app.retry_lyrics_when_due(now);
        assert!(app.lyrics_retry_at.is_none());
        assert!(matches!(app.lyrics, Loadable::Loading));
    }
    app.lyrics = app.lyrics_failed("503".into(), now);
    assert!(matches!(app.lyrics, Loadable::Failed(_)));
    assert!(app.lyrics_retry_at.is_none());
    app.apply(Action::RetryLyrics, &egui::Context::default());
    assert_eq!(app.lyrics_retries, 0, "a click starts over");
    app.lyrics = app.lyrics_failed("503".into(), now);
    assert!(app.lyrics_retry_at.is_some());
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:b".into(),
        ..Default::default()
    });
    app.request_lyrics();
    assert!(app.lyrics_retry_at.is_none(), "the next song starts clean");
    assert_eq!(app.lyrics_retries, 0);
    app.backend.shutdown();
}

#[test]
fn track_change_requests_lyrics_with_fullscreen_queue_open() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.on_now_playing_changed();
    app.show_queue_panel = true;
    app.apply(Action::SetLyricsFullscreen(true), &ctx);
    assert!(
        !app.show_lyrics_panel,
        "the queue column leaves the lyrics panel off"
    );
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:b".into(),
        ..Default::default()
    });
    app.on_now_playing_changed();
    assert_eq!(
        app.lyrics_uri.as_deref(),
        Some("spotify:track:b"),
        "fullscreen requests the new track's lyrics"
    );
    app.backend.shutdown();
}

/// The session remembers fullscreen lyrics and the mode they left, and a
/// session file from before the field existed still loads.
#[test]
fn the_session_remembers_the_mode_fullscreen_lyrics_left() {
    let mut app = test_app("lyrics-fullscreen-session");
    app.lyrics_fullscreen = Some(false);
    app.lyrics_restore_maximized = true;
    app.save_session();
    app.flush_files();
    let session = SessionState::load(&app.dirs.session_file());
    assert_eq!(
        session.lyrics_fullscreen_from,
        Some(crate::settings::WindowMode {
            fullscreen: false,
            maximized: true,
        })
    );

    app.lyrics_fullscreen = None;
    app.save_session();
    app.flush_files();
    let text = std::fs::read_to_string(app.dirs.session_file()).unwrap();
    assert!(!text.contains("lyrics_fullscreen_from"));
    assert_eq!(
        SessionState::load(&app.dirs.session_file()).lyrics_fullscreen_from,
        None
    );
    app.backend.shutdown();
    let _ = std::fs::remove_dir_all(app.dirs.config.parent().unwrap());
}

/// Friend activity takes the right panel's place: opening it closes the
/// Queue and Lyrics, and opening either of them closes it.
#[test]
fn friend_activity_swaps_places_with_the_queue_and_lyrics() {
    let ctx = egui::Context::default();
    let mut app = test_app("friends-panel-swap");
    app.show_queue_panel = true;
    app.apply(Action::ToggleFriendsPanel, &ctx);
    assert!(app.show_friends_panel && !app.show_queue_panel);
    app.apply(Action::ToggleQueuePanel, &ctx);
    assert!(app.show_queue_panel && !app.show_friends_panel);
    app.apply(Action::ToggleFriendsPanel, &ctx);
    app.apply(Action::ToggleLyricsPanel, &ctx);
    assert!(app.show_lyrics_panel && !app.show_friends_panel);
    app.apply(Action::ToggleFriendsPanel, &ctx);
    assert!(app.show_friends_panel && !app.show_lyrics_panel);
    app.apply(Action::ToggleFriendsPanel, &ctx);
    assert!(!app.show_friends_panel && !app.show_queue_panel && !app.show_lyrics_panel);
    app.backend.shutdown();
}

/// The Listening activity button sits in the player bar beside Lyrics,
/// and gives way in a narrow window before it crowds Repeat.
#[cfg(feature = "demo")]
#[test]
fn the_listening_activity_button_never_crowds_the_transport() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = test_app("friends-button-room");
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    let mut shown_at = None;
    let mut button_at = None;
    for width in (760..=1600).step_by(8) {
        let width = width as f32;
        let mut tree = None;
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| app.frame_ui(ui),
            );
            output.textures_delta.clear();
            tree = output.platform_output.accesskit_update;
        }
        let tree = tree.unwrap();
        let button = |label: &str| {
            tree.nodes.iter().find_map(|(_, node)| {
                (node.role() == egui::accesskit::Role::Button
                    && node.label().is_some_and(|text| text.starts_with(label)))
                .then(|| node.bounds().unwrap())
            })
        };
        let repeat = button("Repeat").expect("Repeat");
        let lyrics = button("Lyrics").expect("Lyrics");
        // The full screen button keeps clear of Repeat and outlasts
        // Listening activity as it narrows.
        if let Some(full) = button("Full screen lyrics") {
            button_at.get_or_insert(width);
            assert!(full.x1 <= f64::from(width), "inside the bar at {width}");
            assert!(full.x1 < lyrics.x0, "before the grouped tools at {width}");
            assert!(lyrics.x0 - repeat.x1 >= 10.0, "clear of Repeat at {width}");
        } else {
            assert!(button_at.is_none(), "it stays once shown, gone at {width}");
        }
        if let Some(friends) = button("Listening activity") {
            shown_at.get_or_insert(width);
            assert!(friends.y0 > 700.0, "in the player bar at {width}");
            assert!(friends.x1 <= lyrics.x0, "before Lyrics at {width}");
            if let Some(full) = button("Full screen lyrics") {
                assert!(friends.x1 <= full.x0, "outside Full screen at {width}");
            }
            assert!(friends.x0 - repeat.x1 >= 10.0, "clear of Repeat at {width}");
        } else {
            assert!(shown_at.is_none(), "it stays once shown, gone at {width}");
        }
    }
    assert!(button_at.is_some());
    assert!(shown_at.is_some_and(|width| Some(width) > button_at && width <= 1000.0));
    app.backend.shutdown();
}

/// Long titles truncate instead of widening Friend activity: the panel
/// keeps the narrow width chosen for it.
#[cfg(feature = "demo")]
#[test]
fn long_friend_titles_never_widen_the_panel() {
    let ctx = egui::Context::default();
    let mut app = test_app("friends-panel-width");
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.settings.queue_width = crate::theme::SIDE_PANEL_MIN_WIDTH;
    app.show_friends_panel = true;
    let long = "A very long song title that never ends ".repeat(4);
    app.friends = Loadable::Loaded(vec![crate::session_reads::FriendActivity {
        user_uri: "spotify:user:a".into(),
        user_name: long.clone(),
        image_url: None,
        timestamp_ms: 1,
        playing: true,
        track_uri: "spotify:track:1".into(),
        track_name: long.clone(),
        artist_uri: Some("spotify:artist:1".into()),
        artist_name: long.clone(),
        album_uri: Some("spotify:album:1".into()),
        cover_url: None,
        context_uri: Some("spotify:playlist:1".into()),
        context_name: Some(long),
    }]);
    for _ in 0..4 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 800.0),
                )),
                ..Default::default()
            },
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
    }
    let width =
        egui::containers::panel::PanelState::load(&ctx, crate::ui::root_panel_id("friends-panel"))
            .unwrap()
            .size()
            .x;
    assert!(
        width <= crate::theme::SIDE_PANEL_MIN_WIDTH + 1.0,
        "the panel grew to {width}"
    );
    app.backend.shutdown();
}

/// A refresh that fails keeps the friends already on screen, and only one
/// request is in flight at a time.
#[test]
fn a_failed_friend_refresh_keeps_the_last_answer() {
    let mut app = test_app("friends-refresh");
    let friend = crate::session_reads::FriendActivity {
        user_uri: "spotify:user:a".into(),
        user_name: "Ann".into(),
        image_url: None,
        timestamp_ms: 1,
        playing: false,
        track_uri: "spotify:track:1".into(),
        track_name: "Song".into(),
        artist_uri: None,
        artist_name: "Band".into(),
        album_uri: None,
        cover_url: None,
        context_uri: None,
        context_name: None,
    };
    app.refresh_friends();
    assert!(app.friends.is_loading());
    app.receive_friends(app.friends_generation, Ok(vec![friend.clone()]));
    app.refresh_friends();
    assert!(app.friends_in_flight);
    assert_eq!(app.friends.get(), Some(&vec![friend.clone()]));
    app.receive_friends(app.friends_generation, Err("offline".into()));
    assert_eq!(app.friends.get(), Some(&vec![friend]));
    assert!(!app.friends_in_flight);
    app.backend.shutdown();
}

/// An answer for the account that signed out never fills the panel for
/// the next one.
#[test]
fn friends_from_a_signed_out_account_are_dropped() {
    let mut app = test_app("friends-account");
    let friend = crate::session_reads::FriendActivity {
        user_uri: "spotify:user:a".into(),
        user_name: "Ann".into(),
        image_url: None,
        timestamp_ms: 1,
        playing: false,
        track_uri: "spotify:track:1".into(),
        track_name: "Song".into(),
        artist_uri: None,
        artist_name: "Band".into(),
        album_uri: None,
        cover_url: None,
        context_uri: None,
        context_name: None,
    };
    app.refresh_friends();
    let asked = app.friends_generation;
    app.receive_friends(asked, Ok(vec![friend.clone()]));
    app.refresh_friends();
    app.reset_data();
    assert!(!app.friends_in_flight);
    assert_eq!(app.friends, Loadable::NotLoaded);
    app.receive_friends(asked, Ok(vec![friend]));
    assert_eq!(app.friends, Loadable::NotLoaded);
    app.backend.shutdown();
}

#[test]
fn lyrics_fullscreen_restores_the_previous_window_mode() {
    for was_fullscreen in [false, true] {
        let mut app = headless_app();
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .fullscreen = Some(was_fullscreen);
        let mut output = ctx.run_ui(input, |ui| {
            app.apply(Action::SetLyricsFullscreen(true), ui.ctx());
            assert!(app.show_lyrics_panel);
            assert_eq!(app.lyrics_fullscreen, Some(was_fullscreen));
            app.apply(Action::SetLyricsFullscreen(true), ui.ctx());
            assert_eq!(app.lyrics_fullscreen, Some(was_fullscreen));
            app.apply(Action::SetLyricsFullscreen(false), ui.ctx());
            assert!(app.show_lyrics_panel);
            assert_eq!(app.lyrics_fullscreen, None);
        });
        output.textures_delta.clear();
        let commands: Vec<_> = output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .filter_map(|command| {
                if let egui::ViewportCommand::Fullscreen(value) = command {
                    Some(*value)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(commands, vec![true, was_fullscreen]);
    }
}

#[test]
fn reopening_lyrics_during_native_exit_keeps_the_original_window_mode() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.lyrics_fullscreen = Some(false);
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .fullscreen = Some(true);
    let mut output = ctx.run_ui(input, |ui| {
        app.apply(Action::SetLyricsFullscreen(false), ui.ctx());
        app.apply(Action::SetLyricsFullscreen(true), ui.ctx());
    });
    output.textures_delta.clear();
    assert_eq!(app.lyrics_fullscreen, Some(false));
    assert_eq!(app.lyrics_fullscreen_restoring, None);
    app.backend.shutdown();
}

#[cfg(windows)]
#[test]
fn lyrics_fullscreen_clears_and_restores_windows_maximization() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.fullscreen = Some(false);
    viewport.maximized = Some(true);
    let mut output = ctx.run_ui(input, |ui| {
        app.apply(Action::SetLyricsFullscreen(true), ui.ctx());
        app.apply(Action::SetLyricsFullscreen(false), ui.ctx());
    });
    output.textures_delta.clear();
    assert_eq!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    egui::ViewportCommand::Maximized(_) | egui::ViewportCommand::Fullscreen(_)
                )
            })
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            egui::ViewportCommand::Maximized(false),
            egui::ViewportCommand::Fullscreen(true),
            egui::ViewportCommand::Fullscreen(false),
            egui::ViewportCommand::Maximized(true),
        ]
    );
    app.window_geometry.size = Some([900.0, 650.0]);
    // A native exit can report windowed before maximization catches up.
    // Do not save that intermediate size over the restored geometry.
    for maximized in [false, true] {
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.fullscreen = Some(false);
        viewport.maximized = Some(maximized);
        viewport.inner_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 852.0),
        ));
        let mut output = ctx.run_ui(input, |ui| {
            app.frame_ui(ui);
            app.remember_geometry(ui.ctx());
        });
        output.textures_delta.clear();
        assert_eq!(app.lyrics_fullscreen_restoring.is_none(), maximized);
        // Maximized keeps the normal size behind it, to restore to.
        assert_eq!(app.window_geometry.size, Some([900.0, 650.0]));
        assert_eq!(app.window_geometry.maximized, maximized);
    }
    app.backend.shutdown();
}

#[cfg(feature = "demo")]
#[test]
fn escape_from_fullscreen_repositions_the_returning_lyrics_panel() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    crate::demo::apply_flags(&mut app, None, Some("lyrics"));
    app.lyrics_fullscreen = Some(false);
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(760.0, 520.0),
        )),
        events: vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .fullscreen = Some(true);
    let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
    output.textures_delta.clear();
    assert_eq!(app.lyrics_fullscreen, None);
    assert_eq!(
        app.lyrics_line_shown, None,
        "the fullscreen line cannot stop the returning panel from positioning itself"
    );
    app.backend.shutdown();
}

#[test]
fn closing_lyrics_leaves_fullscreen() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        app.apply(Action::SetLyricsFullscreen(true), ui.ctx());
        app.apply(Action::ToggleLyricsPanel, ui.ctx());
    });
    output.textures_delta.clear();
    assert!(!app.show_lyrics_panel);
    assert_eq!(app.lyrics_fullscreen, None);
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Fullscreen(false))
    );
}

/// Untimed lyrics while paused must stop asking for immediate repaints once
/// positioned, both in the side panel and in full screen, including at the
/// start and end of a track and for short lyrics that fit in view.
#[test]
fn paused_unsynced_lyrics_do_not_repaint_continuously() {
    let make_lyrics = |count: usize| {
        Loadable::Loaded(Some(crate::lyrics::Lyrics {
            lines: (0..count)
                .map(|i| crate::lyrics::Line {
                    words: Vec::new(),
                    at_ms: None,
                    text: format!("Untimed lyric line {i}"),
                })
                .collect(),
            synced: false,
            instrumental: false,
            translation: None,
        }))
    };

    for fullscreen in [false, true] {
        for (line_count, position_ms) in
            [(80, 0), (80, 100_000), (80, 200_000), (5, 0), (5, 200_000)]
        {
            let mut app = headless_app();
            let ctx = egui::Context::default();
            app.attach(&ctx);
            app.auth = AuthStatus::Connected {
                username: "alice".into(),
            };
            app.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
            app.settings.sidebar_visible = false;
            app.history = vec![Page::Search];
            app.history_index = 0;
            app.user = Some(User {
                id: "alice".into(),
                ..Default::default()
            });
            assert_eq!(app.soloist_view(), SoloistView::App);
            app.local.track = Some(crate::player::LocalTrack {
                uri: "spotify:track:unsynced".into(),
                title: "Untimed".into(),
                duration_ms: 200_000,
                ..Default::default()
            });
            app.local.playback = Playback::Paused;
            app.local.position_ms = position_ms;
            app.show_lyrics_panel = !fullscreen;
            app.lyrics_fullscreen = fullscreen.then_some(false);
            app.lyrics_uri = Some("spotify:track:unsynced".into());
            app.lyrics = make_lyrics(line_count);
            app.lyrics_following = true;
            app.lyrics_line_shown = None;

            let run_frame = |app: &mut App, time: f64| {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 800.0),
                    )),
                    time: Some(time),
                    ..Default::default()
                };
                if fullscreen {
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .fullscreen = Some(true);
                }
                let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
                output.textures_delta.clear();
                output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
            };

            // Let the initial one-shot positioning and any scroll animation settle.
            let mut time = 0.0;
            for _ in 0..8 {
                let _ = run_frame(&mut app, time);
                time += 0.2;
            }
            assert_eq!(
                app.lyrics_line_shown,
                Some(crate::model::LyricsPosition::Clock {
                    position_ms,
                    duration_ms: 200_000,
                }),
                "the lyrics view must actually render and record the untimed position"
            );
            let settled = run_frame(&mut app, time);
            assert_eq!(
                settled,
                Duration::MAX,
                "static paused untimed lyrics kept requesting repaints (fullscreen={fullscreen}, lines={line_count}, pos={position_ms}): {settled:?}"
            );

            // Seeking while paused repositions once, then settles back to idle.
            if line_count == 80 && position_ms == 0 {
                app.local.position_ms = 120_000;
                time += 0.2;
                let on_seek = run_frame(&mut app, time);
                assert_eq!(
                    on_seek,
                    Duration::ZERO,
                    "seeking paused untimed lyrics should trigger a scroll (fullscreen={fullscreen})"
                );
                for _ in 0..8 {
                    time += 0.2;
                    let _ = run_frame(&mut app, time);
                }
                let after_seek = run_frame(&mut app, time + 0.2);
                assert_eq!(
                    after_seek,
                    Duration::MAX,
                    "seeking paused untimed lyrics should settle (fullscreen={fullscreen}): {after_seek:?}"
                );
            }

            app.backend.shutdown();
        }
    }
}

/// Timed lyrics while paused also settle with no continuous repaint loop.
#[test]
fn paused_synced_lyrics_do_not_repaint_continuously() {
    for fullscreen in [false, true] {
        for position_ms in [0, 50_000, 195_000] {
            let mut app = headless_app();
            let ctx = egui::Context::default();
            app.attach(&ctx);
            app.auth = AuthStatus::Connected {
                username: "alice".into(),
            };
            app.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
            app.settings.sidebar_visible = false;
            app.history = vec![Page::Search];
            app.history_index = 0;
            app.user = Some(User {
                id: "alice".into(),
                ..Default::default()
            });
            assert_eq!(app.soloist_view(), SoloistView::App);
            app.local.track = Some(crate::player::LocalTrack {
                uri: "spotify:track:synced".into(),
                title: "Timed".into(),
                duration_ms: 200_000,
                ..Default::default()
            });
            app.local.playback = Playback::Paused;
            app.local.position_ms = position_ms;
            app.show_lyrics_panel = !fullscreen;
            app.lyrics_fullscreen = fullscreen.then_some(false);
            app.lyrics_uri = Some("spotify:track:synced".into());
            app.lyrics = Loadable::Loaded(Some(crate::lyrics::Lyrics {
                lines: (0..80)
                    .map(|i| crate::lyrics::Line {
                        words: Vec::new(),
                        at_ms: Some(i * 2500),
                        text: format!("Timed lyric line {i}"),
                    })
                    .collect(),
                synced: true,
                instrumental: false,
                translation: None,
            }));
            app.lyrics_following = true;
            app.lyrics_line_shown = None;

            let run_frame = |app: &mut App, time: f64| {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 800.0),
                    )),
                    time: Some(time),
                    ..Default::default()
                };
                if fullscreen {
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .fullscreen = Some(true);
                }
                let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
                output.textures_delta.clear();
                output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
            };

            let mut time = 0.0;
            for _ in 0..8 {
                let _ = run_frame(&mut app, time);
                time += 0.2;
            }
            assert!(
                matches!(
                    app.lyrics_line_shown,
                    Some(crate::model::LyricsPosition::Line(_))
                ),
                "the lyrics view must actually render and record the timed line"
            );
            let settled = run_frame(&mut app, time);
            assert_eq!(
                settled,
                Duration::MAX,
                "static paused timed lyrics kept requesting repaints (fullscreen={fullscreen}, pos={position_ms}): {settled:?}"
            );
            app.backend.shutdown();
        }
    }
}

/// Each account has its own listening statistics, and only the first
/// one starts from the shared play history.
#[test]
fn listening_statistics_belong_to_their_account() {
    let mut app = test_app("stats-accounts");
    app.plays.record(
        Track {
            uri: "spotify:track:old".into(),
            ..Track::default()
        },
        jiff::Timestamp::now(),
    );
    let now = jiff::Timestamp::now().as_second();
    let plays = |app: &mut App| {
        app.stats
            .summary(crate::stats::Period::AllTime, now + 1)
            .plays
    };
    app.last_account = Some("alice".into());
    app.sync_stats_account();
    app.receive_stats(Duration::from_secs(10));
    assert_eq!(plays(&mut app), 1);
    app.last_account = Some("bob".into());
    app.sync_stats_account();
    app.receive_stats(Duration::from_secs(10));
    assert_eq!(plays(&mut app), 0);
}
