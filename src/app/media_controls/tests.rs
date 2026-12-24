use super::*;
use crate::app::testing::*;

/// The media controls are handed a downloaded file, never a URL: macOS
/// loads cover art itself and dereferences a failed load without
/// checking it, so a URL that does not answer aborts the process. The
/// sync runs every frame, so the answer is remembered -- which means
/// emptying the cache has to forget it, or the path outlives the file.
#[cfg(not(target_os = "linux"))]
#[test]
fn the_media_controls_only_hear_about_artwork_that_exists() {
    // #given
    let mut app = headless_app();
    let ctx = egui::Context::default();
    let url = "https://i.scdn.co/image/abc";
    let file = app.dirs.cache.join("art").join("0badc0de");
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("the art cache");
    std::fs::write(&file, b"jpeg-ish").expect("a cached file");

    // #then nothing has been downloaded for this song yet
    assert_eq!(app.media_art_file(&ctx, url), None);
    assert!(
        !app.backend.art().prefetch(&ctx, url),
        "the miss should have started the download"
    );

    // #when the cache holds it, that file is what the controls are told
    app.media_art = Some((url.to_owned(), file.clone()));
    assert_eq!(app.media_art_file(&ctx, url), Some(file.clone()));

    // #then another song is not covered by what is remembered
    assert_eq!(
        app.media_art_file(&ctx, "https://i.scdn.co/image/def"),
        None
    );

    // #when the artwork cache is emptied, the remembered path goes too
    app.actions.push(Action::ClearArtCache);
    app.apply_actions(&ctx);
    assert_eq!(app.media_art, None, "a path into a deleted cache");

    let _ = std::fs::remove_file(&file);
}

/// MPRIS hands the desktop the artwork URL and reads no file, so the
/// controls have nothing to download for it: the full-size cover is
/// fetched on the platforms that load the image themselves.
#[cfg(target_os = "linux")]
#[test]
fn the_linux_media_controls_are_told_no_file_and_download_nothing() {
    // #given
    let mut app = headless_app();
    let ctx = egui::Context::default();
    let url = "https://i.scdn.co/image/abc";

    // #then MPRIS is left to the URL alone
    assert_eq!(app.media_art_file(&ctx, url), None);
    assert!(
        app.backend.art().prefetch(&ctx, url),
        "a download was started for artwork nothing here reads"
    );
}

#[test]
fn thumbnail_transport_tracks_optimistic_pause_and_window_recreation() {
    use crate::thumbbar::{Icon, ThumbCommand, buttons};
    let mut app = headless_app();
    app.backend.set_offline(true);
    let ctx = egui::Context::default();
    assert!(!app.thumb_state(true).has_track);
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:thumbnail".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    let state = app.thumb_state(true);
    assert!(state.has_track && state.playing && state.can_control);
    assert_eq!(buttons(&state)[1].icon, Icon::Pause);
    app.apply(ThumbCommand::PlayPause.action(&state).unwrap(), &ctx);
    assert_eq!(
        buttons(&app.thumb_state(true))[1].icon,
        Icon::Play,
        "pause updates before a backend reply"
    );
    app.window_gone();
    app.attach(&ctx);
    assert_eq!(buttons(&app.thumb_state(false))[1].icon, Icon::Play);
    assert!(!app.thumb_state(false).dark);
    app.backend.shutdown();
}
