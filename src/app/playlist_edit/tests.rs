use super::*;
use crate::app::testing::*;

/// Saving the edit dialog sends the public flag only when its switch
/// was used; a playlist nothing has described keeps whatever it was.
#[test]
fn saving_playlist_details_leaves_an_unknown_public_flag_alone() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    let save = |app: &mut App, public| {
        app.apply(
            Action::UpdatePlaylist {
                id: "pl1".into(),
                name: "Renamed".into(),
                description: String::new(),
                public,
                collaborative: None,
            },
            &ctx,
        );
        match app.backend.take_playlist_add_requests().as_slice() {
            [ApiRequest::UpdatePlaylist { public, .. }] => *public,
            sent => panic!("{sent:?}"),
        }
    };
    assert_eq!(save(&mut app, None), None);
    assert_eq!(save(&mut app, Some(false)), Some(false));
}

#[test]
fn saving_playlist_details_sends_only_what_changed() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.library.playlists = Loadable::Loaded(vec![Playlist {
        id: "pl1".into(),
        name: "Mix".into(),
        description: Some("<b>Old</b> notes".into()),
        public: Some(true),
        ..Playlist::default()
    }]);
    let save = |app: &mut App, name: &str, description: &str, public| {
        app.apply(
            Action::UpdatePlaylist {
                id: "pl1".into(),
                name: name.into(),
                description: description.into(),
                public,
                collaborative: None,
            },
            &ctx,
        );
        match app.backend.take_playlist_add_requests().as_slice() {
            [] => None,
            [
                ApiRequest::UpdatePlaylist {
                    name,
                    description,
                    public,
                    ..
                },
            ] => Some((name.clone(), description.clone(), *public)),
            sent => panic!("{sent:?}"),
        }
    };

    assert_eq!(
        save(&mut app, "Renamed", "Old notes", Some(true)),
        Some((Some("Renamed".into()), None, None)),
        "an untouched description is not sent back without its HTML"
    );
    assert_eq!(
        save(&mut app, "Mix", "New notes", Some(true)),
        Some((None, Some("New notes".into()), None))
    );
    assert_eq!(
        save(&mut app, "Mix", "Old notes", Some(false)),
        Some((None, None, Some(false)))
    );

    app.playlist_busy = false;
    let toasts = app.toasts.len();
    assert_eq!(save(&mut app, "Mix", "", Some(true)), None);
    assert!(!app.playlist_busy, "nothing was sent, so nothing waits");
    assert_eq!(app.toasts.len(), toasts + 1);
    assert_eq!(
        save(&mut app, "Renamed", "", Some(true)),
        Some((Some("Renamed".into()), None, None)),
        "clearing the description does not fail the rename"
    );
}

/// #1233: pages are made sure of on every frame. A playlist whose songs
/// never arrive read its disk cache, and logged any failure, each time,
/// until the log filled the disk. One read per generation is enough.
#[test]
fn a_playlist_that_never_loads_reads_its_disk_cache_once() {
    let mut app = test_app("playlist-cache-once");
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.network_reachable = false;
    let page = Page::Playlist("37i9dQZF1E8LT4nAANitx8".into());
    for _ in 0..100 {
        app.ensure_loaded(page.clone());
    }
    let loads = app.backend.take_playlist_cache_loads();
    assert_eq!(loads.len(), 1, "{loads:?}");

    // A read answered for an older generation is dropped, so an edit
    // that starts a new generation asks again, once.
    app.prepare_playlist_mutation("37i9dQZF1E8LT4nAANitx8");
    for _ in 0..100 {
        app.ensure_loaded(page.clone());
    }
    assert_eq!(app.backend.take_playlist_cache_loads().len(), 1);
}

#[test]
fn a_known_duplicate_opens_the_dialog_without_a_spotify_scan() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let honey = cached_playlist_row("spotify:track:honey");
    app.playlist_pages.insert(
        "best".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![honey.clone()],
                total: Some(1),
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );

    app.apply(
        Action::AddToPlaylist {
            playlist_id: "best".into(),
            playlist_name: "The best music ever".into(),
            items: vec![honey.playable().unwrap().clone()],
        },
        &egui::Context::default(),
    );

    assert!(!app.playlist_busy, "there is no duplicate scan to wait for");
    assert!(matches!(
        app.dialog,
        Some(Dialog::ConfirmPlaylistDuplicates {
            ref duplicate_uris,
            ..
        }) if duplicate_uris == &["spotify:track:honey"]
    ));
}

#[test]
fn positioned_playlist_additions_keep_partial_pages_and_ignore_old_reads() {
    for (base, position, scan_fails) in [
        (0, 1, false),
        (100, 101, false),
        (100, 102, true),
        (100, 50, false),
    ] {
        let mut app = headless_app();
        app.backend.set_offline(true);
        app.playlist_pages.insert(
            "target".into(),
            PlaylistPage {
                generation: 9,
                items_generation: 9,
                items: PagedList {
                    base_offset: base,
                    items: vec![
                        cached_playlist_row("spotify:track:a"),
                        cached_playlist_row("spotify:track:b"),
                    ],
                    total: Some(200),
                    next_offset: Some(base + 2),
                    loaded_once: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let item = cached_playlist_row("spotify:track:new")
            .playable()
            .unwrap()
            .clone();
        app.request_playlist_add("target".into(), "Target".into(), vec![item], Some(position));
        let mut sent = app.backend.take_playlist_add_requests();
        assert_eq!(sent.len(), 1);
        let ApiRequest::CheckPlaylistDuplicates {
            playlist_id,
            playlist_name,
            items,
            position: requested,
        } = sent.pop().unwrap()
        else {
            panic!("expected duplicate check");
        };
        assert_eq!(requested, Some(position));
        app.handle_api(ApiResponse::PlaylistDuplicatesChecked {
            playlist_id,
            playlist_name,
            items,
            position: requested,
            result: if scan_fails {
                Err(crate::api::ApiError::Network("offline".into()))
            } else {
                Ok(vec![])
            },
        });
        let page = &app.playlist_pages["target"];
        assert_eq!(page.items.total, Some(201));
        assert_eq!(page.items.next_offset, Some(base + 3));
        assert_eq!(
            page.items.base_offset,
            if position < base { base + 1 } else { base }
        );
        if position >= base {
            assert_eq!(page.items.items.len(), 3);
            assert_eq!(
                page.items.items[(position - base) as usize]
                    .playable()
                    .unwrap()
                    .uri(),
                "spotify:track:new"
            );
        } else {
            assert_eq!(page.items.items.len(), 2);
        }
        let held: Vec<_> = page
            .items
            .items
            .iter()
            .map(|row| row.playable().unwrap().uri().to_string())
            .collect();
        let sent = app.backend.take_playlist_add_requests();
        assert!(
            matches!(sent.as_slice(), [ApiRequest::AddToPlaylist { position: Some(at), .. }] if *at == position)
        );
        app.handle_api(ApiResponse::PlaylistItems {
            id: "target".into(),
            offset: base,
            generation: 9,
            result: Ok(crate::api::models::Page {
                items: vec![cached_playlist_row("spotify:track:old")],
                total: 200,
                ..Default::default()
            }),
        });
        assert_eq!(
            app.playlist_pages["target"]
                .items
                .items
                .iter()
                .map(|row| row.playable().unwrap().uri().to_string())
                .collect::<Vec<_>>(),
            held
        );
        app.handle_api(ApiResponse::PlaylistItemsChanged {
            id: "target".into(),
            message: String::new(),
            added: false,
            result: Ok(Some("new-snapshot".into())),
        });
        assert_eq!(
            app.playlist_pages["target"]
                .items
                .items
                .iter()
                .map(|row| row.playable().unwrap().uri().to_string())
                .collect::<Vec<_>>(),
            held
        );
    }
}

#[test]
fn duplicate_confirmation_keeps_the_requested_insertion_position() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "target".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![
                    cached_playlist_row("spotify:track:a"),
                    cached_playlist_row("spotify:track:b"),
                ],
                total: Some(2),
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let item = cached_playlist_row("spotify:track:b")
        .playable()
        .unwrap()
        .clone();
    app.request_playlist_add(
        "target".into(),
        "Target".into(),
        vec![item.clone()],
        Some(0),
    );
    assert!(app.backend.take_playlist_add_requests().is_empty());
    app.apply(Action::CloseDialog, &egui::Context::default());
    assert_eq!(app.playlist_pages["target"].items.items.len(), 2);
    app.request_playlist_add("target".into(), "Target".into(), vec![item], Some(0));
    let Some(Dialog::ConfirmPlaylistDuplicates {
        playlist_id,
        playlist_name,
        items,
        position,
        ..
    }) = app.dialog.take()
    else {
        panic!("duplicate confirmation");
    };
    assert_eq!(position, Some(0));
    app.apply(
        Action::ConfirmAddToPlaylist {
            playlist_id,
            playlist_name,
            items,
            position,
        },
        &egui::Context::default(),
    );
    assert_eq!(
        app.playlist_pages["target"]
            .items
            .items
            .iter()
            .map(|row| row.playable().unwrap().uri())
            .collect::<Vec<_>>(),
        ["spotify:track:b", "spotify:track:a", "spotify:track:b"]
    );
    assert!(matches!(
        app.backend.take_playlist_add_requests().as_slice(),
        [ApiRequest::AddToPlaylist {
            position: Some(0),
            ..
        }]
    ));
}

/// Copying picked songs puts their links on the clipboard, one per
/// line. Pasting links into an editable playlist appends the songs:
/// ones this app has shown get their rows at once, and the rest wait
/// only for Spotify to name them. Links that are not songs are left out.
#[test]
fn copied_and_pasted_song_links_append_to_an_editable_playlist() {
    // #given an editable playlist with one song
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "target".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: "target".into(),
                name: "Target".into(),
                collaborative: true,
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:old")],
                total: Some(1),
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let track = |id: &str| Track {
        id: Some(id.into()),
        uri: format!("spotify:track:{id}"),
        name: format!("Song {id}"),
        ..Default::default()
    };
    let song = |id: &str| PlayableItem::Track(track(id));
    let rows = |app: &App| {
        app.playlist_pages["target"]
            .items
            .items
            .iter()
            .map(|row| row.playable().unwrap().name().to_string())
            .collect::<Vec<_>>()
    };
    let ctx = egui::Context::default();

    // #when two songs are copied
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        app.apply(Action::CopySongs(vec![song("aaa"), song("bbb")]), ui.ctx());
    });
    output.textures_delta.clear();

    // #then their links are on the clipboard, one per line
    assert!(
        output
            .platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText(
                [
                    "https://open.spotify.com/track/aaa",
                    "https://open.spotify.com/track/bbb"
                ]
                .join(if cfg!(windows) { "\r\n" } else { "\n" })
            ))
    );

    // #when those links are pasted into the playlist
    app.apply(
        Action::PasteSongs {
            playlist_id: "target".into(),
            text: "https://open.spotify.com/track/aaa?si=x\r\nspotify:track:bbb\n".into(),
        },
        &ctx,
    );

    // #then their rows appear at once, named, and Spotify is asked to add them
    assert_eq!(rows(&app), ["", "Song aaa", "Song bbb"]);
    assert!(matches!(
        app.backend.take_playlist_add_requests().as_slice(),
        [ApiRequest::AddToPlaylist { uris, position: None, .. }]
            if uris == &["spotify:track:aaa", "spotify:track:bbb"]
    ));
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "target".into(),
        message: String::new(),
        added: false,
        result: Ok(Some("after-paste".into())),
    });

    // #when links to songs this app has not seen are pasted, with an album
    app.apply(
        Action::PasteSongs {
            playlist_id: "target".into(),
            text: "spotify:track:ccc https://open.spotify.com/album/xyz, spotify:track:ddd".into(),
        },
        &ctx,
    );

    // #then Spotify is asked about the songs, and nothing is added yet
    assert!(app.track_requests.contains("ccc"));
    assert!(app.track_requests.contains("ddd"));
    assert_eq!(rows(&app).len(), 3);
    assert!(app.backend.take_playlist_add_requests().is_empty());

    // #when Spotify names one song and has no other
    app.handle_api(ApiResponse::Track {
        id: "ccc".into(),
        result: Ok(track("ccc")),
    });
    assert!(app.backend.take_playlist_add_requests().is_empty());
    app.handle_api(ApiResponse::Track {
        id: "ddd".into(),
        result: Err(crate::api::client::ApiError::Status {
            status: 404,
            message: "not found".into(),
        }),
    });

    // #then the named song is appended and the other is reported
    assert_eq!(rows(&app), ["", "Song aaa", "Song bbb", "Song ccc"]);
    assert!(matches!(
        app.backend.take_playlist_add_requests().as_slice(),
        [ApiRequest::AddToPlaylist { uris, .. }] if uris == &["spotify:track:ccc"]
    ));
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message == "1 pasted link could not be added")
    );
    assert!(app.pending_pastes.is_empty());

    // #when the clipboard holds no song links
    app.apply(
        Action::PasteSongs {
            playlist_id: "target".into(),
            text: "just some words".into(),
        },
        &ctx,
    );

    // #then nothing is added, and the user is told why
    assert!(app.backend.take_playlist_add_requests().is_empty());
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message == "The clipboard has no Spotify song links")
    );

    // #when the playlist cannot be edited
    if let Loadable::Loaded(playlist) = &mut app.playlist_pages.get_mut("target").unwrap().playlist
    {
        playlist.collaborative = false;
    }
    app.apply(
        Action::PasteSongs {
            playlist_id: "target".into(),
            text: "spotify:track:aaa".into(),
        },
        &ctx,
    );

    // #then nothing is added to it
    assert_eq!(rows(&app).len(), 4);
    assert!(app.backend.take_playlist_add_requests().is_empty());
}

#[test]
fn appending_before_any_playlist_page_is_loaded_keeps_the_first_page_offset() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages
        .insert("target".into(), PlaylistPage::default());
    app.add_to_playlist_now(
        "target".into(),
        "Target".into(),
        vec![
            cached_playlist_row("spotify:track:new")
                .playable()
                .unwrap()
                .clone(),
        ],
        None,
    );
    assert_eq!(app.playlist_pages["target"].items.next_offset, Some(0));
    assert!(matches!(
        app.backend.take_playlist_add_requests().as_slice(),
        [ApiRequest::AddToPlaylist { position: None, .. }]
    ));
}

#[test]
fn playlist_refresh_waits_for_all_writes_and_their_confirmed_snapshot() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "edited".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: "edited".into(),
                snapshot_id: Some("old".into()),
                items_count: Some(TrackCount { total: 1 }),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:first")],
                total: Some(1),
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    for uri in ["spotify:track:second", "spotify:track:third"] {
        app.add_to_playlist_now(
            "edited".into(),
            "Edited".into(),
            vec![cached_playlist_row(uri).playable().unwrap().clone()],
            None,
        );
    }
    let generation = app.playlist_pages["edited"].generation;
    app.reload(Page::Playlist("edited".into()));
    assert!(
        app.backend.take_playlist_item_requests().is_empty(),
        "refresh must not read the rows before the pending writes finish"
    );
    let metadata = |snapshot: &str, total| ApiResponse::Playlist {
        id: "edited".into(),
        generation,
        result: Ok(Playlist {
            id: "edited".into(),
            snapshot_id: Some(snapshot.into()),
            items_count: Some(TrackCount { total }),
            ..Default::default()
        }),
    };
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "edited".into(),
        message: String::new(),
        added: false,
        result: Ok(Some("first-write".into())),
    });
    app.handle_api(metadata("first-write", 2));
    assert_eq!(app.playlist_pages["edited"].items.total, Some(3));
    assert!(app.backend.take_playlist_item_requests().is_empty());
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "edited".into(),
        message: String::new(),
        added: false,
        result: Ok(Some("second-write".into())),
    });
    app.handle_api(metadata("first-write", 2));
    assert_eq!(app.playlist_pages["edited"].items.total, Some(3));
    assert!(app.backend.take_playlist_item_requests().is_empty());
    assert!(app.playlist_pages["edited"].items.loading);

    app.handle_api(metadata("second-write", 3));
    let refreshed_generation = app.playlist_pages["edited"].generation;
    assert!(refreshed_generation > generation);
    assert_eq!(
        app.backend.take_playlist_item_requests(),
        [("edited".into(), 0, refreshed_generation)]
    );
    let rows = |generation, uris: &[&str]| ApiResponse::PlaylistItems {
        id: "edited".into(),
        offset: 0,
        generation,
        result: Ok(crate::api::models::Page {
            total: uris.len() as u32,
            items: uris.iter().map(|uri| cached_playlist_row(uri)).collect(),
            ..Default::default()
        }),
    };
    app.handle_api(rows(generation, &["spotify:track:first"]));
    assert_eq!(app.playlist_pages["edited"].items.items.len(), 3);
    assert!(app.playlist_pages["edited"].items.loading);
    let expected = [
        "spotify:track:first",
        "spotify:track:second",
        "spotify:track:third",
        "spotify:track:added-elsewhere",
    ];
    app.handle_api(rows(refreshed_generation, &expected));
    let page = &app.playlist_pages["edited"];
    assert!(!page.items.loading);
    assert_eq!(
        page.items
            .items
            .iter()
            .map(|row| row.playable().unwrap().uri())
            .collect::<Vec<_>>(),
        expected
    );
}

/// Done in the heart's checklist can add to several playlists that were
/// never read in full. Each one that already holds the song asks in
/// turn rather than replacing the question before it, and one without
/// it gets the song without closing the open question.
#[test]
fn duplicate_questions_for_several_playlists_follow_one_another() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let ctx = egui::Context::default();
    let item = cached_playlist_row("spotify:track:again")
        .playable()
        .unwrap()
        .clone();
    let playlists = [("mix", "Mix"), ("day", "Daylight"), ("run", "Run")];
    let sent = |app: &App| -> Vec<String> {
        app.backend
            .take_playlist_add_requests()
            .into_iter()
            .map(|request| match request {
                ApiRequest::CheckPlaylistDuplicates { playlist_id, .. } => {
                    format!("check {playlist_id}")
                }
                ApiRequest::AddToPlaylist { playlist_id, .. } => format!("add {playlist_id}"),
                _ => "other".into(),
            })
            .collect()
    };
    let asking = |app: &App| match &app.dialog {
        Some(Dialog::ConfirmPlaylistDuplicates { playlist_id, .. }) => Some(playlist_id.clone()),
        _ => None,
    };

    app.apply(
        Action::UpdatePlaylists {
            item: Box::new(item.clone()),
            add: playlists
                .iter()
                .map(|(id, name)| (id.to_string(), name.to_string()))
                .collect(),
            remove: Vec::new(),
        },
        &ctx,
    );
    assert_eq!(sent(&app), ["check mix", "check day", "check run"]);

    // Spotify finds the song in all but one of them.
    for (id, name) in playlists {
        let duplicates = if id == "day" {
            Vec::new()
        } else {
            vec![item.uri().to_string()]
        };
        app.handle_api(ApiResponse::PlaylistDuplicatesChecked {
            position: None,
            playlist_id: id.into(),
            playlist_name: name.into(),
            items: vec![item.clone()],
            result: Ok(duplicates),
        });
    }
    assert_eq!(asking(&app).as_deref(), Some("mix"));
    assert_eq!(sent(&app), ["add day"]);

    app.apply(Action::CloseDialog, &ctx);
    assert_eq!(asking(&app).as_deref(), Some("run"));
    assert!(sent(&app).is_empty(), "declining adds nothing");

    app.apply(
        Action::ConfirmAddToPlaylist {
            position: None,
            playlist_id: "run".into(),
            playlist_name: "Run".into(),
            items: vec![item.clone()],
        },
        &ctx,
    );
    assert!(app.dialog.is_none());
    assert_eq!(sent(&app), ["add run"]);
}

/// A duplicate question that arrives while New playlist is open waits
/// for it, so the name typed there and the songs it will add stay, and
/// shows once the playlist is created.
#[test]
fn a_duplicate_question_waits_for_new_playlist() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let ctx = egui::Context::default();
    let item = cached_playlist_row("spotify:track:again")
        .playable()
        .unwrap()
        .clone();
    app.dialog = Some(Dialog::CreatePlaylist {
        name: "Road trip".into(),
        public: false,
        add_uris: vec!["spotify:track:new".into()],
    });

    app.handle_api(ApiResponse::PlaylistDuplicatesChecked {
        position: None,
        playlist_id: "mix".into(),
        playlist_name: "Mix".into(),
        items: vec![item],
        result: Ok(vec!["spotify:track:again".into()]),
    });
    app.apply_actions(&ctx);
    assert!(matches!(
        app.dialog,
        Some(Dialog::CreatePlaylist {
            ref name,
            ref add_uris,
            ..
        }) if name == "Road trip" && add_uris == &["spotify:track:new"]
    ));

    app.handle_api(ApiResponse::PlaylistCreated(Ok(Playlist {
        id: "road".into(),
        uri: "spotify:playlist:road".into(),
        name: "Road trip".into(),
        ..Playlist::default()
    })));
    app.apply_actions(&ctx);
    assert!(matches!(
        app.dialog,
        Some(Dialog::ConfirmPlaylistDuplicates {
            ref playlist_id,
            ..
        }) if playlist_id == "mix"
    ));
}

/// Signing out drops the duplicate questions, the open one and those
/// waiting, so none of them adds to the old account's playlists later.
#[test]
fn reset_data_drops_duplicate_questions() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    for playlist_id in ["mix", "run"] {
        app.confirm_duplicates(Dialog::ConfirmPlaylistDuplicates {
            playlist_id: playlist_id.into(),
            playlist_name: playlist_id.into(),
            items: Vec::new(),
            position: None,
            duplicate_uris: Vec::new(),
        });
    }

    app.reset_data();
    assert!(app.dialog.is_none());
    app.apply(Action::CloseDialog, &ctx);
    assert!(app.dialog.is_none(), "no question from before follows");
}

#[test]
fn removing_a_song_updates_the_finite_extent_immediately() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let mut items = PagedList::default();
    items.restore_cached(
        vec![
            cached_playlist_row("spotify:track:remove"),
            cached_playlist_row("spotify:track:keep"),
        ],
        2,
        None,
    );
    app.playlist_pages.insert(
        "edit".into(),
        PlaylistPage {
            items,
            playlist: Loadable::Loaded(Playlist {
                items_count: Some(TrackCount { total: 2 }),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec!["spotify:track:remove".into()],
            positions: vec![0],
        },
        &egui::Context::default(),
    );
    let page = &app.playlist_pages["edit"];
    assert_eq!(page.items.total, Some(1));
    assert_eq!(page.items.items.len(), 1);
    assert_eq!(page.items.next_offset, None);
    assert_eq!(
        page.playlist
            .get()
            .unwrap()
            .items_count
            .as_ref()
            .unwrap()
            .total,
        1
    );
}

fn row_uris(app: &App) -> Vec<String> {
    app.playlist_pages["edit"]
        .items
        .items
        .iter()
        .map(|row| row.playable().unwrap().uri().to_string())
        .collect()
}

/// Removing one copy of a song the list holds twice removes that row
/// alone, on screen at once and through the session's by-index change,
/// never by URI, which would take every copy (#937).
#[test]
fn removing_one_copy_of_a_repeated_song_keeps_the_other() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    playlist_with_rows(
        &mut app,
        &[
            "spotify:track:twice",
            "spotify:track:keep",
            "spotify:track:twice",
        ],
    );
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec!["spotify:track:twice".into()],
            positions: vec![2],
        },
        &egui::Context::default(),
    );
    assert_eq!(
        row_uris(&app),
        ["spotify:track:twice", "spotify:track:keep"]
    );
    let page = &app.playlist_pages["edit"];
    assert_eq!(page.items.total, Some(2));
    assert_eq!(page.pending_writes, 1);
    assert_eq!(
        app.backend.take_playlist_row_removals(),
        [(
            "edit".to_string(),
            vec![crate::session_reads::RemovedRow {
                uri: "spotify:track:twice".into(),
                position: Some(2),
                copy: Some(1),
            }]
        )]
    );
}

/// Removing a `spotify:local:` file routes through the session's playlist
/// service rather than the Web API, which rejects local URIs with "Invalid
/// base62 id" (#1535).
#[test]
fn removing_a_local_file_from_a_playlist_uses_the_session() {
    let local = "spotify:local:Artist:Album:Song:180";
    let track = "spotify:track:keep";
    let other = "spotify:track:also";
    let ctx = egui::Context::default();

    // Single local file in a playlist loaded from the start.
    let mut app = headless_app();
    app.backend.set_offline(true);
    playlist_with_rows(&mut app, &[track, local, other]);
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec![local.into()],
            positions: vec![1],
        },
        &ctx,
    );
    assert_eq!(row_uris(&app), [track, other]);
    assert_eq!(app.playlist_pages["edit"].items.total, Some(2));
    assert_eq!(
        app.backend.take_playlist_row_removals(),
        [(
            "edit".to_string(),
            vec![crate::session_reads::RemovedRow {
                uri: local.into(),
                position: Some(1),
                copy: Some(0),
            }]
        )]
    );

    // Mixed selection containing a local file and a regular track.
    let mut app = headless_app();
    app.backend.set_offline(true);
    playlist_with_rows(&mut app, &[track, local, other]);
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec![track.into(), local.into()],
            positions: vec![0, 1],
        },
        &ctx,
    );
    assert_eq!(row_uris(&app), [other]);
    assert_eq!(
        app.backend.take_playlist_row_removals(),
        [(
            "edit".to_string(),
            vec![
                crate::session_reads::RemovedRow {
                    uri: local.into(),
                    position: Some(1),
                    copy: Some(0),
                },
                crate::session_reads::RemovedRow {
                    uri: track.into(),
                    position: Some(0),
                    copy: Some(0),
                },
            ]
        )]
    );

    // Distant scrollbar window (`base_offset > 0`): removes the right local
    // row, leaves `copy` unset so shifted lists are never guessed, and
    // preserves unrelated `local_additions` outside the loaded window.
    let mut app = headless_app();
    app.backend.set_offline(true);
    playlist_with_rows(&mut app, &[track, local, other]);
    let page = app.playlist_pages.get_mut("edit").unwrap();
    page.items.base_offset = 100;
    page.items.total = Some(103);
    page.local_additions
        .insert("spotify:track:elsewhere".into());
    page.local_additions.insert(local.into());
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec![local.into()],
            positions: vec![101],
        },
        &ctx,
    );
    assert_eq!(row_uris(&app), [track, other]);
    assert_eq!(app.playlist_pages["edit"].items.total, Some(102));
    assert!(
        app.playlist_pages["edit"]
            .local_additions
            .contains("spotify:track:elsewhere")
    );
    assert!(!app.playlist_pages["edit"].local_additions.contains(local));
    assert_eq!(
        app.backend.take_playlist_row_removals(),
        [(
            "edit".to_string(),
            vec![crate::session_reads::RemovedRow {
                uri: local.into(),
                position: Some(101),
                copy: None,
            }]
        )]
    );

    // Removal without positions (such as from the playlist checklist) still
    // stays off the Web API and matches `%20` vs `+` optimistically.
    let mut app = headless_app();
    app.backend.set_offline(true);
    let spaced_local = "spotify:local:The+Artist:An+Album:A+Song:215";
    let encoded_local = "spotify:local:The%20Artist:An%20Album:A%20Song:215";
    playlist_with_rows(&mut app, &[track, spaced_local, other]);
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec![encoded_local.into()],
            positions: vec![],
        },
        &ctx,
    );
    assert_eq!(row_uris(&app), [track, other]);
    assert!(!app.playlist_pages["edit"].refresh_after_write);
    assert_eq!(
        app.backend.take_playlist_row_removals(),
        [(
            "edit".to_string(),
            vec![crate::session_reads::RemovedRow {
                uri: encoded_local.into(),
                position: None,
                copy: None,
            }]
        )]
    );

    // Unpositioned local removal on a partial window (`base_offset > 0`)
    // schedules a reload after confirmation so window offsets stay exact.
    let mut app = headless_app();
    app.backend.set_offline(true);
    playlist_with_rows(&mut app, &[track, local, other]);
    let page = app.playlist_pages.get_mut("edit").unwrap();
    page.items.base_offset = 100;
    page.items.total = Some(103);
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec![local.into()],
            positions: vec![],
        },
        &ctx,
    );
    assert!(app.playlist_pages["edit"].refresh_after_write);
    assert_eq!(
        app.backend.take_playlist_row_removals(),
        [(
            "edit".to_string(),
            vec![crate::session_reads::RemovedRow {
                uri: local.into(),
                position: None,
                copy: None,
            }]
        )]
    );

    // A positioned local removal that cannot be verified locally keeps its
    // position so the session refuses instead of deleting every copy, and
    // does not optimistically delete the mismatched row at that index.
    let mut app = headless_app();
    app.backend.set_offline(true);
    playlist_with_rows(&mut app, &[track, local, other]);
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec![local.into()],
            positions: vec![0],
        },
        &ctx,
    );
    assert_eq!(row_uris(&app), [track, local, other]);
    assert_eq!(
        app.backend.take_playlist_row_removals(),
        [(
            "edit".to_string(),
            vec![crate::session_reads::RemovedRow {
                uri: local.into(),
                position: Some(0),
                copy: None,
            }]
        )]
    );
}

/// The session matches both spellings of a local file, so the copy number
/// sent to it has to count both too.
#[test]
fn local_file_copies_count_every_spelling() {
    let track = "spotify:track:a";
    let spaced = "spotify:local:The+Artist:An+Album:A+Song:215";
    let encoded = "spotify:local:The%20Artist:An%20Album:A%20Song:215";
    let mut app = headless_app();
    app.backend.set_offline(true);
    playlist_with_rows(&mut app, &[track, spaced, encoded]);
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec![encoded.into()],
            positions: vec![2],
        },
        &egui::Context::default(),
    );
    assert_eq!(row_uris(&app), [track, spaced]);
    assert_eq!(
        app.backend.take_playlist_row_removals(),
        [(
            "edit".to_string(),
            vec![crate::session_reads::RemovedRow {
                uri: encoded.into(),
                position: Some(2),
                copy: Some(1),
            }]
        )]
    );
}

/// A song held once, or a removal whose rows are unknown or do not hold
/// the song, keeps the Web API's removal by URI.
#[test]
fn removing_without_a_repeated_known_row_still_removes_by_uri() {
    let once = "spotify:track:once";
    let twice = "spotify:track:twice";
    for (uri, positions, left) in [
        (once, vec![0], vec![twice, twice]),
        (twice, vec![], vec![once]),
        (twice, vec![0], vec![once]),
    ] {
        let mut app = headless_app();
        app.backend.set_offline(true);
        playlist_with_rows(&mut app, &[once, twice, twice]);
        app.apply(
            Action::RemoveFromPlaylist {
                playlist_id: "edit".into(),
                uris: vec![uri.into()],
                positions,
            },
            &egui::Context::default(),
        );
        assert_eq!(row_uris(&app), left);
        assert!(app.backend.take_playlist_row_removals().is_empty());
    }
}

/// A playlist shared by invitation takes songs once Spotify's rootlist
/// says so, though the Web API calls it neither owned nor collaborative.
#[test]
fn a_playlist_shared_by_invitation_takes_songs() {
    // #given a friend's playlist in the library
    let mut app = headless_app();
    app.user = Some(User {
        id: "me".into(),
        ..User::default()
    });
    let theirs = Playlist {
        id: "shared".into(),
        name: "the Best Music Ever".into(),
        uri: "spotify:playlist:shared".into(),
        owner: crate::api::models::Owner {
            id: Some("friend".into()),
            ..Default::default()
        },
        ..Playlist::default()
    };
    let mut mine = theirs.clone();
    mine.id = "mine".into();
    mine.uri = "spotify:playlist:mine".into();
    mine.owner.id = Some("me".into());
    let mut public = theirs.clone();
    public.id = "public".into();
    public.uri = "spotify:playlist:public".into();
    app.library.playlists = Loadable::Loaded(vec![theirs.clone(), mine.clone(), public]);

    // #then only the account's own takes songs before Spotify's word
    assert!(app.can_edit_playlist(&mine));
    assert!(!app.can_edit_playlist(&theirs));
    assert_eq!(
        app.editable_playlists(),
        vec![("mine".to_string(), "the Best Music Ever".to_string())]
    );

    // #when the rootlist names the friend's playlist among the editable
    app.handle_backend_events(vec![Event::Rootlist {
        result: Ok(crate::player::Rootlist {
            entries: vec![crate::player::RootlistEntry::Playlist(
                "spotify:playlist:shared".into(),
            )],
            editable: ["spotify:playlist:shared".to_string()]
                .into_iter()
                .collect(),
        }),
    }]);

    // #then it takes songs, and the followed public one still does not
    assert!(app.can_edit_playlist(&theirs));
    let editable: Vec<String> = app
        .editable_playlists()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(editable, ["shared", "mine"]);
}

/// The player bar menu offers removal only while the playing track
/// comes from a playlist the account may edit.
#[test]
fn player_bar_menu_knows_its_editable_playlist() {
    // #given an owned playlist, a friend's, and one known by its page
    let mut app = headless_app();
    app.user = Some(User {
        id: "me".into(),
        ..User::default()
    });
    let mine = Playlist {
        id: "mine".into(),
        name: "Mine".into(),
        uri: "spotify:playlist:mine".into(),
        owner: crate::api::models::Owner {
            id: Some("me".into()),
            ..Default::default()
        },
        snapshot_id: Some("snap1".into()),
        ..Playlist::default()
    };
    let theirs = Playlist {
        id: "theirs".into(),
        name: "Theirs".into(),
        uri: "spotify:playlist:theirs".into(),
        owner: crate::api::models::Owner {
            id: Some("friend".into()),
            ..Default::default()
        },
        ..Playlist::default()
    };
    app.library.playlists = Loadable::Loaded(vec![mine.clone(), theirs]);
    app.playlist_pages.insert(
        "paged".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: "paged".into(),
                uri: "spotify:playlist:paged".into(),
                owner: crate::api::models::Owner {
                    id: Some("me".into()),
                    ..Default::default()
                },
                snapshot_id: Some("snap9".into()),
                ..Playlist::default()
            }),
            ..Default::default()
        },
    );
    let assume = |app: &mut App, uri: &str| {
        app.assumed_context = Some(AssumedContext {
            uri: uri.into(),
            shuffle: None,
            at: Instant::now(),
        });
    };

    // #when the owned playlist plays, its snapshot rides along
    assume(&mut app, "spotify:playlist:mine");
    assert_eq!(
        app.editable_context_playlist(),
        Some(RowContext::Context {
            uri: "spotify:playlist:mine".into(),
            editable_playlist: Some(("mine".into(), Some("snap1".into()))),
        })
    );

    // #when the page alone knows the playlist, it still counts
    assume(&mut app, "spotify:playlist:paged");
    assert_eq!(
        app.editable_context_playlist(),
        Some(RowContext::Context {
            uri: "spotify:playlist:paged".into(),
            editable_playlist: Some(("paged".into(), Some("snap9".into()))),
        })
    );

    // #then anything else stays quiet: a friend's list, an album,
    // Liked Songs, radio, and an unknown playlist
    for uri in [
        "spotify:playlist:theirs",
        "spotify:album:alb1",
        "spotify:user:me:collection",
        "spotify:station:track:xyz",
        "spotify:playlist:unloaded",
    ] {
        assume(&mut app, uri);
        assert_eq!(app.editable_context_playlist(), None, "{uri}");
    }
    app.assumed_context = None;
    assert_eq!(app.editable_context_playlist(), None, "no context");
}

#[test]
fn duplicate_network_reachability_events_do_not_refetch() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.open(Page::Playlist("incomplete_pl".into()));
    app.network_reachable = true;
    let _ = app.backend.take_playlist_item_requests();

    // Already reachable: duplicate reachability event must not trigger recovery
    app.handle_backend_events(vec![Event::NetworkStatus(true)]);

    assert!(app.backend.take_playlist_item_requests().is_empty());
}

/// Spotify refuses a public collaborative playlist and calls a shared one
/// public, so sharing says private too and a rename says neither.
#[test]
fn sharing_a_playlist_also_keeps_it_private() {
    let ctx = egui::Context::default();
    let mut app = test_app("collaborative-details");
    let mut save = |shared: bool, name: &str, public, collaborative| {
        app.library.playlists = Loadable::Loaded(vec![Playlist {
            id: "pl1".into(),
            name: "Mine".into(),
            public: Some(shared),
            collaborative: shared,
            ..Default::default()
        }]);
        app.apply(
            Action::UpdatePlaylist {
                id: "pl1".into(),
                name: name.into(),
                description: String::new(),
                public,
                collaborative,
            },
            &ctx,
        );
        match app.backend.take_playlist_add_requests().as_slice() {
            [] => None,
            [
                ApiRequest::UpdatePlaylist {
                    public,
                    collaborative,
                    ..
                },
            ] => Some((*public, *collaborative)),
            sent => panic!("{sent:?}"),
        }
    };
    let on = Some(true);
    let off = Some(false);
    assert_eq!(save(false, "Mine", off, on), Some((off, on)));
    assert_eq!(save(true, "Mine", off, off), Some((off, off)));
    assert_eq!(save(true, "Mine", on, off), Some((on, off)));
    assert_eq!(save(true, "Mine", off, on), None);
    assert_eq!(save(true, "Renamed", off, on), Some((None, None)));
}
