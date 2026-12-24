use super::*;
use crate::app::testing::*;

/// A pause on another device cancels a play still waiting for this
/// computer's engine, so the engine connecting cannot start it (#1324).
#[test]
fn pausing_another_device_cancels_a_queued_play() {
    let mut app = headless_app();
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(Device {
                id: Some("remote1".into()),
                is_active: true,
                ..Default::default()
            }),
            is_playing: true,
            item: Some(PlayableItem::Track(Track {
                id: Some("playing".into()),
                uri: "spotify:track:playing".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.queued_play = Some(PlayRequest::tracks(vec!["spotify:track:queued".into()]));
    app.set_play_pending(vec!["spotify:track:queued".into()]);
    assert_eq!(app.target(), Target::Remote(Some("remote1".into())));

    app.toggle_play();

    assert!(
        app.queued_play.is_none(),
        "the pause cancels the queued play"
    );
    assert!(
        !app.play_pending("spotify:track:queued"),
        "nothing is left pending for the cancelled request"
    );
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local".into(),
    });
    assert!(
        app.backend.take_remote_play_requests().is_empty(),
        "the engine coming up must not start the cancelled play"
    );
    app.backend.shutdown();
}

#[test]
fn controls_follow_the_device_that_took_over_playback() {
    let mut app = headless_app();
    let state = |device: &str, playing| PlaybackState {
        device: Some(crate::api::models::Device {
            id: Some(device.into()),
            ..Default::default()
        }),
        is_playing: playing,
        ..Default::default()
    };
    app.selected_device = Some("phone".into());
    app.remote = Some(RemoteSnapshot {
        state: state("phone", true),
        received_at: Instant::now(),
    });
    app.check_takeover(Some(&state("speaker", false)));
    assert_eq!(app.selected_device.as_deref(), Some("phone"));
    app.check_takeover(Some(&state("speaker", true)));
    assert_eq!(app.target(), Target::Remote(Some("speaker".into())));
    app.follow_takeover("phone", "other");
    assert_eq!(app.selected_device.as_deref(), Some("speaker"));
    app.backend.shutdown();
}

#[test]
fn a_switch_during_a_transfer_waits_for_confirmation() {
    let mut app = headless_app();
    app.selected_device = Some("phone".into());
    app.transfer_started = Some(Instant::now());
    app.follow_takeover("phone", "speaker");
    assert_eq!(app.selected_device.as_deref(), Some("phone"));
    app.transfer_started = None;
    app.check_takeover(Some(&PlaybackState {
        device: Some(crate::api::models::Device {
            id: Some("speaker".into()),
            ..Default::default()
        }),
        is_playing: true,
        ..Default::default()
    }));
    assert_eq!(app.selected_device.as_deref(), Some("speaker"));
    app.backend.shutdown();
}

/// Another app moving playback to the speaker often reports the speaker
/// paused first. The controls still follow once it plays, and a switch
/// held during a transfer outlives the paused report.
#[test]
fn a_paused_report_between_keeps_the_takeover() {
    let state = |device: &str, playing| PlaybackState {
        device: Some(crate::api::models::Device {
            id: Some(device.into()),
            ..Default::default()
        }),
        is_playing: playing,
        ..Default::default()
    };
    let poll = |app: &mut App, device: &str, playing: bool| {
        app.handle_api(ApiResponse::PlaybackState {
            seq: app.remote_poll_seq,
            result: Ok(Some(state(device, playing))),
        });
    };

    let mut app = headless_app();
    app.selected_device = Some("phone".into());
    poll(&mut app, "phone", true);
    poll(&mut app, "speaker", false);
    assert_eq!(app.selected_device.as_deref(), Some("phone"));
    poll(&mut app, "speaker", true);
    assert_eq!(app.selected_device.as_deref(), Some("speaker"));
    app.backend.shutdown();

    let mut app = headless_app();
    app.selected_device = Some("phone".into());
    app.transfer_started = Some(Instant::now());
    app.follow_takeover("phone", "speaker");
    poll(&mut app, "speaker", false);
    assert_eq!(app.selected_device.as_deref(), Some("phone"));
    app.transfer_started = None;
    poll(&mut app, "speaker", true);
    assert_eq!(app.selected_device.as_deref(), Some("speaker"));
    app.backend.shutdown();
}

/// A poll sent while our own transfer settles may describe playback
/// from before it. Answered after the hold, it does not confirm a
/// switch away from the chosen device; a poll sent after the hold does.
#[test]
fn a_poll_sent_during_a_transfer_does_not_confirm_a_switch() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    let speaker = PlaybackState {
        device: Some(crate::api::models::Device {
            id: Some("speaker".into()),
            ..Default::default()
        }),
        is_playing: true,
        ..Default::default()
    };
    app.transfer_remote("phone".into(), true);
    app.follow_takeover("phone", "speaker");
    app.poll_remote(true);
    app.transfer_started = None;
    app.handle_api(ApiResponse::PlaybackState {
        seq: app.remote_poll_seq,
        result: Ok(Some(speaker.clone())),
    });
    assert_eq!(app.selected_device.as_deref(), Some("phone"));

    app.poll_remote(true);
    app.handle_api(ApiResponse::PlaybackState {
        seq: app.remote_poll_seq,
        result: Ok(Some(speaker)),
    });
    assert_eq!(app.selected_device.as_deref(), Some("speaker"));
    app.backend.shutdown();
}

/// Another app moving playback on right after our own transfer: the
/// switch counts from the device chosen here, even though the poll
/// that reported it playing fell inside the hold.
#[test]
fn a_switch_right_after_a_transfer_counts_from_the_chosen_device() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    let playing = |device: &str| PlaybackState {
        device: Some(crate::api::models::Device {
            id: Some(device.into()),
            ..Default::default()
        }),
        is_playing: true,
        ..Default::default()
    };
    app.selected_device = Some("phone".into());
    app.check_takeover(Some(&playing("phone")));
    app.transfer_remote("speaker".into(), true);
    app.poll_remote(true);
    app.handle_api(ApiResponse::PlaybackState {
        seq: app.remote_poll_seq,
        result: Ok(Some(playing("speaker"))),
    });
    app.transfer_started = None;
    app.poll_remote(true);
    app.handle_api(ApiResponse::PlaybackState {
        seq: app.remote_poll_seq,
        result: Ok(Some(playing("tv"))),
    });
    assert_eq!(app.selected_device.as_deref(), Some("tv"));
    app.backend.shutdown();
}

#[test]
fn a_late_transfer_answer_keeps_the_device_chosen_since() {
    let (_ctx, mut app) = listening_on_soloist("late-transfer-answer");
    app.local_device_id = Some("built-in".into());
    let answer = |app: &mut App| {
        app.handle_api(ApiResponse::Transferred {
            device_id: "own".into(),
            result: Ok(()),
        });
    };
    app.transfer_remote("own".into(), true);
    app.transfer_remote("phone".into(), true);
    answer(&mut app);
    assert_eq!(app.selected_device.as_deref(), Some("phone"));

    app.transfer_remote("own".into(), true);
    app.transfer("built-in".into());
    answer(&mut app);
    assert!(app.selected_device.is_none());

    // A device list that left it out was no choice.
    app.transfer_remote("own".into(), true);
    app.selected_device = None;
    answer(&mut app);
    assert_eq!(app.selected_device.as_deref(), Some("own"));

    app.transfer_remote("own".into(), true);
    app.clear_soloist_target();
    answer(&mut app);
    assert!(app.selected_device.is_none());
    app.backend.shutdown();
}

/// A refused handover keeps controls on a built-in player that is really
/// playing. One that only looks active, its key refused, gets none.
#[test]
fn a_refused_handover_keeps_controls_on_a_playing_built_in_player() {
    let (_ctx, mut app) = listening_on_soloist("soloist-refused-handover");
    app.local_ready = true;
    app.local_device_id = Some("built-in".into());
    for playing in [true, false] {
        app.local = if playing {
            LocalState {
                track: Some(crate::player::LocalTrack {
                    uri: "spotify:track:held".into(),
                    ..Default::default()
                }),
                ..local_playing(1)
            }
        } else {
            local_refusal(1)
        };
        app.transfer_remote("own".into(), true);
        app.handle_api(ApiResponse::Transferred {
            device_id: "own".into(),
            result: Err(crate::api::ApiError::Status {
                status: 502,
                message: "refused".into(),
            }),
        });
        let expected = if playing {
            Target::Local
        } else {
            Target::Remote(Some("own".into()))
        };
        assert_eq!(app.target(), expected);
    }
    app.backend.shutdown();
}

#[test]
fn choosing_a_device_or_signing_out_takes_the_audio_key_banner_away() {
    let ctx = egui::Context::default();
    let mut app = test_app("audio-key-banner-device");
    app.handle_local(local_refusal(1));
    app.apply(Action::PlayOnAnotherDevice, &ctx);
    assert!(app.show_devices, "the device picker opens");
    app.apply(Action::PlayOnAnotherDevice, &ctx);
    assert!(app.show_devices, "and stays open");
    assert!(app.audio_key_banner, "until a device is chosen");
    app.apply(Action::Transfer("phone".into()), &ctx);
    assert!(!app.audio_key_banner);

    app.audio_key_banner = true;
    app.handle_auth(AuthStatus::SignedOut);
    assert!(!app.audio_key_banner);
}

fn echo_dot() -> Device {
    Device {
        id: Some("echo".into()),
        name: "Echo Dot".into(),
        kind: "speaker".into(),
        ..Default::default()
    }
}

fn switch_answer(device: &str, status: Option<u16>) -> ApiResponse {
    ApiResponse::Transferred {
        device_id: device.into(),
        result: match status {
            None => Ok(()),
            Some(status) => Err(crate::api::ApiError::Status {
                status,
                message: "Device not found".into(),
            }),
        },
    }
}

/// An app whose switch to an Echo that went quiet was just refused with
/// 404, as in #1340.
fn app_waking_an_echo() -> App {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local_ready = false;
    app.transfer_remote("echo".into(), true);
    app.backend.take_transfer_requests();
    app.handle_api(switch_answer("echo", Some(404)));
    assert!(app.waking_device.is_some());
    assert!(app.toasts.is_empty(), "nothing is reported yet");
    app
}

fn retry_now(app: &mut App) {
    let waking = app.waking_device.as_mut().expect("a device being woken");
    waking.retry_at = Some(Instant::now());
    app.retry_waking_device(&egui::Context::default());
}

#[test]
fn a_listed_device_refused_as_not_found_is_tried_again() {
    let mut app = app_waking_an_echo();
    for _ in 0..3 {
        app.handle_api(ApiResponse::Devices(Ok(vec![echo_dot()])));
        app.retry_waking_device(&egui::Context::default());
        assert!(
            app.backend.take_transfer_requests().is_empty(),
            "not before the next try is due"
        );
        retry_now(&mut app);
        app.retry_waking_device(&egui::Context::default());
        assert!(
            matches!(
                app.backend.take_transfer_requests().as_slice(),
                [ApiRequest::Transfer { device_id, play: true }] if device_id == "echo"
            ),
            "one try at a time"
        );
        app.handle_api(switch_answer("echo", Some(404)));
    }
    assert!(app.toasts.is_empty());
    assert_eq!(app.target(), Target::Remote(Some("echo".into())));

    app.handle_api(switch_answer("echo", None));
    assert!(app.waking_device.is_none());
    assert_eq!(app.selected_device.as_deref(), Some("echo"));
    assert!(app.toasts.is_empty());
}

/// Two device lists in a row without the device end the wait, and the
/// choice is forgotten as it is for a refused play.
#[test]
fn a_device_that_left_while_waking_is_reported() {
    let mut app = app_waking_an_echo();
    app.handle_api(ApiResponse::Devices(Ok(Vec::new())));
    assert!(app.waking_device.is_some(), "one list can miss it");
    assert_eq!(app.selected_device.as_deref(), Some("echo"));
    // Its next try is on the way when the second list comes.
    retry_now(&mut app);
    app.handle_api(ApiResponse::Devices(Ok(Vec::new())));
    assert!(app.waking_device.is_none());
    assert_eq!(app.selected_device, None);
    assert_eq!(app.toasts.len(), 1);
    app.handle_api(switch_answer("echo", Some(404)));
    assert!(app.waking_device.is_none());
    assert_eq!(app.toasts.len(), 1, "the late answer is not reported");
}

#[test]
fn waking_a_device_ends_after_its_time_and_on_any_other_error() {
    let mut app = app_waking_an_echo();
    app.waking_device.as_mut().unwrap().since = Instant::now() - DEVICE_WAKE_TIMEOUT;
    retry_now(&mut app);
    app.handle_api(switch_answer("echo", Some(404)));
    assert!(app.waking_device.is_none());
    assert_eq!(app.toasts.len(), 1);

    let mut app = app_waking_an_echo();
    retry_now(&mut app);
    app.handle_api(switch_answer("echo", Some(500)));
    assert!(app.waking_device.is_none());
    assert_eq!(app.toasts.len(), 1);

    // A device list that cannot be read says nothing about the device.
    let mut app = app_waking_an_echo();
    app.handle_api(ApiResponse::Devices(Err(crate::api::ApiError::Network(
        "offline".into(),
    ))));
    assert!(app.waking_device.is_some());
    assert!(app.toasts.is_empty());
}

/// Whatever the listener asks for next replaces the switch, so it cannot
/// pull playback back later.
#[test]
fn a_newer_request_ends_the_wait_for_a_waking_device() {
    let mut app = app_waking_an_echo();
    app.transfer("phone".into());
    assert!(app.waking_device.is_none());
    app.handle_api(switch_answer("echo", Some(404)));
    assert!(app.waking_device.is_none());
    assert!(app.toasts.is_empty());
    assert_eq!(app.selected_device.as_deref(), Some("phone"));

    let mut app = app_waking_an_echo();
    app.play_request(PlayRequest::context("spotify:playlist:pl0"), false);
    assert!(app.waking_device.is_none());

    // A song picked before the first answer came.
    let mut app = app_waking_an_echo();
    app.transfer_remote("echo".into(), true);
    app.play_request(PlayRequest::context("spotify:playlist:pl0"), false);
    app.handle_api(switch_answer("echo", Some(404)));
    assert!(app.waking_device.is_none(), "the song itself goes there");

    let mut app = app_waking_an_echo();
    app.reset_data();
    assert!(app.waking_device.is_none());
    app.handle_api(switch_answer("echo", Some(404)));
    assert!(app.waking_device.is_none());
    assert!(app.toasts.is_empty());
}

/// Music started on a phone while an Echo is being woken stays there, seen
/// in a push or in a poll. Where it already played does not end the wait.
#[test]
fn music_started_elsewhere_ends_the_wait_for_a_waking_device() {
    let playing = |device: &str| PlaybackState {
        is_playing: true,
        device: Some(Device {
            id: Some(device.into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let poll = |app: &mut App, device: &str| {
        app.remote_poll_seq += 1;
        let seq = app.remote_poll_seq;
        app.handle_api(ApiResponse::PlaybackState {
            seq,
            result: Ok(Some(playing(device))),
        });
    };
    let waking = || {
        let mut app = headless_app();
        app.auth = AuthStatus::Connected {
            username: "alice".into(),
        };
        app.local_ready = false;
        app.remote = Some(RemoteSnapshot {
            state: playing("tv"),
            received_at: Instant::now(),
        });
        app.transfer_remote("echo".into(), true);
        app.handle_api(switch_answer("echo", Some(404)));
        app.backend.take_transfer_requests();
        assert!(app.waking_device.is_some());
        app
    };
    let ended = |app: &mut App| {
        assert!(app.waking_device.is_none());
        assert_eq!(app.selected_device.as_deref(), Some("phone"));
        app.handle_api(switch_answer("echo", Some(404)));
        app.retry_waking_device(&egui::Context::default());
        assert!(app.backend.take_transfer_requests().is_empty());
        assert!(app.toasts.is_empty());
    };

    let mut app = waking();
    app.stop_waking_for("echo");
    assert!(app.waking_device.is_some(), "the device itself woke");
    app.stop_waking_for("phone");
    ended(&mut app);

    let mut app = waking();
    poll(&mut app, "tv");
    assert!(app.waking_device.is_some(), "it played there all along");
    retry_now(&mut app);
    app.handle_api(switch_answer("echo", Some(404)));
    app.backend.take_transfer_requests();
    poll(&mut app, "tv");
    assert!(app.waking_device.is_some(), "after another try too");
    poll(&mut app, "phone");
    ended(&mut app);
}

/// Another device taking over stops this computer while the last poll
/// still names it, so playback is polled again at once: otherwise Play
/// would pull the music back from the other device.
#[test]
fn a_takeover_by_another_device_is_polled_at_once() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local_ready = true;
    app.local_device_id = Some("this-computer".into());
    let playing = LocalState {
        connected: true,
        playback: Playback::Playing,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:a".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    app.local = playing.clone();
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            is_playing: true,
            item: Some(queued_song("spotify:track:a")),
            device: Some(crate::api::models::Device {
                id: Some("this-computer".into()),
                is_active: true,
                ..Default::default()
            }),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.remote_polled_at = Instant::now();

    app.handle_local(LocalState {
        playback: Playback::Stopped,
        ..playing
    });
    assert!(matches!(app.target(), Target::Local));
    app.poll_remote_if_due();
    assert!(app.remote_poll_pending, "polled at once");
}

/// A 404 right after the device list was rate limited or the server
/// failed is Spotify's answer about that request, not a device the
/// listener failed to choose (#1292).
#[test]
fn a_recent_device_read_failure_names_spotify_in_a_404_hint() {
    let recent = Some(Instant::now() - Duration::from_secs(5));
    let outage = " Spotify is rate limiting requests or having an outage; try again in a moment.";
    let device = " Choose a device from the devices menu first.";
    for failure in [
        DeviceReadFailure::RateLimited,
        DeviceReadFailure::Status(429),
        DeviceReadFailure::Status(502),
    ] {
        assert_eq!(
            remote_error_hint(Some(404), Some(failure), recent, Locale::English),
            outage,
            "{failure:?}"
        );
    }
    for failure in [
        DeviceReadFailure::Network,
        DeviceReadFailure::Other,
        DeviceReadFailure::Status(404),
    ] {
        assert_eq!(
            remote_error_hint(Some(404), Some(failure), recent, Locale::English),
            device,
            "{failure:?}"
        );
    }
    assert_eq!(
        remote_error_hint(
            Some(404),
            Some(DeviceReadFailure::RateLimited),
            Some(Instant::now() - DEVICE_FAILURE_FRESH - Duration::from_secs(1)),
            Locale::English,
        ),
        device,
        "an old failure does not explain a new 404"
    );
    assert_eq!(
        remote_error_hint(Some(404), None, recent, Locale::English),
        device
    );
    assert_eq!(
        remote_error_hint(
            Some(404),
            Some(DeviceReadFailure::RateLimited),
            None,
            Locale::English,
        ),
        device
    );
    assert_eq!(
        remote_error_hint(
            Some(429),
            Some(DeviceReadFailure::RateLimited),
            recent,
            Locale::English,
        ),
        "",
        "a rate limit on the command itself gets no hint"
    );
    assert_eq!(
        remote_error_hint(
            Some(502),
            Some(DeviceReadFailure::Status(502)),
            recent,
            Locale::English,
        ),
        ""
    );
}

#[test]
fn a_device_read_failure_is_remembered_with_its_reason() {
    let mut app = headless_app();
    app.handle_api(ApiResponse::Devices(Err(crate::api::ApiError::RateLimited)));
    assert_eq!(app.devices_failure, Some(DeviceReadFailure::RateLimited));
    assert!(app.devices_failed);
    assert!(app.devices_failed_at.is_some());

    app.handle_api(ApiResponse::Devices(Err(crate::api::ApiError::Status {
        status: 502,
        message: "Bad gateway".into(),
    })));
    assert_eq!(app.devices_failure, Some(DeviceReadFailure::Status(502)));

    app.handle_api(ApiResponse::Devices(Ok(Vec::new())));
    assert_eq!(app.devices_failure, None);
    assert!(!app.devices_failed);
    assert_eq!(app.devices_failed_at, None);
}

/// A manual refresh or a successful read must not carry an old failure
/// into the 404 hint's window.
#[test]
fn a_device_failure_is_fresh_only_inside_its_window() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    let outage = " Spotify is rate limiting requests or having an outage; try again in a moment.";
    let device = " Choose a device from the devices menu first.";
    let hint = |app: &App| {
        remote_error_hint(
            Some(404),
            app.devices_failure,
            app.devices_failed_at,
            app.locale,
        )
    };

    app.handle_api(ApiResponse::Devices(Err(crate::api::ApiError::RateLimited)));
    assert_eq!(hint(&app), outage);

    // Asking for the list again clears the cache time, not the failure.
    app.apply(Action::RefreshDevices, &ctx);
    assert_eq!(app.devices_fetched_at, None);
    assert!(app.devices_failed_at.is_some());
    assert_eq!(hint(&app), outage, "a pending refresh keeps the reason");

    app.devices_failed_at = Some(Instant::now() - DEVICE_FAILURE_FRESH - Duration::from_secs(1));
    assert_eq!(hint(&app), device, "the window closes on its own");

    app.handle_api(ApiResponse::Devices(Ok(Vec::new())));
    assert_eq!(hint(&app), device, "a successful read clears the failure");
    assert_eq!(app.devices_failed_at, None);

    // A new account starts without the old account's failure.
    app.handle_api(ApiResponse::Devices(Err(crate::api::ApiError::RateLimited)));
    app.reset_data();
    assert_eq!(app.devices_failure, None);
    assert_eq!(app.devices_failed_at, None);
    assert!(!app.devices_failed);
}

#[test]
fn shuffle_selected_without_a_device_applies_when_collection_play_starts() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    let remote = app.remote.take().expect("demo remote playback");
    app.local_ready = false;
    app.local_device_id = None;
    app.local_playback = LocalPlayback::Unavailable;
    app.local.connected = false;
    app.selected_device = None;
    app.shuffle_wanted = false;
    assert!(matches!(app.target(), Target::Remote(None)));

    click_collection_action(
        &ctx,
        &mut app,
        "spotify:playlist:pl0",
        egui::pos2(75.0, 24.0),
    );
    assert!(app.playing_context_shuffle());
    assert!(app.remote.is_none(), "Shuffle must not start playback");
    assert!(app.backend.take_remote_play_requests().is_empty());
    assert!(
        app.backend.take_remote_shuffle_requests().is_empty(),
        "without an active device, Shuffle stays pending instead of calling Spotify"
    );
    assert!(
        app.toasts.is_empty(),
        "selecting a pending mode shows no error"
    );

    let playing_context = remote
        .state
        .context
        .as_ref()
        .expect("demo playing context")
        .uri
        .clone();
    assert_ne!(playing_context, "spotify:playlist:pl0");
    app.remote = Some(remote);
    click_collection_action(
        &ctx,
        &mut app,
        "spotify:playlist:pl0",
        egui::pos2(28.0, 28.0),
    );

    let requests = app.backend.take_remote_play_requests();
    assert!(matches!(
        requests.as_slice(),
        [ApiRequest::ShufflePlay { device_id: Some(device), play }]
            if device == "remote1" && play.context_uri.as_deref() == Some("spotify:playlist:pl0")
    ));
    app.backend.shutdown();
}

#[test]
fn shuffle_targets_active_remote_playback_without_a_device_id() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.local_ready = false;
    app.selected_device = None;
    app.shuffle_wanted = false;
    app.remote
        .as_mut()
        .unwrap()
        .state
        .device
        .as_mut()
        .unwrap()
        .id = None;
    assert!(matches!(app.target(), Target::Remote(None)));

    click_collection_action(
        &ctx,
        &mut app,
        "spotify:playlist:pl0",
        egui::pos2(75.0, 24.0),
    );
    assert!(matches!(
        app.backend.take_remote_shuffle_requests().as_slice(),
        [ApiRequest::Remote {
            action: RemoteAction::Shuffle,
            device_id: None,
            flag: true,
            ..
        }]
    ));
    app.backend.shutdown();
}

#[test]
fn a_play_goes_to_remote_playback_without_a_device_id() {
    let mut app = headless_app();
    crate::demo::populate(&mut app);
    app.local_ready = false;
    app.local_playback = LocalPlayback::Unavailable;
    app.selected_device = None;
    app.shuffle_wanted = false;
    app.remote
        .as_mut()
        .unwrap()
        .state
        .device
        .as_mut()
        .unwrap()
        .id = None;
    assert!(matches!(app.target(), Target::Remote(None)));

    app.play_request(PlayRequest::context("spotify:playlist:pl0"), false);
    assert!(matches!(
        app.backend.take_remote_play_requests().as_slice(),
        [ApiRequest::Remote {
            action: RemoteAction::Play,
            device_id: None,
            play: Some(play),
            ..
        }] if play.context_uri.as_deref() == Some("spotify:playlist:pl0")
    ));
    assert!(app.queued_play.is_none());
    assert!(app.toasts.is_empty(), "the device playing is the one asked");

    app.play_request(PlayRequest::context("spotify:playlist:pl0"), true);
    assert!(matches!(
        app.backend.take_remote_play_requests().as_slice(),
        [ApiRequest::ShufflePlay {
            device_id: None,
            ..
        }]
    ));

    // While this computer's player connects, the play waits for it, so
    // a Sonos that refuses the Web API's play still gets it over the
    // session.
    app.shuffle_wanted = false;
    app.local_playback = LocalPlayback::Connecting;
    app.play_request(PlayRequest::context("spotify:playlist:pl0"), false);
    assert!(app.queued_play.is_some());
    assert!(app.backend.take_remote_play_requests().is_empty());
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local-demo".into(),
    });
    assert!(app.queued_play.is_none());
    assert!(matches!(
        app.backend.take_remote_play_requests().as_slice(),
        [ApiRequest::Remote {
            action: RemoteAction::Play,
            device_id: None,
            play: Some(play),
            ..
        }] if play.context_uri.as_deref() == Some("spotify:playlist:pl0")
    ));
    app.backend.shutdown();
}

/// The "Playing on" badge shows the playing device's own icon, so a
/// phone is drawn as a phone rather than as a speaker.
#[test]
fn remote_playback_reports_the_device_kind_for_its_icon() {
    let mut app = headless_app();
    crate::demo::populate(&mut app);
    app.local_ready = false;
    app.frame_now = None;
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.name = "Galaxy S23".into();
    device.kind = "Smartphone".into();

    let now = app.now_playing().unwrap();
    assert!(!now.local);
    assert_eq!(now.device_kind.as_deref(), Some("Smartphone"));
    assert!(matches!(
        crate::ui::devices::device_icon(now.device_kind.as_deref().unwrap()),
        crate::theme::Icon::Smartphone
    ));
    app.backend.shutdown();
}

/// A device chosen hours ago may have left Spotify while the app sat in
/// the tray. Spotify's 404 for a play there is checked against its
/// device list first: a device gone from it is forgotten and the play
/// starts on this computer with no error, while one still listed keeps
/// the choice and the play fails as Spotify said.
#[test]
fn a_play_refused_for_a_departed_device_plays_here() {
    use crate::api::models::Device;
    for (resume, still_listed) in [(false, false), (true, false), (false, true)] {
        let mut app = headless_app();
        crate::demo::populate(&mut app);
        app.remote = None;
        app.local = LocalState {
            connected: true,
            ..Default::default()
        };
        app.local_ready = true;
        app.shuffle_wanted = false;
        app.devices_loading = false;
        app.selected_device = Some("departed-phone".into());
        app.resume_context = None;
        app.resume_track = Some("spotify:track:saved".into());
        app.resume_position_ms = 12_000;
        app.toasts.clear();
        assert_eq!(app.target(), Target::Remote(Some("departed-phone".into())));
        if resume {
            app.toggle_play();
        } else {
            app.play_request(PlayRequest::context("spotify:playlist:pl0"), false);
        }
        assert!(matches!(
            app.backend.take_remote_play_requests().as_slice(),
            [ApiRequest::Remote {
                action: RemoteAction::Play,
                device_id: Some(device),
                ..
            }] if device == "departed-phone"
        ));
        app.backend.take_player_commands();

        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Play,
            result: Err(crate::api::ApiError::Status {
                status: 404,
                message: "Device not found".into(),
            }),
        });
        assert!(app.toasts.is_empty(), "no error before the list");
        assert!(app.devices_loading, "the 404 asks for the device list");

        let listed = if still_listed {
            vec![Device {
                id: Some("departed-phone".into()),
                name: "Phone".into(),
                ..Default::default()
            }]
        } else {
            Vec::new()
        };
        app.handle_api(ApiResponse::Devices(Ok(listed)));
        let loads: Vec<_> = app
            .backend
            .take_player_commands()
            .into_iter()
            .filter_map(|command| match command {
                PlayerCommand::Load(spec) => Some(spec),
                _ => None,
            })
            .collect();
        if still_listed {
            assert_eq!(app.selected_device.as_deref(), Some("departed-phone"));
            assert!(loads.is_empty(), "a listed device keeps the play");
            assert_eq!(app.toasts.len(), 1, "the play fails as Spotify said");
            assert!(app.toasts[0].message.contains("Device not found"));
        } else {
            assert_eq!(app.selected_device, None);
            assert!(app.toasts.is_empty(), "{:?}", app.toasts[0].message);
            assert_eq!(loads.len(), 1, "the play starts on this computer");
            // The built-in player loads a lone song as its own context.
            let context = loads[0].context_uri.as_deref();
            if resume {
                assert_eq!(context, Some("spotify:track:saved"));
                assert_eq!(loads[0].position_ms, 12_000);
            } else {
                assert_eq!(context, Some("spotify:playlist:pl0"));
            }
            assert!(app.backend.take_remote_play_requests().is_empty());
        }
        app.backend.shutdown();
    }
}

/// With Soloist as this computer's player, a play for a departed device
/// goes to Soloist, never to the built-in player beside it. Soloist's
/// own 404 is told rather than sent round again.
#[test]
fn a_play_refused_for_a_departed_device_plays_on_soloist() {
    for (chosen, plays_on_soloist) in [("departed-phone", true), ("own-soloist", false)] {
        let mut app = headless_app();
        crate::demo::populate(&mut app);
        app.remote = None;
        app.local = LocalState {
            connected: true,
            ..Default::default()
        };
        app.local_ready = true;
        app.shuffle_wanted = false;
        app.devices_loading = false;
        app.settings.soloist_enabled = true;
        app.soloist_status = crate::soloist::Status::Ready {
            name: "owned".into(),
            version: "test".into(),
            expires: u64::MAX,
        };
        app.soloist_device_id = Some("own-soloist".into());
        app.selected_device = Some(chosen.into());
        app.toasts.clear();
        app.play_request(PlayRequest::context("spotify:playlist:pl0"), false);
        assert_eq!(app.backend.take_remote_play_requests().len(), 1);
        app.backend.take_player_commands();

        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Play,
            result: Err(crate::api::ApiError::Status {
                status: 404,
                message: "Device not found".into(),
            }),
        });
        app.handle_api(ApiResponse::Devices(Ok(Vec::new())));

        assert_eq!(app.selected_device.as_deref(), Some("own-soloist"));
        assert!(
            !app.backend
                .take_player_commands()
                .iter()
                .any(|command| matches!(command, PlayerCommand::Load(_))),
            "{chosen}: the built-in player stays silent"
        );
        let requests = app.backend.take_remote_play_requests();
        if plays_on_soloist {
            assert!(
                matches!(
                    requests.as_slice(),
                    [ApiRequest::Remote {
                        action: RemoteAction::Play,
                        device_id: Some(device),
                        play: Some(play),
                        ..
                    }] if device == "own-soloist"
                        && play.context_uri.as_deref() == Some("spotify:playlist:pl0")
                ),
                "{requests:?}"
            );
            assert!(app.toasts.is_empty());
        } else {
            assert!(requests.is_empty(), "{requests:?}");
            assert_eq!(app.toasts.len(), 1);
        }
        app.backend.shutdown();
    }
}

#[test]
fn an_old_device_error_cannot_redirect_a_new_play_or_transfer() {
    let mut app = headless_app();
    app.remember_remote_play(Some("phone"), None);
    assert!(app.play_sent.is_some());
    app.remember_remote_play(Some("speaker"), None);
    assert!(app.play_sent.is_none());
    app.gone_device_check = Some(GoneDeviceCheck {
        play: PlaySent {
            device: "phone".into(),
            request: None,
        },
        error: crate::api::ApiError::Status {
            status: 404,
            message: "Device not found".into(),
        },
    });
    app.transfer_remote("speaker".into(), false);
    assert!(app.gone_device_check.is_none());
    app.backend.shutdown();
}

/// Next, Previous or a network receiver chosen while a refused play
/// waits for the device list replaces that play: it never starts here
/// once the list shows the device gone.
#[test]
fn a_newer_choice_drops_the_play_waiting_for_the_device_list() {
    for step in ["next", "previous", "receiver"] {
        let mut app = headless_app();
        crate::demo::populate(&mut app);
        app.remote = None;
        app.local = LocalState {
            connected: true,
            ..Default::default()
        };
        app.local_ready = true;
        app.shuffle_wanted = false;
        app.devices_loading = false;
        app.selected_device = Some("departed-phone".into());
        app.play_request(PlayRequest::context("spotify:playlist:pl0"), false);
        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Play,
            result: Err(crate::api::ApiError::Status {
                status: 404,
                message: "Device not found".into(),
            }),
        });
        assert!(app.gone_device_check.is_some(), "{step}");
        app.backend.take_player_commands();

        let ctx = egui::Context::default();
        let action = match step {
            "next" => Action::Next,
            "previous" => Action::Previous,
            _ => Action::ActivateReceiver(Box::new(crate::zeroconf::Receiver {
                name: "Room".into(),
                device_id: Some(crate::cast::device_id("Room")),
                address: "192.0.2.1".parse().unwrap(),
                port: 8009,
                path: "/".into(),
                cast: true,
            })),
        };
        app.apply(action, &ctx);
        app.handle_api(ApiResponse::Devices(Ok(Vec::new())));
        let loads = app
            .backend
            .take_player_commands()
            .into_iter()
            .filter(|command| matches!(command, PlayerCommand::Load(_)))
            .count();
        assert_eq!(loads, 0, "{step}: the held play stays unplayed");
        assert!(app.gone_device_check.is_none(), "{step}");
        app.backend.shutdown();
    }
}

/// Spotify device responses update the control snapshot.
#[test]
fn a_device_list_reaches_the_slot_when_spotify_answers() {
    // #given
    let mut app = headless_app();
    let slot = std::sync::Arc::new(std::sync::Mutex::new(
        crate::single_instance::NO_DEVICES.to_owned(),
    ));
    app.control_devices = Some(std::sync::Arc::clone(&slot));
    app.control_devices_stale = false;

    // #when
    app.handle_api(ApiResponse::Devices(Ok(vec![Device {
        id: Some("abc123".to_owned()),
        name: "Kitchen\tspeaker".to_owned(),
        kind: "Speaker".to_owned(),
        is_active: true,
        ..Device::default()
    }])));
    app.sync_media_controls(&egui::Context::default());

    // #then
    let written = slot.lock().expect("the slot").clone();
    assert_eq!(
        written, r#"[{"active":true,"id":"abc123","kind":"Speaker","name":"Kitchen\tspeaker"}]"#,
        "a name is carried whole, tab and all, because JSON escapes it \
             where the tab-separated snapshot could not"
    );
    // Written once and not again until the next answer.
    assert!(!app.control_devices_stale);
}
