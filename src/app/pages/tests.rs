use super::*;
use crate::app::testing::*;

#[test]
fn popular_tracks_retry_once_when_the_session_becomes_ready_in_either_order() {
    for soloist in [false, true] {
        for error_after_ready in [false, true] {
            let mut app = headless_app();
            app.settings.soloist_enabled = soloist;
            app.local_ready = false;
            app.artist_pages
                .insert("artist".into(), ArtistPage::default());
            app.handle_api(ApiResponse::Artist {
                id: "artist".into(),
                result: Ok(Artist {
                    id: "artist".into(),
                    ..Default::default()
                }),
            });
            assert!(app.artist_pages["artist"].top_tracks_without_session);
            let ready = || LocalPlayback::Ready {
                device_id: "device".into(),
            };
            let first_generation = app.artist_pages["artist"].top_tracks_generation;
            let refused = |generation| ApiResponse::ArtistTopTracks {
                id: "artist".into(),
                generation,
                result: Err(crate::api::ApiError::Status {
                    status: 403,
                    message: "Forbidden".into(),
                }),
            };
            if error_after_ready {
                app.handle_playback(ready());
                assert!(
                    app.artist_pages["artist"].top_tracks_without_session,
                    "wait for the pending request; do not duplicate it"
                );
                app.handle_api(refused(first_generation));
            } else {
                app.handle_api(refused(first_generation));
                assert!(matches!(
                    app.artist_pages["artist"].top_tracks,
                    Loadable::Failed(_)
                ));
                app.handle_playback(ready());
            }
            assert!(app.artist_pages["artist"].top_tracks.is_loading());
            assert!(!app.artist_pages["artist"].top_tracks_without_session);
            app.handle_api(refused(app.artist_pages["artist"].top_tracks_generation));
            app.handle_playback(ready());
            assert!(
                matches!(app.artist_pages["artist"].top_tracks, Loadable::Failed(_)),
                "a refused session retry must not loop"
            );
            app.backend.shutdown();
        }
    }
}

#[test]
fn popular_tracks_ignore_old_replies_after_page_recreation_and_account_reset() {
    for reset_account in [false, true] {
        let mut app = headless_app();
        app.local_ready = false;
        app.artist_pages
            .insert("artist".into(), ArtistPage::default());
        app.request_artist_top_tracks("artist");
        let old = app.artist_pages["artist"].top_tracks_generation;
        if reset_account {
            app.reset_data();
        } else {
            app.artist_pages.remove("artist");
        }
        app.artist_pages
            .insert("artist".into(), ArtistPage::default());
        app.local_ready = false;
        app.request_artist_top_tracks("artist");
        let current = app.artist_pages["artist"].top_tracks_generation;
        assert_ne!(old, current);
        app.local_ready = true;
        let failure = |generation| ApiResponse::ArtistTopTracks {
            id: "artist".into(),
            generation,
            result: Err(crate::api::ApiError::Status {
                status: 403,
                message: "Forbidden".into(),
            }),
        };
        app.handle_api(failure(old));
        assert_eq!(
            app.artist_pages["artist"].top_tracks_generation, current,
            "old failure must not start a retry"
        );
        assert!(app.artist_pages["artist"].top_tracks.is_loading());
        let tracks = vec![Track {
            id: Some("current".into()),
            ..Default::default()
        }];
        app.handle_api(ApiResponse::ArtistTopTracks {
            id: "artist".into(),
            generation: current,
            result: Ok(tracks.clone()),
        });
        app.handle_api(failure(old));
        app.handle_api(ApiResponse::ArtistTopTracks {
            id: "artist".into(),
            generation: old,
            result: Ok(Vec::new()),
        });
        assert_eq!(
            app.artist_pages["artist"].top_tracks.get(),
            Some(&tracks),
            "stale failure or success must not replace current tracks"
        );
        app.backend.shutdown();
    }
}

#[test]
fn popular_tracks_keep_successful_lists_when_the_session_connects() {
    for tracks in [
        Vec::new(),
        vec![Track {
            id: Some("track".into()),
            ..Default::default()
        }],
    ] {
        let mut app = headless_app();
        app.local_ready = false;
        app.artist_pages
            .insert("artist".into(), ArtistPage::default());
        app.request_artist_top_tracks("artist");
        app.handle_api(ApiResponse::ArtistTopTracks {
            id: "artist".into(),
            generation: app.artist_pages["artist"].top_tracks_generation,
            result: Ok(tracks.clone()),
        });
        app.handle_playback(LocalPlayback::Ready {
            device_id: "device".into(),
        });
        assert_eq!(
            app.artist_pages["artist"].top_tracks.get().unwrap().len(),
            tracks.len()
        );
        assert!(!app.artist_pages["artist"].top_tracks_without_session);
        app.reset_data();
        assert!(
            app.artist_pages.is_empty(),
            "retry state must not survive sign-out"
        );
        app.backend.shutdown();
    }
}

/// Following, unfollowing or editing a playlist reads the library's
/// playlists again from the top, while the list shown stays. A later
/// page asked for before that belongs to the old list: taking it made
/// that page the whole list, and the pages it led on to ran beside the
/// new ones and repeated them.
#[test]
fn a_playlist_page_asked_for_before_a_reload_is_not_taken() {
    let mut app = headless_app();
    app.backend.set_offline(true);

    app.load_playlists();
    let old = app.library.playlists_generation;
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: old,
        result: Ok(playlist_page(&["a", "b"], 0, 3)),
    });
    // The second page is on its way when following a playlist reloads.
    app.handle_api(ApiResponse::PlaylistFollowChanged {
        id: "new".into(),
        followed: true,
        result: Ok(()),
    });
    let shown = playlist_ids(&["a", "b"]);
    assert_eq!(listed_playlists(&app), shown, "the list shown stays");
    let new = app.library.playlists_generation;
    assert_ne!(new, old, "a reload is a new load");
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation: old,
        result: Ok(playlist_page(&["c"], 2, 3)),
    });
    assert_eq!(
        listed_playlists(&app),
        shown,
        "the late page is not the reloaded list"
    );
    assert_eq!(app.library.playlists_next, None, "and asks for nothing");

    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: new,
        result: Ok(playlist_page(&["new", "a"], 0, 4)),
    });
    assert_eq!(
        listed_playlists(&app),
        shown,
        "the reloaded list replaces it only once whole"
    );
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation: new,
        result: Ok(playlist_page(&["b", "c"], 2, 4)),
    });
    let whole = playlist_ids(&["new", "a", "b", "c"]);
    assert_eq!(listed_playlists(&app), whole);
    // Another answer for a page already taken adds nothing.
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation: new,
        result: Ok(playlist_page(&["b", "c"], 2, 4)),
    });
    assert_eq!(listed_playlists(&app), whole);
}

/// Scrolling on before the session is ready asks for later rows the
/// same way. When those fail, they are asked for again from where they
/// were, and the rows above them stay (#1643).
#[test]
fn later_playlist_rows_that_failed_before_the_session_are_read_again_over_it() {
    for answered_after_ready in [false, true] {
        let (mut app, generation) = playlist_opened_without_session();
        app.handle_api(weekly_header(generation, true));
        app.handle_api(weekly_row(generation, 0, true));
        app.load_more(Page::Playlist("weekly".into()));
        let later = [("weekly".to_string(), 1, generation)];
        assert_eq!(app.backend.take_playlist_item_requests(), later);
        if answered_after_ready {
            app.handle_playback(session_ready());
            app.handle_api(weekly_row(generation, 1, false));
        } else {
            app.handle_api(weekly_row(generation, 1, false));
            app.handle_playback(session_ready());
        }
        assert_eq!(app.backend.take_playlist_item_requests(), later);
        app.handle_api(weekly_row(generation, 1, true));
        let items = &app.playlist_pages["weekly"].items;
        assert_eq!(items.items.len(), 2);
        assert!(items.error.is_none());
    }
}

/// Refresh keeps the rows shown while it reads them again from the first.
/// When that read fails without a session, it is the first rows that are
/// asked for once the session is ready, not those after the rows kept.
#[test]
fn a_refresh_that_failed_before_the_session_reads_the_first_rows_again() {
    let (mut app, generation) = playlist_opened_without_session();
    app.handle_api(weekly_header(generation, true));
    app.handle_api(weekly_row(generation, 0, true));
    app.reload(Page::Playlist("weekly".into()));
    let generation = app.playlist_pages["weekly"].generation;
    let first = [("weekly".to_string(), 0, generation)];
    assert_eq!(app.backend.take_playlist_item_requests(), first);
    app.handle_api(weekly_header(generation, true));
    app.handle_api(weekly_row(generation, 0, false));
    assert_eq!(app.playlist_pages["weekly"].items.items.len(), 1);
    app.handle_playback(session_ready());
    assert_eq!(app.backend.take_playlist_item_requests(), first);
}

#[test]
fn page_cache_stays_bounded_when_history_is_long() {
    let mut app = headless_app();
    for i in 0..20 {
        seed_playlist(&mut app, &format!("pl{i}"));
    }
    assert!(
        app.playlist_pages.len() <= 12,
        "history must not protect more pages than the cap: {}",
        app.playlist_pages.len()
    );
    assert!(
        app.playlist_pages.contains_key("pl19"),
        "the open page stays"
    );
    assert!(
        !app.playlist_pages.contains_key("pl0"),
        "the oldest page is dropped"
    );
}

#[test]
fn going_back_refreshes_page_recency() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    for i in 0..12 {
        seed_playlist(&mut app, &format!("pl{i}"));
    }
    for _ in 0..11 {
        app.apply(Action::Back, &ctx);
    }
    assert_eq!(app.page(), &Page::Playlist("pl0".into()));
    seed_playlist(&mut app, "pl12");
    assert!(
        app.playlist_pages.contains_key("pl0"),
        "a playlist revisited through Back must not be the oldest"
    );
    assert!(
        !app.playlist_pages.contains_key("pl11"),
        "the page left behind by history is the one that goes"
    );
}

#[test]
fn page_cache_trims_data_that_arrives_after_navigation() {
    let mut app = headless_app();
    for i in 0..12 {
        seed_playlist(&mut app, &format!("pl{i}"));
    }
    app.open(Page::Playlist("current".into()));
    app.playlist_pages
        .insert("current".into(), PlaylistPage::default());
    app.playlist_pages
        .insert("late".into(), PlaylistPage::default());
    app.evict_stale_pages();
    assert!(app.playlist_pages.len() <= 12);
    assert!(app.playlist_pages.contains_key("current"));
    assert!(
        !app.playlist_pages.contains_key("late"),
        "a page that arrived after browsing still counts toward the cap"
    );
}

#[test]
fn track_cache_is_an_lru_of_eight_hundred() {
    let mut app = headless_app();
    for i in 0..900 {
        store_track(&mut app, &format!("t{i}"));
    }
    for i in 100..900 {
        let _ = app.read_cached_track(&format!("t{i}"));
    }
    app.evict_stale_pages();
    assert_eq!(app.track_cache.len(), 800);
    assert!(
        app.track_cache.contains_key("t899"),
        "a cache hit must keep that track"
    );
    assert!(!app.track_cache.contains_key("t0"));
}

#[test]
fn reset_data_clears_cache_recency() {
    let mut app = headless_app();
    seed_playlist(&mut app, "pl0");
    store_track(&mut app, "t0");
    let _ = app.read_cached_track("t0");
    assert!(!app.page_used.is_empty());
    assert!(!app.track_used.is_empty());
    app.reset_data();
    assert!(app.page_used.is_empty());
    assert!(app.track_used.is_empty());
}

#[test]
fn stepping_resume_keeps_a_cached_preview() {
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
    let mut app = headless_app();
    let ctx = egui::Context::default();
    store_track(&mut app, "one");
    store_track(&mut app, "two");
    for i in 0..798 {
        store_track(&mut app, &format!("old{i}"));
        let _ = app.read_cached_track(&format!("old{i}"));
    }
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
    app.apply(Action::Next, &ctx);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:two"));
    store_track(&mut app, "overflow");
    let _ = app.read_cached_track("overflow");
    app.evict_stale_pages();
    assert!(
        app.track_cache.contains_key("two"),
        "a cache hit while stepping resume must keep the song just previewed"
    );
    assert!(
        !app.track_cache.contains_key("one"),
        "the song left behind can go"
    );
}

#[test]
fn evict_stale_pages_drops_table_row_copies() {
    let mut app = headless_app();
    for i in 0..12 {
        seed_playlist(&mut app, &format!("pl{i}"));
    }
    crate::ui::collection::cached_table_items(
        &mut app,
        Page::Playlist("pl0".into()),
        0,
        0,
        0,
        || {
            vec![(
                PlayableItem::Track(Track {
                    name: "Old".into(),
                    uri: "spotify:track:old".into(),
                    ..Track::default()
                }),
                None,
                None,
            )]
        },
    );
    assert!(app.table_rows.contains_key(&Page::Playlist("pl0".into())));
    seed_playlist(&mut app, "pl12");
    assert!(
        !app.playlist_pages.contains_key("pl0"),
        "the oldest playlist page is dropped"
    );
    assert!(
        !app.table_rows.contains_key(&Page::Playlist("pl0".into())),
        "its table-row copy must go with it"
    );
}

/// A sorted or filtered table needs every row before its order is
/// final or its matches are found, so it asks for bulk pages; a plain
/// one keeps the small pages that show the next rows soonest.
#[test]
fn only_a_sorted_or_filtered_playlist_asks_for_bulk_pages() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let page = Page::Playlist("long".into());
    app.playlist_pages.insert(
        "long".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:first")],
                total: Some(2000),
                next_offset: Some(1),
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.load_more(page.clone());
    assert_eq!(app.backend.take_playlist_item_bulk(), [false]);

    app.playlist_pages.get_mut("long").unwrap().items.loading = false;
    app.table_sorts.insert(
        page.clone(),
        TableSort {
            column: SortColumn::Added,
            ascending: false,
        },
    );
    app.load_more(page.clone());
    assert_eq!(app.backend.take_playlist_item_bulk(), [true]);

    app.table_sorts.remove(&page);
    let playlist = app.playlist_pages.get_mut("long").unwrap();
    playlist.items.loading = false;
    playlist.filter = "late song".into();
    app.load_more(page);
    assert_eq!(app.backend.take_playlist_item_bulk(), [true]);
}

/// An open playlist that Spotify changed, as it does Release Radar each
/// week, reads its rows again: on a check while it is shown, or when a
/// song is played from it (#1634).
#[test]
fn an_open_playlist_follows_a_change_made_on_spotify() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.network_reachable = true;
    let row = |uri: &str| ApiPage {
        items: vec![cached_playlist_row(uri)],
        total: 1,
        limit: 50,
        ..Default::default()
    };
    let header = |app: &App, snapshot: &str| ApiResponse::Playlist {
        id: "radar".into(),
        generation: app.playlist_pages["radar"].generation,
        result: Ok(Playlist {
            id: "radar".into(),
            uri: "spotify:playlist:radar".into(),
            snapshot_id: Some(snapshot.into()),
            ..Default::default()
        }),
    };
    app.ensure_loaded(Page::Playlist("radar".into()));
    let first = header(&app, "last week");
    app.handle_api(first);
    let generation = app.playlist_pages["radar"].generation;
    app.handle_api(ApiResponse::PlaylistItems {
        id: "radar".into(),
        offset: 0,
        generation,
        result: Ok(row("spotify:track:old")),
    });
    app.backend.take_playlist_item_requests();
    let checking = |app: &App| app.playlist_pages["radar"].header_check;

    // Just read: neither a glance nor a play asks again.
    app.check_playlist("radar", None);
    app.check_playlist("radar", Some(PLAYLIST_PLAY_CHECK));
    assert!(!checking(&app));
    let age = |app: &mut App, age: Duration| {
        let page = app.playlist_pages.get_mut("radar").unwrap();
        page.header_checked_at = Some(Instant::now() - age);
    };
    age(&mut app, PLAYLIST_PLAY_CHECK);
    app.check_playlist("radar", None);
    assert!(!checking(&app));
    app.play_request(PlayRequest::context("spotify:playlist:radar"), false);
    assert!(checking(&app), "a play makes sure of the rows");

    // The same snapshot leaves the rows alone.
    let same = header(&app, "last week");
    app.handle_api(same);
    assert!(!checking(&app));
    assert!(app.backend.take_playlist_item_requests().is_empty());

    age(&mut app, PLAYLIST_CHECK);
    app.check_playlist("radar", None);
    assert!(checking(&app));
    let changed = header(&app, "this week");
    app.handle_api(changed);
    let generation = app.playlist_pages["radar"].generation;
    assert_eq!(
        app.backend.take_playlist_item_requests(),
        [("radar".into(), 0, generation)]
    );
    let shown = |app: &App| {
        let items = &app.playlist_pages["radar"].items.items;
        items[0].playable().unwrap().uri().to_string()
    };
    assert_eq!(shown(&app), "spotify:track:old", "until the new rows come");
    app.handle_api(ApiResponse::PlaylistItems {
        id: "radar".into(),
        offset: 0,
        generation,
        result: Ok(row("spotify:track:new")),
    });
    let confirmed = header(&app, "this week");
    app.handle_api(confirmed);
    assert_eq!(shown(&app), "spotify:track:new");
    assert!(app.backend.take_playlist_item_requests().is_empty());

    // The account's own playlist is asked about less often.
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    let page = app.playlist_pages.get_mut("radar").unwrap();
    page.playlist.get_mut().unwrap().owner.id = Some("alice".into());
    age(&mut app, PLAYLIST_CHECK);
    app.check_playlist("radar", None);
    app.check_playlist("radar", Some(PLAYLIST_PLAY_CHECK));
    assert!(!checking(&app));
    age(&mut app, OWN_PLAYLIST_CHECK);
    app.check_playlist("radar", None);
    assert!(checking(&app));
    app.backend.shutdown();
}

#[test]
fn failed_playlist_write_finishes_a_waiting_refresh_with_the_recovery_read() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "edited".into(),
        PlaylistPage {
            pending_writes: 1,
            ..Default::default()
        },
    );
    app.reload(Page::Playlist("edited".into()));
    assert!(app.backend.take_playlist_item_requests().is_empty());
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "edited".into(),
        message: String::new(),
        added: false,
        result: Err(crate::api::ApiError::Network("offline".into())),
    });
    let generation = app.playlist_pages["edited"].generation;
    assert_eq!(
        app.backend.take_playlist_item_requests(),
        [("edited".into(), 0, generation)]
    );
    app.handle_api(ApiResponse::Playlist {
        id: "edited".into(),
        generation,
        result: Ok(Playlist::default()),
    });
    assert!(
        app.backend.take_playlist_item_requests().is_empty(),
        "the recovery read already handles the waiting refresh"
    );
    app.handle_api(ApiResponse::PlaylistItems {
        id: "edited".into(),
        offset: 0,
        generation,
        result: Ok(crate::api::models::Page::default()),
    });
    assert!(!app.playlist_pages["edited"].items.loading);
}

#[test]
fn playlist_refresh_can_retry_unconfirmed_edits_without_losing_them() {
    for (network_failure, manual_refresh, window_retry) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, false),
        (false, false, true),
        (false, true, true),
        (true, false, true),
        (true, true, true),
    ] {
        let mut app = headless_app();
        app.backend.set_offline(true);
        app.playlist_pages.insert(
            "edited".into(),
            PlaylistPage {
                playlist: Loadable::Loaded(Playlist {
                    id: "edited".into(),
                    snapshot_id: Some("written".into()),
                    items_count: Some(TrackCount { total: 1 }),
                    ..Default::default()
                }),
                items: PagedList {
                    items: vec![cached_playlist_row("spotify:track:new")],
                    total: Some(1),
                    loaded_once: true,
                    ..Default::default()
                },
                optimistic_snapshot: Some("written".into()),
                local_additions: ["spotify:track:new".into()].into(),
                ..Default::default()
            },
        );
        if manual_refresh {
            app.reload(Page::Playlist("edited".into()));
        }
        assert!(app.backend.take_playlist_item_requests().is_empty());
        let generation = app.playlist_pages["edited"].generation;
        let metadata = |snapshot: &str| ApiResponse::Playlist {
            id: "edited".into(),
            generation,
            result: Ok(Playlist {
                snapshot_id: Some(snapshot.into()),
                items_count: Some(TrackCount { total: 1 }),
                ..Default::default()
            }),
        };
        if network_failure {
            app.handle_api(ApiResponse::Playlist {
                id: "edited".into(),
                generation,
                result: Err(crate::api::ApiError::Network("offline".into())),
            });
        } else {
            for _ in 0..4 {
                app.handle_api(metadata("old"));
            }
        }
        let page = &app.playlist_pages["edited"];
        assert!(!page.items.loading, "failed refresh must stop spinning");
        // A lagging snapshot is waited out without an error.
        assert_eq!(page.items.error.is_some(), network_failure);
        assert_eq!(page.items.items.len(), 1);
        assert!(page.local_additions.contains("spotify:track:new"));
        assert_eq!(page.optimistic_snapshot.as_deref(), Some("written"));
        app.load_more(Page::Playlist("edited".into()));
        assert!(app.backend.take_playlist_item_requests().is_empty());

        let page = Page::Playlist("edited".into());
        app.apply(
            if window_retry {
                Action::RetryWindow(page)
            } else {
                Action::Reload(page)
            },
            &egui::Context::default(),
        );
        assert!(app.backend.take_playlist_item_requests().is_empty());
        assert!(app.playlist_pages["edited"].items.loading);
        assert!(app.playlist_pages["edited"].items.error.is_none());
        app.handle_api(metadata("written"));
        assert_eq!(app.backend.take_playlist_item_requests().len(), 1);
    }
}

#[test]
fn scrolling_past_a_snapshot_that_never_caught_up_says_why_it_stopped() {
    let mut app = headless_app();
    let id = "lagging";
    let page = app.playlist_pages.entry(id.to_string()).or_default();
    page.optimistic_snapshot = Some("written".into());
    page.snapshot_rechecks = 4;
    app.load_more(Page::Playlist(id.into()));
    assert!(app.playlist_pages[id].items.error.is_some());
}

#[test]
fn a_lagging_playlist_snapshot_is_asked_again_later_without_an_error() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "best".into(),
        PlaylistPage {
            generation: 4,
            optimistic_snapshot: Some("after".into()),
            refresh_after_write: true,
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:one")],
                total: Some(1),
                loaded_once: true,
                loading: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let stale = || ApiResponse::Playlist {
        id: "best".into(),
        generation: 4,
        result: Ok(Playlist {
            id: "best".into(),
            snapshot_id: Some("before".into()),
            ..Default::default()
        }),
    };

    app.handle_api(stale());
    let due = app.playlist_pages["best"]
        .snapshot_recheck_at
        .expect("asked again");
    assert!(
        due > Instant::now() + PLAYLIST_SNAPSHOT_RECHECK / 2,
        "not at once"
    );

    for _ in 0..4 {
        app.handle_api(stale());
    }
    let page = &app.playlist_pages["best"];
    assert!(page.items.error.is_none());
    assert!(!page.items.loading);
    assert!(!page.refresh_after_write);
    assert_eq!(page.items.items.len(), 1, "the written rows stay");
}

#[test]
fn stale_cache_write_completion_checkpoints_rows_after_playlist_resets() {
    #[derive(Clone, Copy, Debug)]
    enum Reset {
        WindowJump,
        Reload,
        SnapshotChange,
    }

    for reset in [Reset::WindowJump, Reset::Reload, Reset::SnapshotChange] {
        let mut app = headless_app();
        app.backend.set_offline(true);
        app.user = Some(User {
            id: "alice".into(),
            ..Default::default()
        });
        let old_generation = 7;
        app.load_generation = old_generation;
        app.playlist_pages.insert(
            "best".into(),
            PlaylistPage {
                generation: old_generation,
                items_generation: old_generation,
                playlist: Loadable::Loaded(Playlist {
                    id: "best".into(),
                    snapshot_id: Some("old".into()),
                    items_count: Some(TrackCount { total: 1 }),
                    ..Default::default()
                }),
                items: PagedList {
                    items: vec![cached_playlist_row("spotify:track:old")],
                    total: Some(1),
                    next_offset: None,
                    loaded_once: true,
                    ..Default::default()
                },
                cache_checked: true,
                ..Default::default()
            },
        );

        // Start an old-snapshot write, then invalidate its displayed rows.
        app.checkpoint_playlist_cache("best");
        assert!(app.playlist_cache_write_in_flight);
        assert_eq!(
            app.playlist_pages["best"]
                .cache_write_pending
                .as_ref()
                .map(|pending| pending.snapshot.as_str()),
            Some("old")
        );

        let current_snapshot = match reset {
            Reset::WindowJump => {
                app.load_playlist_items_at("best", 0);
                "old"
            }
            Reset::Reload => {
                app.reload(Page::Playlist("best".into()));
                let generation = app.playlist_pages["best"].generation;
                app.handle_api(ApiResponse::Playlist {
                    id: "best".into(),
                    generation,
                    result: Ok(Playlist {
                        id: "best".into(),
                        snapshot_id: Some("old".into()),
                        items_count: Some(TrackCount { total: 1 }),
                        ..Default::default()
                    }),
                });
                "old"
            }
            Reset::SnapshotChange => {
                app.handle_api(ApiResponse::Playlist {
                    id: "best".into(),
                    generation: old_generation,
                    result: Ok(Playlist {
                        id: "best".into(),
                        snapshot_id: Some("new".into()),
                        items_count: Some(TrackCount { total: 1 }),
                        ..Default::default()
                    }),
                });
                "new"
            }
        };
        let generation = app.playlist_pages["best"].generation;

        // The refreshed rows arrive while the old disk write still runs.
        app.handle_api(ApiResponse::PlaylistItems {
            id: "best".into(),
            offset: 0,
            generation,
            result: Ok(ApiPage {
                items: vec![cached_playlist_row("spotify:track:new")],
                total: 1,
                limit: PLAYLIST_PAGE_SIZE,
                offset: 0,
                next: None,
            }),
        });
        assert_eq!(
            app.playlist_pages["best"]
                .cache_write_pending
                .as_ref()
                .map(|pending| pending.snapshot.as_str()),
            Some("old"),
            "{reset:?} must retain the in-flight write marker"
        );

        app.receive_playlist_cache_stored("alice", "best", old_generation, "old", true);
        let pending = app.playlist_pages["best"]
            .cache_write_pending
            .as_ref()
            .unwrap_or_else(|| panic!("{reset:?} lost its refreshed checkpoint"));
        assert_eq!(pending.generation, generation, "{reset:?}");
        assert_eq!(pending.snapshot, current_snapshot, "{reset:?}");
        assert!(app.playlist_cache_write_in_flight, "{reset:?}");
    }
}

#[test]
fn scrollbar_windows_share_the_cache_and_deduplicate_pending_requests() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let first = cached_playlist_row("spotify:track:first");
    app.playlist_pages.insert(
        "scroll".into(),
        PlaylistPage {
            generation: 7,
            items_generation: 7,
            tail_checked: true,
            cache_checked: true,
            items: PagedList {
                items: vec![first; 50],
                total: Some(1000),
                next_offset: Some(50),
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.load_window(Page::Playlist("scroll".into()), 720);
    app.load_window(Page::Playlist("scroll".into()), 730);
    assert_eq!(
        app.backend.take_playlist_item_requests(),
        vec![("scroll".into(), 700, 7)]
    );
    app.handle_api(ApiResponse::PlaylistItems {
        id: "scroll".into(),
        offset: 700,
        generation: 7,
        result: Ok(crate::api::models::Page {
            items: vec![cached_playlist_row("spotify:track:distant"); 50],
            total: 1000,
            offset: 700,
            limit: 50,
            next: Some("next".into()),
        }),
    });
    app.load_window(Page::Playlist("scroll".into()), 10);
    assert!(app.backend.take_playlist_item_requests().is_empty());
    assert_eq!(app.playlist_pages["scroll"].items.base_offset, 0);
    assert_eq!(app.playlist_pages["scroll"].items.total, Some(1000));
}

#[test]
fn a_distant_playlist_position_needs_one_direct_request() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "large".into(),
        PlaylistPage {
            generation: 3,
            playlist: Loadable::Loaded(Playlist {
                snapshot_id: Some("current".into()),
                ..Default::default()
            }),
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:first")],
                total: Some(10_000),
                next_offset: Some(50),
                loaded_once: true,
                ..Default::default()
            },
            items_generation: 3,
            cache_checked: true,
            tail_checked: true,
            ..Default::default()
        },
    );
    let _ = app.backend.take_playlist_item_requests();

    // Dragging the scrollbar far down asks for that window directly.
    app.apply(
        Action::LoadWindow {
            page: Page::Playlist("large".into()),
            position: 6_906,
        },
        &egui::Context::default(),
    );

    let requests = app.backend.take_playlist_item_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "large");
    assert_eq!(requests[0].1, 6_900);
    let generation = requests[0].2;
    let page = &app.playlist_pages["large"];
    assert_eq!(page.generation, generation);
    assert_eq!(page.items.base_offset, 6_900);
    assert_eq!(page.items.next_offset, Some(6_900));
    assert!(page.items.items.is_empty());

    app.handle_api(ApiResponse::PlaylistItems {
        id: "large".into(),
        offset: 6_900,
        generation,
        result: Ok(crate::api::models::Page {
            items: vec![cached_playlist_row("spotify:track:6901")],
            total: 10_000,
            limit: PLAYLIST_PAGE_SIZE,
            offset: 6_900,
            next: Some("next".into()),
        }),
    });
    let page = &app.playlist_pages["large"];
    assert_eq!(page.items.base_offset, 6_900);
    assert_eq!(page.items.items.len(), 1);
    assert_eq!(page.items_generation, generation);

    // Filtering keeps its existing whole-list meaning. It restarts from
    // the beginning instead of pretending the distant window is all.
    app.playlist_pages
        .get_mut("large")
        .expect("the playlist")
        .filter = "track".into();
    let _ = app.backend.take_playlist_item_requests();
    app.load_more(Page::Playlist("large".into()));
    let requests = app.backend.take_playlist_item_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].1, 0);
    assert_eq!(app.playlist_pages["large"].items.base_offset, 0);
}

#[test]
fn offline_cached_playlist_preserves_content() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    let page = PlaylistPage {
        playlist: Loadable::Loaded(Playlist {
            id: "cached_pl".into(),
            name: "Cached Playlist".into(),
            ..Default::default()
        }),
        items: PagedList {
            items: vec![cached_playlist_row("spotify:track:cached_song")],
            total: Some(1),
            loaded_once: true,
            ..Default::default()
        },
        ..Default::default()
    };
    app.playlist_pages.insert("cached_pl".into(), page);
    app.network_reachable = false;

    app.ensure_loaded(Page::Playlist("cached_pl".into()));

    assert!(app.backend.take_playlist_item_requests().is_empty());
    assert_eq!(app.playlist_pages["cached_pl"].items.items.len(), 1);
    assert!(app.playlist_pages["cached_pl"].playlist.get().is_some());
}

#[test]
fn offline_load_more_is_suppressed() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    let page = PlaylistPage {
        items: PagedList {
            items: vec![],
            total: Some(100),
            next_offset: Some(50),
            loaded_once: true,
            ..Default::default()
        },
        ..Default::default()
    };
    app.playlist_pages.insert("cached_pl".into(), page);
    app.network_reachable = false;

    app.load_more(Page::Playlist("cached_pl".into()));

    assert!(app.backend.take_playlist_item_requests().is_empty());
    assert!(!app.playlist_pages["cached_pl"].items.loading);
}

#[test]
fn network_error_sanitization_never_exposes_raw_url() {
    use crate::api::ApiError;
    use crate::i18n::Locale;
    use crate::ui::widgets;

    let raw_network_err = ApiError::Network(
        "error sending request for url (https://api.spotify.com/v1/playlists/xyz): dns error"
            .into(),
    );

    let page_err = friendly_page_error(Locale::English, &raw_network_err);
    assert_eq!(page_err, "Network connection error. Check your connection.");
    assert!(!page_err.contains("https://"));
    assert!(!page_err.contains("api.spotify.com"));
    assert!(!page_err.contains("dns error"));

    let api_err = friendly_api_error(Locale::English, &raw_network_err);
    assert_eq!(api_err, "Network connection error. Check your connection.");
    assert!(!api_err.contains("https://"));
    assert!(!api_err.contains("api.spotify.com"));

    let sanitized = widgets::sanitize_error_message(
        "error sending request for url (https://api.spotify.com/v1/me): connection closed",
        Locale::English,
    );
    assert_eq!(
        sanitized.as_ref(),
        "Network connection error. Check your connection."
    );

    let server_err = widgets::sanitize_error_message("500 Internal Server Error", Locale::English);
    assert_eq!(server_err.as_ref(), "500 Internal Server Error");
}
