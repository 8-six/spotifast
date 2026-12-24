use super::*;
use crate::app::testing::*;

/// A playlist opened before the playback session is up is read by the
/// Web API, and a personal app cannot read Spotify's own playlists, so
/// Discover Weekly failed until Retry. The header and the rows are read
/// on their own. Whichever failed is asked for again once the session is
/// ready, whether the failure came before it or after, and only once
/// (#1643).
#[test]
fn a_playlist_page_that_failed_before_the_session_is_read_again_over_it() {
    for (header_read, rows_read) in [(false, false), (false, true), (true, false)] {
        for rows_first in [false, true] {
            for answered_after_ready in [false, true] {
                let case = format!(
                    "header read: {header_read}, rows read: {rows_read}, \
                         rows first: {rows_first}, answered after ready: {answered_after_ready}"
                );
                let (mut app, generation) = playlist_opened_without_session();
                if answered_after_ready {
                    app.handle_playback(session_ready());
                    assert!(
                        app.backend.take_playlist_item_requests().is_empty(),
                        "the read in flight is waited for, not doubled, {case}"
                    );
                }
                let mut answers = vec![
                    weekly_header(generation, header_read),
                    weekly_row(generation, 0, rows_read),
                ];
                if rows_first {
                    answers.reverse();
                }
                for answer in answers {
                    app.handle_api(answer);
                }
                if !answered_after_ready {
                    let page = &app.playlist_pages["weekly"];
                    assert_eq!(
                        matches!(page.playlist, Loadable::Failed(_)),
                        !header_read,
                        "{case}"
                    );
                    assert_eq!(page.items.error.is_some(), !rows_read, "{case}");
                    app.handle_playback(session_ready());
                }

                let page = &app.playlist_pages["weekly"];
                assert_eq!(page.generation, generation, "{case}");
                assert_eq!(
                    matches!(page.playlist, Loadable::Loading),
                    !header_read,
                    "a header that failed is asked for again, {case}"
                );
                assert_eq!(page.playlist.get().is_some(), header_read, "{case}");
                assert_eq!(page.items.items.len(), usize::from(rows_read), "{case}");
                assert!(page.items.error.is_none(), "{case}");
                let asked = app.backend.take_playlist_item_requests();
                if rows_read {
                    assert!(asked.is_empty(), "rows that were read are kept, {case}");
                } else {
                    assert_eq!(asked, [("weekly".into(), 0, generation)], "{case}");
                }

                if !header_read {
                    app.handle_api(weekly_header(generation, false));
                }
                if !rows_read {
                    app.handle_api(weekly_row(generation, 0, false));
                }
                app.handle_playback(LocalPlayback::Unavailable);
                app.handle_playback(session_ready());
                let page = &app.playlist_pages["weekly"];
                assert_eq!(
                    matches!(page.playlist, Loadable::Failed(_)),
                    !header_read,
                    "a failure over the session is shown, not asked again, {case}"
                );
                assert_eq!(page.items.error.is_some(), !rows_read, "{case}");
                assert!(
                    app.backend.take_playlist_item_requests().is_empty(),
                    "{case}"
                );
            }
        }
    }
}

/// A playlist the Web API could read before the session came up keeps
/// its rows: only what failed is asked for again (#1643).
#[test]
fn a_playlist_page_read_before_the_session_is_kept_when_it_comes_up() {
    let (mut app, generation) = playlist_opened_without_session();
    app.handle_api(weekly_header(generation, true));
    app.handle_api(weekly_row(generation, 0, true));
    app.handle_playback(session_ready());
    let page = &app.playlist_pages["weekly"];
    assert_eq!(page.generation, generation);
    assert!(page.playlist.get().is_some());
    assert_eq!(page.items.items.len(), 1);
    assert!(app.backend.take_playlist_item_requests().is_empty());
}

/// A Pause right after a local Play, before the engine reports Playing,
/// reverses that play instead of being dropped (#1324).
#[test]
fn a_pause_reverses_a_pending_local_play() {
    let mut app = headless_app();
    app.local = LocalState {
        connected: true,
        playback: Playback::Paused,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:old".into(),
            duration_ms: 200_000,
            ..Default::default()
        }),
        track_sequence: 1,
        ..Default::default()
    };
    assert!(!app.now_playing().is_some_and(|now| now.playing));

    app.toggle_play();

    assert!(
        app.optimistic_playing.is_some_and(|(playing, _)| playing),
        "the Play is pending"
    );
    assert!(matches!(
        app.backend.take_player_commands().as_slice(),
        [PlayerCommand::Toggle]
    ));
    assert!(app.now_playing().is_some_and(|now| now.playing));

    app.toggle_play();

    assert!(
        app.optimistic_playing.is_some_and(|(playing, _)| !playing),
        "the Pause reverses the pending Play"
    );
    assert!(
        matches!(
            app.backend.take_player_commands().as_slice(),
            [PlayerCommand::Toggle]
        ),
        "the Pause reaches the local player"
    );
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local".into(),
    });
    assert!(
        app.backend.take_player_commands().is_empty(),
        "the engine becoming ready must not start the reversed play"
    );
    app.backend.shutdown();
}

/// The initial Play on a cold start still resumes the restored track
/// when nothing is queued (#1324).
#[test]
fn a_cold_start_play_still_resumes_the_restored_track() {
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

    let request = app
        .queued_play
        .as_ref()
        .expect("the play waits for the engine");
    assert_eq!(
        request.offset_uri.as_deref(),
        Some("spotify:track:restored")
    );
    assert_eq!(
        app.queue_start_pending,
        Some(Target::Remote(None)),
        "the resumed request keeps its queue-start marker"
    );
    app.backend.shutdown();
}

/// The initial Play still resumes when the local engine is ready but not
/// connected, so the pause check above does not block it (#1324).
#[test]
fn an_initial_play_with_an_inactive_local_engine_still_resumes() {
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
    assert!(!app.now_playing().is_some_and(|now| now.playing));

    app.toggle_play();

    let request = app
        .queued_play
        .as_ref()
        .expect("the play waits for the engine");
    assert_eq!(
        request.offset_uri.as_deref(),
        Some("spotify:track:restored")
    );
    assert_eq!(app.queue_start_pending, Some(Target::Local));
    app.backend.shutdown();
}

/// A media key can arrive before startup has reported that the saved
/// local player is connecting. Its intent must survive that race.
#[test]
fn pressing_play_while_startup_connects_is_held_for_the_player() {
    let mut app = headless_app();
    app.local_ready = false;
    app.local_playback = LocalPlayback::Unavailable;
    app.auth = AuthStatus::Starting;
    app.settings.playback_authorized = true;
    app.resume_track = Some("spotify:track:abc".into());

    app.toggle_play();

    assert!(app.queued_play.is_some());
    assert!(!app.show_devices, "startup is not a missing-device error");
}

/// A restored repeat mode drives local playback until the engine has a
/// song of its own.
#[test]
fn repeat_survives_a_restart_until_the_engine_has_a_song() {
    let mut app = headless_app();
    app.repeat_wanted = RepeatMode::from_api(RepeatMode::Track.api_name());
    assert_eq!(
        app.local_repeat(),
        RepeatMode::Track,
        "the first load after a restart repeats the song"
    );
    app.local.track = Some(crate::player::LocalTrack::default());
    app.local.repeat = RepeatMode::Off;
    assert_eq!(
        app.local_repeat(),
        RepeatMode::Off,
        "once playing, the engine's mode is the one saved"
    );
}

/// Changing songs by hand ends Repeat One and keeps repeating the
/// context, as Spotify does; restarting the song, or Repeat All, keeps
/// the mode (#1022).
#[test]
fn changing_songs_by_hand_ends_repeat_one() {
    let ctx = egui::Context::default();
    let playing = |repeat, position_ms| {
        let mut app = headless_app();
        app.local_ready = true;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "spotify:track:one".into(),
            duration_ms: 200_000,
            ..Default::default()
        });
        app.local.playback = Playback::Paused;
        app.local.position_ms = position_ms;
        app.local.repeat = repeat;
        app
    };
    let changes = [
        Action::Next,
        Action::Previous,
        Action::PlayUris {
            uris: vec!["spotify:track:two".into()],
            index: 0,
        },
        Action::PlayFromRow {
            context: RowContext::Uris(Arc::from(vec!["spotify:track:two".to_string()])),
            uri: "spotify:track:two".into(),
            index: 0,
        },
        Action::PlayContext {
            uri: "spotify:playlist:pl1".into(),
            offset_uri: None,
            offset_index: None,
        },
        Action::ShufflePlay("spotify:playlist:pl1".into()),
    ];
    for action in changes {
        let label = format!("{action:?}");
        let mut app = playing(RepeatMode::Track, 1_000);
        app.apply(action, &ctx);
        assert_eq!(app.local.repeat, RepeatMode::Context, "{label}");
        assert_eq!(app.repeat_wanted, RepeatMode::Context, "{label}");
        app.backend.shutdown();
    }

    let mut app = playing(RepeatMode::Track, 10_000);
    app.apply(Action::Previous, &ctx);
    assert_eq!(
        app.local.repeat,
        RepeatMode::Track,
        "Previous that restarts the song keeps repeating it"
    );
    app.apply(Action::Seek(0), &ctx);
    assert_eq!(app.local.repeat, RepeatMode::Track, "seeking is no change");
    app.backend.shutdown();

    for repeat in [RepeatMode::Off, RepeatMode::Context] {
        let mut app = playing(repeat, 1_000);
        app.apply(Action::Next, &ctx);
        assert_eq!(app.local.repeat, repeat, "only Repeat One ends");
        app.backend.shutdown();
    }

    // A remote device's Repeat One ends the same way.
    let mut app = headless_app();
    crate::demo::populate(&mut app);
    app.local_ready = false;
    app.remote.as_mut().unwrap().state.repeat_state = "track".into();
    assert!(matches!(app.target(), Target::Remote(_)));
    app.apply(Action::Next, &ctx);
    assert_eq!(app.now_playing().unwrap().repeat, RepeatMode::Context);
    app.backend.shutdown();
}

/// A restored session keeps shuffle enabled when skipping.
#[test]
fn skipping_a_restored_song_keeps_shuffle_on() {
    use crate::api::models::{PlayableItem, PlaylistItem, Track};
    use crate::model::PagedList;
    let row = |uri: &str| PlaylistItem {
        item: Some(PlayableItem::Track(Track {
            uri: uri.into(),
            ..Default::default()
        })),
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.playlist_pages.insert(
        "pl1".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![row("spotify:track:one"), row("spotify:track:two")],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.resume_context = Some("spotify:playlist:pl1".into());
    app.resume_track = Some("spotify:track:one".into());
    app.shuffle_wanted = true;
    app.apply(Action::Next, &ctx);
    assert!(app.shuffle_wanted, "shuffle survives the skip");
    assert_eq!(
        app.resume_track.as_deref(),
        Some("spotify:track:two"),
        "a shuffled skip still lands on another song in the context"
    );
}

/// A late report from another device eases the shown clock rather than
/// stepping it back, and a seek still lands at once. This computer's
/// own clock shows as it is.
#[test]
fn a_late_remote_report_eases_the_shown_clock() {
    let mut app = headless_app();
    app.local_ready = false;
    app.backend.set_offline(true);
    app.selected_device = Some("phone".into());
    let snapshot = |progress_ms| RemoteSnapshot {
        state: PlaybackState {
            item: Some(PlayableItem::Track(Track {
                id: Some("a".into()),
                uri: "spotify:track:a".into(),
                name: "A".into(),
                duration_ms: 200_000,
                ..Default::default()
            })),
            progress_ms: Some(progress_ms),
            is_playing: true,
            ..Default::default()
        },
        received_at: Instant::now(),
    };
    app.remote = Some(snapshot(10_000));
    app.refresh_frame_now();
    let first = app.now_playing().unwrap().position_ms;
    assert!((10_000..10_100).contains(&first), "{first}");

    // A quarter second on, the device says it is half a second behind.
    app.shown_clock.as_mut().unwrap().at -= Duration::from_millis(250);
    app.remote = Some(snapshot(first - 250));
    app.refresh_frame_now();
    let eased = app.now_playing().unwrap().position_ms;
    assert!(eased > first, "never back: {first} then {eased}");
    assert!(eased < first + 250, "slower while ahead: {eased}");

    app.seek(9_000);
    app.refresh_frame_now();
    let sought = app.now_playing().unwrap().position_ms;
    assert!((9_000..9_100).contains(&sought), "seek: {sought}");

    app.local_ready = true;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:local".into(),
        title: "Local".into(),
        duration_ms: 200_000,
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.refresh_frame_now();
    assert!(app.now_playing().unwrap().local);
    assert_eq!(app.shown_clock, None, "local shows as is");
}

/// Changing shuffle rechecks the queue to reflect the new playback order.
#[test]
fn changing_shuffle_schedules_a_queue_recheck() {
    let mut app = headless_app();
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b"]);
    assert!(app.queue_recheck_at.is_none());
    app.set_shuffle(true);
    assert!(
        app.queue_recheck_at.is_some(),
        "toggling shuffle asks Spotify for the reordered queue"
    );
}

/// A stale queue answer whose current track does not match the active
/// local player is rejected rather than accepted after a shuffle toggle.
#[test]
fn stale_queue_after_shuffle_is_retried_and_not_accepted() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:playing".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue(
        "spotify:track:playing",
        &["spotify:track:ctx1", "spotify:track:ctx2"],
    );

    app.set_shuffle(true);
    app.refresh_queue(true);
    let seq = app.queue_seq;

    // A stale response that reports an old playing track is rejected.
    let stale_track_response = Queue {
        currently_playing: Some(queued_song("spotify:track:old_song")),
        queue: vec![
            queued_song("spotify:track:ctx2"),
            queued_song("spotify:track:ctx1"),
        ],
    };
    app.handle_api(ApiResponse::Queue {
        seq,
        result: Ok(stale_track_response),
    });

    assert_eq!(
        queue_uris(&app).1,
        vec!["spotify:track:ctx1", "spotify:track:ctx2"],
        "the queue remains uncorrupted by the stale response"
    );
    assert_eq!(app.queue_stale_retries, 1);
    assert!(app.queue_recheck_at.is_some());
}

/// A lagging queue answer after a shuffle toggle with the same current song
/// and sequence is rejected and retried until the new order arrives.
#[test]
fn lagging_queue_after_shuffle_is_retried_until_new_order_arrives() {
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

    app.set_shuffle(true);
    app.refresh_queue(true);
    let seq = app.queue_seq;

    // A lagging response arrives with the same currently playing track and
    // the current sequence, but the context rows are still in the old order.
    let lagging_response = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![
            queued_song("spotify:track:manual1"),
            queued_song("spotify:track:ctx1"),
            queued_song("spotify:track:ctx2"),
            queued_song("spotify:track:ctx3"),
        ],
    };

    app.handle_api(ApiResponse::Queue {
        seq,
        result: Ok(lagging_response.clone()),
    });

    // The stale pre-shuffle order is rejected, preserving the existing queue,
    // incrementing the retry counter, and scheduling a prompt recheck.
    assert_eq!(app.queue_stale_retries, 1);
    assert!(app.queue_recheck_at.is_some());
    assert_eq!(
        queue_uris(&app).1,
        vec![
            "spotify:track:manual1",
            "spotify:track:ctx1",
            "spotify:track:ctx2",
            "spotify:track:ctx3",
        ]
    );

    // A second lagging response also retries.
    app.handle_api(ApiResponse::Queue {
        seq,
        result: Ok(lagging_response),
    });
    assert_eq!(app.queue_stale_retries, 2);
    assert!(app.queue_recheck_at.is_some());

    // Once the reordered response arrives, it is accepted and pending state clears.
    let new_order_response = Queue {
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
        result: Ok(new_order_response),
    });

    assert_eq!(app.queue_stale_retries, 0);
    assert!(app.queue_shuffle_pending.is_none());
    assert_eq!(
        queue_uris(&app).1,
        vec![
            "spotify:track:manual1",
            "spotify:track:ctx3",
            "spotify:track:ctx1",
            "spotify:track:ctx2",
        ]
    );
}

/// If Spotify returns an unchanged queue order after shuffle, Spotifast
/// retries up to the limit and then accepts the result as a bounded fallback.
#[test]
fn unchanged_shuffle_result_has_bounded_fallback() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:playing".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue(
        "spotify:track:playing",
        &["spotify:track:ctx1", "spotify:track:ctx2"],
    );

    app.set_shuffle(true);
    app.refresh_queue(true);
    let seq = app.queue_seq;

    let unchanged_response = Queue {
        currently_playing: Some(queued_song("spotify:track:playing")),
        queue: vec![
            queued_song("spotify:track:ctx1"),
            queued_song("spotify:track:ctx2"),
        ],
    };

    // Responses with the pre-shuffle order are rejected as stale and scheduled for retry.
    for expected_retries in 1..=QUEUE_STALE_RETRIES {
        app.handle_api(ApiResponse::Queue {
            seq,
            result: Ok(unchanged_response.clone()),
        });
        assert_eq!(app.queue_stale_retries, expected_retries);
        assert!(app.queue_recheck_at.is_some());
    }

    // The next response exceeds the retry limit, so Spotifast accepts it.
    app.handle_api(ApiResponse::Queue {
        seq,
        result: Ok(unchanged_response),
    });
    assert_eq!(app.queue_stale_retries, 0);
    assert!(app.queue_shuffle_pending.is_none());
    assert_eq!(
        queue_uris(&app).1,
        vec!["spotify:track:ctx1", "spotify:track:ctx2"]
    );
}

/// Starting a plain list turns shuffle off on the device until the
/// request after it. A poll answered in between must not turn it off
/// here, or the next song chosen would play unshuffled.
#[test]
fn a_poll_between_a_list_start_and_its_shuffle_keeps_shuffle_on() {
    let (_ctx, mut app) = listening_on_soloist("soloist-list-shuffle-poll");
    let poll = |app: &mut App, shuffle_state| {
        app.remote_poll_seq += 1;
        app.handle_api(ApiResponse::PlaybackState {
            seq: app.remote_poll_seq,
            result: Ok(Some(PlaybackState {
                device: Some(Device {
                    id: Some("own".into()),
                    ..Default::default()
                }),
                is_playing: true,
                shuffle_state,
                ..Default::default()
            })),
        });
    };
    app.shuffle_wanted = true;
    poll(&mut app, true);
    app.shuffle_set_at = None;
    app.play_request(
        PlayRequest::tracks(vec!["spotify:track:a".into(), "spotify:track:b".into()])
            .starting_at_index(1),
        false,
    );
    let sent = app.backend.take_remote_play_requests();
    assert!(matches!(sent[..], [ApiRequest::ShufflePlay { .. }]));
    poll(&mut app, false);
    assert!(app.shuffle_wanted, "the list is still starting");
    app.backend.shutdown();
}

#[test]
fn optimistic_local_seek_holds_position_until_player_confirms_seek() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:test1234".into(),
        title: "Test Track".into(),
        duration_ms: 180_000,
        ..Default::default()
    });
    app.local.position_ms = 10_000;
    app.local.playback = Playback::Playing;
    app.local.seek_sequence = 1;

    assert!(app.now_playing().is_some_and(|n| n.position_ms >= 10_000));

    app.seek(95_000);
    assert_eq!(app.pending_local_position.map(|(pos, _)| pos), Some(95_000));

    let now = app.now_playing().expect("now playing");
    assert!(now.position_ms >= 95_000 && now.position_ms < 96_000);

    let mut stale_state = app.local.clone();
    stale_state.position_ms = 11_000;
    app.handle_local(stale_state);
    assert_eq!(app.pending_local_position.map(|(pos, _)| pos), Some(95_000));
    assert!(app.now_playing().is_some_and(|n| n.position_ms >= 95_000));

    let mut confirmed_state = app.local.clone();
    confirmed_state.seek_sequence = 2;
    confirmed_state.position_ms = 95_200;
    app.handle_local(confirmed_state);
    assert_eq!(app.pending_local_position, None);
    assert_eq!(app.now_playing().map(|n| n.position_ms), Some(95_200));
}

#[test]
fn null_album_slots_are_not_shuffle_candidates() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let album: crate::api::models::Album = serde_json::from_str(r#"{"tracks":{"items":[{"uri":"spotify:track:a"},null,{"uri":"spotify:track:c"}],"total":3}}"#).unwrap();
    let mut page = AlbumPage::default();
    page.tracks.absorb(0, album.tracks.unwrap());
    app.album_pages.insert("album".into(), page);
    assert_eq!(
        app.context_track_uris("spotify:album:album"),
        Some(vec!["spotify:track:a".into(), "spotify:track:c".into()])
    );
}

#[test]
fn player_bar_uses_pending_shuffle_without_a_device() {
    use egui::accesskit::{Action as AccessibleAction, ActionRequest, Toggled, TreeId};

    fn draw_player_bar(
        ctx: &egui::Context,
        app: &mut App,
        events: Vec<egui::Event>,
    ) -> egui::accesskit::TreeUpdate {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| crate::ui::player_bar::show(app, ui),
        );
        output.textures_delta.clear();
        app.apply_actions(ctx);
        output.platform_output.accesskit_update.unwrap()
    }

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.remote.take().expect("demo remote playback");
    app.local_ready = false;
    app.local_device_id = None;
    app.local_playback = LocalPlayback::Unavailable;
    app.local.connected = false;
    app.selected_device = None;
    app.shuffle_wanted = false;
    assert!(app.now_playing().is_none());

    click_collection_action(
        &ctx,
        &mut app,
        "spotify:playlist:pl0",
        egui::pos2(87.0, 28.0),
    );
    assert!(app.playing_context_shuffle());

    draw_player_bar(&ctx, &mut app, Vec::new());
    let enabled = draw_player_bar(&ctx, &mut app, Vec::new());
    let (shuffle_id, shuffle_node) = enabled
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Shuffle"))
        .expect("player-bar Shuffle button");
    assert_eq!(shuffle_node.toggled(), Some(Toggled::True));

    draw_player_bar(
        &ctx,
        &mut app,
        vec![egui::Event::AccessKitActionRequest(ActionRequest {
            target_tree: TreeId::ROOT,
            target_node: *shuffle_id,
            action: AccessibleAction::Click,
            data: None,
        })],
    );
    assert!(!app.playing_context_shuffle());

    let disabled = draw_player_bar(&ctx, &mut app, Vec::new());
    let shuffle_node = &disabled
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Shuffle"))
        .expect("player-bar Shuffle button")
        .1;
    assert_eq!(shuffle_node.toggled(), Some(Toggled::False));
    assert!(app.backend.take_remote_shuffle_requests().is_empty());
    app.backend.shutdown();
}

/// A poll sent before Repeat was pressed still reports the old mode. It
/// must not turn the button back, nor make the next press start over.
#[test]
fn repeat_on_another_device_keeps_the_chosen_mode() {
    let ctx = egui::Context::default();
    let mut app = connect_volume_app();
    let shown = |app: &App| app.now_playing().unwrap().repeat;
    let answer = |app: &mut App, result| {
        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Repeat,
            result,
        });
    };
    let refused = || Err(crate::api::ApiError::RateLimited);
    app.remote.as_mut().unwrap().state.repeat_state = "off".into();
    app.apply(Action::CycleRepeat, &ctx);
    assert_eq!(shown(&app), RepeatMode::Context);
    report_remote_volume(&mut app, 100, Some(40));
    assert_eq!(shown(&app), RepeatMode::Context);

    // The first write failing late leaves the second choice alone.
    app.apply(Action::CycleRepeat, &ctx);
    assert_eq!(shown(&app), RepeatMode::Track);
    answer(&mut app, refused());
    assert_eq!(shown(&app), RepeatMode::Track);
    answer(&mut app, Ok(()));
    report_remote_volume(&mut app, 101, Some(40));
    assert_eq!(shown(&app), RepeatMode::Track);

    // The choice is for that device, and only for as long as reports lag.
    let selected = app.selected_device.replace("other".into());
    assert_eq!(shown(&app), RepeatMode::Off);
    app.selected_device = selected;
    assert_eq!(shown(&app), RepeatMode::Track);
    app.chosen_repeat.as_mut().unwrap().at = Instant::now() - PLAYBACK_HOLD;
    assert_eq!(shown(&app), RepeatMode::Off);

    // A refused choice shows what the device plays with again.
    app.apply(Action::SetRepeat(RepeatMode::Track), &ctx);
    answer(&mut app, refused());
    assert_eq!(shown(&app), RepeatMode::Off);

    // Sent to whichever device is active, with none named.
    app.set_repeat(RepeatMode::Track);
    app.chosen_repeat.as_mut().unwrap().device_id = None;
    assert_eq!(shown(&app), RepeatMode::Track);
    app.backend.shutdown();
}

#[test]
fn each_repeat_of_a_local_short_song_must_earn_its_own_history_entry() {
    let mut app = headless_app();
    app.remote = None;
    app.selected_device = None;
    app.plays = crate::history::History::default();
    let state_dir =
        std::env::temp_dir().join(format!("spotifast-repeat-history-{}", std::process::id()));
    app.dirs.state = state_dir.clone();
    for sequence in [1, 2] {
        app.handle_local(LocalState {
            connected: true,
            playback: Playback::Playing,
            track_sequence: sequence,
            track: Some(crate::player::LocalTrack {
                uri: "spotify:track:short".into(),
                title: "Short interlude".into(),
                duration_ms: 40_000,
                ..Default::default()
            }),
            ..Default::default()
        });
        app.note_listening();
        assert_eq!(app.plays.plays().len(), sequence as usize - 1);
        let listening = app.listening.as_mut().unwrap();
        assert!(
            !listening.recorded,
            "the new play must be counted separately"
        );
        listening.playing_since = Some(Instant::now() - Duration::from_secs(21));
        app.note_listening();
        assert_eq!(app.plays.plays().len(), sequence as usize);
        assert_eq!(app.recents_view.len(), sequence as usize);

        // Seeking or pausing the same play cannot count it again.
        let mut paused = app.local.clone();
        paused.playback = Playback::Paused;
        paused.seek_sequence += 1;
        app.handle_local(paused);
        app.note_listening();
        let mut resumed = app.local.clone();
        resumed.playback = Playback::Playing;
        app.handle_local(resumed);
        app.note_listening();
        assert_eq!(app.plays.plays().len(), sequence as usize);
    }
    app.backend.shutdown();
    let _ = std::fs::remove_dir_all(state_dir);
}

#[test]
fn playlist_start_keeps_explicit_rows_and_shuffle_choices() {
    let mut app = headless_app();
    app.playlist_pages.insert(
        "playlist".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:first")],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let context = "spotify:playlist:playlist";
    for shuffle in [false, true] {
        app.shuffle_wanted = shuffle;
        for request in [
            PlayRequest::context(context).starting_at_uri("spotify:track:chosen"),
            PlayRequest::context(context).starting_at_index(7),
            PlayRequest::tracks(vec!["spotify:track:sorted-first".into()]).starting_at_index(0),
        ] {
            app.play_request(request.clone(), false);
            let queued = app.queued_play.as_ref().unwrap();
            assert_eq!(queued.offset_uri, request.offset_uri);
            assert_eq!(queued.offset_position, request.offset_position);
            assert_eq!(queued.uris, request.uris);
        }
    }
    // With no loaded prefix, local shuffle must still choose its own
    // random start, rather than receiving the unshuffled position zero.
    app.playlist_pages.clear();
    app.play_request(PlayRequest::context(context), false);
    let request = app.queued_play.as_ref().unwrap();
    assert_eq!(request.offset_uri, None);
    assert_eq!(request.offset_position, None);
}
