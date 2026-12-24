use super::*;
use crate::app::testing::*;

/// A song playing from one playlist is an ordinary row in another that
/// also holds it (#1106). Outside playlists, and while nothing says where
/// the song plays from, every copy still shows it.
#[test]
fn the_playing_song_marks_only_the_playlist_it_plays_from() {
    let mut app = headless_app();
    let song = "spotify:track:both";
    let playlist = |id: &str| RowContext::Context {
        uri: format!("spotify:playlist:{id}"),
        editable_playlist: None,
    };
    let view = RowContext::View {
        uris: Arc::from([song.to_string()]),
        context_uri: "spotify:playlist:other".into(),
        editable_playlist: None,
    };
    let album = RowContext::Context {
        uri: "spotify:album:same".into(),
        editable_playlist: None,
    };
    assert!(app.row_is_played_copy(&playlist("other"), 3, song));

    app.assumed_context = Some(AssumedContext {
        uri: "spotify:playlist:source".into(),
        shuffle: None,
        at: Instant::now(),
    });

    assert!(app.row_is_played_copy(&playlist("source"), 0, song));
    assert!(!app.row_is_played_copy(&playlist("other"), 3, song));
    assert!(!app.row_is_played_copy(&view, 0, song));
    assert!(app.row_is_played_copy(&album, 0, song));
    assert!(app.row_is_played_copy(&RowContext::Uris(Arc::from([])), 0, song));
}

/// The playlist just started stays lit after the first seconds even
/// while the last poll, taken before the click, still names what the
/// phone was playing; only a poll from after the click may say
/// otherwise.
#[test]
fn a_poll_from_before_the_click_does_not_move_the_sidebar_light() {
    // #given a poll from the phone's playlist, then a playlist started here
    let mut app = headless_app();
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            context: Some(crate::api::models::Context {
                uri: "spotify:playlist:phone".into(),
                ..Default::default()
            }),
            is_playing: true,
            ..Default::default()
        },
        received_at: Instant::now() - Duration::from_secs(30),
    });
    app.assumed_context = Some(AssumedContext {
        uri: "spotify:playlist:here".into(),
        shuffle: None,
        at: Instant::now() - ASSUMED_CONTEXT_HOLD - Duration::from_secs(1),
    });
    app.optimistic_playing = Some((true, Instant::now()));

    // #then the hold is over, yet the stale poll does not win
    assert_eq!(
        app.playing_context_uri().as_deref(),
        Some("spotify:playlist:here")
    );

    // #when a poll taken after the click still reports the phone's playlist
    app.remote.as_mut().expect("a snapshot").received_at = Instant::now();

    // #then Spotify's word from after the click stands
    assert_eq!(
        app.playing_context_uri().as_deref(),
        Some("spotify:playlist:phone")
    );
}

/// #1121: a poll that arrives after the click but still names the song
/// from before it keeps its old context to itself, playing or paused.
/// Once a poll names the playing song, Spotify's context stands.
#[test]
fn a_lagging_poll_does_not_light_the_playlist_left_behind() {
    // #given a song from an album, started after a playlist's song
    let mut app = headless_app();
    app.local = LocalState {
        connected: true,
        playback: Playback::Playing,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:album-song".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    app.assumed_context = Some(AssumedContext {
        uri: "spotify:album:here".into(),
        shuffle: None,
        at: Instant::now() - ASSUMED_CONTEXT_HOLD - Duration::from_secs(1),
    });
    let poll = |song: &str| RemoteSnapshot {
        state: PlaybackState {
            context: Some(crate::api::models::Context {
                uri: "spotify:playlist:left".into(),
                ..Default::default()
            }),
            item: Some(PlayableItem::Track(Track {
                uri: song.into(),
                ..Default::default()
            })),
            is_playing: true,
            ..Default::default()
        },
        received_at: Instant::now(),
    };

    // #when a late poll still tells the story from before the click
    app.remote = Some(poll("spotify:track:playlist-song"));

    // #then the album stays lit, and pausing changes nothing
    assert_eq!(
        app.playing_context_uri().as_deref(),
        Some("spotify:album:here")
    );
    app.local.playback = Playback::Paused;
    assert_eq!(
        app.playing_context_uri().as_deref(),
        Some("spotify:album:here")
    );

    // #when a poll names the playing song, its context is believed
    app.local.playback = Playback::Playing;
    app.remote = Some(poll("spotify:track:album-song"));
    assert_eq!(
        app.playing_context_uri().as_deref(),
        Some("spotify:playlist:left")
    );
}

/// The song the last session ended on is shown, paused, at the position
/// it stopped at, so a cold start does not look like an empty player.
#[test]
fn the_remembered_song_is_shown_paused_at_its_position() {
    use crate::api::models::{Album, ArtistRef, Track};
    let mut app = headless_app();
    app.resume_track = Some("spotify:track:abc".into());
    app.resume_position_ms = 19_566;
    assert!(
        app.now_playing().is_none(),
        "nothing to show until the song's details arrive"
    );
    app.track_cache.insert(
        "abc".into(),
        Track {
            id: Some("abc".into()),
            uri: "spotify:track:abc".into(),
            name: "Karma Police".into(),
            artists: vec![ArtistRef {
                id: None,
                name: "Radiohead".into(),
                uri: None,
            }],
            album: Some(Album {
                id: "ok".into(),
                name: "OK Computer".into(),
                ..Default::default()
            }),
            duration_ms: 264_000,
            ..Default::default()
        },
    );
    let now = app.now_playing().expect("the remembered song is shown");
    assert!(now.resuming);
    assert!(!now.playing, "it is shown paused, not played");
    assert_eq!(now.title, "Karma Police");
    assert_eq!(now.subtitle, "Radiohead");
    assert_eq!(now.album_name, "OK Computer");
    assert_eq!(now.duration_ms, 264_000);
    assert_eq!(
        now.position_ms, 19_566,
        "the bar sits where the listener left it, not at zero"
    );
}

/// A local file plays under its own tags: the track cache answers by
/// the URI's last segment, and a local URI's last segment is a
/// duration, so a queue row filed under it must never stand in for
/// the live metadata.
#[test]
fn a_local_track_never_borrows_the_track_cache() {
    use crate::api::models::{Album, ArtistRef, Track};
    let mut app = headless_app();
    // A queue row for a local file, cached by the duration the way
    // popping the queue head does.
    app.track_cache.insert(
        "180".into(),
        Track {
            id: Some("whatever".into()),
            name: "Cached Name".into(),
            artists: vec![ArtistRef {
                id: Some("cached-artist".into()),
                name: "Cached Artist".into(),
                uri: None,
            }],
            album: Some(Album {
                id: "cached-album".into(),
                name: "Cached Album".into(),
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
        now.subtitle, "Live Artist",
        "the tags name the song, not the cache"
    );
    assert_eq!(now.artists.len(), 1);
    assert_eq!(now.artists[0].name, "Live Artist");
    assert_eq!(now.artists[0].id, None);
    assert_eq!(now.album_id, None, "the cache does not name the album");
    app.backend.shutdown();
}

/// The item built for the playing song reads the live tags too: the
/// queue's menus and drags take their track from here, so a duration
/// collision in the cache must not hand them another song.
#[test]
fn the_playing_item_of_a_local_file_never_borrows_the_cache() {
    use crate::api::models::{ArtistRef, Track};
    let mut app = headless_app();
    app.track_cache.insert(
        "180".into(),
        Track {
            id: Some("whatever".into()),
            uri: "spotify:local:Cached Artist:Cached Album:Cached Name:180".into(),
            name: "Cached Name".into(),
            artists: vec![ArtistRef {
                id: Some("cached-artist".into()),
                name: "Cached Artist".into(),
                uri: None,
            }],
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
    let Some(crate::api::models::PlayableItem::Track(item)) = app.now_playing_item() else {
        panic!("the local song has an item");
    };
    assert_eq!(item.name, "Live Title", "the tags name the item");
    assert_eq!(
        item.uri,
        "spotify:local:Live Artist:Live Album:Live Title:180"
    );
    assert_eq!(item.artists[0].name, "Live Artist");
    app.backend.shutdown();
}

/// A market relink keeps its optimistic preview: the release Spotify
/// substituted for the requested track counts as that track, so the
/// strict URI match does not turn it away.
#[test]
fn a_relinked_track_answers_for_the_uri_it_was_asked_for() {
    use crate::api::models::{LinkedTrack, Track};
    let mut app = headless_app();
    app.track_cache.insert(
        "old".into(),
        Track {
            id: Some("new".into()),
            uri: "spotify:track:new".into(),
            name: "Karma Police".into(),
            linked_from: Some(LinkedTrack {
                id: Some("old".into()),
                uri: "spotify:track:old".into(),
            }),
            duration_ms: 264_000,
            ..Default::default()
        },
    );
    let now = app
        .cached_track_preview("spotify:track:old", 0)
        .expect("the relinked track previews");
    assert_eq!(now.title, "Karma Police");
    app.backend.shutdown();
}

/// A play queued behind a connecting engine must not replace the pause
/// control of a song that is already playing (#1324).
#[test]
fn a_playing_song_keeps_its_pause_control_while_a_play_is_queued() {
    let mut app = headless_app();
    app.frame_now = Some(NowPlaying {
        local: true,
        device_name: None,
        device_kind: None,
        uri: "spotify:track:playing".into(),
        id: None,
        title: String::new(),
        artists: Vec::new(),
        subtitle: String::new(),
        album_name: String::new(),
        album_id: None,
        show_id: None,
        art_url: None,
        art_small: None,
        duration_ms: 200_000,
        position_ms: 1_000,
        playing: true,
        loading: false,
        shuffle: false,
        repeat: RepeatMode::Off,
        volume_percent: 50,
        can_control: true,
        can_set_volume: true,
        is_episode: false,
        resuming: false,
    });
    app.queued_play = Some(PlayRequest::tracks(vec!["spotify:track:next".into()]));
    app.set_play_pending(vec!["spotify:track:next".into()]);
    let now = app.now_playing().expect("the restored song is showing");
    assert!(app.any_play_pending());
    assert!(now.playing);
    assert!(!crate::ui::player_bar::transport_shows_spinner(
        now.loading,
        app.any_play_pending(),
        now.playing,
    ));
}

/// A cached preview of a requested song is still loading, but while a
/// song is already playing the bar must keep its pause control (#1324).
#[test]
fn a_requested_track_preview_keeps_the_pause_control_while_playing() {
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
                id: Some("other".into()),
                uri: "spotify:track:other".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.track_cache.insert(
        "requested".into(),
        Track {
            id: Some("requested".into()),
            uri: "spotify:track:requested".into(),
            name: "Requested".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    app.intent_track = Some(TrackIntent {
        uri: "spotify:track:requested".into(),
        position_ms: 0,
        at: Instant::now(),
        confirmation: TrackConfirmation::Local,
        previous_remote: None,
    });
    let now = app.now_playing().expect("the requested song is showing");
    assert_eq!(now.uri, "spotify:track:requested");
    assert!(now.loading, "the requested song is still loading");
    assert!(now.playing, "another song is already playing");
    assert!(!crate::ui::player_bar::transport_shows_spinner(
        now.loading,
        app.any_play_pending(),
        now.playing,
    ));
}

/// A pause after the engine dropped must leave a retained paused song
/// paused instead of toggling it back to playing (#1324).
#[test]
fn a_pause_after_a_disconnect_leaves_the_retained_song_paused() {
    let mut app = headless_app();
    app.local = LocalState {
        connected: false,
        playback: Playback::Paused,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:old".into(),
            duration_ms: 200_000,
            ..Default::default()
        }),
        track_sequence: 1,
        ..Default::default()
    };
    app.track_cache.insert(
        "requested".into(),
        Track {
            id: Some("requested".into()),
            uri: "spotify:track:requested".into(),
            name: "Requested".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    app.intent_track = Some(TrackIntent {
        uri: "spotify:track:requested".into(),
        position_ms: 0,
        at: Instant::now(),
        confirmation: TrackConfirmation::Local,
        previous_remote: None,
    });
    app.queued_play = Some(PlayRequest::tracks(vec!["spotify:track:requested".into()]));
    app.set_play_pending(vec!["spotify:track:requested".into()]);
    assert_eq!(app.target(), Target::Local);
    assert!(app.now_playing().is_some_and(|now| now.playing));

    app.toggle_play();

    assert!(
        app.queued_play.is_none(),
        "the pause cancels the queued play"
    );
    assert!(
        app.backend.take_player_commands().is_empty(),
        "the paused retained song must not be toggled"
    );
    assert_eq!(app.local.playback, Playback::Paused);
    app.local.connected = true;
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local".into(),
    });
    assert!(
        app.backend.take_player_commands().is_empty(),
        "the engine reconnecting must not start either song"
    );
    app.backend.shutdown();
}

/// A remote pause drops the cancelled request's preview, so the player
/// bar shows the song actually playing instead (#1324).
#[test]
fn a_remote_pause_returns_the_preview_to_the_actual_song() {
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
                id: Some("actual".into()),
                uri: "spotify:track:actual".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.track_cache.insert(
        "requested".into(),
        Track {
            id: Some("requested".into()),
            uri: "spotify:track:requested".into(),
            name: "Requested".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    app.intent_track = Some(TrackIntent {
        uri: "spotify:track:requested".into(),
        position_ms: 0,
        at: Instant::now(),
        confirmation: TrackConfirmation::Local,
        previous_remote: None,
    });
    app.queued_play = Some(PlayRequest::tracks(vec!["spotify:track:requested".into()]));
    app.set_play_pending(vec!["spotify:track:requested".into()]);
    assert_eq!(
        app.now_playing().expect("the requested song previews").uri,
        "spotify:track:requested"
    );

    app.toggle_play();

    let now = app
        .now_playing()
        .expect("the actual remote song is showing");
    assert_eq!(now.uri, "spotify:track:actual");
    assert!(
        !now.loading,
        "the cancelled request no longer previews as loading"
    );
    assert!(app.intent_track.is_none());
    assert!(app.queued_play.is_none());
    app.backend.shutdown();
}

/// Next names the next song in the player bar at once, from the queue
/// row, even when the song was never loaded anywhere else.
#[test]
fn next_shows_the_next_songs_title_before_the_engine_loads_it() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = Loadable::Loaded(Queue {
        currently_playing: Some(queued_song("spotify:track:a")),
        queue: vec![crate::api::models::PlayableItem::Track(Track {
            id: Some("b".into()),
            uri: "spotify:track:b".into(),
            name: "Second Song".into(),
            ..Default::default()
        })],
    });
    assert!(!app.track_cache.contains_key("b"));
    app.apply(Action::Next, &egui::Context::default());
    let now = app.now_playing().expect("the next song is on show");
    assert_eq!(now.uri, "spotify:track:b");
    assert_eq!(now.title, "Second Song");
}

#[test]
fn a_pending_next_keeps_paused_playback_paused() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Paused;
    app.track_cache.insert(
        "b".into(),
        Track {
            uri: "spotify:track:b".into(),
            ..Default::default()
        },
    );
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b"]);
    app.apply(Action::Next, &egui::Context::default());
    let now = app.now_playing().unwrap();
    assert_eq!(now.uri, "spotify:track:b");
    assert!(
        !now.playing,
        "Next preserves pause while the engine catches up"
    );
}

/// #1438: Spotify can keep a load waiting for a minute, refusing its
/// audio key. The song Next moved to stays shown while the engine
/// loads it, past the hold, instead of the song before it coming back;
/// a load that fails gives way to what the engine reports.
#[test]
fn the_song_next_moved_to_stays_shown_while_the_engine_loads_it() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.connected = true;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:honey".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:honey", &["spotify:track:next"]);
    app.apply(Action::Next, &ctx);
    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:next")
    );

    // #given the engine loading the song, its state still naming the
    // one before
    let mut loading = app.local.clone();
    loading.loading = true;
    loading.loading_uri = Some("spotify:track:next".into());
    app.handle_local(loading);

    // #when the hold has run out
    app.intent_track.as_mut().unwrap().at = Instant::now() - PLAYBACK_HOLD - Duration::from_secs(1);

    // #then the chosen song is still the one shown
    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:next"),
        "the song before does not come back while this one loads"
    );

    // #and a failed load lets the engine's report stand
    let mut failed = app.local.clone();
    failed.loading = false;
    failed.loading_uri = None;
    failed.error = Some(crate::player::AUDIO_KEY_REFUSED.into());
    app.handle_local(failed);
    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:honey")
    );
}

#[test]
fn a_speaker_still_reporting_the_old_song_after_the_hold_wins() {
    let mut app = headless_app();
    app.selected_device = Some("sonos".into());
    app.expect_track("spotify:track:selected".into(), 0);
    let intent = app.intent_track.as_mut().unwrap();
    intent.previous_remote = Some("spotify:track:old".into());
    intent.at -= PLAYBACK_HOLD;
    for _ in 0..2 {
        app.remote_poll_seq += 1;
        app.reconcile_remote_track_intent(app.remote_poll_seq, Some("spotify:track:old"));
    }
    assert!(app.intent_track.is_none());
    app.backend.shutdown();
}

/// Remote state is polled rather than pushed. Ignore a poll already in
/// flight and one lagging answer, then accept a second report.
#[test]
fn remote_track_intent_waits_for_a_fresh_confirming_poll() {
    let mut app = headless_app();
    app.local_ready = false;
    app.selected_device = Some("phone".into());
    app.remote_poll_seq = 7;
    app.expect_track("spotify:track:wanted".into(), 0);

    app.reconcile_remote_track_intent(7, Some("spotify:track:old"));
    assert!(
        app.intent_track.is_some(),
        "the in-flight poll predates the command"
    );

    app.reconcile_remote_track_intent(8, Some("spotify:track:old"));
    assert!(
        app.intent_track.is_some(),
        "one stale Spotify answer is retried"
    );

    app.reconcile_remote_track_intent(9, Some("spotify:track:actual"));
    assert!(
        app.intent_track.is_none(),
        "the second fresh report settles playback"
    );
}

/// The shown clock eases onto another device's clock: slower while
/// ahead and faster while behind, never backwards. It closes a small
/// gap without overshooting and jumps over a real one.
#[test]
fn the_shown_clock_eases_onto_the_devices_clock() {
    let start = Instant::now();
    let clock = ShownClock {
        speed: 100,
        uri: "spotify:track:a".into(),
        position_ms: 10_000.0,
        at: start,
        seek_at: None,
        intent_at: None,
    };
    let later = start + Duration::from_secs(1);
    let shown = |target| eased_position(&clock, target, later).round() as u32;
    let ahead = shown(10_400);
    assert!((10_750..11_000).contains(&ahead), "{ahead}");
    let behind = shown(11_600);
    assert!((11_001..=11_250).contains(&behind), "{behind}");
    assert_eq!(shown(11_020), 11_020);
    assert_eq!(shown(14_000), 14_000);
    assert_eq!(shown(5_000), 5_000);
}

/// At 60 frames a second each frame's correction is under a
/// millisecond. The shown clock still closes a gap with a device
/// 100 ms ahead within a few seconds, and never falls behind real time.
#[test]
fn the_shown_clock_closes_a_small_gap_at_sixty_frames_a_second() {
    let start = Instant::now();
    let mut clock = ShownClock {
        speed: 100,
        uri: "spotify:track:a".into(),
        position_ms: 10_000.0,
        at: start,
        seek_at: None,
        intent_at: None,
    };
    let mut gap = f64::MAX;
    for frame in 1..=240_u64 {
        let now = start + Duration::from_micros(16_667 * frame);
        let real = 10_000.0 + now.duration_since(start).as_secs_f64() * 1_000.0;
        let device = (real + 100.0).round() as u32;
        let shown = eased_position(&clock, device, now);
        assert!(shown >= real - 1.0, "frame {frame}: {shown} < {real}");
        gap = f64::from(device) - shown;
        clock.position_ms = shown;
        clock.at = now;
    }
    assert!(gap.abs() < 2.0, "after four seconds the gap is {gap} ms");
}

/// A song asked of another device stays at its start until the device
/// accepts it, then runs on Spotifast's own clock while the device's
/// report is on its way.
#[test]
fn a_song_asked_of_another_device_runs_from_its_acceptance() {
    let mut app = headless_app();
    app.local_ready = false;
    app.backend.set_offline(true);
    app.selected_device = Some("phone".into());
    app.track_cache.insert(
        "wanted".into(),
        Track {
            id: Some("wanted".into()),
            uri: "spotify:track:wanted".into(),
            name: "Wanted".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    app.expect_track("spotify:track:wanted".into(), 0);
    let asked = Instant::now() - Duration::from_secs(2);
    app.intent_track.as_mut().unwrap().at = asked;
    app.optimistic_playing = Some((true, asked));
    app.refresh_frame_now();
    assert_eq!(app.now_playing().unwrap().position_ms, 0, "not accepted");

    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Play,
        result: Ok(()),
    });
    assert!(app.remote_started_at.is_some_and(|at| at >= asked));
    app.remote_started_at = Some(asked + Duration::from_millis(500));
    let shown = app.requested_track_preview().unwrap();
    assert!(
        (1_500..2_500).contains(&shown.position_ms),
        "{}",
        shown.position_ms
    );
    assert!(shown.playing && shown.loading);
    // The wait before that, however long since the last frame, counts
    // for nothing: the clock starts from the acceptance.
    app.remote_started_at = Some(Instant::now());
    assert_eq!(app.shown_clock, None);
    app.refresh_frame_now();
    let started = app.now_playing().unwrap().position_ms;
    assert!(started < 100, "{started}");
}

/// Going back cancels Next's speculative destination, even when both
/// commands arrive before the engine has reported either track change.
#[test]
fn previous_discards_an_unconfirmed_next_marker() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.queue = loaded_queue("spotify:track:a", &["spotify:track:b"]);

    app.apply(Action::Next, &ctx);
    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:b"),
        "Next marks its queue head immediately"
    );

    app.apply(Action::Previous, &ctx);
    assert_eq!(
        app.current_track_uri().as_deref(),
        Some("spotify:track:a"),
        "Previous restores the engine's current row instead of holding Next's marker"
    );
}

/// A song can be in the history twice. Each quick Previous steps back
/// one place, also when the engine catches up between two presses.
#[test]
fn quick_previous_steps_through_a_repeated_song() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.local_ready = true;
    app.local.connected = true;
    app.local.playback = Playback::Playing;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:c".into(),
        duration_ms: 200_000,
        ..Default::default()
    });
    let history = |track: &str, previous: &[&str]| crate::player::LocalHistory {
        track: format!("spotify:track:{track}"),
        previous: previous
            .iter()
            .map(|id| format!("spotify:track:{id}"))
            .collect(),
    };
    app.local_history = history("c", &["b", "a", "d", "a"]);
    let shown = |app: &App| app.current_track_uri().unwrap();
    for expected in ["a", "d", "a"] {
        app.apply(Action::Previous, &ctx);
        assert_eq!(shown(&app), format!("spotify:track:{expected}"));
    }
    // The engine reaches the song shown; its own report is still due.
    app.local_history = history("a", &["b"]);
    app.apply(Action::Previous, &ctx);
    assert_eq!(shown(&app), "spotify:track:b");
    app.local_history = history("b", &[]);
    app.apply(Action::Previous, &ctx);
    assert_eq!(shown(&app), "spotify:track:b", "the oldest song stays");
    app.backend.shutdown();
}

/// A push left over from before signing out or going offline asks for
/// no pass, or the logic would spin.
#[test]
fn a_push_while_disconnected_asks_for_nothing() {
    let mut app = headless_app();
    app.remote_pushed_at = Some(Instant::now());
    assert_eq!(app.remote_push_due(), None);
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.offline = true;
    assert_eq!(app.remote_push_due(), None);
}

/// Opening the heart's checklist looks for the song in the playlists not
/// read in full, the playing one first, and checks the ones that turn
/// out to hold it (#1583).
#[test]
fn the_heart_checklist_finds_the_song_in_playlists_not_read_in_full() {
    use crate::ui::widgets::{Mark, PlaylistChecks};

    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.local_ready = true;
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    let make = |id: String| Playlist {
        uri: format!("spotify:playlist:{id}"),
        name: id.clone(),
        id,
        owner: crate::api::models::Owner {
            id: Some("alice".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut playlists: Vec<_> = (0..30).map(|n| make(format!("list{n}"))).collect();
    playlists.push(make("playing".into()));
    app.library.playlists = Loadable::Loaded(playlists);
    app.assumed_context = Some(AssumedContext {
        uri: "spotify:playlist:playing".into(),
        shuffle: None,
        at: Instant::now(),
    });
    let item = PlayableItem::Track(Track {
        uri: "spotify:track:wanted".into(),
        ..Default::default()
    });
    let uri = item.uri().to_string();
    let asked = |app: &App| -> Vec<String> {
        app.backend
            .take_playlist_add_requests()
            .into_iter()
            .filter_map(|request| match request {
                ApiRequest::PlaylistHolds { id, .. } => Some(id),
                _ => None,
            })
            .collect()
    };
    let mut checks = PlaylistChecks::new(&app, &item);
    assert!(checks.has_unread());
    app.apply(Action::FindInPlaylists(uri.clone()), &ctx);
    let first = asked(&app);
    assert_eq!(first.len(), 20, "a bounded number at a time");
    assert_eq!(first[0], "playing");
    let answer = |app: &mut App, id: &str, result| {
        app.handle_api(ApiResponse::PlaylistHolds {
            id: id.into(),
            uri: uri.clone(),
            result,
        });
    };
    answer(&mut app, "playing", Ok(true));
    answer(&mut app, "list0", Ok(false));
    answer(
        &mut app,
        "list1",
        Err(crate::api::ApiError::Network("offline".into())),
    );
    checks.learn(&app);
    assert_eq!(checks.mark("playing"), Mark::Checked);
    assert_eq!(checks.mark("list0"), Mark::Unchecked);
    assert_eq!(checks.mark("list1"), Mark::Unknown);
    assert_eq!(checks.mark("list2"), Mark::Unknown, "no answer yet");
    assert!(checks.changes(&app, &item).is_none(), "nothing to do yet");

    // Taking it out of a playlist outranks a read made before that.
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "list2".into(),
            uris: vec![uri.clone()],
            positions: Vec::new(),
        },
        &ctx,
    );
    answer(&mut app, "list2", Ok(true));
    let mut checks = PlaylistChecks::new(&app, &item);
    checks.learn(&app);
    assert_eq!(checks.mark("list2"), Mark::Unchecked);

    // Looking again asks only about the ones still unknown.
    app.apply(Action::FindInPlaylists(uri.clone()), &ctx);
    let again = asked(&app);
    assert!(again.contains(&"list1".to_string()));
    assert!(!again.contains(&"playing".to_string()));
    app.backend.shutdown();
}

/// Opens the demo playlist with its second song repeated at row 3 and
/// clicks one row the way a screen reader or a double-click does.
fn click_playlist_row(row: usize) -> (App, Vec<String>) {
    use egui::accesskit::{Action as AccessibleAction, ActionRequest, Role, TreeId};

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.remote = None;
    app.selected_device = None;
    app.local.connected = false;
    app.shuffle_wanted = false;
    {
        let items = &mut app.playlist_pages.get_mut("pl1").unwrap().items;
        items.items[3] = items.items[1].clone();
        items.revision = items.revision.wrapping_add(1);
    }
    let rows = app.context_track_uris("spotify:playlist:pl1").unwrap();
    assert_eq!(rows[1], rows[3]);
    app.open(Page::Playlist("pl1".into()));
    let song = app.playlist_pages["pl1"].items.items[row]
        .playable()
        .unwrap()
        .clone();
    let mut draw = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| crate::ui::collection::playlist(&mut app, ui, "pl1"),
        );
        output.textures_delta.clear();
        app.apply_actions(&ctx);
        output.platform_output.accesskit_update.unwrap()
    };
    draw(Vec::new());
    let tree = draw(Vec::new());
    let label = format!("Play {}, {}", song.name(), song.subtitle());
    let mut copies: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Button && node.label() == Some(&label))
        .map(|(id, node)| (*id, node.bounds().unwrap().y0))
        .collect();
    copies.sort_by(|a, b| a.1.total_cmp(&b.1));
    let target = match row {
        1 => copies[0].0,
        3 => copies[1].0,
        _ => copies[0].0,
    };
    draw(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        target_tree: TreeId::ROOT,
        target_node: target,
        action: AccessibleAction::Click,
        data: None,
    })]);
    (app, rows)
}

#[test]
fn the_second_copy_of_a_repeated_song_starts_there_and_alone_shows_playing() {
    let (mut app, rows) = click_playlist_row(3);
    let request = app.queued_play.as_ref().expect("waiting for the engine");
    assert_eq!(request.context_uri.as_deref(), Some("spotify:playlist:pl1"));
    assert_eq!(
        request.offset_uri, None,
        "by URI Spotify would start the first copy"
    );
    assert_eq!(request.offset_position, Some(3));
    assert_eq!(local_load(request, false).offset_index, Some(3));
    // The interface names the song at once and spins on its row alone.
    assert_eq!(app.current_track_uri().as_deref(), Some(rows[3].as_str()));
    assert!(app.play_pending(&rows[3]));
    assert!(app.row_is_played_copy(&pl1_row(), 3, &rows[3]));
    assert!(!app.row_is_played_copy(&pl1_row(), 1, &rows[3]));
    // Another list holding the song still shows it as playing.
    let elsewhere = RowContext::Uris(Arc::from([rows[3].clone()]));
    assert!(app.row_is_played_copy(&elsewhere, 0, &rows[3]));
    app.backend.shutdown();
}

#[test]
fn the_first_copy_of_a_repeated_song_leaves_the_second_an_ordinary_row() {
    let (mut app, rows) = click_playlist_row(1);
    let request = app.queued_play.as_ref().expect("waiting for the engine");
    assert_eq!(request.offset_position, Some(1));
    assert_eq!(app.current_track_uri().as_deref(), Some(rows[1].as_str()));
    assert!(app.row_is_played_copy(&pl1_row(), 1, &rows[1]));
    assert!(!app.row_is_played_copy(&pl1_row(), 3, &rows[1]));

    // A song in the playlist once still starts by its URI, and no
    // remembered row outlives the play that set it.
    app.actions.push(Action::PlayFromRow {
        context: pl1_row(),
        uri: rows[5].clone(),
        index: 5,
    });
    app.apply_actions(&egui::Context::default());
    let request = app.queued_play.as_ref().expect("waiting for the engine");
    assert_eq!(request.offset_uri.as_deref(), Some(rows[5].as_str()));
    assert_eq!(request.offset_position, None);
    assert!(app.row_is_played_copy(&pl1_row(), 1, &rows[1]));
    assert!(app.row_is_played_copy(&pl1_row(), 3, &rows[1]));
    app.backend.shutdown();
}

#[test]
fn playlist_play_button_starts_at_the_first_row_instead_of_the_resume_track() {
    use egui::accesskit::{Action as AccessibleAction, ActionRequest, Role, TreeId};

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.remote = None;
    app.selected_device = None;
    app.local.connected = false;
    app.shuffle_wanted = false;
    let context = "spotify:playlist:pl1";
    let rows = app.context_track_uris(context).unwrap();
    app.resume_context = Some(context.into());
    app.resume_track = Some(rows[7].clone());
    app.resume_position_ms = 23_000;
    app.open(Page::Playlist("pl1".into()));
    assert!(matches!(app.target(), Target::Local));

    let mut draw = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| crate::ui::collection::playlist(&mut app, ui, "pl1"),
        );
        output.textures_delta.clear();
        app.apply_actions(&ctx);
        output.platform_output.accesskit_update.unwrap()
    };
    draw(Vec::new());
    let tree = draw(Vec::new());
    let button = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Button && node.label() == Some("Play"))
        .expect("the playlist Play button")
        .0;
    draw(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        target_tree: TreeId::ROOT,
        target_node: button,
        action: AccessibleAction::Click,
        data: None,
    })]);

    let request = app
        .queued_play
        .as_ref()
        .expect("waiting for the local engine");
    assert_eq!(request.context_uri.as_deref(), Some(context));
    assert_eq!(request.offset_uri.as_deref(), Some(rows[0].as_str()));
    assert_eq!(request.position_ms, 0);
    assert!(
        request.uris.is_empty(),
        "retain the full Spotify playlist context"
    );
    let load = local_load(request, false);
    assert_eq!(load.offset_uri, Some(rows[0].clone()));
    assert_eq!(load.context_uri.as_deref(), Some(context));
    assert_eq!(app.now_playing().unwrap().uri, rows[0]);
    assert_eq!(app.now_playing().unwrap().position_ms, 0);
    app.intent_track.as_mut().unwrap().at = Instant::now() - PLAYBACK_HOLD - Duration::from_secs(1);
    assert_eq!(app.now_playing().unwrap().uri, rows[0]);
    assert_eq!(app.current_track_uri().as_deref(), Some(rows[0].as_str()));

    // A ready notification may replay the pending request before the
    // engine connects. Keep the song chosen at the click even if the
    // playlist has refreshed in the meantime.
    app.playlist_pages
        .get_mut("pl1")
        .unwrap()
        .items
        .items
        .swap(0, 7);
    app.handle_playback(LocalPlayback::Ready {
        device_id: "demo-local".into(),
    });
    assert_eq!(
        app.queued_play.as_ref().unwrap().offset_uri.as_deref(),
        Some(rows[0].as_str())
    );
    app.handle_playback(LocalPlayback::Failed("test connection failure".into()));
    assert!(app.requested_track_preview().is_none());
    app.backend.shutdown();
}

#[test]
fn the_playing_song_keeps_its_album_and_art_without_cached_details() {
    let mut app = headless_app();
    crate::demo::populate(&mut app);
    app.local_ready = false;
    app.frame_now = None;
    app.track_cache.clear();

    let now = app.now_playing().unwrap();
    assert!(!now.album_name.is_empty());
    assert!(now.art_small.is_some());
    let Some(PlayableItem::Track(track)) = app.now_playing_item() else {
        panic!("the demo plays a song");
    };
    let album = track.album.as_ref().expect("the album goes along");
    assert_eq!(album.name, now.album_name);
    assert_eq!(Some(&album.id), now.album_id.as_ref());
    assert_eq!(track.image(64), now.art_small.as_deref());
    assert_eq!(track.image(640), now.art_url.as_deref());
    app.backend.shutdown();
}

/// A song cached without its album asks for its details when it starts,
/// and its title links to the album once they arrive.
#[test]
fn a_song_cached_without_its_album_asks_for_its_details() {
    use crate::api::models::Track;
    let mut app = headless_app();
    let bare = Track {
        id: Some("ballad".into()),
        uri: "spotify:track:ballad".into(),
        ..Default::default()
    };
    app.track_cache.insert("ballad".into(), bare.clone());
    play_locally(&mut app, "spotify:track:ballad");
    assert!(app.track_requests.contains("ballad"));
    assert_eq!(app.now_playing().unwrap().album_id, None);

    app.handle_api(ApiResponse::Track {
        id: "ballad".into(),
        result: Ok(Track {
            album: Some(Album {
                id: "either-or".into(),
                name: "Either/Or".into(),
                ..Default::default()
            }),
            ..bare
        }),
    });
    assert_eq!(
        app.now_playing().unwrap().album_id.as_deref(),
        Some("either-or")
    );
    app.backend.shutdown();
}

#[test]
fn shuffle_toggle_on_another_collection_keeps_playing_context_until_play() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.shuffle_wanted = true;
    let playing_context = app
        .playing_context_uri()
        .expect("demo is playing a collection");
    let other_collection = "spotify:playlist:pl0";
    assert_ne!(playing_context, other_collection);
    app.open(Page::Playlist("pl0".into()));

    click_collection_action(&ctx, &mut app, other_collection, egui::pos2(75.0, 24.0));
    assert!(!app.playing_context_shuffle());
    assert_eq!(
        app.playing_context_uri().as_deref(),
        Some(playing_context.as_str())
    );
    assert!(
        app.backend.take_remote_play_requests().is_empty(),
        "changing the global mode must not start the viewed collection"
    );

    click_collection_action(&ctx, &mut app, other_collection, egui::pos2(28.0, 28.0));
    let requests = app.backend.take_remote_play_requests();
    assert!(matches!(
        requests.as_slice(),
        [ApiRequest::Remote {
            action: RemoteAction::Play,
            device_id: Some(device),
            play: Some(play),
            ..
        }] if device == "remote1" && play.context_uri.as_deref() == Some(other_collection)
    ));
    app.backend.shutdown();
}

#[test]
fn shuffled_header_play_of_a_shown_view_starts_at_a_random_row() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.shuffle_wanted = true;
    let ctx = egui::Context::default();
    let uris: Arc<[String]> = (0..20)
        .map(|n| format!("spotify:track:t{n}"))
        .collect::<Vec<_>>()
        .into();
    let view = || RowContext::View {
        context_uri: "spotify:playlist:mix".into(),
        uris: Arc::clone(&uris),
        editable_playlist: None,
    };
    let mut starts = HashSet::new();
    for _ in 0..30 {
        app.apply(
            Action::PlayFromRow {
                context: view(),
                uri: String::new(),
                index: 0,
            },
            &ctx,
        );
        let play = app.queued_play.as_ref().unwrap();
        assert_eq!(play.uris.as_slice(), uris.as_ref());
        let start = play.offset_position.unwrap();
        assert_eq!(
            app.current_track_uri(),
            Some(uris[start as usize].clone()),
            "the chosen song shows as playing at once"
        );
        starts.insert(start);
    }
    assert!(
        starts.len() > 1,
        "the header's Play must not always start at the top row: {starts:?}"
    );

    app.apply(
        Action::PlayFromRow {
            context: view(),
            uri: uris[0].clone(),
            index: 0,
        },
        &ctx,
    );
    assert_eq!(
        app.queued_play.as_ref().unwrap().offset_position,
        Some(0),
        "a clicked row still plays first with shuffle on"
    );
    app.backend.shutdown();
}

#[test]
fn restricted_remote_controls_require_a_ready_playback_session() {
    let mut app = headless_app();
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            item: Some(queued_song("spotify:track:song")),
            device: Some(Device {
                id: Some("office".into()),
                is_restricted: true,
                supports_volume: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    for ready in [false, true] {
        app.local_ready = ready;
        let now = app.now_playing_live().unwrap();
        assert_eq!(now.can_control, ready);
        assert_eq!(now.can_set_volume, ready);
    }
    app.remote
        .as_mut()
        .unwrap()
        .state
        .device
        .as_mut()
        .unwrap()
        .supports_volume = Some(false);
    assert!(!app.now_playing_live().unwrap().can_set_volume);
    app.backend.shutdown();
}

/// Activating a receiver can stop the music before the receiver is
/// ready. The transfer afterwards plays if music played at the click or
/// plays at the transfer.
#[test]
fn a_receiver_plays_once_ready_if_music_played_when_chosen_or_since() {
    let speaker = crate::zeroconf::Receiver {
        name: "nest audio".into(),
        device_id: Some(crate::cast::device_id("nest audio")),
        address: "192.0.2.1".parse().unwrap(),
        port: 8009,
        path: "/".into(),
        cast: true,
    };
    // Playing at the click, playing at the transfer, and the play flag.
    for (at_click, at_transfer, play) in [
        (true, false, true),
        (false, true, true),
        (false, false, false),
    ] {
        let mut app = headless_app();
        let ctx = egui::Context::default();
        let mut now = NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: "spotify:track:1".into(),
            id: None,
            title: String::new(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            show_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 200_000,
            position_ms: 1_000,
            playing: at_click,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            is_episode: false,
            resuming: false,
        };
        app.frame_now = Some(now.clone());

        app.apply(Action::ActivateReceiver(Box::new(speaker.clone())), &ctx);
        now.playing = at_transfer;
        app.frame_now = Some(now);
        app.handle_backend_events(vec![Event::ReceiverActivated {
            name: speaker.name.clone(),
            result: Ok(()),
        }]);
        app.handle_api(ApiResponse::Devices(Ok(vec![Device {
            id: speaker.device_id.clone(),
            name: speaker.name.clone(),
            ..Device::default()
        }])));

        let transfers = app.backend.take_transfer_requests();
        assert!(
            matches!(
                transfers.as_slice(),
                [ApiRequest::Transfer { device_id, play: sent }]
                    if Some(device_id) == speaker.device_id.as_ref() && *sent == play
            ),
            "{at_click} {at_transfer}: {transfers:?}"
        );
        app.backend.shutdown();
    }
}

/// Reaching the end of the loaded songs does not end the page: the list
/// is as tall as the whole library, and the rows on screen are read
/// wherever they are (#1597).
#[test]
fn scrolling_liked_songs_past_the_loaded_rows_reads_the_rows_on_screen() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.liked_songs.cache_checked = true;
    app.liked_songs.generation = 1;
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let answer = |app: &mut App, offset| {
        app.handle_api(ApiResponse::SavedTracks {
            offset,
            generation: 1,
            account_id: Some("alice".into()),
            result: Ok(liked_page(offset, 5_000)),
        });
    };
    answer(&mut app, 0);
    let frame = |app: &mut App, scroll: f32| {
        let mut height = 0.0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                ..Default::default()
            },
            |ui| {
                height = egui::ScrollArea::vertical()
                    .vertical_scroll_offset(scroll)
                    .show(ui, |ui| crate::ui::collection::liked(app, ui))
                    .content_size
                    .y;
            },
        );
        output.textures_delta.clear();
        let asked: Vec<u32> = app
            .actions
            .drain(..)
            .filter_map(|action| match action {
                Action::LoadWindow {
                    page: Page::LikedSongs,
                    position,
                } => Some(position),
                Action::LoadMore(_) => panic!("the list reads the rows on screen"),
                _ => None,
            })
            .collect();
        (height, asked)
    };
    let (height, asked) = frame(&mut app, 0.0);
    assert!(height > 5_000.0 * crate::theme::ROW_HEIGHT);
    assert!(asked.is_empty(), "the first songs are here");
    let far = 3_020.0 * crate::theme::ROW_HEIGHT;
    frame(&mut app, far);
    let (_, asked) = frame(&mut app, far);
    let [position] = asked[..] else {
        panic!("one row is asked for: {asked:?}");
    };
    assert!((2_990..3_050).contains(&position), "{position}");
    app.load_window(Page::LikedSongs, position);
    assert!(app.library.liked.loading);
    answer(&mut app, position / 50 * 50);
    let (after, _) = frame(&mut app, far);
    assert_eq!(after, height, "the page keeps its height");
    let context = crate::link::liked_songs_uri("alice");
    assert_eq!(
        app.context_row_holds(&context, position, &format!("spotify:track:{position}")),
        Some(true)
    );
    assert_eq!(app.library.liked.items.len(), 50);
    app.backend.shutdown();
}
