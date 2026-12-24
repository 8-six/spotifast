use super::*;
use crate::app::testing::*;

#[test]
fn stale_responses_do_not_overwrite_newer_selection() {
    let mut app = listener_app();
    app.home.top_period = TopPeriod::ShortTerm;

    // User switches to MediumTerm.
    app.actions
        .push(Action::SetTopPeriod(TopPeriod::MediumTerm));
    app.apply_actions(&egui::Context::default());
    let requests_med = app.backend.take_top_tracks_requests();
    assert_eq!(requests_med.len(), 1);
    let (period_med, _, _, gen_med) = requests_med[0];
    assert_eq!(period_med, TopPeriod::MediumTerm);

    // Before response arrives, user switches to LongTerm.
    app.actions.push(Action::SetTopPeriod(TopPeriod::LongTerm));
    app.apply_actions(&egui::Context::default());
    let requests_long = app.backend.take_top_tracks_requests();
    assert_eq!(requests_long.len(), 1);
    let (period_long, _, _, gen_long) = requests_long[0];
    assert_eq!(period_long, TopPeriod::LongTerm);
    assert!(app.home.top_tracks.is_loading());

    // Stale response for MediumTerm arrives.
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::MediumTerm,
        offset: 0,
        full: false,
        generation: gen_med,
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:med-ans")],
            ..Default::default()
        }),
    });

    // MediumTerm cache is populated, but currently displayed shelf is still LongTerm (Loading).
    assert_eq!(
        app.home.top_tracks_by_period[TopPeriod::MediumTerm.index()].get(),
        Some(&vec![song("spotify:track:med-ans")])
    );
    assert!(
        app.home.top_tracks.is_loading(),
        "stale response must not overwrite the newer period selection"
    );

    // Outdated generation for LongTerm arrives: should be dropped.
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::LongTerm,
        offset: 0,
        full: false,
        generation: gen_long.wrapping_sub(1),
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:long-obsolete")],
            ..Default::default()
        }),
    });
    assert!(app.home.top_tracks.is_loading());

    // Correct generation for LongTerm arrives: active shelf updates.
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::LongTerm,
        offset: 0,
        full: false,
        generation: gen_long,
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:long-ans")],
            ..Default::default()
        }),
    });
    assert_eq!(
        app.home.top_tracks.get(),
        Some(&vec![song("spotify:track:long-ans")])
    );
}

#[test]
fn play_next_preserves_selection_order_and_current_playback() {
    let ctx = egui::Context::default();
    for playback in [Playback::Playing, Playback::Paused] {
        for empty in [false, true] {
            let mut app = app_with_local_manual_queue();
            app.backend.set_offline(true);
            app.local.playback = playback;
            app.local.position_ms = 42_000;
            if empty {
                app.manual_queue.clear();
                app.queue = loaded_queue("spotify:track:playing", &["spotify:track:ctx"]);
            }
            let selection = ["spotify:track:b", "spotify:track:new", "spotify:track:b"];
            let expected: Vec<String> = selection
                .iter()
                .map(|uri| uri.to_string())
                .chain(app.manual_queue.clone())
                .collect();
            let action = Action::PlayNext {
                items: selection.iter().map(|uri| queued_song(uri)).collect(),
            };
            app.backend.take_player_commands();
            app.apply(action.clone(), &ctx);
            assert_eq!(app.manual_queue, expected);
            assert_eq!(
                queue_uris(&app),
                (
                    Some("spotify:track:playing".into()),
                    expected
                        .iter()
                        .cloned()
                        .chain(["spotify:track:ctx".into()])
                        .collect(),
                )
            );
            assert_eq!(app.local.playback, playback);
            assert_eq!(app.local.position_ms, 42_000);
            assert!(app.session_dirty);
            let commands = app.backend.take_player_commands();
            assert!(matches!(commands.first(), Some(PlayerCommand::ClearQueue)));
            assert_eq!(commands.len(), expected.len() + 1);
            for (command, uri) in commands.iter().skip(1).zip(&expected) {
                assert!(matches!(command, PlayerCommand::AddToQueue(queued) if queued == uri));
            }
            // A repeated click does not double the selection or resync again.
            app.apply(action, &ctx);
            assert_eq!(app.manual_queue, expected);
            assert!(app.backend.take_player_commands().is_empty());
            app.backend.shutdown();
        }
    }
}

/// A plain click selects one row; clicking it again clears selection.
#[test]
fn a_plain_click_picks_one_row_and_a_second_lets_it_go() {
    let mut app = test_app("pick-one");
    let page = Page::LikedSongs;
    app.pick_row(&page, "v", 3, RowPick::Only, 10);
    assert_eq!(picked(&app, &page), vec![3]);
    app.pick_row(&page, "v", 5, RowPick::Only, 10);
    assert_eq!(picked(&app, &page), vec![5], "the first one is dropped");
    app.pick_row(&page, "v", 5, RowPick::Only, 10);
    assert!(picked(&app, &page).is_empty(), "clicking it again lets go");
}

/// Ctrl-click toggles one row.
#[test]
fn ctrl_click_adds_and_removes_one_row() {
    let mut app = test_app("pick-toggle");
    let page = Page::LikedSongs;
    app.pick_row(&page, "v", 1, RowPick::Only, 10);
    app.pick_row(&page, "v", 4, RowPick::Toggle, 10);
    app.pick_row(&page, "v", 7, RowPick::Toggle, 10);
    assert_eq!(picked(&app, &page), vec![1, 4, 7]);
    app.pick_row(&page, "v", 4, RowPick::Toggle, 10);
    assert_eq!(
        picked(&app, &page),
        vec![1, 7],
        "the same click takes it out"
    );
}

/// Shift-click selects from the anchor without exceeding the list.
#[test]
fn shift_click_takes_the_run_back_to_the_anchor() {
    let mut app = test_app("pick-range");
    let page = Page::LikedSongs;
    app.pick_row(&page, "v", 2, RowPick::Only, 10);
    app.pick_row(&page, "v", 5, RowPick::Range, 10);
    assert_eq!(picked(&app, &page), vec![2, 3, 4, 5]);
    // Back the other way, from the same anchor.
    app.pick_row(&page, "v", 0, RowPick::Range, 10);
    assert_eq!(picked(&app, &page), vec![0, 1, 2]);
    // A list that has since shrunk cannot be reached past its end.
    app.pick_row(&page, "v", 9, RowPick::Range, 4);
    assert_eq!(picked(&app, &page), vec![2, 3]);
}

/// Shift-click without an anchor selects one row.
#[test]
fn shift_click_with_no_anchor_picks_one_row() {
    let mut app = test_app("pick-no-anchor");
    let page = Page::LikedSongs;
    app.pick_row(&page, "v", 6, RowPick::Range, 10);
    assert_eq!(picked(&app, &page), vec![6]);
}

/// Selection clears when sorting, filtering, or paging changes the rows.
#[test]
fn the_rows_let_go_when_the_list_moves_underneath() {
    let mut app = test_app("pick-stale");
    let page = Page::LikedSongs;
    app.pick_row(&page, "by-name|", 3, RowPick::Only, 10);
    app.keep_picked_rows_for(&page, "by-name|");
    assert_eq!(picked(&app, &page), vec![3], "the same list keeps them");
    app.keep_picked_rows_for(&page, "by-date|");
    assert!(picked(&app, &page).is_empty(), "a re-sort lets them go");
}

/// Selecting rows in another table replaces the current selection.
#[test]
fn picking_rows_on_another_page_replaces_the_first() {
    let mut app = test_app("pick-other-page");
    let liked = Page::LikedSongs;
    let album = Page::Album("a".to_string());
    app.pick_row(&liked, "v", 1, RowPick::Only, 10);
    app.pick_row(&album, "v", 2, RowPick::Only, 10);
    assert_eq!(picked(&app, &album), vec![2]);
    assert!(picked(&app, &liked).is_empty());
}

#[test]
fn playlist_refresh_preserves_the_view_and_failed_reads_keep_its_rows() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let page = Page::Playlist("best".into());
    app.playlist_pages.insert(
        "best".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:first")],
                total: Some(1),
                loaded_once: true,
                ..Default::default()
            },
            filter: "first".into(),
            ..Default::default()
        },
    );
    let sort = TableSort {
        column: SortColumn::Title,
        ascending: false,
    };
    app.table_sorts.insert(page.clone(), sort);
    app.pick_row(&page, "best", 0, RowPick::Only, 1);
    app.reload(page.clone());
    let generation = app.playlist_pages["best"].generation;
    assert_eq!(
        app.backend.take_playlist_item_requests(),
        [("best".into(), 0, generation)]
    );
    assert_eq!(app.table_sorts[&page], sort);
    assert_eq!(picked(&app, &page), [0]);
    assert_eq!(app.playlist_pages["best"].filter, "first");
    app.handle_api(ApiResponse::PlaylistItems {
        id: "best".into(),
        offset: 0,
        generation,
        result: Err(crate::api::ApiError::Network("offline".into())),
    });
    let playlist = &app.playlist_pages["best"];
    assert_eq!(playlist.items.items.len(), 1);
    assert!(!playlist.items.loading);
    assert!(playlist.items.error.is_some());
    app.reload(page);
    assert!(app.playlist_pages["best"].items.loading);
    assert!(app.playlist_pages["best"].items.error.is_none());
    assert_eq!(app.backend.take_playlist_item_requests().len(), 1);
}
