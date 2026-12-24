use super::*;
use crate::app::testing::*;

/// #623: the missing-output message the sink reports is the one the
/// catalogues translate.
#[test]
fn a_missing_audio_output_is_reported_in_the_users_language() {
    assert_eq!(
        engine_error_text(Locale::English, crate::sink::NO_DEVICE),
        crate::sink::NO_DEVICE
    );
    let german = engine_error_text(Locale::German, crate::sink::NO_DEVICE);
    assert_ne!(german, crate::sink::NO_DEVICE);
    assert!(!german.is_empty());
    assert_eq!(
        engine_error_text(Locale::German, "Something else"),
        "Something else"
    );
}

/// A selected list row loads without shuffle, then enables shuffle.
#[test]
fn a_chosen_row_in_a_list_never_loads_shuffled() {
    let request = PlayRequest::tracks(vec!["spotify:track:a".into(), "spotify:track:b".into()])
        .starting_at_index(1);
    let load = local_load(&request, true);
    assert_eq!(load.shuffle, None);
    assert_eq!(load.offset_index, Some(1));
    // Without a chosen row the list may shuffle from the start.
    let request = PlayRequest::tracks(vec!["spotify:track:a".into(), "spotify:track:b".into()]);
    assert_eq!(local_load(&request, true).shuffle, Some(true));
    // A context play keeps its shuffled load; the offset was already
    // picked to match.
    let request = PlayRequest::context("spotify:playlist:x").starting_at_uri("spotify:track:a");
    assert_eq!(local_load(&request, true).shuffle, Some(true));
}

#[test]
fn playlist_cache_count_must_match_spotify_before_it_can_choose_the_first_song() {
    for cache_first in [true, false] {
        let mut app = headless_app();
        app.backend.set_offline(true);
        app.user = Some(User {
            id: "alice".into(),
            ..Default::default()
        });
        app.playlist_pages
            .insert("mix".into(), PlaylistPage::default());
        let header = ApiResponse::Playlist {
            id: "mix".into(),
            generation: 0,
            result: Ok(Playlist {
                id: "mix".into(),
                snapshot_id: Some("same-revision".into()),
                items_count: Some(TrackCount { total: 3 }),
                ..Default::default()
            }),
        };
        let cache = Some(PlaylistCache {
            snapshot: "same-revision".into(),
            items: vec![cached_playlist_row("spotify:track:wrong"); 4],
            total: 4,
            next_offset: None,
            appendable: false,
        });
        if cache_first {
            app.receive_playlist_cache("alice", "mix", 0, cache);
            app.handle_api(header);
        } else {
            app.handle_api(header);
            app.receive_playlist_cache("alice", "mix", 0, cache);
        }
        assert_eq!(
            app.playlist_start("mix"),
            (None, Some(0)),
            "a matching revision cannot make a cache with the wrong count authoritative"
        );
        app.handle_api(ApiResponse::PlaylistItems {
            id: "mix".into(),
            offset: 0,
            generation: 0,
            result: Ok(crate::api::models::Page {
                items: vec![cached_playlist_row("spotify:track:right"); 3],
                total: 3,
                limit: 50,
                ..Default::default()
            }),
        });
        assert_eq!(
            app.playlist_start("mix"),
            (Some("spotify:track:right".into()), None)
        );
        assert_eq!(app.playlist_pages["mix"].items.items.len(), 3);
    }
}

#[test]
fn collection_play_starts_at_the_first_available_row_in_the_shown_view() {
    use egui::accesskit::{Action as AccessibleAction, ActionRequest, Role, TreeId};
    for liked in [false, true] {
        for filter in [None, Some("First"), Some("Unavailable"), Some("Missing")] {
            let filtered = filter.is_some();
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut app = headless_app();
            app.attach(&ctx);
            crate::demo::populate(&mut app);
            app.remote = None;
            app.selected_device = None;
            app.local.connected = false;
            app.shuffle_wanted = false;
            let track = |id: &str, name: &str, available, local| Track {
                id: Some(id.into()),
                uri: if local {
                    "spotify:local:Artist:Album:Song:180".into()
                } else {
                    format!("spotify:track:{id}")
                },
                name: name.into(),
                is_playable: Some(available),
                is_local: local,
                duration_ms: 180_000,
                ..Default::default()
            };
            let tracks = [
                track("other", "03 Other", true, false),
                track("unavailable", "00 Unavailable", false, false),
                track("local", "01 Local", true, true),
                track("first", "02 First", true, false),
                track("first", "02 First", true, false),
            ];
            let page = if liked {
                Page::LikedSongs
            } else {
                Page::Playlist("pl1".into())
            };
            if liked {
                app.library.liked.items = tracks
                    .iter()
                    .map(|track| crate::api::models::SavedTrack {
                        track: track.clone(),
                        added_at: None,
                    })
                    .collect();
                app.library.liked.total = Some(5);
                app.library.liked.next_offset = None;
                app.library.liked.revision += 1;
                if let Some(filter) = filter {
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::unique("liked-filter"), filter.to_string())
                    });
                }
            } else {
                let list = app.playlist_pages.get_mut("pl1").unwrap();
                list.items.items = tracks
                    .iter()
                    .map(|track| PlaylistItem {
                        // Spotify can mark only the enclosing playlist row local.
                        is_local: track.is_local,
                        item: Some(PlayableItem::Track(Track {
                            is_local: false,
                            ..track.clone()
                        })),
                        ..Default::default()
                    })
                    .collect();
                list.items.total = Some(5);
                list.items.next_offset = None;
                list.items.revision += 1;
                if let Some(filter) = filter {
                    list.filter = filter.into();
                }
            }
            if !filtered {
                app.table_sorts.insert(
                    page.clone(),
                    TableSort {
                        column: SortColumn::Title,
                        ascending: true,
                    },
                );
            }
            app.open(page);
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
                    |ui| {
                        if liked {
                            crate::ui::collection::liked(&mut app, ui);
                        } else {
                            crate::ui::collection::playlist(&mut app, ui, "pl1");
                        }
                    },
                );
                output.textures_delta.clear();
                app.apply_actions(&ctx);
                output.platform_output.accesskit_update.unwrap()
            };
            draw(vec![]);
            let tree = draw(vec![]);
            let button = tree
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::Button && node.label() == Some("Play"))
                .expect("collection Play")
                .0;
            draw(vec![egui::Event::AccessKitActionRequest(ActionRequest {
                target_tree: TreeId::ROOT,
                target_node: button,
                action: AccessibleAction::Click,
                data: None,
            })]);
            if matches!(filter, Some("Unavailable" | "Missing")) {
                let play = tree.nodes.iter().find(|(id, _)| *id == button).unwrap();
                assert!(
                    play.1.is_disabled(),
                    "a view without playable songs disables Play"
                );
                assert!(
                    app.queued_play.is_none(),
                    "do not start the unfiltered context when no shown song can play"
                );
                app.backend.shutdown();
                continue;
            }
            let request = app
                .queued_play
                .as_ref()
                .expect("waiting for local playback");
            if filtered {
                assert_eq!(
                    request.uris,
                    vec!["spotify:track:first", "spotify:track:first"],
                    "a filtered view keeps only its shown songs and preserves duplicates"
                );
                assert_eq!(request.offset_position, Some(0));
            } else {
                assert_eq!(
                    request.uris,
                    vec![
                        "spotify:track:first",
                        "spotify:track:first",
                        "spotify:track:other"
                    ]
                );
                assert_eq!(
                    request.offset_position,
                    Some(0),
                    "playback starts at the first playable row"
                );
            }
            assert_eq!(app.now_playing().unwrap().uri, "spotify:track:first");
            let mut settled = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    if liked {
                        crate::ui::collection::liked(&mut app, ui);
                    } else {
                        crate::ui::collection::playlist(&mut app, ui, "pl1");
                    }
                },
            );
            settled.textures_delta.clear();
            app.apply_actions(&ctx);
            let tree = settled.platform_output.accesskit_update.unwrap();
            let second = tree
                .nodes
                .iter()
                .filter(|(_, node)| {
                    node.role() == Role::Button
                        && node
                            .label()
                            .is_some_and(|label| label.starts_with("Play 02 First,"))
                })
                .max_by(|a, b| {
                    a.1.bounds()
                        .unwrap()
                        .y0
                        .total_cmp(&b.1.bounds().unwrap().y0)
                })
                .expect("second duplicate row")
                .0;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 800.0),
                    )),
                    events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                        target_tree: TreeId::ROOT,
                        target_node: second,
                        action: AccessibleAction::Click,
                        data: None,
                    })],
                    ..Default::default()
                },
                |ui| {
                    if liked {
                        crate::ui::collection::liked(&mut app, ui);
                    } else {
                        crate::ui::collection::playlist(&mut app, ui, "pl1");
                    }
                },
            );
            output.textures_delta.clear();
            assert!(
                app.actions
                    .iter()
                    .any(|action| matches!(action, Action::PlayFromRow { index: 1, .. })),
                "second occurrence action: {:?}",
                app.actions
            );
            app.apply_actions(&ctx);
            assert_eq!(
                app.queued_play.as_ref().unwrap().offset_position,
                Some(1),
                "selecting the second duplicate keeps its occurrence in the playable list"
            );
            app.backend.shutdown();
        }
    }
}

#[test]
fn sorted_view_play_shows_an_uncached_song_while_local_playback_connects() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let ctx = egui::Context::default();
    let first = Track {
        id: Some("first".into()),
        uri: "spotify:track:first".into(),
        name: "First in the sorted view".into(),
        duration_ms: 180_000,
        ..Default::default()
    };
    app.playlist_pages.insert(
        "mix".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![
                    cached_playlist_row("spotify:track:other"),
                    PlaylistItem {
                        item: Some(PlayableItem::Track(first.clone())),
                        ..Default::default()
                    },
                ],
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    assert!(!app.track_cache.contains_key("first"));
    app.apply(
        Action::PlayFromRow {
            context: RowContext::View {
                context_uri: "spotify:playlist:mix".into(),
                uris: vec![first.uri.clone(), "spotify:track:other".into()].into(),
                editable_playlist: None,
            },
            uri: String::new(),
            index: 0,
        },
        &ctx,
    );
    let now = app
        .now_playing()
        .expect("the requested song appears before the engine connects");
    assert_eq!(now.uri, first.uri);
    assert_eq!(now.title, first.name);
    assert_eq!(now.position_ms, 0);
    assert!(now.loading);
    assert_eq!(
        app.queued_play.as_ref().unwrap().uris,
        vec![first.uri.clone(), "spotify:track:other".into()]
    );
    assert_eq!(
        app.playlist_pages["mix"].items.items[0]
            .playable()
            .unwrap()
            .uri(),
        "spotify:track:other",
        "previewing must not change the playlist order"
    );
    app.intent_track.as_mut().unwrap().at = Instant::now() - PLAYBACK_HOLD - Duration::from_secs(1);
    assert_eq!(
        app.now_playing().unwrap().uri,
        first.uri,
        "the preview stays while the play request is pending"
    );
}

#[test]
fn shuffled_header_play_of_a_long_view_hands_over_a_full_list() {
    let uris: Vec<String> = (0..600).map(|n| format!("spotify:track:t{n}")).collect();
    let (window, index) = cap_uris_around(&uris, 590);
    assert_eq!(
        window.len(),
        MAX_PLAYED_URIS,
        "a late start keeps 500 songs"
    );
    assert_eq!(window[index as usize], uris[590]);
    assert_eq!(
        window.first(),
        Some(&uris[100]),
        "the window ends at the last song"
    );
    let (window, index) = cap_uris_around(&uris, 3);
    assert_eq!(
        (window.len(), window.first(), index),
        (MAX_PLAYED_URIS, Some(&uris[3]), 0)
    );
    let (window, index) = cap_uris_around(&uris[..20], 7);
    assert_eq!((window.len(), index), (20, 7), "a short list is kept whole");

    let mut app = headless_app();
    app.backend.set_offline(true);
    app.shuffle_wanted = true;
    let ctx = egui::Context::default();
    let uris: Arc<[String]> = uris.into();
    for _ in 0..20 {
        app.apply(
            Action::PlayFromRow {
                context: RowContext::View {
                    context_uri: "spotify:playlist:mix".into(),
                    uris: Arc::clone(&uris),
                    editable_playlist: None,
                },
                uri: String::new(),
                index: 0,
            },
            &ctx,
        );
        let play = app.queued_play.as_ref().unwrap();
        assert_eq!(play.uris.len(), MAX_PLAYED_URIS);
        assert!(play.offset_position.unwrap() < MAX_PLAYED_URIS as u32);
    }
    app.backend.shutdown();
}

#[test]
fn playlist_start_preview_waits_for_playback_before_consuming_queue_or_history() {
    let mut app = headless_app();
    crate::demo::populate(&mut app);
    app.remote = None;
    app.selected_device = None;
    app.shuffle_wanted = false;
    let rows = app.context_track_uris("spotify:playlist:pl1").unwrap();
    let old = crate::player::LocalTrack {
        uri: rows[7].clone(),
        duration_ms: 200_000,
        ..Default::default()
    };
    app.local = LocalState {
        connected: true,
        track: Some(old),
        playback: Playback::Playing,
        position_ms: 23_000,
        ..Default::default()
    };
    app.last_now_playing_uri = Some(rows[7].clone());
    app.manual_queue = vec![rows[0].clone()];
    app.play_request(PlayRequest::context("spotify:playlist:pl1"), false);
    assert!(
        app.queued_play.is_none(),
        "the connected engine received it"
    );
    assert_eq!(app.now_playing().unwrap().uri, rows[0]);
    assert!(app.now_playing().unwrap().loading);

    // A progress report for the old song cannot undo the user's start.
    let mut stale = app.local.clone();
    stale.position_ms += 1;
    app.handle_local(stale);
    app.refresh_frame_now();
    assert_eq!(app.now_playing().unwrap().uri, rows[0]);
    app.on_now_playing_changed();
    assert_eq!(app.manual_queue, vec![rows[0].clone()]);
    app.note_listening();
    assert_eq!(app.listening.as_ref().unwrap().uri, rows[7]);

    let mut started = app.local.clone();
    started.track = Some(crate::player::LocalTrack {
        uri: rows[0].clone(),
        duration_ms: 200_000,
        ..Default::default()
    });
    started.position_ms = 0;
    app.handle_local(started);
    app.refresh_frame_now();
    assert_eq!(app.now_playing().unwrap().uri, rows[0]);
    assert!(!app.now_playing().unwrap().loading);
    assert!(app.intent_track.is_none());
    assert_eq!(
        app.manual_queue,
        vec![rows[0].clone()],
        "starting the playlist preserves the separately queued copy"
    );
    app.note_listening();
    assert_eq!(app.listening.as_ref().unwrap().uri, rows[0]);
    app.backend.shutdown();
}

#[test]
fn playlist_play_without_its_prefix_requests_position_zero() {
    for base_offset in [None, Some(0), Some(6_900)] {
        let mut app = headless_app();
        if let Some(base_offset) = base_offset {
            app.playlist_pages.insert(
                "large".into(),
                PlaylistPage {
                    items: PagedList {
                        base_offset,
                        items: if base_offset == 0 {
                            Vec::new()
                        } else {
                            vec![cached_playlist_row("spotify:track:middle")]
                        },
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
        }
        app.play_request(PlayRequest::context("spotify:playlist:large"), false);
        let request = app.queued_play.as_ref().unwrap();
        assert_eq!(request.offset_uri, None, "base offset {base_offset:?}");
        assert_eq!(request.offset_position, Some(0));
        let load = local_load(request, false);
        assert_eq!(load.context_uri.as_deref(), Some("spotify:playlist:large"));
        assert_eq!(load.offset_index, Some(0));
        assert!(load.uris.is_empty());
    }
}

#[test]
fn playlist_play_skips_missing_local_and_unavailable_prefix_rows() {
    let mut app = headless_app();
    let mut local = cached_playlist_row("spotify:local:artist:album:track");
    local.is_local = true;
    let mut unavailable = cached_playlist_row("spotify:track:unavailable");
    let Some(PlayableItem::Track(track)) = unavailable.item.as_mut() else {
        panic!("a track fixture");
    };
    track.is_playable = Some(false);
    app.playlist_pages.insert(
        "playlist".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![
                    Default::default(),
                    local,
                    unavailable,
                    cached_playlist_row("spotify:track:first"),
                    cached_playlist_row("spotify:track:second"),
                ],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.play_request(PlayRequest::context("spotify:playlist:playlist"), false);
    assert_eq!(
        app.queued_play.as_ref().unwrap().offset_uri.as_deref(),
        Some("spotify:track:first")
    );
}

/// Shuffle picks a random loaded track or Web API offset. Local librespot
/// playback chooses its own starting track.
#[test]
fn a_shuffled_play_does_not_start_at_track_one() {
    use crate::api::models::{
        Album, PlayableItem, Playlist, PlaylistItem, SavedAlbum, Track, TrackCount,
    };
    let track = |uri: &str| {
        Some(PlayableItem::Track(Track {
            uri: uri.into(),
            ..Default::default()
        }))
    };
    let mut app = headless_app();
    app.library.playlists = Loadable::Loaded(vec![
        Playlist {
            uri: "spotify:playlist:open".into(),
            tracks: Some(TrackCount { total: 3 }),
            ..Default::default()
        },
        Playlist {
            uri: "spotify:playlist:unopened".into(),
            tracks: Some(TrackCount { total: 57 }),
            ..Default::default()
        },
    ]);
    app.library.albums.items = vec![SavedAlbum {
        album: Album {
            uri: "spotify:album:saved".into(),
            total_tracks: Some(12),
            ..Default::default()
        },
        ..Default::default()
    }];
    app.library.liked.total = Some(9);
    app.playlist_pages.insert(
        "open".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![
                    PlaylistItem {
                        item: track("spotify:track:one"),
                        ..Default::default()
                    },
                    PlaylistItem {
                        item: track("spotify:track:two"),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        },
    );
    // Playing on a phone: the Web API needs the offset.
    app.selected_device = Some("phone".into());
    assert!(matches!(app.target(), Target::Remote(Some(_))));

    // The playlist on screen: the start is one of its own rows.
    let (uri, position) = app.shuffle_start("spotify:playlist:open");
    assert!(
        matches!(
            uri.as_deref(),
            Some("spotify:track:one" | "spotify:track:two")
        ),
        "the start comes from the rows, got {uri:?}"
    );
    assert_eq!(position, None);

    // Begun from the sidebar or a menu, with no rows loaded: a
    // position inside the length the library reported.
    for (context, len) in [
        ("spotify:playlist:unopened", 57),
        ("spotify:album:saved", 12),
        ("spotify:user:someone:collection", 9),
    ] {
        for _ in 0..50 {
            let (uri, position) = app.shuffle_start(context);
            assert_eq!(uri, None, "{context} has no rows to name");
            let position = position.unwrap_or_else(|| panic!("{context} got no offset"));
            assert!(
                position < len,
                "{context} offset {position} is outside {len}"
            );
        }
    }
    // Over 50 draws a 57-song playlist should not have sat still on
    // one song, let alone on the first.
    let drawn: std::collections::HashSet<Option<u32>> = (0..50)
        .map(|_| app.shuffle_start("spotify:playlist:unopened").1)
        .collect();
    assert!(drawn.len() > 1, "the starting position never moved");

    // A long playlist with only its first page loaded: any of its songs
    // can start it, not just the loaded ones (#1300).
    app.playlist_pages.get_mut("open").unwrap().items.total = Some(5_000);
    let starts: Vec<_> = (0..50)
        .map(|_| app.shuffle_start("spotify:playlist:open"))
        .collect();
    assert!(starts.iter().all(|(uri, position)| {
        uri.is_none() && position.is_some_and(|position| position < 5_000)
    }));
    assert!(
        starts.iter().any(|(_, position)| *position > Some(2)),
        "never past the loaded rows"
    );

    // Nothing saved, nothing loaded: no offset to give.
    assert_eq!(app.shuffle_start("spotify:playlist:unknown"), (None, None));

    // Local playback: librespot picks the starting track itself.
    app.selected_device = None;
    assert!(matches!(app.target(), Target::Local));
    assert_eq!(
        app.shuffle_start("spotify:playlist:unopened"),
        (None, None),
        "librespot is left to draw its own"
    );
    assert_eq!(
        app.shuffle_start("spotify:playlist:open"),
        (None, None),
        "also when only some rows are loaded"
    );

    // A Sonos the Web API reports without an id needs the offset too.
    app.local_ready = false;
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(crate::api::models::Device::default()),
            is_playing: true,
            ..Default::default()
        },
        received_at: Instant::now(),
    });
    assert!(matches!(app.target(), Target::Remote(None)));
    let (_, position) = app.shuffle_start("spotify:playlist:unopened");
    assert!(position.is_some_and(|position| position < 57));
}

/// One song plays as a context of its own, so librespot's autoplay
/// follows it; a list stays a list.
#[test]
fn one_song_is_loaded_as_a_context() {
    let one = local_load(&PlayRequest::tracks(vec!["spotify:track:a".into()]), false);
    assert_eq!(one.context_uri.as_deref(), Some("spotify:track:a"));
    assert!(one.uris.is_empty() && !one.autoplay);
    let two = local_load(
        &PlayRequest::tracks(vec!["spotify:track:a".into(), "spotify:track:b".into()])
            .starting_at_index(1),
        true,
    );
    assert_eq!(two.context_uri, None);
    assert_eq!(two.uris.len(), 2);
    assert_eq!(two.offset_index, Some(1));
    // A chosen row keeps the list load straight; shuffle follows as a
    // command (see a_chosen_row_in_a_list_never_loads_shuffled).
    assert_eq!(two.shuffle, None);
    let episode = local_load(
        &PlayRequest::tracks(vec!["spotify:episode:e".into()]),
        false,
    );
    assert_eq!(episode.context_uri, None);
    assert_eq!(episode.uris.len(), 1);
}

/// A plain list that plays out seeds autoplay with its last song; a
/// stop anywhere else, a dropped session, or autoplay off does not.
#[test]
fn a_list_that_ends_seeds_autoplay_with_its_last_song() {
    let track = |uri: &str| {
        Some(crate::player::LocalTrack {
            uri: uri.into(),
            duration_ms: 200_000,
            ..Default::default()
        })
    };
    let playing = LocalState {
        playback: Playback::Playing,
        track: track("spotify:track:last"),
        position_ms: 198_500,
        connected: true,
        ..LocalState::default()
    };
    let stopped = LocalState {
        playback: Playback::Stopped,
        track: track("spotify:track:last"),
        connected: true,
        ..LocalState::default()
    };
    let list: Vec<String> = vec!["spotify:track:first".into(), "spotify:track:last".into()];
    assert_eq!(
        autoplay_seed(Some(&list), true, &playing, &stopped).as_deref(),
        Some("spotify:track:last")
    );
    assert_eq!(autoplay_seed(Some(&list), false, &playing, &stopped), None);
    assert_eq!(autoplay_seed(None, true, &playing, &stopped), None);
    let mid_song = LocalState {
        position_ms: 60_000,
        ..playing.clone()
    };
    assert_eq!(autoplay_seed(Some(&list), true, &mid_song, &stopped), None);
    let not_last = LocalState {
        track: track("spotify:track:first"),
        ..playing.clone()
    };
    assert_eq!(autoplay_seed(Some(&list), true, &not_last, &stopped), None);
    let dropped = LocalState {
        connected: false,
        ..stopped.clone()
    };
    assert_eq!(autoplay_seed(Some(&list), true, &playing, &dropped), None);
}

/// #1393: a song on its own whose autoplay request failed as it started
/// ends with nothing after it; its end asks Spotify again. A playlist
/// or album carries on by itself, so it is never seeded.
#[test]
fn a_song_on_its_own_that_ends_in_silence_seeds_autoplay() {
    let one = local_load(
        &PlayRequest::tracks(vec!["spotify:track:last".into()]),
        false,
    );
    let list = autoplay_list(&one);
    assert_eq!(
        list.as_deref(),
        Some(&["spotify:track:last".to_string()][..])
    );
    let track = Some(crate::player::LocalTrack {
        uri: "spotify:track:last".into(),
        duration_ms: 200_000,
        ..Default::default()
    });
    let playing = LocalState {
        playback: Playback::Playing,
        track: track.clone(),
        position_ms: 198_500,
        connected: true,
        ..LocalState::default()
    };
    let stopped = LocalState {
        playback: Playback::Stopped,
        track,
        connected: true,
        ..LocalState::default()
    };
    assert_eq!(
        autoplay_seed(list.as_deref(), true, &playing, &stopped).as_deref(),
        Some("spotify:track:last")
    );
    assert_eq!(
        autoplay_seed(list.as_deref(), false, &playing, &stopped),
        None
    );
    let tracks = local_load(
        &PlayRequest::tracks(vec!["spotify:track:a".into(), "spotify:track:b".into()]),
        false,
    );
    assert_eq!(autoplay_list(&tracks), Some(tracks.uris.clone()));
    for context in [
        "spotify:playlist:p",
        "spotify:album:a",
        "spotify:station:track:t",
    ] {
        let load = LoadSpec {
            context_uri: Some(context.into()),
            ..LoadSpec::default()
        };
        assert_eq!(autoplay_list(&load), None, "{context}");
    }
}
