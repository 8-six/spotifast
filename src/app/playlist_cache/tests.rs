use super::*;
use crate::app::testing::*;

/// A song the Web API had greyed out stays greyed out when the session
/// reads the rows, at every place it recurs, whether the Web API's word
/// came from an earlier page or from the disk cache of a visit the
/// playlist has changed since. Rows it never described stay unknown,
/// and a song it later calls playable is no longer greyed out.
#[test]
fn a_session_read_keeps_a_songs_known_unavailability() {
    let mut app = headless_app();
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    let row = |uri: &str, is_playable: Option<bool>| crate::api::models::PlaylistItem {
        item: Some(PlayableItem::Track(Track {
            uri: uri.into(),
            is_playable,
            ..Default::default()
        })),
        ..Default::default()
    };
    let items =
        |id: &str, rows: Vec<crate::api::models::PlaylistItem>| ApiResponse::PlaylistItems {
            id: id.into(),
            offset: 0,
            generation: 0,
            result: Ok(crate::api::models::Page {
                total: rows.len() as u32,
                limit: 50,
                items: rows,
                ..Default::default()
            }),
        };
    let rows = |app: &App, id: &str| {
        app.playlist_pages[id]
            .items
            .items
            .iter()
            .map(|item| match item.playable() {
                Some(PlayableItem::Track(track)) => track.is_playable,
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    // The Web API's word from an earlier page of the same list.
    app.playlist_pages
        .insert("pl1".into(), PlaylistPage::default());
    app.handle_api(items(
        "pl1",
        vec![
            row("spotify:track:gone", Some(false)),
            row("spotify:track:fine", Some(true)),
            row("spotify:track:gone", Some(false)),
        ],
    ));
    app.handle_api(items(
        "pl1",
        vec![
            row("spotify:track:gone", None),
            row("spotify:track:fine", None),
            row("spotify:track:new", None),
            row("spotify:track:gone", None),
        ],
    ));
    assert_eq!(rows(&app, "pl1"), [Some(false), None, None, Some(false)]);

    // The Web API's word from the disk cache of another visit, read
    // after the session page arrived and never adopted, the playlist
    // having changed since.
    app.playlist_pages.insert(
        "pl2".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: "pl2".into(),
                snapshot_id: Some("now".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    app.handle_api(items(
        "pl2",
        vec![
            row("spotify:track:other", None),
            row("spotify:track:fine", None),
        ],
    ));
    app.receive_playlist_cache(
        "alice",
        "pl2",
        0,
        Some(PlaylistCache {
            snapshot: "then".into(),
            items: vec![row("spotify:track:other", Some(false))],
            total: 1,
            next_offset: None,
            appendable: false,
        }),
    );
    assert_eq!(
        rows(&app, "pl2"),
        [Some(false), None],
        "the cache's word reaches the rows already shown"
    );
    assert!(
        app.playlist_pages["pl2"].pending_cache.is_none(),
        "though the stale cache itself is not adopted"
    );

    // A song the Web API later calls playable is no longer greyed out.
    app.handle_api(items("pl2", vec![row("spotify:track:other", Some(true))]));
    app.handle_api(items("pl2", vec![row("spotify:track:other", None)]));
    assert_eq!(rows(&app, "pl2"), [None]);
}

#[test]
fn playlist_availability_prefers_fresh_answers_to_late_disk_caches() {
    for fresh in [true, false] {
        let mut app = headless_app();
        app.user = Some(User {
            id: "alice".into(),
            ..Default::default()
        });
        receive_availability_rows(&mut app, "pl1", Some(fresh));
        receive_availability_rows(&mut app, "pl2", None);
        app.receive_playlist_cache("alice", "pl2", 0, old_availability_cache(!fresh));
        receive_availability_rows(&mut app, "pl3", None);
        assert_eq!(
            shown_availability(&mut app, "pl3"),
            (!fresh).then_some(false)
        );
    }
}

#[test]
fn playlist_availability_from_disk_reaches_rows_already_drawn() {
    let mut app = headless_app();
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    receive_availability_rows(&mut app, "pl1", None);
    assert_eq!(shown_availability(&mut app, "pl1"), None);
    app.receive_playlist_cache("alice", "pl1", 0, old_availability_cache(false));
    assert_eq!(shown_availability(&mut app, "pl1"), Some(false));
}

#[test]
fn playlist_availability_stays_fresh_when_a_cached_prefix_is_adopted() {
    let mut app = headless_app();
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    receive_availability_rows(&mut app, "pl1", Some(true));
    app.playlist_pages.insert(
        "pl2".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: "pl2".into(),
                snapshot_id: Some("then".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    app.receive_playlist_cache("alice", "pl2", 0, old_availability_cache(false));
    assert_eq!(shown_availability(&mut app, "pl2"), Some(true));
}

#[test]
fn adding_to_a_loaded_playlist_is_immediate_and_keeps_its_cache() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.library.playlists = Loadable::Loaded(vec![Playlist {
        id: "best".into(),
        snapshot_id: Some("old".into()),
        items_count: Some(TrackCount { total: 1 }),
        ..Default::default()
    }]);
    app.playlist_pages.insert(
        "best".into(),
        PlaylistPage {
            generation: 7,
            items_generation: 7,
            playlist: Loadable::Loaded(Playlist {
                id: "best".into(),
                snapshot_id: Some("old".into()),
                items_count: Some(TrackCount { total: 1 }),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:one")],
                total: Some(1),
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            cache_checked: true,
            cache_saved_through: Some(1),
            ..Default::default()
        },
    );
    let added = cached_playlist_row("spotify:track:honey")
        .playable()
        .unwrap()
        .clone();

    app.apply(
        Action::ConfirmAddToPlaylist {
            position: None,
            playlist_id: "best".into(),
            playlist_name: "The best music ever".into(),
            items: vec![added],
        },
        &egui::Context::default(),
    );

    let page = &app.playlist_pages["best"];
    assert_eq!(page.items.items.len(), 2, "the new row is shown at once");
    assert_eq!(page.items.total, Some(2));
    assert_eq!(page.items.next_offset, None);
    assert_eq!(
        page.items.items[0].playable().map(PlayableItem::uri),
        Some("spotify:track:one"),
        "the held rows are not discarded"
    );
    assert!(page.local_additions.contains("spotify:track:honey"));
    assert_eq!(page.cache_saved_through, None);

    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "best".into(),
        message: "Added to The best music ever".into(),
        added: false,
        result: Ok(Some("new".into())),
    });

    let page = &app.playlist_pages["best"];
    assert_eq!(page.items.items.len(), 2);
    assert_eq!(
        page.playlist
            .get()
            .and_then(|playlist| playlist.snapshot_id.as_deref()),
        Some("new")
    );
    assert_eq!(page.cache_saved_through, None);
    assert!(page.cache_write_pending.is_some());
    let generation = page.generation;
    app.receive_playlist_cache_stored("alice", "best", generation, "new", true);
    assert_eq!(app.playlist_pages["best"].cache_saved_through, Some(2));
    assert_eq!(app.library.playlists.get().unwrap()[0].track_total(), 2);
}

#[test]
fn confirmed_playlist_edit_waits_for_old_checkpoint_then_saves_new_snapshot() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.playlist_pages.insert(
        "best".into(),
        PlaylistPage {
            generation: 7,
            items_generation: 7,
            playlist: Loadable::Loaded(Playlist {
                id: "best".into(),
                snapshot_id: Some("old".into()),
                items_count: Some(TrackCount { total: 1 }),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:one")],
                total: Some(1),
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            cache_checked: true,
            ..Default::default()
        },
    );
    app.checkpoint_playlist_cache("best");
    let old_generation = app.playlist_pages["best"].generation;
    assert_eq!(
        app.playlist_pages["best"]
            .cache_write_pending
            .as_ref()
            .map(|write| write.snapshot.as_str()),
        Some("old")
    );

    let added = cached_playlist_row("spotify:track:honey")
        .playable()
        .unwrap()
        .clone();
    app.apply(
        Action::ConfirmAddToPlaylist {
            position: None,
            playlist_id: "best".into(),
            playlist_name: "The best music ever".into(),
            items: vec![added],
        },
        &egui::Context::default(),
    );
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "best".into(),
        message: String::new(),
        added: false,
        result: Ok(Some("new".into())),
    });
    assert_eq!(
        app.playlist_pages["best"]
            .cache_write_pending
            .as_ref()
            .map(|write| write.snapshot.as_str()),
        Some("old"),
        "the confirmed edit must wait for the older disk write"
    );

    app.receive_playlist_cache_stored("alice", "best", old_generation, "old", true);
    let page = &app.playlist_pages["best"];
    assert_eq!(page.items.items.len(), 2);
    assert_eq!(page.cache_saved_through, None);
    assert_eq!(
        page.cache_write_pending
            .as_ref()
            .map(|write| write.snapshot.as_str()),
        Some("new"),
        "the stale completion must request the edited snapshot"
    );
    let new_generation = page.generation;
    app.receive_playlist_cache_stored("alice", "best", new_generation, "new", true);
    assert_eq!(app.playlist_pages["best"].cache_saved_through, Some(2));
}

#[test]
fn playlist_cache_waits_until_all_optimistic_writes_are_confirmed() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.playlist_pages.insert(
        "mix".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: "mix".into(),
                snapshot_id: Some("before".into()),
                items_count: Some(TrackCount { total: 2 }),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:shown"); 2],
                total: Some(2),
                next_offset: None,
                loaded_once: true,
                ..Default::default()
            },
            cache_checked: true,
            pending_writes: 2,
            ..Default::default()
        },
    );
    app.checkpoint_playlist_cache("mix");
    assert_eq!(app.playlist_pages["mix"].cache_saved_through, None);
    for (snapshot, saved) in [("first-write", None), ("both-writes", None)] {
        app.handle_api(ApiResponse::PlaylistItemsChanged {
            id: "mix".into(),
            message: String::new(),
            added: false,
            result: Ok(Some(snapshot.into())),
        });
        assert_eq!(app.playlist_pages["mix"].cache_saved_through, saved);
        assert_eq!(
            app.playlist_pages["mix"].items.items.len(),
            2,
            "pending edits stay visible while disk persistence waits"
        );
    }
    assert!(app.playlist_pages["mix"].cache_write_pending.is_some());
    app.receive_playlist_cache_stored("alice", "mix", 0, "both-writes", true);
    assert_eq!(app.playlist_pages["mix"].cache_saved_through, Some(2));
}

#[test]
fn a_matching_partial_playlist_cache_resumes_at_its_next_page() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "large".into(),
        PlaylistPage {
            generation: 7,
            playlist: Loadable::Loaded(Playlist {
                snapshot_id: Some("current".into()),
                ..Default::default()
            }),
            items: PagedList {
                loading: true,
                ..Default::default()
            },
            pending_cache: Some(PlaylistCache {
                snapshot: "current".into(),
                items: vec![
                    cached_playlist_row("spotify:track:one"),
                    cached_playlist_row("spotify:track:two"),
                ],
                total: 10_000,
                next_offset: Some(500),
                appendable: true,
            }),
            cache_checked: true,
            ..Default::default()
        },
    );

    app.try_adopt_playlist_cache("large");

    let page = &app.playlist_pages["large"];
    assert_eq!(page.items.items.len(), 2);
    assert_eq!(page.items.total, Some(10_000));
    assert_eq!(page.items.next_offset, Some(500));
    assert_eq!(page.cache_saved_through, Some(500));
    assert_eq!(page.cache_restored_through, Some(500));
    assert!(page.cache_append_valid);
    assert!(page.items.can_load_more());
    assert_eq!(
        app.backend.take_playlist_sample_requests(),
        vec![("large".into(), 9_950, 7)],
        "restoring a prefix still samples the final page once"
    );

    // The offset-zero request starts alongside the cache read. Its late
    // answer must not replace the longer prefix that was restored.
    app.handle_api(ApiResponse::PlaylistItems {
        id: "large".into(),
        offset: 0,
        generation: 7,
        result: Ok(crate::api::models::Page {
            items: vec![cached_playlist_row("spotify:track:stale")],
            total: 10_000,
            limit: PLAYLIST_PAGE_SIZE,
            offset: 0,
            next: Some("next".into()),
        }),
    });
    let page = &app.playlist_pages["large"];
    assert_eq!(page.items.items.len(), 2);
    assert_eq!(
        page.items.items[0].playable().map(PlayableItem::uri),
        Some("spotify:track:one")
    );
    assert_eq!(page.items.next_offset, Some(500));

    // Reopening a valid incremental cache must not rewrite its prefix.
    app.checkpoint_playlist_cache("large");
    assert!(app.playlist_pages["large"].cache_write_pending.is_none());
    let page = app.playlist_pages.get_mut("large").unwrap();
    page.items
        .items
        .push(cached_playlist_row("spotify:track:three"));
    page.items.next_offset = Some(1_000);
    app.checkpoint_playlist_cache("large");
    assert!(
        app.playlist_pages["large"]
            .cache_write_pending
            .as_ref()
            .is_some_and(|pending| !pending.replacing)
    );
}

#[test]
fn a_partial_playlist_cache_from_an_old_snapshot_is_not_shown() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "changed".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                snapshot_id: Some("new".into()),
                ..Default::default()
            }),
            pending_cache: Some(PlaylistCache {
                snapshot: "old".into(),
                items: vec![cached_playlist_row("spotify:track:old")],
                total: 10_000,
                next_offset: Some(500),
                appendable: false,
            }),
            cache_checked: true,
            ..Default::default()
        },
    );

    app.try_adopt_playlist_cache("changed");

    let page = &app.playlist_pages["changed"];
    assert!(page.items.items.is_empty());
    assert!(page.pending_cache.is_none());
    assert_eq!(page.cache_saved_through, None);
    assert_eq!(page.cache_restored_through, None);
}

#[test]
fn playlist_cache_checkpoints_are_periodic_and_include_completion() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.playlist_pages.insert(
        "large".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                snapshot_id: Some("current".into()),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:one")],
                total: Some(10_000),
                next_offset: Some(50),
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );

    app.checkpoint_playlist_cache("large");
    assert_eq!(
        app.playlist_pages["large"].cache_saved_through, None,
        "a short new prefix must not overwrite a longer cache before it is read"
    );
    app.playlist_pages
        .get_mut("large")
        .expect("the playlist")
        .cache_checked = true;
    app.checkpoint_playlist_cache("large");
    assert_eq!(app.playlist_pages["large"].cache_saved_through, None);
    assert!(
        app.playlist_pages["large"]
            .cache_write_pending
            .as_ref()
            .is_some_and(|pending| pending.replacing)
    );
    app.receive_playlist_cache_stored("alice", "large", 0, "current", true);
    assert_eq!(app.playlist_pages["large"].cache_saved_through, Some(50));

    app.playlist_pages
        .get_mut("large")
        .expect("the playlist")
        .items
        .next_offset = Some(100);
    app.checkpoint_playlist_cache("large");
    assert_eq!(
        app.playlist_pages["large"].cache_saved_through,
        Some(50),
        "one more page is too small to rewrite the growing cache"
    );

    app.playlist_pages
        .get_mut("large")
        .expect("the playlist")
        .items
        .items
        .push(cached_playlist_row("spotify:track:two"));
    app.playlist_pages
        .get_mut("large")
        .expect("the playlist")
        .items
        .next_offset = Some(550);
    app.checkpoint_playlist_cache("large");
    assert_eq!(app.playlist_pages["large"].cache_saved_through, Some(50));
    assert!(
        app.playlist_pages["large"]
            .cache_write_pending
            .as_ref()
            .is_some_and(|pending| !pending.replacing)
    );
    app.receive_playlist_cache_stored("alice", "large", 0, "current", true);
    assert_eq!(app.playlist_pages["large"].cache_saved_through, Some(550));
    assert_eq!(app.playlist_pages["large"].cache_saved_rows, 2);

    let page = app.playlist_pages.get_mut("large").expect("the playlist");
    page.items.total = Some(575);
    page.items.next_offset = None;
    app.checkpoint_playlist_cache("large");
    assert_eq!(app.playlist_pages["large"].cache_saved_through, Some(550));
    assert!(
        app.playlist_pages["large"]
            .cache_write_pending
            .as_ref()
            .is_some_and(|pending| pending.replacing)
    );
    app.receive_playlist_cache_stored("alice", "large", 0, "current", true);
    assert_eq!(
        app.playlist_pages["large"].cache_saved_through,
        Some(575),
        "the final short interval is still saved"
    );
}

#[test]
fn playlist_cache_waits_for_the_previous_playlist_write() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    for id in ["first", "second"] {
        app.playlist_pages.insert(
            id.into(),
            PlaylistPage {
                playlist: Loadable::Loaded(Playlist {
                    id: id.into(),
                    snapshot_id: Some("current".into()),
                    ..Default::default()
                }),
                items: PagedList {
                    items: vec![cached_playlist_row("spotify:track:one")],
                    total: Some(1),
                    next_offset: None,
                    loaded_once: true,
                    ..Default::default()
                },
                cache_checked: true,
                ..Default::default()
            },
        );
    }

    app.checkpoint_playlist_cache("first");
    app.checkpoint_playlist_cache("second");
    assert!(app.playlist_pages["first"].cache_write_pending.is_some());
    assert!(app.playlist_pages["second"].cache_write_pending.is_none());

    // A page may be evicted while its disk write is still in progress.
    app.playlist_pages.remove("first");
    app.receive_playlist_cache_stored("alice", "first", 0, "current", true);
    assert!(app.playlist_pages["second"].cache_write_pending.is_some());
    app.receive_playlist_cache_stored("alice", "second", 0, "current", true);
    assert_eq!(app.playlist_pages["second"].cache_saved_through, Some(1));
}

#[test]
fn failed_playlist_cache_append_rebuilds_from_the_last_confirmed_checkpoint() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.playlist_pages.insert(
        "large".into(),
        PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                snapshot_id: Some("current".into()),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![
                    cached_playlist_row("spotify:track:one"),
                    cached_playlist_row("spotify:track:two"),
                ],
                total: Some(1_000),
                next_offset: Some(550),
                loaded_once: true,
                ..Default::default()
            },
            cache_checked: true,
            cache_saved_through: Some(50),
            cache_saved_rows: 1,
            cache_saved_total: Some(1_000),
            cache_append_valid: true,
            ..Default::default()
        },
    );

    app.checkpoint_playlist_cache("large");
    assert!(
        app.playlist_pages["large"]
            .cache_write_pending
            .as_ref()
            .is_some_and(|pending| !pending.replacing)
    );
    app.receive_playlist_cache_stored("alice", "large", 0, "current", false);
    assert_eq!(app.playlist_pages["large"].cache_saved_through, Some(50));
    assert!(
        app.playlist_pages["large"]
            .cache_write_pending
            .as_ref()
            .is_some_and(|pending| pending.replacing)
    );
    app.receive_playlist_cache_stored("alice", "large", 0, "current", true);
    assert_eq!(app.playlist_pages["large"].cache_saved_through, Some(550));
    assert_eq!(app.playlist_pages["large"].cache_saved_rows, 2);
}

#[test]
fn refresh_metadata_cannot_cache_rows_from_the_previous_generation() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.playlist_pages.insert(
        "changed".into(),
        PlaylistPage {
            generation: 9,
            items_generation: 8,
            playlist: Loadable::Loaded(Playlist {
                snapshot_id: Some("old".into()),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:old")],
                total: Some(500),
                next_offset: Some(50),
                loaded_once: true,
                ..Default::default()
            },
            cache_checked: true,
            tail_checked: true,
            ..Default::default()
        },
    );

    app.handle_api(ApiResponse::Playlist {
        id: "changed".into(),
        generation: 9,
        result: Ok(Playlist {
            snapshot_id: Some("new".into()),
            ..Default::default()
        }),
    });

    let page = &app.playlist_pages["changed"];
    assert_eq!(page.cache_saved_through, None);
    assert_eq!(page.items_generation, 8);
    assert_eq!(
        page.items.items[0].playable().map(PlayableItem::uri),
        Some("spotify:track:old")
    );

    app.handle_api(ApiResponse::PlaylistItems {
        id: "changed".into(),
        offset: 0,
        generation: 9,
        result: Ok(crate::api::models::Page {
            items: vec![cached_playlist_row("spotify:track:new")],
            total: 500,
            limit: PLAYLIST_PAGE_SIZE,
            offset: 0,
            next: Some("next".into()),
        }),
    });
    let page = &app.playlist_pages["changed"];
    assert_eq!(page.items_generation, 9);
    assert_eq!(page.cache_saved_through, None);
    assert!(page.cache_write_pending.is_some());
    app.receive_playlist_cache_stored("alice", "changed", 9, "new", true);
    let page = &app.playlist_pages["changed"];
    assert_eq!(page.cache_saved_through, Some(50));
    assert_eq!(
        page.items.items[0].playable().map(PlayableItem::uri),
        Some("spotify:track:new")
    );
}
