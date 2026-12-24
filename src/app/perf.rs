//! Timings for a large library: the cost of reading what is cached and of a
//! frame's layout. Ignored by default; run in release, one at a time:
//!
//! ```sh
//! cargo test --locked --release --all-features --lib app::perf -- --ignored --nocapture --test-threads=1
//! ```

use std::time::{Duration, Instant};

use super::*;
use crate::api::models::SavedTrack;
use crate::app::testing::*;

const ROWS: usize = 10_000;
const PLAYLISTS: usize = 2_000;
const ALBUMS: usize = 1_000;
const ARTISTS: usize = 500;

fn report(label: &str, mut times: Vec<Duration>) {
    times.sort();
    let median = times[times.len() / 2];
    let worst = times[times.len() - 1];
    println!(
        "PERF {label}: median {:.2} ms, worst {:.2} ms",
        median.as_secs_f64() * 1e3,
        worst.as_secs_f64() * 1e3
    );
}

fn timed<T>(label: &str, runs: usize, mut work: impl FnMut() -> T) {
    let times = (0..runs)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(work());
            start.elapsed()
        })
        .collect();
    report(label, times);
}

fn template_track(app: &App, n: usize) -> Track {
    let rows = &app.playlist_pages["pl1"].items.items;
    let Some(PlayableItem::Track(track)) = &rows[n % rows.len()].item else {
        return Track::default();
    };
    let mut track = track.clone();
    track.uri = format!("spotify:track:liked{n}");
    track
}

/// The demo library grown to a large account's size.
fn large_app() -> App {
    let mut app = test_app("perf");
    crate::demo::populate(&mut app);
    let Loadable::Loaded(playlists) = &mut app.library.playlists else {
        panic!("the demo loads a library");
    };
    let template = playlists.clone();
    for n in playlists.len()..PLAYLISTS {
        let mut playlist = template[n % template.len()].clone();
        playlist.id = format!("perf{n}");
        playlist.uri = format!("spotify:playlist:perf{n}");
        playlist.name = format!("{} {n}", playlist.name);
        playlists.push(playlist);
    }
    let template = app.library.albums.items.clone();
    for n in template.len()..ALBUMS {
        let mut saved = template[n % template.len()].clone();
        saved.album.id = format!("perf{n}");
        saved.album.uri = format!("spotify:album:perf{n}");
        saved.album.name = format!("{} {n}", saved.album.name);
        app.library.albums.items.push(saved);
    }
    let template = app.library.artists.items.clone();
    for n in template.len()..ARTISTS {
        let mut artist = template[n % template.len()].clone();
        artist.id = format!("perf{n}");
        artist.uri = format!("spotify:artist:perf{n}");
        artist.name = format!("{} {n}", artist.name);
        app.library.artists.items.push(artist);
    }
    let page = app
        .playlist_pages
        .get_mut("pl1")
        .expect("the demo playlist");
    let template = page.items.items.clone();
    for n in page.items.items.len()..ROWS {
        let mut item = template[n % template.len()].clone();
        if let Some(PlayableItem::Track(track)) = item.item.as_mut() {
            track.uri = format!("spotify:track:perf{n}");
        }
        page.items.items.push(item);
    }
    page.items.total = Some(ROWS as u32);
    page.items.revision += 1;
    app
}

fn frames(app: &mut App, label: &str, page: Page, scroll: f32) {
    let ctx = egui::Context::default();
    app.attach(&ctx);
    app.open(page);
    let mut time = 0.0;
    let mut frame = |app: &mut App| {
        time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(time),
            events: if scroll == 0.0 {
                Vec::new()
            } else {
                vec![
                    egui::Event::PointerMoved(egui::pos2(700.0, 500.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        source: egui::MouseWheelSource::Unknown,
                        delta: egui::vec2(0.0, -scroll),
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            },
            ..Default::default()
        };
        let start = Instant::now();
        let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
        let layout = start.elapsed();
        let shapes = std::mem::take(&mut output.shapes);
        std::hint::black_box(ctx.tessellate(shapes, output.pixels_per_point));
        output.textures_delta.clear();
        (layout, start.elapsed())
    };
    for _ in 0..10 {
        frame(app);
    }
    let (layout, whole): (Vec<_>, Vec<_>) = (0..120).map(|_| frame(app)).unzip();
    report(&format!("{label} layout"), layout);
    report(&format!("{label} layout+tessellate"), whole);
}

#[test]
#[ignore = "a benchmark"]
fn frame_cost_with_a_large_library() {
    let mut app = large_app();
    frames(&mut app, "home", Page::Home, 0.0);
    app.settings.sidebar_visible = false;
    frames(&mut app, "home without the sidebar", Page::Home, 0.0);
    app.settings.sidebar_visible = true;
    frames(
        &mut app,
        "playlist still",
        Page::Playlist("pl1".into()),
        0.0,
    );
    frames(
        &mut app,
        "playlist scroll",
        Page::Playlist("pl1".into()),
        40.0,
    );
}

#[test]
#[ignore = "a benchmark"]
fn frame_cost_of_full_screen_lyrics() {
    let mut app = large_app();
    crate::demo::apply_flags(&mut app, None, Some("lyrics-fullscreen-view,lyrics-art"));
    let page = app.page().clone();
    frames(&mut app, "full-screen lyrics", page, 0.0);
}

#[tokio::test]
#[ignore = "a benchmark"]
async fn cache_reads_with_a_large_library() {
    let app = large_app();
    let root = std::env::temp_dir().join(format!("spotifast-perf-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let Loadable::Loaded(playlists) = &app.library.playlists else {
        panic!("the demo loads a library");
    };
    let library = root.join("library.json");
    crate::account_cache::write(
        &library,
        &crate::account_cache::Cache::new("listener".into(), playlists.clone()),
    )
    .await
    .unwrap();
    let rows = app.playlist_pages["pl1"].items.items.clone();
    let playlist = root.join("playlist.json");
    crate::backend::write_playlist_cache_for_perf(&playlist, rows).unwrap();
    println!(
        "PERF sizes: library {} KB",
        std::fs::metadata(&library).unwrap().len() / 1024
    );
    let mut times = Vec::new();
    for _ in 0..15 {
        let start = Instant::now();
        std::hint::black_box(
            crate::account_cache::read::<Vec<Playlist>>(&library, "listener").await,
        );
        times.push(start.elapsed());
    }
    report(&format!("read library of {PLAYLISTS} playlists"), times);
    timed(&format!("read playlist cache of {ROWS} rows"), 15, || {
        crate::backend::read_playlist_cache_for_perf(&playlist).unwrap()
    });
    let mut liked = crate::liked::LikedSongs::default();
    liked.absorb(
        0,
        crate::api::models::Page {
            items: (0..ROWS)
                .map(|n| SavedTrack {
                    track: template_track(&app, n),
                    ..SavedTrack::default()
                })
                .collect(),
            total: ROWS as u32,
            limit: ROWS as u32,
            offset: 0,
            next: None,
        },
        jiff::Timestamp::now().as_second(),
    );
    let cache = liked
        .checkpoint("listener".into(), true)
        .expect("something to store");
    let path = root.join("liked.json");
    crate::liked::write(&path, &cache).await.unwrap();
    let mut times = Vec::new();
    for _ in 0..15 {
        let start = Instant::now();
        std::hint::black_box(crate::liked::read(&path, "listener").await);
        times.push(start.elapsed());
    }
    report(&format!("read Liked Songs cache of {ROWS} songs"), times);
    let _ = std::fs::remove_dir_all(root);
}
