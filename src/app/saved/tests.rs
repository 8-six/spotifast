use super::*;
use crate::app::testing::*;

#[test]
fn market_specific_track_uris_share_the_liked_state() {
    let mut app = headless_app();
    let recording = |uri: &str| Track {
        uri: uri.into(),
        external_ids: crate::api::models::ExternalIds {
            isrc: Some("GBUM71029604".into()),
        },
        ..Default::default()
    };
    let saved_uri = "spotify:track:original";
    let playing_uri = "spotify:track:playable";

    app.remember_track_recording(&recording(saved_uri));
    app.set_saved_state(saved_uri.into(), true);
    app.remember_track_recording(&recording(playing_uri));

    assert_eq!(app.is_saved(playing_uri), Some(true));
    assert_eq!(app.saved_toggle_targets(playing_uri), vec![saved_uri]);
}

#[test]
fn a_recording_follows_its_uris_when_they_move_or_change() {
    let mut app = headless_app();
    let recording = |uri: &str, isrc: &str| Track {
        uri: uri.into(),
        external_ids: crate::api::models::ExternalIds {
            isrc: Some(isrc.into()),
        },
        ..Default::default()
    };
    let (first, second) = ("spotify:track:first", "spotify:track:second");
    app.remember_track_recording(&recording(first, "AAA"));
    app.remember_track_recording(&recording(second, "AAA"));
    app.set_saved_state(first.into(), true);
    assert_eq!(app.is_saved(second), Some(true));
    // The liked URI turns out to be another recording: the old one
    // keeps nothing of it.
    app.remember_track_recording(&recording(first, "BBB"));
    app.set_saved_state(first.into(), true);
    app.set_saved_state(second.into(), false);
    assert_eq!(app.is_saved(second), Some(false));
    assert_eq!(app.saved_toggle_targets(second), vec![second]);
    assert_eq!(app.recording_uris["isrc:AAA"].len(), 1);
    // A URI marked saved directly still counts for its recording.
    app.saved.insert(second.into(), true);
    app.remember_track_recording(&recording("spotify:track:third", "AAA"));
    assert_eq!(app.is_saved("spotify:track:third"), Some(true));
    app.set_saved_state(first.into(), false);
    app.remember_track_recording(&recording(first, "BBB"));
    assert_eq!(app.is_saved(first), Some(false));
    app.reset_data();
    assert!(app.recording_uris.is_empty());
}

/// The placeholder album a loading page gives is replaced once the
/// album's details are known.
#[test]
fn a_placeholder_album_is_completed() {
    use crate::api::models::Track;
    let mut app = headless_app();
    let ballad = Track {
        id: Some("ballad".into()),
        uri: "spotify:track:ballad".into(),
        ..Default::default()
    };
    app.album_pages.insert(
        "either-or".into(),
        AlbumPage {
            tracks: PagedList {
                items: vec![ballad],
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.cache_track_from_context("spotify:album:either-or", "spotify:track:ballad");
    assert!(lacks_album(&app.track_cache["ballad"]), "a placeholder");

    // Starting the song asks for its details.
    play_locally(&mut app, "spotify:track:ballad");
    assert!(app.track_requests.contains("ballad"));

    // Playing it again once the album has loaded fills the name in.
    app.album_pages.get_mut("either-or").unwrap().album = Loadable::Loaded(Album {
        id: "either-or".into(),
        name: "Either/Or".into(),
        ..Default::default()
    });
    app.cache_track_from_context("spotify:album:either-or", "spotify:track:ballad");
    let album = app.track_cache["ballad"].album.as_ref().unwrap();
    assert_eq!(album.name, "Either/Or");
    app.backend.shutdown();
}

#[test]
fn liking_and_unliking_update_rows_before_the_network_answers() {
    let mut app = cached_liked_app();
    app.set_saved("spotify:track:0".into(), false);
    assert_eq!(app.library.liked.items.len(), 99);
    assert!(
        !app.library
            .liked
            .items
            .iter()
            .any(|item| item.track.uri == "spotify:track:0")
    );
    app.set_saved("spotify:track:new".into(), true);
    assert_eq!(app.library.liked.items.len(), 100);
    assert_eq!(app.library.liked.items[0].track.uri, "spotify:track:new");
    app.handle_api(ApiResponse::SavedChanged {
        uris: vec!["spotify:track:new".into()],
        saved: true,
        result: Ok(()),
    });
    assert_eq!(
        app.library.liked.items.len(),
        100,
        "acknowledging a like does not clear the list"
    );
    assert_eq!(app.library.liked.items[0].track.uri, "spotify:track:new");
    app.handle_api(ApiResponse::Contains {
        uris: vec!["spotify:track:new".into()],
        result: Ok(vec![false]),
    });
    assert_eq!(app.is_saved("spotify:track:new"), Some(true));
}
