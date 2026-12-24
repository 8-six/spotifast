use super::*;
use crate::app::testing::*;

#[test]
fn middle_clicking_a_playlist_row_autoscrolls_only_on_windows_by_default() {
    middle_click_a_playlist_row(false);
}

/// Linux autoscrolls once the listener turns it on; macOS never does.
#[test]
fn middle_clicking_a_playlist_row_autoscrolls_on_linux_when_chosen() {
    middle_click_a_playlist_row(true);
}

/// Middle-clicks a real playlist row, moves over the queue, and checks
/// that the list scrolls exactly where autoscroll is on, and that the
/// click never plays the row.
fn middle_click_a_playlist_row(chosen: bool) {
    use egui::accesskit::Role;
    let on = crate::autoscroll::enabled(chosen);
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
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = test_app(if chosen {
        "autoscroll-playlist-row-chosen"
    } else {
        "autoscroll-playlist-row"
    });
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.settings.middle_click_autoscroll = chosen;
    app.open(Page::Playlist("pl1".into()));
    app.show_queue_panel = true;
    let playing = app.now_playing().unwrap().uri.clone();
    draw(&ctx, &mut app, 0, vec![]);
    let tree = draw(&ctx, &mut app, 1, vec![]);
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == Role::Button
                && node
                    .label()
                    .is_some_and(|label| label.starts_with("Play ") && label.contains(','))
                && node.bounds().is_some_and(|rect| {
                    rect.x0 > 250.0
                        && rect.x0 < 700.0
                        && rect.width() > 400.0
                        && rect.y0 > 60.0
                        && rect.y1 < 700.0
                })
        })
        .expect("a visible playlist row");
    let id = *id;
    let before = node.bounds().unwrap();
    let anchor = egui::pos2(before.x0 as f32 + 120.0, before.y0 as f32 + 12.0);
    draw(
        &ctx,
        &mut app,
        2,
        vec![
            egui::Event::PointerMoved(anchor),
            egui::Event::PointerButton {
                pos: anchor,
                button: egui::PointerButton::Middle,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert_eq!(
        app.autoscroll.active(),
        on,
        "only an enabled autoscroll arms the real row's scroll area"
    );
    draw(
        &ctx,
        &mut app,
        3,
        vec![egui::Event::PointerButton {
            pos: anchor,
            button: egui::PointerButton::Middle,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    for frame in 4..8 {
        draw(
            &ctx,
            &mut app,
            frame,
            // Far enough to scroll, near enough that the row stays drawn.
            vec![egui::Event::PointerMoved(egui::pos2(
                1100.0,
                anchor.y + 120.0,
            ))],
        );
    }
    let tree = draw(&ctx, &mut app, 8, vec![]);
    let after = tree
        .nodes
        .iter()
        .find(|(node_id, _)| *node_id == id)
        .expect("the same displayed occurrence")
        .1
        .bounds()
        .unwrap();
    if on {
        assert!(
            after.y0 < before.y0,
            "the playlist must scroll while the pointer is over Queue"
        );
    } else {
        assert_eq!(after.y0, before.y0, "middle-click must not move the list");
    }
    assert_eq!(app.now_playing().unwrap().uri, playing);
    assert_eq!(app.autoscroll.active(), on);
}

/// #1069: an artist's compilations have a category of their own, which
/// asks Spotify for exactly those releases.
#[test]
fn compilations_load_under_their_own_discography_category() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.artist_pages
        .insert("art".into(), crate::model::ArtistPage::default());
    app.apply(
        Action::SetDiscographyFilter {
            artist_id: "art".into(),
            filter: DiscographyFilter::Compilations,
        },
        &ctx,
    );
    let page = &app.artist_pages["art"];
    assert_eq!(page.filter, DiscographyFilter::Compilations);
    assert!(page.albums["compilation"].loading);
    assert!(DiscographyFilter::ALL.contains(&DiscographyFilter::Compilations));
}

/// Saving sends only what the dialog changed. Spotify refuses an empty
/// description, so clearing one keeps it and says why instead of
/// failing a rename saved at the same time.
/// Spotify's playlist order can't be changed by apps, so dragging a
/// playlist in it switches to the local order and says why, once.
#[test]
fn dragging_in_spotify_order_switches_to_a_local_order_and_says_why() {
    use crate::settings::{LibraryShelf, LibrarySort};
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.settings
        .library_sort
        .insert(LibraryShelf::Playlists, LibrarySort::Spotify);
    let arrange = |app: &mut App| {
        app.apply(
            Action::ArrangeLibrary {
                pinned: Vec::new(),
                playlist_order: Some(vec![
                    "spotify:playlist:b".into(),
                    "spotify:playlist:a".into(),
                ]),
            },
            &ctx,
        );
    };
    let toasts = app.toasts.len();
    arrange(&mut app);
    assert_eq!(
        app.settings.library_sort.get(&LibraryShelf::Playlists),
        Some(&LibrarySort::Local)
    );
    assert_eq!(app.toasts.len(), toasts + 1);
    assert!(app.toasts.last().unwrap().message.contains("Spotify"));

    arrange(&mut app);
    assert_eq!(
        app.toasts.len(),
        toasts + 1,
        "already local, nothing to explain"
    );
}

/// Entering fullscreen never leaves both side panels open: the
/// queue wins when it is already showing, otherwise lyrics opens.
#[test]
fn entering_fullscreen_keeps_a_single_panel() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.show_queue_panel = true;
    app.show_lyrics_panel = false;
    app.apply(Action::SetLyricsFullscreen(true), &ctx);
    assert!(app.show_queue_panel);
    assert!(
        !app.show_lyrics_panel,
        "an open queue yields the lyrics panel"
    );
    app.lyrics_fullscreen = None;
    app.show_queue_panel = false;
    app.show_lyrics_panel = false;
    app.apply(Action::SetLyricsFullscreen(true), &ctx);
    assert!(
        app.show_lyrics_panel,
        "without a queue, entering still opens lyrics"
    );
    assert!(!app.show_queue_panel);
}

/// The fullscreen drag starts from the drawn column width: with 500
/// saved, the column draws 380, and a 10-point inward drag narrows
/// it at once instead of being swallowed by the clamp.
#[test]
fn fullscreen_column_drag_starts_from_the_drawn_width() {
    use crate::ui::queue::{
        FULLSCREEN_COLUMN_MAX, FULLSCREEN_COLUMN_MIN, fullscreen_column_drag_width,
    };
    assert_eq!(fullscreen_column_drag_width(500.0, 10.0), 370.0);
    assert_eq!(
        fullscreen_column_drag_width(500.0, -10.0),
        FULLSCREEN_COLUMN_MAX
    );
    assert_eq!(fullscreen_column_drag_width(300.0, 10.0), 290.0);
    assert_eq!(
        fullscreen_column_drag_width(FULLSCREEN_COLUMN_MIN, 10.0),
        FULLSCREEN_COLUMN_MIN
    );
}

/// A started episode resumes where Spotify left it; a finished or
/// unstarted one starts over, and a place past the end stays inside it.
#[test]
fn an_episode_resumes_only_where_it_was_left_unfinished() {
    let episode = |fully_played: bool, resume_position_ms: u32| Episode {
        duration_ms: 2_400_000,
        resume_point: Some(ResumePoint {
            fully_played,
            resume_position_ms,
        }),
        ..Episode::default()
    };
    assert_eq!(episode(false, 900_000).resume_ms(), Some(900_000));
    assert_eq!(episode(true, 2_390_000).resume_ms(), None);
    assert_eq!(episode(false, 0).resume_ms(), None);
    assert_eq!(episode(false, 9_000_000).resume_ms(), Some(2_399_999));
    assert_eq!(Episode::default().resume_ms(), None);
}

/// When the queue on show disagrees with the order the engine was
/// given, a move must still move the dragged song, and the rows must
/// then show the order that will actually play (#598).
#[test]
fn moving_a_row_shows_the_order_that_will_play() {
    let mut app = app_with_local_manual_queue();
    // Spotify's answer was accepted with two queued rows swapped.
    app.queue = loaded_queue(
        "spotify:track:playing",
        &[
            "spotify:track:b",
            "spotify:track:a",
            "spotify:track:c",
            "spotify:track:ctx",
        ],
    );
    let ctx = egui::Context::default();
    // The view resolves the dragged "b" to its manual_queue index.
    app.apply(Action::MoveInQueue { from: 1, to: 3 }, &ctx);

    assert_eq!(
        app.manual_queue,
        ["spotify:track:a", "spotify:track:c", "spotify:track:b"]
    );
    assert_eq!(
        queue_uris(&app).1,
        [
            "spotify:track:a",
            "spotify:track:c",
            "spotify:track:b",
            "spotify:track:ctx",
        ],
        "the rows must match the order sent to the engine"
    );
}

#[test]
fn audio_clear_failure_releases_the_button_and_refreshes_sizes_offline() {
    let mut app = headless_app();
    app.offline = true;
    app.clearing_audio_cache = true;
    app.storage_usage.sizes = [crate::storage::Size::Bytes(100); 3];
    app.handle_backend_events(vec![Event::AudioCacheCleared(Err(
        crate::storage::ClearAudioError::Failed("fixture failure".into()),
    ))]);
    assert!(!app.clearing_audio_cache);
    assert_eq!(app.storage_usage.sizes, [crate::storage::Size::Checking; 3]);
    assert_eq!(
        app.toasts.last().unwrap().message,
        "Couldn't clear audio cache: fixture failure"
    );
}

#[test]
fn a_clear_that_left_files_says_so_and_its_refusals_are_worded_here() {
    let mut app = headless_app();
    app.handle_backend_events(vec![Event::AudioCacheCleared(Ok(
        crate::storage::AudioCleared {
            bytes: 2_000,
            skipped: 2,
        },
    ))]);
    let shown = |app: &App| app.toasts.last().unwrap().message.clone();
    assert_eq!(shown(&app), "2 unrecognized files were left in place.");
    app.handle_backend_events(vec![Event::AudioCacheCleared(Err(
        crate::storage::ClearAudioError::Reconnecting,
    ))]);
    assert_eq!(
        shown(&app),
        "Couldn't clear audio cache: Playback is reconnecting. Try again once it is ready."
    );
}

#[test]
fn reset_data_drops_table_row_caches() {
    let mut app = headless_app();
    crate::ui::collection::cached_table_items(&mut app, Page::LikedSongs, 0, 0, 0, || {
        vec![(
            PlayableItem::Track(Track {
                name: "Hold".into(),
                uri: "spotify:track:hold".into(),
                ..Track::default()
            }),
            None,
            None,
        )]
    });
    assert!(!app.table_rows.is_empty());
    app.reset_data();
    assert!(app.table_rows.is_empty());
    crate::ui::collection::cached_table_items(&mut app, Page::LikedSongs, 0, 0, 0, || {
        vec![(
            PlayableItem::Track(Track {
                name: "Fresh".into(),
                uri: "spotify:track:fresh".into(),
                ..Track::default()
            }),
            None,
            None,
        )]
    });
    let name = app.table_rows[&Page::LikedSongs].items[0].0.name();
    assert_eq!(
        name, "Fresh",
        "reused revision 0 must not keep the old rows"
    );
}
