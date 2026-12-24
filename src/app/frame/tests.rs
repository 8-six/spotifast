use super::*;
use crate::app::testing::*;

#[test]
fn panel_minimum_is_reapplied_after_dpi_change() {
    let ctx = egui::Context::default();
    let mut app = test_app("panel-minimum-dpi");
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.settings.sidebar_visible = false;
    let mut draw = |scale: f32, monitor: f32| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1064.0, 800.0),
            )),
            ..Default::default()
        };
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.native_pixels_per_point = Some(scale);
        viewport.monitor_size = Some(egui::vec2(monitor, 1920.0));
        let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
        output.textures_delta.clear();
        output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands)
            .filter_map(|command| match command {
                egui::ViewportCommand::MinInnerSize(size) => Some(*size),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        draw(1.5, 1706.0),
        [egui::vec2(760.0, 520.0)],
        "apply the base minimum even when no panel raises it"
    );
    assert!(draw(1.5, 1706.0).is_empty());
    assert_eq!(
        draw(1.0, 1080.0),
        [egui::vec2(760.0, 520.0)],
        "a physical minimum set at 150% must be reset on the 100% monitor"
    );
    assert!(draw(1.0, 1080.0).is_empty());
    app.backend.shutdown();
}

#[test]
fn portrait_panel_sizing_fits_monitor() {
    for sidebar in [false, true] {
        for (width, right) in [
            (760.0, ""),
            (1064.0, "queue"),
            (1064.0, "lyrics"),
            (1078.0, "queue"),
            (1078.0, "lyrics"),
        ] {
            let ctx = egui::Context::default();
            let mut app = test_app("portrait-panel-sizing");
            app.attach(&ctx);
            crate::demo::populate(&mut app);
            app.settings.sidebar_visible = sidebar;
            app.settings.sidebar_width = 400.0;
            app.settings.queue_width = 500.0;
            app.settings.lyrics_width = 500.0;
            app.show_queue_panel = right == "queue";
            app.show_lyrics_panel = right == "lyrics";
            for _ in 0..3 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.0),
                    )),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .monitor_size = Some(egui::vec2(1080.0, 1920.0));
                let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
                output.textures_delta.clear();
                for viewport in output.viewport_output.values() {
                    for command in &viewport.commands {
                        if let egui::ViewportCommand::MinInnerSize(size) = command {
                            assert!(
                                size.x >= 760.0 && size.x + 16.0 <= 1080.0,
                                "minimum {size:?} does not fit the portrait monitor"
                            );
                        }
                    }
                }
            }
            let panel_width = |id: &str| {
                egui::containers::panel::PanelState::load(&ctx, crate::ui::root_panel_id(id))
                    .expect("an open panel must be drawn")
                    .size()
                    .x
            };
            let panels = if sidebar { panel_width("sidebar") } else { 0.0 }
                + match right {
                    "queue" => panel_width("queue-panel"),
                    "lyrics" => panel_width("lyrics-panel"),
                    _ => 0.0,
                };
            let page = crate::ui::topbar::least_width(&ctx);
            assert!(
                panels + page <= width + 0.5,
                "panels {panels} crowd page {page} at {width}, sidebar={sidebar}, right={right}"
            );
            assert_eq!(app.settings.sidebar_width, 400.0);
            assert_eq!(app.settings.queue_width, 500.0);
            assert_eq!(app.settings.lyrics_width, 500.0);
            app.backend.shutdown();
        }
    }
}

#[test]
fn side_panels_give_the_top_bar_its_room_and_keep_their_widths() {
    fn draw(ctx: &egui::Context, app: &mut App, width: f32) -> Vec<egui::ViewportCommand> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 700.0),
                )),
                ..Default::default()
            },
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        output
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .map(|viewport| viewport.commands)
            .unwrap_or_default()
    }
    let panel = |ctx: &egui::Context, id: &str| {
        egui::containers::panel::PanelState::load(ctx, crate::ui::root_panel_id(id))
            .unwrap()
            .size()
            .x
    };
    let ctx = egui::Context::default();
    let mut app = test_app("panels-give-way");
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.settings.sidebar_width = 400.0;
    app.settings.queue_width = 500.0;
    app.show_queue_panel = true;

    let mut commands = Vec::new();
    for _ in 0..3 {
        commands.extend(draw(&ctx, &mut app, 1100.0));
    }
    let least = crate::ui::topbar::least_width(&ctx);
    let sidebar = panel(&ctx, "sidebar");
    let queue = panel(&ctx, "queue-panel");
    assert!(
        sidebar + queue + least <= 1100.5,
        "the page keeps {} of the {least} points its bar needs",
        1100.0 - sidebar - queue
    );
    assert!(sidebar >= 210.0 && queue >= crate::theme::SIDE_PANEL_MIN_WIDTH);
    assert_eq!(app.settings.sidebar_width, 400.0);
    assert_eq!(app.settings.queue_width, 500.0);
    let min = (210.0 + least).round().max(crate::window::MAIN_MIN_SIZE[0]);
    assert!(
        commands.iter().all(|command| !matches!(
            command,
            egui::ViewportCommand::MinInnerSize(size) if size.x > min
        )),
        "the Queue never raises the window's minimum: {commands:?}"
    );

    // Too narrow for it, the Queue closes without forgetting it was open.
    draw(&ctx, &mut app, 900.0);
    assert!(!crate::ui::right_panel_fits(&ctx));
    assert!(app.show_queue_panel);

    for _ in 0..2 {
        draw(&ctx, &mut app, 1800.0);
    }
    assert!(crate::ui::right_panel_fits(&ctx));
    assert_eq!(panel(&ctx, "sidebar"), 400.0);
    assert_eq!(panel(&ctx, "queue-panel"), 500.0);
}

/// The top bar's spinner names the background work that has gone on
/// for a moment, the library before an update check, and none of it
/// while the app is offline.
#[test]
fn the_spinner_names_background_work_that_outlasts_a_moment() {
    let mut app = listener_app();
    let a_while_ago = || Some(Instant::now() - BACKGROUND_QUIET);
    assert_eq!(app.background_activity(), None);

    app.update_checking = true;
    app.last_update_check = Some(Instant::now());
    assert_eq!(app.background_activity(), None, "a fast check never shows");
    app.last_update_check = a_while_ago();
    assert_eq!(app.background_activity(), Some(BackgroundActivity::Updates));

    app.load_playlists();
    assert_eq!(
        app.background_activity(),
        Some(BackgroundActivity::Updates),
        "a reload that has just begun does not show yet"
    );
    app.library.playlists_loading_since = a_while_ago();
    assert_eq!(app.background_activity(), Some(BackgroundActivity::Library));
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(playlist_page(&["a"], 0, 1)),
    });
    assert_eq!(
        app.background_activity(),
        Some(BackgroundActivity::Updates),
        "a whole list ends the library's work"
    );

    app.load_home(false);
    app.home.loaded_at = a_while_ago();
    assert_eq!(app.background_activity(), Some(BackgroundActivity::Library));
    app.offline = true;
    assert_eq!(app.background_activity(), None);
}

#[test]
fn previous_on_this_computer_shows_where_it_goes_at_once() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local_ready = true;
    app.local_device_id = Some("this-computer".into());
    app.local.connected = true;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:c".into(),
        duration_ms: 200_000,
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.local.position_ms = 1_000;
    let song = |id: &str| Track {
        id: Some(id.into()),
        uri: format!("spotify:track:{id}"),
        name: id.into(),
        duration_ms: 200_000,
        ..Default::default()
    };
    app.track_cache.insert("a".into(), song("a"));
    app.track_cache.insert("b".into(), song("b"));
    app.local_history = crate::player::LocalHistory {
        track: "spotify:track:c".into(),
        previous: vec!["spotify:track:a".into(), "spotify:track:b".into()],
    };

    app.apply(Action::Previous, &ctx);
    let commands = app.backend.take_player_commands();
    assert!(commands.contains(&PlayerCommand::Previous), "{commands:?}");
    app.refresh_frame_now();
    let shown = app.now_playing().expect("a song shown");
    assert_eq!(
        shown.uri, "spotify:track:b",
        "the song before shows at once"
    );
    assert_eq!(shown.position_ms, 0);

    app.apply(Action::Previous, &ctx);
    app.refresh_frame_now();
    assert_eq!(
        app.now_playing().unwrap().uri,
        "spotify:track:a",
        "a second quick Previous steps back from the song shown"
    );

    app.apply(Action::Previous, &ctx);
    app.refresh_frame_now();
    assert_eq!(
        app.now_playing().unwrap().uri,
        "spotify:track:a",
        "a press past the start of the history keeps the song shown"
    );

    app.intent_track = None;
    app.local.position_ms = 60_000;
    app.refresh_frame_now();
    app.apply(Action::Previous, &ctx);
    assert!(app.intent_track.is_none());
    app.backend.shutdown();
}

/// In the tray the app sleeps until the pass it asked for: the next
/// progress update while music plays, or the first of the timers `tick`
/// runs (a save, an eviction owed, the update check), each asked for as
/// a repaint the shell honours. Nothing due means no wake at all; a
/// timer that could not start is tried again in 4 s, never in a spin.
#[test]
fn the_tray_sleeps_until_its_next_timer() {
    use fastframe_shell::Headless;
    let mut app = headless_app();
    app.settings.check_for_updates = false;
    app.settings_dirty = false;
    app.session_dirty = false;
    app.eviction_owed = false;
    assert_eq!(app.next_pass(), None, "nothing due: no wake at all");
    assert_eq!(app.headless_wait(), Headless::Wait);
    let near = |app: &App, want: Duration| {
        let pass = app.next_pass().expect("a pass is due");
        assert!(
            pass <= want + PASS_SLACK && pass + Duration::from_millis(500) >= want,
            "{pass:?} for {want:?}"
        );
    };
    app.settings_dirty = true;
    app.last_settings_save = Instant::now();
    near(&app, SAVE_SETTLE);
    app.settings_dirty = false;
    app.session_dirty = true;
    app.last_session_save = Instant::now();
    near(&app, SAVE_SETTLE);
    app.session_dirty = false;
    app.eviction_owed = true;
    app.last_eviction = Instant::now();
    near(&app, EVICT_EVERY);
    app.eviction_owed = false;
    app.settings.check_for_updates = true;
    app.last_update_check = None;
    near(&app, OVERDUE_RETRY);
    app.update_checking = true;
    assert_eq!(app.next_pass(), None, "a check on its way wakes the app");
    app.update_checking = false;
    app.settings.check_for_updates = false;

    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    assert_eq!(app.next_pass(), Some(Duration::from_millis(250)));
    assert_eq!(app.headless_wait(), Headless::Wait);
}

/// A headless tick asks the shell for its next pass as a repaint, the
/// way the shell reads it: a pending save is due in about two seconds,
/// not at the shell's 30 second cap.
#[test]
fn a_headless_tick_asks_for_its_next_timer() {
    use fastframe_shell::{Headless, Resident};
    let mut app = headless_app();
    let ctx = egui::Context::default();
    Resident::window_gone(&mut app);
    app.settings.check_for_updates = false;
    app.settings_dirty = true;
    app.last_settings_save = Instant::now();
    // The first ticks settle what a new context asks for once.
    let mut repaint = Duration::ZERO;
    for _ in 0..3 {
        ctx.begin_pass(egui::RawInput::default());
        assert_eq!(app.headless_frame(&ctx), Headless::Wait);
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
        repaint = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |viewport| viewport.repaint_delay);
    }
    assert!(
        repaint <= SAVE_SETTLE + PASS_SLACK && repaint > Duration::from_secs(1),
        "{repaint:?}"
    );
}

/// On a metered connection no cover is fetched ahead of a list: the
/// covers on screen are not even looked at.
#[test]
fn a_metered_connection_fetches_no_covers_ahead() {
    let app = headless_app();
    let ctx = egui::Context::default();
    let warm = |metered: bool| {
        change_power(&app, |conditions| conditions.metered = metered);
        let asked = std::cell::Cell::new(0);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                crate::ui::widgets::warm_card_covers(ui, &app, 40, 180.0, |index| {
                    asked.set(asked.get() + 1);
                    Some(format!("https://i.scdn.co/image/ahead{index}"))
                });
            },
        );
        output.textures_delta.clear();
        asked.get()
    };
    assert_eq!(warm(true), 0, "a metered connection waits");
    assert!(warm(false) > 0, "the covers on screen are looked at");
}

#[test]
fn two_toggle_play_actions_in_one_batch_return_to_playing() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        title: "A".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.refresh_frame_now();
    assert!(app.now_playing().expect("playing").playing);
    app.actions.push(Action::TogglePlay);
    app.actions.push(Action::TogglePlay);
    app.apply_actions(&ctx);
    assert!(
        app.now_playing().expect("playing").playing,
        "the second toggle must see the first pause, not the drawing snapshot"
    );
}

#[test]
fn a_frame_snapshot_does_not_freeze_local_after_remote_handoff() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:local".into(),
        title: "Local".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.refresh_frame_now();
    assert_eq!(app.now_playing().expect("local").uri, "spotify:track:local");
    app.local.track = None;
    app.local.playback = Playback::Stopped;
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            is_playing: true,
            item: Some(PlayableItem::Track(Track {
                id: Some("remote".into()),
                uri: "spotify:track:remote".into(),
                name: "Remote".into(),
                ..Track::default()
            })),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    assert_eq!(
        app.now_playing().expect("stale snapshot").uri,
        "spotify:track:local"
    );
    app.refresh_frame_now();
    assert_eq!(
        app.now_playing().expect("handoff").uri,
        "spotify:track:remote"
    );
}

/// Every skip and end-of-track advance loads the next track while the
/// previous one still shows as playing. The engine's loading report must
/// turn the transport's spinner on without disturbing that playing face,
/// and the track that starts must turn it off again.
#[test]
fn a_load_reported_mid_song_shows_the_button_spinner() {
    let mut app = headless_app();
    app.remote = None;
    app.selected_device = None;
    app.local = LocalState {
        connected: true,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:a".into(),
            title: "A".into(),
            duration_ms: 100_000,
            ..Default::default()
        }),
        playback: Playback::Playing,
        position_ms: 30_000,
        ..Default::default()
    };

    let mut loading = app.local.clone();
    loading.loading = true;
    app.handle_local(loading);
    app.refresh_frame_now();
    let now = app.now_playing().unwrap();
    assert!(now.playing, "the transport keeps its playing face");
    assert!(now.loading, "the disc follows the engine's load");

    let mut started = app.local.clone();
    started.loading = false;
    started.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:b".into(),
        title: "B".into(),
        duration_ms: 100_000,
        ..Default::default()
    });
    started.track_sequence += 1;
    app.handle_local(started);
    app.refresh_frame_now();
    assert!(!app.now_playing().unwrap().loading);
    app.backend.shutdown();
}

/// The system's word on reaching the internet (fastframe-power, on
/// macOS) goes to the backend once per change, and not at all where the
/// app does not follow it.
#[test]
fn the_internet_coming_and_going_reaches_the_backend_once_per_change() {
    use crate::power::{Conditions, Power};
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.power = Power::fixed(Conditions::default());
    app.follows_reachability = true;
    app.sync_power(&ctx);
    assert!(app.backend.take_network_statuses().is_empty(), "online");

    let offline = Conditions {
        online: false,
        ..Conditions::default()
    };
    app.power.set_conditions(offline);
    app.sync_power(&ctx);
    app.sync_power(&ctx);
    assert_eq!(app.backend.take_network_statuses(), [false]);
    app.power.set_conditions(Conditions::default());
    app.sync_power(&ctx);
    assert_eq!(app.backend.take_network_statuses(), [true]);

    app.follows_reachability = false;
    app.power.set_conditions(offline);
    app.sync_power(&ctx);
    assert!(app.backend.take_network_statuses().is_empty());
}

/// #789: one App Nap activity is held while local playback plays, and
/// let go once it pauses. #962: the computer is kept awake for as long,
/// with no setting; the test's fixed Power keeps the hold inert.
#[test]
fn local_playback_holds_one_activity_while_it_plays() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.sync_power(&ctx);
    assert!(app.playback_activity.is_none());
    assert!(app.keep_awake.is_none());
    app.local.connected = true;
    app.local.playback = Playback::Playing;
    app.sync_power(&ctx);
    assert!(app.playback_activity.is_some());
    assert!(app.keep_awake.is_some());
    assert!(
        !app.keep_awake.as_ref().is_some_and(|awake| awake.is_held()),
        "tests never keep the real computer awake"
    );
    app.sync_power(&ctx);
    assert!(app.playback_activity.is_some(), "the same one, kept");
    app.local.playback = Playback::Paused;
    app.sync_power(&ctx);
    assert!(app.playback_activity.is_none());
    assert!(app.keep_awake.is_none(), "a paused computer may sleep");
}
