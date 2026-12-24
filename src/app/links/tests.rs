use super::*;
use crate::app::testing::*;

/// A press on a link or a button inside a row starts autoscroll like
/// one on the row itself: none of them uses the middle button.
#[test]
fn middle_clicking_a_link_or_button_in_a_playlist_row_autoscrolls() {
    use egui::accesskit::Role;
    let on = crate::autoscroll::enabled(true);
    fn draw(
        ctx: &egui::Context,
        app: &mut App,
        time: u32,
        events: Vec<egui::Event>,
    ) -> egui::accesskit::TreeUpdate {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                time: Some(time as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        output.platform_output.accesskit_update.unwrap()
    }
    for (role, label) in [
        (Role::Link, None),
        (Role::Button, Some("Save to Liked Songs")),
        (Role::Button, Some("More")),
    ] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = test_app("autoscroll-row-controls");
        app.attach(&ctx);
        crate::demo::populate(&mut app);
        app.settings.middle_click_autoscroll = true;
        app.open(Page::Playlist("pl1".into()));
        draw(&ctx, &mut app, 0, vec![]);
        let tree = draw(&ctx, &mut app, 1, vec![]);
        let control = tree
            .nodes
            .iter()
            .filter_map(|(_, node)| Some((node, node.bounds()?)))
            .find(|(node, rect)| {
                node.role() == role
                    && label.is_none_or(|label| node.label() == Some(label))
                    && rect.x0 > 300.0
                    && rect.y0 > 300.0
                    && rect.y1 < 650.0
            })
            .map(|(_, rect)| egui::pos2(rect.x0 as f32 + 4.0, (rect.y0 + rect.y1) as f32 / 2.0))
            .unwrap_or_else(|| panic!("a visible {role:?} {label:?} in a row"));
        draw(&ctx, &mut app, 2, vec![egui::Event::PointerMoved(control)]);
        draw(
            &ctx,
            &mut app,
            3,
            vec![egui::Event::PointerButton {
                pos: control,
                button: egui::PointerButton::Middle,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(app.autoscroll.active(), on, "{role:?} {label:?}");
        app.backend.shutdown();
    }
}

/// Text that only looks like a link is still a search.
#[test]
fn words_after_a_link_are_searched_for() {
    let mut app = test_app("search-link-words");
    let query = "https://open.spotify.com/album/06fgi8E0RLEyzgh2c9IYbp is great";

    submit_search(&mut app, query);

    assert_eq!(*app.page(), Page::Search);
    assert_eq!(app.search.committed, query);
}

#[test]
fn prerelease_answers_cannot_replace_newer_links_or_manual_navigation() {
    let mut app = test_app("prerelease-stale");
    let uri = "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL";
    let data = || {
        crate::prerelease::Prerelease::decode(include_bytes!("../../testdata/prerelease.pb"), uri)
            .unwrap()
    };
    app.user = Some(crate::api::models::User::default());
    app.pending_link = Some(uri.into());
    app.prerelease_request = Some(2);
    app.receive_prerelease(uri, 1, Ok(data()));
    assert!(app.album_pages.is_empty());
    assert_eq!(app.pending_link.as_deref(), Some(uri));
    app.open(Page::Home);
    app.receive_prerelease(uri, 2, Ok(data()));
    assert!(
        app.album_pages.is_empty(),
        "manual navigation cancels the external link"
    );
    app.pending_link = Some(uri.into());
    app.prerelease_request = Some(3);
    app.receive_prerelease(uri, 3, Ok(data()));
    assert_eq!(app.page(), &Page::Album("5BYKG4MHfySZthe2W6r7n4".into()));
    assert!(app.pending_link.is_none());
    assert!(
        app.album_pages["5BYKG4MHfySZthe2W6r7n4"]
            .prerelease
            .is_some()
    );
}

#[test]
fn uncertain_presave_does_not_claim_the_library_changed_or_replay() {
    let mut app = test_app("prerelease-presave");
    let uri = "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL";
    let mut data =
        crate::prerelease::Prerelease::decode(include_bytes!("../../testdata/prerelease.pb"), uri)
            .unwrap();
    data.saved = Some(true);
    data.saving = true;
    app.album_pages.insert(
        data.album.id.clone(),
        AlbumPage {
            generation: 7,
            prerelease: Some(data),
            ..Default::default()
        },
    );
    app.receive_prerelease_saved(
        "spotify:album:5BYKG4MHfySZthe2W6r7n4",
        true,
        6,
        Err("stale".into()),
    );
    assert!(
        app.album_pages["5BYKG4MHfySZthe2W6r7n4"]
            .prerelease
            .as_ref()
            .unwrap()
            .saving
    );
    app.receive_prerelease_saved(
        "spotify:album:5BYKG4MHfySZthe2W6r7n4",
        true,
        7,
        Err("confirmation timed out".into()),
    );
    let data = app.album_pages["5BYKG4MHfySZthe2W6r7n4"]
        .prerelease
        .as_ref()
        .unwrap();
    assert_eq!(data.saved, None);
    assert!(!data.saving);
    assert_eq!(data.save_error.as_deref(), Some("confirmation timed out"));
}

#[test]
fn history_and_logout_cancel_pending_prerelease_navigation() {
    let mut app = test_app("prerelease-history");
    let uri = "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL";
    app.user = Some(crate::api::models::User::default());
    app.open(Page::Search);
    let ctx = egui::Context::default();
    for (action, generation) in [(Action::Back, 1), (Action::Forward, 2)] {
        app.pending_link = Some(uri.into());
        app.prerelease_request = Some(generation);
        app.apply(action, &ctx);
        let page = app.page().clone();
        let data = crate::prerelease::Prerelease::decode(
            include_bytes!("../../testdata/prerelease.pb"),
            uri,
        )
        .unwrap();
        app.receive_prerelease(uri, generation, Ok(data));
        assert_eq!(app.page(), &page);
        assert!(app.album_pages.is_empty());
    }
    app.pending_link = Some(uri.into());
    app.prerelease_request = Some(3);
    app.reset_data();
    let data =
        crate::prerelease::Prerelease::decode(include_bytes!("../../testdata/prerelease.pb"), uri)
            .unwrap();
    app.receive_prerelease(uri, 3, Ok(data));
    assert!(app.album_pages.is_empty());
}

#[test]
fn cold_prerelease_link_waits_for_backend_playback_restore_once() {
    let mut app = test_app("prerelease-cold-start");
    let uri = "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL";
    app.user = Some(crate::api::models::User::default());
    app.local_playback = LocalPlayback::Unavailable;
    app.pending_link = Some(uri.into());
    app.open_pending_link();
    assert_eq!(app.pending_link.as_deref(), Some(uri));
    let request = app.prerelease_request;
    assert!(request.is_some());
    app.open_pending_link();
    assert_eq!(app.prerelease_request, request);
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local".into(),
    });
    app.open_pending_link();
    assert_eq!(
        app.prerelease_request, request,
        "readiness must not duplicate the queued request"
    );
}

/// #1494: a countdown page read before the release kept greying out the
/// album's songs after it came out, until a restart. Opening the album
/// once its release instant has passed reads it again from Spotify.
#[test]
fn a_countdown_read_before_release_gives_way_to_the_released_album() {
    let mut app = test_app("prerelease-released");
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.user = Some(crate::api::models::User::default());
    let uri = "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL";
    let id = "5BYKG4MHfySZthe2W6r7n4";
    let now = jiff::Timestamp::now().as_second();
    let mut data =
        crate::prerelease::Prerelease::decode(include_bytes!("../../testdata/prerelease.pb"), uri)
            .unwrap();
    data.release_unix = Some(now + 3600);
    app.pending_link = Some(uri.into());
    app.prerelease_request = Some(1);
    app.receive_prerelease(uri, 1, Ok(data));
    app.open(Page::Album(id.into()));
    assert!(
        app.album_pages[id].prerelease.is_some(),
        "an upcoming album keeps its countdown"
    );

    // The release passes while the app keeps running.
    let data = app
        .album_pages
        .get_mut(id)
        .unwrap()
        .prerelease
        .as_mut()
        .unwrap();
    data.read_unix = Some(now - 7200);
    data.release_unix = Some(now - 60);
    app.open(Page::Albums);
    app.open(Page::Album(id.into()));
    let page = &app.album_pages[id];
    assert!(page.prerelease.is_none(), "the stale countdown is dropped");
    assert!(
        matches!(page.album, Loadable::Loading),
        "the released album is read again"
    );

    // A countdown page Spotify served after the release stays as it is.
    let mut data =
        crate::prerelease::Prerelease::decode(include_bytes!("../../testdata/prerelease.pb"), uri)
            .unwrap();
    data.release_unix = Some(now - 60);
    app.album_pages.clear();
    app.pending_link = Some(uri.into());
    app.prerelease_request = Some(2);
    app.receive_prerelease(uri, 2, Ok(data));
    app.open(Page::Albums);
    app.open(Page::Album(id.into()));
    assert!(app.album_pages[id].prerelease.is_some());
}

#[test]
fn generic_album_playback_excludes_unreleased_preview_rows() {
    let mut app = test_app("prerelease-playable-context");
    let uri = "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL";
    let mut data =
        crate::prerelease::Prerelease::decode(include_bytes!("../../testdata/prerelease.pb"), uri)
            .unwrap();
    let body = serde_json::from_str(include_str!("../../testdata/prerelease-album.json")).unwrap();
    let (tracks, _) = data.album_preview(&body).unwrap();
    data.tracks = tracks;
    let expected: Vec<_> = data
        .tracks
        .iter()
        .flatten()
        .filter(|track| track.is_playable == Some(true))
        .map(|track| track.uri.clone())
        .collect();
    app.user = Some(crate::api::models::User::default());
    app.pending_link = Some(uri.into());
    app.prerelease_request = Some(1);
    let album_uri = data.album.uri.clone();
    app.receive_prerelease(uri, 1, Ok(data));
    assert_eq!(app.context_track_uris(&album_uri), Some(expected.clone()));
    assert!(
        app.album_pages["5BYKG4MHfySZthe2W6r7n4"]
            .prerelease
            .as_ref()
            .unwrap()
            .tracks
            .len()
            > expected.len()
    );
    app.handle_api(ApiResponse::Album {
        id: "5BYKG4MHfySZthe2W6r7n4".into(),
        result: Ok(crate::api::models::Album {
            tracks: Some(crate::api::models::Page {
                items: vec![crate::api::models::Track {
                    uri: "spotify:track:unavailable".into(),
                    is_playable: Some(false),
                    ..Default::default()
                }],
                total: 1,
                ..Default::default()
            }),
            ..Default::default()
        }),
    });
    assert_eq!(
        app.context_track_uris(&album_uri),
        Some(expected),
        "a late generic header cannot restore hidden playback rows"
    );
}

/// A song played from an album page links its title to that album,
/// though the album's track list does not name each song's album.
#[test]
fn a_song_played_from_an_album_links_its_title_to_the_album() {
    use crate::api::models::Track;
    let mut app = headless_app();
    app.album_pages.insert(
        "either-or".into(),
        AlbumPage {
            album: Loadable::Loaded(Album {
                id: "either-or".into(),
                name: "Either/Or".into(),
                uri: "spotify:album:either-or".into(),
                ..Default::default()
            }),
            tracks: PagedList {
                items: vec![Track {
                    id: Some("ballad".into()),
                    uri: "spotify:track:ballad".into(),
                    name: "Ballad of Big Nothing".into(),
                    ..Default::default()
                }],
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.cache_track_from_context("spotify:album:either-or", "spotify:track:ballad");
    app.local.connected = true;
    app.local.playback = Playback::Playing;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:ballad".into(),
        title: "Ballad of Big Nothing".into(),
        album: "Either/Or".into(),
        ..Default::default()
    });

    let now = app.now_playing().expect("the song plays");
    assert_eq!(now.album_id.as_deref(), Some("either-or"));
    let cached = app.track_cache["ballad"].album.as_ref().unwrap();
    assert!(cached.tracks.is_none(), "the album's own tracks stay out");
    app.backend.shutdown();
}

/// Played before the album's details arrive, the song still links to the
/// album it was played from.
#[test]
fn a_song_played_from_a_loading_album_links_to_it() {
    use crate::api::models::Track;
    let mut app = headless_app();
    app.album_pages.insert(
        "either-or".into(),
        AlbumPage {
            tracks: PagedList {
                items: vec![Track {
                    id: Some("ballad".into()),
                    uri: "spotify:track:ballad".into(),
                    ..Default::default()
                }],
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.cache_track_from_context("spotify:album:either-or", "spotify:track:ballad");
    let album = app.track_cache["ballad"].album.as_ref().unwrap();
    assert_eq!(album.id, "either-or");
    assert_eq!(album.uri, "spotify:album:either-or");
    app.backend.shutdown();
}

/// A link from outside waits for the account and then opens its page;
/// a song's link opens the album the song is on.
#[test]
fn a_link_waits_for_the_account_and_then_opens_its_page() {
    use crate::api::models::{Album, Track};

    // #given a signed-out app handed a playlist link
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.actions
        .push(Action::OpenLink("spotify:playlist:pl1".into()));
    app.apply_actions(&ctx);

    // #then the window is asked for but the page waits
    assert_eq!(*app.page(), Page::Home);
    assert_eq!(app.pending_link.as_deref(), Some("spotify:playlist:pl1"));

    // #when the account arrives
    app.user = Some(User {
        id: "me".into(),
        ..User::default()
    });
    app.open_pending_link();

    // #then the playlist opens, once
    assert_eq!(*app.page(), Page::Playlist("pl1".into()));
    assert_eq!(app.pending_link, None);

    // #when a song whose album is known is linked
    app.track_cache.insert(
        "t1".into(),
        Track {
            id: Some("t1".into()),
            uri: "spotify:track:t1".into(),
            album: Some(Album {
                id: "al1".into(),
                ..Album::default()
            }),
            ..Track::default()
        },
    );
    app.actions
        .push(Action::OpenLink("spotify:track:t1".into()));
    app.apply_actions(&ctx);

    // #then its album's page opens, waiting to pick the song
    assert_eq!(*app.page(), Page::Album("al1".into()));
    assert_eq!(app.pending_link, None);
    assert!(
        app.linked_song(app.page())
            .is_some_and(|uris| uris.contains(&"spotify:track:t1".to_string()))
    );

    // #when a song still unknown is linked
    app.actions
        .push(Action::OpenLink("spotify:track:t2".into()));
    app.apply_actions(&ctx);

    // #then the link waits for Spotify's answer rather than guessing
    assert_eq!(*app.page(), Page::Album("al1".into()));
    assert_eq!(app.pending_link.as_deref(), Some("spotify:track:t2"));
    assert!(app.track_requests.contains("t2"));

    // #when Spotify has no such song
    app.handle_api(ApiResponse::Track {
        id: "t2".into(),
        result: Err(crate::api::client::ApiError::Status {
            status: 404,
            message: "not found".into(),
        }),
    });

    // #then the link is given up on and the user told
    assert_eq!(app.pending_link, None);
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("Cannot open"))
    );
}

/// A link to something the app has no page for is refused with a word,
/// not held forever.
#[test]
fn a_link_to_nothing_the_app_shows_says_so() {
    // #given
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.user = Some(User {
        id: "me".into(),
        ..User::default()
    });

    // #when
    app.actions
        .push(Action::OpenLink("spotify:station:track:t1".into()));
    app.apply_actions(&ctx);

    // #then
    assert_eq!(app.pending_link, None);
    assert_eq!(*app.page(), Page::Home);
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("cannot open"))
    );
}

#[test]
fn search_links_wait_for_sign_in_and_open_the_latest_query_once() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    for link in [
        "https://open.spotify.com/search/old",
        "https://open.spotify.com/search/artist%3ABj%C3%B6rk",
    ] {
        app.open_link(crate::link::parse(link).unwrap());
        app.apply_actions(&ctx);
    }
    assert_eq!(*app.page(), Page::Home);
    assert!(app.search.query.is_empty());
    assert!(app.pending_link.is_some());

    app.user = Some(User {
        id: "me".into(),
        ..User::default()
    });
    app.open_pending_link();
    app.apply_actions(&ctx);
    assert_eq!(*app.page(), Page::Search);
    assert_eq!(app.search.query, "artist:Björk");
    assert_eq!(app.search.committed, "artist:Björk");
    assert!(app.search.focus_requested);
    assert!(app.pending_link.is_none());
    assert!(app.now_playing().is_none());
    let serial = app.search.serial;
    app.open_pending_link();
    app.apply_actions(&ctx);
    assert_eq!(app.search.serial, serial);

    app.open_link(crate::link::parse("https://open.spotify.com/search").unwrap());
    app.apply_actions(&ctx);
    assert_eq!(*app.page(), Page::Search);
    assert!(app.search.query.is_empty());
    assert!(app.search.committed.is_empty());
    assert!(matches!(app.search.results, Loadable::NotLoaded));
}
