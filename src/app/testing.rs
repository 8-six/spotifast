//! What the tests of more than one `app` module share.

use super::*;
pub(super) use crate::api::models::{
    Episode, Image, Page as ApiPage, ResumePoint, SavedEpisode, SavedTrack, SearchResults,
};
pub(super) use std::sync::Arc;

pub(super) fn availability_row(playable: Option<bool>) -> PlaylistItem {
    PlaylistItem {
        item: Some(PlayableItem::Track(Track {
            uri: "spotify:track:availability".into(),
            is_playable: playable,
            ..Default::default()
        })),
        ..Default::default()
    }
}

pub(super) fn receive_availability_rows(app: &mut App, id: &str, playable: Option<bool>) {
    app.playlist_pages
        .entry(id.into())
        .or_insert_with(|| PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: id.into(),
                snapshot_id: Some("now".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
    app.handle_api(ApiResponse::PlaylistItems {
        id: id.into(),
        offset: 0,
        generation: 0,
        result: Ok(crate::api::models::Page {
            items: vec![availability_row(playable)],
            total: 1,
            limit: 50,
            ..Default::default()
        }),
    });
}

pub(super) fn shown_availability(app: &mut App, id: &str) -> Option<bool> {
    let page = &app.playlist_pages[id];
    let generation = page.generation;
    let revision = page.items.revision;
    let rows = page
        .items
        .items
        .iter()
        .filter_map(|row| row.playable().cloned().map(|item| (item, None, None)))
        .collect();
    let rows = crate::ui::collection::cached_table_items(
        app,
        Page::Playlist(id.into()),
        generation,
        revision,
        app.user_names_revision,
        || rows,
    );
    match &rows[0].0 {
        PlayableItem::Track(track) => track.is_playable,
        _ => panic!("a track row"),
    }
}

pub(super) fn old_availability_cache(playable: bool) -> Option<PlaylistCache> {
    Some(PlaylistCache {
        snapshot: "then".into(),
        items: vec![availability_row(Some(playable))],
        total: 1,
        next_offset: None,
        appendable: false,
    })
}

/// A page of the library's playlists, `limit` 2, that says whether
/// more follow.
pub(super) fn playlist_page(
    ids: &[&str],
    offset: u32,
    total: u32,
) -> crate::api::models::Page<Playlist> {
    crate::api::models::Page {
        items: ids
            .iter()
            .map(|id| Playlist {
                id: (*id).into(),
                uri: format!("spotify:playlist:{id}"),
                ..Playlist::default()
            })
            .collect(),
        total,
        limit: 2,
        offset,
        next: (offset + (ids.len() as u32) < total).then(|| "more".to_string()),
    }
}

pub(super) fn listed_playlists(app: &App) -> Option<Vec<String>> {
    app.library.playlists.get().map(|playlists| {
        playlists
            .iter()
            .map(|playlist| playlist.id.clone())
            .collect::<Vec<_>>()
    })
}

pub(super) fn playlist_ids(ids: &[&str]) -> Option<Vec<String>> {
    Some(ids.iter().map(|id| (*id).to_string()).collect())
}

pub(super) fn listener_app() -> App {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.account_caches_generation = 7;
    app
}

pub(super) fn cached_playlists(ids: &[&str]) -> Option<Vec<Playlist>> {
    Some(playlist_page(ids, 0, ids.len() as u32).items)
}

/// A playlist page opened before the playback session is up, with the
/// requests for its rows taken off the list.
pub(super) fn playlist_opened_without_session() -> (App, u64) {
    let mut app = listener_app();
    app.local_ready = false;
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.ensure_loaded(Page::Playlist("weekly".into()));
    let generation = app.playlist_pages["weekly"].generation;
    assert_eq!(
        app.backend.take_playlist_item_requests(),
        [("weekly".into(), 0, generation)]
    );
    (app, generation)
}

pub(super) fn session_ready() -> LocalPlayback {
    LocalPlayback::Ready {
        device_id: "here".into(),
    }
}

pub(super) fn weekly_header(generation: u64, read: bool) -> ApiResponse {
    ApiResponse::Playlist {
        id: "weekly".into(),
        generation,
        result: if read {
            Ok(Playlist {
                id: "weekly".into(),
                ..Default::default()
            })
        } else {
            Err(crate::api::ApiError::Status {
                status: 404,
                message: "Not Found".into(),
            })
        },
    }
}

/// The answer for one row of a playlist of two.
pub(super) fn weekly_row(generation: u64, offset: u32, read: bool) -> ApiResponse {
    ApiResponse::PlaylistItems {
        id: "weekly".into(),
        offset,
        generation,
        result: if read {
            Ok(crate::api::models::Page {
                items: vec![cached_playlist_row(&format!("spotify:track:{offset}"))],
                total: 2,
                limit: 1,
                offset,
                next: (offset == 0).then(|| "next".into()),
            })
        } else {
            Err(crate::api::ApiError::Status {
                status: 404,
                message: "Not Found".into(),
            })
        },
    }
}

pub(super) fn played(uri: &str) -> crate::api::models::PlayHistory {
    crate::api::models::PlayHistory {
        track: song(uri),
        played_at: None,
        context: None,
    }
}

pub(super) fn song(uri: &str) -> Track {
    Track {
        id: Some(uri.into()),
        uri: uri.into(),
        ..Track::default()
    }
}

pub(super) fn cached_home() -> HomeSnapshot {
    HomeSnapshot {
        new_releases: None,
        made_for_you: None,
        made_for_you_personalized: false,
        top_mixes: cached_playlists(&["cached-mix"]),
        recently_played: Some(vec![played("spotify:track:cached-recent")]),
        top_artists: Some(vec![Artist {
            id: "cached-artist".into(),
            ..Artist::default()
        }]),
        top_tracks: Some(vec![song("spotify:track:cached-top")]),
        discover: [(
            "Discover Weekly".to_string(),
            cached_playlists(&["weekly"]).unwrap(),
        )]
        .into(),
        podcasts: vec![(
            Show {
                id: "show".into(),
                ..Show::default()
            },
            Vec::new(),
        )],
        ..Default::default()
    }
}

pub(super) fn connected_listener() -> App {
    let mut app = listener_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app
}

pub(super) fn queued_song(uri: &str) -> crate::api::models::PlayableItem {
    crate::api::models::PlayableItem::Track(crate::api::models::Track {
        uri: uri.into(),
        ..Default::default()
    })
}

pub(super) fn loaded_queue(current: &str, next: &[&str]) -> Loadable<Queue> {
    Loadable::Loaded(Queue {
        currently_playing: Some(queued_song(current)),
        queue: next.iter().map(|uri| queued_song(uri)).collect(),
    })
}

pub(super) fn queue_uris(app: &App) -> (Option<String>, Vec<String>) {
    let queue = app.queue.get().expect("the queue stays loaded");
    (
        queue
            .currently_playing
            .as_ref()
            .map(|item| item.uri().to_string()),
        queue
            .queue
            .iter()
            .map(|item| item.uri().to_string())
            .collect(),
    )
}

/// Local playback with three songs under Playing next and one context
/// row after them, for the repeated-move tests (#598).
pub(super) fn app_with_local_manual_queue() -> App {
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.local_ready = true;
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:playing".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    app.manual_queue = vec![
        "spotify:track:a".into(),
        "spotify:track:b".into(),
        "spotify:track:c".into(),
    ];
    app.queue = loaded_queue(
        "spotify:track:playing",
        &[
            "spotify:track:a",
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:ctx",
        ],
    );
    app
}

pub(super) fn picked(app: &App, page: &Page) -> Vec<usize> {
    app.picked_rows(page)
        .map(|rows| rows.iter().copied().collect())
        .unwrap_or_default()
}

/// Enter in the search field.
pub(super) fn submit_search(app: &mut App, query: &str) {
    app.search.query = query.into();
    app.actions.push(Action::Search(query.into()));
    app.apply_actions(&egui::Context::default());
}

pub(super) fn cover_dialog(request: Option<u64>) -> Dialog {
    Dialog::EditPlaylist {
        id: "pl1".into(),
        name: "Test".into(),
        description: String::new(),
        public: Some(false),
        collaborative: Some(false),
        cover: crate::playlist_cover::Draft {
            request,
            ..Default::default()
        },
    }
}

pub(super) fn test_cover() -> crate::playlist_cover::Cover {
    test_cover_color([220, 20, 40])
}

pub(super) fn test_cover_color(color: [u8; 3]) -> crate::playlist_cover::Cover {
    let pixels = image::RgbImage::from_pixel(16, 16, image::Rgb(color));
    let mut bytes = std::io::Cursor::new(Vec::new());
    pixels
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    crate::playlist_cover::prepare(bytes.get_ref()).unwrap()
}

/// A listener who finished setup, with Soloist playing on this computer.
pub(super) fn listening_on_soloist(name: &str) -> (egui::Context, App) {
    use crate::soloist::{Status, Update};
    let ctx = egui::Context::default();
    let mut app = test_app(name);
    app.backend.set_offline(true);
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.user = Some(crate::api::models::User {
        id: "listener".into(),
        product: Some("premium".into()),
        ..Default::default()
    });
    app.settings.soloist_enabled = true;
    app.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
    app.on_soloist(Update::Status(Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    }));
    app.devices = vec![Device {
        id: Some("own".into()),
        name: "owned".into(),
        ..Default::default()
    }];
    app.bind_soloist_device();
    assert_eq!(app.soloist_device_id.as_deref(), Some("own"));
    (ctx, app)
}

pub(super) fn liked_rows(uris: &[&str]) -> Vec<SavedTrack> {
    uris.iter()
        .map(|uri| SavedTrack {
            track: Track {
                uri: (*uri).into(),
                id: uri.strip_prefix("spotify:track:").map(str::to_owned),
                ..Default::default()
            },
            ..Default::default()
        })
        .collect()
}

pub(super) fn sent_play(request: &ApiRequest) -> &PlayRequest {
    match request {
        ApiRequest::Remote {
            play: Some(play), ..
        }
        | ApiRequest::ShufflePlay { play, .. } => play,
        other => panic!("not a play: {other:?}"),
    }
}

pub(super) fn liked_page(offset: u32, total: u32) -> ApiPage<SavedTrack> {
    let count = (total - offset).min(50);
    ApiPage {
        items: (offset..offset + count)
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
        limit: 50,
        offset,
        next: (offset + count < total).then(|| "next".into()),
    }
}

pub(super) fn test_app(name: &str) -> App {
    let root = std::env::temp_dir().join(format!("spotifast-{name}-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut app = App::new(
        &Waker::default(),
        AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        },
        Settings::default(),
        AppOptions {
            media_controls: false,
            restore_sign_in: false,
            tray: false,
            autostart: false,
        },
    );
    app.reveal_theme_changes = false;
    app
}

pub(super) fn local_refusal(sequence: u64) -> LocalState {
    LocalState {
        playback: Playback::Stopped,
        error: Some(crate::player::AUDIO_KEY_REFUSED.into()),
        track_sequence: sequence,
        ..LocalState::default()
    }
}

pub(super) fn local_playing(sequence: u64) -> LocalState {
    LocalState {
        playback: Playback::Playing,
        position_at: Some(Instant::now()),
        track_sequence: sequence,
        ..LocalState::default()
    }
}

pub(super) fn play(uri: &str, at: &str) -> crate::api::models::PlayHistory {
    crate::api::models::PlayHistory {
        track: crate::api::models::Track {
            uri: uri.to_string(),
            ..Default::default()
        },
        played_at: Some(at.to_string()),
        context: None,
    }
}

pub(super) fn history(
    items: Vec<crate::api::models::PlayHistory>,
    before: Option<&str>,
) -> crate::api::models::CursorPage<crate::api::models::PlayHistory> {
    crate::api::models::CursorPage {
        items,
        cursors: Some(crate::api::models::Cursors {
            before: before.map(str::to_string),
            after: None,
        }),
        ..Default::default()
    }
}

/// Changes the conditions as the power reader would.
pub(super) fn change_power(app: &App, change: impl FnOnce(&mut crate::power::Conditions)) {
    let mut conditions = app.power.conditions();
    change(&mut conditions);
    app.power.set_conditions(conditions);
}

/// Each call gets its own directory: state one test saves (a session to
/// resume, say) must not be read by the next.
pub(super) fn headless_app() -> App {
    static APPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let app_number = APPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "spotifast-headless-test-{}-{app_number}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let dirs = AppDirs {
        config: root.join("config"),
        state: root.join("state"),
        cache: root.join("cache"),
    };
    let mut app = App::new(
        &Waker::default(),
        dirs,
        Settings::default(),
        AppOptions {
            media_controls: false,
            restore_sign_in: false,
            tray: false,
            autostart: false,
        },
    );
    app.local_ready = true;
    app
}

pub(super) fn seed_playlist(app: &mut App, id: &str) {
    app.playlist_pages
        .insert(id.to_string(), PlaylistPage::default());
    app.open(Page::Playlist(id.to_string()));
    std::thread::sleep(Duration::from_millis(1));
}

pub(super) fn store_track(app: &mut App, id: &str) {
    app.track_cache.insert(
        id.to_string(),
        Track {
            id: Some(id.to_string()),
            uri: format!("spotify:track:{id}"),
            ..Track::default()
        },
    );
}

pub(super) fn web_album(uri: &str, album_type: &str, album_group: Option<&str>) -> Album {
    Album {
        id: uri.rsplit(':').next().unwrap_or_default().into(),
        uri: uri.into(),
        album_type: Some(album_type.into()),
        album_group: album_group.map(str::to_string),
        ..Album::default()
    }
}

pub(super) fn cached_playlist_row(uri: &str) -> crate::api::models::PlaylistItem {
    crate::api::models::PlaylistItem {
        item: Some(PlayableItem::Track(Track {
            uri: uri.to_string(),
            ..Default::default()
        })),
        ..Default::default()
    }
}

pub(super) fn playlist_with_rows(app: &mut App, uris: &[&str]) {
    let mut items = PagedList::default();
    items.restore_cached(
        uris.iter().map(|uri| cached_playlist_row(uri)).collect(),
        uris.len() as u32,
        None,
    );
    app.playlist_pages.insert(
        "edit".into(),
        PlaylistPage {
            items,
            playlist: Loadable::Loaded(Playlist {
                items_count: Some(TrackCount {
                    total: uris.len() as u32,
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
}

pub(super) fn local_track(uri: &str) -> PlayableItem {
    PlayableItem::Track(Track {
        uri: uri.into(),
        is_local: true,
        ..Default::default()
    })
}

pub(super) fn pl1_row() -> RowContext {
    RowContext::Context {
        uri: "spotify:playlist:pl1".into(),
        editable_playlist: None,
    }
}

pub(super) fn draw_collection_actions(
    ctx: &egui::Context,
    app: &mut App,
    uri: &str,
    events: Vec<egui::Event>,
) {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            crate::ui::collection::actions_row(
                app,
                ui,
                crate::ui::collection::Actions {
                    play_uri: Some(uri.to_owned()),
                    view: None,
                    saved: None,
                    saved_icons: (
                        crate::theme::Icon::CirclePlus,
                        crate::theme::Icon::CircleCheck,
                    ),
                    saved_tooltips: ("".into(), "".into()),
                    owned_playlist: None,
                    reload: None,
                    name: "Test",
                    save_radio: None,
                    plays_shown_rows: false,
                },
                None,
            );
        },
    );
    output.textures_delta.clear();
    app.apply_actions(ctx);
}

pub(super) fn click_collection_action(
    ctx: &egui::Context,
    app: &mut App,
    uri: &str,
    position: egui::Pos2,
) {
    let click = vec![
        egui::Event::PointerMoved(position),
        egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    draw_collection_actions(ctx, app, uri, vec![]);
    draw_collection_actions(ctx, app, uri, click);
}

pub(super) fn remote_volume_app() -> App {
    let mut app = headless_app();
    crate::demo::populate(&mut app);
    app.local_ready = false;
    app.frame_now = None;
    app.remote
        .as_mut()
        .unwrap()
        .state
        .device
        .as_mut()
        .unwrap()
        .volume_percent = Some(40);
    app
}

pub(super) fn report_remote_volume(app: &mut App, seq: u64, percent: Option<u8>) {
    let mut state = app.remote.as_ref().unwrap().state.clone();
    state.device.as_mut().unwrap().volume_percent = percent;
    app.remote_poll_seq = seq;
    app.handle_api(ApiResponse::PlaybackState {
        seq,
        result: Ok(Some(state)),
    });
}

/// A Sonos playing, as the Web API reports a device it refuses.
pub(super) fn connect_volume_app() -> App {
    let mut app = remote_volume_app();
    app.local_ready = true;
    app.selected_device = Some("remote1".into());
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.id = Some("remote1".into());
    device.is_restricted = true;
    assert_eq!(app.target(), Target::Remote(Some("remote1".into())));
    app
}

pub(super) fn answer_remote_volume(
    app: &mut App,
    request: u64,
    result: Result<(), crate::api::ApiError>,
) {
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume { request },
        result,
    });
}

pub(super) fn play_locally(app: &mut App, uri: &str) {
    app.local.connected = true;
    app.local.playback = Playback::Playing;
    app.local.track = Some(crate::player::LocalTrack {
        uri: uri.into(),
        ..Default::default()
    });
    app.on_now_playing_changed();
}

pub(super) fn release(id: &str) -> Album {
    Album {
        id: id.into(),
        uri: format!("spotify:album:{id}"),
        name: id.into(),
        ..Default::default()
    }
}

pub(super) fn cached_liked_app() -> App {
    use crate::api::models::SavedTrack;
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.auth = AuthStatus::Connected {
        username: "alice".into(),
    };
    app.liked_songs.cache_checked = true;
    app.load_generation = 1;
    app.liked_songs.start_refresh(1);
    app.liked_songs.absorb(
        0,
        crate::api::models::Page {
            items: (0..100)
                .map(|n| SavedTrack {
                    track: Track {
                        uri: format!("spotify:track:{n}"),
                        id: Some(n.to_string()),
                        name: format!("Song {n}"),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect(),
            total: 100,
            limit: 100,
            ..Default::default()
        },
        jiff::Timestamp::now().as_second(),
    );
    app.sync_liked_songs();
    app
}
