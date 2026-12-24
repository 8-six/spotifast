use super::*;
use crate::app::testing::*;

/// A song started outside a playlist must turn off the playlist's
/// sidebar light at once, even while Spotify still reports the old
/// context from before the click.
#[test]
fn a_plain_song_clears_the_sidebar_context() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.assumed_context = Some(AssumedContext {
        uri: "spotify:playlist:sidebar".into(),
        shuffle: None,
        at: Instant::now(),
    });
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            context: Some(crate::api::models::Context {
                uri: "spotify:playlist:sidebar".into(),
                ..Default::default()
            }),
            is_playing: true,
            ..Default::default()
        },
        received_at: Instant::now(),
    });

    app.apply(
        Action::PlayUris {
            uris: vec!["spotify:track:standalone".into()],
            index: 0,
        },
        &ctx,
    );

    assert_eq!(app.playing_context_uri(), None);
}

/// Spotify's Web API lists some of its own playlists, "This Is" ones
/// among them, with no name, cover or songs, which drew a blank sidebar
/// row. The streaming session reads their headers whole: each row takes
/// its header as it arrives, is asked about once, and a reloaded list
/// fills at once.
#[test]
fn a_playlist_the_library_lists_blank_takes_its_session_header() {
    let mut app = headless_app();
    let listed = || {
        Ok(crate::api::models::Page {
            items: vec![
                Playlist {
                    id: "blank".into(),
                    uri: "spotify:playlist:blank".into(),
                    description: Some(String::new()),
                    items_count: Some(TrackCount { total: 0 }),
                    ..Playlist::default()
                },
                Playlist {
                    id: "later".into(),
                    uri: "spotify:playlist:later".into(),
                    ..Playlist::default()
                },
                Playlist {
                    id: "named".into(),
                    name: "Mix".into(),
                    ..Playlist::default()
                },
            ],
            ..Default::default()
        })
    };
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: listed(),
    });
    assert_eq!(
        app.playlist_headers_requested,
        HashSet::from(["blank".to_string(), "later".to_string()]),
        "only the blank entries are asked about"
    );

    let cover = Image {
        url: "https://i.scdn.co/image/this-is".into(),
        width: Some(300),
        height: None,
    };
    app.handle_backend_events(vec![Event::PlaylistHeader(Box::new(Playlist {
        id: "blank".into(),
        name: "This Is TUYU".into(),
        description: Some("The essential tracks.".into()),
        images: vec![cover.clone()],
        items_count: Some(TrackCount { total: 50 }),
        ..Playlist::default()
    }))]);
    let entry = app.library_entry("blank").unwrap();
    assert_eq!(entry.name, "This Is TUYU");
    assert_eq!(entry.images, vec![cover.clone()]);
    assert_eq!(entry.description.as_deref(), Some("The essential tracks."));
    assert_eq!(entry.track_total(), 50);
    assert_eq!(
        app.library_entry("later").unwrap().name,
        "",
        "a row fills when its own header arrives, not before"
    );
    assert_eq!(app.library_entry("named").unwrap().name, "Mix");

    app.handle_backend_events(vec![Event::PlaylistHeader(Box::new(Playlist {
        id: "later".into(),
        name: "This Is YOASOBI".into(),
        ..Playlist::default()
    }))]);
    assert_eq!(app.library_entry("later").unwrap().name, "This Is YOASOBI");

    app.load_playlists();
    app.playlist_headers_requested.clear();
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: listed(),
    });
    assert_eq!(app.library_entry("blank").unwrap().name, "This Is TUYU");
    assert_eq!(app.library_entry("later").unwrap().name, "This Is YOASOBI");
    assert!(
        app.playlist_headers_requested.is_empty(),
        "a header already read is not asked for again"
    );
}

/// An offset does not say which load a page belongs to. Once the
/// reloaded list has asked for its own second page, the old load's
/// second page, arriving late at the same offset, is still not taken:
/// taking it ended the list early and dropped the real second page.
#[test]
fn an_old_playlist_page_at_the_offset_the_reload_asked_for_is_not_taken() {
    let mut app = headless_app();
    app.backend.set_offline(true);

    app.load_playlists();
    let old = app.library.playlists_generation;
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: old,
        result: Ok(playlist_page(&["a", "b"], 0, 3)),
    });
    assert_eq!(app.library.playlists_asked, Some(2));
    app.handle_api(ApiResponse::PlaylistFollowChanged {
        id: "new".into(),
        followed: true,
        result: Ok(()),
    });
    let new = app.library.playlists_generation;
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: new,
        result: Ok(playlist_page(&["new", "a"], 0, 4)),
    });
    assert_eq!(
        app.library.playlists_asked,
        Some(2),
        "the reloaded list asks for the same offset"
    );

    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation: old,
        result: Ok(playlist_page(&["c"], 2, 3)),
    });
    assert_eq!(
        listed_playlists(&app),
        playlist_ids(&["a", "b"]),
        "the old load's page is not taken, and the list shown stays"
    );
    assert_eq!(
        app.library.playlists_asked,
        Some(2),
        "the reloaded list still waits for its own page"
    );

    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation: new,
        result: Ok(playlist_page(&["b", "c"], 2, 4)),
    });
    assert_eq!(
        listed_playlists(&app),
        playlist_ids(&["new", "a", "b", "c"])
    );
}

/// A later page that failed is no longer on its way, so another answer
/// for it is not taken into the list.
#[test]
fn a_failed_playlist_page_is_no_longer_awaited() {
    let mut app = headless_app();
    app.backend.set_offline(true);

    app.load_playlists();
    let generation = app.library.playlists_generation;
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation,
        result: Ok(playlist_page(&["a", "b"], 0, 3)),
    });
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert_eq!(app.library.playlists_asked, None);
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation,
        result: Ok(playlist_page(&["c"], 2, 3)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b"]));
}

fn stored_playlists(app: &App) -> Vec<(String, Vec<String>)> {
    app.backend
        .take_library_cache_stores()
        .into_iter()
        .map(|cache| {
            let ids = cache.data.into_iter().map(|playlist| playlist.id).collect();
            (cache.account_id, ids)
        })
        .collect()
}

/// The last list Spotify gave shows the moment the account is
/// verified, and only for that account. The reload behind it replaces
/// it once whole, and that list is what the next start shows.
#[test]
fn the_cached_playlist_list_shows_until_its_reload_is_whole() {
    let mut app = listener_app();
    app.load_playlists();
    app.receive_account_caches("bob", 7, cached_playlists(&["theirs"]), None);
    app.receive_account_caches("alice", 6, cached_playlists(&["earlier"]), None);
    assert!(app.library.playlists.is_loading(), "neither is this list");

    app.receive_account_caches("alice", 7, cached_playlists(&["x", "y"]), None);
    assert_eq!(listed_playlists(&app), playlist_ids(&["x", "y"]));
    assert_eq!(app.saved.get("spotify:playlist:x"), Some(&true));

    let generation = app.library.playlists_generation;
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation,
        result: Ok(playlist_page(&["a", "b"], 0, 3)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["x", "y"]));
    assert!(stored_playlists(&app).is_empty(), "nothing whole to save");
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation,
        result: Ok(playlist_page(&["c"], 2, 3)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b", "c"]));
    assert_eq!(app.library.playlists_loading_since, None);
    assert_eq!(
        stored_playlists(&app),
        vec![(
            "alice".to_string(),
            vec!["a".into(), "b".into(), "c".into()]
        )]
    );
}

/// A list Spotify already answered with is newer than any cache.
#[test]
fn a_late_cache_does_not_replace_the_live_playlist_list() {
    let mut app = listener_app();
    app.load_playlists();
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(playlist_page(&["a"], 0, 1)),
    });
    app.receive_account_caches("alice", 7, cached_playlists(&["x"]), None);
    assert_eq!(listed_playlists(&app), playlist_ids(&["a"]));
}

/// Spotify turning a reload away leaves the list shown and asks again
/// later; with nothing to show, the error shows and is retried too. An
/// answer that will not change by waiting is not asked again.
#[test]
fn a_turned_away_playlist_load_keeps_the_list_and_asks_again() {
    let mut app = listener_app();
    app.load_playlists();
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert!(matches!(app.library.playlists, Loadable::Failed(_)));
    assert!(app.library.playlists_retry_at.is_some());

    app.receive_account_caches("alice", 7, cached_playlists(&["x"]), None);
    assert_eq!(listed_playlists(&app), playlist_ids(&["x"]));
    app.load_playlists();
    assert_eq!(app.library.playlists_retry_at, None);
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Err(crate::api::ApiError::Network("offline".into())),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["x"]));
    assert!(app.library.playlists_retry_at.is_some());
    assert_eq!(app.library.playlists_loading_since, None);

    app.load_playlists();
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Err(crate::api::ApiError::Status {
            status: 403,
            message: "forbidden".into(),
        }),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["x"]));
    assert_eq!(app.library.playlists_retry_at, None);
}

/// A playlist created or deleted while a reload is on its way stays
/// that way when the reload, asked for before, answers without it.
/// Once a load asked for after Spotify confirmed it answers, the change
/// is Spotify's own and the list is saved.
#[test]
fn playlists_created_or_deleted_during_a_reload_do_not_come_back() {
    let mut app = listener_app();
    let ctx = egui::Context::default();
    app.receive_account_caches("alice", 7, cached_playlists(&["a", "b"]), None);
    app.load_playlists();
    let before = app.library.playlists_generation;

    app.apply(Action::DeletePlaylist("a".into()), &ctx);
    app.handle_api(ApiResponse::PlaylistCreated(Ok(Playlist {
        id: "n".into(),
        uri: "spotify:playlist:n".into(),
        ..Playlist::default()
    })));
    assert_eq!(listed_playlists(&app), playlist_ids(&["n", "b"]));

    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: before,
        result: Ok(playlist_page(&["a", "b"], 0, 2)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["n", "b"]));
    assert_eq!(app.saved.get("spotify:playlist:a"), Some(&false));
    assert!(
        stored_playlists(&app).is_empty(),
        "an unconfirmed deletion is not saved"
    );

    app.handle_api(ApiResponse::PlaylistFollowChanged {
        id: "a".into(),
        followed: false,
        result: Ok(()),
    });
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(playlist_page(&["n", "b"], 0, 2)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["n", "b"]));
    assert!(app.library.playlists_edits.is_empty());
    assert_eq!(
        stored_playlists(&app),
        vec![("alice".to_string(), vec!["n".into(), "b".into()])]
    );
}

/// The playlist list waiting on a rate-limited shared app is read again
/// once local playback's session is up, which lists it without that
/// app (#698, #816). The shared app's late answer is not shown over the
/// session's; a list already whole is not read again.
#[test]
fn local_playback_coming_up_rereads_a_waiting_playlist_list() {
    let ready = || LocalPlayback::Ready {
        device_id: "here".into(),
    };
    let mut app = listener_app();
    app.local_ready = false;
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    let mut cached = cached_playlists(&["a"]).unwrap();
    cached[0].owner.display_name = Some("Bob".into());
    cached[0].images = vec![crate::api::models::Image {
        url: "https://mosaic.scdn.co/300/a".into(),
        ..Default::default()
    }];
    app.receive_account_caches("alice", 7, Some(cached.clone()), None);
    app.load_playlists();
    let waiting = app.library.playlists_generation;

    app.handle_playback(ready());
    let reread = app.library.playlists_generation;
    assert_ne!(reread, waiting, "the list is asked for again");
    assert_eq!(listed_playlists(&app), playlist_ids(&["a"]));

    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: reread,
        result: Ok(crate::api::models::Page::whole(
            playlist_page(&["a", "b", "c"], 0, 3).items,
        )),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b", "c"]));
    assert_eq!(app.library.playlists_loading_since, None);
    // The session's row keeps the owner's name and mosaic shown before.
    let shown = app.library_entry("a").unwrap();
    assert_eq!(shown.owner_name(), "Bob");
    assert_eq!(shown.images, cached[0].images);
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: waiting,
        result: Ok(playlist_page(&["a"], 0, 1)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b", "c"]));

    app.handle_playback(LocalPlayback::Unavailable);
    app.handle_playback(ready());
    assert_eq!(
        app.library.playlists_generation, reread,
        "a whole list is not read again"
    );
}

/// Sign-in can finish before the playback session, so the first list
/// comes from a personal app, which leaves out Spotify's own playlists.
/// Those already shown stay, and the session lists them once it is up,
/// even though the first list was whole (#1500).
#[test]
fn a_playlist_list_read_before_the_session_is_read_again_over_it() {
    let ready = || LocalPlayback::Ready {
        device_id: "here".into(),
    };
    let spotify_owned = |playlists: &mut Vec<Playlist>, id: &str| {
        for playlist in playlists.iter_mut().filter(|playlist| playlist.id == id) {
            playlist.owner.id = Some("spotify".into());
        }
    };
    let mut app = listener_app();
    app.local_ready = false;
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    let mut cached = cached_playlists(&["mine", "daily", "gone"]).unwrap();
    spotify_owned(&mut cached, "daily");
    app.receive_account_caches("alice", 7, Some(cached), None);
    app.load_playlists();
    let before_session = app.library.playlists_generation;
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: before_session,
        result: Ok(crate::api::models::Page::whole(
            playlist_page(&["mine"], 0, 1).items,
        )),
    });
    assert_eq!(
        listed_playlists(&app),
        playlist_ids(&["mine", "daily"]),
        "Spotify's own playlist stays; the user's own one is gone"
    );
    assert!(!app.playlists_unsettled());

    app.handle_playback(ready());
    let over_session = app.library.playlists_generation;
    assert_ne!(over_session, before_session, "the list is asked for again");
    assert_eq!(listed_playlists(&app), playlist_ids(&["mine", "daily"]));
    let mut page = playlist_page(&["mine", "daily", "radar"], 0, 3).items;
    spotify_owned(&mut page, "daily");
    spotify_owned(&mut page, "radar");
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: over_session,
        result: Ok(crate::api::models::Page::whole(page)),
    });
    assert_eq!(
        listed_playlists(&app),
        playlist_ids(&["mine", "daily", "radar"])
    );

    app.handle_playback(LocalPlayback::Unavailable);
    app.handle_playback(ready());
    assert_eq!(
        app.library.playlists_generation, over_session,
        "a list read over the session is not read again"
    );
}

/// A deletion Spotify refused is forgotten: the next list shows the
/// playlist again.
#[test]
fn a_refused_playlist_deletion_lists_the_playlist_again() {
    let mut app = listener_app();
    let ctx = egui::Context::default();
    app.receive_account_caches("alice", 7, cached_playlists(&["a", "b"]), None);
    app.apply(Action::DeletePlaylist("a".into()), &ctx);
    app.handle_api(ApiResponse::PlaylistFollowChanged {
        id: "a".into(),
        followed: false,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert!(app.library.playlists_edits.is_empty());
    app.load_playlists();
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(playlist_page(&["a", "b"], 0, 2)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b"]));
}

/// With no list shown yet, a load cut off between pages keeps the pages
/// that arrived, is not saved as the account's list, and is read again
/// once the network is back.
#[test]
fn a_first_load_cut_off_between_pages_keeps_its_pages_and_resumes() {
    let mut app = connected_listener();
    app.load_playlists();
    app.handle_backend_events(vec![Event::NetworkStatus(false)]);
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(playlist_page(&["a", "b"], 0, 3)),
    });
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b"]));
    assert!(!app.library.playlists_whole);
    assert_eq!(app.library.playlists_loading_since, None);
    assert!(app.library.playlists_retry_at.is_some());
    assert!(stored_playlists(&app).is_empty());

    let cut_off = app.library.playlists_generation;
    app.handle_backend_events(vec![Event::NetworkStatus(true)]);
    assert_ne!(app.library.playlists_generation, cut_off);
    assert_eq!(
        listed_playlists(&app),
        playlist_ids(&["a", "b"]),
        "the pages shown stay while the list is read again"
    );
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(playlist_page(&["a", "b", "c"], 0, 3)),
    });
    assert!(app.library.playlists_whole);
    assert_eq!(
        stored_playlists(&app),
        vec![(
            "alice".to_string(),
            vec!["a".into(), "b".into(), "c".into()]
        )]
    );
}

/// A list that stopped short of its last page is never saved as the
/// account's list, even when a playlist created afterwards would save
/// a whole one.
#[test]
fn a_partial_playlist_list_is_not_saved() {
    let mut app = connected_listener();
    app.load_playlists();
    let generation = app.library.playlists_generation;
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation,
        result: Ok(playlist_page(&["a", "b"], 0, 3)),
    });
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 2,
        generation,
        result: Err(crate::api::ApiError::Status {
            status: 403,
            message: "forbidden".into(),
        }),
    });
    app.handle_api(ApiResponse::PlaylistCreated(Ok(Playlist {
        id: "n".into(),
        uri: "spotify:playlist:n".into(),
        ..Playlist::default()
    })));
    assert_eq!(listed_playlists(&app), playlist_ids(&["n", "a", "b"]));
    assert!(stored_playlists(&app).is_empty());
}

/// Podcasts Spotify answered for, even with none, are not replaced by a
/// cache that arrives late.
#[test]
fn a_late_cache_does_not_bring_back_answered_podcasts() {
    let mut app = connected_listener();
    app.load_home(false);
    app.handle_api(ApiResponse::HomeEpisodes {
        generation: app.home.generation,
        result: Ok(Vec::new()),
    });
    app.receive_account_caches("alice", 7, None, Some(cached_home()));
    assert!(app.home.podcasts.is_empty());
}

/// #1552: the backend opens folders, so the UI thread never waits for a
/// file manager. A folder it couldn't open still names the folder.
#[test]
fn a_folder_the_backend_could_not_open_shows_a_toast() {
    let mut app = test_app("folder-not-opened");
    let toasts = app.toasts.len();
    app.handle_backend_events(vec![Event::FolderNotOpened {
        folder: "/nowhere/skins".into(),
        error: "no launcher".into(),
    }]);
    assert_eq!(app.toasts.len(), toasts + 1);
    let message = &app.toasts.last().unwrap().message;
    assert!(message.contains("/nowhere/skins"), "{message}");
    assert!(message.contains("no launcher"), "{message}");
}

/// Choosing or removing the folder saves it and restarts local playback,
/// whose player reads the folder when it starts.
#[test]
fn changing_the_local_files_folder_restarts_playback() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.handle_backend_events(vec![Event::LocalFilesFolderChosen(Some("/music".into()))]);
    assert_eq!(app.settings.local_folders, ["/music"]);
    assert!(matches!(app.actions.as_slice(), [Action::RestartEngine]));
    app.actions.clear();
    app.handle_backend_events(vec![Event::LocalFilesFolderChosen(None)]);
    assert_eq!(app.settings.local_folders, ["/music"]);
    assert!(app.actions.is_empty());
    app.apply(Action::ForgetLocalFilesFolder, &egui::Context::default());
    assert!(app.settings.local_folders.is_empty());
    assert!(app.local_files.is_none());
    assert!(matches!(app.actions.as_slice(), [Action::RestartEngine]));
}

/// Spotify's own apps reorder playlists while Spotifast is in the
/// background (#683); coming back reads the tree again, at most every
/// `ROOTLIST_REFRESH`, once every playlist has arrived.
#[test]
fn returning_to_the_window_reads_the_playlist_tree_again() {
    let mut app = test_app("rootlist-focus");
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    let reads = |app: &mut App, focused: bool| {
        let before = app.rootlist_read_at;
        let wait = app.window_focus(Some(focused));
        (app.rootlist_read_at != before, wait)
    };
    app.window_focus(Some(false));
    assert_eq!(reads(&mut app, true), (false, None), "playlists loading");
    app.library.playlists = Loadable::Loaded(Vec::new());
    app.library.playlists_next = Some(50);
    assert_eq!(reads(&mut app, true), (false, None), "more to come");
    app.load_more(Page::Home);
    assert_eq!(app.library.playlists_asked, Some(50));
    assert_eq!(reads(&mut app, true), (false, None), "page on its way");
    app.library.playlists_asked = None;
    // The first read clears the request.
    app.read_rootlist();
    assert_eq!(reads(&mut app, true), (false, None), "already read");

    // Coming back soon after a read waits for the rest of the interval,
    // then reads while the window stays focused.
    app.window_focus(Some(false));
    let (read, wait) = reads(&mut app, true);
    assert!(!read);
    assert!(wait.is_some_and(|wait| wait <= ROOTLIST_REFRESH));
    app.rootlist_read_at = Some(Instant::now() - ROOTLIST_REFRESH);
    assert_eq!(reads(&mut app, true), (true, None));
    assert_eq!(reads(&mut app, true), (false, None), "staying focused");

    // A frame that does not say whether it has focus, such as one run
    // without a window, is no return.
    app.rootlist_read_at = Some(Instant::now() - ROOTLIST_REFRESH);
    app.window_focus(Some(false));
    assert_eq!(app.window_focus(None), None);
    assert!(!app.rootlist_wanted, "no word on focus");

    // A return long after the last read reads at once.
    app.rootlist_read_at = Some(Instant::now() - ROOTLIST_REFRESH);
    app.window_focus(Some(false));
    assert_eq!(reads(&mut app, true), (true, None));

    // Closing to the tray and showing the window again is a return,
    // even when it had focus as it closed; hidden frames read nothing.
    app.rootlist_read_at = Some(Instant::now() - ROOTLIST_REFRESH);
    app.window_gone();
    assert_eq!(reads(&mut app, true), (false, None), "hidden");
    app.window_hidden = false;
    assert_eq!(reads(&mut app, true), (true, None), "shown again");

    app.auth = AuthStatus::SignedOut;
    app.rootlist_read_at = Some(Instant::now() - ROOTLIST_REFRESH);
    app.window_focus(Some(false));
    assert_eq!(reads(&mut app, true), (false, None), "signed out");
    app.backend.shutdown();
}

/// Folders add up: each new one restarts playback once, and one goes alone.
#[test]
fn local_folders_are_added_and_removed_one_at_a_time() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    for folder in ["/music", "/more", "/music"] {
        app.handle_backend_events(vec![Event::LocalFilesFolderChosen(Some(folder.into()))]);
    }
    assert_eq!(app.settings.local_folders, ["/music", "/more"]);
    assert_eq!(
        app.actions.len(),
        2,
        "a folder already held changes nothing"
    );
    app.apply(
        Action::RemoveLocalFolder("/music".into()),
        &egui::Context::default(),
    );
    assert_eq!(app.settings.local_folders, ["/more"]);
}
