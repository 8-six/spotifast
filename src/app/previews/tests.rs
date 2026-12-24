use super::*;
use crate::app::testing::*;

/// A start that restores a sign-in shows the last confirmed account's
/// library and Home from disk at once, and keeps them when Spotify
/// confirms the same account.
#[test]
fn a_restored_sign_in_shows_the_last_accounts_library_at_once() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.last_account = Some("alice".into());
    app.rootlist_cache = Some(CachedRootlist {
        account_id: "alice".into(),
        entries: vec![crate::player::RootlistEntry::Playlist(
            "spotify:playlist:a".into(),
        )],
    });
    app.start_preview("alice".into());
    assert!(app.previewing(), "the window opens on the library");
    assert_eq!(app.rootlist.len(), 1, "the sidebar has its folders");
    let generation = app.account_caches_generation;
    app.receive_account_caches("bob", generation, cached_playlists(&["theirs"]), None);
    assert!(
        app.library.playlists.get().is_none(),
        "only the last account's"
    );
    app.receive_account_caches(
        "alice",
        generation,
        cached_playlists(&["a", "b"]),
        Some(cached_home()),
    );
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b"]));
    assert!(app.home.recently_played.get().is_some());

    app.handle_auth(AuthStatus::Connected {
        username: "alice".into(),
    });
    assert!(
        app.previewing(),
        "still shown while Spotify checks the account"
    );
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b"]));
    app.handle_api(ApiResponse::Me(Ok(User {
        id: "alice".into(),
        ..User::default()
    })));
    assert!(!app.previewing());
    assert!(app.preview_account.is_none());
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b"]));
    assert!(app.home.recently_played.get().is_some());
    assert_eq!(app.last_account.as_deref(), Some("alice"));
}

/// When Spotify confirms another account, what the preview showed of
/// the last one goes, and the new account is the one remembered.
#[test]
fn another_account_replaces_the_preview() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.rootlist_cache = Some(CachedRootlist {
        account_id: "alice".into(),
        entries: vec![crate::player::RootlistEntry::Playlist(
            "spotify:playlist:a".into(),
        )],
    });
    app.start_preview("alice".into());
    let generation = app.account_caches_generation;
    app.receive_account_caches(
        "alice",
        generation,
        cached_playlists(&["a"]),
        Some(cached_home()),
    );
    app.handle_auth(AuthStatus::Connected {
        username: "bob".into(),
    });
    app.handle_api(ApiResponse::Me(Ok(User {
        id: "bob".into(),
        ..User::default()
    })));
    assert!(app.rootlist.is_empty());
    assert!(app.home.recently_played.get().is_none());
    assert!(
        !listed_playlists(&app).is_some_and(|ids| ids.contains(&"a".to_string())),
        "alice's list is not bob's"
    );
    assert_eq!(app.last_account.as_deref(), Some("bob"));
}

/// A stored sign-in that fails, or signing out, leaves nothing of the
/// preview on screen or remembered.
#[test]
fn a_failed_sign_in_ends_the_preview() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.start_preview("alice".into());
    let generation = app.account_caches_generation;
    app.receive_account_caches("alice", generation, cached_playlists(&["a"]), None);
    app.handle_auth(AuthStatus::Failed("no network".into()));
    assert!(!app.previewing());
    assert!(app.library.playlists.get().is_none());

    app.last_account = Some("alice".into());
    app.start_preview("alice".into());
    app.handle_auth(AuthStatus::SignedOut);
    assert!(!app.previewing());
    assert!(app.last_account.is_none(), "the next start asks to sign in");
}

/// The resume and double-click previews read the cache only for the
/// song they were asked about: a row cached under another local
/// file's matching duration stays out.
#[test]
fn the_preview_reads_the_cache_only_for_the_same_song() {
    use crate::api::models::{ArtistRef, Track};
    let mut app = headless_app();
    app.track_cache.insert(
        "180".into(),
        Track {
            uri: "spotify:local:Live Artist:Live Album:Live Title:180".into(),
            name: "Live Title".into(),
            artists: vec![ArtistRef {
                id: None,
                name: "Live Artist".into(),
                uri: None,
            }],
            duration_ms: 180_000,
            ..Default::default()
        },
    );
    let now = app
        .cached_track_preview("spotify:local:Live Artist:Live Album:Live Title:180", 0)
        .expect("the same song's row is used");
    assert_eq!(now.title, "Live Title");
    assert!(
        app.cached_track_preview("spotify:local:Other Artist:Other Album:Other Title:180", 0)
            .is_none(),
        "a different song under the same duration stays out"
    );
    app.backend.shutdown();
}

#[test]
fn a_refused_preview_keeps_the_release_waiting_behind_it() {
    let mut app = connect_volume_app();
    app.set_volume(41, false);
    let preview = app.remote_volume_request;
    app.set_volume(55, true);
    assert_eq!(app.remote_volume_request, preview);
    answer_remote_volume(&mut app, preview, Err(crate::api::ApiError::RateLimited));
    assert_eq!(app.remote_volume_request, preview + 1);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 55);
    assert!(app.queued_remote_volume.is_none());
    app.backend.shutdown();
}

/// A release at the very level of the preview still on its way waits
/// behind it too, so a refusal of that preview still sends the level
/// the slider ended on.
#[test]
fn a_refused_preview_still_sends_a_release_at_the_same_level() {
    let mut app = connect_volume_app();
    app.set_volume(41, false);
    let preview = app.remote_volume_request;
    app.set_volume(41, true);
    assert_eq!(app.remote_volume_request, preview);
    answer_remote_volume(&mut app, preview, Err(crate::api::ApiError::RateLimited));
    assert_eq!(app.remote_volume_request, preview + 1);
    let pending = app.pending_remote_volume.as_ref().unwrap();
    assert_eq!((pending.percent, pending.written_at), (41, None));
    assert!(app.queued_remote_volume.is_none());
    app.backend.shutdown();
}

fn disk_rows(uris: &[&str]) -> Option<PlaylistCache> {
    Some(PlaylistCache {
        snapshot: "saved".into(),
        items: uris
            .iter()
            .map(|uri| PlaylistItem {
                item: Some(PlayableItem::Track(Track {
                    uri: (*uri).into(),
                    ..Track::default()
                })),
                ..PlaylistItem::default()
            })
            .collect(),
        total: uris.len() as u32,
        next_offset: None,
        appendable: true,
    })
}

/// A previewing app on playlist `a`, with the library and its rows read.
fn previewing_a_playlist() -> App {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.open(Page::Playlist("a".into()));
    app.start_preview("alice".into());
    app.receive_account_caches(
        "alice",
        app.account_caches_generation,
        cached_playlists(&["a"]),
        None,
    );
    let generation = app.playlist_pages["a"].generation;
    app.receive_playlist_cache(
        "alice",
        "a",
        generation,
        disk_rows(&["spotify:track:one", "spotify:track:two"]),
    );
    app
}

/// The playlist on screen at startup shows its saved songs before Spotify
/// has confirmed the account, and asks the network for nothing until then.
#[test]
fn a_preview_shows_the_open_playlists_saved_songs() {
    let mut app = previewing_a_playlist();
    let page = &app.playlist_pages["a"];
    assert_eq!(page.items.items.len(), 2);
    assert!(
        page.playlist.get().is_some(),
        "headed from the library list"
    );
    assert!(app.backend.take_playlist_item_requests().is_empty());
    assert!(app.saved_pending.is_empty(), "nothing asked yet");

    app.handle_auth(AuthStatus::Connected {
        username: "alice".into(),
    });
    app.handle_api(ApiResponse::Me(Ok(User {
        id: "alice".into(),
        ..User::default()
    })));
    let page = &app.playlist_pages["a"];
    assert!(!page.previewed);
    assert!(page.header_check, "the header is read again");
    assert_eq!(page.items.items.len(), 2, "the rows stay meanwhile");
    assert!(app.saved_pending.contains("spotify:track:one"));
}

/// The header read after confirmation replaces rows saved at a snapshot
/// the playlist has since left.
#[test]
fn a_previewed_playlist_changed_meanwhile_is_reloaded() {
    let mut app = previewing_a_playlist();
    app.handle_auth(AuthStatus::Connected {
        username: "alice".into(),
    });
    app.handle_api(ApiResponse::Me(Ok(User {
        id: "alice".into(),
        ..User::default()
    })));
    app.backend.take_playlist_item_requests();
    let generation = app.playlist_pages["a"].generation;
    let mut header = app.playlist_pages["a"].playlist.get().unwrap().clone();
    header.snapshot_id = Some("changed".into());
    app.handle_api(ApiResponse::Playlist {
        id: "a".into(),
        generation,
        result: Ok(header),
    });
    assert!(
        !app.backend.take_playlist_item_requests().is_empty(),
        "the rows are read again"
    );
}

/// Songs saved for one account never stay on screen for another.
#[test]
fn another_account_drops_the_previewed_playlist() {
    let mut app = previewing_a_playlist();
    app.handle_auth(AuthStatus::Connected {
        username: "bob".into(),
    });
    app.handle_api(ApiResponse::Me(Ok(User {
        id: "bob".into(),
        ..User::default()
    })));
    assert!(
        app.playlist_pages
            .get("a")
            .is_none_or(|page| page.items.items.is_empty())
    );
}

/// The rows may be read before the library list their header comes from.
#[test]
fn a_preview_adopts_rows_read_before_the_library_list() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.open(Page::Playlist("a".into()));
    app.start_preview("alice".into());
    let generation = app.playlist_pages["a"].generation;
    app.receive_playlist_cache("alice", "a", generation, disk_rows(&["spotify:track:one"]));
    assert!(
        app.playlist_pages["a"].items.items.is_empty(),
        "no header yet"
    );
    app.receive_account_caches(
        "alice",
        app.account_caches_generation,
        cached_playlists(&["a"]),
        None,
    );
    assert_eq!(app.playlist_pages["a"].items.items.len(), 1);
}

/// The window's first frame already has the last account's library: it is
/// read before the app is handed to the window, not answered later.
#[test]
fn a_preview_has_the_cached_library_before_the_first_frame() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let path = app.dirs.library_cache_file("alice");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "account_id": "alice",
            "data": cached_playlists(&["a", "b"]),
        }))
        .unwrap(),
    )
    .unwrap();
    app.start_preview("alice".into());
    assert_eq!(listed_playlists(&app), playlist_ids(&["a", "b"]));
}
