use super::*;
use crate::app::testing::*;

/// A playlist's local file plays when the folder holds it, keyed as the
/// player keys it, and only once the folder was read (#3).
#[test]
fn local_files_play_when_the_folder_holds_them() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let held = local_track("spotify:local:The+Artist:An+Album:A+Song:215");
    let spelled = local_track("spotify:local:The%20Artist:An%20Album:A%20Song:215");
    let missing = local_track("spotify:local:Someone:Else:Song:100");
    assert!(!app.row_playable(&held));
    let folders = vec![std::path::PathBuf::from("/music")];
    app.settings.local_folders = vec!["/music".into()];
    let uris = Arc::new(LocalFiles::from(HashMap::from([(
        local_file_key("spotify:local:The+Artist:An+Album:A+Song:215"),
        std::path::PathBuf::from("/music/A Song.mp3"),
    )])));
    // A scan of a folder since replaced is ignored.
    app.handle_backend_events(vec![Event::LocalFiles {
        folders: vec!["/elsewhere".into()],
        uris: Arc::clone(&uris),
    }]);
    assert!(app.local_files.is_none());
    app.handle_backend_events(vec![Event::LocalFiles { folders, uris }]);
    assert!(app.row_playable(&held));
    // Only the player's own lookup, empty here, can take another spelling.
    assert!(!app.row_playable(&spelled));
    assert!(!app.row_playable(&missing));
    // Spotify's own songs are untouched.
    assert!(app.row_playable(&PlayableItem::Track(Track {
        uri: "spotify:track:abc".into(),
        ..Default::default()
    })));
}

/// A local file's cover comes from the file it plays from, on its row
/// and as the playing cover, and a file read and found to hold none
/// keeps the placeholder (#1001).
#[test]
fn a_local_file_shows_the_cover_in_its_file() {
    let uri = "spotify:local:The+Artist:An+Album:A+Song:215";
    let file = std::path::PathBuf::from("/music/A Song.mp3");
    let mut app = headless_app();
    app.backend.set_offline(true);
    assert_eq!(app.item_image(&local_track(uri), 64), None);
    app.settings.local_folders = vec!["/music".into()];
    app.local_files = Some((
        vec!["/music".into()],
        Arc::new(HashMap::from([(local_file_key(uri), file.clone())]).into()),
    ));
    let url = crate::local_tags::art_url(&file);
    assert_eq!(app.item_image(&local_track(uri), 64), Some(url.clone()));
    assert_eq!(app.local_file(uri), Some(file.as_path()));
    assert_eq!(app.local_file("spotify:track:abc"), None);
    assert_eq!(app.local_art("spotify:local:Someone:Else:Song:100"), None);
    app.local_ready = true;
    app.local.playback = Playback::Playing;
    app.local.track = Some(crate::player::LocalTrack {
        uri: uri.into(),
        title: "A Song".into(),
        ..Default::default()
    });
    let now = app.now_playing().unwrap();
    assert_eq!(now.art_url.as_deref(), Some(url.as_str()));
    assert_eq!(now.art_small.as_deref(), Some(url.as_str()));
}
