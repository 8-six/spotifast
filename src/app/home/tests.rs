use super::*;
use crate::app::testing::*;

#[test]
fn shift_wheel_moves_the_shelf_without_scrolling_the_page() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut shelf_left = 0.0;
    let mut initial_left = 0.0;
    let mut page_offset = 0.0;
    for frame in 0..6 {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            time: Some(frame as f64 / 60.0),
            ..Default::default()
        };
        input
            .events
            .push(egui::Event::PointerMoved(egui::pos2(100.0, 70.0)));
        if frame == 2 {
            input.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, -3.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::SHIFT,
                source: egui::MouseWheelSource::Unknown,
            });
        }
        let mut output = ctx.run_ui(input, |ui| {
            app.scrolling.apply(ui.ctx());
            let page = egui::ScrollArea::vertical().show(ui, |ui| {
                crate::ui::widgets::shelf(ui, &app.palette, "wheel-test-shelf", "Shelf", |ui| {
                    shelf_left = ui.allocate_space(egui::vec2(1600.0, 100.0)).1.left();
                });
                ui.allocate_space(egui::vec2(100.0, 1200.0));
            });
            page_offset = page.state.clamped_offset().y;
        });
        output.textures_delta.clear();
        if frame == 0 {
            initial_left = shelf_left;
        }
    }
    assert!(shelf_left < initial_left, "Shift+wheel must move the shelf");
    assert_eq!(page_offset, 0.0, "the enclosing page must stay put");
}

#[test]
fn recommendations_endpoint_denial_omits_only_an_unavailable_shelf() {
    for status in [403, 404] {
        let mut app = listener_app();
        let generation = app.home.generation;
        app.home.recommendations = Loadable::Loading;
        app.handle_api(ApiResponse::Recommendations {
            generation: generation.wrapping_add(1),
            result: Err(crate::api::ApiError::Status {
                status,
                message: "denied".into(),
            }),
        });
        assert!(
            app.home.recommendations.is_loading(),
            "ignore stale responses"
        );
        app.handle_api(ApiResponse::Recommendations {
            generation,
            result: Err(crate::api::ApiError::Status {
                status,
                message: "denied".into(),
            }),
        });
        assert_eq!(app.home.recommendations.get(), Some(&Vec::new()));
        let tracks = vec![song("spotify:track:recommended")];
        app.handle_api(ApiResponse::Recommendations {
            generation,
            result: Ok(tracks.clone()),
        });
        assert_eq!(
            app.home.recommendations.get(),
            Some(&tracks),
            "later success restores the shelf"
        );
        app.handle_api(ApiResponse::Recommendations {
            generation,
            result: Err(crate::api::ApiError::Status {
                status,
                message: "denied".into(),
            }),
        });
        assert_eq!(
            app.home.recommendations.get(),
            Some(&tracks),
            "keep useful results"
        );
    }
}

/// Recommendations are seeded with the listener's top songs. An account
/// Spotify has no top songs for yet has nothing to seed them with, so
/// the shelf is left empty, and hidden, instead of loading forever.
#[test]
fn recommendations_without_top_songs_leave_an_empty_shelf() {
    let mut app = listener_app();
    app.load_home(false);
    let generation = app.home.generation;
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::ShortTerm,
        offset: 0,
        full: false,
        generation,
        result: Ok(crate::api::models::Page::default()),
    });
    assert_eq!(app.home.recommendations.get(), Some(&Vec::new()));

    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::ShortTerm,
        offset: 0,
        full: false,
        generation,
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:top")],
            ..Default::default()
        }),
    });
    assert_eq!(
        app.home.recommendations.get(),
        Some(&Vec::new()),
        "the empty shelf stays until the recommendations arrive"
    );
    app.handle_api(ApiResponse::Recommendations {
        generation,
        result: Ok(vec![song("spotify:track:recommended")]),
    });
    assert_eq!(
        app.home.recommendations.get(),
        Some(&vec![song("spotify:track:recommended")])
    );
}

/// The last Home shows the moment the account is verified. Each shelf
/// Spotify answers for replaces its cached one and is saved; one it
/// turns away keeps it.
#[test]
fn the_cached_home_shows_until_spotify_answers_for_each_shelf() {
    let mut app = listener_app();
    app.load_home(false);
    let generation = app.home.generation;
    app.receive_account_caches("alice", 7, None, Some(cached_home()));
    assert_eq!(
        app.home.recently_played.get(),
        Some(&vec![played("spotify:track:cached-recent")])
    );
    assert!(app.home.made_for_you.get().is_some());
    assert_eq!(app.home.top_mixes.get().map(Vec::len), Some(1));
    assert_eq!(app.home.podcasts.len(), 1);

    app.handle_api(ApiResponse::RecentlyPlayed {
        who: RecentsFor::Home,
        generation,
        limit: HOME_RECENTS,
        result: Ok(crate::api::models::CursorPage {
            items: vec![played("spotify:track:fresh")],
            ..Default::default()
        }),
    });
    app.handle_api(ApiResponse::TopArtists {
        generation,
        result: Err(crate::api::ApiError::RateLimited),
    });
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::ShortTerm,
        offset: 0,
        full: false,
        generation,
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:fresh-top")],
            ..Default::default()
        }),
    });
    app.handle_api(ApiResponse::MadeForYou {
        generation: app.home.made_for_you_generation,
        personalized: false,
        result: Err(crate::api::ApiError::RateLimited),
        top_mixes: Err(crate::api::ApiError::RateLimited),
        home: Ok(Vec::new()),
    });
    assert_eq!(
        app.home.recently_played.get(),
        Some(&vec![played("spotify:track:fresh")])
    );
    assert_eq!(app.home.top_artists.get().map(Vec::len), Some(1));
    assert!(
        app.home.made_for_you.get().is_some(),
        "a turned away search keeps what it showed"
    );
    assert_eq!(app.home.top_mixes.get().map(Vec::len), Some(1));
    app.handle_api(ApiResponse::NewReleases {
        generation: app.home.new_releases_generation,
        result: Err(crate::api::ApiError::RateLimited),
    });

    // The failed shelf refresh keeps its cached cards. Successful
    // recently played and top tracks answers are saved independently.
    let stored = app.backend.take_home_cache_stores();
    assert_eq!(stored.len(), 2);
    assert_eq!(app.home.awaiting, 0);
    let saved = stored.last().unwrap();
    assert_eq!(saved.account_id, "alice");
    assert_eq!(
        saved.data.recently_played,
        Some(vec![played("spotify:track:fresh")])
    );
    assert_eq!(saved.data.top_artists, cached_home().top_artists);
    assert_eq!(
        saved.data.top_tracks,
        Some(vec![song("spotify:track:fresh-top")])
    );
    assert_eq!(saved.data.made_for_you.as_ref().map(Vec::len), Some(1));
    assert_eq!(saved.data.top_mixes, cached_home().top_mixes);
    assert_eq!(saved.data.podcasts.len(), 1);
}

/// A shelf Spotify has not answered for is saved as unanswered, not as
/// empty, so the next start shows it loading, and later its error,
/// rather than an empty shelf. Older files with every shelf read back.
#[test]
fn an_unanswered_home_shelf_is_not_saved_as_empty() {
    let mut app = listener_app();
    app.load_home(false);
    app.handle_api(ApiResponse::RecentlyPlayed {
        who: RecentsFor::Home,
        generation: app.home.generation,
        limit: HOME_RECENTS,
        result: Ok(crate::api::models::CursorPage {
            items: vec![played("spotify:track:fresh")],
            ..Default::default()
        }),
    });
    let saved = app.backend.take_home_cache_stores().pop().unwrap().data;
    assert!(saved.recently_played.is_some());
    assert_eq!(saved.top_artists, None);
    assert_eq!(saved.top_tracks, None);

    let mut next = listener_app();
    next.load_home(false);
    next.receive_account_caches("alice", 7, None, Some(saved));
    assert!(next.home.recently_played.get().is_some());
    assert!(next.home.top_artists.is_loading());
    assert!(next.home.top_tracks.is_loading());

    let older: HomeSnapshot = serde_json::from_str(
        r#"{"recently_played":[],"top_artists":[],"top_tracks":[],"discover":{},"podcasts":[]}"#,
    )
    .unwrap();
    assert_eq!(older.top_artists, Some(Vec::new()));
}

/// Shelves Spotify already answered for are newer than the cache.
#[test]
fn a_late_home_cache_does_not_replace_live_shelves() {
    let mut app = listener_app();
    app.load_home(false);
    app.handle_api(ApiResponse::RecentlyPlayed {
        who: RecentsFor::Home,
        generation: app.home.generation,
        limit: HOME_RECENTS,
        result: Ok(crate::api::models::CursorPage {
            items: vec![played("spotify:track:fresh")],
            ..Default::default()
        }),
    });
    app.receive_account_caches("alice", 7, None, Some(cached_home()));
    assert_eq!(
        app.home.recently_played.get(),
        Some(&vec![played("spotify:track:fresh")])
    );
    assert_eq!(
        app.home.top_tracks.get(),
        Some(&vec![song("spotify:track:cached-top")])
    );
}

#[test]
fn top_period_spotify_mappings_and_labels() {
    assert_eq!(TopPeriod::ShortTerm.as_spotify(), "short_term");
    assert_eq!(TopPeriod::MediumTerm.as_spotify(), "medium_term");
    assert_eq!(TopPeriod::LongTerm.as_spotify(), "long_term");

    assert_eq!(TopPeriod::ShortTerm.index(), 0);
    assert_eq!(TopPeriod::MediumTerm.index(), 1);
    assert_eq!(TopPeriod::LongTerm.index(), 2);

    assert_eq!(TopPeriod::from_index(0), TopPeriod::ShortTerm);
    assert_eq!(TopPeriod::from_index(1), TopPeriod::MediumTerm);
    assert_eq!(TopPeriod::from_index(2), TopPeriod::LongTerm);
    assert_eq!(TopPeriod::from_index(99), TopPeriod::ShortTerm);

    let en = crate::i18n::Locale::English;
    assert_eq!(TopPeriod::ShortTerm.label(en), "Last 4 weeks");
    assert_eq!(TopPeriod::MediumTerm.label(en), "Last 6 months");
    assert_eq!(TopPeriod::LongTerm.label(en), "Past year");

    assert_eq!(
        TopPeriod::ShortTerm.subtitle(en),
        "Calculated from your listening over approximately the last 4 weeks."
    );
    assert_eq!(
        TopPeriod::MediumTerm.subtitle(en),
        "Calculated from your listening over approximately the last 6 months."
    );
    assert_eq!(
        TopPeriod::LongTerm.subtitle(en),
        "Calculated from several years of listening history."
    );
}

#[test]
fn switching_to_cached_period_uses_cache_without_network_request() {
    let mut app = listener_app();
    app.home.top_tracks_by_period[0] = Loadable::Loaded(vec![song("spotify:track:short-1")]);
    app.home.top_tracks_by_period[1] = Loadable::Loaded(vec![song("spotify:track:med-1")]);
    app.home.top_period = TopPeriod::ShortTerm;
    app.home.top_tracks = app.home.top_tracks_by_period[0].clone();

    app.backend.take_top_tracks_requests();

    // Switch to medium term (cached).
    app.actions
        .push(Action::SetTopPeriod(TopPeriod::MediumTerm));
    app.apply_actions(&egui::Context::default());
    assert_eq!(app.home.top_period, TopPeriod::MediumTerm);
    assert_eq!(
        app.home.top_tracks.get(),
        Some(&vec![song("spotify:track:med-1")])
    );

    // No new backend API requests should have been sent.
    let requests = app.backend.take_top_tracks_requests();
    assert!(requests.is_empty(), "cached period requires zero requests");
}

#[test]
fn switching_to_uncached_period_requests_only_that_period_once() {
    let mut app = listener_app();
    app.home.top_tracks_by_period[0] = Loadable::Loaded(vec![song("spotify:track:short-1")]);
    app.home.top_period = TopPeriod::ShortTerm;
    app.home.top_tracks = app.home.top_tracks_by_period[0].clone();

    app.backend.take_top_tracks_requests();

    // Switch to medium term (uncached).
    app.actions
        .push(Action::SetTopPeriod(TopPeriod::MediumTerm));
    app.apply_actions(&egui::Context::default());
    assert_eq!(app.home.top_period, TopPeriod::MediumTerm);
    assert!(app.home.top_tracks.is_loading());

    let requests = app.backend.take_top_tracks_requests();
    assert_eq!(requests.len(), 1);
    let (period, offset, full, _gen) = requests[0];
    assert_eq!(period, TopPeriod::MediumTerm);
    assert_eq!(offset, 0);
    assert!(!full, "Home shelf asks for preview limit, not full list");

    // Selecting the same loading period again does not duplicate the request.
    app.actions
        .push(Action::SetTopPeriod(TopPeriod::MediumTerm));
    app.apply_actions(&egui::Context::default());
    assert!(app.backend.take_top_tracks_requests().is_empty());
}

#[test]
fn home_and_top_songs_pages_share_period_selection_consistently() {
    let mut app = connected_listener();
    app.home.top_period = TopPeriod::ShortTerm;

    // Switch to LongTerm.
    app.actions.push(Action::SetTopPeriod(TopPeriod::LongTerm));
    app.apply_actions(&egui::Context::default());
    assert_eq!(app.home.top_period, TopPeriod::LongTerm);

    // Open TopSongs page: ensure_loaded is called.
    app.open(Page::TopSongs);
    assert_eq!(app.home.top_period, TopPeriod::LongTerm);
    let requests = app.backend.take_top_tracks_requests();
    // TopSongs requests the full list for LongTerm.
    assert!(
        requests
            .iter()
            .any(|(p, _, full, _)| *p == TopPeriod::LongTerm && *full)
    );
}

#[test]
fn snapshot_serialization_round_trip_and_backward_compatibility() {
    // Test backwards compatibility with older snapshot containing only top_tracks.
    let older_json = r#"{
            "recently_played": [],
            "top_artists": [],
            "top_tracks": [{"id": "old-track", "uri": "spotify:track:old-track"}],
            "discover": {},
            "podcasts": []
        }"#;
    let restored: HomeSnapshot = serde_json::from_str(older_json).unwrap();
    assert_eq!(restored.top_period, TopPeriod::ShortTerm);
    assert_eq!(
        restored.top_tracks.as_ref().map(|v| v[0].id.as_deref()),
        Some(Some("old-track"))
    );
    assert_eq!(restored.top_tracks_medium, None);
    assert_eq!(restored.top_tracks_long, None);

    // Test restoring into App.
    let mut app = listener_app();
    app.restore_home(restored);
    assert_eq!(
        app.home.top_tracks.get().map(|v| v[0].id.as_deref()),
        Some(Some("old-track"))
    );
    assert_eq!(
        app.home.top_tracks_by_period[0]
            .get()
            .map(|v| v[0].id.as_deref()),
        Some(Some("old-track"))
    );

    // Test round trip with all three periods.
    let full_snapshot = HomeSnapshot {
        top_period: TopPeriod::MediumTerm,
        top_tracks: Some(vec![song("spotify:track:short")]),
        top_tracks_medium: Some(vec![song("spotify:track:med")]),
        top_tracks_long: Some(vec![song("spotify:track:long")]),
        ..Default::default()
    };
    let serialized = serde_json::to_string(&full_snapshot).unwrap();
    let deserialized: HomeSnapshot = serde_json::from_str(&serialized).unwrap();
    assert_eq!(deserialized, full_snapshot);
}

#[test]
fn sign_out_resets_period_caches_and_rejects_in_flight_answers() {
    let mut app = listener_app();
    app.home.top_tracks_by_period[0] = Loadable::Loaded(vec![song("spotify:track:s1")]);
    app.home.top_tracks_by_period[1] = Loadable::Loaded(vec![song("spotify:track:m1")]);
    app.home.top_period = TopPeriod::MediumTerm;
    app.home.top_tracks = app.home.top_tracks_by_period[1].clone();

    let old_gen = app.home.top_tracks_generations[1];

    // Sign out resets data for the signed-out account.
    app.reset_data();
    assert_eq!(app.home.top_tracks.get(), None);
    assert_eq!(app.home.top_tracks_by_period[0].get(), None);
    assert_eq!(app.home.top_tracks_by_period[1].get(), None);

    // Late response from previous account arrives: should not be absorbed.
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::MediumTerm,
        offset: 0,
        full: false,
        generation: old_gen,
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:leaked")],
            ..Default::default()
        }),
    });
    assert_eq!(app.home.top_tracks.get(), None);
    assert_eq!(app.home.top_tracks_by_period[1].get(), None);
}

#[test]
fn failed_refresh_preserves_previously_cached_period_tracks() {
    let mut app = listener_app();
    app.load_home(false);
    let generation = app.home.generation;

    app.home.top_tracks_by_period[0] = Loadable::Loaded(vec![song("spotify:track:existing")]);
    app.home.top_tracks = Loadable::Loaded(vec![song("spotify:track:existing")]);

    // API returns RateLimited error for top tracks.
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::ShortTerm,
        offset: 0,
        full: false,
        generation,
        result: Err(crate::api::ApiError::RateLimited),
    });

    // The cached songs remain visible in both the active shelf and the period cache.
    assert_eq!(
        app.home.top_tracks.get(),
        Some(&vec![song("spotify:track:existing")])
    );
    assert_eq!(
        app.home.top_tracks_by_period[0].get(),
        Some(&vec![song("spotify:track:existing")])
    );
    assert!(app.home.refresh_failed);
}

#[test]
fn home_refresh_generation_stays_strictly_ahead_of_period_switch_generations() {
    let mut app = listener_app();
    app.load_home(false);
    let base_gen = app.home.generation;

    // Switch period to MediumTerm, which advances its per-period generation.
    app.set_top_period(TopPeriod::MediumTerm);
    let gen_med = app.home.top_tracks_generations[TopPeriod::MediumTerm.index()];
    assert!(gen_med > base_gen);

    // Next full Home refresh stays ahead of all per-period generations.
    app.load_home(true);
    let home_gen = app.home.generation;
    assert!(
        home_gen > gen_med,
        "home generation must exceed all previously issued per-period generations"
    );
    assert_eq!(
        app.home.top_tracks_generations[TopPeriod::MediumTerm.index()],
        home_gen
    );

    // A stale in-flight response from the earlier period switch has generation = gen_med.
    // Since home_gen > gen_med, the stale response is rejected by the generation check.
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::MediumTerm,
        offset: 0,
        full: false,
        generation: gen_med,
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:stale-med")],
            ..Default::default()
        }),
    });
    assert_ne!(
        app.home.top_tracks_by_period[TopPeriod::MediumTerm.index()].get(),
        Some(&vec![song("spotify:track:stale-med")]),
        "stale generation from earlier period switch must be dropped"
    );

    // The current Home refresh response arrives and is accepted.
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::MediumTerm,
        offset: 0,
        full: false,
        generation: home_gen,
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:fresh-home")],
            ..Default::default()
        }),
    });
    assert_eq!(
        app.home.top_tracks.get(),
        Some(&vec![song("spotify:track:fresh-home")])
    );
}

#[test]
fn cache_restoration_respects_user_period_choice_and_guards_empty_slots() {
    let mut app = listener_app();

    // 1. Snapshot has top_period = MediumTerm, but medium tracks slot is empty.
    // It must not leave the shelf empty when short term has cached tracks.
    let snapshot = HomeSnapshot {
        top_period: TopPeriod::MediumTerm,
        top_tracks: Some(vec![song("spotify:track:short-cached")]),
        top_tracks_medium: None,
        ..Default::default()
    };
    app.restore_home(snapshot);
    assert_eq!(app.home.top_period, TopPeriod::ShortTerm);
    assert_eq!(
        app.home.top_tracks.get(),
        Some(&vec![song("spotify:track:short-cached")])
    );

    // 2. User explicitly selects LongTerm before cache read finishes.
    let mut user_app = listener_app();
    user_app.set_top_period(TopPeriod::LongTerm);
    assert!(user_app.home.top_period_selected);

    let snapshot = HomeSnapshot {
        top_period: TopPeriod::ShortTerm,
        top_tracks: Some(vec![song("spotify:track:short-cached")]),
        top_tracks_long: Some(vec![song("spotify:track:long-cached")]),
        ..Default::default()
    };
    user_app.restore_home(snapshot);
    assert_eq!(
        user_app.home.top_period,
        TopPeriod::LongTerm,
        "user selection must not be overwritten by cached.top_period"
    );
    assert_eq!(
        user_app.home.top_tracks.get(),
        Some(&vec![song("spotify:track:long-cached")]),
        "shelf should populate from the selected period's cached tracks"
    );
}

#[test]
fn restore_home_while_top_songs_page_open_syncs_and_requests_full_list() {
    let mut app = connected_listener();
    // User opens TopSongs page (starts on default ShortTerm).
    app.open(Page::TopSongs);
    assert_eq!(app.home.top_period, TopPeriod::ShortTerm);
    app.backend.take_top_tracks_requests();

    // Account cache restore later adopts LongTerm which is not yet loaded.
    let snapshot = HomeSnapshot {
        top_period: TopPeriod::LongTerm,
        top_tracks_long: Some(vec![song("spotify:track:long-preview")]),
        ..Default::default()
    };
    app.restore_home(snapshot);
    assert_eq!(app.home.top_period, TopPeriod::LongTerm);
    assert!(app.home.top_songs_loading);

    let requests = app.backend.take_top_tracks_requests();
    assert!(
        requests
            .iter()
            .any(|(p, offset, full, _)| *p == TopPeriod::LongTerm && *offset == 0 && *full),
        "restored period must issue full-list request when TopSongs page is active"
    );
}

#[test]
fn switching_periods_away_and_back_during_home_refresh_reuses_inflight_request() {
    let mut app = connected_listener();
    app.load_home(false);
    let generation = app.home.generation;
    let initial_awaiting = app.home.awaiting;
    assert_eq!(app.home.top_period, TopPeriod::ShortTerm);
    assert!(app.home.top_tracks_by_period[0].is_loading());
    app.backend.take_top_tracks_requests();

    // Switch to MediumTerm, then switch back to ShortTerm while Home refresh is pending.
    app.set_top_period(TopPeriod::MediumTerm);
    app.set_top_period(TopPeriod::ShortTerm);

    // Switching back to ShortTerm must reuse the in-flight request rather than issuing a duplicate.
    let requests = app.backend.take_top_tracks_requests();
    let short_requests = requests
        .iter()
        .filter(|(p, _, full, _)| *p == TopPeriod::ShortTerm && !*full)
        .count();
    assert_eq!(short_requests, 0, "no duplicate request for ShortTerm");

    // The original Home response for ShortTerm arrives.
    app.handle_api(ApiResponse::TopTracks {
        period: TopPeriod::ShortTerm,
        offset: 0,
        full: false,
        generation,
        result: Ok(crate::api::models::Page {
            items: vec![song("spotify:track:short-top-1")],
            ..Default::default()
        }),
    });

    // home.awaiting must be decremented and Recommendations requested.
    assert_eq!(app.home.awaiting, initial_awaiting - 1);
    assert!(
        app.home.recommendations.is_loading(),
        "recommendations must be requested upon home top tracks response"
    );
    assert_eq!(
        app.home.top_tracks.get(),
        Some(&vec![song("spotify:track:short-top-1")])
    );
}

/// Opening Home after a refresh failed behind cached shelves reads it
/// again at once, rather than after ten minutes.
#[test]
fn opening_home_after_a_failed_refresh_reads_it_again() {
    let mut app = connected_listener();
    app.load_home(false);
    let generation = app.home.generation;
    app.handle_api(ApiResponse::TopArtists {
        generation,
        result: Err(crate::api::ApiError::RateLimited),
    });
    app.ensure_loaded(Page::Home);
    assert_ne!(app.home.generation, generation);
    let again = app.home.generation;
    app.ensure_loaded(Page::Home);
    assert_eq!(
        app.home.generation, again,
        "a fresh refresh is not repeated"
    );
}

/// A Home refresh that failed behind cached shelves is read again when
/// the network comes back, though every shelf shows rows.
#[test]
fn a_failed_home_refresh_behind_cached_shelves_is_read_again() {
    let mut app = connected_listener();
    app.load_home(false);
    let generation = app.home.generation;
    app.receive_account_caches("alice", 7, None, Some(cached_home()));
    app.handle_api(ApiResponse::TopArtists {
        generation,
        result: Err(crate::api::ApiError::Network("offline".into())),
    });
    assert!(
        app.home.top_artists.get().is_some(),
        "the cached shelf stays"
    );

    app.handle_backend_events(vec![Event::NetworkStatus(false)]);
    app.handle_backend_events(vec![Event::NetworkStatus(true)]);
    assert_ne!(app.home.generation, generation);
    assert!(!app.home.refresh_failed);
}

/// Signing out forgets Home, but not which refresh came last: an answer
/// the old account asked for does not fill the next account's Home.
#[test]
fn a_home_answer_asked_for_before_sign_out_is_not_taken() {
    let mut app = listener_app();
    app.load_home(false);
    let old = app.home.generation;
    app.reset_data();
    app.load_home(false);
    assert_ne!(app.home.generation, old);
    app.handle_api(ApiResponse::TopArtists {
        generation: old,
        result: Ok(vec![Artist::default()]),
    });
    assert!(app.home.top_artists.is_loading());
}

/// Saving to or removing from the library resets that shelf so it is
/// read again from the top. A page asked for before the reset belongs
/// to the old list: taking it starts the shelf part way through and
/// marks its rows saved again, even one that was just removed.
#[test]
fn a_page_asked_for_before_a_shelf_reset_is_not_taken() {
    use crate::api::models::{
        Artist, CursorPage, Cursors, Page as ApiPage, SavedAlbum, SavedEpisode, SavedShow,
    };
    fn page<T>(items: Vec<T>, offset: u32) -> ApiPage<T> {
        let end = offset + items.len() as u32;
        ApiPage {
            items,
            total: 3,
            limit: 2,
            offset,
            next: (end < 3).then(|| "more".to_string()),
        }
    }
    let ctx = egui::Context::default();
    let mut app = test_app("library-late-pages");
    let changed = |app: &mut App, uri: &str, saved: bool| {
        app.handle_api(ApiResponse::SavedChanged {
            uris: vec![uri.to_string()],
            saved,
            result: Ok(()),
        });
    };

    // Followed artists continue from a cursor.
    let artists = |names: &[&str], after: Option<&str>| CursorPage {
        items: names
            .iter()
            .map(|name| Artist {
                uri: format!("spotify:artist:{name}"),
                ..Artist::default()
            })
            .collect(),
        cursors: Some(Cursors {
            after: after.map(str::to_string),
            before: None,
        }),
        ..CursorPage::default()
    };
    app.apply(Action::LoadMore(Page::Artists), &ctx);
    app.handle_api(ApiResponse::FollowedArtists {
        after: None,
        result: Ok(artists(&["a", "b"], Some("page-2"))),
    });
    app.apply(Action::LoadMore(Page::Artists), &ctx);
    changed(&mut app, "spotify:artist:new", true);
    app.apply(Action::LoadMore(Page::Artists), &ctx);
    app.handle_api(ApiResponse::FollowedArtists {
        after: Some("page-2".into()),
        result: Ok(artists(&["c"], None)),
    });
    assert!(
        app.library.artists.items.is_empty() && app.library.artists.loading,
        "the reset shelf waits for its own first page"
    );
    app.handle_api(ApiResponse::FollowedArtists {
        after: None,
        result: Ok(artists(&["new", "a"], Some("page-2"))),
    });
    let followed: Vec<&str> = app
        .library
        .artists
        .items
        .iter()
        .map(|artist| artist.uri.as_str())
        .collect();
    assert_eq!(followed, ["spotify:artist:new", "spotify:artist:a"]);
    assert_eq!(app.library.artists.after.as_deref(), Some("page-2"));

    // Albums, podcasts and episodes continue from an offset.
    let album = |id: &str| SavedAlbum {
        album: web_album(&format!("spotify:album:{id}"), "album", Some("album")),
        ..SavedAlbum::default()
    };
    app.apply(Action::LoadMore(Page::Albums), &ctx);
    app.handle_api(ApiResponse::SavedAlbums {
        offset: 0,
        result: Ok(page(vec![album("a"), album("b")], 0)),
    });
    app.apply(Action::LoadMore(Page::Albums), &ctx);
    changed(&mut app, "spotify:album:c", false);
    app.handle_api(ApiResponse::SavedAlbums {
        offset: 2,
        result: Ok(page(vec![album("c")], 2)),
    });
    assert!(app.library.albums.items.is_empty());
    assert!(
        !app.library.albums.loaded_once,
        "the shelf still starts from the top"
    );
    assert_eq!(
        app.is_saved("spotify:album:c"),
        Some(false),
        "a removed album stays removed"
    );

    let show = |id: &str| SavedShow {
        show: crate::api::models::Show {
            uri: format!("spotify:show:{id}"),
            ..Default::default()
        },
        ..SavedShow::default()
    };
    app.apply(Action::LoadMore(Page::Podcasts), &ctx);
    app.handle_api(ApiResponse::SavedShows {
        offset: 0,
        result: Ok(page(vec![show("a"), show("b")], 0)),
    });
    app.apply(Action::LoadMore(Page::Podcasts), &ctx);
    changed(&mut app, "spotify:show:new", true);
    app.handle_api(ApiResponse::SavedShows {
        offset: 2,
        result: Ok(page(vec![show("c")], 2)),
    });
    assert!(app.library.shows.items.is_empty() && !app.library.shows.loaded_once);

    let episode = |id: &str| SavedEpisode {
        episode: crate::api::models::Episode {
            uri: format!("spotify:episode:{id}"),
            ..Default::default()
        },
        ..SavedEpisode::default()
    };
    app.apply(Action::LoadMore(Page::Episodes), &ctx);
    app.handle_api(ApiResponse::SavedEpisodes {
        offset: 0,
        result: Ok(page(vec![episode("a"), episode("b")], 0)),
    });
    app.apply(Action::LoadMore(Page::Episodes), &ctx);
    changed(&mut app, "spotify:episode:new", true);
    app.handle_api(ApiResponse::SavedEpisodes {
        offset: 2,
        result: Ok(page(vec![episode("c")], 2)),
    });
    assert!(app.library.episodes.items.is_empty() && !app.library.episodes.loaded_once);
    app.backend.shutdown();
    let _ = std::fs::remove_dir_all(app.dirs.config.parent().unwrap());
}

/// Home's podcast shelf reads a bounded number of saved shows once per
/// Home refresh, skips known audiobooks, and keeps what it shows until
/// the current refresh answers.
#[test]
fn home_reads_a_few_saved_podcasts_once_per_refresh() {
    use crate::api::models::{Episode, Page as ApiPage, SavedShow};
    let mut app = test_app("home-podcasts");
    let show = |index: usize| Show {
        id: format!("s{index}"),
        uri: format!("spotify:show:s{index}"),
        ..Show::default()
    };
    app.load_home(false);
    assert!(app.library.shows.loading, "Home asks for the saved shows");
    assert!(app.backend.take_home_episode_requests().is_empty());

    app.audiobook_shows.insert("spotify:show:s1".into());
    app.handle_api(ApiResponse::SavedShows {
        offset: 0,
        result: Ok(ApiPage {
            items: (0..12)
                .map(|index| SavedShow {
                    show: show(index),
                    ..SavedShow::default()
                })
                .collect(),
            total: 12,
            limit: 50,
            offset: 0,
            next: None,
        }),
    });
    let generation = app.home.generation;
    let expected: Vec<String> = [0, 2, 3, 4, 5, 6, 7, 8]
        .iter()
        .map(|index| format!("s{index}"))
        .collect();
    assert_eq!(
        app.backend.take_home_episode_requests(),
        vec![(expected, generation)]
    );

    // Visiting Home again soon, or another first page of the shows,
    // asks for nothing more.
    app.load_home(false);
    app.library.shows.next_offset = Some(0);
    app.handle_api(ApiResponse::SavedShows {
        offset: 0,
        result: Ok(ApiPage {
            items: vec![SavedShow {
                show: show(0),
                ..SavedShow::default()
            }],
            total: 1,
            limit: 50,
            offset: 0,
            next: None,
        }),
    });
    assert!(app.backend.take_home_episode_requests().is_empty());

    let episodes = |show_index: usize| {
        vec![(
            show(show_index),
            vec![Episode {
                uri: format!("spotify:episode:e{show_index}"),
                ..Episode::default()
            }],
        )]
    };
    app.handle_api(ApiResponse::HomeEpisodes {
        generation,
        result: Ok(episodes(0)),
    });
    assert_eq!(app.home.podcasts, episodes(0));

    app.load_home(true);
    assert_eq!(app.backend.take_home_episode_requests().len(), 1);
    app.handle_api(ApiResponse::HomeEpisodes {
        generation,
        result: Ok(episodes(2)),
    });
    assert_eq!(app.home.podcasts, episodes(0), "an older answer is ignored");
    app.handle_api(ApiResponse::HomeEpisodes {
        generation: app.home.generation,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert_eq!(app.home.podcasts, episodes(0), "a failure keeps the shelf");
    app.backend.shutdown();
    let _ = std::fs::remove_dir_all(app.dirs.config.parent().unwrap());
}

/// A podcast read that left a show out, or a shelf emptied and filled
/// again, is not fresh: the next Home refresh asks again.
#[test]
fn home_podcasts_stay_unfresh_after_a_partial_read_or_an_emptied_shelf() {
    use crate::api::models::{Page as ApiPage, SavedShow};
    let mut app = test_app("home-podcasts-partial");
    let show = |id: &str| Show {
        id: id.into(),
        uri: format!("spotify:show:{id}"),
        ..Show::default()
    };
    let saved = |ids: &[&str]| ApiPage {
        items: ids
            .iter()
            .map(|id| SavedShow {
                show: show(id),
                ..SavedShow::default()
            })
            .collect(),
        total: ids.len() as u32,
        limit: 50,
        offset: 0,
        next: None,
    };
    app.load_home(false);
    app.handle_api(ApiResponse::SavedShows {
        offset: 0,
        result: Ok(saved(&["a", "b"])),
    });
    assert_eq!(app.backend.take_home_episode_requests().len(), 1);
    // Only "a" answered.
    app.handle_api(ApiResponse::HomeEpisodes {
        generation: app.home.generation,
        result: Ok(vec![(show("a"), Vec::new())]),
    });
    assert!(app.home.podcasts_asked.is_none());
    app.home.loaded_at = Some(Instant::now() - Duration::from_secs(601));
    app.load_home(false);
    assert_eq!(app.backend.take_home_episode_requests().len(), 1);

    // Every show unsaved, then saved again: the shelf is read afresh.
    app.handle_api(ApiResponse::HomeEpisodes {
        generation: app.home.generation,
        result: Ok(vec![(show("a"), Vec::new()), (show("b"), Vec::new())]),
    });
    assert!(app.home.podcasts_asked.is_some());
    app.library.shows.items.clear();
    app.home.generation += 1;
    app.request_home_episodes(false);
    assert!(app.home.podcasts_asked.is_none());
    app.backend.shutdown();
    let _ = std::fs::remove_dir_all(app.dirs.config.parent().unwrap());
}

/// The Home podcast shelf asks Spotify for episodes at most once an
/// hour on its own; Refresh asks again at once.
#[test]
fn home_podcasts_are_read_at_most_hourly_unless_refreshed() {
    use crate::api::models::{Page as ApiPage, SavedShow};
    let mut app = test_app("home-podcasts-hourly");
    app.load_home(false);
    app.handle_api(ApiResponse::SavedShows {
        offset: 0,
        result: Ok(ApiPage {
            items: vec![SavedShow {
                show: Show {
                    id: "s0".into(),
                    uri: "spotify:show:s0".into(),
                    ..Show::default()
                },
                ..SavedShow::default()
            }],
            total: 1,
            limit: 50,
            offset: 0,
            next: None,
        }),
    });
    assert_eq!(app.backend.take_home_episode_requests().len(), 1);
    let answered = app.library.shows.items[0].show.clone();
    app.handle_api(ApiResponse::HomeEpisodes {
        generation: app.home.generation,
        result: Ok(vec![(answered, Vec::new())]),
    });
    // Home's own ten-minute refresh leaves fresh episodes alone.
    app.home.loaded_at = Some(Instant::now() - Duration::from_secs(601));
    app.load_home(false);
    assert!(app.backend.take_home_episode_requests().is_empty());
    // Refresh reads them again.
    app.load_home(true);
    assert_eq!(app.backend.take_home_episode_requests().len(), 1);
    app.backend.shutdown();
    let _ = std::fs::remove_dir_all(app.dirs.config.parent().unwrap());
}

/// A failed refresh retains visible cards and stale responses cannot replace them.
#[test]
fn made_for_you_keeps_the_last_shelf_on_error_and_ignores_old_answers() {
    let mut app = headless_app();
    app.home.made_for_you_generation = 4;
    let playlist = crate::api::models::Playlist {
        id: "1234567890123456789012".into(),
        name: "Your current mix".into(),
        ..Default::default()
    };
    let mix = crate::api::models::Playlist {
        id: "2234567890123456789012".into(),
        name: "Synthpop Mix".into(),
        ..Default::default()
    };
    app.handle_api(ApiResponse::MadeForYou {
        personalized: true,
        generation: 4,
        result: Ok(vec![playlist.clone()]),
        top_mixes: Ok(vec![mix.clone()]),
        home: Ok(Vec::new()),
    });
    assert_eq!(
        app.home.made_for_you.get().unwrap(),
        &vec![playlist.clone()]
    );
    app.handle_api(ApiResponse::MadeForYou {
        personalized: true,
        generation: 4,
        result: Err(crate::api::ApiError::RateLimited),
        top_mixes: Err(crate::api::ApiError::RateLimited),
        home: Ok(Vec::new()),
    });
    assert_eq!(app.home.made_for_you.get().unwrap(), &vec![playlist]);
    assert_eq!(app.home.top_mixes.get().unwrap(), &vec![mix.clone()]);
    app.handle_api(ApiResponse::MadeForYou {
        personalized: true,
        generation: 3,
        result: Ok(vec![]),
        top_mixes: Ok(vec![]),
        home: Ok(Vec::new()),
    });
    assert_eq!(app.home.made_for_you.get().unwrap().len(), 1);
    assert_eq!(app.home.top_mixes.get().unwrap(), &vec![mix]);
}

/// #907: New releases joins the Home refresh, keeps its cards when a
/// refresh is turned away, and ignores an answer to an older request.
#[test]
fn new_releases_join_the_home_refresh_and_keep_their_cards() {
    let mut app = headless_app();
    app.load_home(false);
    assert!(app.home.new_releases.is_loading());
    assert!(app.home.new_releases_loading);
    let first = app.home.new_releases_generation;
    app.handle_api(ApiResponse::NewReleases {
        generation: first,
        result: Ok(vec![release("newest"), release("older")]),
    });
    assert_eq!(app.home.new_releases.get().map(Vec::len), Some(2));
    assert!(!app.home.new_releases_loading);

    app.load_home(true);
    assert!(!app.home.new_releases.is_loading(), "the cards stay up");
    app.handle_api(ApiResponse::NewReleases {
        generation: first,
        result: Ok(Vec::new()),
    });
    app.handle_api(ApiResponse::NewReleases {
        generation: app.home.new_releases_generation,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert_eq!(app.home.new_releases.get().map(Vec::len), Some(2));
    assert!(app.home.refresh_failed);
    assert_eq!(
        app.known_album("newest").map(|album| album.name.as_str()),
        Some("newest")
    );
}

/// #907: the page reads the songs of the releases on the shelf, once,
/// and again when the shelf brings other releases.
#[test]
fn the_new_releases_page_reads_the_songs_of_the_shelf() {
    let mut app = headless_app();
    app.home.new_releases = Loadable::Loaded(vec![release("a"), release("b")]);
    app.load_new_release_page(false);
    assert!(app.home.new_release_tracks.is_loading());
    assert_eq!(
        app.home.new_release_tracks_for,
        ["spotify:album:a", "spotify:album:b"]
    );
    let generation = app.home.new_release_tracks_generation;
    app.load_new_release_page(false);
    assert_eq!(app.home.new_release_tracks_generation, generation);
    app.handle_api(ApiResponse::NewReleaseTracks {
        generation,
        result: Ok(vec![Track {
            uri: "spotify:track:a1".into(),
            ..Default::default()
        }]),
    });
    assert_eq!(app.home.new_release_tracks.get().map(Vec::len), Some(1));

    app.home.new_releases = Loadable::Loaded(vec![release("c")]);
    app.load_new_release_page(false);
    assert_eq!(app.home.new_release_tracks_generation, generation + 1);
    assert_eq!(
        app.home.new_release_tracks.get().map(Vec::len),
        Some(1),
        "the songs on screen stay until the new ones arrive"
    );
}

/// #779: hiding a song in one of Spotify's playlists greys it out at
/// once, and a refusal brings it back.
#[test]
fn hiding_a_song_shows_at_once_and_a_refusal_undoes_it() {
    let mut app = headless_app();
    let dw = "spotify:playlist:37i9dQZEVXcJZyENOWUFo7";
    app.apply(
        Action::SetHiddenInPlaylist {
            playlist_uri: dw.into(),
            track_uri: "spotify:track:t".into(),
            hidden: true,
        },
        &egui::Context::default(),
    );
    assert!(app.hidden_in(dw, "spotify:track:t"));
    let revision = app.hidden_songs_revision;
    app.handle_api(ApiResponse::HiddenInPlaylistSet {
        playlist_uri: dw.into(),
        track_uri: "spotify:track:t".into(),
        hidden: true,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert!(!app.hidden_in(dw, "spotify:track:t"));
    assert!(app.hidden_songs_revision > revision);
}

/// #779: the session's hidden songs replace what was known, and an
/// answer to an older read is ignored.
#[test]
fn hidden_songs_come_from_the_latest_read() {
    let mut app = headless_app();
    app.local_ready = true;
    app.load_hidden_songs();
    let generation = app.hidden_songs_generation;
    app.load_hidden_songs();
    assert_eq!(app.hidden_songs_generation, generation, "read once");
    app.handle_api(ApiResponse::HiddenSongs {
        generation,
        result: Ok(vec![
            ("spotify:playlist:dw".into(), "spotify:track:a".into()),
            ("spotify:playlist:dw".into(), "spotify:track:b".into()),
        ]),
    });
    assert!(app.hidden_in("spotify:playlist:dw", "spotify:track:b"));
    app.handle_api(ApiResponse::HiddenSongs {
        generation: generation - 1,
        result: Ok(Vec::new()),
    });
    assert!(app.hidden_in("spotify:playlist:dw", "spotify:track:a"));
}

/// #779: Spotify offers hiding on its own playlists only, and only the
/// playback session can do it.
#[test]
fn only_spotify_playlists_offer_hiding() {
    let mut app = headless_app();
    let spotify = Playlist {
        id: "dw".into(),
        uri: "spotify:playlist:dw".into(),
        owner: crate::api::models::Owner {
            id: Some("spotify".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let mine = Playlist {
        id: "mine".into(),
        uri: "spotify:playlist:mine".into(),
        owner: crate::api::models::Owner {
            id: Some("someone".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    app.home.made_for_you = Loadable::Loaded(vec![spotify, mine]);
    app.local_ready = false;
    assert!(!app.can_hide_in("spotify:playlist:dw"));
    app.local_ready = true;
    assert!(app.can_hide_in("spotify:playlist:dw"));
    assert!(!app.can_hide_in("spotify:playlist:mine"));
    assert!(!app.can_hide_in("spotify:album:dw"));
}

/// Without a session read, Your top mixes has nothing to show and no
/// fallback, so the shelf stays hidden while Made for you falls back.
#[test]
fn top_mixes_stay_hidden_until_the_session_reads_them() {
    let mut app = headless_app();
    app.load_home(false);
    assert_eq!(app.home.top_mixes, Loadable::NotLoaded);
    app.handle_api(ApiResponse::MadeForYou {
        generation: app.home.made_for_you_generation,
        personalized: false,
        result: Ok(vec![Playlist {
            id: "fallback".into(),
            ..Default::default()
        }]),
        top_mixes: Err(crate::api::ApiError::RateLimited),
        home: Ok(Vec::new()),
    });
    assert!(app.home.made_for_you.get().is_some());
    assert!(app.home.top_mixes.get().is_none());
    assert!(!app.home.top_mixes.is_loading());
}

/// Playback readiness upgrades fallback cards without blanking or double-counting the shelf.
#[test]
fn playback_ready_replaces_fallback_cards_and_ignores_late_fallbacks() {
    for fallback_finished in [false, true] {
        let mut app = headless_app();
        app.local_ready = false;
        app.load_home(false);
        let old = app.home.made_for_you_generation;
        let fallback = vec![Playlist {
            id: "fallback".into(),
            ..Default::default()
        }];
        if fallback_finished {
            app.handle_api(ApiResponse::MadeForYou {
                generation: old,
                personalized: false,
                result: Ok(fallback.clone()),
                top_mixes: Err(crate::api::ApiError::RateLimited),
                home: Ok(Vec::new()),
            });
        } else {
            app.restore_home(HomeSnapshot {
                made_for_you: Some(fallback.clone()),
                made_for_you_personalized: true,
                ..Default::default()
            });
        }
        app.handle_playback(LocalPlayback::Ready {
            device_id: "local".into(),
        });
        let current = app.home.made_for_you_generation;
        assert!(current > old);
        // Made for you and New releases each count once.
        assert_eq!(app.home.awaiting, 5);
        assert_eq!(app.home.made_for_you.get(), Some(&fallback));
        app.handle_playback(LocalPlayback::Ready {
            device_id: "local".into(),
        });
        assert_eq!(app.home.made_for_you_generation, current);
        app.handle_api(ApiResponse::MadeForYou {
            generation: current,
            personalized: true,
            result: Ok(vec![Playlist {
                id: "personalized".into(),
                ..Default::default()
            }]),
            top_mixes: Ok(Vec::new()),
            home: Ok(Vec::new()),
        });
        app.handle_api(ApiResponse::MadeForYou {
            generation: old,
            personalized: false,
            result: Ok(fallback),
            top_mixes: Err(crate::api::ApiError::RateLimited),
            home: Ok(Vec::new()),
        });
        assert_eq!(app.home.made_for_you.get().unwrap()[0].id, "personalized");
        assert!(app.home.made_for_you_personalized);
        // The three shelves and New releases are still on their way.
        assert_eq!(app.home.awaiting, 4);
    }
}

/// Personalized cache order and origin survive a restart; late disk data cannot replace a live shelf.
#[test]
fn personalized_home_cache_preserves_order_and_live_answers() {
    let mut app = listener_app();
    app.load_home(false);
    let cards = vec![
        Playlist {
            id: "second".into(),
            ..Default::default()
        },
        Playlist {
            id: "first".into(),
            ..Default::default()
        },
    ];
    let mixes = vec![Playlist {
        id: "mix".into(),
        ..Default::default()
    }];
    app.handle_api(ApiResponse::MadeForYou {
        generation: app.home.made_for_you_generation,
        personalized: true,
        result: Ok(cards.clone()),
        top_mixes: Ok(mixes.clone()),
        home: Ok(Vec::new()),
    });
    let saved = app.backend.take_home_cache_stores().pop().unwrap().data;
    assert!(saved.made_for_you_personalized);
    assert_eq!(saved.made_for_you, Some(cards.clone()));
    assert_eq!(saved.top_mixes, Some(mixes.clone()));
    let mut next = listener_app();
    next.restore_home(saved);
    assert_eq!(next.home.made_for_you.get(), Some(&cards));
    assert_eq!(next.home.top_mixes.get(), Some(&mixes));
    assert!(next.home.made_for_you_personalized);
    next.restore_home(cached_home());
    assert_eq!(next.home.made_for_you.get(), Some(&cards));
    assert_eq!(next.home.top_mixes.get(), Some(&mixes));
}

/// A Home read made before the session is up fails. It is read again as soon
/// as the session connects, whatever the audio output is doing: a computer
/// that cannot open one still gets its shelves.
#[test]
fn a_home_read_that_failed_before_the_session_is_read_again_once_it_connects() {
    let mut app = headless_app();
    app.local_ready = false;
    app.load_home(false);
    let first = app.home.made_for_you_generation;
    app.handle_api(ApiResponse::MadeForYou {
        generation: first,
        personalized: false,
        result: Err(crate::api::ApiError::RateLimited),
        top_mixes: Err(crate::api::ApiError::RateLimited),
        home: Err(crate::api::ApiError::RateLimited),
    });
    app.handle_local(LocalState {
        error: Some(crate::sink::NO_DEVICE.into()),
        ..LocalState::default()
    });
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local".into(),
    });
    assert!(app.home.made_for_you_generation > first);
    assert!(app.home.made_for_you_session_requested);
    assert!(app.home.made_for_you_loading);
}
