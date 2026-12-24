use super::*;
use crate::app::testing::*;

#[test]
fn transferring_back_takes_the_connect_session_without_replaying_a_snapshot() {
    for playing in [false, true] {
        for snapshot in ["fresh", "stale", "missing"] {
            let mut app = test_app(&format!("transfer-back-{playing}-{snapshot}"));
            app.local_ready = true;
            app.local_device_id = Some("this-computer".into());
            app.local = LocalState {
                connected: true,
                playback: Playback::Stopped,
                track: Some(crate::player::LocalTrack {
                    uri: "spotify:track:bellaire".into(),
                    ..Default::default()
                }),
                track_sequence: 3,
                ..Default::default()
            };
            app.selected_device = Some("phone".into());
            app.remote = Some(RemoteSnapshot {
                state: PlaybackState {
                    is_playing: playing,
                    progress_ms: Some(65_000),
                    item: Some(queued_song("spotify:track:metallica")),
                    device: Some(crate::api::models::Device {
                        id: Some("phone".into()),
                        is_active: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                received_at: Instant::now(),
            });
            app.on_now_playing_changed();
            let upcoming = [
                "spotify:track:metallica",
                "spotify:track:extra",
                "spotify:track:context",
            ];
            app.queue = loaded_queue("spotify:track:metallica", &upcoming);
            app.manual_queue = upcoming[..2].iter().map(|uri| uri.to_string()).collect();
            // Old local restoration data must not be appended to the transfer.
            app.resume_track = Some("spotify:track:metallica".into());
            app.resume_queue = vec!["spotify:track:old-queue".into()];
            app.local_list = Some(vec!["spotify:track:bellaire".into()]);
            match snapshot {
                "stale" => app.remote.as_mut().unwrap().received_at = Instant::now() - REMOTE_FRESH,
                "missing" => app.remote = None,
                _ => {}
            }
            app.backend.take_player_commands();
            app.transfer("this-computer".into());
            assert_eq!(
                app.backend.take_player_commands(),
                [PlayerCommand::Transfer]
            );
            assert!(app.local_list.is_none());
            assert!(app.resume_queue.is_empty());
            assert_eq!(queue_uris(&app).1, upcoming);

            // Loading arrives before TrackChanged and still carries the
            // old local song. Keep showing the remote song through it.
            let loading = LocalState {
                playback: Playback::Loading,
                ..app.local.clone()
            };
            app.handle_local(loading);
            if snapshot == "fresh" {
                assert_eq!(app.now_playing().unwrap().uri, "spotify:track:metallica");
            }
            assert_eq!(queue_uris(&app).1, upcoming);

            let transferred = LocalState {
                connected: true,
                playback: if playing {
                    Playback::Playing
                } else {
                    Playback::Paused
                },
                track: Some(crate::player::LocalTrack {
                    uri: "spotify:track:metallica".into(),
                    duration_ms: 300_000,
                    ..Default::default()
                }),
                position_ms: 65_000,
                track_sequence: 4,
                ..Default::default()
            };
            app.handle_local(transferred.clone());
            let now = app.now_playing().unwrap();
            assert_eq!(now.uri, "spotify:track:metallica");
            assert_eq!(now.position_ms, 65_000);
            assert_eq!(now.playing, playing);
            assert_eq!(app.target(), Target::Local);
            assert_eq!(queue_uris(&app).1, upcoming);
            assert_eq!(
                app.manual_queue.len(),
                2,
                "handoff does not consume a queued copy"
            );
            assert!(app.backend.take_queue_requests().is_empty());
            // Selecting this computer again must not suppress the next advance.
            app.transfer("this-computer".into());
            assert!(app.backend.take_player_commands().is_empty());
            app.handle_local(LocalState {
                track_sequence: 5,
                ..transferred
            });
            assert_eq!(queue_uris(&app).1, upcoming[1..]);
            assert_eq!(app.manual_queue, ["spotify:track:extra"]);
            app.backend.shutdown();
        }
    }
}

#[test]
fn local_idle_repaint_is_twenty_seconds_not_four() {
    let mut app = headless_app();
    assert_eq!(app.connected_repaint_interval(), REMOTE_POLL_ACTIVE);
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Paused;
    assert_eq!(
        app.connected_repaint_interval(),
        REMOTE_POLL_IDLE,
        "paused local UI wait is 20s (already the API interval); 4s was only a tighter wake-up"
    );
}

/// Nobody can see the window and nothing plays: the poll slows to 30s.
/// Music playing anywhere keeps it at its usual pace, for the media
/// controls.
#[test]
fn an_unseen_idle_window_polls_less_often() {
    let mut app = headless_app();
    app.budget = crate::power::Budget::Background;
    assert_eq!(app.connected_repaint_interval(), REMOTE_POLL_UNSEEN);
    app.budget = crate::power::Budget::Saver;
    assert_eq!(app.connected_repaint_interval(), REMOTE_POLL_ACTIVE);
}

/// A poll asked for soon, after a transfer or a remote command, stays
/// soon while nobody can see the window.
#[test]
fn a_poll_asked_for_soon_is_not_put_off_while_unseen() {
    let mut app = headless_app();
    app.budget = crate::power::Budget::Background;
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.poll_remote_if_due();
    assert!(app.remote_poll_pending, "the first poll goes out at once");
    app.remote_poll_pending = false;
    app.poll_remote_if_due();
    assert!(!app.remote_poll_pending, "the next one keeps the pace");
    app.poll_remote_soon();
    app.poll_remote_if_due();
    assert!(app.remote_poll_pending);
    app.backend.shutdown();
}

/// While the playback session pushes other devices' changes, the
/// regular poll is a safety net once a minute; a command still polls
/// at once, and a poll asked for soon is due at once.
#[test]
fn playback_polls_slow_to_a_minute_while_the_session_pushes() {
    let mut app = headless_app();
    app.local_ready = true;
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_PUSHED, false));
    app.remote_command_at = Some(Instant::now());
    assert!(app.regular_poll_interval() < REMOTE_POLL_MIN);
    app.remote_command_at = None;
    app.remote_polled_at = Instant::now();
    app.poll_remote_soon();
    assert!(app.remote_poll_wanted);
    // A song on another device stays shown until the next regular poll
    // is answered, a slow answer included.
    app.selected_device = Some("phone".into());
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            is_playing: true,
            item: Some(queued_song("spotify:track:a")),
            ..Default::default()
        },
        received_at: Instant::now() - REMOTE_POLL_PUSHED - Duration::from_secs(20),
    });
    assert!(app.now_playing().is_some());
    app.backend.shutdown();
}

/// Playback polls, which spend the Web API quota, run at most every 15s
/// even while the logic wakes more often.
#[test]
fn playback_polls_run_at_most_every_fifteen_seconds() {
    let mut app = headless_app();
    // Without the session's pushes, polls are the only news.
    app.local_ready = false;
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_MIN, false));
    app.budget = crate::power::Budget::Background;
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_UNSEEN, false));
    app.selected_device = Some("phone".into());
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            is_playing: true,
            item: Some(queued_song("spotify:track:a")),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    assert_eq!(app.connected_repaint_interval(), REMOTE_POLL_ACTIVE);
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_MIN, false));
    app.selected_device = None;
    app.remote = None;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Paused;
    // Paused here needs the playback session, whose pushes slow the
    // regular poll to a safety net.
    app.local_ready = true;
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_PUSHED, false));
}

/// A command or switch another device accepted keeps the usual pace for a
/// while, so a lagging answer is checked again before the optimistic hold
/// ends. A refused command does not.
#[test]
fn a_remote_command_keeps_the_usual_poll_pace_for_a_while() {
    let mut app = headless_app();
    // Without the session's pushes, polls are the only news.
    app.local_ready = false;
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.selected_device = Some("phone".into());
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_MIN, false));

    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Pause,
        result: Err(crate::api::ApiError::RateLimited),
    });
    app.handle_api(ApiResponse::Transferred {
        device_id: "phone".into(),
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert!(app.remote_command_at.is_none());

    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Pause,
        result: Ok(()),
    });
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_ACTIVE, false));
    app.remote_polled_at = Instant::now() - Duration::from_millis(4_100);
    app.poll_remote_if_due();
    assert!(app.remote_poll_pending, "polled at the usual pace");

    app.remote_poll_pending = false;
    app.remote_polled_at = Instant::now() - Duration::from_millis(4_100);
    app.remote_command_at = Some(Instant::now() - REMOTE_COMMAND_WINDOW);
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_MIN, false));
    app.poll_remote_if_due();
    assert!(!app.remote_poll_pending, "back to 15s once the window ends");

    app.handle_api(ApiResponse::Transferred {
        device_id: "phone".into(),
        result: Ok(()),
    });
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_ACTIVE, false));
}

/// A song on another device is polled again a second after it should
/// end. An answer that still reports it, a moment from its end, does not
/// bring another early poll within 15s.
#[test]
fn a_remote_song_end_is_polled_early_once() {
    let mut app = headless_app();
    // Without the session's pushes, polls are the only news.
    app.local_ready = false;
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.selected_device = Some("phone".into());
    let song = |progress_ms, received_at| RemoteSnapshot {
        state: PlaybackState {
            is_playing: true,
            progress_ms: Some(progress_ms),
            item: Some(crate::api::models::PlayableItem::Track(
                crate::api::models::Track {
                    uri: "spotify:track:a".into(),
                    duration_ms: 180_000,
                    ..Default::default()
                },
            )),
            ..Default::default()
        },
        received_at,
    };
    let now = Instant::now();
    app.remote_polled_at = now;
    app.remote = Some(song(175_000, now));
    assert_eq!(app.remote_poll_interval(), (Duration::from_secs(6), true));

    let late = Instant::now() - Duration::from_secs(16);
    app.remote_polled_at = late;
    app.remote = Some(song(175_000, late));
    app.poll_remote_if_due();
    assert!(app.remote_poll_pending, "the regular poll is due");
    assert!(
        app.remote_end_polled_at.is_none(),
        "a late regular poll is not the early one"
    );
    app.remote_poll_pending = false;

    let earlier = Instant::now() - Duration::from_secs(7);
    app.remote_polled_at = earlier;
    app.remote = Some(song(175_000, earlier));
    app.poll_remote_if_due();
    assert!(app.remote_poll_pending, "the song's end is polled");
    assert!(app.remote_end_polled_at.is_some());

    let earlier = Instant::now() - Duration::from_secs(2);
    app.remote_poll_pending = false;
    app.remote_polled_at = earlier;
    app.remote = Some(song(179_500, earlier));
    app.poll_remote_if_due();
    assert!(!app.remote_poll_pending, "no second early poll");
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_MIN, false));

    app.remote_end_polled_at = None;
    app.remote.as_mut().unwrap().state.is_playing = false;
    assert_eq!(app.remote_poll_interval(), (REMOTE_POLL_MIN, false));
}

/// A change Spotify pushes for another device is polled at once. A
/// burst of them, such as a turned volume knob, waits for the spacing
/// and folds into one more poll.
#[test]
fn a_pushed_change_polls_at_once_and_a_burst_waits_its_turn() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    assert_eq!(app.remote_push_due(), None, "nothing pushed, nothing due");

    app.remote_polled_at = Instant::now() - REMOTE_POLL_ACTIVE;
    app.remote_pushed_at = Some(Instant::now());
    assert!(
        app.remote_push_due()
            .is_some_and(|due| due <= Instant::now()),
        "the last poll was long ago, so the push polls now"
    );
    assert_eq!(app.next_pass(), Some(Duration::ZERO));

    app.remote_polled_at = Instant::now();
    app.remote_pushed_at = Some(Instant::now());
    let wait = app.next_pass().expect("a pass is due for the push");
    assert!(
        wait > Duration::from_millis(500) && wait <= REMOTE_PUSH_SPACING,
        "a push right after a poll waits for the spacing, not the 4 s poll: {wait:?}"
    );
}

/// A command's own push polls at once and stands in for the recheck the
/// command planned. A push from before the command does not.
#[test]
fn a_push_after_a_command_stands_in_for_its_recheck() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.settings.check_for_updates = false;
    app.poll_remote(false);
    app.remote_poll_pending = false;

    for (pushed_ago, stands_in) in [(Duration::ZERO, true), (Duration::from_secs(2), false)] {
        let seq = app.remote_poll_seq;
        app.remote_poll_pending = false;
        app.remote_polled_at = Instant::now() - REMOTE_PUSH_SPACING;
        app.remote_recheck_at = Some(Instant::now() + REMOTE_RECHECK);
        app.remote_pushed_at = Some(Instant::now() - pushed_ago);
        app.tick(&ctx);
        assert_eq!(app.remote_poll_seq, seq + 1, "the push polls at once");
        assert_eq!(app.remote_recheck_at.is_none(), stands_in);
    }
}

/// Slow polls must still update playback during a burst of pushes. A
/// push that arrives after the poll started asks for one follow-up.
#[test]
fn pushed_changes_wait_for_a_slow_poll_and_keep_its_response() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.settings.check_for_updates = false;
    app.poll_remote(false);

    for progress_ms in [1_000, 2_000] {
        let seq = app.remote_poll_seq;
        app.remote_polled_at = Instant::now() - Duration::from_secs(2);
        let pushed = Instant::now();
        for _ in 0..3 {
            app.remote_pushed_at.get_or_insert(pushed);
            app.tick(&ctx);
            assert_eq!(app.remote_poll_seq, seq, "the pending poll still counts");
            assert_eq!(app.remote_pushed_at, Some(pushed));
            assert_eq!(app.remote_push_due(), None, "wait for the response");
            assert_ne!(app.next_pass(), Some(Duration::ZERO), "no timer spin");
        }

        app.handle_api(ApiResponse::PlaybackState {
            seq,
            result: Ok(Some(PlaybackState {
                progress_ms: Some(progress_ms),
                ..Default::default()
            })),
        });
        assert!(!app.remote_poll_pending);
        assert_eq!(
            app.remote.as_ref().unwrap().state.progress_ms,
            Some(progress_ms)
        );
        assert_eq!(app.remote_pushed_at, Some(pushed));

        app.tick(&ctx);
        assert_eq!(app.remote_poll_seq, seq + 1, "one follow-up for the burst");
        assert!(app.remote_poll_pending);
        assert_eq!(app.remote_pushed_at, None);
    }
    app.backend.shutdown();
}

/// A regular poll started after a push already covers it, even if its
/// response takes longer than the push spacing.
#[test]
fn a_poll_started_after_a_push_covers_it() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.settings.check_for_updates = false;
    app.remote_polled_at = Instant::now() - REMOTE_POLL_UNSEEN;
    app.remote_pushed_at = Some(Instant::now());
    app.tick(&ctx);
    let seq = app.remote_poll_seq;
    assert!(app.remote_poll_pending);
    assert_eq!(
        app.remote_pushed_at, None,
        "the regular poll covers the push"
    );

    app.remote_polled_at = Instant::now() - Duration::from_secs(2);
    app.tick(&ctx);
    assert_eq!(app.remote_poll_seq, seq);
    app.handle_api(ApiResponse::PlaybackState {
        seq,
        result: Ok(None),
    });
    app.tick(&ctx);
    assert_eq!(app.remote_poll_seq, seq, "no redundant follow-up");
    assert!(!app.remote_poll_pending);
    app.backend.shutdown();
}

/// An empty or failed read also releases the pending poll, so a newer
/// push gets its follow-up instead of being lost or waiting forever.
#[test]
fn a_push_after_a_poll_retries_after_an_empty_or_failed_response() {
    let ctx = egui::Context::default();
    for result in [
        Ok(None),
        Err(crate::api::ApiError::Network("read failed".into())),
    ] {
        let mut app = headless_app();
        app.auth = AuthStatus::Connected {
            username: "alice".into(),
        };
        app.settings.check_for_updates = false;
        app.poll_remote(false);
        let seq = app.remote_poll_seq;
        app.remote_polled_at = Instant::now() - Duration::from_secs(2);
        app.remote_pushed_at = Some(Instant::now());
        app.tick(&ctx);
        assert_eq!(app.remote_poll_seq, seq);
        app.handle_api(ApiResponse::PlaybackState { seq, result });
        assert!(!app.remote_poll_pending);
        app.tick(&ctx);
        assert_eq!(app.remote_poll_seq, seq + 1);
        assert!(app.remote_poll_pending);
        assert_eq!(app.remote_pushed_at, None);
        app.backend.shutdown();
    }
}
