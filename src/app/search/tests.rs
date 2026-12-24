use super::*;
use crate::app::testing::*;

fn search_page(id: &str) -> crate::api::models::Page<Playlist> {
    crate::api::models::Page {
        items: vec![Playlist {
            id: id.into(),
            ..Playlist::default()
        }],
        ..Default::default()
    }
}

fn catalogue_answer() -> crate::api::models::SearchResults {
    crate::api::models::SearchResults {
        tracks: Some(crate::api::models::Page {
            items: vec![Track::default()],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn searching(app: &mut App, query: &str) -> u64 {
    app.search.query = query.into();
    app.run_search(query.into());
    let serial = app.search.serial;
    app.handle_api(ApiResponse::SearchStarted {
        query: query.into(),
        serial,
        split: true,
    });
    serial
}

#[test]
fn each_half_of_a_search_shows_as_it_arrives() {
    for playlists_first in [false, true] {
        let mut app = test_app("search-halves");
        let serial = searching(&mut app, "radiohead");
        let catalogue = ApiResponse::Search {
            query: "radiohead".into(),
            serial,
            result: Ok(catalogue_answer()),
        };
        let playlists = ApiResponse::SearchPlaylists {
            query: "radiohead".into(),
            serial,
            result: Ok(search_page("p")),
        };
        if playlists_first {
            app.handle_api(playlists);
            let shown = app
                .search
                .results
                .get()
                .expect("playlists appear before catalogue");
            assert_eq!(shown.playlists.as_ref().unwrap().items[0].id, "p");
            assert!(shown.tracks.is_none());
            assert!(app.search.catalogue_pending);
            app.handle_api(catalogue);
        } else {
            app.handle_api(catalogue);
            let shown = app.search.results.get().expect("results");
            assert_eq!(shown.tracks.as_ref().unwrap().items.len(), 1);
            assert!(shown.playlists.is_none());
            app.handle_api(playlists);
        }
        let shown = app.search.results.get().expect("results");
        assert_eq!(shown.tracks.as_ref().unwrap().items.len(), 1);
        assert_eq!(shown.playlists.as_ref().unwrap().items[0].id, "p");
    }
}

/// Spotify answers a personal app at most ten of each kind, and leaves a
/// null in place of each playlist it withholds (#1451). A page filtered
/// to one kind continues from the next offset as it scrolls.
#[test]
fn a_filtered_search_loads_results_past_the_first_ten() {
    let mut app = test_app("search-more");
    app.network_reachable = true;
    let playlists = |ids: &[&str], offset: u32, more: bool| crate::api::models::Page {
        items: ids
            .iter()
            .map(|id| Playlist {
                id: (*id).into(),
                uri: format!("spotify:playlist:{id}"),
                ..Playlist::default()
            })
            .collect(),
        total: 25,
        limit: 10,
        offset,
        next: more.then(|| "next page".into()),
    };
    let serial = searching(&mut app, "radiohead");
    app.handle_api(ApiResponse::Search {
        query: "radiohead".into(),
        serial,
        result: Ok(catalogue_answer()),
    });
    // Nine of ten: Spotify withheld one.
    let first: Vec<String> = (0..9).map(|n| format!("p{n}")).collect();
    let first: Vec<&str> = first.iter().map(String::as_str).collect();
    app.handle_api(ApiResponse::SearchPlaylists {
        query: "radiohead".into(),
        serial,
        result: Ok(playlists(&first, 0, true)),
    });

    app.load_more(Page::Search);
    assert_eq!(app.search.more, None, "All shows the first page only");

    app.search.filter = SearchFilter::Playlists;
    app.load_more(Page::Search);
    assert_eq!(app.search.more, Some(("playlist", 10)));
    app.load_more(Page::Search);
    assert_eq!(
        app.search.more,
        Some(("playlist", 10)),
        "one page at a time"
    );

    // An answer for another search is not added.
    app.handle_api(ApiResponse::SearchMore {
        query: "portishead".into(),
        kind: "playlist".into(),
        offset: 10,
        serial,
        result: Ok(SearchResults {
            playlists: Some(playlists(&["other"], 10, true)),
            ..Default::default()
        }),
    });
    assert_eq!(app.search.more, Some(("playlist", 10)));

    app.handle_api(ApiResponse::SearchMore {
        query: "radiohead".into(),
        kind: "playlist".into(),
        offset: 10,
        serial,
        result: Ok(SearchResults {
            playlists: Some(playlists(&["p8", "p10", "p11"], 10, false)),
            ..Default::default()
        }),
    });
    assert_eq!(app.search.more, None);
    let shown: Vec<&str> = app
        .search
        .results
        .get()
        .and_then(|results| results.playlists.as_ref())
        .unwrap()
        .items
        .iter()
        .map(|playlist| playlist.id.as_str())
        .collect();
    assert_eq!(
        shown,
        [
            "p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p10", "p11"
        ],
        "a repeated playlist shows once"
    );
    app.load_more(Page::Search);
    assert_eq!(app.search.more, None, "Spotify has no more");
    assert_eq!(app.can_load_more_search(), None);

    // A new search starts again from its first page.
    let serial = searching(&mut app, "portishead");
    app.handle_api(ApiResponse::Search {
        query: "portishead".into(),
        serial,
        result: Ok(catalogue_answer()),
    });
    app.handle_api(ApiResponse::SearchPlaylists {
        query: "portishead".into(),
        serial,
        result: Ok(playlists(&first, 0, true)),
    });
    app.load_more(Page::Search);
    assert_eq!(app.search.more, Some(("playlist", 10)));
}

#[test]
fn playlists_from_an_older_search_never_join_a_newer_one() {
    let mut app = test_app("search-stale-playlists");
    let stale = searching(&mut app, "radiohead");
    app.handle_api(ApiResponse::SearchPlaylists {
        query: "radiohead".into(),
        serial: stale,
        result: Ok(search_page("stale")),
    });
    let serial = searching(&mut app, "portishead");
    app.handle_api(ApiResponse::Search {
        query: "portishead".into(),
        serial,
        result: Ok(catalogue_answer()),
    });
    let shown = app.search.results.get().expect("results");
    assert!(shown.playlists.is_none());
}

#[test]
fn failed_search_halves_never_mix_queries_or_discard_the_successful_half() {
    for playlists_fail in [false, true] {
        for failure_first in [false, true] {
            let mut app = test_app("search-half-failure");
            let old = searching(&mut app, "old");
            app.handle_api(ApiResponse::Search {
                query: "old".into(),
                serial: old,
                result: Ok(catalogue_answer()),
            });
            let serial = searching(&mut app, "new");
            assert!(
                app.search.results.get().is_none(),
                "old songs cannot label a new query"
            );
            let failure = if playlists_fail {
                ApiResponse::SearchPlaylists {
                    query: "new".into(),
                    serial,
                    result: Err(crate::api::ApiError::RateLimited),
                }
            } else {
                ApiResponse::Search {
                    query: "new".into(),
                    serial,
                    result: Err(crate::api::ApiError::RateLimited),
                }
            };
            let success = if playlists_fail {
                ApiResponse::Search {
                    query: "new".into(),
                    serial,
                    result: Ok(catalogue_answer()),
                }
            } else {
                ApiResponse::SearchPlaylists {
                    query: "new".into(),
                    serial,
                    result: Ok(search_page("new")),
                }
            };
            if failure_first {
                app.handle_api(failure);
                assert!(matches!(app.search.results, Loadable::Loading));
                app.handle_api(success);
            } else {
                app.handle_api(success);
                assert!(app.search.results.get().is_some());
                app.handle_api(failure);
            }
            let shown = app.search.results.get().expect("successful half survives");
            assert_eq!(shown.tracks.is_some(), playlists_fail);
            assert_eq!(shown.playlists.is_some(), !playlists_fail);
            assert_eq!(app.search.results_serial, serial);
            assert!(app.search.error.is_some());
            assert!(!app.search.catalogue_pending && !app.search.playlists_pending);
            app.backend.shutdown();
        }
    }
}

#[test]
fn both_search_failures_finish_loading_and_the_same_query_can_retry() {
    let mut app = test_app("search-both-fail");
    let serial = searching(&mut app, "new");
    app.handle_api(ApiResponse::Search {
        query: "new".into(),
        serial,
        result: Err(crate::api::ApiError::RateLimited),
    });
    app.handle_api(ApiResponse::SearchPlaylists {
        query: "new".into(),
        serial,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert!(matches!(app.search.results, Loadable::Failed(_)));
    assert!(!app.search.catalogue_pending && !app.search.playlists_pending);
    app.run_search("new".into());
    assert!(app.search.serial > serial);
    assert!(app.search.error.is_none());
    assert!(matches!(app.search.results, Loadable::Loading));
    app.backend.shutdown();
}

#[test]
fn clearing_or_signing_out_rejects_both_late_search_halves() {
    for sign_out in [false, true] {
        let mut app = test_app("search-cancel");
        let serial = searching(&mut app, "old");
        if sign_out {
            app.reset_data();
        } else {
            app.run_search(String::new());
        }
        app.handle_api(ApiResponse::Search {
            query: "old".into(),
            serial,
            result: Ok(catalogue_answer()),
        });
        app.handle_api(ApiResponse::SearchPlaylists {
            query: "old".into(),
            serial,
            result: Ok(search_page("old")),
        });
        assert!(matches!(app.search.results, Loadable::NotLoaded));
        assert!(app.search.playlists.is_none());
        assert!(!app.search.catalogue_pending && !app.search.playlists_pending);
        app.backend.shutdown();
    }
}

fn answer_search(app: &mut App, query: &str, serial: u64) {
    app.handle_api(ApiResponse::Search {
        query: query.into(),
        serial,
        result: Ok(catalogue_answer()),
    });
}

/// A query the debounce committed after a pause, answered with results.
fn typed_search(app: &mut App, query: &str) {
    app.search.query = query.into();
    app.run_typed_search(query.into());
    let serial = app.search.serial;
    answer_search(app, query, serial);
}

/// The field emptied, or its selection typed over.
fn end_search_run(app: &mut App) {
    app.actions.push(Action::EndSearchRun);
    app.apply_actions(&egui::Context::default());
}

/// Enter on a Spotify link opens its page instead of searching for the
/// link's text, and the pause before Enter does not search for it either
/// (#1027).
#[test]
fn a_link_in_the_search_field_opens_its_page() {
    let mut app = test_app("search-link");
    app.user = Some(User {
        id: "me".into(),
        ..User::default()
    });
    app.settings.search_history = vec!["older".into()];
    let link = "https://open.spotify.com/album/06fgi8E0RLEyzgh2c9IYbp?si=shared";

    // #when the link is pasted and the debounce passes
    app.search.query = link.into();
    app.search.typed_at = Some(Instant::now() - SEARCH_DEBOUNCE);
    app.tick(&egui::Context::default());

    // #then it is not searched for
    assert_eq!(app.search.committed, "");

    // #when Enter is pressed
    submit_search(&mut app, link);

    // #then the album opens and the link is not a recent search
    assert_eq!(*app.page(), Page::Album("06fgi8E0RLEyzgh2c9IYbp".into()));
    assert_eq!(app.search.committed, "");
    assert_eq!(app.search.typed_at, None);
    assert_eq!(app.settings.search_history, ["older"]);
}

#[test]
fn pauses_while_typing_record_only_the_final_query() {
    let mut app = test_app("search-typing-prefixes");
    app.settings.search_history = vec!["older".into()];
    for query in ["ab", "abs", "absolut", "abso", "absolutely"] {
        typed_search(&mut app, query);
    }
    assert_eq!(app.settings.search_history, ["absolutely", "older"]);

    // Enter on a query whose typed search is still on its way ends the
    // run, and its answer still replaces the run's prefix.
    end_search_run(&mut app);
    app.settings.search_history.clear();
    typed_search(&mut app, "abs");
    app.search.query = "absolutely".into();
    app.run_typed_search("absolutely".into());
    let serial = app.search.serial;
    submit_search(&mut app, "absolutely");
    assert_eq!(app.search.serial, serial);
    answer_search(&mut app, "absolutely", serial);
    assert_eq!(app.settings.search_history, ["absolutely"]);
    typed_search(&mut app, "absolutely sweet");
    assert_eq!(
        app.settings.search_history,
        ["absolutely sweet", "absolutely"]
    );
    app.backend.shutdown();
}

#[test]
fn a_new_query_or_a_finished_search_keeps_its_own_recent_entry() {
    let mut app = test_app("search-typing-separate");
    // Typing over the whole query starts a different search, even when
    // the new query is a prefix of the old one.
    typed_search(&mut app, "beatles");
    end_search_run(&mut app);
    typed_search(&mut app, "beat");
    assert_eq!(app.settings.search_history, ["beat", "beatles"]);

    // A different query typed after deleting the old one.
    typed_search(&mut app, "queen");
    assert_eq!(app.settings.search_history, ["queen", "beat", "beatles"]);

    // Emptying the field ends the run.
    app.settings.search_history.clear();
    typed_search(&mut app, "ab");
    end_search_run(&mut app);
    app.run_typed_search(String::new());
    typed_search(&mut app, "abba");
    assert_eq!(app.settings.search_history, ["abba", "ab"]);

    // A search submitted with Enter is kept even if typing extends it.
    end_search_run(&mut app);
    app.settings.search_history.clear();
    submit_search(&mut app, "ab");
    let serial = app.search.serial;
    answer_search(&mut app, "ab", serial);
    typed_search(&mut app, "abba");
    assert_eq!(app.settings.search_history, ["abba", "ab"]);

    // So is Enter on a query that already has results.
    end_search_run(&mut app);
    app.settings.search_history.clear();
    typed_search(&mut app, "ab");
    submit_search(&mut app, "ab");
    typed_search(&mut app, "abba");
    assert_eq!(app.settings.search_history, ["abba", "ab"]);
    app.backend.shutdown();
}

#[test]
fn typing_never_replaces_a_recent_search_it_did_not_add() {
    let mut app = test_app("search-typing-existing");
    app.settings.search_history = vec!["older".into(), "ab".into()];
    typed_search(&mut app, "ab");
    typed_search(&mut app, "abc");
    assert_eq!(app.settings.search_history, ["abc", "ab", "older"]);

    // An answer for the run before a selection was typed over belongs
    // to that run.
    app.settings.search_history.clear();
    app.search.query = "beatles".into();
    app.run_typed_search("beatles".into());
    let serial = app.search.serial;
    end_search_run(&mut app);
    answer_search(&mut app, "beatles", serial);
    typed_search(&mut app, "beat");
    assert_eq!(app.settings.search_history, ["beat", "beatles"]);
    app.backend.shutdown();
}

/// A play-search that finishes late never replaces a newer search or
/// something the user started after it, and a play asked for before it
/// never supersedes it, even within one batch of commands.
#[test]
fn a_late_play_search_never_overrides_a_newer_choice() {
    // #given
    let ctx = egui::Context::default();
    let mut app = headless_app();
    let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
    app.control_commands = Some(std::sync::Arc::clone(&queue));
    let search = |query: &str| ControlCommand::PlaySearch {
        kind: "track".to_owned(),
        query: query.to_owned(),
    };
    let found = |serial: u64, uri: &str| ApiResponse::PlaySearch {
        query: "words".to_owned(),
        serial,
        result: Ok(Some(uri.to_owned())),
    };
    let send = |app: &mut App, commands: Vec<ControlCommand>| {
        queue.lock().expect("the queue").extend(commands);
        app.handle_control_commands();
        app.apply_actions(&ctx);
        app.play_search_serial
    };
    let answer = |app: &mut App, serial: u64, uri: &str| {
        app.handle_api(found(serial, uri));
        app.apply_actions(&ctx);
    };
    // The context the app last started, shown at once.
    let playing = |app: &App| {
        app.assumed_context
            .as_ref()
            .map(|context| context.uri.clone())
    };

    // #when two searches are sent and the older answers last
    let first = send(&mut app, vec![search("first")]);
    let second = send(&mut app, vec![search("second")]);
    answer(&mut app, second, "spotify:track:second");
    answer(&mut app, first, "spotify:track:first");

    // #then only the newer search plays
    assert_eq!(playing(&app).as_deref(), Some("spotify:track:second"));

    // #when the user plays something before a search answers
    let third = send(&mut app, vec![search("third")]);
    send(
        &mut app,
        vec![ControlCommand::PlayUri("spotify:album:chosen".to_owned())],
    );
    answer(&mut app, third, "spotify:track:third");

    // #then the user's choice stands
    assert_eq!(playing(&app).as_deref(), Some("spotify:album:chosen"));

    // #when one batch asks for a URI and then a search
    queue.lock().expect("the queue").extend([
        ControlCommand::PlayUri("spotify:album:older".to_owned()),
        search("fourth"),
    ]);
    app.handle_control_commands();

    // #then the search takes precedence after the URI, in command order
    assert!(
        matches!(
            app.actions.as_slice(),
            [Action::PlayContext { .. }, Action::PlaySearch { query, .. }] if query == "fourth"
        ),
        "{:?}",
        app.actions
    );
    app.apply_actions(&ctx);
    let fourth = app.play_search_serial;
    answer(&mut app, fourth, "spotify:track:fourth");

    // #then the search, asked for last, still plays
    assert_eq!(playing(&app).as_deref(), Some("spotify:track:fourth"));

    // #when a search arrives in the same frame as an older search's answer
    let fifth = send(&mut app, vec![search("fifth")]);
    queue.lock().expect("the queue").push(search("sixth"));
    app.handle_control_commands();
    app.handle_api(found(fifth, "spotify:track:fifth"));
    app.apply_actions(&ctx);
    // The serial the newer search was sent with; a stray play of the
    // older match would have moved the current one past it.
    let sixth = fifth.wrapping_add(1);
    answer(&mut app, sixth, "spotify:track:sixth");

    // #then the older answer, though current when it arrived, never plays
    assert_eq!(playing(&app).as_deref(), Some("spotify:track:sixth"));

    // #when a play waits for the engine and a search is sent meanwhile
    send(
        &mut app,
        vec![ControlCommand::PlayUri("spotify:album:waiting".to_owned())],
    );
    assert!(app.queued_play.is_some(), "the engine is not connected");
    let seventh = send(&mut app, vec![search("seventh")]);
    app.handle_playback(LocalPlayback::Ready {
        device_id: "local".to_owned(),
    });
    answer(&mut app, seventh, "spotify:track:seventh");

    // #then replaying the waiting play does not cancel the newer search
    assert_eq!(playing(&app).as_deref(), Some("spotify:track:seventh"));

    // #when the listener pauses, skips or steps back before a search answers
    for transport in [Action::TogglePlay, Action::Next, Action::Previous] {
        let pending = send(&mut app, vec![search("pending")]);
        app.actions.push(transport.clone());
        app.apply_actions(&ctx);
        answer(&mut app, pending, "spotify:track:pending");

        // #then that choice stands
        assert_eq!(
            playing(&app).as_deref(),
            Some("spotify:track:seventh"),
            "{transport:?}"
        );
    }

    // #when the listener only changes the volume
    let louder = send(&mut app, vec![search("louder")]);
    app.actions.push(Action::SetVolume(80));
    app.apply_actions(&ctx);
    answer(&mut app, louder, "spotify:track:louder");

    // #then the search still plays its match
    assert_eq!(playing(&app).as_deref(), Some("spotify:track:louder"));
}

#[cfg(target_os = "linux")]
#[test]
fn mpris_search_links_open_search_on_a_private_bus() {
    use std::time::{Duration, Instant};
    const CHILD: &str = "SPOTIFAST_SEARCH_PRIVATE_BUS";
    if std::env::var_os(CHILD).is_none() {
        let root = std::env::temp_dir().join(format!(
            "spotifast-search-bus-{:016x}",
            rand::random::<u64>()
        ));
        std::fs::create_dir(&root).unwrap();
        let config = root.join("session.conf");
        std::fs::write(&config, r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth><policy context="default"><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>"#).unwrap();
        let result = std::process::Command::new("dbus-run-session")
            .arg("--config-file")
            .arg(config)
            .arg("--")
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "app::search::tests::mpris_search_links_open_search_on_a_private_bus",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let mut app = headless_app();
    app.user = Some(User {
        id: "me".into(),
        ..User::default()
    });
    app.media_controls = Some(MediaControls::start(media_app(), || {}));
    let client = zbus::blocking::connection::Builder::session()
        .unwrap()
        .method_timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let call = |uri: &str| {
        client.call_method(
            Some("org.mpris.MediaPlayer2.spotifast"),
            "/org/mpris/MediaPlayer2",
            Some("org.mpris.MediaPlayer2.Player"),
            "OpenUri",
            &(uri,),
        )
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Err(error) = call("https://open.spotify.com/search/here%20comes%20the%20sun") {
        assert!(Instant::now() < deadline, "MPRIS did not start: {error}");
        std::thread::sleep(Duration::from_millis(10));
    }
    let wait_for_command = |app: &mut App| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.actions.is_empty() {
            app.handle_media_commands();
            assert!(
                Instant::now() < deadline,
                "MPRIS command did not reach the app"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait_for_command(&mut app);
    assert!(matches!(app.actions.as_slice(), [Action::OpenLink(_)]));
    let schemes: Vec<String> = zbus::blocking::Proxy::new(
        &client,
        "org.mpris.MediaPlayer2.spotifast",
        "/org/mpris/MediaPlayer2",
        "org.mpris.MediaPlayer2",
    )
    .unwrap()
    .get_property("SupportedUriSchemes")
    .unwrap();
    assert!(schemes.iter().any(|scheme| scheme == "https"));
    app.apply_actions(&egui::Context::default());
    assert_eq!(*app.page(), Page::Search);
    assert_eq!(app.search.query, "here comes the sun");
    assert_eq!(app.search.committed, "here comes the sun");
    assert!(app.now_playing().is_none());

    call("spotify:playlist:unchanged").unwrap();
    wait_for_command(&mut app);
    assert!(
        matches!(app.actions.as_slice(), [Action::PlayContext { uri, offset_uri: None, offset_index: None }] if uri == "spotify:playlist:unchanged")
    );
}
