use super::*;
use crate::app::testing::*;

/// A Blend's header carries each member's name and picture, so the
/// Added by column names them at once instead of reading their
/// profiles.
#[test]
fn a_blend_header_names_its_members_without_lookups() {
    use crate::api::models::BlendMember;

    let mut app = headless_app();
    app.backend.set_offline(true);
    app.handle_backend_events(vec![Event::UserNameFailed { id: "dave".into() }]);
    assert!(app.user_name_failures.contains_key("dave"));
    app.handle_backend_events(vec![Event::PlaylistHeader(Box::new(Playlist {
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
            BlendMember {
                id: "carol".into(),
                name: None,
                image: Some("https://i.scdn.co/image/c".into()),
            },
            BlendMember {
                id: "dave".into(),
                name: Some("Dave".into()),
                image: None,
            },
            BlendMember {
                id: "erin".into(),
                name: Some(String::new()),
                image: None,
            },
        ],
        ..Playlist::default()
    }))]);
    assert_eq!(
        app.user_names.get("alice"),
        Some(&Some("Alice".to_string()))
    );
    assert_eq!(
        app.user_images.get("alice").and_then(Option::as_deref),
        Some("https://i.scdn.co/image/a")
    );
    assert_eq!(app.user_names.get("bob"), Some(&Some("Bob".to_string())));
    assert!(
        !app.user_images.contains_key("bob"),
        "no picture is not a picture that found nothing"
    );
    assert!(
        !app.user_names.contains_key("carol"),
        "an image alone does not name anyone"
    );
    assert_eq!(
        app.user_images.get("carol").and_then(Option::as_deref),
        Some("https://i.scdn.co/image/c")
    );
    assert!(
        !app.user_names.contains_key("erin"),
        "an empty name does not name anyone"
    );
    assert!(
        !app.user_name_failures.contains_key("dave"),
        "a supplied name ends the failed lookup"
    );
    let revision = app.user_names_revision;
    app.request_user_names(vec!["alice".into(), "bob".into(), "carol".into()]);
    assert_eq!(
        app.user_names_revision, revision,
        "known members are not looked up again"
    );
    assert_eq!(
        app.user_names.get("carol"),
        Some(&None),
        "a member with no name is still looked up"
    );
}

/// Opening a playlist asks about its owner once, so the profile view's
/// picture can stand beside the name; a header without an owner asks
/// about nobody, and the answers land as a name and a picture.
#[test]
fn a_playlist_page_asks_about_its_owner() {
    use crate::api::models::Owner;
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "pl1".into(),
        PlaylistPage {
            generation: 1,
            ..Default::default()
        },
    );
    let header = |owner: Option<&str>| ApiResponse::Playlist {
        id: "pl1".into(),
        generation: 1,
        result: Ok(Playlist {
            id: "pl1".into(),
            owner: Owner {
                id: owner.map(str::to_string),
                ..Default::default()
            },
            ..Playlist::default()
        }),
    };
    app.handle_api(header(Some("alice")));
    assert!(
        app.user_names.contains_key("alice"),
        "the owner was asked about"
    );
    app.handle_api(header(None));
    assert!(
        !app.user_names.contains_key(""),
        "nobody to ask without an owner"
    );
    app.set_user_name("alice".into(), Some("Alice".into()));
    app.set_user_image("alice".into(), Some("https://i.scdn.co/image/a".into()));
    assert_eq!(
        app.user_names.get("alice").and_then(Option::as_deref),
        Some("Alice")
    );
    assert_eq!(
        app.user_images.get("alice").and_then(Option::as_deref),
        Some("https://i.scdn.co/image/a")
    );
}

/// Two lookups of one adder can overlap; the one that found nothing
/// must not turn a shown name back into the bare id.
#[test]
fn a_failed_name_lookup_keeps_the_name_already_found() {
    let mut app = test_app("adder-name-race");
    app.request_user_names(vec!["kasia-id".into()]);
    app.set_user_name("kasia-id".into(), Some("Kasia".into()));
    let revision = app.user_names_revision;
    app.set_user_name("kasia-id".into(), None);
    assert_eq!(
        app.user_names.get("kasia-id"),
        Some(&Some("Kasia".to_string()))
    );
    assert_eq!(app.user_names_revision, revision, "nothing to redraw");
    // A renamed account still shows its new name.
    app.set_user_name("kasia-id".into(), Some("Kasia M.".into()));
    assert_eq!(
        app.user_names.get("kasia-id"),
        Some(&Some("Kasia M.".to_string()))
    );
    // An id nobody could name stays unnamed, to be shown as the id.
    app.set_user_name("nobody".into(), None);
    assert_eq!(app.user_names.get("nobody"), Some(&None));
    app.backend.shutdown();
}

/// A lookup Spotify did not answer is not the end: the id is asked
/// again after a wait that doubles, five asks in all, and a name that
/// arrives at last is shown.
#[test]
fn a_name_lookup_with_no_answer_is_asked_again_with_growing_waits() {
    let mut app = test_app("adder-name-retry");
    app.local_ready = true;
    app.network_reachable = true;
    let id = "kasia-id";
    let failures = |app: &App| app.user_name_failures.get(id).map(|(asked, _)| *asked);
    let fail =
        |app: &mut App| app.handle_backend_events(vec![Event::UserNameFailed { id: id.into() }]);

    app.request_user_names(vec![id.into()]);
    let revision = app.user_names_revision;
    fail(&mut app);
    assert_eq!(failures(&app), Some(1));
    assert_eq!(app.user_names.get(id), Some(&None), "the id stays shown");
    assert_eq!(app.user_names_revision, revision, "nothing to redraw");

    let minute = USER_NAME_RETRY;
    let failed_ago = |app: &mut App, ago: Duration| {
        let now = Instant::now();
        app.user_name_failures.get_mut(id).unwrap().1 = now - ago;
        now
    };
    for (asked, wait) in [
        (1, minute),
        (2, minute * 2),
        (3, minute * 4),
        (4, minute * 8),
    ] {
        let now = failed_ago(&mut app, wait - Duration::from_secs(1));
        let next = app.retry_user_names_when_due(now);
        assert_eq!(failures(&app), Some(asked), "{wait:?} is not up yet");
        assert!(next.is_some_and(|at| at > now));
        let now = failed_ago(&mut app, wait);
        app.retry_user_names_when_due(now);
        assert_eq!(failures(&app), Some(asked + 1), "asked after {wait:?}");
        fail(&mut app);
    }
    // The fifth failure is final: nothing more is asked or scheduled.
    assert_eq!(failures(&app), Some(USER_NAME_TRIES));
    let now = failed_ago(&mut app, minute * 100);
    assert_eq!(app.retry_user_names_when_due(now), None);
    assert_eq!(failures(&app), Some(USER_NAME_TRIES));

    // An answer, whenever it comes, shows the name and ends the tries.
    app.handle_backend_events(vec![Event::UserName {
        id: id.into(),
        name: Some("Kasia".into()),
        image: None,
    }]);
    assert_eq!(failures(&app), None);
    assert_eq!(app.user_names.get(id), Some(&Some("Kasia".to_string())));
    app.backend.shutdown();
}

/// The avatar a lookup found is kept like the name: a later lookup of
/// the same id that found nothing must not take the picture away, and
/// a new picture replaces an old one.
#[test]
fn an_avatar_lookup_keeps_the_picture_already_found() {
    let mut app = test_app("adder-avatar-race");
    app.set_user_image("kasia-id".into(), Some("https://i.scdn.co/image/a".into()));
    app.set_user_image("kasia-id".into(), None);
    assert_eq!(
        app.user_images.get("kasia-id").and_then(Option::as_deref),
        Some("https://i.scdn.co/image/a")
    );
    // A renamed account's new picture shows instead.
    app.set_user_image("kasia-id".into(), Some("https://i.scdn.co/image/b".into()));
    assert_eq!(
        app.user_images.get("kasia-id").and_then(Option::as_deref),
        Some("https://i.scdn.co/image/b")
    );
    // An id with no picture stays without one.
    app.set_user_image("nobody".into(), None);
    assert_eq!(app.user_images.get("nobody"), Some(&None));
    app.backend.shutdown();
}

#[test]
fn known_shows_include_saved_and_search_episodes() {
    let mut app = test_app("known-episode-shows");
    let show = |id: &str| Show {
        id: id.to_string(),
        ..Default::default()
    };
    app.library.episodes.items.push(SavedEpisode {
        episode: Episode {
            show: Some(show("saved-show")),
            ..Default::default()
        },
        ..Default::default()
    });
    app.search.results = Loadable::Loaded(SearchResults {
        episodes: Some(ApiPage {
            items: vec![Episode {
                show: Some(show("search-show")),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });

    assert_eq!(app.known_show("saved-show").unwrap().id, "saved-show");
    assert_eq!(app.known_show("search-show").unwrap().id, "search-show");
    app.backend.shutdown();
}

#[test]
fn precise_ep_confirmation_preserves_fallback_and_web_kind_precedence() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let ep = web_album("spotify:album:ep", "single", Some("single"));
    let failed = web_album("spotify:album:failed", "single", Some("single"));
    let timed_out = web_album("spotify:album:timeout", "single", Some("single"));
    let regular = web_album("spotify:album:regular", "single", Some("single"));

    app.request_album_types([&ep, &failed, &timed_out, &regular]);
    let _ = app.backend.take_album_type_requests();
    app.handle_backend_events(vec![
        Event::AlbumType {
            uri: ep.uri.clone(),
            result: Ok(true),
        },
        Event::AlbumType {
            uri: failed.uri.clone(),
            result: Err("unavailable".into()),
        },
        Event::AlbumType {
            uri: timed_out.uri.clone(),
            result: Err("album metadata timed out".into()),
        },
        Event::AlbumType {
            uri: regular.uri.clone(),
            result: Ok(false),
        },
    ]);

    assert_eq!(app.album_kind_label(&ep), "EP");
    assert_eq!(app.album_kind_label(&failed), "Single");
    assert_eq!(app.album_kind_label(&timed_out), "Single");
    assert_eq!(app.album_kind_label(&regular), "Single");
    let appears_on = web_album(&ep.uri, "single", Some("appears_on"));
    let compilation = web_album(&ep.uri, "single", Some("compilation"));
    let album = web_album(&ep.uri, "single", Some("album"));
    assert_eq!(app.album_kind_label(&appears_on), "Appears On");
    assert_eq!(app.album_kind_label(&compilation), "Compilation");
    assert_eq!(app.album_kind_label(&album), "Album");

    app.request_album_types([&failed, &timed_out]);
    assert!(
        app.backend.take_album_type_requests().is_empty(),
        "failed lookups are terminal for this session"
    );

    app.handle_auth(AuthStatus::SignedOut);
    assert_eq!(app.album_kind_label(&ep), "Single");
    app.handle_auth(AuthStatus::Connected {
        username: "next-session".into(),
    });
    app.request_album_types([&ep]);
    assert_eq!(app.backend.take_album_type_requests(), vec![vec![ep.uri]]);
}

/// Play counts are asked for once, shown once they arrive, and a read
/// that failed is not asked again on every frame.
#[test]
fn play_counts_are_asked_once_and_shown_once_answered() {
    let mut app = headless_app();
    let album = "spotify:album:a";
    app.network_reachable = true;
    app.local_ready = false;
    app.apply(
        Action::RequestPlayCounts(album.into()),
        &egui::Context::default(),
    );
    assert_eq!(app.play_count_reads.get(album), None);

    app.local_ready = true;
    app.apply(
        Action::RequestPlayCounts(album.into()),
        &egui::Context::default(),
    );
    assert_eq!(app.play_count_reads.get(album), Some(&PlayCountRead::Asked));
    assert!(!app.has_play_counts(album));

    app.receive_play_counts(album.into(), 0, Err("unavailable".into()));
    app.apply(
        Action::RequestPlayCounts(album.into()),
        &egui::Context::default(),
    );
    assert!(matches!(
        app.play_count_reads.get(album),
        Some(PlayCountRead::Failed(_))
    ));
    assert!(!app.has_play_counts(album));

    app.receive_play_counts(
        album.into(),
        0,
        Ok(crate::session_reads::PageMetadata {
            play_counts: HashMap::from([("spotify:track:t".to_string(), 5)]),
            ..Default::default()
        }),
    );
    assert!(app.has_play_counts(album));
    assert_eq!(app.play_counts.get("spotify:track:t"), Some(&5));

    // An answer with no counts shows no column.
    app.receive_play_counts("spotify:artist:b".into(), 0, Ok(Default::default()));
    assert!(!app.has_play_counts("spotify:artist:b"));

    // Monthly listeners alone are shown, but the songs' counts are still
    // missing and asked for again.
    let artist = "spotify:artist:c";
    let listeners = crate::session_reads::PageMetadata {
        play_counts: HashMap::from([(artist.to_string(), 9)]),
        ..Default::default()
    };
    app.receive_play_counts(artist.into(), 0, Ok(listeners));
    assert_eq!(app.play_counts.get(artist), Some(&9));
    assert!(!app.has_play_counts(artist));
    assert!(matches!(
        app.play_count_reads.get(artist),
        Some(PlayCountRead::Failed(_))
    ));
}

/// The Web API's album answer never says a song cannot play, so the
/// album's play-count read greys it out, whichever arrives first, and
/// its count stays.
#[test]
fn album_songs_spotify_cannot_play_are_greyed_out() {
    let songs = || crate::api::models::Page {
        items: ["spotify:track:a", "spotify:track:b"]
            .map(|uri| Track {
                uri: uri.into(),
                ..Default::default()
            })
            .to_vec(),
        total: 2,
        offset: 0,
        limit: 50,
        next: None,
    };
    let data = || crate::session_reads::PageMetadata {
        play_counts: HashMap::from([
            ("spotify:track:a".to_string(), 0),
            ("spotify:track:b".to_string(), 9),
        ]),
        unplayable: HashSet::from(["spotify:track:a".to_string()]),
        ..Default::default()
    };
    let receive_songs = |app: &mut App| {
        app.album_pages.entry("one".into()).or_default();
        app.handle_api(ApiResponse::AlbumTracks {
            id: "one".into(),
            offset: 0,
            generation: 0,
            result: Ok(songs()),
        });
    };
    let playable = |app: &App| {
        app.album_pages["one"]
            .tracks
            .items
            .iter()
            .map(|track| track.is_playable)
            .collect::<Vec<_>>()
    };

    let mut app = headless_app();
    receive_songs(&mut app);
    let revision = app.album_pages["one"].tracks.revision;
    app.receive_play_counts("spotify:album:one".into(), 0, Ok(data()));
    assert_eq!(playable(&app), [Some(false), None]);
    assert_ne!(app.album_pages["one"].tracks.revision, revision);
    assert_eq!(app.play_counts.get("spotify:track:a"), Some(&0));

    let mut app = headless_app();
    app.receive_play_counts("spotify:album:one".into(), 0, Ok(data()));
    receive_songs(&mut app);
    assert_eq!(playable(&app), [Some(false), None]);

    // Refresh reloads the songs with the album, and the play counts
    // are not asked again.
    app.album_pages.insert("one".into(), AlbumPage::default());
    app.handle_api(ApiResponse::Album {
        id: "one".into(),
        result: Ok(Album {
            tracks: Some(songs()),
            ..Default::default()
        }),
    });
    assert_eq!(playable(&app), [Some(false), None]);

    // Another account's answer does not grey this one's songs.
    app.reset_data();
    receive_songs(&mut app);
    assert_eq!(playable(&app), [None, None]);

    // Songs of a countdown page play once the album is out.
    let mut app = headless_app();
    let upcoming = crate::prerelease::Prerelease::decode(
        include_bytes!("../../testdata/prerelease.pb"),
        "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL",
    )
    .unwrap();
    app.album_pages.insert(
        "one".into(),
        AlbumPage {
            prerelease: Some(upcoming),
            ..Default::default()
        },
    );
    app.receive_play_counts("spotify:album:one".into(), 0, Ok(data()));
    app.album_pages.remove("one");
    receive_songs(&mut app);
    assert_eq!(playable(&app), [None, None]);
}

#[test]
fn an_album_without_counts_is_asked_again() {
    let mut app = headless_app();
    app.local_ready = true;
    app.network_reachable = true;
    let album = "spotify:album:a";
    app.receive_play_counts(album.into(), 0, Ok(Default::default()));
    assert!(matches!(
        app.play_count_reads[album],
        PlayCountRead::Failed(_)
    ));
    app.play_count_reads.insert(
        album.into(),
        PlayCountRead::Failed(Instant::now() - PLAY_COUNT_RETRY),
    );
    app.request_play_counts(album);
    assert_eq!(app.play_count_reads[album], PlayCountRead::Asked);
}

/// Both empty and populated artist overviews expire without request storms;
/// existing counts and countdowns stay visible during a failed refresh.
#[test]
fn artist_metadata_revalidates_after_a_bounded_interval() {
    for has_counts in [false, true] {
        let mut app = headless_app();
        let uri = "spotify:artist:test";
        app.local_ready = true;
        app.network_reachable = true;
        let data = || crate::session_reads::PageMetadata {
            play_counts: if has_counts {
                HashMap::from([("spotify:track:t".to_string(), 5)])
            } else {
                HashMap::new()
            },
            ..Default::default()
        };
        app.receive_play_counts(uri.into(), 0, Ok(data()));
        let completed = app.play_count_reads[uri];
        app.request_play_counts(uri);
        assert_eq!(app.play_count_reads[uri], completed);
        app.artist_metadata_reads.get_mut(uri).unwrap().received_at =
            Instant::now() - ARTIST_METADATA_REFRESH;
        app.network_reachable = false;
        app.request_play_counts(uri);
        assert_eq!(app.play_count_reads[uri], completed);
        app.network_reachable = true;
        app.request_play_counts(uri);
        assert_eq!(app.play_count_reads[uri], PlayCountRead::Asked);
        assert_eq!(app.has_play_counts(uri), has_counts);
        app.request_play_counts(uri);
        assert_eq!(app.play_count_reads[uri], PlayCountRead::Asked);
        app.receive_play_counts(uri.into(), 0, Err("offline".into()));
        app.request_play_counts(uri);
        assert!(matches!(
            app.play_count_reads[uri],
            PlayCountRead::Failed(_)
        ));
        assert_eq!(app.has_play_counts(uri), has_counts);
        app.play_count_reads.insert(
            uri.into(),
            PlayCountRead::Failed(Instant::now() - PLAY_COUNT_RETRY),
        );
        app.request_play_counts(uri);
        assert_eq!(app.play_count_reads[uri], PlayCountRead::Asked);
        let artist =
            serde_json::from_str(include_str!("../../testdata/artist-prerelease.json")).unwrap();
        let mut replacement = data();
        replacement.upcoming = crate::prerelease::UpcomingRelease::from_artist(&artist).unwrap();
        app.receive_play_counts(uri.into(), 0, Ok(replacement));
        assert_eq!(app.artist_prereleases[uri].name, "Hollowbody");
        app.request_play_counts(uri);
        assert_eq!(app.play_count_reads[uri], completed);
        app.artist_metadata_reads.get_mut(uri).unwrap().received_at =
            Instant::now() - ARTIST_METADATA_REFRESH;
        app.request_play_counts(uri);
        assert_eq!(app.play_count_reads[uri], PlayCountRead::Asked);
        assert_eq!(app.artist_prereleases[uri].name, "Hollowbody");
        let mut next = data();
        let mut upcoming = app.artist_prereleases[uri].clone();
        upcoming.name = "Next announcement".into();
        next.upcoming = Some(upcoming);
        app.receive_play_counts(uri.into(), 0, Ok(next));
        assert_eq!(app.artist_prereleases[uri].name, "Next announcement");
        app.reset_data();
        assert!(app.artist_metadata_reads.is_empty());
    }
}

#[test]
fn artist_prerelease_survives_failure_but_not_absence_or_sign_out() {
    let mut app = headless_app();
    let uri = "spotify:artist:04GCjO1r1hPelibCUq9S8H";
    let artist =
        serde_json::from_str(include_str!("../../testdata/artist-prerelease.json")).unwrap();
    let data = || crate::session_reads::PageMetadata {
        upcoming: crate::prerelease::UpcomingRelease::from_artist(&artist).unwrap(),
        ..Default::default()
    };
    app.receive_play_counts(uri.into(), 0, Ok(data()));
    assert_eq!(app.artist_prereleases[uri].name, "Hollowbody");
    assert!(
        !app.has_play_counts(uri),
        "a prerelease does not invent play counts"
    );
    assert_eq!(app.play_count_reads[uri], PlayCountRead::Empty);
    app.receive_play_counts(uri.into(), 0, Err("temporary failure".into()));
    assert!(app.artist_prereleases.contains_key(uri));
    app.receive_play_counts(uri.into(), 0, Ok(Default::default()));
    assert!(!app.artist_prereleases.contains_key(uri));
    app.receive_play_counts(uri.into(), 0, Ok(data()));
    app.reset_data();
    assert!(app.artist_prereleases.is_empty());
    assert!(app.play_count_reads.is_empty());
    app.receive_play_counts(uri.into(), 0, Ok(data()));
    assert!(
        app.artist_prereleases.is_empty(),
        "ignore the signed-out session's answer"
    );
    app.receive_play_counts(uri.into(), app.play_count_generation, Ok(data()));
    assert_eq!(app.artist_prereleases[uri].name, "Hollowbody");
}
