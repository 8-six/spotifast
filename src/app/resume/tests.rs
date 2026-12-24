use super::*;
use crate::app::testing::*;

/// #856: a resumed song its context no longer holds plays by itself at
/// its saved place, with the saved queue after it, instead of the
/// context's first song at that position.
#[test]
fn a_resumed_song_outside_its_context_plays_on_its_own() {
    let local = |uri: &str| LocalState {
        connected: true,
        playback: Playback::Playing,
        track: Some(crate::player::LocalTrack {
            uri: uri.into(),
            duration_ms: 240_000,
            ..Default::default()
        }),
        track_sequence: 1,
        ..Default::default()
    };
    // #given an app restarted on a recommendation after a playlist
    let mut app = headless_app();
    app.local_ready = true;
    app.local = LocalState {
        connected: true,
        ..Default::default()
    };
    app.resume_context = Some("spotify:playlist:finished".into());
    app.resume_track = Some("spotify:track:recommended".into());
    app.resume_position_ms = 83_456;
    app.resume_queue = vec!["spotify:track:queued".into()];

    // #when Play falls back to the playlist's first song
    app.toggle_play();
    app.handle_local(local("spotify:track:first"));

    // #then the song alone loads at its saved place
    let loads: Vec<_> = app
        .backend
        .take_player_commands()
        .into_iter()
        .filter_map(|command| match command {
            PlayerCommand::Load(spec) => Some(spec),
            _ => None,
        })
        .collect();
    assert_eq!(loads.len(), 2, "the context, then the song");
    assert_eq!(
        loads[0].offset_uri.as_deref(),
        Some("spotify:track:recommended")
    );
    assert_eq!(
        loads[1].context_uri.as_deref(),
        Some("spotify:track:recommended")
    );
    assert_eq!(loads[1].position_ms, 83_456);
    assert_eq!(app.playing_context_uri(), None);
    assert_eq!(
        app.resume_track.as_deref(),
        Some("spotify:track:recommended")
    );
    assert_eq!(app.resume_queue, ["spotify:track:queued"]);

    // #and the saved queue follows the song once it starts
    app.handle_local(local("spotify:track:recommended"));
    assert_eq!(app.manual_queue, ["spotify:track:queued"]);
    assert!(app.backend.take_player_commands().is_empty());
}

/// Next, pressed while a resume loads, is not a detour to undo.
#[test]
fn next_during_a_resume_keeps_the_song_it_moves_to() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.local_ready = true;
    app.local = LocalState {
        connected: true,
        ..Default::default()
    };
    app.resume_context = Some("spotify:playlist:pl1".into());
    app.resume_track = Some("spotify:track:saved".into());
    app.toggle_play();
    app.backend.take_player_commands();
    app.local.playback = Playback::Loading;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:saved".into(),
        ..Default::default()
    });
    app.apply(Action::Next, &ctx);
    app.handle_local(LocalState {
        connected: true,
        playback: Playback::Playing,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:after".into(),
            ..Default::default()
        }),
        track_sequence: 2,
        ..Default::default()
    });
    assert!(
        !app.backend
            .take_player_commands()
            .iter()
            .any(|command| matches!(command, PlayerCommand::Load(_)))
    );
}

/// #1013: closing keeps the playlist a song plays from when nothing
/// reports it any more, and Play picks that playlist up again even when
/// Spotify's last state has the song without it.
#[test]
fn the_playing_playlist_survives_a_restart_without_a_reported_context() {
    // #given a paused song from a sorted playlist, long after the click
    let mut app = headless_app();
    app.local = LocalState {
        connected: true,
        playback: Playback::Paused,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:song".into(),
            duration_ms: 240_000,
            ..Default::default()
        }),
        position_ms: 5_000,
        ..Default::default()
    };
    app.resume_context = Some("spotify:playlist:kept".into());
    app.resume_track = Some("spotify:track:song".into());
    app.assumed_context = Some(AssumedContext {
        uri: "spotify:playlist:kept".into(),
        shuffle: None,
        at: Instant::now() - ASSUMED_CONTEXT_HOLD - Duration::from_secs(1),
    });

    // #when the session is saved
    app.save_session();

    // #then the playlist is kept
    assert_eq!(app.resume_context.as_deref(), Some("spotify:playlist:kept"));

    // #when a restart shows Spotify's last state of that song, context lost
    app.local = LocalState {
        connected: true,
        ..Default::default()
    };
    app.assumed_context = None;
    app.local_ready = true;
    app.local_device_id = Some("this-computer".into());
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(Device {
                id: Some("this-computer".into()),
                ..Default::default()
            }),
            item: Some(PlayableItem::Track(Track {
                uri: "spotify:track:song".into(),
                ..Default::default()
            })),
            progress_ms: Some(5_000),
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    app.backend.take_player_commands();
    app.toggle_play();

    // #then Play starts the playlist at that song
    let load = app
        .backend
        .take_player_commands()
        .into_iter()
        .find_map(|command| match command {
            PlayerCommand::Load(spec) => Some(spec),
            _ => None,
        })
        .expect("Play loads the song");
    assert_eq!(load.context_uri.as_deref(), Some("spotify:playlist:kept"));
    assert_eq!(load.offset_uri.as_deref(), Some("spotify:track:song"));
    assert_eq!(load.position_ms, 5_000);

    // A song played on its own stays on its own.
    let mut app = headless_app();
    app.local = LocalState {
        connected: true,
        playback: Playback::Paused,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:other".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    app.resume_context = Some("spotify:playlist:kept".into());
    app.resume_track = Some("spotify:track:song".into());
    app.save_session();
    assert_eq!(app.resume_context, None);
}

/// Dragging the bar before pressing play moves where play will land.
#[test]
fn seeking_the_remembered_song_moves_the_resume_point() {
    let mut app = headless_app();
    app.resume_track = Some("spotify:track:abc".into());
    app.resume_position_ms = 19_566;
    app.seek(90_000);
    assert_eq!(app.resume_position_ms, 90_000);
}

/// Play resumes the remembered track at its saved position.
#[test]
fn pressing_play_on_a_cold_start_does_not_restart_the_song() {
    let mut app = headless_app();
    app.resume_context = Some("spotify:playlist:pl1".into());
    app.resume_track = Some("spotify:track:abc".into());
    app.resume_position_ms = 19_566;
    app.toggle_play();
    let request = app
        .queued_play
        .as_ref()
        .expect("the resumed play is held for the engine");
    assert_eq!(
        request.context_uri.as_deref(),
        Some("spotify:playlist:pl1"),
        "it resumes inside the playlist it was left in"
    );
    assert_eq!(request.offset_uri.as_deref(), Some("spotify:track:abc"));
    assert_eq!(
        request.position_ms, 19_566,
        "the song resumes where it stopped, not at zero"
    );
}

/// Play on an in-progress episode continues from the place the row or
/// card showed as time left. The playing episode stays where it plays.
#[test]
fn playing_an_in_progress_episode_continues_from_its_resume_point() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    let in_progress = "spotify:episode:mid";
    let play = |app: &mut App, uri: &str, resume_ms: Option<u32>| {
        app.queued_play = None;
        app.apply(
            Action::PlayEpisode {
                uri: uri.into(),
                resume_ms,
            },
            &ctx,
        );
        app.queued_play
            .as_ref()
            .expect("play is held for the engine")
            .position_ms
    };
    assert_eq!(play(&mut app, in_progress, Some(600_000)), 600_000);
    assert_eq!(play(&mut app, "spotify:episode:new", None), 0);

    app.frame_now = Some(NowPlaying {
        local: true,
        device_name: None,
        device_kind: None,
        uri: in_progress.into(),
        id: None,
        title: String::new(),
        artists: Vec::new(),
        subtitle: String::new(),
        album_name: String::new(),
        album_id: None,
        show_id: None,
        art_url: None,
        art_small: None,
        duration_ms: 2_400_000,
        position_ms: 1_000_000,
        playing: true,
        loading: false,
        shuffle: false,
        repeat: RepeatMode::Off,
        volume_percent: 50,
        can_control: true,
        can_set_volume: true,
        is_episode: true,
        resuming: false,
    });
    assert_eq!(
        play(&mut app, in_progress, Some(600_000)),
        0,
        "the playing episode is not sent back to an older saved place"
    );
}

/// Previous and Next move a restored track without starting playback.
#[test]
fn the_transport_works_on_a_restored_song_without_playing_it() {
    use crate::api::models::{PlayableItem, PlaylistItem, Track};
    use crate::model::PagedList;
    let row = |uri: &str| PlaylistItem {
        item: Some(PlayableItem::Track(Track {
            id: Some(uri.rsplit(':').next().unwrap().into()),
            uri: uri.into(),
            name: uri.into(),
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
                items: vec![
                    row("spotify:track:one"),
                    row("spotify:track:two"),
                    row("spotify:track:three"),
                ],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.resume_context = Some("spotify:playlist:pl1".into());
    app.resume_track = Some("spotify:track:two".into());
    app.resume_position_ms = 19_566;
    assert!(app.resume_only(), "loaded and current, but not playing");

    // Next steps to the following song, at its start, still not playing.
    app.apply(Action::Next, &ctx);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:three"));
    assert_eq!(app.resume_position_ms, 0);
    assert!(
        app.queued_play.is_none() && app.local_list.is_none(),
        "skipping must not start the restored song"
    );
    // Use loaded row details for immediate display.
    let now = app.now_playing().expect("the new song is shown");
    assert!(now.resuming && !now.playing);
    assert_eq!(now.uri, "spotify:track:three");

    // Previous steps back from the start of a song.
    app.apply(Action::Previous, &ctx);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:two"));

    // Past the threshold, Previous restarts instead, as it does while
    // playing.
    app.resume_position_ms = 19_566;
    app.apply(Action::Previous, &ctx);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:two"));
    assert_eq!(app.resume_position_ms, 0, "it restarts the song");

    // The first song stays: Previous restarts it, as Spotify does.
    app.apply(Action::Previous, &ctx);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:one"));
    app.resume_position_ms = 2_000;
    app.apply(Action::Previous, &ctx);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:one"));
    assert_eq!(app.resume_position_ms, 0, "it restarts the first song");

    // Next past the last song still wraps to the first.
    app.apply(Action::Next, &ctx);
    app.apply(Action::Next, &ctx);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:three"));
    app.apply(Action::Next, &ctx);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:one"));
    app.apply(Action::Next, &ctx);
    app.apply(Action::Next, &ctx);

    // Play starts the selected track in its playlist.
    app.apply(Action::TogglePlay, &ctx);
    let request = app.queued_play.as_ref().expect("play starts it");
    assert_eq!(
        request.context_uri.as_deref(),
        Some("spotify:playlist:pl1"),
        "the playlist it was left in is kept"
    );
    assert_eq!(request.offset_uri.as_deref(), Some("spotify:track:three"));
}

#[test]
fn a_chosen_language_applies_at_once_and_survives_a_restart() {
    use crate::i18n::Locale;
    use crate::settings::LanguageChoice;
    let mut app = test_app("language-choice");
    app.backend.shutdown();
    let ctx = egui::Context::default();
    assert_eq!(app.locale, Locale::English);
    let choice = LanguageChoice::Locale(Locale::PortugueseBrazil);
    app.apply(Action::SetLanguage(choice), &ctx);
    assert_eq!(app.locale, Locale::PortugueseBrazil);
    assert!(app.settings_dirty);
    app.save_settings();
    app.flush_files();
    let saved = Settings::load(&app.dirs.settings_file());
    assert_eq!(saved.language, choice);
    let mut restarted = App::new(
        &Waker::default(),
        app.dirs.clone(),
        saved,
        AppOptions {
            media_controls: false,
            restore_sign_in: false,
            tray: false,
            autostart: false,
        },
    );
    restarted.backend.shutdown();
    assert_eq!(restarted.locale, Locale::PortugueseBrazil);
    std::fs::remove_dir_all(app.dirs.config.parent().unwrap()).unwrap();
}

/// The queue names where the playing song comes from and opens it.
/// A radio has no page; a context whose name has not loaded is still
/// named by kind so it can open.
#[test]
fn playing_from_names_the_context_and_its_page() {
    let mut app = headless_app();
    assert_eq!(app.playing_from(), None, "no context, no line");
    let assume = |app: &mut App, uri: &str| {
        app.assumed_context = Some(AssumedContext {
            uri: uri.into(),
            shuffle: None,
            at: Instant::now(),
        });
    };
    let named = |app: &App| {
        let from = app.playing_from().expect("a context is playing");
        (from.name, from.page)
    };

    app.library.playlists = Loadable::Loaded(vec![crate::api::models::Playlist {
        id: "pl9".into(),
        uri: "spotify:playlist:pl9".into(),
        name: "Long Way Home".into(),
        ..Default::default()
    }]);
    assume(&mut app, "spotify:playlist:pl9");
    assert_eq!(
        named(&app),
        ("Long Way Home".into(), Some(Page::Playlist("pl9".into())))
    );
    assume(&mut app, "spotify:playlist:unloaded");
    assert_eq!(
        named(&app),
        ("Playlist".into(), Some(Page::Playlist("unloaded".into())))
    );

    app.album_pages.insert(
        "alb1".into(),
        AlbumPage {
            album: Loadable::Loaded(crate::api::models::Album {
                id: "alb1".into(),
                uri: "spotify:album:alb1".into(),
                name: "Black Sands".into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    assume(&mut app, "spotify:album:alb1");
    assert_eq!(
        named(&app),
        ("Black Sands".into(), Some(Page::Album("alb1".into())))
    );

    assume(&mut app, "spotify:user:me:collection");
    assert_eq!(named(&app), ("Liked Songs".into(), Some(Page::LikedSongs)));

    app.track_cache.insert(
        "xyz".into(),
        crate::api::models::Track {
            id: Some("xyz".into()),
            uri: "spotify:track:xyz".into(),
            name: "Wish You Were Here".into(),
            ..Default::default()
        },
    );
    assume(&mut app, "spotify:station:track:xyz");
    assert_eq!(
        named(&app),
        (
            "Wish You Were Here Radio".into(),
            Some(Page::Radio("spotify:track:xyz".into()))
        )
    );
    assume(&mut app, "spotify:station:track:uncached");
    assert_eq!(
        named(&app),
        (
            "Radio".into(),
            Some(Page::Radio("spotify:track:uncached".into()))
        )
    );
    assume(&mut app, "spotify:station:playlist:pl9");
    assert_eq!(
        named(&app),
        (
            "Long Way Home Radio".into(),
            Some(Page::Radio("spotify:playlist:pl9".into()))
        )
    );
}

#[test]
fn requesting_a_cached_resume_track_keeps_it() {
    let mut app = headless_app();
    store_track(&mut app, "resume");
    store_track(&mut app, "decoy");
    for i in 0..798 {
        store_track(&mut app, &format!("old{i}"));
        let _ = app.read_cached_track(&format!("old{i}"));
    }
    app.resume_track = Some("spotify:track:resume".into());
    app.request_resume_track();
    store_track(&mut app, "overflow");
    let _ = app.read_cached_track("overflow");
    app.evict_stale_pages();
    assert!(
        app.track_cache.contains_key("resume"),
        "a cache hit on the resume URI must keep that track"
    );
    assert!(
        !app.track_cache.contains_key("decoy"),
        "an untouched cached track can go"
    );
}

/// A song another list cached without its album gets the album when it
/// is played from that album's page, and only an album that lists it.
#[test]
fn a_song_cached_without_its_album_gets_it_from_the_album_played() {
    use crate::api::models::Track;
    let mut app = headless_app();
    let ballad = Track {
        id: Some("ballad".into()),
        uri: "spotify:track:ballad".into(),
        ..Default::default()
    };
    app.track_cache.insert("ballad".into(), ballad.clone());
    for (id, name, tracks) in [
        ("either-or", "Either/Or", vec![ballad.clone()]),
        ("xo", "XO", Vec::new()),
    ] {
        app.album_pages.insert(
            id.into(),
            AlbumPage {
                album: Loadable::Loaded(Album {
                    id: id.into(),
                    name: name.into(),
                    ..Default::default()
                }),
                tracks: PagedList {
                    items: tracks,
                    loaded_once: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
    }

    // A queued or resumed song can play under an album it is not on.
    app.cache_track_from_context("spotify:album:xo", "spotify:track:ballad");
    assert!(app.track_cache["ballad"].album.is_none());
    // A playlist context names no album to give it.
    app.cache_track_from_context("spotify:playlist:mix", "spotify:track:ballad");
    assert!(app.track_cache["ballad"].album.is_none());

    app.cache_track_from_context("spotify:album:either-or", "spotify:track:ballad");
    let album = app.track_cache["ballad"].album.as_ref().unwrap();
    assert_eq!(album.id, "either-or");
    assert_eq!(album.name, "Either/Or");
    assert!(
        app.track_used.contains_key("ballad"),
        "the use still counts"
    );
    app.backend.shutdown();
}

/// Next or Previous through the saved song while a refused play waits
/// for the device list shows where it went at once: the song the held
/// play showed is not coming.
#[test]
fn a_resume_step_over_a_held_play_shows_the_song_it_moves_to() {
    for forward in [true, false] {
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
        assert!(app.gone_device_check.is_some());
        let uris = app.context_track_uris("spotify:playlist:pl0").unwrap();
        app.resume_context = Some("spotify:playlist:pl0".into());
        app.resume_track = Some(uris[2].clone());
        app.resume_position_ms = 0;

        let action = if forward {
            Action::Next
        } else {
            Action::Previous
        };
        app.apply(action, &egui::Context::default());
        app.refresh_frame_now();
        let moved_to = if forward { &uris[3] } else { &uris[1] };
        assert_eq!(app.resume_track.as_ref(), Some(moved_to));
        assert_eq!(&app.now_playing().unwrap().uri, moved_to);
        assert!(app.gone_device_check.is_none());
        app.backend.shutdown();
    }
}
