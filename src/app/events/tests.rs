use super::*;
use crate::app::testing::*;

#[test]
fn playlist_availability_does_not_follow_an_account_switch() {
    let mut app = headless_app();
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    receive_availability_rows(&mut app, "pl1", Some(false));
    app.handle_auth(AuthStatus::SignedOut);
    app.handle_auth(AuthStatus::Connected {
        username: "bob".into(),
    });
    app.user = Some(User {
        id: "bob".into(),
        ..Default::default()
    });
    receive_availability_rows(&mut app, "pl1", None);
    app.receive_playlist_cache("alice", "pl1", 0, old_availability_cache(false));
    assert_eq!(shown_availability(&mut app, "pl1"), None);
}

/// Signing out forgets the library, but not which load came last: a
/// page the old account asked for does not become the next account's
/// list.
#[test]
fn a_playlist_page_asked_for_before_sign_out_is_not_taken() {
    let mut app = headless_app();
    app.backend.set_offline(true);

    app.load_playlists();
    let old = app.library.playlists_generation;
    app.reset_data();
    app.load_playlists();
    assert_ne!(app.library.playlists_generation, old);
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: old,
        result: Ok(playlist_page(&["theirs"], 0, 1)),
    });
    assert!(app.library.playlists.is_loading());
}

#[test]
fn explicit_device_choices_are_saved_and_sign_out_clears_the_history() {
    let mut app = test_app("device-choice-history");
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    let ctx = egui::Context::default();
    app.apply(Action::Transfer("speaker".into()), &ctx);
    assert!(
        app.device_history.rank(Some("alice"), Some("speaker"))
            < app.device_history.rank(None, None)
    );
    let receiver = crate::zeroconf::Receiver {
        name: "Room".into(),
        device_id: Some(crate::cast::device_id("Room")),
        address: "192.0.2.1".parse().unwrap(),
        port: 8009,
        path: "/".into(),
        cast: true,
    };
    let key = receiver.preference_key().unwrap();
    app.apply(Action::ActivateReceiver(Box::new(receiver.clone())), &ctx);
    assert!(
        app.device_history.rank(Some("alice"), Some(&key)) < app.device_history.rank(None, None)
    );
    assert_eq!(
        app.device_history
            .rank(Some("alice"), receiver.device_id.as_deref()),
        app.device_history.rank(None, None)
    );
    app.save_session();
    app.flush_files();
    assert_eq!(
        SessionState::load(&app.dirs.session_file()).device_history,
        app.device_history
    );
    app.handle_auth(AuthStatus::SignedOut);
    assert_eq!(app.device_history, Default::default());
}

/// Offline, a list Spotify could not be reached for is not asked for
/// again each minute; the network coming back asks at once, and the
/// list shown stays meanwhile.
#[test]
fn a_turned_away_playlist_list_is_asked_again_when_the_network_is_back() {
    let mut app = listener_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.receive_account_caches("alice", 7, cached_playlists(&["x"]), None);
    app.load_playlists();
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Err(crate::api::ApiError::Network("offline".into())),
    });
    assert!(app.library.playlists_retry_at.is_some());

    app.handle_backend_events(vec![Event::NetworkStatus(false)]);
    let offline = app.library.playlists_generation;
    app.load_playlists();
    assert_eq!(
        app.library.playlists_generation, offline,
        "nothing is asked for offline"
    );

    app.handle_backend_events(vec![Event::NetworkStatus(true)]);
    assert_ne!(app.library.playlists_generation, offline);
    assert!(app.library.playlists_loading_since.is_some());
    assert_eq!(listed_playlists(&app), playlist_ids(&["x"]));
}

/// A session that is ready while the network is away has nothing to ask
/// over: the failure stays shown, and the network coming back asks.
#[test]
fn a_failed_playlist_page_waits_for_the_network_before_the_session_reads_it() {
    let (mut app, generation) = playlist_opened_without_session();
    app.handle_api(weekly_header(generation, false));
    app.handle_api(weekly_row(generation, 0, false));
    app.network_reachable = false;
    app.handle_playback(session_ready());
    let page = &app.playlist_pages["weekly"];
    assert!(matches!(page.playlist, Loadable::Failed(_)));
    assert!(page.items.error.is_some());
    assert!(app.backend.take_playlist_item_requests().is_empty());
    app.network_reachable = true;
    app.on_network_restored();
    assert!(app.playlist_pages["weekly"].playlist.is_loading());
    assert_eq!(
        app.backend.take_playlist_item_requests(),
        [("weekly".into(), 0, generation)]
    );
}

/// The network dropping between two pages ends the load with the list
/// shown, so the spinner stops, and its return reads the list again.
#[test]
fn a_playlist_load_cut_off_between_pages_ends_and_resumes_with_the_network() {
    let mut app = connected_listener();
    app.receive_account_caches("alice", 7, cached_playlists(&["x"]), None);
    app.load_playlists();
    app.handle_backend_events(vec![Event::NetworkStatus(false)]);
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(playlist_page(&["a", "b"], 0, 3)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["x"]));
    assert_eq!(app.library.playlists_loading_since, None);
    assert_eq!(app.library.playlists_incoming, None);
    assert_ne!(app.background_activity(), Some(BackgroundActivity::Library));

    let cut_off = app.library.playlists_generation;
    app.handle_backend_events(vec![Event::NetworkStatus(true)]);
    assert_ne!(app.library.playlists_generation, cut_off);
    assert!(app.library.playlists_loading_since.is_some());
}

/// Starting offline, the cached list shows and is read again once the
/// network is back.
#[test]
fn a_cached_list_restored_offline_is_read_again_with_the_network() {
    let mut app = connected_listener();
    app.handle_backend_events(vec![Event::NetworkStatus(false)]);
    let offline = app.library.playlists_generation;
    app.load_playlists();
    app.receive_account_caches("alice", 7, cached_playlists(&["x"]), None);
    assert_eq!(listed_playlists(&app), playlist_ids(&["x"]));
    assert_eq!(app.library.playlists_generation, offline);

    app.handle_backend_events(vec![Event::NetworkStatus(true)]);
    assert_ne!(app.library.playlists_generation, offline);
}

/// A session connecting reads its account's cache once `Me` names the
/// account, the same one again or another, and only then: a read asked
/// for the account before it would only be thrown away.
#[test]
fn connecting_reads_the_cache_once_for_the_account_me_names() {
    for (account, why) in [("alice", "the same account"), ("bob", "another account")] {
        let mut app = connected_listener();
        app.handle_auth(AuthStatus::Connected {
            username: account.into(),
        });
        assert_eq!(app.account_caches_generation, 7, "{why}: read before Me");
        app.handle_api(ApiResponse::Me(Ok(User {
            id: account.into(),
            ..Default::default()
        })));
        let generation = app.account_caches_generation;
        assert_ne!(generation, 7, "{why}: not read");
        app.handle_api(ApiResponse::Me(Ok(User {
            id: account.into(),
            ..Default::default()
        })));
        assert_eq!(
            app.account_caches_generation, generation,
            "{why}: read again on the next Me"
        );
        app.receive_account_caches(account, generation, cached_playlists(&["x"]), None);
        assert_eq!(listed_playlists(&app), playlist_ids(&["x"]), "{why}");
    }
}

/// Signing out removes the account's caches from disk; a read of them
/// that answers after it shows nothing.
#[test]
fn account_caches_read_before_sign_out_show_nothing_after_it() {
    let mut app = listener_app();
    app.handle_auth(AuthStatus::SignedOut);
    app.receive_account_caches("alice", 7, cached_playlists(&["a"]), Some(cached_home()));
    assert!(app.library.playlists.get().is_none());
    assert!(app.home.recently_played.get().is_none());
    assert!(app.home.made_for_you.get().is_none());
}

#[test]
fn personal_app_intro_waits_for_a_premium_account_using_shared_access() {
    let mut app = test_app("personal-app-intro-eligibility");
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.shared_grant = true;
    for product in [None, Some("free"), Some("open")] {
        app.user = Some(User {
            product: product.map(str::to_string),
            ..User::default()
        });
        app.maybe_suggest_personal_app();
        assert!(app.dialog.is_none());
    }
    app.user = Some(User {
        product: Some("premium".into()),
        ..User::default()
    });
    app.settings.web_client_id = Some("personal-client".into());
    app.maybe_suggest_personal_app();
    assert!(app.dialog.is_none());
    app.settings.web_client_id = None;
    app.web_app = Some("personal-client".into());
    app.maybe_suggest_personal_app();
    assert!(app.dialog.is_none());
    app.web_app = None;
    app.auth = AuthStatus::SignedOut;
    app.maybe_suggest_personal_app();
    assert!(app.dialog.is_none());
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.offline = true;
    app.maybe_suggest_personal_app();
    assert!(app.dialog.is_none());
    // Signed in with their own app alone, nothing is left to suggest.
    app.offline = false;
    app.shared_grant = false;
    app.maybe_suggest_personal_app();
    assert!(app.dialog.is_none());
}

/// A queued shelf response from before an account reset cannot reuse its request serial.
#[test]
fn made_for_you_request_serial_survives_account_reset() {
    let mut app = headless_app();
    app.load_home(false);
    let old = app.home.made_for_you_generation;
    app.reset_data();
    app.load_home(false);
    assert!(app.home.made_for_you_generation > old);
    app.handle_api(ApiResponse::MadeForYou {
        generation: old,
        personalized: true,
        result: Ok(Vec::new()),
        top_mixes: Ok(Vec::new()),
        home: Ok(Vec::new()),
    });
    assert!(app.home.made_for_you.is_loading());
    // Three shelves, Made for you and New releases.
    assert_eq!(app.home.awaiting, 5);
}

#[test]
fn a_free_account_is_told_once_that_it_cannot_play() {
    let me = |product: &str| {
        ApiResponse::Me(Ok(crate::api::models::User {
            id: "someone".into(),
            product: Some(product.into()),
            ..Default::default()
        }))
    };
    let mut app = headless_app();
    app.handle_api(me("free"));
    assert!(matches!(app.dialog, Some(Dialog::PremiumNeeded)));
    app.dialog = None;
    app.handle_api(me("free"));
    assert!(app.dialog.is_none(), "the notice is shown once");

    let mut app = headless_app();
    app.handle_api(me("premium"));
    assert!(app.dialog.is_none());
}

/// Folder order survives a restart, but only for the account that
/// supplied it; edit grants wait for a fresh session answer.
#[test]
fn the_last_playlist_tree_stays_visible_for_its_account() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-rootlist-restart-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let dirs = AppDirs {
        config: root.join("config"),
        state: root.join("state"),
        cache: root.join("cache"),
    };
    let options = || AppOptions {
        media_controls: false,
        restore_sign_in: false,
        tray: false,
        autostart: false,
    };
    let entries = vec![
        crate::player::RootlistEntry::FolderStart {
            id: "folder".into(),
            name: "Favorites".into(),
        },
        crate::player::RootlistEntry::Playlist("spotify:playlist:one".into()),
        crate::player::RootlistEntry::FolderEnd,
    ];
    let mut app = App::new(
        &Waker::default(),
        dirs.clone(),
        Settings::default(),
        options(),
    );
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.user = Some(User {
        id: "listener".into(),
        ..User::default()
    });
    app.handle_backend_events(vec![Event::Rootlist {
        result: Ok(crate::player::Rootlist {
            entries: entries.clone(),
            editable: ["spotify:playlist:one".to_string()].into_iter().collect(),
        }),
    }]);
    assert!(app.session_dirty);
    app.save_session();
    app.flush_files();
    drop(app);

    let mut restored = App::new(
        &Waker::default(),
        dirs.clone(),
        Settings::default(),
        options(),
    );
    restored.handle_api(ApiResponse::Me(Ok(User {
        id: "someone-else".into(),
        ..User::default()
    })));
    assert!(
        restored.rootlist.is_empty(),
        "another account sees no cached tree"
    );
    restored.handle_api(ApiResponse::Me(Ok(User {
        id: "listener".into(),
        ..User::default()
    })));
    assert_eq!(restored.rootlist, entries);
    assert!(
        restored.editable_by_grant.is_empty(),
        "cached order must not cache a stale edit grant"
    );
    restored.handle_auth(AuthStatus::SignedOut);
    assert!(restored.rootlist.is_empty());
    assert_eq!(
        restored.rootlist_cache, None,
        "signing out removes the account's cached tree"
    );
    drop(restored);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn offline_ensure_loaded_suppresses_network_requests() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.network_reachable = false;
    app.ensure_loaded(Page::Playlist("offline_playlist".into()));

    assert!(app.backend.take_playlist_item_requests().is_empty());
    assert_eq!(
        app.playlist_pages["offline_playlist"].playlist,
        Loadable::NotLoaded
    );
    assert!(!app.playlist_pages["offline_playlist"].items.loading);
}

#[test]
fn network_restored_recovers_incomplete_active_page() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.network_reachable = false;
    app.open(Page::Playlist("incomplete_pl".into()));

    assert!(app.backend.take_playlist_item_requests().is_empty());

    app.handle_backend_events(vec![Event::NetworkStatus(true)]);

    assert!(app.network_reachable);
    assert_eq!(app.backend.take_playlist_item_requests().len(), 1);
}

#[test]
fn network_restored_does_not_refetch_complete_cached_page() {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    let page = PlaylistPage {
        playlist: Loadable::Loaded(Playlist {
            id: "complete_pl".into(),
            ..Default::default()
        }),
        items: PagedList {
            items: vec![cached_playlist_row("spotify:track:1")],
            total: Some(1),
            loaded_once: true,
            next_offset: None,
            ..Default::default()
        },
        ..Default::default()
    };
    app.playlist_pages.insert("complete_pl".into(), page);
    app.open(Page::Playlist("complete_pl".into()));
    let _ = app.backend.take_playlist_item_requests();

    app.network_reachable = false;
    app.handle_backend_events(vec![Event::NetworkStatus(true)]);

    assert!(app.network_reachable);
    assert!(
        app.backend.take_playlist_item_requests().is_empty(),
        "complete cached page must not be refetched on network restoration"
    );
    assert_eq!(app.playlist_pages["complete_pl"].items.items.len(), 1);
}
