use super::*;
use crate::app::testing::*;

/// Liked Songs started on Soloist before any were loaded, as from the
/// sidebar right after launch, waits for them instead of sending the
/// context Soloist cannot load.
#[test]
fn a_liked_songs_play_on_soloist_waits_for_the_songs() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-wait");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(
        Action::PlayContext {
            uri: liked.clone(),
            offset_uri: None,
            offset_index: None,
        },
        &ctx,
    );
    assert!(app.backend.take_remote_play_requests().is_empty());
    assert!(app.liked_play_wait.is_some());
    assert!(app.library.liked.loading);

    // No cache: Spotifast asks Spotify, and the play still waits.
    app.receive_liked_cache("listener", app.liked_songs.generation, None);
    assert!(app.backend.take_remote_play_requests().is_empty());
    assert!(app.liked_play_wait.is_some());

    app.handle_api(ApiResponse::SavedTracks {
        offset: 0,
        generation: app.liked_songs.generation,
        account_id: Some("listener".into()),
        result: Ok(ApiPage {
            items: liked_rows(&["spotify:track:a", "spotify:track:b"]),
            total: 2,
            limit: 50,
            offset: 0,
            next: None,
        }),
    });
    assert!(app.liked_play_wait.is_none());
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    let play = sent_play(&sent[0]);
    assert_eq!(play.context_uri, None);
    assert_eq!(play.uris, ["spotify:track:a", "spotify:track:b"]);
    assert_eq!(play.offset_uri, None);

    // Another play made while waiting replaces the held one.
    app.library.liked.items.clear();
    app.library.liked.loading = true;
    app.liked_play_wait = Some((PlayRequest::context(liked.clone()), false));
    app.apply(
        Action::PlayUris {
            uris: vec!["spotify:track:other".into()],
            index: 0,
        },
        &ctx,
    );
    assert!(app.liked_play_wait.is_none());
    app.backend.shutdown();
}

fn stale_partial_liked_cache(loaded: u32, total: u32) -> crate::liked::Cache {
    let mut seed = crate::liked::LikedSongs::default();
    seed.absorb(
        0,
        ApiPage {
            items: (0..loaded)
                .map(|n| SavedTrack {
                    track: Track {
                        uri: format!("spotify:track:{n}"),
                        id: Some(n.to_string()),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect(),
            total,
            limit: loaded,
            offset: 0,
            next: Some("next".into()),
        },
        jiff::Timestamp::now().as_second(),
    );
    seed.checkpoint("listener".into(), true).unwrap()
}

/// Soloist gets every Liked Songs page, not just the first one, before
/// the list is sent to the player.
#[test]
fn soloist_liked_songs_play_waits_for_every_page_before_listing() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-pages");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(Action::ShufflePlay(liked.clone()), &ctx);
    assert!(app.liked_play_wait.is_some());
    assert!(app.library.liked.loading);
    assert!(app.backend.take_remote_play_requests().is_empty());

    // No cache: the first page starts a refresh of the whole library.
    app.receive_liked_cache("listener", app.liked_songs.generation, None);
    assert!(app.liked_play_wait.is_some());
    assert!(app.library.liked.loading);
    assert!(app.backend.take_remote_play_requests().is_empty());

    const TOTAL: u32 = 600;
    let mut offset = 0;
    while offset < TOTAL {
        app.handle_api(ApiResponse::SavedTracks {
            offset,
            generation: app.liked_songs.generation,
            account_id: Some("listener".into()),
            result: Ok(liked_page(offset, TOTAL)),
        });
        offset += 50;
        if offset < TOTAL {
            assert!(
                app.liked_play_wait.is_some(),
                "still waiting after offset {offset}"
            );
            assert!(
                app.library.liked.loading,
                "the next page is asked for after offset {offset}"
            );
            assert!(
                app.backend.take_remote_play_requests().is_empty(),
                "nothing plays before every page arrives"
            );
        }
    }
    assert!(app.liked_play_wait.is_none());
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    assert!(matches!(sent[0], ApiRequest::ShufflePlay { .. }));
    let play = sent_play(&sent[0]);
    assert_eq!(play.context_uri, None);
    assert_eq!(play.uris.len(), TOTAL as usize);
    assert_eq!(
        play.uris.first().map(String::as_str),
        Some("spotify:track:0")
    );
    assert_eq!(
        play.uris.last().map(String::as_str),
        Some("spotify:track:599")
    );
    let offset = play
        .offset_uri
        .as_deref()
        .expect("a shuffled start names its chosen song");
    assert!(play.uris.iter().any(|uri| uri == offset));
    app.backend.shutdown();
}

/// A fresh but partial Liked Songs cache is completed before Soloist
/// plays it, instead of listing only the cached prefix.
#[test]
fn soloist_liked_songs_play_completes_a_partial_cache() {
    const TOTAL: u32 = 600;
    let mut seed = crate::liked::LikedSongs::default();
    seed.start_refresh(1);
    seed.absorb(0, liked_page(0, TOTAL), jiff::Timestamp::now().as_second());
    let cache = seed.checkpoint("listener".into(), true).unwrap();

    let (ctx, mut app) = listening_on_soloist("soloist-liked-partial");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(Action::ShufflePlay(liked.clone()), &ctx);
    app.receive_liked_cache("listener", app.liked_songs.generation, Some(cache));
    assert!(app.liked_play_wait.is_some());
    assert_eq!(app.library.liked.items.len(), 50);
    assert!(app.library.liked.loading);
    assert!(app.backend.take_remote_play_requests().is_empty());

    let mut offset = 50;
    while offset < TOTAL {
        app.handle_api(ApiResponse::SavedTracks {
            offset,
            generation: app.liked_songs.generation,
            account_id: Some("listener".into()),
            result: Ok(liked_page(offset, TOTAL)),
        });
        offset += 50;
        if offset < TOTAL {
            assert!(app.liked_play_wait.is_some());
            assert!(app.backend.take_remote_play_requests().is_empty());
        }
    }
    assert!(app.liked_play_wait.is_none());
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    let play = sent_play(&sent[0]);
    assert_eq!(play.context_uri, None);
    assert_eq!(play.uris.len(), TOTAL as usize);
    app.backend.shutdown();
}

/// A chosen row on a cold cache still waits for every page and names
/// that song as the start of the whole list, with shuffle off.
#[test]
fn soloist_liked_songs_chosen_row_waits_for_every_page() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-chosen-pages");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(
        Action::PlayContext {
            uri: liked,
            offset_uri: Some("spotify:track:300".into()),
            offset_index: None,
        },
        &ctx,
    );
    app.receive_liked_cache("listener", app.liked_songs.generation, None);
    assert!(app.liked_play_wait.is_some());
    assert!(app.library.liked.loading);

    const TOTAL: u32 = 600;
    let mut offset = 0;
    while offset < TOTAL {
        app.handle_api(ApiResponse::SavedTracks {
            offset,
            generation: app.liked_songs.generation,
            account_id: Some("listener".into()),
            result: Ok(liked_page(offset, TOTAL)),
        });
        offset += 50;
        if offset < TOTAL {
            assert!(app.liked_play_wait.is_some());
            assert!(app.backend.take_remote_play_requests().is_empty());
        }
    }
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    assert!(matches!(sent[0], ApiRequest::Remote { .. }));
    let play = sent_play(&sent[0]);
    assert_eq!(play.context_uri, None);
    assert_eq!(play.uris.len(), TOTAL as usize);
    assert_eq!(play.uris[300], "spotify:track:300");
    assert_eq!(play.offset_uri.as_deref(), Some("spotify:track:300"));
    app.backend.shutdown();
}

/// A page error mid-pagination plays the songs that did load, and says
/// what went wrong.
#[test]
fn soloist_liked_songs_error_mid_pages_plays_what_loaded() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-page-error");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(Action::ShufflePlay(liked), &ctx);
    app.receive_liked_cache("listener", app.liked_songs.generation, None);
    const TOTAL: u32 = 600;
    app.handle_api(ApiResponse::SavedTracks {
        offset: 0,
        generation: app.liked_songs.generation,
        account_id: Some("listener".into()),
        result: Ok(liked_page(0, TOTAL)),
    });
    assert!(app.liked_play_wait.is_some());
    assert!(app.library.liked.loading);
    assert!(app.backend.take_remote_play_requests().is_empty());

    app.handle_api(ApiResponse::SavedTracks {
        offset: 50,
        generation: app.liked_songs.generation,
        account_id: Some("listener".into()),
        result: Err(crate::api::ApiError::Network("offline".into())),
    });
    assert!(app.liked_play_wait.is_none());
    assert!(!app.library.liked.loading);
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent_play(&sent[0]).uris.len(), 50);
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("Network connection error")),
        "toasts: {:?}",
        app.toasts.iter().map(|t| &t.message).collect::<Vec<_>>()
    );
    app.backend.shutdown();
}

/// Without a way to load the rest of a partial Liked Songs cache,
/// Soloist plays the cached songs, and the listener is told.
#[test]
fn soloist_liked_songs_offline_partial_cache_plays_what_loaded() {
    const TOTAL: u32 = 600;
    let mut seed = crate::liked::LikedSongs::default();
    seed.start_refresh(1);
    seed.absorb(0, liked_page(0, TOTAL), jiff::Timestamp::now().as_second());
    let cache = seed.checkpoint("listener".into(), true).unwrap();

    let (ctx, mut app) = listening_on_soloist("soloist-liked-offline-partial");
    app.network_reachable = false;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(Action::ShufflePlay(liked), &ctx);
    app.receive_liked_cache("listener", app.liked_songs.generation, Some(cache));
    assert!(app.liked_play_wait.is_none());
    assert!(!app.library.liked.loading);
    assert_eq!(app.library.liked.items.len(), 50);
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent_play(&sent[0]).uris.len(), 50);
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("offline")),
        "toasts: {:?}",
        app.toasts.iter().map(|t| &t.message).collect::<Vec<_>>()
    );
    app.backend.shutdown();
}

/// Connectivity dropping while a refresh still needs pages starts the
/// waiting play with the songs loaded and clears loading instead of
/// leaving it stuck. A later play can then load the whole library.
#[test]
fn soloist_liked_songs_offline_during_refresh_does_not_stay_loading() {
    const TOTAL: u32 = 600;
    let cache = stale_partial_liked_cache(500, TOTAL);
    let (ctx, mut app) = listening_on_soloist("soloist-liked-offline-refresh");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(Action::ShufflePlay(liked.clone()), &ctx);
    app.receive_liked_cache("listener", app.liked_songs.generation, Some(cache));
    assert!(app.liked_play_wait.is_some());
    assert!(app.library.liked.loading);
    assert!(app.liked_songs.refreshing());
    assert_eq!(app.library.liked.items.len(), 500);

    // The drop happens before this refresh page can ask for the next one.
    app.network_reachable = false;
    app.handle_api(ApiResponse::SavedTracks {
        offset: 0,
        generation: app.liked_songs.generation,
        account_id: Some("listener".into()),
        result: Ok(liked_page(0, TOTAL)),
    });
    assert!(app.liked_play_wait.is_none());
    assert!(!app.library.liked.loading);
    assert!(!app.liked_songs.refreshing());
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent_play(&sent[0]).uris.len(), 500);
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("offline")),
        "toasts: {:?}",
        app.toasts.iter().map(|t| &t.message).collect::<Vec<_>>()
    );

    // Once back online, a new play loads every page and sends the list.
    app.network_reachable = true;
    app.apply(Action::ShufflePlay(liked), &ctx);
    assert!(app.liked_play_wait.is_some());
    assert!(app.library.liked.loading);
    let mut offset = 0;
    while offset < TOTAL {
        app.handle_api(ApiResponse::SavedTracks {
            offset,
            generation: app.liked_songs.generation,
            account_id: Some("listener".into()),
            result: Ok(liked_page(offset, TOTAL)),
        });
        offset += 50;
    }
    assert!(app.liked_play_wait.is_none());
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent_play(&sent[0]).uris.len(), TOTAL as usize);
    app.backend.shutdown();
}

/// Cancelling a waiting Liked Songs play after some pages loaded keeps
/// them from starting it when the remaining pages arrive.
#[test]
fn a_waiting_liked_songs_play_cancelled_after_pages_never_starts() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-cancel-pages");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(Action::ShufflePlay(liked), &ctx);
    app.receive_liked_cache("listener", app.liked_songs.generation, None);
    const TOTAL: u32 = 100;
    app.handle_api(ApiResponse::SavedTracks {
        offset: 0,
        generation: app.liked_songs.generation,
        account_id: Some("listener".into()),
        result: Ok(liked_page(0, TOTAL)),
    });
    assert!(app.liked_play_wait.is_some());
    assert!(app.library.liked.loading);
    app.backend.take_remote_play_requests();

    app.apply(Action::TogglePlay, &ctx);
    assert!(app.liked_play_wait.is_none());
    app.backend.take_remote_play_requests();
    app.handle_api(ApiResponse::SavedTracks {
        offset: 50,
        generation: app.liked_songs.generation,
        account_id: Some("listener".into()),
        result: Ok(liked_page(50, TOTAL)),
    });
    assert!(app.liked_play_wait.is_none());
    assert!(app.backend.take_remote_play_requests().is_empty());
    app.backend.shutdown();
}

/// A Liked Songs play still waiting for its songs gives way to a newer
/// choice and to signing out, so it never starts later to undo it.
#[test]
fn a_waiting_liked_songs_play_gives_way_to_newer_choices() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-superseded");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    let play_liked = || Action::PlayContext {
        uri: liked.clone(),
        offset_uri: None,
        offset_index: None,
    };
    for newer in [
        Action::TogglePlay,
        Action::Next,
        Action::Transfer("phone".into()),
    ] {
        app.apply(play_liked(), &ctx);
        assert!(app.liked_play_wait.is_some(), "held before {newer:?}");
        app.apply(newer, &ctx);
        assert!(app.liked_play_wait.is_none());
    }
    app.backend.take_remote_play_requests();
    // The songs arriving now start nothing.
    app.receive_liked_cache("listener", app.liked_songs.generation, None);
    app.handle_api(ApiResponse::SavedTracks {
        offset: 0,
        generation: app.liked_songs.generation,
        account_id: Some("listener".into()),
        result: Ok(ApiPage {
            items: liked_rows(&["spotify:track:a"]),
            total: 1,
            limit: 50,
            offset: 0,
            next: None,
        }),
    });
    assert!(app.backend.take_remote_play_requests().is_empty());

    app.liked_play_wait = Some((PlayRequest::context(liked.clone()), false));
    app.reset_data();
    assert!(app.liked_play_wait.is_none());
    app.backend.shutdown();
}

/// A held Liked Songs play keeps showing as pending past the usual
/// timeout, and a Shuffle Play follows a shuffle choice made meanwhile.
#[test]
fn a_waiting_liked_songs_play_stays_pending_and_follows_shuffle() {
    let (ctx, mut app) = listening_on_soloist("soloist-liked-shuffle");
    app.network_reachable = true;
    let liked = crate::link::liked_songs_uri("listener");
    app.apply(Action::ShufflePlay(liked.clone()), &ctx);
    assert!(matches!(app.liked_play_wait, Some((_, true))));
    app.pending_play_at = Some(Instant::now() - Duration::from_secs(30));
    assert!(app.play_pending(&liked));

    app.apply(Action::SetShuffle(false), &ctx);
    assert!(matches!(app.liked_play_wait, Some((_, false))));
    app.backend.take_remote_play_requests();
    app.receive_liked_cache("listener", app.liked_songs.generation, None);
    app.handle_api(ApiResponse::SavedTracks {
        offset: 0,
        generation: app.liked_songs.generation,
        account_id: Some("listener".into()),
        result: Ok(ApiPage {
            items: liked_rows(&["spotify:track:a", "spotify:track:b"]),
            total: 2,
            limit: 50,
            offset: 0,
            next: None,
        }),
    });
    let sent = app.backend.take_remote_play_requests();
    assert_eq!(sent.len(), 1);
    // Shuffle stays off: a plain play, not a Shuffle Play.
    assert!(matches!(sent[0], ApiRequest::Remote { .. }));
    assert!(!app.shuffle_wanted);
    assert!(app.liked_play_wait.is_none());
    app.backend.shutdown();
}

#[test]
fn known_albums_include_liked_and_playlist_tracks() {
    let mut app = test_app("known-track-albums");
    let album = |id: &str| Album {
        id: id.to_string(),
        ..Default::default()
    };
    app.library.liked.items.push(SavedTrack {
        track: Track {
            album: Some(album("liked-album")),
            ..Default::default()
        },
        ..Default::default()
    });
    app.playlist_pages.insert(
        "playlist".to_string(),
        PlaylistPage {
            items: PagedList {
                items: vec![PlaylistItem {
                    item: Some(PlayableItem::Track(Track {
                        album: Some(album("playlist-album")),
                        ..Default::default()
                    })),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        },
    );

    assert_eq!(app.known_album("liked-album").unwrap().id, "liked-album");
    assert_eq!(
        app.known_album("playlist-album").unwrap().id,
        "playlist-album"
    );
    app.backend.shutdown();
}

#[test]
fn a_stale_contains_answer_does_not_undo_a_liked_song() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let uri = "spotify:track:honey";
    app.apply(Action::ToggleSaved(uri.into()), &egui::Context::default());
    assert_eq!(app.is_saved(uri), Some(true));

    app.handle_api(ApiResponse::Contains {
        uris: vec![uri.into()],
        result: Ok(vec![false]),
    });

    assert_eq!(
        app.is_saved(uri),
        Some(true),
        "the answer from before the click cannot make the heart flicker"
    );
}

#[test]
fn a_liked_row_keeps_showing_playing_after_a_song_above_it_is_unliked() {
    let mut app = headless_app();
    crate::demo::populate(&mut app);
    app.remote = None;
    app.selected_device = None;
    app.local.connected = false;
    let liked = RowContext::Context {
        uri: "spotify:user:demo:collection".into(),
        editable_playlist: None,
    };
    // A middle row, and the last row, whose old place is then past the end.
    for last in [false, true] {
        let row = if last {
            app.library.liked.items.len() - 1
        } else {
            1
        };
        let song = app.library.liked.items[row].track.uri.clone();
        app.actions.push(Action::PlayFromRow {
            context: liked.clone(),
            uri: song.clone(),
            index: row as u32,
        });
        app.apply_actions(&egui::Context::default());
        assert!(app.row_is_played_copy(&liked, row, &song));
        assert!(!app.row_is_played_copy(&liked, 0, &song));

        // Unliking the song above moves the playing song up a row.
        let rows = &mut app.library.liked;
        rows.items.remove(0);
        rows.revision = rows.revision.wrapping_add(1);
        assert!(app.row_is_played_copy(&liked, row - 1, &song));
    }
    app.backend.shutdown();
}

#[test]
fn liked_cache_ignores_another_account_and_late_responses_after_sign_out() {
    let mut app = cached_liked_app();
    let cache = app.liked_songs.checkpoint("alice".into(), true).unwrap();
    app.reset_data();
    app.user = Some(User {
        id: "bob".into(),
        ..Default::default()
    });
    app.ensure_liked_songs();
    let generation = app.liked_songs.generation;
    app.receive_liked_cache("alice", generation, Some(cache.clone()));
    assert!(app.library.liked.items.is_empty());
    app.handle_api(ApiResponse::SavedTracks {
        offset: 0,
        generation,
        account_id: Some("alice".into()),
        result: Ok(crate::api::models::Page {
            items: vec![crate::api::models::SavedTrack::default()],
            ..Default::default()
        }),
    });
    assert!(app.library.liked.items.is_empty());
    app.reset_data();
    app.user = None;
    app.receive_liked_cache("bob", generation, Some(cache));
    assert!(!app.liked_songs.cache_checked);
    assert!(app.library.liked.items.is_empty());
}

#[test]
fn liked_rows_added_page_by_page_match_rows_made_at_once() {
    use crate::api::models::SavedTrack;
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
    let song = |n: u32| SavedTrack {
        track: Track {
            uri: format!("spotify:track:{n}"),
            name: format!("Song {n}"),
            ..Default::default()
        },
        ..Default::default()
    };
    let pages = 6;
    for page in 0..pages {
        let offset = page * 50;
        app.handle_api(ApiResponse::SavedTracks {
            offset,
            generation: 1,
            account_id: Some("alice".into()),
            result: Ok(crate::api::models::Page {
                items: (offset..offset + 50).map(song).collect(),
                total: pages * 50,
                limit: 50,
                offset,
                next: (page + 1 < pages).then(|| "next".into()),
            }),
        });
        if page == 3 {
            // An unlike between pages; through the model, since a click
            // would also start a refresh of a list this old.
            app.liked_songs
                .change("spotify:track:20".into(), false, song(20).track);
            app.sync_liked_songs();
        }
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::ui::collection::liked(&mut app, ui)
        });
        output.textures_delta.clear();
        let shown: Vec<String> = app.table_rows[&Page::LikedSongs]
            .items
            .iter()
            .map(|(item, _, _)| item.uri().to_string())
            .collect();
        let expected: Vec<String> = app
            .library
            .liked
            .items
            .iter()
            .map(|saved| saved.track.uri.clone())
            .collect();
        assert_eq!(shown, expected, "after page {page}");
    }
    assert_eq!(app.library.liked.items.len(), 299);
    app.backend.shutdown();
}

#[test]
fn manual_liked_refresh_keeps_rows_sort_and_selection_while_loading() {
    let mut app = cached_liked_app();
    let sort = TableSort {
        column: SortColumn::Title,
        ascending: false,
    };
    app.table_sorts.insert(Page::LikedSongs, sort);
    app.pick_row(&Page::LikedSongs, "liked", 7, RowPick::Only, 100);
    let revision = app.library.liked.revision;
    app.refresh_liked_songs();
    assert_eq!(app.library.liked.items.len(), 100);
    assert_eq!(app.library.liked.revision, revision);
    assert_eq!(app.table_sorts[&Page::LikedSongs], sort);
    assert_eq!(picked(&app, &Page::LikedSongs), vec![7]);
    assert!(app.library.liked.loading);
    app.handle_api(ApiResponse::SavedTracks {
        offset: 0,
        generation: 1,
        account_id: Some("alice".into()),
        result: Ok(crate::api::models::Page::default()),
    });
    assert_eq!(
        app.library.liked.items.len(),
        100,
        "a previous load cannot replace current rows"
    );
}

/// Unliking a song shortens Liked Songs. The table caches its row order
/// against the list's revision, so a silent removal leaves the cache
/// pointing past the end of the rows and the next frame panics.
#[test]
fn unliking_a_song_moves_the_liked_revision() {
    use crate::api::models::SavedTrack;

    let saved = |uri: &str| SavedTrack {
        added_at: None,
        track: Track {
            uri: uri.into(),
            ..Default::default()
        },
    };
    let mut app = headless_app();
    app.library.liked.items = vec![saved("spotify:track:stays"), saved("spotify:track:goes")];
    app.library.liked.total = Some(2);
    app.library.liked.loaded_once = true;
    let before = app.library.liked.revision;

    app.handle_api(ApiResponse::SavedChanged {
        uris: vec!["spotify:track:goes".into()],
        saved: false,
        result: Ok(()),
    });

    let uris: Vec<&str> = app
        .library
        .liked
        .items
        .iter()
        .map(|item| item.track.uri.as_str())
        .collect();
    assert_eq!(uris, vec!["spotify:track:stays"], "the song is gone");
    assert_eq!(app.library.liked.total, Some(1));
    assert_ne!(
        app.library.liked.revision, before,
        "the shorter list must invalidate the table's cached row order"
    );
}

#[test]
fn liked_song_count_for_artist_matches_any_credit_and_updates_on_change() {
    let mut app = test_app("artist-liked-count");
    let make_track = |id: &str, artists: &[&str]| Track {
        id: Some(id.into()),
        uri: format!("spotify:track:{id}"),
        name: id.into(),
        artists: artists
            .iter()
            .map(|a| ArtistRef {
                id: Some((*a).into()),
                name: (*a).into(),
                uri: Some(format!("spotify:artist:{a}")),
            })
            .collect(),
        ..Track::default()
    };

    let first = make_track("t1", &["a1"]);
    let feat = make_track("t2", &["a2", "a1", "a1"]);
    let other = make_track("t3", &["a2"]);
    app.library.liked.items = vec![
        SavedTrack {
            added_at: None,
            track: first,
        },
        SavedTrack {
            added_at: None,
            track: feat,
        },
        SavedTrack {
            added_at: None,
            track: other,
        },
    ];
    app.library.liked.loaded_once = true;
    app.library.liked.revision = 1;

    assert_eq!(app.liked_song_count_for_artist("a1"), 2);
    assert_eq!(app.liked_song_count_for_artist("a2"), 2);
    assert_eq!(app.liked_song_count_for_artist("a3"), 0);

    app.library.liked.items.remove(0);
    app.library.liked.revision = 2;
    assert_eq!(app.liked_song_count_for_artist("a1"), 1);

    // Account switch clears cached counts even if the new library starts at the same revision.
    app.reset_data();
    app.library.liked.revision = 2;
    assert_eq!(app.liked_song_count_for_artist("a1"), 0);

    // Liking an unplayed artist Popular track updates the count immediately.
    let popular = make_track("pop1", &["a9"]);
    app.artist_pages.insert(
        "a9".into(),
        ArtistPage {
            top_tracks: Loadable::Loaded(vec![popular.clone()]),
            ..ArtistPage::default()
        },
    );
    assert!(app.change_liked_song(&popular.uri, true));
    app.sync_liked_songs();
    assert_eq!(app.liked_song_count_for_artist("a9"), 1);
}
