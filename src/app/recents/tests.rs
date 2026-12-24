use super::*;
use crate::app::testing::*;

/// Rule: the Recents tab is a history, so the same song played twice
/// is two rows. Collapsing repeats would lose what the list is for.
#[test]
fn recents_keep_a_song_played_twice() {
    let mut app = test_app("recents-repeat");
    let page = history(
        vec![
            play("spotify:track:a", "2026-09-01T10:00:00Z"),
            play("spotify:track:a", "2026-09-01T09:00:00Z"),
            play("spotify:track:b", "2026-09-01T08:00:00Z"),
        ],
        Some("cursor-1"),
    );
    app.absorb_recents(page, 3);
    assert_eq!(app.recents.items.len(), 3, "both plays of a are kept");
}

/// Duplicate play records across page boundaries are removed.
#[test]
fn recents_drop_a_play_that_arrives_twice() {
    let mut app = test_app("recents-dedup");
    app.absorb_recents(
        history(
            vec![
                play("spotify:track:a", "2026-09-01T10:00:00Z"),
                play("spotify:track:b", "2026-09-01T09:00:00Z"),
            ],
            Some("cursor-1"),
        ),
        2,
    );
    app.absorb_recents(
        history(
            vec![
                play("spotify:track:b", "2026-09-01T09:00:00Z"),
                play("spotify:track:c", "2026-09-01T08:00:00Z"),
            ],
            Some("cursor-2"),
        ),
        2,
    );
    let uris: Vec<&str> = app
        .recents
        .items
        .iter()
        .map(|play| play.track.uri.as_str())
        .collect();
    assert_eq!(
        uris,
        vec!["spotify:track:a", "spotify:track:b", "spotify:track:c"]
    );
}

/// A short page ends history pagination, even with a cursor.
#[test]
fn a_short_page_ends_the_recents_list() {
    let mut app = test_app("recents-short");
    app.absorb_recents(
        history(
            vec![play("spotify:track:a", "2026-09-01T10:00:00Z")],
            Some("more"),
        ),
        50,
    );
    assert!(
        app.recents.complete,
        "a page of one against fifty is the end"
    );
    assert!(
        app.recents.after.is_none(),
        "and there is nothing to ask for"
    );
}

/// A full page with a cursor allows another history request.
#[test]
fn a_full_page_leaves_the_recents_list_open() {
    let mut app = test_app("recents-full");
    app.absorb_recents(
        history(
            vec![
                play("spotify:track:a", "2026-09-01T10:00:00Z"),
                play("spotify:track:b", "2026-09-01T09:00:00Z"),
            ],
            Some("cursor-1"),
        ),
        2,
    );
    assert!(!app.recents.complete);
    assert_eq!(app.recents.after.as_deref(), Some("cursor-1"));
}

/// The sidebar's Recently played order is newest first. Paging back
/// through Recent reaches plays older than every context already in
/// that order, so they go after it rather than ahead of it, and a
/// context played more recently keeps its place.
#[test]
fn older_history_pages_do_not_jump_ahead_in_the_sidebar_order() {
    let ctx = egui::Context::default();
    let mut app = test_app("recents-older-contexts");
    let from = |uri: &str, context: &str, at: &str| crate::api::models::PlayHistory {
        context: Some(crate::api::models::Context {
            uri: context.to_string(),
            kind: "playlist".into(),
        }),
        ..play(uri, at)
    };
    let answer = |app: &mut App, page| {
        app.handle_api(ApiResponse::RecentlyPlayed {
            who: RecentsFor::Panel,
            generation: app.recents_generation,
            limit: 2,
            result: Ok(page),
        });
    };
    app.apply(Action::ReloadRecents, &ctx);
    answer(
        &mut app,
        history(
            vec![
                from(
                    "spotify:track:a",
                    "spotify:playlist:p1",
                    "2026-09-01T10:00:00Z",
                ),
                from(
                    "spotify:track:b",
                    "spotify:playlist:p2",
                    "2026-09-01T09:00:00Z",
                ),
            ],
            Some("cursor-1"),
        ),
    );
    assert_eq!(
        app.recent_contexts,
        ["spotify:playlist:p1", "spotify:playlist:p2"]
    );
    app.apply(Action::LoadMoreRecents, &ctx);
    app.note_recent_context("spotify:album:just-played");
    answer(
        &mut app,
        history(
            vec![
                from(
                    "spotify:track:c",
                    "spotify:playlist:p3",
                    "2026-09-01T08:00:00Z",
                ),
                from(
                    "spotify:track:d",
                    "spotify:artist:x",
                    "2026-09-01T07:30:00Z",
                ),
                from(
                    "spotify:track:e",
                    "spotify:playlist:p2",
                    "2026-09-01T07:00:00Z",
                ),
            ],
            Some("cursor-2"),
        ),
    );
    assert_eq!(app.recents.items.len(), 5, "the older page was taken");
    assert_eq!(
        app.recent_contexts,
        [
            "spotify:album:just-played",
            "spotify:playlist:p1",
            "spotify:playlist:p2",
            "spotify:playlist:p3"
        ],
        "older plays follow the newer ones"
    );

    // A full order has no room left for plays older than all of it.
    app.recent_contexts = (0..RECENT_CONTEXTS_KEPT)
        .map(|index| format!("spotify:playlist:full{index}"))
        .collect();
    let full = app.recent_contexts.clone();
    app.apply(Action::LoadMoreRecents, &ctx);
    answer(
        &mut app,
        history(
            vec![from(
                "spotify:track:f",
                "spotify:playlist:p4",
                "2026-09-01T06:00:00Z",
            )],
            Some("cursor-3"),
        ),
    );
    assert_eq!(app.recents.items.len(), 6, "the oldest page was taken");
    assert_eq!(app.recent_contexts, full);
    app.apply(Action::ReloadRecents, &ctx);
    answer(
        &mut app,
        history(
            vec![from(
                "spotify:track:g",
                "spotify:playlist:p4",
                "2026-09-01T11:00:00Z",
            )],
            None,
        ),
    );
    assert_eq!(app.recent_contexts[0], "spotify:playlist:p4");
    assert_eq!(app.recent_contexts.len(), RECENT_CONTEXTS_KEPT);
}

/// A row in the Recent tab plays its own song. Each row plays a list
/// holding only that song, but it hands over its place in the whole
/// tab, which is past the end of that list for every row but the top.
#[test]
fn a_recent_row_plays_its_own_song() {
    use crate::api::models::{ArtistRef, PlayHistory, Track};
    use egui::accesskit::{Action as AccessibleAction, ActionRequest, Role, TreeId};

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.remote = None;
    app.selected_device = None;
    app.local.connected = false;
    app.shuffle_wanted = false;
    assert!(matches!(app.target(), Target::Local));
    app.recents.items = ["newest", "middle", "oldest"]
        .iter()
        .enumerate()
        .map(|(index, id)| PlayHistory {
            track: Track {
                id: Some((*id).into()),
                uri: format!("spotify:track:{id}"),
                name: format!("Recent {id}"),
                artists: vec![ArtistRef {
                    name: "Recent Artist".into(),
                    ..Default::default()
                }],
                duration_ms: 200_000,
                ..Default::default()
            },
            played_at: Some(format!("2026-09-01T1{}:00:00Z", 5 - index)),
            context: None,
        })
        .collect();
    app.recents.loaded_once = true;
    app.recents.complete = true;
    app.rebuild_recents();
    app.queue_tab = QueueTab::Recents;
    app.show_queue_panel = true;

    let mut draw = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| crate::ui::queue::side_panel(&mut app, ui),
        );
        output.textures_delta.clear();
        app.apply_actions(&ctx);
        output.platform_output.accesskit_update.unwrap()
    };
    draw(Vec::new());
    let tree = draw(Vec::new());
    let row = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == Role::Button && node.label() == Some("Play Recent middle, Recent Artist")
        })
        .expect("the second row of the Recent tab")
        .0;
    draw(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        target_tree: TreeId::ROOT,
        target_node: row,
        action: AccessibleAction::Click,
        data: None,
    })]);

    let request = app
        .queued_play
        .as_ref()
        .expect("waiting for the local engine");
    assert_eq!(request.uris, ["spotify:track:middle"]);
    assert_eq!(
        request.offset_position,
        Some(0),
        "the song's place in the list it plays from"
    );
    assert_eq!(
        app.intent_track.as_ref().map(|intent| intent.uri.as_str()),
        Some("spotify:track:middle"),
        "the chosen song is the one shown as starting"
    );

    // A row whose place holds its own song keeps that place, even when
    // the song is in the list earlier as well.
    app.apply(
        Action::PlayFromRow {
            context: RowContext::Uris(
                vec![
                    "spotify:track:middle".to_string(),
                    "spotify:track:newest".to_string(),
                    "spotify:track:middle".to_string(),
                ]
                .into(),
            ),
            uri: "spotify:track:middle".into(),
            index: 2,
        },
        &ctx,
    );
    assert_eq!(
        app.queued_play
            .as_ref()
            .and_then(|request| request.offset_position),
        Some(2),
        "the second copy of a repeated song plays from its own place"
    );
    // The same row sends a valid one-song request to a Connect device,
    // with either shuffle setting, while its optimistic title stays visible.
    app.selected_device = Some("speaker".into());
    for shuffle in [false, true] {
        app.shuffle_wanted = shuffle;
        app.apply(
            Action::PlayFromRow {
                context: RowContext::Uris(vec!["spotify:track:middle".into()].into()),
                uri: "spotify:track:middle".into(),
                index: 73,
            },
            &ctx,
        );
        let requests = app.backend.take_remote_play_requests();
        assert_eq!(requests.len(), 1);
        let (device, play) = match &requests[0] {
            ApiRequest::Remote {
                action: RemoteAction::Play,
                device_id,
                play: Some(play),
                ..
            } if !shuffle => (device_id, play),
            ApiRequest::ShufflePlay { device_id, play } if shuffle => (device_id, play),
            other => panic!("unexpected playback request: {other:?}"),
        };
        assert_eq!(device.as_deref(), Some("speaker"));
        assert_eq!(play.uris, ["spotify:track:middle"]);
        assert_eq!(play.offset_position, Some(0));
        assert_eq!(
            app.intent_track.as_ref().map(|intent| intent.uri.as_str()),
            Some("spotify:track:middle")
        );
    }
    app.backend.shutdown();
}
