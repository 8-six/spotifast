use super::*;
use crate::app::testing::*;

#[test]
fn soloist_plays_liked_songs_as_a_list_from_the_chosen_song() {
    let loaded = ["spotify:track:a", "spotify:track:b", "spotify:track:c"];
    let request =
        PlayRequest::context("spotify:user:me:collection").starting_at_uri("spotify:track:b");
    let got = liked_songs_as_list(request, &loaded, 0);
    assert_eq!(got.context_uri, None);
    assert_eq!(got.uris, loaded);
    // Named, so a shuffled play still starts on the chosen song.
    assert_eq!(got.offset_uri.as_deref(), Some("spotify:track:b"));
    assert_eq!(got.offset_position, None);

    let at_position = PlayRequest::context("spotify:user:me:collection").starting_at_index(12);
    assert_eq!(
        liked_songs_as_list(at_position, &loaded, 10)
            .offset_uri
            .as_deref(),
        Some("spotify:track:c")
    );

    let from_top = liked_songs_as_list(
        PlayRequest::context("spotify:user:me:collection"),
        &loaded,
        0,
    );
    assert_eq!(from_top.uris.len(), 3);
    // No song chosen: none is named, so a shuffled play starts anywhere
    // rather than always on the newest like.
    assert_eq!(from_top.offset_uri, None);
    assert_eq!(from_top.offset_position, None);
}

#[test]
fn soloist_liked_songs_list_keeps_an_unloaded_song_and_other_contexts() {
    let loaded = ["spotify:track:a"];
    let unloaded =
        PlayRequest::context("spotify:user:me:collection").starting_at_uri("spotify:track:z");
    assert_eq!(
        liked_songs_as_list(unloaded, &loaded, 0).uris,
        vec!["spotify:track:z"]
    );

    let playlist = PlayRequest::context("spotify:playlist:p").starting_at_uri("spotify:track:a");
    let got = liked_songs_as_list(playlist, &loaded, 0);
    assert_eq!(got.context_uri.as_deref(), Some("spotify:playlist:p"));
    assert!(got.uris.is_empty());

    // A song that is not a track is never sent on its own.
    let episode =
        PlayRequest::context("spotify:user:me:collection").starting_at_uri("spotify:episode:e");
    let got = liked_songs_as_list(episode, &loaded, 0);
    assert_eq!(got.uris, ["spotify:track:a"]);
    assert_eq!(got.offset_uri, None);

    // Nothing loaded and no song named: the request goes as it came.
    let nothing = liked_songs_as_list(PlayRequest::context("spotify:user:me:collection"), &[], 0);
    assert_eq!(
        nothing.context_uri.as_deref(),
        Some("spotify:user:me:collection")
    );
    assert!(nothing.uris.is_empty());
}

#[test]
fn soloist_liked_songs_list_keeps_the_position_and_resolves_rows() {
    // A resumed song keeps where it was.
    let loaded = ["spotify:track:a", "spotify:track:b"];
    let mut resumed =
        PlayRequest::context("spotify:user:me:collection").starting_at_uri("spotify:track:b");
    resumed.position_ms = 45_000;
    let got = liked_songs_as_list(resumed, &loaded, 0);
    assert_eq!(got.position_ms, 45_000);
    assert_eq!(got.offset_uri.as_deref(), Some("spotify:track:b"));
    let mut alone =
        PlayRequest::context("spotify:user:me:collection").starting_at_uri("spotify:track:z");
    alone.position_ms = 1_000;
    assert_eq!(liked_songs_as_list(alone, &loaded, 0).position_ms, 1_000);

    // Positions count every row, songs or not.
    let mixed = ["spotify:track:a", "spotify:local:x", "spotify:track:b"];
    let at = PlayRequest::context("spotify:user:me:collection").starting_at_index(2);
    let got = liked_songs_as_list(at, &mixed, 0);
    assert_eq!(got.uris, ["spotify:track:a", "spotify:track:b"]);
    assert_eq!(got.offset_uri.as_deref(), Some("spotify:track:b"));

    // A position past the loaded rows, before them, or on a row that is
    // not a song still sends the list rather than the context, naming
    // no song.
    for (position, base_offset) in [(7, 0), (1, 0), (3, 10)] {
        let at = PlayRequest::context("spotify:user:me:collection").starting_at_index(position);
        let got = liked_songs_as_list(at, &mixed, base_offset);
        assert_eq!(got.context_uri, None);
        assert_eq!(got.uris.len(), 2);
        assert_eq!(got.offset_uri, None);
    }
}

#[test]
fn soloist_liked_songs_list_keeps_the_whole_library() {
    let all: Vec<String> = (0..600).map(|i| format!("spotify:track:{i}")).collect();
    let many: Vec<&str> = all.iter().map(String::as_str).collect();

    // More than the old 500 cap: every song is sent, before and after
    // the chosen one, so a shuffle can reach the whole library.
    let middle =
        PlayRequest::context("spotify:user:me:collection").starting_at_uri("spotify:track:300");
    let got = liked_songs_as_list(middle, &many, 0);
    assert_eq!(got.context_uri, None);
    assert_eq!(got.uris.len(), 600);
    assert_eq!(got.uris, all);
    assert_eq!(got.offset_uri.as_deref(), Some("spotify:track:300"));
    assert_eq!(got.offset_position, None);

    // A chosen position also keeps the whole list and names its song.
    let at = PlayRequest::context("spotify:user:me:collection").starting_at_index(300);
    let got = liked_songs_as_list(at, &many, 0);
    assert_eq!(got.uris, all);
    assert_eq!(got.offset_uri.as_deref(), Some("spotify:track:300"));

    // Near the end the list is not moved back or shortened.
    let late =
        PlayRequest::context("spotify:user:me:collection").starting_at_uri("spotify:track:590");
    let got = liked_songs_as_list(late, &many, 0);
    assert_eq!(got.uris, all);
    assert_eq!(got.offset_uri.as_deref(), Some("spotify:track:590"));

    // No chosen song: the whole list still plays in order when shuffle
    // is off, with no offset so a shuffled play can start anywhere.
    let from_top =
        liked_songs_as_list(PlayRequest::context("spotify:user:me:collection"), &many, 0);
    assert_eq!(from_top.uris, all);
    assert_eq!(from_top.uris[0], "spotify:track:0");
    assert_eq!(from_top.offset_uri, None);
}

/// A pause during Soloist recovery cancels a queued play even while the
/// verification guard holds other playback commands (#1324).
#[test]
fn a_soloist_recovery_pause_cancels_a_queued_play() {
    use crate::soloist::{Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-cancel-queued");
    app.on_soloist(Update::Status(Status::Starting));
    assert!(app.soloist_waiting());
    app.track_cache.insert(
        "held".into(),
        Track {
            id: Some("held".into()),
            uri: "spotify:track:held".into(),
            name: "Held".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    app.apply(
        Action::PlayUris {
            uris: vec!["spotify:track:held".into()],
            index: 0,
        },
        &ctx,
    );
    assert!(app.queued_play.is_some());
    assert!(app.now_playing().is_some_and(|now| now.playing));
    app.soloist_resume = true;

    app.apply(Action::TogglePlay, &ctx);

    assert!(
        app.queued_play.is_none(),
        "the pause cancels the queued play"
    );
    assert!(!app.any_play_pending());
    assert!(
        !app.soloist_resume,
        "the pause clears the recovery resume intent"
    );

    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.bind_soloist_device();
    assert!(
        app.backend.take_transfer_requests().is_empty(),
        "the later bind must not restart the cancelled playback"
    );
    assert!(app.backend.take_remote_play_requests().is_empty());
    app.backend.shutdown();
}

/// Without a queued play, Soloist recovery still keeps Pause guarded so
/// nothing plays before verification finishes (#1324).
#[test]
fn a_soloist_recovery_pause_stays_guarded_without_a_queued_play() {
    use crate::soloist::{Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-toggle-guarded");
    app.on_soloist(Update::Status(Status::Starting));
    app.resume_track = Some("spotify:track:restored".into());
    assert!(app.soloist_waiting());

    app.apply(Action::TogglePlay, &ctx);

    assert!(
        app.queued_play.is_none(),
        "the guard still holds the command"
    );
    assert!(app.resume_load.is_none());
    assert!(app.toasts.is_empty());
    app.backend.shutdown();
}

/// While Soloist recovers and the remote song is paused, Play on the
/// transport cancels the queued album without playing the paused song
/// or leaving it for the later bind (#1324).
#[test]
fn a_soloist_recovery_play_cancels_a_queued_album_without_playing() {
    use crate::soloist::{Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-queued-album-paused");
    app.on_soloist(Update::Status(Status::Starting));
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(Device {
                id: Some("phone".into()),
                is_active: true,
                ..Default::default()
            }),
            is_playing: false,
            item: Some(PlayableItem::Track(Track {
                id: Some("phone".into()),
                uri: "spotify:track:phone".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.apply(
        Action::PlayContext {
            uri: "spotify:album:uncached".into(),
            offset_uri: None,
            offset_index: None,
        },
        &ctx,
    );
    assert!(app.queued_play.is_some());
    assert!(!app.now_playing().is_some_and(|now| now.playing));

    app.apply(Action::TogglePlay, &ctx);

    assert!(app.queued_play.is_none(), "the queued album is cancelled");
    assert!(!app.any_play_pending());
    assert!(app.backend.take_remote_play_requests().is_empty());
    assert!(
        app.optimistic_playing.is_none(),
        "no play was sent to the paused remote song"
    );

    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.bind_soloist_device();
    assert!(app.backend.take_transfer_requests().is_empty());
    assert!(app.backend.take_remote_play_requests().is_empty());
    app.backend.shutdown();
}

/// While Soloist recovers and the remote song is playing, Pause still
/// reaches the remote player after cancelling the queued album (#1324).
#[test]
fn a_soloist_recovery_pause_still_pauses_a_playing_remote_song() {
    use crate::soloist::{Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-queued-album-playing");
    app.on_soloist(Update::Status(Status::Starting));
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(Device {
                id: Some("phone".into()),
                is_active: true,
                ..Default::default()
            }),
            is_playing: true,
            item: Some(PlayableItem::Track(Track {
                id: Some("phone".into()),
                uri: "spotify:track:phone".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.apply(
        Action::PlayContext {
            uri: "spotify:album:uncached".into(),
            offset_uri: None,
            offset_index: None,
        },
        &ctx,
    );
    assert!(app.queued_play.is_some());
    assert!(app.now_playing().is_some_and(|now| now.playing));

    app.apply(Action::TogglePlay, &ctx);

    assert!(app.queued_play.is_none(), "the queued album is cancelled");
    assert!(app.any_play_pending(), "the remote pause stays pending");
    assert!(app.backend.take_remote_play_requests().is_empty());
    assert!(
        app.optimistic_playing.is_some_and(|(playing, _)| !playing),
        "the remote Pause path ran"
    );
    app.backend.shutdown();
}

#[test]
fn soloist_verification_blocks_playback_until_binding_and_after_failure() {
    use crate::soloist::{Status, Update};
    let mut app = test_app("soloist-verification");
    let ctx = egui::Context::default();
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.settings.soloist_enabled = true;
    app.local_ready = true; // A saved librespot grant must not bypass the check.
    let ready = Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    };
    for status in [
        Status::Off,
        Status::Starting,
        Status::Downloading {
            received: 1,
            total: 2,
        },
        Status::Pairing {
            name: "owned".into(),
            version: "test".into(),
        },
        ready.clone(),
        Status::NeedsKey,
        Status::Failed(crate::soloist::Failure::InvalidKey),
    ] {
        app.on_soloist(Update::Status(status));
        assert!(app.soloist_waiting());
        app.queued_play = Some(PlayRequest::tracks(vec!["spotify:track:old".into()]));
        app.replay_queued_play();
        for action in [
            Action::PlayUris {
                uris: vec!["spotify:track:test".into()],
                index: 0,
            },
            Action::PlayFromRow {
                context: RowContext::Uris(vec!["spotify:track:test".into()].into()),
                uri: "spotify:track:test".into(),
                index: 0,
            },
            Action::TogglePlay,
            Action::Next,
            Action::Previous,
            Action::Transfer("other".into()),
            Action::ToggleShuffle,
        ] {
            app.apply(action, &ctx);
        }
        assert!(app.intent_track.is_none());
        assert!(app.played_row.is_none());
        assert!(!app.any_play_pending());
        assert!(app.optimistic_playing.is_none());
        assert!(app.selected_device.is_none());
        assert!(!app.shuffle_wanted);
        assert!(app.backend.take_remote_play_requests().is_empty());
    }
    app.on_soloist(Update::Status(ready));
    assert_eq!(app.soloist_wait_message(), "Verifying Soloist…");
    app.devices = vec![Device {
        id: Some("own".into()),
        name: "owned".into(),
        ..Default::default()
    }];
    app.bind_soloist_device();
    assert!(!app.soloist_waiting());
    app.apply(Action::ToggleShuffle, &ctx);
    assert!(app.shuffle_wanted);
    app.on_soloist(Update::Status(Status::Starting));
    assert!(app.soloist_waiting());
    app.apply(Action::Open(Page::Settings), &ctx);
    assert_eq!(app.page(), &Page::Settings);
    app.apply(Action::SetSoloist(false), &ctx);
    assert!(!app.soloist_waiting());
    app.backend.shutdown();
}

#[test]
fn soloist_audio_capability_is_cleared_on_restart_and_disable() {
    use crate::soloist::{Status, Update};
    let mut app = test_app("soloist-audio-capability");
    app.backend.set_offline(true);
    app.settings.soloist_enabled = true;
    assert!(!app.audio_processing_available());
    app.on_soloist(Update::Audio(true));
    assert!(
        !app.soloist_audio,
        "an unready child cannot enable processing"
    );
    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.on_soloist(Update::Audio(true));
    assert!(app.visualizers_available());
    assert_eq!(
        app.audio_processing_available(),
        !cfg!(target_os = "windows")
    );
    app.on_soloist(Update::Status(Status::Starting));
    assert!(!app.audio_processing_available());
    assert!(!app.visualizers_available());
    app.settings.soloist_enabled = false;
    app.on_soloist(Update::Audio(true));
    assert!(
        !app.soloist_audio,
        "late events cannot restore a stopped route"
    );
    assert!(
        app.audio_processing_available(),
        "built-in player remains available"
    );
    app.backend.shutdown();
}

/// librespot connects before Soloist and may take the last session over
/// by itself. Spotify then reports the built-in player as playing, even
/// while it refuses the song's key and the engine never names a track.
#[test]
fn soloist_takes_over_what_the_built_in_player_resumed_by_itself() {
    use crate::soloist::{Status, Update};
    for (device, hands_over) in [("built-in", true), ("phone", false)] {
        let (ctx, mut app) = listening_on_soloist("soloist-over-built-in");
        app.on_soloist(Update::Status(Status::Starting));
        app.local_ready = true;
        app.local_device_id = Some("built-in".into());
        app.local = LocalState {
            connected: true,
            ..local_refusal(0)
        };
        app.selected_device = None;
        app.remote = Some(RemoteSnapshot {
            state: PlaybackState {
                device: Some(Device {
                    id: Some(device.into()),
                    ..Default::default()
                }),
                is_playing: true,
                ..Default::default()
            },
            received_at: Instant::now(),
        });
        app.backend.take_transfer_requests();
        app.backend.take_player_commands();
        app.on_soloist(Update::Status(Status::Ready {
            name: "owned".into(),
            version: "test".into(),
            expires: u64::MAX,
        }));
        app.devices = vec![Device {
            id: Some("own".into()),
            name: "owned".into(),
            ..Default::default()
        }];
        app.bind_soloist_device();

        let transfers = app.backend.take_transfer_requests();
        if hands_over {
            assert!(
                matches!(transfers.as_slice(), [ApiRequest::Transfer { device_id, play: true }] if device_id == "own"),
                "{transfers:?}"
            );
            app.apply(
                Action::PlayUris {
                    uris: vec!["spotify:track:chosen".into()],
                    index: 0,
                },
                &ctx,
            );
            let plays = app.backend.take_remote_play_requests();
            assert!(
                matches!(plays.as_slice(), [ApiRequest::Remote { device_id: Some(id), .. }] if id == "own"),
                "{plays:?}"
            );
            assert!(app.backend.take_player_commands().is_empty());
        } else {
            assert!(transfers.is_empty(), "{transfers:?}");
            assert_eq!(app.target(), Target::Remote(Some("phone".into())));
        }
        app.backend.shutdown();
    }
}

/// The engine can still hold a song after a phone has taken over.
#[test]
fn binding_soloist_leaves_a_phone_s_song_alone_while_the_engine_holds_a_song() {
    for is_playing in [true, false] {
        let (_ctx, mut app) = listening_on_soloist("soloist-phone-over-held-song");
        app.soloist_device_id = None;
        app.selected_device = None;
        app.local_ready = true;
        app.local_device_id = Some("built-in".into());
        app.local = LocalState {
            connected: true,
            track: Some(crate::player::LocalTrack {
                uri: "spotify:track:held".into(),
                ..Default::default()
            }),
            ..local_playing(1)
        };
        app.remote = Some(RemoteSnapshot {
            state: PlaybackState {
                device: Some(Device {
                    id: Some("phone".into()),
                    ..Default::default()
                }),
                is_playing,
                item: Some(queued_song("spotify:track:phone")),
                ..Default::default()
            },
            received_at: Instant::now(),
        });
        app.backend.take_transfer_requests();
        app.bind_soloist_device();
        assert_eq!(app.soloist_device_id.as_deref(), Some("own"));
        let transfers = app.backend.take_transfer_requests();
        assert!(transfers.is_empty(), "{transfers:?}");
        assert!(app.selected_device.is_none());
        app.backend.shutdown();
    }
}

/// Spotify's device list can leave a quiet Soloist out, which drops the
/// selection but not the running player.
#[test]
fn a_bound_soloist_is_the_fallback_instead_of_the_built_in_player() {
    let (_ctx, mut app) = listening_on_soloist("soloist-fallback");
    app.local_ready = true;
    app.local_device_id = Some("built-in".into());
    app.selected_device = None;
    app.remote = None;
    assert_eq!(app.target(), Target::Remote(Some("own".into())));

    // Play starts the remembered song there, not a bare play command
    // that Soloist has nothing to resume with.
    app.resume_track = Some("spotify:track:remembered".into());
    app.resume_position_ms = 65_000;
    app.backend.take_remote_play_requests();
    app.toggle_play();
    let plays = app.backend.take_remote_play_requests();
    assert!(
        matches!(
            plays.as_slice(),
            [ApiRequest::Remote { device_id: Some(id), play: Some(play), .. }]
                if id == "own"
                    && play.uris == ["spotify:track:remembered"]
                    && play.position_ms == 65_000
        ),
        "{plays:?}"
    );

    // So does the song Spotify last saw paused on the built-in player.
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(Device {
                id: Some("built-in".into()),
                ..Default::default()
            }),
            item: Some(queued_song("spotify:track:paused")),
            progress_ms: Some(30_000),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.selected_device = None;
    app.toggle_play();
    let plays = app.backend.take_remote_play_requests();
    assert!(
        matches!(
            plays.as_slice(),
            [ApiRequest::Remote { device_id: Some(id), play: Some(play), .. }]
                if id == "own"
                    && play.uris == ["spotify:track:paused"]
                    && play.position_ms == 30_000
        ),
        "{plays:?}"
    );
    // One paused on Soloist itself only needs the plain command.
    if let Some(device) = app.remote.as_mut().and_then(|r| r.state.device.as_mut()) {
        device.id = Some("own".into());
    }
    app.toggle_play();
    let plays = app.backend.take_remote_play_requests();
    assert!(
        plays
            .iter()
            .all(|request| matches!(request, ApiRequest::Remote { play: None, .. })),
        "{plays:?}"
    );
    app.remote = None;

    // The built-in player, when asked for, is no fallback.
    app.transfer("built-in".into());
    assert_eq!(app.target(), Target::Local);
    app.local_transfer_sequence = None;

    app.clear_soloist_target();
    assert_eq!(app.target(), Target::Local);
    app.backend.shutdown();
}

fn soloist_is_due(app: &mut App, ctx: &egui::Context) {
    app.soloist_retry_at = Some(Instant::now());
    app.retry_soloist_when_due(ctx);
}

/// The report behind the banner: a player that stopped put a returning
/// listener on the setup page, with its key field, and nothing came back.
#[test]
fn a_stopped_soloist_never_returns_a_finished_listener_to_setup() {
    // Windows ARM has no Soloist, so no setup to show.
    if !crate::soloist::install::supported() {
        return;
    }
    use crate::soloist::{Failure, Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-stops");
    for failure in [
        Failure::Stopped,
        Failure::Unstable,
        Failure::AudioLost,
        Failure::KeyStore,
        Failure::Expired,
        Failure::BadBuild,
    ] {
        app.on_soloist(Update::Status(Status::Failed(failure)));
        assert_eq!(app.soloist_view(), SoloistView::App);
        assert!(!app.show_soloist_onboarding());
    }
    app.on_soloist(Update::Status(Status::NeedsKey));
    assert_eq!(app.soloist_view(), SoloistView::App);
    app.on_soloist(Update::Status(Status::Pairing {
        name: "owned".into(),
        version: "test".into(),
    }));
    assert_eq!(app.soloist_view(), SoloistView::App);
    assert_eq!(
        app.soloist_onboarding,
        crate::settings::SoloistOnboarding::Complete
    );
    // Only the listener's own choice opens setup again.
    app.apply(Action::StartSoloistSetup, &ctx);
    assert_eq!(app.soloist_view(), SoloistView::Setup);
    app.backend.shutdown();
}

#[test]
fn a_stopped_soloist_restarts_by_itself_a_few_times_then_asks() {
    use crate::soloist::{Failure, Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-restarts");
    for _ in 0..SOLOIST_RETRIES.len() {
        app.on_soloist(Update::Status(Status::Failed(Failure::Stopped)));
        assert!(app.soloist_recovering(), "a restart is scheduled");
        soloist_is_due(&mut app, &ctx);
        assert!(matches!(app.soloist_status, Status::Starting));
    }
    app.on_soloist(Update::Status(Status::Failed(Failure::Stopped)));
    assert!(app.soloist_retry_at.is_none(), "out of tries");
    assert!(!app.soloist_recovering());
    app.apply(Action::RetrySoloist, &ctx);
    assert!(matches!(app.soloist_status, Status::Starting));
    app.on_soloist(Update::Status(Status::Failed(Failure::Stopped)));
    assert!(app.soloist_retry_at.is_some(), "Try again starts afresh");
    app.backend.shutdown();
}

/// Restarting cannot fix these, and retrying a key store only nags.
#[test]
fn soloist_failures_that_need_the_listener_do_not_restart() {
    use crate::soloist::{Failure, Status, Update};
    let (_ctx, mut app) = listening_on_soloist("soloist-no-restart");
    for failure in [
        Failure::KeyStore,
        Failure::InvalidKey,
        Failure::Expired,
        Failure::BadBuild,
    ] {
        app.on_soloist(Update::Status(Status::Failed(failure)));
        assert!(app.soloist_retry_at.is_none());
    }
    app.backend.shutdown();
}

/// During setup a failure is for reading, except a sign-in Spotify is
/// still verifying: that passes by itself (#1137).
#[test]
fn setup_waits_out_an_unverified_sign_in_but_not_other_failures() {
    // Windows ARM has no Soloist, so no setup to show.
    if !crate::soloist::install::supported() {
        return;
    }
    use crate::soloist::{Failure, Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-setup-failure");
    app.apply(Action::StartSoloistSetup, &ctx);
    app.on_soloist(Update::Status(Status::Failed(Failure::Stopped)));
    assert!(app.soloist_retry_at.is_none());
    assert_eq!(app.soloist_view(), SoloistView::Setup);
    app.on_soloist(Update::Status(Status::Failed(Failure::NotSignedIn)));
    assert!(app.soloist_retry_at.is_some());
    app.backend.shutdown();
}

/// Spotify's device list leaves a quiet Soloist out now and then. That
/// dropped the verified device, and with it the whole app.
#[test]
fn a_short_device_list_does_not_unbind_a_running_soloist() {
    let (_ctx, mut app) = listening_on_soloist("soloist-short-list");
    app.devices.clear();
    app.bind_soloist_device();
    assert_eq!(app.soloist_device_id.as_deref(), Some("own"));
    assert!(!app.soloist_waiting());
    app.backend.shutdown();
}

/// The list asked for as Soloist signs in comes back without it.
#[test]
fn a_soloist_that_just_signed_in_is_looked_for_again_soon() {
    use crate::soloist::{Status, Update};
    let ctx = egui::Context::default();
    let mut app = test_app("soloist-device-retry");
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.settings.soloist_enabled = true;
    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.devices_loading = false;
    app.devices_fetched_at = Some(Instant::now());
    assert!(
        app.next_pass()
            .is_some_and(|due| due <= SOLOIST_DEVICE_RETRY)
    );
    app.devices_fetched_at = Some(Instant::now() - SOLOIST_DEVICE_RETRY * 2);
    assert_eq!(app.next_pass(), Some(Duration::ZERO));
    app.tick(&ctx);
    assert!(app.devices_loading);
    assert_ne!(app.next_pass(), Some(Duration::ZERO), "no timer spin");
    // A song chosen once the app opens waits on this look.
    app.devices_loading = false;
    app.soloist_status_at = Instant::now() - SOLOIST_LOADING_GRACE;
    app.tick(&ctx);
    assert!(app.devices_loading);
    // A list that cannot be read is not asked for once a second, which
    // would stack up one error toast after another.
    app.handle_api(ApiResponse::Devices(Err(crate::api::ApiError::Network(
        "down".into(),
    ))));
    assert!(!app.devices_loading);
    app.devices_fetched_at = Some(Instant::now() - SOLOIST_DEVICE_RETRY * 2);
    app.tick(&ctx);
    assert!(!app.devices_loading, "a failed read waits the usual time");
    app.devices_fetched_at = None;
    app.tick(&ctx);
    assert!(app.devices_loading);
    app.handle_api(ApiResponse::Devices(Ok(Vec::new())));
    // Past the grace, a player Spotify is slow to list gets the usual pace.
    app.devices_loading = false;
    app.soloist_status_at = Instant::now() - SOLOIST_PAIRING_GRACE;
    app.tick(&ctx);
    assert!(!app.devices_loading);
    app.backend.shutdown();
}

/// Soloist cannot load Liked Songs as a context (#1464): it gets the
/// loaded songs as a list, starting on the chosen one. Another device
/// keeps the context.
#[test]
fn soloist_gets_liked_songs_as_a_list_and_other_devices_the_context() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-list");
    app.library.liked.items = liked_rows(&["spotify:track:a", "spotify:track:b"]);
    app.library.liked.loaded_once = true;
    app.library.liked.total = Some(2);
    app.library.liked.next_offset = None;
    let liked = crate::link::liked_songs_uri("listener");
    let play_b = || Action::PlayContext {
        uri: liked.clone(),
        offset_uri: Some("spotify:track:b".into()),
        offset_index: None,
    };
    app.apply(play_b(), &ctx);
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    let play = sent_play(&sent[0]);
    assert_eq!(play.context_uri, None);
    assert_eq!(play.uris, ["spotify:track:a", "spotify:track:b"]);
    assert_eq!(play.offset_uri.as_deref(), Some("spotify:track:b"));

    // Shuffle Play goes the same way.
    app.apply(Action::ShufflePlay(liked.clone()), &ctx);
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    assert!(matches!(sent[0], ApiRequest::ShufflePlay { .. }));
    assert_eq!(sent_play(&sent[0]).context_uri, None);
    assert_eq!(sent_play(&sent[0]).uris.len(), 2);

    app.devices.push(Device {
        id: Some("phone".into()),
        name: "Phone".into(),
        ..Default::default()
    });
    app.selected_device = Some("phone".into());
    assert!(!app.targets_own_soloist());
    app.apply(play_b(), &ctx);
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent_play(&sent[0]).context_uri.as_deref(),
        Some(liked.as_str())
    );
    assert!(sent_play(&sent[0]).uris.is_empty());
    app.backend.shutdown();
}

/// With no Liked Songs to list, Soloist is not sent the context it
/// cannot load; the listener is told why.
#[test]
fn soloist_is_not_sent_liked_songs_it_cannot_load() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-none");
    // Checked, nothing cached, and offline: nothing is coming.
    app.liked_songs.cache_checked = true;
    app.network_reachable = false;
    app.apply(
        Action::PlayContext {
            uri: crate::link::liked_songs_uri("listener"),
            offset_uri: None,
            offset_index: None,
        },
        &ctx,
    );
    assert!(app.liked_play_wait.is_none());
    assert!(app.backend.take_remote_play_requests().is_empty());
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("offline")),
        "toasts: {:?}",
        app.toasts.iter().map(|t| &t.message).collect::<Vec<_>>()
    );
    app.backend.shutdown();
}

/// A song chosen while the player restarts waits for it, and never
/// starts on the built-in player instead.
#[test]
fn a_song_chosen_while_soloist_reconnects_waits_for_it() {
    use crate::soloist::{Failure, Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-held-play");
    app.local_ready = true;
    app.on_soloist(Update::Status(Status::Failed(Failure::Stopped)));
    app.apply(
        Action::PlayUris {
            uris: vec!["spotify:track:held".into()],
            index: 0,
        },
        &ctx,
    );
    assert!(app.queued_play.is_some());
    assert!(app.backend.take_remote_play_requests().is_empty());
    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.bind_soloist_device();
    assert!(app.queued_play.is_none());
    assert_eq!(app.selected_device.as_deref(), Some("own"));
    assert_eq!(app.backend.take_remote_play_requests().len(), 1);
    app.backend.shutdown();
}

#[test]
fn a_stale_report_of_soloist_playing_still_selects_it() {
    use crate::soloist::{Status, Update};
    let mut app = test_app("soloist-stale-playing");
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.settings.soloist_enabled = true;
    app.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
    app.local_ready = true;
    let own = Device {
        id: Some("own".into()),
        name: "owned".into(),
        ..Default::default()
    };
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(own.clone()),
            is_playing: true,
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.devices = vec![own];
    app.bind_soloist_device();
    assert_eq!(app.selected_device.as_deref(), Some("own"));
    app.remote = None;
    assert_eq!(app.target(), Target::Remote(Some("own".into())));
    app.backend.shutdown();
}

#[test]
fn playing_on_another_device_does_not_select_soloist() {
    use crate::soloist::{Status, Update};
    let mut app = test_app("soloist-playing-elsewhere");
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.settings.soloist_enabled = true;
    app.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(Device {
                id: Some("phone".into()),
                name: "Phone".into(),
                ..Default::default()
            }),
            is_playing: true,
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.devices = vec![Device {
        id: Some("own".into()),
        name: "owned".into(),
        ..Default::default()
    }];
    app.bind_soloist_device();
    assert!(app.selected_device.is_none());
    app.backend.shutdown();
}

/// Once nothing will restart the player, a held song is let go rather
/// than starting at some surprising later moment.
/// A key the credential store could not save still plays; the listener
/// is told it will be asked for again after a restart (#1473).
#[test]
fn an_unsaved_soloist_key_is_explained() {
    let mut app = test_app("soloist-key-not-kept");
    app.on_soloist(crate::soloist::Update::KeyNotKept);
    let toast = app.toasts.last().expect("a notice");
    assert_eq!(toast.kind, ToastKind::Error);
    assert!(
        toast.message.contains("until Spotifast quits"),
        "{}",
        toast.message
    );
}

#[test]
fn a_held_song_is_dropped_when_soloist_gives_up() {
    use crate::soloist::{Failure, Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-held-dropped");
    app.on_soloist(Update::Status(Status::Failed(Failure::Stopped)));
    app.apply(
        Action::PlayUris {
            uris: vec!["spotify:track:held".into()],
            index: 0,
        },
        &ctx,
    );
    app.on_soloist(Update::Status(Status::Failed(Failure::KeyStore)));
    assert!(app.queued_play.is_none());
    assert!(!app.any_play_pending());
    app.backend.shutdown();
}

/// The old loading screen's link could save "setup" in a working
/// session. Starting from it must not reopen setup on every launch.
#[test]
fn a_saved_setup_step_ends_itself_when_soloist_verifies() {
    use crate::settings::SoloistOnboarding;
    use crate::soloist::{Status, Update};
    let (_ctx, mut app) = listening_on_soloist("soloist-resumed-setup");
    app.soloist_onboarding = SoloistOnboarding::Setup;
    app.on_soloist(Update::Status(Status::Starting));
    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.bind_soloist_device();
    assert_eq!(app.soloist_onboarding, SoloistOnboarding::Complete);
    app.backend.shutdown();
}

/// Soloist restarts for a new quality while playing a plain list, which
/// Spotify cannot hand back to it: the remembered song starts instead,
/// from where it had got to, unless something was chosen meanwhile.
#[test]
fn a_song_soloist_cannot_be_handed_back_is_started_again() {
    use crate::soloist::{Status, Update};
    for chosen_meanwhile in [false, true] {
        let (ctx, mut app) = listening_on_soloist("soloist-handback");
        app.selected_device = Some("own".into());
        app.resume_context = Some("spotify:playlist:sorted".into());
        app.resume_track = Some("spotify:track:a".into());
        app.remote = Some(RemoteSnapshot {
            state: PlaybackState {
                device: Some(Device {
                    id: Some("own".into()),
                    ..Default::default()
                }),
                is_playing: true,
                progress_ms: Some(42_000),
                item: Some(PlayableItem::Track(Track {
                    id: Some("a".into()),
                    uri: "spotify:track:a".into(),
                    duration_ms: 200_000,
                    ..Default::default()
                })),
                ..Default::default()
            },
            received_at: Instant::now(),
        });
        app.refresh_frame_now();
        app.on_soloist(Update::Status(Status::Starting));
        app.refresh_frame_now();
        app.on_soloist(Update::Status(Status::Ready {
            name: "owned".into(),
            version: "test".into(),
            expires: u64::MAX,
        }));
        app.devices = vec![Device {
            id: Some("own".into()),
            name: "owned".into(),
            ..Default::default()
        }];
        app.backend.take_transfer_requests();
        app.bind_soloist_device();
        assert_eq!(app.backend.take_transfer_requests().len(), 1);
        if chosen_meanwhile {
            app.apply(
                Action::PlayUris {
                    uris: vec!["spotify:track:b".into()],
                    index: 0,
                },
                &ctx,
            );
        }
        app.backend.take_remote_play_requests();
        app.handle_api(ApiResponse::Transferred {
            device_id: "own".into(),
            result: Err(crate::api::ApiError::Status {
                status: 500,
                message: "Server error.".into(),
            }),
        });
        let sent = app.backend.take_remote_play_requests();
        if chosen_meanwhile {
            assert!(sent.is_empty(), "{sent:?}");
        } else {
            assert_eq!(sent.len(), 1);
            let play = sent_play(&sent[0]);
            assert_eq!(play.context_uri.as_deref(), Some("spotify:playlist:sorted"));
            assert_eq!(play.offset_uri.as_deref(), Some("spotify:track:a"));
            assert!(play.position_ms >= 42_000);
            assert!(app.toasts.is_empty(), "nothing went wrong to hear of");
        }
        app.backend.shutdown();
    }
}

/// Pressing Try again after the retries ran out still picks the song up.
#[test]
fn try_again_resumes_what_soloist_was_playing() {
    use crate::soloist::{Failure, Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-try-again-resumes");
    app.soloist_resume = true;
    app.on_soloist(Update::Status(Status::Failed(Failure::KeyStore)));
    app.apply(Action::RetrySoloist, &ctx);
    assert!(app.soloist_resume);
    app.apply(Action::SetSoloist(false), &ctx);
    assert!(!app.soloist_resume);
    app.backend.shutdown();
}

/// Setup opened from the banner is a visit, not a way to lose the app.
#[test]
fn a_finished_listener_can_leave_setup_and_keep_soloist() {
    // Windows ARM has no Soloist, so no setup to show.
    if !crate::soloist::install::supported() {
        return;
    }
    use crate::settings::SoloistOnboarding;
    let (ctx, mut app) = listening_on_soloist("soloist-leave-setup");
    app.on_soloist(crate::soloist::Update::Status(
        crate::soloist::Status::NeedsKey,
    ));
    app.apply(Action::StartSoloistSetup, &ctx);
    assert!(app.soloist_setup_optional);
    assert_eq!(app.soloist_view(), SoloistView::Setup);
    app.apply(Action::LeaveSoloistSetup, &ctx);
    assert_eq!(app.soloist_onboarding, SoloistOnboarding::Complete);
    assert_eq!(app.soloist_view(), SoloistView::App);
    assert!(app.settings.soloist_enabled);
    app.backend.shutdown();
}

/// Chosen in this run, it ends with its own Start listening instead.
#[test]
fn setup_chosen_now_keeps_its_last_step() {
    use crate::settings::SoloistOnboarding;
    use crate::soloist::{Status, Update};
    let (ctx, mut app) = listening_on_soloist("soloist-chosen-setup");
    app.apply(Action::StartSoloistSetup, &ctx);
    app.on_soloist(Update::Status(Status::Starting));
    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.bind_soloist_device();
    assert_eq!(app.soloist_onboarding, SoloistOnboarding::Setup);
    app.backend.shutdown();
}

#[test]
fn soloist_binding_requires_one_exact_device_in_the_signed_in_account() {
    let mut app = test_app("soloist-bind");
    app.soloist_status = crate::soloist::Status::Ready {
        name: "Spotifast Soloist (specific)".into(),
        version: "test".into(),
        expires: u64::MAX,
    };
    app.devices = vec![Device {
        id: Some("unrelated".into()),
        name: "Spotifast Soloist".into(),
        ..Default::default()
    }];
    app.bind_soloist_device();
    assert!(app.soloist_device_id.is_none());
    let own = Device {
        id: Some("own".into()),
        name: "Spotifast Soloist (specific)".into(),
        ..Default::default()
    };
    app.devices.push(own.clone());
    app.bind_soloist_device();
    assert_eq!(app.soloist_device_id.as_deref(), Some("own"));
    app.devices.push(Device {
        id: Some("duplicate-name".into()),
        ..own
    });
    app.bind_soloist_device();
    assert!(app.soloist_device_id.is_none());
}

#[test]
fn soloist_onboarding_keeps_the_choice_and_requires_verified_pairing() {
    use crate::settings::SoloistOnboarding;
    let mut app = test_app("soloist-onboarding");
    let ctx = egui::Context::default();
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.user = Some(crate::api::models::User {
        product: Some("premium".into()),
        ..Default::default()
    });
    assert!(!app.show_soloist_onboarding(), "sign-in offers no setup");
    app.soloist_onboarding = SoloistOnboarding::Setup;
    assert_eq!(
        app.show_soloist_onboarding(),
        crate::soloist::install::supported()
    );
    app.user.as_mut().unwrap().product = Some("free".into());
    assert!(!app.show_soloist_onboarding());
    app.user.as_mut().unwrap().product = Some("premium".into());
    app.apply(Action::StartSoloistSetup, &ctx);
    app.settings.soloist_enabled = true;
    app.apply(Action::FinishSoloistSetup, &ctx);
    assert_eq!(app.soloist_onboarding, SoloistOnboarding::Setup);
    app.soloist_status = crate::soloist::Status::Ready {
        name: "ours".into(),
        version: "1".into(),
        expires: u64::MAX,
    };
    app.apply(Action::FinishSoloistSetup, &ctx);
    assert_eq!(
        app.soloist_onboarding,
        SoloistOnboarding::Setup,
        "the account is not verified yet"
    );
    app.soloist_device_id = Some("verified".into());
    app.apply(Action::FinishSoloistSetup, &ctx);
    assert!(!app.show_soloist_onboarding());
    app.flush_files();
    assert_eq!(
        SessionState::load(&app.dirs.session_file()).soloist_onboarding,
        SoloistOnboarding::Complete
    );

    app.apply(Action::StartSoloistSetup, &ctx);
    app.local_ready = true;
    app.apply(Action::UseBuiltInPlayer, &ctx);
    assert!(!app.settings.soloist_enabled);
    assert!(!app.show_soloist_onboarding());
    assert!(app.soloist_device_id.is_none());
    app.flush_files();
    assert_eq!(
        SessionState::load(&app.dirs.session_file()).soloist_onboarding,
        SoloistOnboarding::Complete
    );
    app.backend.shutdown();
}

#[test]
fn stopping_soloist_clears_its_stale_snapshot_but_keeps_other_players() {
    let mut app = test_app("soloist-stop");
    for id in ["soloist", "speaker"] {
        app.soloist_device_id = Some("soloist".into());
        app.selected_device = Some(id.into());
        app.remote = Some(RemoteSnapshot {
            state: PlaybackState {
                device: Some(Device {
                    id: Some(id.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            received_at: Instant::now(),
        });
        let seq = app.remote_poll_seq;
        app.on_soloist(crate::soloist::Update::Status(
            crate::soloist::Status::Failed(crate::soloist::Failure::Stopped),
        ));
        assert_eq!(app.remote.is_some(), id == "speaker");
        assert_eq!(app.selected_device.is_some(), id == "speaker");
        assert_eq!(app.remote_poll_seq, seq + u64::from(id == "soloist"));
    }
}

/// A new Soloist preference restarts it, and the restart must not pull
/// a phone's playback here; Soloist only takes back what it had.
#[test]
fn a_soloist_preference_restart_leaves_another_device_playing() {
    use crate::soloist::{Status, Update};
    for soloist_had_it in [false, true] {
        let (ctx, mut app) = listening_on_soloist("soloist-prefs-restart");
        let target = if soloist_had_it { "own" } else { "phone" };
        app.selected_device = Some(target.into());
        app.remote = Some(RemoteSnapshot {
            state: PlaybackState {
                device: Some(Device {
                    id: Some(target.into()),
                    ..Default::default()
                }),
                is_playing: true,
                ..Default::default()
            },
            received_at: Instant::now(),
        });
        app.backend.take_transfer_requests();
        app.settings.soloist_quality = Some(5);
        app.soloist_prefs_changed = Some(Instant::now() - SOLOIST_PREFS_SETTLE);
        app.apply_soloist_prefs_when_due(&ctx);
        assert!(matches!(app.soloist_status, Status::Starting));
        app.on_soloist(Update::Status(Status::Ready {
            name: "owned".into(),
            version: "test".into(),
            expires: u64::MAX,
        }));
        app.devices = vec![
            Device {
                id: Some("own".into()),
                name: "owned".into(),
                ..Default::default()
            },
            Device {
                id: Some("phone".into()),
                name: "Phone".into(),
                ..Default::default()
            },
        ];
        app.bind_soloist_device();
        assert_eq!(app.soloist_device_id.as_deref(), Some("own"));
        let transfers = app.backend.take_transfer_requests();
        if soloist_had_it {
            assert!(
                matches!(transfers.as_slice(), [ApiRequest::Transfer { device_id, .. }] if device_id == "own"),
                "{transfers:?}"
            );
        } else {
            assert!(transfers.is_empty(), "{transfers:?}");
            assert_eq!(app.selected_device.as_deref(), Some("phone"));
        }
        app.backend.shutdown();
    }
}

/// The formats a stopped Soloist reported must not label the next one's
/// songs.
#[test]
fn turning_soloist_off_or_restarting_it_forgets_its_formats() {
    let (ctx, mut app) = listening_on_soloist("soloist-forgets-formats");
    let stream = || crate::soloist::quality::Stream {
        uri: "spotify:track:a".into(),
        codec: "flac".into(),
        ..Default::default()
    };
    app.on_soloist(crate::soloist::Update::Stream(Some(stream())));
    assert_eq!(app.soloist_streams.len(), 1);
    app.apply(Action::RetrySoloist, &ctx);
    assert!(app.soloist_streams.is_empty(), "a restart forgets them");
    app.on_soloist(crate::soloist::Update::Stream(Some(stream())));
    app.apply(Action::SetSoloist(false), &ctx);
    assert!(app.soloist_streams.is_empty(), "turning off forgets them");
    app.backend.shutdown();
}

#[test]
fn soloist_spotify_access_retries_missing_features_without_switching_player() {
    let mut app = test_app("soloist-spotify-access");
    app.backend.set_offline(true);
    app.settings.soloist_enabled = true;
    app.selected_device = Some("own-soloist".into());
    app.soloist_device_id = app.selected_device.clone();
    app.show_friends_panel = true;
    app.friends = Loadable::Failed("no session".into());
    app.lyrics = Loadable::Loaded(None);
    let generation = app.friends_generation;
    app.handle_playback(LocalPlayback::Ready {
        device_id: "built-in".into(),
    });
    assert!(app.settings.soloist_enabled);
    assert_eq!(app.selected_device.as_deref(), Some("own-soloist"));
    assert!(app.friends_generation > generation);
    assert!(app.friends_in_flight);
    assert!(app.friends.is_loading());
    assert!(matches!(app.lyrics, Loadable::NotLoaded));
    app.receive_friends(generation, Err("stale missing-session error".into()));
    assert!(app.friends.is_loading());
    let retried = app.friends_generation;
    app.handle_playback(LocalPlayback::Ready {
        device_id: "built-in".into(),
    });
    assert_eq!(
        app.friends_generation, retried,
        "no repeated refresh on ready updates"
    );
    app.backend.shutdown();
}

#[test]
fn soloist_phone_output_volume_marks_the_session_for_saving() {
    let mut app = remote_volume_app();
    let builtin = app.settings.volume;
    app.session_dirty = false;
    app.backend.soloist_output_volume.set(30);
    app.on_soloist(crate::soloist::Update::OutputVolume);
    assert!(app.session_dirty);
    assert_eq!(app.backend.soloist_output_volume.percent(), 30);
    assert_eq!(app.settings.volume, builtin);
    app.backend.shutdown();
}

/// Every step of a drag is heard and shown at once, even the ones paced
/// out of the commands to Soloist.
#[cfg(target_os = "linux")]
#[test]
fn a_soloist_route_takes_a_drag_with_no_round_trip() {
    let mut app = remote_volume_app();
    let device = app.remote.as_ref().unwrap().state.device.as_ref();
    app.soloist_device_id = device.unwrap().id.clone();
    app.settings.soloist_enabled = true;
    app.soloist_audio = true;
    let route = app.backend.soloist_output_volume.clone();
    route.lead(50);
    for percent in [25, 26, 27] {
        app.set_volume(percent, false);
        assert_eq!(route.route_percent(), Some(percent));
        assert_eq!(app.now_playing().unwrap().volume_percent, percent);
    }
    app.soloist_audio = false;
    app.set_volume(90, true);
    assert_eq!(route.route_percent(), Some(27), "no route to apply it to");
}

/// Our own Soloist plays on this computer too, which slept under it
/// (#1372). A Connect device elsewhere does not keep it awake.
#[test]
fn our_own_soloist_keeps_the_computer_awake_while_it_plays() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.soloist_device_id = Some("soloist".into());
    let mut plays = |device: &str, is_playing: bool| {
        app.remote = Some(RemoteSnapshot {
            state: PlaybackState {
                device: Some(Device {
                    id: Some(device.into()),
                    ..Default::default()
                }),
                is_playing,
                ..Default::default()
            },
            received_at: Instant::now(),
        });
        app.sync_power(&ctx);
        assert_eq!(app.playback_activity.is_some(), app.keep_awake.is_some());
        app.keep_awake.is_some()
    };
    assert!(plays("soloist", true));
    assert!(!plays("soloist", false), "a paused computer may sleep");
    assert!(!plays("speaker", true), "music in another room");
}

/// After signing in, the app goes to the built-in player's approval, once,
/// and offers no Soloist setup.
#[test]
fn a_new_sign_in_sets_up_the_built_in_player() {
    let ctx = egui::Context::default();
    let signed_in = |app: &mut App, product: &str| {
        app.handle_backend_events(vec![Event::Api(Box::new(ApiResponse::Me(Ok(
            crate::api::models::User {
                id: "listener".into(),
                product: Some(product.into()),
                ..Default::default()
            },
        ))))]);
        app.actions
            .iter()
            .filter(|action| matches!(action, Action::EnablePlayback))
            .count()
    };
    let mut app = test_app("sign-in-playback");
    app.backend.set_offline(true);
    app.apply(Action::SignIn, &ctx);
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    assert_eq!(signed_in(&mut app, "premium"), 1);
    app.actions.clear();
    assert_eq!(signed_in(&mut app, "premium"), 0, "asked once");
    assert!(!app.show_soloist_onboarding());

    // A restored sign-in was not started here, and Free cannot play.
    let mut app = test_app("restored-sign-in");
    assert_eq!(signed_in(&mut app, "premium"), 0);
    app.apply(Action::SignIn, &ctx);
    assert_eq!(signed_in(&mut app, "free"), 0);
}
