use super::*;
use crate::app::testing::*;

/// A header read over the streaming session carries no public flag,
/// and the edit dialog fills its switch from it, so the library list's
/// answer stands in.
#[test]
fn a_header_without_a_public_flag_takes_the_library_lists() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.library.playlists = Loadable::Loaded(vec![Playlist {
        id: "pl1".into(),
        public: Some(true),
        ..Playlist::default()
    }]);
    app.playlist_pages.insert(
        "pl1".into(),
        PlaylistPage {
            generation: 1,
            ..Default::default()
        },
    );
    app.handle_api(ApiResponse::Playlist {
        id: "pl1".into(),
        generation: 1,
        result: Ok(Playlist {
            id: "pl1".into(),
            name: "Mine".into(),
            ..Playlist::default()
        }),
    });
    let playlist = app.playlist_pages["pl1"].playlist.get().unwrap();
    assert_eq!(playlist.public, Some(true));
    assert_eq!(playlist.name, "Mine", "the rest is Spotify's answer");

    // Spotify's own answer outranks the list, and a playlist the list
    // does not hold stays unknown rather than guessed.
    app.handle_api(ApiResponse::Playlist {
        id: "pl1".into(),
        generation: 1,
        result: Ok(Playlist {
            id: "pl1".into(),
            public: Some(false),
            ..Playlist::default()
        }),
    });
    assert_eq!(
        app.playlist_pages["pl1"].playlist.get().unwrap().public,
        Some(false)
    );
    app.playlist_pages.insert(
        "pl2".into(),
        PlaylistPage {
            generation: 1,
            ..Default::default()
        },
    );
    app.handle_api(ApiResponse::Playlist {
        id: "pl2".into(),
        generation: 1,
        result: Ok(Playlist {
            id: "pl2".into(),
            ..Playlist::default()
        }),
    });
    assert_eq!(
        app.playlist_pages["pl2"].playlist.get().unwrap().public,
        None
    );

    // The list can arrive after the header: the page takes the flag
    // then, and a flag Spotify already gave stays.
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(crate::api::models::Page {
            items: vec![
                Playlist {
                    id: "pl1".into(),
                    public: Some(true),
                    ..Playlist::default()
                },
                Playlist {
                    id: "pl2".into(),
                    public: Some(true),
                    ..Playlist::default()
                },
            ],
            ..Default::default()
        }),
    });
    assert_eq!(
        app.playlist_pages["pl2"].playlist.get().unwrap().public,
        Some(true)
    );
    assert_eq!(
        app.playlist_pages["pl1"].playlist.get().unwrap().public,
        Some(false)
    );
}

/// A Blend opened from a link arrives as a playlist response, not a
/// header event, and names its members the same way.
#[test]
fn an_opened_blend_names_its_members_without_lookups() {
    use crate::api::models::BlendMember;

    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "blend".into(),
        PlaylistPage {
            generation: 1,
            ..Default::default()
        },
    );
    app.handle_api(ApiResponse::Playlist {
        id: "blend".into(),
        generation: 1,
        result: Ok(Playlist {
            id: "blend".into(),
            blend_members: vec![
                BlendMember {
                    id: "alice".into(),
                    name: Some("Alice".into()),
                    image: Some("https://i.scdn.co/image/a".into()),
                },
                BlendMember {
                    id: "bob".into(),
                    name: Some("Bob".into()),
                    image: None,
                },
            ],
            ..Playlist::default()
        }),
    });
    assert_eq!(
        app.user_names.get("alice"),
        Some(&Some("Alice".to_string()))
    );
    assert_eq!(
        app.user_images.get("alice").and_then(Option::as_deref),
        Some("https://i.scdn.co/image/a")
    );
    assert_eq!(app.user_names.get("bob"), Some(&Some("Bob".to_string())));
}

/// A playlist answer from an older generation is not taken, so it
/// cannot name Blend members over the page that is now showing.
#[test]
fn a_stale_playlist_answer_does_not_name_blend_members() {
    use crate::api::models::BlendMember;

    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "blend".into(),
        PlaylistPage {
            generation: 2,
            ..Default::default()
        },
    );
    let answer = |generation, id: &str, name: &str| ApiResponse::Playlist {
        id: "blend".into(),
        generation,
        result: Ok(Playlist {
            id: "blend".into(),
            blend_members: vec![BlendMember {
                id: id.into(),
                name: Some(name.into()),
                image: None,
            }],
            ..Playlist::default()
        }),
    };
    app.handle_api(answer(1, "alice", "Alice"));
    assert!(
        !app.user_names.contains_key("alice"),
        "an old answer is not taken"
    );
    app.handle_api(answer(2, "bob", "Bob"));
    assert_eq!(
        app.user_names.get("bob"),
        Some(&Some("Bob".to_string())),
        "the current answer is taken"
    );
}

#[test]
fn recommendations_transient_and_authentication_errors_stay_visible() {
    for error in [
        crate::api::ApiError::Network("offline".into()),
        crate::api::ApiError::RateLimited,
        crate::api::ApiError::NotSignedIn,
        crate::api::ApiError::Decode("invalid response".into()),
        crate::api::ApiError::Status {
            status: 401,
            message: "expired".into(),
        },
        crate::api::ApiError::Status {
            status: 500,
            message: "server error".into(),
        },
    ] {
        for initial in [Loadable::Loading, Loadable::Loaded(Vec::new())] {
            let mut app = listener_app();
            app.home.recommendations = initial;
            app.handle_api(ApiResponse::Recommendations {
                generation: app.home.generation,
                result: Err(error.clone()),
            });
            assert!(matches!(app.home.recommendations, Loadable::Failed(_)));
        }
    }
}

/// The streaming session does not always name a playlist's owner. The
/// account's own name stands in for its own lists, the library list's
/// for the rest it holds, in whichever order the answers arrive, and
/// a name Spotify gave stays.
#[test]
fn a_header_without_an_owner_name_takes_a_known_one() {
    use crate::api::models::{Owner, User};
    let owned_by = |id: &str, name: Option<&str>| Owner {
        id: Some(id.into()),
        display_name: name.map(str::to_string),
        uri: None,
    };
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "me".into(),
        display_name: Some("Mine".into()),
        ..User::default()
    });
    app.library.playlists = Loadable::Loaded(vec![Playlist {
        id: "pl2".into(),
        owner: owned_by("other", Some("Molly C.")),
        ..Playlist::default()
    }]);
    for id in ["pl1", "pl2", "pl3"] {
        app.playlist_pages.insert(
            id.into(),
            PlaylistPage {
                generation: 1,
                ..Default::default()
            },
        );
    }
    let header = |id: &str, owner: Owner| ApiResponse::Playlist {
        id: id.into(),
        generation: 1,
        result: Ok(Playlist {
            id: id.into(),
            owner,
            ..Playlist::default()
        }),
    };
    let shown = |app: &App, id: &str| {
        app.playlist_pages[id]
            .playlist
            .get()
            .unwrap()
            .owner_name()
            .to_string()
    };
    app.handle_api(header("pl1", owned_by("me", None)));
    app.handle_api(header("pl2", owned_by("other", None)));
    app.handle_api(header("pl3", owned_by("nobody", None)));
    assert_eq!(shown(&app, "pl1"), "Mine", "the account's own name");
    assert_eq!(shown(&app, "pl2"), "Molly C.", "the library list's");
    assert_eq!(
        shown(&app, "pl3"),
        "nobody",
        "the id until someone names them"
    );

    // The list can arrive after the header: the page takes the name
    // then, and a name Spotify already gave stays.
    app.handle_api(header("pl2", owned_by("other", Some("Molly"))));
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(crate::api::models::Page {
            items: vec![
                Playlist {
                    id: "pl2".into(),
                    owner: owned_by("other", Some("Molly C.")),
                    ..Playlist::default()
                },
                Playlist {
                    id: "pl3".into(),
                    owner: owned_by("nobody", Some("Nobody")),
                    ..Playlist::default()
                },
            ],
            ..Default::default()
        }),
    });
    assert_eq!(shown(&app, "pl3"), "Nobody");
    assert_eq!(shown(&app, "pl2"), "Molly");
}

/// Save as playlist creates the playlist and then adds its songs. The
/// confirmed add is enough to look for the mosaic, even while every read
/// so far still describes the empty playlist.
#[test]
fn a_confirmed_add_to_a_new_playlist_looks_for_its_mosaic() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.library.playlists = Loadable::Loaded(Vec::new());
    app.library.playlists_whole = true;
    app.dialog = Some(Dialog::CreatePlaylist {
        name: "Road trip".into(),
        public: false,
        add_uris: vec!["spotify:track:new".into()],
    });
    let empty = Playlist {
        id: "road".into(),
        uri: "spotify:playlist:road".into(),
        name: "Road trip".into(),
        owner: crate::api::models::Owner {
            id: Some("alice".into()),
            ..Default::default()
        },
        items_count: Some(crate::api::models::TrackCount { total: 0 }),
        ..Playlist::default()
    };
    app.handle_api(ApiResponse::PlaylistCreated(Ok(empty.clone())));
    let generation = app
        .playlist_pages
        .entry("road".into())
        .or_default()
        .generation;
    app.handle_api(ApiResponse::Playlist {
        id: "road".into(),
        generation,
        result: Ok(empty),
    });
    assert!(app.playlist_pages["road"].cover_read_at.is_none());
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "road".into(),
        message: String::new(),
        added: true,
        result: Ok(Some("written".into())),
    });
    assert!(app.playlist_pages["road"].cover_read_at.is_some());
    app.backend.shutdown();
}

#[test]
fn old_upload_completion_does_not_change_a_reopened_dialog() {
    for succeeds in [false, true] {
        for newer_upload in [None, Some(2)] {
            let mut app = test_app("reopened-cover-upload");
            app.dialog = Some(cover_dialog(None));
            let selected = test_cover();
            if let Some(Dialog::EditPlaylist { cover, .. }) = &mut app.dialog {
                cover.selection = Some(selected.clone());
                cover.uploading = Some(1);
            }
            app.dialog = None;
            app.dialog = Some(cover_dialog(Some(3)));
            if let Some(Dialog::EditPlaylist { cover, .. }) = &mut app.dialog {
                cover.selection = Some(selected.clone());
                cover.uploading = newer_upload;
                cover.error = Some("Newer selection error".into());
            }
            app.cover_uploads
                .insert("pl1".into(), newer_upload.unwrap_or(1));
            app.handle_api(ApiResponse::PlaylistCoverUploaded {
                id: "pl1".into(),
                request: 1,
                previous_urls: vec![],
                cover: selected.clone(),
                result: if succeeds {
                    Ok(())
                } else {
                    Err(crate::api::ApiError::Status {
                        status: 403,
                        message: "Forbidden".into(),
                    })
                },
            });
            let Some(Dialog::EditPlaylist { cover, .. }) = &app.dialog else {
                panic!()
            };
            assert_eq!(cover.selection.as_ref().unwrap().uri, selected.uri);
            assert_eq!(cover.uploading, newer_upload);
            assert_eq!(cover.request, Some(3));
            assert_eq!(cover.error.as_deref(), Some("Newer selection error"));
            app.backend.shutdown();
        }
    }
}

/// Refresh on a podcast keeps its episodes on screen, asks Spotify
/// again instead of reusing the loaded page, puts the new episodes in
/// place of the old ones, and keeps the podcast if the refresh fails.
#[test]
fn refreshing_a_podcast_replaces_its_episodes_in_place() {
    use crate::api::models::{Episode, Page as ApiPage, Show};
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "test".into(),
    };
    let episodes = |ids: &[&str]| ApiPage {
        items: ids
            .iter()
            .map(|id| Episode {
                id: (*id).into(),
                uri: format!("spotify:episode:{id}"),
                ..Episode::default()
            })
            .collect(),
        total: ids.len() as u32,
        limit: 50,
        offset: 0,
        next: None,
    };
    let show = |ids: &[&str]| Show {
        id: "sh1".into(),
        uri: "spotify:show:sh1".into(),
        name: "Rework".into(),
        episodes: Some(episodes(ids)),
        ..Show::default()
    };
    let shown = |app: &App| {
        app.show_pages["sh1"]
            .episodes
            .items
            .iter()
            .map(|episode| episode.id.clone())
            .collect::<Vec<_>>()
    };
    app.apply(Action::Open(Page::Show("sh1".into())), &ctx);
    app.handle_api(ApiResponse::Show {
        id: "sh1".into(),
        result: Ok(show(&["old"])),
    });
    assert_eq!(shown(&app), ["old"]);

    app.apply(Action::Reload(Page::Show("sh1".into())), &ctx);
    let page = &app.show_pages["sh1"];
    assert!(page.episodes.loading, "the menu item reads Refreshing…");
    assert!(
        matches!(page.show, Loadable::Loaded(_)),
        "the podcast stays"
    );
    assert_eq!(shown(&app), ["old"], "the episodes stay while it loads");

    app.handle_api(ApiResponse::Show {
        id: "sh1".into(),
        result: Ok(show(&["new", "old"])),
    });
    assert_eq!(shown(&app), ["new", "old"], "the new episode appears");
    assert!(!app.show_pages["sh1"].episodes.loading);

    app.apply(Action::Reload(Page::Show("sh1".into())), &ctx);
    app.handle_api(ApiResponse::Show {
        id: "sh1".into(),
        result: Err(crate::api::client::ApiError::Network("offline".into())),
    });
    let page = &app.show_pages["sh1"];
    assert!(
        matches!(page.show, Loadable::Loaded(_)),
        "a failure keeps it"
    );
    assert_eq!(shown(&app), ["new", "old"]);
    assert!(page.episodes.error.is_some(), "and offers Retry");
    app.backend.shutdown();
}

#[test]
fn precise_album_types_are_requested_only_for_web_singles_and_once_per_uri() {
    use crate::api::models::{Page as ApiPage, SavedAlbum};

    let mut app = headless_app();
    app.backend.set_offline(true);
    let first = web_album("spotify:album:first", "single", Some("single"));
    let second = web_album("spotify:album:second", "single", Some("single"));
    let detail = web_album("spotify:album:detail", "single", None);
    let album = web_album("spotify:album:album", "album", Some("album"));
    let compilation = web_album(
        "spotify:album:compilation",
        "compilation",
        Some("compilation"),
    );
    let appears_on = web_album("spotify:album:appears", "single", Some("appears_on"));

    app.handle_api(ApiResponse::SavedAlbums {
        offset: 0,
        result: Ok(ApiPage {
            items: vec![
                SavedAlbum {
                    album: first.clone(),
                    ..SavedAlbum::default()
                },
                SavedAlbum {
                    album: compilation,
                    ..SavedAlbum::default()
                },
                SavedAlbum {
                    album,
                    ..SavedAlbum::default()
                },
            ],
            ..ApiPage::default()
        }),
    });
    assert_eq!(
        app.backend.take_album_type_requests(),
        vec![vec![first.uri.clone()]]
    );

    app.artist_pages
        .insert("artist".into(), ArtistPage::default());
    app.handle_api(ApiResponse::ArtistAlbums {
        id: "artist".into(),
        groups: "album,single,compilation,appears_on".into(),
        offset: 0,
        result: Ok(ApiPage {
            items: vec![first, second.clone(), appears_on],
            ..ApiPage::default()
        }),
    });
    assert_eq!(
        app.backend.take_album_type_requests(),
        vec![vec![second.uri.clone()]]
    );

    app.album_pages
        .insert(detail.id.clone(), AlbumPage::default());
    app.handle_api(ApiResponse::Album {
        id: detail.id.clone(),
        result: Ok(detail.clone()),
    });
    assert_eq!(
        app.backend.take_album_type_requests(),
        vec![vec![detail.uri.clone()]]
    );

    app.handle_api(ApiResponse::Album {
        id: detail.id.clone(),
        result: Ok(detail),
    });
    assert!(app.backend.take_album_type_requests().is_empty());
}

#[test]
fn navigating_past_the_cache_limit_keeps_edits_until_every_write_and_snapshot_is_confirmed() {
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
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            cache_checked: true,
            ..Default::default()
        },
    );
    app.open(Page::Playlist("edited".into()));
    for uri in ["spotify:track:second", "spotify:track:third"] {
        app.apply(
            Action::ConfirmAddToPlaylist {
                position: None,
                playlist_id: "edited".into(),
                playlist_name: "Edited".into(),
                items: vec![cached_playlist_row(uri).playable().unwrap().clone()],
            },
            &egui::Context::default(),
        );
    }
    assert_eq!(app.playlist_pages["edited"].pending_writes, 2);
    for i in 0..25 {
        seed_playlist(&mut app, &format!("other-{i}"));
    }
    app.open(Page::Playlist("edited".into()));
    let rows = |app: &App| {
        app.playlist_pages["edited"]
            .items
            .items
            .iter()
            .filter_map(|item| item.playable().map(|item| item.uri().to_string()))
            .collect::<Vec<_>>()
    };
    let expected = [
        "spotify:track:first",
        "spotify:track:second",
        "spotify:track:third",
    ];
    assert_eq!(rows(&app), expected);
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "edited".into(),
        message: String::new(),
        added: false,
        result: Ok(Some("first-write".into())),
    });
    let generation = app.playlist_pages["edited"].generation;
    let metadata = |snapshot: &str| ApiResponse::Playlist {
        id: "edited".into(),
        generation,
        result: Ok(Playlist {
            id: "edited".into(),
            snapshot_id: Some(snapshot.into()),
            items_count: Some(TrackCount { total: 3 }),
            ..Default::default()
        }),
    };
    app.handle_api(metadata("first-write"));
    assert_eq!(app.playlist_pages["edited"].pending_writes, 1);
    assert_eq!(
        app.playlist_pages["edited"].optimistic_snapshot.as_deref(),
        Some("first-write"),
        "metadata cannot confirm the page while another write is pending"
    );
    for i in 25..50 {
        seed_playlist(&mut app, &format!("other-{i}"));
    }
    assert_eq!(rows(&app), expected, "one write is still pending");
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "edited".into(),
        message: String::new(),
        added: false,
        result: Ok(Some("second-write".into())),
    });
    app.handle_api(metadata("first-write"));
    for i in 50..75 {
        seed_playlist(&mut app, &format!("other-{i}"));
    }
    app.open(Page::Playlist("edited".into()));
    assert_eq!(
        rows(&app),
        expected,
        "lagging metadata cannot lose the edit"
    );
    app.handle_api(metadata("second-write"));
    for i in 75..100 {
        seed_playlist(&mut app, &format!("other-{i}"));
    }
    assert!(
        !app.playlist_pages.contains_key("edited"),
        "confirmed edits stop protecting an old page"
    );
    assert!(app.playlist_pages.len() <= 12);
}

#[test]
fn playlist_row_cache_extends_without_cloning_old_rows_or_losing_null_slots() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "rows".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![
                    cached_playlist_row("spotify:track:first"),
                    Default::default(),
                ],
                total: Some(100),
                next_offset: Some(2),
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let cached = |app: &mut App| {
        let page = app.playlist_pages.remove("rows").unwrap();
        let result = crate::ui::collection::playlist_cached_table_items(
            app,
            "rows",
            page.generation,
            &page.items,
            None,
            "",
        );
        app.playlist_pages.insert("rows".into(), page);
        result
    };
    let (rows, positions, _) = cached(&mut app);
    assert_eq!(positions.as_slice(), [0]);
    let old_rows = Arc::as_ptr(&rows);
    let old_positions = Arc::as_ptr(&positions);
    drop(rows);
    drop(positions);

    app.handle_api(ApiResponse::PlaylistItems {
        id: "rows".into(),
        offset: 2,
        generation: 0,
        result: Ok(crate::api::models::Page {
            items: vec![
                cached_playlist_row("spotify:track:second"),
                Default::default(),
            ],
            total: 100,
            limit: 2,
            offset: 2,
            next: Some("next".into()),
        }),
    });
    let (rows, positions, _) = cached(&mut app);
    assert_eq!(Arc::as_ptr(&rows), old_rows, "old rows were rebuilt");
    assert_eq!(Arc::as_ptr(&positions), old_positions);
    assert_eq!(positions.as_slice(), [0, 2]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].0.uri(), "spotify:track:second");
}

#[test]
fn changing_playlist_items_keeps_the_library_visible() {
    let mut app = headless_app();
    app.library.playlists = Loadable::Loaded(vec![
        Playlist {
            id: "changed".into(),
            snapshot_id: Some("old".into()),
            ..Default::default()
        },
        Playlist {
            id: "untouched".into(),
            snapshot_id: Some("same".into()),
            ..Default::default()
        },
    ]);
    app.playlist_pages.insert(
        "changed".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: "changed".into(),
                snapshot_id: Some("old".into()),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:held")],
                total: Some(1),
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );

    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "changed".into(),
        message: "Added to Playlist".into(),
        added: false,
        result: Ok(Some("new".into())),
    });

    let playlists = app
        .library
        .playlists
        .get()
        .expect("the loaded library stays on screen");
    assert_eq!(playlists.len(), 2);
    assert_eq!(playlists[0].snapshot_id.as_deref(), Some("new"));
    assert_eq!(playlists[1].snapshot_id.as_deref(), Some("same"));
    let open = app.playlist_pages["changed"]
        .playlist
        .get()
        .expect("the playlist page");
    assert_eq!(open.snapshot_id.as_deref(), Some("new"));
    assert_eq!(
        app.playlist_pages["changed"].items.items.len(),
        1,
        "a successful write does not throw away the loaded playlist"
    );
}

#[test]
fn stale_playlist_metadata_cannot_undo_a_successful_write() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "best".into(),
        PlaylistPage {
            generation: 4,
            playlist: Loadable::Loaded(Playlist {
                id: "best".into(),
                snapshot_id: Some("before".into()),
                items_count: Some(TrackCount { total: 2 }),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![
                    cached_playlist_row("spotify:track:one"),
                    cached_playlist_row("spotify:track:honey"),
                ],
                total: Some(2),
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "best".into(),
        message: String::new(),
        added: false,
        result: Ok(Some("after".into())),
    });

    app.handle_api(ApiResponse::Playlist {
        id: "best".into(),
        generation: 4,
        result: Ok(Playlist {
            id: "best".into(),
            snapshot_id: Some("before".into()),
            items_count: Some(TrackCount { total: 1 }),
            ..Default::default()
        }),
    });

    let page = &app.playlist_pages["best"];
    assert_eq!(
        page.playlist
            .get()
            .and_then(|playlist| playlist.snapshot_id.as_deref()),
        Some("after")
    );
    assert_eq!(page.items.total, Some(2));
    assert_eq!(page.items.items.len(), 2);
    assert_eq!(page.snapshot_rechecks, 1);
    assert!(page.snapshot_recheck_at.is_some());

    app.handle_api(ApiResponse::Playlist {
        id: "best".into(),
        generation: 4,
        result: Ok(Playlist {
            id: "best".into(),
            snapshot_id: Some("after".into()),
            items_count: Some(TrackCount { total: 2 }),
            ..Default::default()
        }),
    });

    let page = &app.playlist_pages["best"];
    assert_eq!(page.optimistic_snapshot, None);
    assert_eq!(page.snapshot_rechecks, 0);
    assert_eq!(page.snapshot_recheck_at, None, "nothing left to ask again");
    assert_eq!(page.items.total, Some(2));
}

#[test]
fn adding_an_existing_song_asks_before_writing_it_again() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_busy = true;

    app.handle_api(ApiResponse::PlaylistDuplicatesChecked {
        position: None,
        playlist_id: "mix".into(),
        playlist_name: "Night mix".into(),
        items: vec![
            cached_playlist_row("spotify:track:again")
                .playable()
                .unwrap()
                .clone(),
        ],
        result: Ok(vec!["spotify:track:again".into()]),
    });

    assert!(!app.playlist_busy, "the confirmation is interactive");
    assert!(matches!(
        app.dialog,
        Some(Dialog::ConfirmPlaylistDuplicates {
            ref playlist_id,
            ref duplicate_uris,
            ..
        }) if playlist_id == "mix" && duplicate_uris.len() == 1
    ));

    app.apply(
        Action::ConfirmAddToPlaylist {
            position: None,
            playlist_id: "mix".into(),
            playlist_name: "Night mix".into(),
            items: vec![
                cached_playlist_row("spotify:track:again")
                    .playable()
                    .unwrap()
                    .clone(),
            ],
        },
        &egui::Context::default(),
    );

    assert!(app.dialog.is_none());
    assert!(app.playlist_busy, "the confirmed write is in flight");
}

#[test]
fn a_song_not_in_the_playlist_needs_no_confirmation() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_busy = true;

    app.handle_api(ApiResponse::PlaylistDuplicatesChecked {
        position: None,
        playlist_id: "mix".into(),
        playlist_name: "Night mix".into(),
        items: vec![
            cached_playlist_row("spotify:track:new")
                .playable()
                .unwrap()
                .clone(),
        ],
        result: Ok(Vec::new()),
    });

    assert!(app.dialog.is_none());
    assert!(app.playlist_busy, "the playlist write follows the check");
}

/// Creates the playlist "radio" with two songs, as Save as playlist on a
/// radio does, and opens it.
fn app_creating_a_playlist_with_songs() -> App {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.network_reachable = true;
    let ctx = egui::Context::default();
    app.apply(
        Action::CreatePlaylist {
            name: "Song Radio".into(),
            public: false,
            add_uris: vec!["spotify:track:one".into(), "spotify:track:two".into()],
        },
        &ctx,
    );
    app.handle_api(ApiResponse::PlaylistCreated(Ok(Playlist {
        id: "radio".into(),
        uri: "spotify:playlist:radio".into(),
        name: "Song Radio".into(),
        snapshot_id: Some("empty".into()),
        ..Playlist::default()
    })));
    app.apply_actions(&ctx);
    app.backend.take_playlist_item_requests();
    app
}

/// A playlist created with songs (a saved radio) opens at once; the
/// write that adds the songs can finish before the page's first reads
/// come back, and the page must still end up showing the songs.
#[test]
fn a_new_playlist_shows_the_songs_it_was_created_with() {
    for items_first in [false, true] {
        let mut app = app_creating_a_playlist_with_songs();
        let generation = app.playlist_pages["radio"].generation;
        let empty_rows = ApiResponse::PlaylistItems {
            id: "radio".into(),
            offset: 0,
            generation,
            result: Ok(crate::api::models::Page {
                items: Vec::new(),
                total: 0,
                limit: 50,
                offset: 0,
                next: None,
            }),
        };
        let written = ApiResponse::PlaylistItemsChanged {
            added: false,
            id: "radio".into(),
            message: String::new(),
            result: Ok(Some("filled".into())),
        };
        if items_first {
            app.handle_api(empty_rows);
            app.handle_api(written);
        } else {
            app.handle_api(written);
            app.handle_api(empty_rows);
        }
        let generation = app.playlist_pages["radio"].generation;
        app.handle_api(ApiResponse::Playlist {
            id: "radio".into(),
            generation,
            result: Ok(Playlist {
                id: "radio".into(),
                snapshot_id: Some("filled".into()),
                items_count: Some(TrackCount { total: 2 }),
                ..Default::default()
            }),
        });
        let generation = app.playlist_pages["radio"].generation;
        assert_eq!(
            app.backend.take_playlist_item_requests(),
            [("radio".into(), 0, generation)],
            "the confirmed write asks for the songs"
        );
        app.handle_api(ApiResponse::PlaylistItems {
            id: "radio".into(),
            offset: 0,
            generation,
            result: Ok(crate::api::models::Page {
                items: vec![
                    cached_playlist_row("spotify:track:one"),
                    cached_playlist_row("spotify:track:two"),
                ],
                total: 2,
                limit: 50,
                offset: 0,
                next: None,
            }),
        });
        let rows = &app.playlist_pages["radio"].items;
        assert!(!rows.loading);
        assert_eq!(
            rows.items
                .iter()
                .map(|row| row.playable().unwrap().uri())
                .collect::<Vec<_>>(),
            ["spotify:track:one", "spotify:track:two"]
        );
        app.backend.shutdown();
    }
}

/// A new playlist has no rows of its own to hold while Spotify's
/// snapshot lags its first write, so once the rechecks run out it shows
/// what Spotify reports rather than staying on placeholders.
#[test]
fn a_new_playlist_whose_snapshot_never_catches_up_still_loads() {
    let mut app = app_creating_a_playlist_with_songs();
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        added: false,
        id: "radio".into(),
        message: String::new(),
        result: Ok(Some("filled".into())),
    });
    for _ in 0..4 {
        let generation = app.playlist_pages["radio"].generation;
        app.handle_api(ApiResponse::Playlist {
            id: "radio".into(),
            generation,
            result: Ok(Playlist {
                id: "radio".into(),
                name: "Song Radio".into(),
                snapshot_id: Some("empty".into()),
                ..Default::default()
            }),
        });
    }
    let page = &app.playlist_pages["radio"];
    assert!(page.playlist.get().is_some(), "the header is shown");
    assert_eq!(page.optimistic_snapshot, None);
    assert_eq!(
        app.backend.take_playlist_item_requests(),
        [("radio".into(), 0, page.generation)],
        "the songs are asked for"
    );
    app.backend.shutdown();
}

/// A failed header read marks the new playlist's rows as read without
/// giving it any. Opened again while the snapshot still lags, the page
/// must not wait on a header it never shows.
#[test]
fn a_new_playlist_read_again_after_a_failure_still_loads() {
    let mut app = app_creating_a_playlist_with_songs();
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        added: false,
        id: "radio".into(),
        message: String::new(),
        result: Ok(Some("filled".into())),
    });
    let generation = app.playlist_pages["radio"].generation;
    app.handle_api(ApiResponse::Playlist {
        id: "radio".into(),
        generation,
        result: Err(crate::api::ApiError::Network("offline".into())),
    });
    assert!(app.playlist_pages["radio"].items.loaded_once);
    app.open(Page::Playlist("radio".into()));
    assert!(app.playlist_pages["radio"].playlist.is_loading());
    for _ in 0..4 {
        let generation = app.playlist_pages["radio"].generation;
        app.handle_api(ApiResponse::Playlist {
            id: "radio".into(),
            generation,
            result: Ok(Playlist {
                id: "radio".into(),
                name: "Song Radio".into(),
                snapshot_id: Some("empty".into()),
                ..Default::default()
            }),
        });
    }
    assert!(
        app.playlist_pages["radio"].playlist.get().is_some(),
        "the header is shown"
    );
    app.backend.shutdown();
}

/// Another Spotify device with the receiver's name does not take over.
#[test]
fn a_receiver_takes_over_by_its_own_id_when_names_clash() {
    let mut app = headless_app();
    let speaker = crate::zeroconf::Receiver {
        name: "nest audio".into(),
        device_id: Some(crate::cast::device_id("nest audio")),
        address: "192.0.2.1".parse().unwrap(),
        port: 8009,
        path: "/".into(),
        cast: true,
    };
    app.receivers = vec![speaker.clone()];
    app.handle_backend_events(vec![Event::ReceiverActivated {
        name: speaker.name.clone(),
        result: Ok(()),
    }]);
    app.handle_api(ApiResponse::Devices(Ok(vec![
        Device {
            id: Some("phone".into()),
            name: speaker.name.clone(),
            ..Device::default()
        },
        Device {
            id: speaker.device_id.clone(),
            name: speaker.name.clone(),
            ..Device::default()
        },
    ])));

    let transfers = app.backend.take_transfer_requests();
    assert!(
        matches!(
            transfers.as_slice(),
            [ApiRequest::Transfer { device_id, .. }] if Some(device_id) == speaker.device_id.as_ref()
        ),
        "{transfers:?}"
    );
    app.backend.shutdown();
}

/// Marking an episode shows at once wherever it is listed, and a later
/// answer from Spotify, which knows nothing of the mark, does not undo it.
#[test]
fn a_marked_episode_stays_marked_when_spotify_answers_again() {
    use crate::api::models::{Episode, Page as ApiPage};
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.user = Some(User {
        id: "ana".into(),
        ..Default::default()
    });
    let id = "sh0".to_string();
    app.show_pages.insert(id.clone(), Default::default());
    let answer = vec![Episode {
        uri: "spotify:episode:a".into(),
        ..Default::default()
    }];
    let page = |items: &[Episode]| {
        Ok(ApiPage {
            items: items.to_vec(),
            ..Default::default()
        })
    };
    app.handle_api(ApiResponse::ShowEpisodes {
        id: id.clone(),
        offset: 0,
        result: page(&answer),
    });
    let first = |app: &App| app.show_pages["sh0"].episodes.items[0].clone();
    let uri = answer[0].uri.clone();
    let played = true;
    app.apply(
        Action::MarkEpisode {
            uri: uri.clone(),
            played,
        },
        &ctx,
    );
    assert_eq!(first(&app).resume_point.unwrap().fully_played, played);
    app.handle_api(ApiResponse::ShowEpisodes {
        id,
        offset: 0,
        result: page(&answer),
    });
    assert_eq!(first(&app).resume_point.unwrap().fully_played, played);
    app.backend.shutdown();
}
