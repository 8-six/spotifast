use super::*;
use crate::app::testing::*;

/// A saved song radio is named after its song; any other queue is
/// named after the day.
#[test]
fn a_saved_radio_is_named_after_its_song() {
    let mut app = headless_app();
    app.track_cache.insert(
        "xyz".into(),
        crate::api::models::Track {
            id: Some("xyz".into()),
            uri: "spotify:track:xyz".into(),
            name: "Wish You Were Here".into(),
            ..Default::default()
        },
    );
    app.assumed_context = Some(AssumedContext {
        uri: "spotify:station:track:xyz".into(),
        shuffle: None,
        at: Instant::now(),
    });
    assert_eq!(app.queue_playlist_name(), "Wish You Were Here Radio");
    app.assumed_context = None;
    assert!(app.queue_playlist_name().starts_with("Queue "));
}

fn radio_song(id: &str, artist: &str) -> Track {
    Track {
        id: Some(id.into()),
        uri: format!("spotify:track:{id}"),
        name: format!("Song {id}"),
        duration_ms: 200_000,
        artists: vec![crate::api::models::ArtistRef {
            name: artist.into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// Songs in the order the station resolver hands them to the page after
/// its seed-first normalization, through the production helper.
fn normalized_radio_songs(station: &str, raw: &[&str]) -> Vec<Track> {
    crate::session_reads::seed_first(
        station,
        raw.iter()
            .map(|uri| librespot_core::SpotifyUri::from_uri(uri).unwrap())
            .collect(),
    )
    .iter()
    .map(|uri| {
        let uri = uri.to_uri();
        radio_song(crate::util::uri_id(&uri).expect("a song URI"), "Artist")
    })
    .collect()
}

fn draw_radio(
    ctx: &egui::Context,
    app: &mut App,
    seed: &str,
    events: Vec<egui::Event>,
) -> egui::accesskit::TreeUpdate {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1240.0, 800.0),
            )),
            events,
            ..Default::default()
        },
        |ui| crate::ui::radio::radio(app, ui, seed),
    );
    output.textures_delta.clear();
    app.apply_actions(ctx);
    output.platform_output.accesskit_update.unwrap()
}

fn click_labelled(
    ctx: &egui::Context,
    app: &mut App,
    seed: &str,
    label: &str,
) -> egui::accesskit::TreeUpdate {
    use egui::accesskit::{Action as AccessibleAction, ActionRequest, TreeId};
    let tree = draw_radio(ctx, app, seed, Vec::new());
    let id = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("a {label} control"))
        .0;
    draw_radio(
        ctx,
        app,
        seed,
        vec![egui::Event::AccessKitActionRequest(ActionRequest {
            target_tree: TreeId::ROOT,
            target_node: id,
            action: AccessibleAction::Click,
            data: None,
        })],
    )
}

/// #369: Go to song radio opens the radio's page, as in Spotify's app,
/// and plays nothing until asked.
#[test]
fn song_radio_opens_its_page_without_playing() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "test".into(),
    };
    app.apply(Action::Open(Page::Radio("spotify:track:xyz".into())), &ctx);
    assert_eq!(app.page(), &Page::Radio("spotify:track:xyz".into()));
    assert!(matches!(
        app.radio_pages["spotify:track:xyz"].songs,
        Loadable::Loading
    ));
    assert!(app.queued_play.is_none());
    assert!(app.optimistic_playing.is_none());
    assert!(!app.show_queue_panel);
    assert_eq!(
        Page::decode(&Page::Radio("spotify:playlist:pl9".into()).encode()),
        Some(Page::Radio("spotify:playlist:pl9".into()))
    );
    assert_eq!(Page::decode("radio:spotify:show:abc"), None);
}

/// Spotify mixes a station afresh each time it is asked, so the page's
/// Play plays the songs on screen, shuffled or not, as the radio.
#[test]
fn a_radio_plays_the_songs_it_shows() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::install(&ctx);
    let seed = "spotify:playlist:pl9";
    for shuffle in [false, true] {
        let mut app = headless_app();
        app.auth = AuthStatus::Connected {
            username: "test".into(),
        };
        app.backend.set_offline(true);
        app.shuffle_wanted = shuffle;
        app.apply(Action::Open(Page::Radio(seed.into())), &ctx);
        let generation = app.radio_pages[seed].generation;
        let songs = vec![radio_song("a", "Björk"), radio_song("b", "Arca")];
        app.receive_radio(seed, generation, Ok(songs));
        click_labelled(&ctx, &mut app, seed, "Play");
        assert_eq!(
            app.queued_play.as_ref().expect("a play request").uris,
            vec!["spotify:track:a".to_string(), "spotify:track:b".into()],
            "shuffle {shuffle}: the shown songs play"
        );
        assert_eq!(
            app.playing_context_uri().as_deref(),
            Some("spotify:station:playlist:pl9"),
            "the queue names the radio"
        );
        app.backend.shutdown();
    }
}

const RADIO_SEED_ID: &str = "3JA9Jsuxr4xgHXEawAdCp4";

const RADIO_OTHER: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";

const RADIO_THIRD: &str = "spotify:track:7GhIk7Il098yCjg4BQjzvb";

/// Opens a song radio with the resolver's normalized songs, in a fresh
/// app whose song cache starts empty.
fn normalized_song_radio(ctx: &egui::Context) -> (App, String, Vec<String>) {
    let seed = format!("spotify:track:{RADIO_SEED_ID}");
    let station = format!("spotify:station:track:{RADIO_SEED_ID}");
    let expected = vec![seed.clone(), RADIO_OTHER.into(), RADIO_THIRD.into()];
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "test".into(),
    };
    app.backend.set_offline(true);
    app.shuffle_wanted = false;
    app.apply(Action::Open(Page::Radio(seed.clone())), ctx);
    let generation = app.radio_pages[seed.as_str()].generation;
    let songs = normalized_radio_songs(&station, &[RADIO_OTHER, seed.as_str(), RADIO_THIRD]);
    assert_eq!(
        songs
            .iter()
            .map(|song| song.uri.as_str())
            .collect::<Vec<_>>(),
        expected
    );
    app.receive_radio(&seed, generation, Ok(songs));
    (app, seed, expected)
}

/// The normalized resolver list reaches the table and the header Play
/// button in the same order, with a seed that was not already cached.
#[test]
fn a_normalized_song_radio_starts_its_table_and_play_with_the_seed() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::install(&ctx);
    let (mut app, seed, expected) = normalized_song_radio(&ctx);
    assert!(
        app.track_cache.contains_key(RADIO_SEED_ID),
        "the seed came from the resolved list"
    );
    draw_radio(&ctx, &mut app, &seed, Vec::new());
    let displayed: Vec<String> = app.table_rows[&Page::Radio(seed.clone())]
        .items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect();
    assert_eq!(displayed, expected);

    click_labelled(&ctx, &mut app, &seed, "Play");
    assert_eq!(
        app.queued_play.as_ref().expect("a play request").uris,
        expected,
        "the header Play uses the displayed order"
    );
    app.backend.shutdown();
}

/// Refresh asks the same resolver again, so the new mix still starts
/// with the seed and follows its new order.
#[test]
fn a_refreshed_song_radio_still_starts_with_its_seed() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::install(&ctx);
    let (mut app, seed, _) = normalized_song_radio(&ctx);
    app.apply(Action::Reload(Page::Radio(seed.clone())), &ctx);
    let generation = app.radio_pages[seed.as_str()].generation;
    let station = format!("spotify:station:track:{RADIO_SEED_ID}");
    let songs = normalized_radio_songs(&station, &[RADIO_THIRD, RADIO_OTHER, seed.as_str()]);
    app.receive_radio(&seed, generation, Ok(songs));
    draw_radio(&ctx, &mut app, &seed, Vec::new());
    let displayed: Vec<String> = app.table_rows[&Page::Radio(seed.clone())]
        .items
        .iter()
        .map(|(item, _, _)| item.uri().to_string())
        .collect();
    assert_eq!(displayed, [seed, RADIO_THIRD.into(), RADIO_OTHER.into()]);
    app.backend.shutdown();
}

/// A later row plays from its place in the normalized list, and Save as
/// playlist exports that same list.
#[test]
fn a_normalized_song_radio_plays_and_saves_the_seed_first_list() {
    use egui::accesskit::{Action as AccessibleAction, ActionRequest, TreeId};

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::install(&ctx);
    let (mut app, seed, expected) = normalized_song_radio(&ctx);

    let tree = draw_radio(&ctx, &mut app, &seed, Vec::new());
    let other_id = crate::util::uri_id(RADIO_OTHER).expect("a song id");
    let label = format!("Play Song {other_id}, Artist");
    let target = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label.as_str()))
        .expect("the second song's row")
        .0;
    draw_radio(
        &ctx,
        &mut app,
        &seed,
        vec![egui::Event::AccessKitActionRequest(ActionRequest {
            target_tree: TreeId::ROOT,
            target_node: target,
            action: AccessibleAction::Click,
            data: None,
        })],
    );
    let request = app.queued_play.as_ref().expect("a row play request");
    assert_eq!(request.uris, expected);
    assert_eq!(request.offset_position, Some(1), "the second row");
    assert_eq!(
        app.playing_context_uri().as_deref(),
        Some("spotify:station:track:3JA9Jsuxr4xgHXEawAdCp4"),
        "the queue still names the radio"
    );

    let (mut app, seed, expected) = normalized_song_radio(&ctx);
    click_labelled(&ctx, &mut app, &seed, "Save as playlist");
    match &app.dialog {
        Some(Dialog::CreatePlaylist {
            name,
            public: false,
            add_uris,
        }) => {
            assert_eq!(name, "Song 3JA9Jsuxr4xgHXEawAdCp4 Radio");
            assert_eq!(add_uris, &expected);
        }
        other => panic!("no playlist dialog naming the shown songs: {other:?}"),
    }
    app.backend.shutdown();
}

/// An answer for an earlier request does not replace the page, a
/// failure can be retried, and Refresh asks for a new mix.
#[test]
fn a_radio_takes_only_its_latest_answer() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "test".into(),
    };
    let seed = "spotify:album:alb1";
    app.apply(Action::Open(Page::Radio(seed.into())), &ctx);
    let first = app.radio_pages[seed].generation;
    app.receive_radio(
        seed,
        first,
        Err("Couldn't load this radio. Try again.".into()),
    );
    assert!(matches!(app.radio_pages[seed].songs, Loadable::Failed(_)));
    app.apply(Action::Reload(Page::Radio(seed.into())), &ctx);
    let second = app.radio_pages[seed].generation;
    assert_ne!(first, second);
    app.receive_radio(seed, first, Ok(vec![radio_song("old", "Old")]));
    assert!(matches!(app.radio_pages[seed].songs, Loadable::Loading));
    app.receive_radio(seed, second, Ok(vec![radio_song("new", "New")]));
    let songs = app.radio_pages[seed].songs.get().expect("the latest mix");
    assert_eq!(songs[0].uri, "spotify:track:new");
    assert!(app.track_cache.contains_key("new"));
}

/// Refresh keeps the mix on screen until the new one arrives, shows the
/// new songs once it does, and keeps the old ones if it fails.
#[test]
fn refreshing_a_radio_keeps_its_songs_until_the_new_mix_arrives() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::install(&ctx);
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "test".into(),
    };
    let seed = "spotify:artist:art1";
    app.apply(Action::Open(Page::Radio(seed.into())), &ctx);
    let generation = app.radio_pages[seed].generation;
    app.receive_radio(seed, generation, Ok(vec![radio_song("old", "Old")]));
    let rows = |app: &mut App| {
        draw_radio(&ctx, app, seed, Vec::new());
        app.table_rows[&Page::Radio(seed.into())].items[0]
            .0
            .uri()
            .to_string()
    };
    assert_eq!(rows(&mut app), "spotify:track:old");

    app.apply(Action::Reload(Page::Radio(seed.into())), &ctx);
    assert!(app.radio_pages[seed].refreshing);
    assert_eq!(rows(&mut app), "spotify:track:old", "the old mix stays");
    let asked = app.radio_pages[seed].generation;
    app.receive_radio(seed, asked, Ok(vec![radio_song("new", "New")]));
    assert!(!app.radio_pages[seed].refreshing);
    assert_eq!(
        rows(&mut app),
        "spotify:track:new",
        "the table shows the new mix"
    );

    app.apply(Action::Reload(Page::Radio(seed.into())), &ctx);
    let asked = app.radio_pages[seed].generation;
    app.receive_radio(
        seed,
        asked,
        Err("Couldn't load this radio. Try again.".into()),
    );
    assert_eq!(
        rows(&mut app),
        "spotify:track:new",
        "a failed refresh keeps the songs"
    );
    app.backend.shutdown();
}

/// Save as playlist keeps the mix on screen, in order, under the
/// radio's name.
#[test]
fn saving_a_radio_makes_a_playlist_of_its_songs() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::install(&ctx);
    let mut app = headless_app();
    app.auth = AuthStatus::Connected {
        username: "test".into(),
    };
    app.backend.set_offline(true);
    let seed = "spotify:track:xyz";
    app.track_cache.insert("xyz".into(), {
        let mut seed_song = radio_song("xyz", "Pink Floyd");
        seed_song.name = "Wish You Were Here".into();
        seed_song
    });
    app.apply(Action::Open(Page::Radio(seed.into())), &ctx);
    let generation = app.radio_pages[seed].generation;
    app.receive_radio(
        seed,
        generation,
        Ok(vec![radio_song("b", "Camel"), radio_song("a", "Yes")]),
    );
    let tree = draw_radio(&ctx, &mut app, seed, Vec::new());
    assert_eq!(
        app.radio_name(seed).as_deref(),
        Some("Wish You Were Here Radio"),
        "the page is named after its song"
    );
    let id = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Save as playlist"))
        .expect("a Save as playlist button")
        .0;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1240.0, 800.0),
            )),
            events: vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: id,
                    action: egui::accesskit::Action::Click,
                    data: None,
                },
            )],
            ..Default::default()
        },
        |ui| crate::ui::radio::radio(&mut app, ui, seed),
    );
    output.textures_delta.clear();
    let saved = std::mem::take(&mut app.actions);
    assert!(matches!(saved.as_slice(), [Action::SaveRadio(uri)] if uri == seed));
    app.apply(Action::SaveRadio(seed.into()), &ctx);
    assert!(
        app.actions.iter().any(|action| matches!(
            action,
            Action::CreatePlaylist { name, public: false, add_uris }
                if name == "Wish You Were Here Radio"
                    && add_uris == &["spotify:track:b".to_string(), "spotify:track:a".into()]
        )),
        "{:?}",
        app.actions
    );
    app.backend.shutdown();
}
