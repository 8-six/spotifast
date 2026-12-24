use super::*;
use crate::app::testing::*;

/// Q in lyrics fullscreen flips the queue column without leaving
/// the view, and entering fullscreen preserves an open queue.
#[test]
fn queue_toggle_in_fullscreen_keeps_the_view() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.lyrics_fullscreen = Some(false);
    app.apply(Action::ToggleQueuePanel, &ctx);
    assert!(app.lyrics_fullscreen.is_some(), "Q stays in fullscreen");
    assert!(app.show_queue_panel, "Q opens the queue column");
    app.apply(Action::ToggleQueuePanel, &ctx);
    assert!(!app.show_queue_panel, "Q closes the queue column");
    assert!(
        app.lyrics_fullscreen.is_some(),
        "closing the column stays in fullscreen"
    );
    app.lyrics_fullscreen = None;
    app.show_queue_panel = true;
    app.apply(Action::SetLyricsFullscreen(true), &ctx);
    assert!(app.lyrics_fullscreen.is_some());
    assert!(
        app.show_queue_panel,
        "entering fullscreen keeps the open queue as its column"
    );
}

/// Narrowing the fullscreen queue column survives leaving fullscreen:
/// the returning side panel draws around the narrowed width instead
/// of writing its remembered width back over the setting.
#[test]
fn leaving_fullscreen_keeps_the_narrowed_queue_width() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let panel = |app: &mut App, ctx: &egui::Context| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| crate::ui::queue::side_panel(app, ui),
        );
        output.textures_delta.clear();
    };
    let stored_width = |ctx: &egui::Context| {
        egui::containers::panel::PanelState::load(ctx, crate::ui::root_panel_id("queue-panel"))
            .map(|state| state.outer_rect.width())
            .unwrap_or(0.0)
    };
    panel(&mut app, &ctx);
    assert!(
        (app.settings.queue_width - 360.0).abs() < 1.0,
        "the panel opens at the default width"
    );
    assert!(
        (stored_width(&ctx) - 360.0).abs() < 1.0,
        "the panel draws at the default width"
    );
    // A fullscreen drag narrows the shared width while the side panel
    // is hidden, so egui still remembers the old width here.
    app.settings.queue_width = 300.0;
    panel(&mut app, &ctx);
    assert!(
        (app.settings.queue_width - 300.0).abs() < 1.0,
        "the returning panel keeps the narrowed width"
    );
    assert!(
        (stored_width(&ctx) - 300.0).abs() < 1.0,
        "the returning panel draws at the narrowed width"
    );
    // Below the side panel minimum the panel still draws at its own
    // minimum, but the remembered width stays at the column floor, so
    // reopening fullscreen shows the narrowed column again.
    app.settings.queue_width = crate::ui::queue::FULLSCREEN_COLUMN_MIN;
    panel(&mut app, &ctx);
    assert!(
        (app.settings.queue_width - crate::ui::queue::FULLSCREEN_COLUMN_MIN).abs() < 1.0,
        "the returning panel keeps the floor width"
    );
    assert!(
        (stored_width(&ctx) - crate::theme::SIDE_PANEL_MIN_WIDTH).abs() < 1.0,
        "the panel draws at its own minimum"
    );
    app.backend.shutdown();
}

/// The optimistic preview keeps working for a local file whose queue
/// row is already cached: the row is the same song, so its album id
/// and artists stand in until the file's own tags load.
#[test]
fn a_matching_local_queue_row_still_lends_its_credits() {
    use crate::api::models::{Album, ArtistRef, Track};
    let mut app = headless_app();
    app.track_cache.insert(
        "180".into(),
        Track {
            id: Some("whatever".into()),
            uri: "spotify:local:Live Artist:Live Album:Live Title:180".into(),
            name: "Live Title".into(),
            artists: vec![ArtistRef {
                id: None,
                name: "Live Artist".into(),
                uri: None,
            }],
            album: Some(Album {
                id: "row-album".into(),
                ..Default::default()
            }),
            duration_ms: 180_000,
            ..Default::default()
        },
    );
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:local:Live Artist:Live Album:Live Title:180".into(),
        title: "Live Title".into(),
        artists: vec![ArtistRef {
            id: None,
            name: "Live Artist".into(),
            uri: None,
        }],
        album: "Live Album".into(),
        duration_ms: 180_000,
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    let now = app.now_playing_live().expect("the local song plays");
    assert_eq!(
        now.album_id,
        Some("row-album".to_string()),
        "the matching row's album stands in"
    );
    assert_eq!(now.artists[0].name, "Live Artist");
    app.backend.shutdown();
}

/// Pausing this computer's song cancels a play still waiting for the
/// engine, so the engine reconnecting cannot start it (#1324).
#[test]
fn pausing_a_local_song_cancels_a_queued_play() {
    let mut app = headless_app();
    app.local = LocalState {
        connected: true,
        playback: Playback::Playing,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:playing".into(),
            duration_ms: 200_000,
            ..Default::default()
        }),
        track_sequence: 1,
        ..Default::default()
    };
    app.queued_play = Some(PlayRequest::tracks(vec!["spotify:track:queued".into()]));
    app.set_play_pending(vec!["spotify:track:queued".into()]);
    assert_eq!(app.target(), Target::Local);

    app.toggle_play();

    assert!(
        app.queued_play.is_none(),
        "the pause cancels the queued play"
    );
    assert!(!app.play_pending("spotify:track:queued"));
    assert!(matches!(
        app.backend.take_player_commands().as_slice(),
        [PlayerCommand::Toggle]
    ));
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local".into(),
    });
    assert!(
        !app.backend
            .take_player_commands()
            .iter()
            .any(|command| matches!(command, PlayerCommand::Load(_))),
        "the engine coming up must not start the cancelled play"
    );
    app.backend.shutdown();
}

/// A cold-start pause cancels the restored track waiting for the engine,
/// instead of queueing the same resume again (#1324).
#[test]
fn a_cold_start_pause_cancels_the_queued_restored_track() {
    let mut app = headless_app();
    app.local_ready = false;
    app.local_playback = LocalPlayback::Connecting;
    app.resume_context = Some("spotify:playlist:old".into());
    app.resume_track = Some("spotify:track:restored".into());
    app.resume_position_ms = 19_566;
    app.track_cache.insert(
        "restored".into(),
        Track {
            id: Some("restored".into()),
            uri: "spotify:track:restored".into(),
            name: "Restored".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    assert!(!app.now_playing().is_some_and(|now| now.playing));

    app.toggle_play();

    assert!(
        app.queued_play.is_some(),
        "the initial Play waits for the engine"
    );
    assert!(
        app.assumed_context.is_some(),
        "the resume assumed a context"
    );
    assert!(app.resume_load.is_some(), "the resume remembers its place");
    assert!(app.now_playing().is_some_and(|now| now.playing));

    app.toggle_play();

    assert!(app.queued_play.is_none(), "the pause cancels the wait");
    assert!(app.queue_start_pending.is_none(), "no queue start remains");
    assert!(app.resume_load.is_none(), "no cancelled resume remains");
    assert!(
        app.assumed_context.is_none(),
        "the cancelled context expectation is gone"
    );
    assert!(app.intent_track.is_none(), "no cancelled preview remains");
    assert!(app.backend.take_player_commands().is_empty());
    app.backend.shutdown();
}

/// With the local engine ready but not connected, a pause cancels the
/// cold-start request instead of resuming it again (#1324).
#[test]
fn a_pause_with_an_inactive_local_engine_cancels_the_queued_resume() {
    let mut app = headless_app();
    app.resume_context = Some("spotify:playlist:old".into());
    app.resume_track = Some("spotify:track:restored".into());
    app.resume_position_ms = 19_566;
    app.track_cache.insert(
        "restored".into(),
        Track {
            id: Some("restored".into()),
            uri: "spotify:track:restored".into(),
            name: "Restored".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    assert_eq!(app.target(), Target::Local);
    assert!(!app.local.is_active());

    app.toggle_play();

    assert!(app.queued_play.is_some(), "the play waits for the engine");
    assert!(app.now_playing().is_some_and(|now| now.playing));

    app.toggle_play();

    assert!(app.queued_play.is_none(), "the pause cancels the wait");
    assert!(app.queue_start_pending.is_none());
    assert!(app.resume_load.is_none());
    assert!(app.assumed_context.is_none());
    assert!(app.intent_track.is_none());
    app.local.connected = true;
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local".into(),
    });
    assert!(
        !app.backend
            .take_player_commands()
            .iter()
            .any(|command| matches!(command, PlayerCommand::Load(_))),
        "the engine connecting later must not start the cancelled play"
    );
    app.backend.shutdown();
}

/// The saved queue is restored only with its remembered track.
#[test]
fn the_saved_queue_follows_the_resumed_song_only() {
    let mut app = headless_app();
    app.resume_track = Some("spotify:track:abc".into());
    app.resume_queue = vec!["spotify:track:q1".into(), "spotify:track:q2".into()];
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:other".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.on_now_playing_changed();
    assert!(
        app.resume_queue.is_empty(),
        "a fresh start lets the saved queue go"
    );
    assert!(app.session_dirty);
}

/// A saved queue that holds a local file restores it on the local
/// engine, since Spotify's queue refuses `spotify:local:` (#1002).
#[test]
fn a_saved_local_file_returns_to_the_engines_queue() {
    let local = "spotify:local:Artist:Album:Song:180";
    let mut app = headless_app();
    app.resume_track = Some("spotify:track:abc".into());
    app.resume_queue = vec!["spotify:track:q1".into(), local.into()];
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:abc".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.backend.take_player_commands();
    app.on_now_playing_changed();
    assert_eq!(app.manual_queue, ["spotify:track:q1", local]);
    assert_eq!(app.backend.take_queued_tracks(), [local]);
    let requests = app.backend.take_queue_requests();
    assert_eq!(requests.len(), 1);
    assert!(!format!("{requests:?}").contains("spotify:local:"));
}

/// Next moves the queue head to the playing row immediately.
#[test]
fn next_pops_the_queue_head_into_now_playing() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b", "spotify:track:c"]);
    app.apply(Action::Next, &ctx);
    let (current, next) = queue_uris(&app);
    assert_eq!(current.as_deref(), Some("spotify:track:b"));
    assert_eq!(next, vec!["spotify:track:c"]);
    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:b"),
        "the popped row is already the one the interface marks as playing"
    );
}

/// A queue restored at startup is useful to show, but it is not evidence
/// of what follows the player now and must not drive an optimistic skip.
#[test]
fn next_does_not_guess_from_an_unanchored_queue() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:honey".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = Loadable::Loaded(Queue {
        currently_playing: None,
        queue: vec![queued_song("spotify:track:stale")],
    });

    app.apply(Action::Next, &ctx);

    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:honey"),
        "an unanchored row is not presented as Next's destination"
    );
    assert!(app.intent_track.is_none());
    assert_eq!(
        queue_uris(&app).1,
        vec!["spotify:track:stale"],
        "the restored queue stays visible until the live queue arrives"
    );
}

/// The queue can still disagree with librespot after an anchored skip.
/// Once the engine reports the track that started, its report is final.
#[test]
fn an_engine_track_report_overrules_the_optimistic_queue_marker() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:honey".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:honey", &["spotify:track:guessed"]);

    app.apply(Action::Next, &ctx);
    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:guessed")
    );

    let mut reported = app.local.clone();
    reported.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:black-dove".into(),
        ..Default::default()
    });
    app.handle_local(reported);

    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:black-dove"),
        "the real engine track wins without waiting for a timeout"
    );
    assert!(app.intent_track.is_none());
}

/// A track is removed from Next up as soon as it starts.
#[test]
fn a_song_starting_consumes_its_queue_row() {
    let mut app = headless_app();
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b", "spotify:track:c"]);
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:b".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.on_now_playing_changed();
    let (current, next) = queue_uris(&app);
    assert_eq!(current.as_deref(), Some("spotify:track:b"));
    assert_eq!(next, vec!["spotify:track:c"]);
}

/// A stale queue response does not undo an optimistic skip.
#[test]
fn a_stale_queue_answer_does_not_undo_a_skip() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b", "spotify:track:c"]);
    app.apply(Action::Next, &ctx);

    let stale = Queue {
        currently_playing: Some(queued_song("spotify:track:a")),
        queue: vec![
            queued_song("spotify:track:b"),
            queued_song("spotify:track:c"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq: app.queue_seq,
        result: Ok(stale.clone()),
    });
    let (current, next) = queue_uris(&app);
    assert_eq!(
        current.as_deref(),
        Some("spotify:track:b"),
        "the pop stands"
    );
    assert_eq!(next, vec!["spotify:track:c"]);
    assert!(
        app.queue_recheck_at.is_some(),
        "the stale answer is asked again rather than believed"
    );

    // Accept Spotify's state after the retry limit.
    for _ in 0..QUEUE_STALE_RETRIES {
        app.handle_api(ApiResponse::Queue {
            seq: app.queue_seq,
            result: Ok(stale.clone()),
        });
    }
    let (current, _) = queue_uris(&app);
    assert_eq!(current.as_deref(), Some("spotify:track:a"));
}

/// Spotify pads a short queue by going round it again, even with Repeat
/// off, so a song started on its own, as a Recent row starts it, showed
/// ten times under Next up though it plays once. Only the padding goes:
/// a playlist's own later copy of the song, a copy queued by hand, and
/// a real loop with Repeat on stay.
#[test]
fn spotify_padding_a_short_queue_is_not_next_up() {
    fn answer(app: &mut App, next: &[&str]) -> Vec<String> {
        app.handle_api(ApiResponse::Queue {
            seq: app.queue_seq,
            result: Ok(Queue {
                currently_playing: Some(queued_song("spotify:track:a")),
                queue: next.iter().map(|uri| queued_song(uri)).collect(),
            }),
        });
        queue_uris(app).1
    }
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    let (a, b, c) = ("spotify:track:a", "spotify:track:b", "spotify:track:c");

    assert!(
        answer(&mut app, &[a; 10]).is_empty(),
        "a song started on its own plays once"
    );
    assert_eq!(
        answer(&mut app, &[b, a, b, a, b, a, b, a, b, a]),
        vec![b],
        "a list of two plays through once"
    );
    assert_eq!(
        answer(&mut app, &[b, a, c]),
        vec![b, a, c],
        "a playlist holding the song again"
    );
    assert_eq!(
        answer(&mut app, &[b, c, a]),
        vec![b, c, a],
        "one late copy may be the playlist's own"
    );

    app.manual_queue = vec![a.into()];
    assert_eq!(
        answer(&mut app, &[a; 10]),
        vec![a],
        "a copy queued by hand plays"
    );

    app.manual_queue.clear();
    app.queue_recheck_at = None;
    app.set_repeat(RepeatMode::Context);
    assert!(app.queue_recheck_at.is_some(), "Next up is fetched again");
    assert_eq!(
        answer(&mut app, &[a; 10]),
        vec![a; 10],
        "with Repeat on it does play again"
    );
}

/// A queue saved with Spotify's padding, as earlier versions saved it,
/// comes back without it.
#[test]
fn a_saved_queue_comes_back_without_spotifys_padding() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-queue-padding-test-{}",
        std::process::id()
    ));
    let dirs = || AppDirs {
        config: root.join("config"),
        state: root.join("state"),
        cache: root.join("cache"),
    };
    std::fs::create_dir_all(&dirs().state).unwrap();
    SessionState {
        last_track: Some("spotify:track:a".into()),
        last_queue_rows: vec![queued_song("spotify:track:a"); 10],
        repeat: "off".into(),
        ..SessionState::default()
    }
    .save(&dirs().session_file());
    let mut app = App::new(
        &Waker::default(),
        dirs(),
        Settings::default(),
        AppOptions {
            media_controls: false,
            restore_sign_in: false,
            tray: false,
            autostart: false,
        },
    );
    assert!(queue_uris(&app).1.is_empty());
    app.backend.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}

/// A pending addition is not restored after its track starts.
#[test]
fn a_played_pending_add_is_not_put_back() {
    let mut app = headless_app();
    app.pending_queue_adds = vec![PendingQueueAdd {
        item: queued_song("spotify:track:b"),
        at: Instant::now(),
        manual_index: 0,
        write: None,
    }];
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:b".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:b", &["spotify:track:c"]);
    app.reconcile_pending_queue();
    let (_, next) = queue_uris(&app);
    assert_eq!(next, vec!["spotify:track:c"], "no resurrected row on top");
    assert!(
        app.pending_queue_adds.is_empty(),
        "the add has been consumed"
    );
}

/// Playing a queue row consumes it and every row before it.
#[test]
fn a_chosen_queue_row_plays_at_once_and_takes_the_rows_above() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.manual_queue = vec!["spotify:track:b".into(), "spotify:track:c".into()];
    app.queue = loaded_queue(
        "spotify:track:a",
        &["spotify:track:b", "spotify:track:c", "spotify:track:d"],
    );
    app.apply(
        Action::PlayFromRow {
            context: RowContext::Queue,
            uri: "spotify:track:c".into(),
            index: 1,
        },
        &ctx,
    );
    let (current, next) = queue_uris(&app);
    assert_eq!(current.as_deref(), Some("spotify:track:c"));
    assert_eq!(
        next,
        vec!["spotify:track:d"],
        "the rows after the chosen one stay"
    );
    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:c"),
        "the chosen row is marked as playing at once"
    );
    assert!(
        app.manual_queue.is_empty(),
        "hand-queued songs consumed by the jump are let go"
    );
    assert!(app.play_pending("spotify:track:c"));
}

/// Every Next loads and starts the next song, so a skip per row played
/// each song in between. The engine drops the rows above the chosen
/// one from its own queue and skips once.
#[test]
fn a_chosen_queue_row_on_this_computer_starts_one_song_not_every_one_above_it() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue(
        "spotify:track:a",
        &["spotify:track:b", "spotify:track:c", "spotify:track:d"],
    );
    app.backend.take_player_commands();
    app.apply(
        Action::PlayFromRow {
            context: RowContext::Queue,
            uri: "spotify:track:d".into(),
            index: 2,
        },
        &ctx,
    );
    let commands = app.backend.take_player_commands();
    assert!(
        matches!(
            commands.as_slice(),
            [
                PlayerCommand::RemoveNextTrack { index: 0, uri: first },
                PlayerCommand::RemoveNextTrack { index: 0, uri: second },
                PlayerCommand::Next,
            ] if first == "spotify:track:b" && second == "spotify:track:c"
        ),
        "the rows above leave the queue, then one skip: {commands:?}"
    );
    app.backend.shutdown();
}

/// A queue that does not start at the playing song, such as the saved
/// rows restored at startup, is not the engine's queue: a click on it
/// fetches the live queue and sends the engine nothing.
#[test]
fn a_queue_click_on_rows_that_do_not_follow_the_playing_song_sends_nothing() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:x".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.auth = AuthStatus::Connected {
        username: "test".into(),
    };
    app.manual_queue = vec!["spotify:track:b".into()];
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b", "spotify:track:c"]);
    app.backend.take_player_commands();
    let seq = app.queue_seq;
    app.apply(
        Action::PlayFromRow {
            context: RowContext::Queue,
            uri: "spotify:track:c".into(),
            index: 1,
        },
        &ctx,
    );
    assert!(app.backend.take_player_commands().is_empty());
    // refresh_queue counts a request when it sends one.
    assert_eq!(app.queue_seq, seq + 1, "the live queue was asked for");
    assert_eq!(app.manual_queue, vec!["spotify:track:b".to_string()]);
    assert_eq!(queue_uris(&app).1.len(), 2, "no row was dropped");
    app.backend.shutdown();
}

/// The click names a song: when the rows have shifted under the
/// pointer, the song wins over the row number.
#[test]
fn a_clicked_queue_row_is_found_by_its_song_when_rows_shifted() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b", "spotify:track:c"]);
    app.apply(
        Action::PlayFromRow {
            context: RowContext::Queue,
            uri: "spotify:track:c".into(),
            index: 0,
        },
        &ctx,
    );
    let (current, next) = queue_uris(&app);
    assert_eq!(current.as_deref(), Some("spotify:track:c"));
    assert!(
        next.is_empty(),
        "the row above the chosen song went with it"
    );
}

/// Clear queue removes manual rows and preserves matching context rows.
#[test]
fn clear_queue_takes_the_hand_queued_rows_and_keeps_the_context() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.manual_queue = vec!["spotify:track:b".into(), "spotify:track:c".into()];
    app.queue = loaded_queue(
        "spotify:track:a",
        &[
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:c",
            "spotify:track:d",
        ],
    );
    assert!(app.can_clear_queue());
    app.apply(Action::ClearQueue, &ctx);
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec!["spotify:track:c", "spotify:track:d"],
        "one queued c goes, the context's own c stays"
    );
    assert!(app.manual_queue.is_empty());
    assert!(
        app.queue_recheck_at.is_some(),
        "a fetch follows to sweep rows queued from other devices"
    );
}

/// Rule: clearing takes back the rows Add to queue added, and the
/// context's own copy of the same song is not one of them, however
/// recently the song was queued.
#[test]
fn clearing_a_just_queued_song_leaves_the_contexts_copy_of_it() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    // What is playing comes to b on its own later on.
    app.queue = loaded_queue(
        "spotify:track:a",
        &[
            "spotify:track:ctx1",
            "spotify:track:b",
            "spotify:track:ctx2",
        ],
    );
    app.apply(
        Action::AddToQueue {
            uri: "spotify:track:b".into(),
            label: "b".into(),
        },
        &ctx,
    );
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec![
            "spotify:track:b",
            "spotify:track:ctx1",
            "spotify:track:b",
            "spotify:track:ctx2",
        ],
        "one row queued on top, the context's own b still below"
    );
    assert!(app.can_clear_queue());
    app.apply(Action::ClearQueue, &ctx);
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec![
            "spotify:track:ctx1",
            "spotify:track:b",
            "spotify:track:ctx2",
        ],
        "the queued b goes and the context keeps the b it was going to play"
    );
}

/// Add to queue inserts after manual queue rows and before context rows.
#[test]
fn add_to_queue_appends_after_the_songs_already_queued() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue(
        "spotify:track:a",
        &["spotify:track:ctx1", "spotify:track:ctx2"],
    );
    app.apply(
        Action::AddToQueue {
            uri: "spotify:track:b".into(),
            label: "b".into(),
        },
        &ctx,
    );
    app.apply(
        Action::AddToQueue {
            uri: "spotify:track:c".into(),
            label: "c".into(),
        },
        &ctx,
    );
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec![
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:ctx1",
            "spotify:track:ctx2",
        ],
        "queued songs keep their order and stay ahead of the context"
    );
    assert_eq!(
        app.toasts.last().map(|toast| toast.message.as_str()),
        Some("c added to queue")
    );
}

fn album_queue_track(id: &str) -> Track {
    Track {
        uri: format!("spotify:track:{id}"),
        name: id.to_string(),
        ..Default::default()
    }
}

#[test]
fn starting_a_queued_album_preserves_its_manual_copies_and_clear_button() {
    let ctx = egui::Context::default();
    for advance in ["clear", "next", "natural"] {
        let mut app = headless_app();
        app.local.connected = true;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:old".into(),
            ..Default::default()
        });
        app.local.playback = Playback::Playing;
        app.queue = loaded_queue("spotify:track:old", &["spotify:track:old-next"]);
        app.on_now_playing_changed();
        app.album_pages.insert(
            "album".into(),
            AlbumPage {
                tracks: PagedList {
                    items: ["intro", "second", "third"]
                        .into_iter()
                        .map(album_queue_track)
                        .collect(),
                    loaded_once: true,
                    next_offset: None,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        app.apply(
            Action::AddToQueue {
                uri: "spotify:album:album".into(),
                label: "Album".into(),
            },
            &ctx,
        );
        app.add_to_queue("spotify:track:extra".into(), "Extra".into());
        let manual = app.manual_queue.clone();
        assert_eq!(manual.len(), 4);
        app.apply(
            Action::PlayContext {
                uri: "spotify:album:album".into(),
                offset_uri: None,
                offset_index: None,
            },
            &ctx,
        );
        let mut started = app.local.clone();
        started.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:intro".into(),
            ..Default::default()
        });
        started.track_sequence += 1;
        app.handle_local(started);
        assert_eq!(
            app.manual_queue, manual,
            "the album start is not a queued play"
        );

        let next = [
            "spotify:track:intro",
            "spotify:track:second",
            "spotify:track:third",
            "spotify:track:extra",
            "spotify:track:second",
            "spotify:track:third",
        ];
        let Loadable::Loaded(fetched) = loaded_queue("spotify:track:intro", &next) else {
            unreachable!();
        };
        app.handle_api(ApiResponse::Queue {
            seq: app.queue_seq,
            result: Ok(fetched),
        });
        assert_eq!(queue_uris(&app).1, next);
        assert_eq!(app.queued_rows_len(), 4);
        assert!(app.can_clear_queue());

        // Restarting the same album also keeps its separate queued copy.
        app.apply(
            Action::PlayContext {
                uri: "spotify:album:album".into(),
                offset_uri: None,
                offset_index: None,
            },
            &ctx,
        );
        let mut restarted = app.local.clone();
        restarted.track_sequence += 1;
        app.handle_local(restarted);
        assert_eq!(app.manual_queue, manual);
        assert_eq!(queue_uris(&app).1, next);

        if advance != "clear" {
            if advance == "next" {
                app.apply(Action::Next, &ctx);
                assert_eq!(app.queued_rows_len(), 3);
            }
            // The queued intro has the same URI and metadata as the album's
            // intro. Both Next and natural completion consume it once.
            let mut queued_intro = app.local.clone();
            queued_intro.track_sequence += 1;
            app.handle_local(queued_intro);
            assert_eq!(app.manual_queue, manual[1..]);
            assert_eq!(queue_uris(&app).1, next[1..]);
            assert_eq!(app.queued_rows_len(), 3);
            assert!(app.can_clear_queue());
        }

        app.apply(Action::ClearQueue, &ctx);
        assert_eq!(queue_uris(&app).1, next[4..]);
        assert!(!app.can_clear_queue());
        app.backend.shutdown();
    }
}

#[test]
fn replaying_a_song_only_consumes_a_queue_copy_when_the_queue_advances() {
    let ctx = egui::Context::default();
    for repeat in [RepeatMode::Off, RepeatMode::Track] {
        let mut app = headless_app();
        app.local = LocalState {
            connected: true,
            playback: Playback::Playing,
            repeat,
            track: Some(crate::player::LocalTrack {
                uri: "spotify:track:a".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        app.on_now_playing_changed();
        app.manual_queue = vec!["spotify:track:b".into(), "spotify:track:b".into()];
        app.queue = loaded_queue(
            "spotify:track:a",
            &[
                "spotify:track:b",
                "spotify:track:b",
                "spotify:track:context",
            ],
        );
        app.apply(Action::Next, &ctx);
        let mut started = app.local.clone();
        started.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:b".into(),
            ..Default::default()
        });
        started.track_sequence += 1;
        app.handle_local(started);
        assert_eq!(app.manual_queue, ["spotify:track:b"]);
        assert_eq!(app.queued_rows_len(), 1);
        // Next ended Repeat One (#1022); the listener turns it back on
        // for the new song.
        app.apply(Action::SetRepeat(repeat), &ctx);

        let mut again = app.local.clone();
        again.track_sequence += 1;
        app.handle_local(again);
        if repeat == RepeatMode::Track {
            assert_eq!(app.manual_queue, ["spotify:track:b"]);
            assert_eq!(
                app.queued_rows_len(),
                1,
                "repeat does not advance the queue"
            );
            app.apply(Action::Next, &ctx);
            let mut skipped = app.local.clone();
            skipped.track_sequence += 1;
            app.handle_local(skipped);
        }
        assert!(app.manual_queue.is_empty());
        assert_eq!(queue_uris(&app).1, ["spotify:track:context"]);
        app.backend.shutdown();
    }
}

#[test]
fn queue_album_uses_every_cached_song_in_order_and_preserves_duplicates() {
    for local in [false, true] {
        let mut app = test_app(if local {
            "album-queue-local"
        } else {
            "album-queue-remote"
        });
        app.local_ready = local;
        app.local.playback = Playback::Playing;
        app.local.connected = local;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:current".into(),
            ..Default::default()
        });
        app.queue = loaded_queue(
            "spotify:track:current",
            &["spotify:track:manual", "spotify:track:context"],
        );
        app.manual_queue.push("spotify:track:manual".into());
        let mut tracks: Vec<_> = (0..120)
            .map(|n| album_queue_track(&format!("song{n}")))
            .collect();
        tracks.push(album_queue_track("song0"));
        let expected: Vec<_> = tracks.iter().map(|track| track.uri.clone()).collect();
        tracks.push(Track {
            is_playable: Some(false),
            ..album_queue_track("unavailable")
        });
        tracks.push(Track::default());
        tracks.push(Track {
            is_local: true,
            ..album_queue_track("local")
        });
        app.album_pages.insert(
            "album".into(),
            AlbumPage {
                tracks: PagedList {
                    items: tracks,
                    loaded_once: true,
                    next_offset: None,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let action = Action::AddToQueue {
            uri: "spotify:album:album".into(),
            label: "Album".into(),
        };
        app.apply(action.clone(), &egui::Context::default());
        app.apply(action, &egui::Context::default());
        let (_, queued) = queue_uris(&app);
        assert_eq!(queued[0], "spotify:track:manual");
        assert_eq!(queued[1..queued.len() - 1], expected);
        assert_eq!(queued.last().unwrap(), "spotify:track:context");
        if local {
            assert_eq!(app.backend.take_queued_tracks(), expected);
            assert!(app.backend.take_queue_requests().is_empty());
        } else {
            let requests = app.backend.take_queue_requests();
            assert_eq!(requests.len(), 1);
            assert!(
                matches!(&requests[0], ApiRequest::AddManyToQueue { uris, .. } if uris == &expected)
            );
        }
        assert!(app.pending_album_queues.is_empty());
        app.add_to_queue("spotify:track:after".into(), "After".into());
        let (_, queued) = queue_uris(&app);
        assert_eq!(
            queued[queued.len() - 2],
            "spotify:track:after",
            "a later song stays after an album longer than 100 tracks"
        );
        app.backend.shutdown();
    }
}

#[test]
fn queue_album_fetches_all_pages_before_appending_and_ignores_old_pages() {
    let mut app = test_app("album-queue-pages");
    app.queue = loaded_queue("spotify:track:current", &["spotify:track:context"]);
    app.add_to_queue("spotify:album:album".into(), "Album".into());
    let request = app.album_queue_serial;
    let requests = app.backend.take_queue_requests();
    assert!(matches!(
        &requests[..],
        [ApiRequest::AlbumQueueTracks { offset: 0, .. }]
    ));
    let page = crate::api::models::Page {
        items: vec![album_queue_track("one"), album_queue_track("two")],
        offset: 0,
        limit: 2,
        total: 3,
        next: Some("next".into()),
    };
    app.handle_api(ApiResponse::AlbumQueueTracks {
        request,
        offset: 0,
        result: Ok(page.clone()),
    });
    assert_eq!(queue_uris(&app).1, ["spotify:track:context"]);
    let requests = app.backend.take_queue_requests();
    assert!(matches!(
        &requests[..],
        [ApiRequest::AlbumQueueTracks { offset: 2, .. }]
    ));
    app.handle_api(ApiResponse::AlbumQueueTracks {
        request,
        offset: 0,
        result: Ok(page),
    });
    assert!(app.backend.take_queue_requests().is_empty());
    app.handle_api(ApiResponse::AlbumQueueTracks {
        request,
        offset: 2,
        result: Ok(crate::api::models::Page {
            items: vec![album_queue_track("one")],
            offset: 2,
            limit: 2,
            total: 3,
            next: None,
        }),
    });
    assert_eq!(
        queue_uris(&app).1,
        [
            "spotify:track:one",
            "spotify:track:two",
            "spotify:track:one",
            "spotify:track:context"
        ]
    );
    assert!(app.pending_album_queues.is_empty());
    app.backend.shutdown();
}

#[test]
fn remote_album_queue_keeps_its_rows_while_rate_limited_writes_are_pending() {
    let mut app = test_app("album-queue-stale");
    app.queue = loaded_queue("spotify:track:current", &["spotify:track:context"]);
    let old = app.queue.get().unwrap().clone();
    app.queue_album_tracks(
        vec![
            album_queue_track("a"),
            album_queue_track("b"),
            album_queue_track("a"),
        ],
        "Album".into(),
    );
    let request = app.album_queue_serial;
    for addition in &mut app.pending_queue_adds {
        addition.at = Instant::now() - Duration::from_secs(60);
    }
    app.expire_pending_queue_adds();
    assert_eq!(app.pending_queue_adds.len(), 3);
    for _ in 0..u16::from(u8::MAX) + 2 {
        app.handle_api(ApiResponse::Queue {
            seq: app.queue_seq,
            result: Ok(old.clone()),
        });
        assert_eq!(
            queue_uris(&app).1,
            [
                "spotify:track:a",
                "spotify:track:b",
                "spotify:track:a",
                "spotify:track:context"
            ]
        );
    }
    app.handle_api(ApiResponse::Queue {
        seq: app.queue_seq,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert_eq!(
        queue_uris(&app).1,
        [
            "spotify:track:a",
            "spotify:track:b",
            "spotify:track:a",
            "spotify:track:context"
        ]
    );
    app.handle_api(ApiResponse::QueueBatchAdded {
        request,
        added: 3,
        result: Ok(()),
    });
    assert!(app.pending_queue_batches.is_empty());
    assert!(
        app.pending_queue_adds
            .iter()
            .all(|addition| addition.at.elapsed() < Duration::from_secs(1))
    );
    app.backend.shutdown();
}

#[test]
fn rejected_queue_copies_leave_accepted_later_and_context_copies_intact() {
    let mut app = test_app("queue-partial-failure");
    app.queue = loaded_queue("spotify:track:current", &["spotify:track:a"]);
    app.queue_album_tracks(
        vec![
            album_queue_track("a"),
            album_queue_track("a"),
            album_queue_track("b"),
        ],
        "Album".into(),
    );
    let album = app.album_queue_serial;
    // Bypass click debounce: this is a separately selected occurrence.
    app.queue_one("spotify:track:a".into(), "Later A".into(), false);
    let later = app.album_queue_serial;
    app.handle_api(ApiResponse::QueueBatchAdded {
        request: album,
        added: 1,
        result: Err(crate::api::ApiError::Status {
            status: 403,
            message: "Rejected".into(),
        }),
    });
    assert_eq!(app.manual_queue, ["spotify:track:a", "spotify:track:a"]);
    assert_eq!(
        queue_uris(&app).1,
        ["spotify:track:a", "spotify:track:a", "spotify:track:a"]
    );
    assert_eq!(app.pending_queue_adds.len(), 2);
    assert_eq!(app.pending_queue_adds[1].manual_index, 1);
    assert_eq!(app.pending_queue_adds[1].write, Some((later, 0)));
    app.handle_api(ApiResponse::QueueBatchAdded {
        request: later,
        added: 0,
        result: Err(crate::api::ApiError::QuotaExhausted),
    });
    assert_eq!(app.manual_queue, ["spotify:track:a"]);
    assert_eq!(queue_uris(&app).1, ["spotify:track:a", "spotify:track:a"]);
    app.backend.shutdown();
}

#[test]
fn pending_single_keeps_its_name_and_duration_during_and_after_a_cooldown() {
    let mut app = test_app("queue-single-cooldown");
    app.queue = loaded_queue("spotify:track:current", &["spotify:track:context"]);
    let old = app.queue.get().unwrap().clone();
    let track = Track {
        duration_ms: 215_000,
        ..album_queue_track("single")
    };
    app.album_pages.insert(
        "album".into(),
        AlbumPage {
            tracks: PagedList {
                items: vec![track.clone()],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.add_to_queue(track.uri.clone(), track.name.clone());
    let request = app.album_queue_serial;
    app.album_pages.clear();
    app.track_cache.clear();
    app.pending_queue_adds[0].at = Instant::now() - Duration::from_secs(90);
    app.handle_api(ApiResponse::Queue {
        seq: app.queue_seq,
        result: Ok(old.clone()),
    });
    let row = &app.queue.get().unwrap().queue[0];
    assert_eq!(row.name(), track.name);
    assert_eq!(row.duration_ms(), track.duration_ms);
    app.handle_api(ApiResponse::QueueBatchAdded {
        request,
        added: 1,
        result: Ok(()),
    });
    app.handle_api(ApiResponse::Queue {
        seq: app.queue_seq,
        result: Ok(old),
    });
    let row = &app.queue.get().unwrap().queue[0];
    assert_eq!(row.uri(), track.uri);
    assert_eq!(row.name(), track.name);
    assert_eq!(row.duration_ms(), track.duration_ms);
    app.backend.shutdown();
}

#[test]
fn pending_album_queue_cannot_survive_clear_sign_out_or_device_change() {
    for cancel in ["clear", "sign-out", "device", "failure"] {
        let mut app = test_app(&format!("album-queue-cancel-{cancel}"));
        app.local_ready = true;
        app.queue = loaded_queue("spotify:track:current", &["spotify:track:context"]);
        app.add_to_queue("spotify:album:album".into(), "Album".into());
        let request = app.album_queue_serial;
        app.backend.take_queue_requests();
        match cancel {
            "clear" => app.clear_queue(),
            "sign-out" => app.reset_data(),
            "device" => app.selected_device = Some("phone".into()),
            "failure" => app.handle_api(ApiResponse::AlbumQueueTracks {
                request,
                offset: 0,
                result: Err(crate::api::ApiError::RateLimited),
            }),
            _ => unreachable!(),
        }
        app.handle_api(ApiResponse::AlbumQueueTracks {
            request,
            offset: 0,
            result: Ok(crate::api::models::Page {
                items: vec![album_queue_track("late")],
                ..Default::default()
            }),
        });
        assert!(app.manual_queue.is_empty());
        assert!(app.pending_album_queues.is_empty());
        assert!(app.backend.take_queue_requests().is_empty());
        assert!(app.backend.take_queued_tracks().is_empty());
        app.backend.shutdown();
    }
}

/// Separate requests may queue duplicates; duplicate click events do not.
#[test]
fn asking_play_next_twice_queues_two_rows() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:ctx1"]);
    let add = Action::AddToQueue {
        uri: "spotify:track:b".into(),
        label: "b".into(),
    };
    app.apply(add.clone(), &ctx);
    app.apply(add.clone(), &ctx);
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec!["spotify:track:b", "spotify:track:ctx1"],
        "the double-click's second click is not a second wish"
    );
    // Simulate a later request.
    for addition in &mut app.pending_queue_adds {
        addition.at = Instant::now() - QUEUE_ADD_DEBOUNCE;
    }
    app.apply(add, &ctx);
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec!["spotify:track:b", "spotify:track:b", "spotify:track:ctx1"],
        "two asks are two rows, one after the other"
    );
}

/// A playlist can hold the same song twice. Picking both rows and
/// choosing Add to queue is one ask for each row, so the song is queued
/// twice, as the notification says.
#[test]
fn a_song_picked_twice_is_queued_twice() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:ctx1"]);
    let add = Action::QueueMany {
        songs: vec![
            ("spotify:track:b".into(), "b".into()),
            ("spotify:track:c".into(), "c".into()),
            ("spotify:track:b".into(), "b".into()),
        ],
    };
    app.apply(add.clone(), &ctx);
    // The same click arriving twice is still one ask.
    let toasts = app.toasts.len();
    app.apply(add.clone(), &ctx);
    assert_eq!(app.toasts.len(), toasts, "no second addition to announce");
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec![
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:b",
            "spotify:track:ctx1",
        ],
        "every picked row is queued, in order"
    );
    assert_eq!(
        app.manual_queue,
        vec!["spotify:track:b", "spotify:track:c", "spotify:track:b"]
    );
    assert_eq!(
        app.toasts.last().map(|toast| toast.message.as_str()),
        Some("3 songs added to queue")
    );
    // A later request is separate and must preserve its duplicates too.
    for addition in &mut app.pending_queue_adds {
        addition.at = Instant::now() - QUEUE_ADD_DEBOUNCE;
    }
    app.apply(add, &ctx);
    assert_eq!(
        queue_uris(&app).1,
        [
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:b",
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:b",
            "spotify:track:ctx1"
        ]
    );
}

#[test]
fn a_queue_batch_reports_only_rows_it_added() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:ctx1"]);
    app.apply(
        Action::AddToQueue {
            uri: "spotify:track:b".into(),
            label: "b".into(),
        },
        &ctx,
    );
    app.apply(
        Action::QueueMany {
            songs: vec![
                ("spotify:track:b".into(), "b".into()),
                ("spotify:track:c".into(), "c".into()),
                ("spotify:track:c".into(), "c".into()),
            ],
        },
        &ctx,
    );
    assert_eq!(
        queue_uris(&app).1,
        [
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:c",
            "spotify:track:ctx1"
        ]
    );
    assert_eq!(app.toasts.last().unwrap().message, "2 songs added to queue");
    let toasts = app.toasts.len();
    app.apply(Action::QueueMany { songs: vec![] }, &ctx);
    assert_eq!(app.toasts.len(), toasts, "an empty batch adds nothing");
}

/// A response superseded by a newer request is ignored.
#[test]
fn an_overtaken_queue_answer_is_dropped_unread() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b"]);
    app.queue_seq = 2;
    let old_story = Queue {
        currently_playing: Some(queued_song("spotify:track:a")),
        queue: Vec::new(),
    };
    app.handle_api(ApiResponse::Queue {
        seq: 1,
        result: Ok(old_story),
    });
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec!["spotify:track:b"],
        "the overtaken answer changed nothing"
    );
    let current_story = Queue {
        currently_playing: Some(queued_song("spotify:track:a")),
        queue: vec![
            queued_song("spotify:track:b"),
            queued_song("spotify:track:c"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq: 2,
        result: Ok(current_story),
    });
    let (_, next) = queue_uris(&app);
    assert_eq!(next, vec!["spotify:track:b", "spotify:track:c"]);
}

/// Rule: a row you queued is put back until Spotify confirms it, in
/// its place after the queued section, not on top of it.
#[test]
fn a_missing_queued_row_returns_to_its_place() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.manual_queue = vec!["spotify:track:b".into(), "spotify:track:c".into()];
    app.pending_queue_adds = vec![PendingQueueAdd {
        item: queued_song("spotify:track:c"),
        at: Instant::now(),
        manual_index: 1,
        write: None,
    }];
    // Spotify's answer knows b already but not c yet.
    app.queue = loaded_queue(
        "spotify:track:a",
        &["spotify:track:b", "spotify:track:ctx1"],
    );
    app.reconcile_pending_queue();
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec!["spotify:track:b", "spotify:track:c", "spotify:track:ctx1"],
        "the missing row comes back after the queued section"
    );
}

/// The view splits the queue where the user's own songs end; rows
/// queued elsewhere or belonging to the context stay below the line.
#[test]
fn the_queued_section_covers_only_the_users_own_rows() {
    let mut app = headless_app();
    app.manual_queue = vec!["spotify:track:b".into(), "spotify:track:c".into()];
    app.queue = loaded_queue(
        "spotify:track:a",
        &[
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:ctx1",
            "spotify:track:c",
        ],
    );
    assert_eq!(
        app.queued_rows_len(),
        2,
        "the context's own copy of c does not count as queued"
    );
    app.manual_queue.clear();
    assert_eq!(app.queued_rows_len(), 0);
}

/// Toggling shuffle for local playback rechecks the queue, reveals the
/// new playback order without losing hand-queued songs, and ignores an
/// old response from before the toggle.
#[test]
fn shuffling_local_playback_updates_queue_and_keeps_user_songs() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:playing".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.manual_queue = vec!["spotify:track:manual1".into()];
    app.queue = loaded_queue(
        "spotify:track:playing",
        &[
            "spotify:track:manual1",
            "spotify:track:ctx1",
            "spotify:track:ctx2",
            "spotify:track:ctx3",
        ],
    );
    assert_eq!(app.queued_rows_len(), 1);

    // Toggle shuffle on local player.
    app.set_shuffle(true);
    assert!(
        app.queue_recheck_at.is_some(),
        "toggling shuffle schedules a queue recheck"
    );

    // Start the queue refresh with a new sequence number.
    app.refresh_queue(true);
    let seq = app.queue_seq;

    // A response from before the shuffle command is dropped unread.
    let old_response = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![
            queued_song("spotify:track:manual1"),
            queued_song("spotify:track:ctx1"),
            queued_song("spotify:track:ctx2"),
            queued_song("spotify:track:ctx3"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq: seq - 1,
        result: Ok(old_response),
    });
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec![
            "spotify:track:manual1",
            "spotify:track:ctx1",
            "spotify:track:ctx2",
            "spotify:track:ctx3",
        ],
        "the superseded pre-shuffle response is dropped unread"
    );

    // When the fresh response arrives, the context rows reflect the new shuffle
    // order while manually queued rows stay on top.
    let shuffled_response = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![
            queued_song("spotify:track:manual1"),
            queued_song("spotify:track:ctx3"),
            queued_song("spotify:track:ctx1"),
            queued_song("spotify:track:ctx2"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq,
        result: Ok(shuffled_response),
    });

    let (current, next) = queue_uris(&app);
    assert_eq!(current.as_deref(), Some("spotify:track:playing"));
    assert_eq!(
        next,
        vec![
            "spotify:track:manual1",
            "spotify:track:ctx3",
            "spotify:track:ctx1",
            "spotify:track:ctx2",
        ],
        "the user's song stays on top and the shuffled context order is shown"
    );
    assert_eq!(
        app.queued_rows_len(),
        1,
        "the user's queued section is preserved"
    );
}

/// Toggling shuffle for remote playback rechecks the queue on confirmation,
/// adopts the new shuffle order while keeping hand-queued songs, and drops
/// an overtaken response.
#[test]
fn shuffling_remote_playback_updates_queue_and_keeps_user_songs() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local_ready = false;
    app.selected_device = Some("speaker".into());
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(crate::api::models::Device {
                id: Some("speaker".into()),
                name: "Speaker".into(),
                is_active: true,
                ..Default::default()
            }),
            item: Some(crate::api::models::PlayableItem::Track(
                crate::api::models::Track {
                    uri: "spotify:track:playing".into(),
                    ..Default::default()
                },
            )),
            is_playing: true,
            shuffle_state: false,
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.manual_queue = vec!["spotify:track:manual1".into()];
    app.queue = loaded_queue(
        "spotify:track:playing",
        &[
            "spotify:track:manual1",
            "spotify:track:ctx1",
            "spotify:track:ctx2",
        ],
    );
    assert_eq!(app.queued_rows_len(), 1);

    // Turn on shuffle on the remote target.
    app.set_shuffle(true);
    assert!(app.queue_recheck_at.is_some());

    // Spotify confirms the remote shuffle action.
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Shuffle,
        result: Ok(()),
    });
    assert!(
        app.queue_recheck_at.is_some(),
        "confirmed remote shuffle rechecks the queue"
    );

    // Fetch the queue with a new sequence number.
    app.refresh_queue(true);
    let seq = app.queue_seq;

    // An older response is ignored.
    let stale = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![
            queued_song("spotify:track:manual1"),
            queued_song("spotify:track:ctx1"),
            queued_song("spotify:track:ctx2"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq: seq - 1,
        result: Ok(stale),
    });
    assert_eq!(
        queue_uris(&app).1,
        vec![
            "spotify:track:manual1",
            "spotify:track:ctx1",
            "spotify:track:ctx2",
        ]
    );

    // The confirming response shows the new shuffle order.
    let shuffled = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![
            queued_song("spotify:track:manual1"),
            queued_song("spotify:track:ctx2"),
            queued_song("spotify:track:ctx1"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq,
        result: Ok(shuffled),
    });

    let (current, next) = queue_uris(&app);
    assert_eq!(current.as_deref(), Some("spotify:track:playing"));
    assert_eq!(
        next,
        vec![
            "spotify:track:manual1",
            "spotify:track:ctx2",
            "spotify:track:ctx1",
        ],
        "remote shuffle preserves hand-queued songs and updates context rows"
    );
    assert_eq!(app.queued_rows_len(), 1);
}

/// A queue fetch already in flight before a local reorder must not be
/// allowed to land afterwards and undo it. Once resynced with the local
/// engine, a fresh fetch still reporting the pre-drag order is likewise
/// rejected as stale until it catches up.
#[test]
fn stale_queue_response_after_local_reorder_does_not_undo_it() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local_ready = true;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:playing".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.manual_queue = vec![
        "spotify:track:manual1".into(),
        "spotify:track:manual2".into(),
    ];
    app.queue = loaded_queue(
        "spotify:track:playing",
        &[
            "spotify:track:manual1",
            "spotify:track:manual2",
            "spotify:track:ctx1",
        ],
    );

    // A periodic refresh is already in flight before the drag lands.
    app.refresh_queue(true);
    let outstanding_seq = app.queue_seq;

    let ctx = egui::Context::default();
    app.apply(Action::MoveInQueue { from: 0, to: 2 }, &ctx);

    let reordered = vec![
        "spotify:track:manual2".to_string(),
        "spotify:track:manual1".to_string(),
        "spotify:track:ctx1".to_string(),
    ];
    assert_eq!(
        queue_uris(&app).1,
        reordered,
        "the reorder is applied optimistically"
    );

    // The request that was already outstanding lands after the move,
    // still reporting the pre-drag order. It must be superseded.
    let pre_drag_response = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![
            queued_song("spotify:track:manual1"),
            queued_song("spotify:track:manual2"),
            queued_song("spotify:track:ctx1"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq: outstanding_seq,
        result: Ok(pre_drag_response.clone()),
    });
    assert_eq!(
        queue_uris(&app).1,
        reordered,
        "a late pre-drag response must not undo the move"
    );

    // A fresh fetch, issued after the move, still reports the pre-drag
    // order because the local engine has not caught up to the resync
    // yet. It is rejected as stale rather than accepted.
    app.queue_recheck_at = None;
    app.refresh_queue(true);
    let seq = app.queue_seq;
    app.handle_api(ApiResponse::Queue {
        seq,
        result: Ok(pre_drag_response),
    });
    assert_eq!(
        queue_uris(&app).1,
        reordered,
        "a lagging fresh response must not undo the move either"
    );
    assert_eq!(app.queue_stale_retries, 1);
    assert!(app.queue_recheck_at.is_some());

    // Once the resync has landed, the confirmed order is accepted.
    let resynced_response = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![
            queued_song("spotify:track:manual2"),
            queued_song("spotify:track:manual1"),
            queued_song("spotify:track:ctx1"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq,
        result: Ok(resynced_response),
    });
    assert_eq!(app.queue_stale_retries, 0);
    assert!(app.queue_reorder_pending.is_none());
    assert_eq!(queue_uris(&app).1, reordered);
}

/// Moving a queued row must keep every pending addition pointing at its
/// own song, not whichever row now sits in its old `manual_queue` slot.
#[test]
fn moving_a_queued_row_keeps_pending_additions_on_their_own_song() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local_ready = true;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:playing".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.manual_queue = vec![
        "spotify:track:m0".into(),
        "spotify:track:m1".into(),
        "spotify:track:m2".into(),
    ];
    app.queue = loaded_queue(
        "spotify:track:playing",
        &["spotify:track:m0", "spotify:track:m1", "spotify:track:m2"],
    );
    app.pending_queue_adds = vec![
        PendingQueueAdd {
            item: queued_song("spotify:track:m0"),
            at: Instant::now(),
            manual_index: 0,
            write: None,
        },
        PendingQueueAdd {
            item: queued_song("spotify:track:m1"),
            at: Instant::now(),
            manual_index: 1,
            write: None,
        },
        PendingQueueAdd {
            item: queued_song("spotify:track:m2"),
            at: Instant::now(),
            manual_index: 2,
            write: None,
        },
    ];

    let ctx = egui::Context::default();
    // Drag "m0" past the end: it lands last, "m1" and "m2" each shift up one.
    app.apply(Action::MoveInQueue { from: 0, to: 3 }, &ctx);

    assert_eq!(
        app.manual_queue,
        ["spotify:track:m1", "spotify:track:m2", "spotify:track:m0"]
    );
    assert_eq!(app.pending_queue_adds.len(), 3);
    for addition in &app.pending_queue_adds {
        assert_eq!(
            app.manual_queue[addition.manual_index],
            addition.item.uri(),
            "pending addition must still name the song at its own index"
        );
    }
}

#[test]
fn play_next_does_nothing_after_the_local_target_stops() {
    let mut app = app_with_local_manual_queue();
    app.backend.set_offline(true);
    let ctx = egui::Context::default();
    let original = queue_uris(&app);
    let manual = app.manual_queue.clone();
    app.backend.take_player_commands();
    app.apply(Action::PlayNext { items: vec![] }, &ctx);
    assert!(app.backend.take_player_commands().is_empty());

    // The menu can have been opened before playback moved to another device.
    app.local.playback = Playback::Stopped;
    app.local_ready = false;
    assert!(!app.queue_locally_reorderable());
    app.apply(
        Action::PlayNext {
            items: vec![queued_song("spotify:track:new")],
        },
        &ctx,
    );
    assert_eq!(queue_uris(&app), original);
    assert_eq!(app.manual_queue, manual);
    assert!(app.pending_queue_adds.is_empty());
    assert!(app.backend.take_player_commands().is_empty());
    assert!(app.backend.take_queue_requests().is_empty());
    app.backend.shutdown();
}

/// Spotify's queue refuses a `spotify:local:` URI ("Invalid track
/// uri"), so a local file the folder holds queues on this computer's
/// own player, which plays it from the folder like a playlist row.
/// Anywhere else it is not queued at all, not shown and then failed
/// (#1002).
#[test]
fn local_files_queue_on_this_computers_player() {
    const HELD: &str = "spotify:local:Leigh-Anne:My+Ego+Told+Me+To:Home:148";
    const ALSO_HELD: &str = "spotify:local:Leigh-Anne:My+Ego+Told+Me+To:Away:201";
    const MISSING: &str = "spotify:local:Someone:Else:Song:100";
    let ctx = egui::Context::default();
    let mut app = app_with_local_manual_queue();
    app.backend.set_offline(true);
    app.settings.local_folders = vec!["/music".into()];
    app.local_files = Some((
        vec!["/music".into()],
        Arc::new(
            HashMap::from([
                (local_file_key(HELD), "/music/Home.mp3".into()),
                (local_file_key(ALSO_HELD), "/music/Away.mp3".into()),
            ])
            .into(),
        ),
    ));
    assert!(app.can_queue(HELD));
    assert!(!app.can_queue(MISSING));
    assert!(app.can_queue("spotify:track:x"));
    app.backend.take_player_commands();

    app.apply(
        Action::AddToQueue {
            uri: HELD.into(),
            label: "Home".into(),
        },
        &ctx,
    );
    assert_eq!(
        app.manual_queue,
        [
            "spotify:track:a",
            "spotify:track:b",
            "spotify:track:c",
            HELD
        ]
    );
    assert_eq!(queue_uris(&app).1[3], HELD);
    assert_eq!(app.backend.take_queued_tracks(), [HELD]);
    assert!(app.backend.take_queue_requests().is_empty());

    // Play next rewrites the engine's queue with the local file in it.
    app.apply(
        Action::PlayNext {
            items: vec![local_track(ALSO_HELD)],
        },
        &ctx,
    );
    assert_eq!(app.manual_queue[0], ALSO_HELD);
    assert_eq!(
        app.backend.take_queued_tracks(),
        [
            ALSO_HELD,
            "spotify:track:a",
            "spotify:track:b",
            "spotify:track:c",
            HELD
        ]
    );

    // A local file the folder does not hold would never play.
    let before = app.manual_queue.clone();
    app.apply(
        Action::AddToQueue {
            uri: MISSING.into(),
            label: "Song".into(),
        },
        &ctx,
    );
    assert_eq!(app.manual_queue, before);
    assert!(app.backend.take_queued_tracks().is_empty());

    // With another device playing, a selection queues its Spotify songs
    // and leaves the local file out instead of failing on it.
    app.local.playback = Playback::Stopped;
    app.local_ready = false;
    assert!(!app.can_queue(HELD));
    app.apply(
        Action::QueueMany {
            songs: vec![
                ("spotify:track:x".into(), "X".into()),
                (HELD.into(), "Home".into()),
            ],
        },
        &ctx,
    );
    assert_eq!(
        app.manual_queue.last().map(String::as_str),
        Some("spotify:track:x")
    );
    assert!(
        !app.manual_queue[before.len()..]
            .iter()
            .any(|uri| uri == HELD)
    );
    let requests = app.backend.take_queue_requests();
    assert!(
        requests
            .iter()
            .all(|request| !format!("{request:?}").contains("spotify:local:"))
    );
    assert!(app.backend.take_queued_tracks().is_empty());
    app.backend.shutdown();
}

/// Each local move gets the full stale-answer allowance. Moves made in
/// quick succession used to share one budget, so an answer from the
/// middle of the engine's clear-and-re-add was accepted after a later
/// move and dropped the queued songs from Playing next (#598).
#[test]
fn every_local_move_restarts_the_stale_queue_allowance() {
    let mut app = app_with_local_manual_queue();
    let ctx = egui::Context::default();
    // Mid-resync, the engine reports the context with no queued songs.
    let mid_resync = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![queued_song("spotify:track:ctx")],
    };
    let answer_stale = |app: &mut App| {
        app.refresh_queue(true);
        let seq = app.queue_seq;
        app.handle_api(ApiResponse::Queue {
            seq,
            result: Ok(mid_resync.clone()),
        });
    };

    app.apply(Action::MoveInQueue { from: 0, to: 2 }, &ctx);
    for _ in 0..QUEUE_STALE_RETRIES - 1 {
        answer_stale(&mut app);
    }
    app.apply(Action::MoveInQueue { from: 2, to: 0 }, &ctx);
    let moved = vec![
        "spotify:track:c".to_string(),
        "spotify:track:b".to_string(),
        "spotify:track:a".to_string(),
        "spotify:track:ctx".to_string(),
    ];
    for _ in 0..QUEUE_STALE_RETRIES - 1 {
        answer_stale(&mut app);
        assert_eq!(
            queue_uris(&app).1,
            moved,
            "a lagging answer must not undo the latest move"
        );
    }
    assert_eq!(app.queued_rows_len(), 3);
}

/// Remove from queue takes out the chosen row only: other copies of
/// the song stay, and so does the context after Playing next (#721).
#[test]
fn removing_a_queued_row_takes_only_that_row() {
    let mut app = app_with_local_manual_queue();
    app.manual_queue = vec![
        "spotify:track:a".into(),
        "spotify:track:b".into(),
        "spotify:track:a".into(),
    ];
    // Spotify's accepted answer lists the queued rows in another order.
    app.queue = loaded_queue(
        "spotify:track:playing",
        &[
            "spotify:track:a",
            "spotify:track:a",
            "spotify:track:b",
            "spotify:track:ctx",
        ],
    );
    app.pending_queue_adds = vec![PendingQueueAdd {
        item: queued_song("spotify:track:a"),
        at: Instant::now(),
        manual_index: 2,
        write: None,
    }];
    let ctx = egui::Context::default();
    // A Next up row, and an index that no longer holds its song, stay.
    app.apply(
        Action::RemoveFromQueue {
            rows: vec![
                (3, "spotify:track:ctx".into()),
                (0, "spotify:track:b".into()),
            ],
        },
        &ctx,
    );
    assert_eq!(app.manual_queue.len(), 3);
    assert_eq!(queue_uris(&app).1.len(), 4);

    app.apply(
        Action::RemoveFromQueue {
            rows: vec![(2, "spotify:track:b".into())],
        },
        &ctx,
    );
    assert_eq!(app.manual_queue, ["spotify:track:a", "spotify:track:a"]);
    assert_eq!(
        queue_uris(&app).1,
        ["spotify:track:a", "spotify:track:a", "spotify:track:ctx"]
    );
    assert_eq!(app.queued_rows_len(), 2);
    assert_eq!(
        app.pending_queue_adds[0].manual_index, 1,
        "a pending addition must still name its own copy"
    );
}

/// Taking out the last queued row leaves the rest of Playing next as
/// it was, so a lagging answer that still has the song after them
/// must not bring it back (#721).
#[test]
fn stale_queue_response_after_removal_does_not_bring_the_song_back() {
    let mut app = app_with_local_manual_queue();
    let ctx = egui::Context::default();
    app.apply(
        Action::RemoveFromQueue {
            rows: vec![(2, "spotify:track:c".into())],
        },
        &ctx,
    );
    let removed = ["spotify:track:a", "spotify:track:b", "spotify:track:ctx"];
    assert_eq!(queue_uris(&app).1, removed);

    let answer = |app: &mut App, rows: &[&str]| {
        app.refresh_queue(true);
        let seq = app.queue_seq;
        app.handle_api(ApiResponse::Queue {
            seq,
            result: Ok(Queue {
                currently_playing: Some(queued_song("spotify:track:playing")),
                queue: rows.iter().map(|uri| queued_song(uri)).collect(),
            }),
        });
    };
    answer(
        &mut app,
        &[
            "spotify:track:a",
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:ctx",
        ],
    );
    assert_eq!(queue_uris(&app).1, removed, "the song must stay removed");
    assert_eq!(app.queue_stale_retries, 1);

    answer(&mut app, &removed);
    assert!(app.queue_removed.is_none());
    assert_eq!(queue_uris(&app).1, removed);
    assert_eq!(app.queued_rows_len(), 2);
}

/// Another device's queue cannot be rewritten, so its rows stay rather
/// than vanish and come back with the next answer.
#[test]
fn removing_from_another_devices_queue_changes_nothing() {
    let mut app = app_with_local_manual_queue();
    app.local_ready = false;
    app.selected_device = Some("phone".into());
    assert!(!app.can_remove_from_queue(0));
    let ctx = egui::Context::default();
    app.apply(
        Action::RemoveFromQueue {
            rows: vec![(0, "spotify:track:a".into())],
        },
        &ctx,
    );
    assert_eq!(app.manual_queue.len(), 3);
    assert_eq!(queue_uris(&app).1.len(), 4);
}

/// Inserting a dropped song into "Playing next" must keep every earlier
/// pending addition pointing at its own song, not the newly inserted row.
#[test]
fn inserting_in_queue_keeps_pending_additions_on_their_own_song() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local_ready = true;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:playing".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.manual_queue = vec!["spotify:track:m0".into(), "spotify:track:m1".into()];
    app.queue = loaded_queue(
        "spotify:track:playing",
        &["spotify:track:m0", "spotify:track:m1"],
    );
    app.pending_queue_adds = vec![
        PendingQueueAdd {
            item: queued_song("spotify:track:m0"),
            at: Instant::now(),
            manual_index: 0,
            write: None,
        },
        PendingQueueAdd {
            item: queued_song("spotify:track:m1"),
            at: Instant::now(),
            manual_index: 1,
            write: None,
        },
    ];

    let ctx = egui::Context::default();
    // Drop "new" between "m0" and "m1": "m1"'s pending entry must shift.
    app.apply(
        Action::InsertInQueue {
            items: vec![queued_song("spotify:track:new")],
            position: 1,
        },
        &ctx,
    );

    assert_eq!(
        app.manual_queue,
        ["spotify:track:m0", "spotify:track:new", "spotify:track:m1"]
    );
    assert_eq!(app.pending_queue_adds.len(), 3);
    for addition in &app.pending_queue_adds {
        assert_eq!(
            app.manual_queue[addition.manual_index],
            addition.item.uri(),
            "pending addition must still name the song at its own index"
        );
    }
}

/// Resuming on Soloist keeps what the listener had queued. A song that
/// Soloist brought back by itself comes with its own queue.
#[test]
fn the_saved_queue_follows_a_song_resumed_on_the_fallback_soloist() {
    for resumed_here in [true, false] {
        let (_ctx, mut app) = listening_on_soloist("soloist-saved-queue");
        app.selected_device = None;
        app.remote = None;
        app.resume_track = Some("spotify:track:remembered".into());
        app.resume_queue = vec!["spotify:track:queued".into()];
        if resumed_here {
            app.toggle_play();
        }
        app.backend.take_queue_requests();
        app.remote = Some(RemoteSnapshot {
            state: PlaybackState {
                device: Some(Device {
                    id: Some("own".into()),
                    ..Default::default()
                }),
                is_playing: true,
                item: Some(queued_song("spotify:track:remembered")),
                ..Default::default()
            },
            received_at: Instant::now(),
        });
        app.on_now_playing_changed();
        let expected: &[&str] = if resumed_here {
            &["spotify:track:queued"]
        } else {
            &[]
        };
        assert_eq!(app.manual_queue, expected);
        let queued = app.backend.take_queue_requests();
        assert_eq!(queued.len(), expected.len(), "{queued:?}");
        assert!(
            queued.iter().all(|request| matches!(
                request,
                ApiRequest::AddToQueue { device_id: Some(id), .. } if id == "own"
            )),
            "{queued:?}"
        );
        app.backend.shutdown();
    }
}

/// Closing and reopening restores queue rows and their manual split.
#[test]
fn the_queue_comes_back_after_a_restart() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-queue-restart-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let dirs = AppDirs {
        config: root.join("config"),
        state: root.join("state"),
        cache: root.join("cache"),
    };
    let options = AppOptions {
        media_controls: false,
        restore_sign_in: false,
        tray: false,
        autostart: false,
    };
    let mut app = App::new(
        &Waker::default(),
        dirs.clone(),
        Settings::default(),
        options,
    );
    app.local_ready = true;
    app.resume_track = Some("spotify:track:a".into());
    app.manual_queue = vec!["spotify:track:b".into()];
    app.queue = loaded_queue(
        "spotify:track:a",
        &["spotify:track:b", "spotify:track:ctx1"],
    );
    app.save_session();
    app.flush_files();

    let options = AppOptions {
        media_controls: false,
        restore_sign_in: false,
        tray: false,
        autostart: false,
    };
    let app = App::new(&Waker::default(), dirs, Settings::default(), options);
    let (_, next) = queue_uris(&app);
    assert_eq!(
        next,
        vec!["spotify:track:b", "spotify:track:ctx1"],
        "the queue is shown as it was left"
    );
    assert_eq!(
        app.queued_rows_len(),
        1,
        "the remembered hand-queued song keeps its own section"
    );
}

/// Saving the queue writes the playing song and every row after it,
/// each song once, in playing order.
#[test]
fn saving_the_queue_writes_each_song_once_in_order() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue(
        "spotify:track:a",
        &[
            "spotify:track:b",
            "spotify:track:a",
            "spotify:track:b",
            "spotify:track:c",
        ],
    );
    assert_eq!(
        app.queue_playlist_uris(),
        vec!["spotify:track:a", "spotify:track:b", "spotify:track:c"],
        "the playing song leads and a repeat wrap adds nothing"
    );
}

#[test]
fn translated_context_labels_preserve_spotify_names() {
    use crate::i18n::Locale;
    use clap::ValueEnum;
    let mut app = headless_app();
    let today = jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string();
    let title = "Home {date} 夜";
    app.track_cache.insert(
        "xyz".into(),
        crate::api::models::Track {
            id: Some("xyz".into()),
            uri: "spotify:track:xyz".into(),
            name: title.into(),
            ..Default::default()
        },
    );
    app.library.playlists = Loadable::Loaded(vec![crate::api::models::Playlist {
        id: "pl9".into(),
        uri: "spotify:playlist:pl9".into(),
        name: title.into(),
        ..Default::default()
    }]);
    for &locale in Locale::value_variants() {
        app.locale = locale;
        app.assumed_context = None;
        assert_eq!(
            app.queue_playlist_name(),
            gettext(locale, "Queue {date}").replace("{date}", &today)
        );
        for (uri, expected, page) in [
            (
                "spotify:playlist:pl9",
                title.into(),
                Some(Page::Playlist("pl9".into())),
            ),
            (
                "spotify:playlist:unloaded",
                gettext(locale, "Playlist").into_owned(),
                Some(Page::Playlist("unloaded".into())),
            ),
            (
                "spotify:user:me:collection",
                gettext(locale, "Liked Songs").into_owned(),
                Some(Page::LikedSongs),
            ),
            (
                "spotify:station:track:xyz",
                gettext(locale, "{track} Radio").replace("{track}", title),
                Some(Page::Radio("spotify:track:xyz".into())),
            ),
        ] {
            app.assumed_context = Some(AssumedContext {
                uri: uri.into(),
                shuffle: None,
                at: Instant::now(),
            });
            let from = app.playing_from().unwrap();
            assert_eq!(from.name, expected);
            assert_eq!(from.page, page);
            if uri.starts_with("spotify:station:") {
                assert_eq!(app.queue_playlist_name(), expected);
            }
        }
    }
}
