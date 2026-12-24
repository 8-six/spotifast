use super::*;

#[test]
fn paused_bulk_pages_skip_every_session_route() {
    let page = |bulk| ApiRequest::PlaylistItems {
        id: "playlist".to_string(),
        offset: 0,
        generation: 1,
        bulk,
    };
    assert!(stalled_bulk_page(&page(true), true));
    assert!(!stalled_bulk_page(&page(true), false));
    assert!(!stalled_bulk_page(&page(false), true));
    assert!(!stalled_bulk_page(&ApiRequest::Me, true));
}

#[tokio::test]
async fn soloist_without_a_playback_login_can_still_use_old_spotify_lyrics() {
    let root =
        std::env::temp_dir().join(format!("spotifast-spotify-lyrics-{}", std::process::id()));
    let path = root.join("spotify-test.json");
    let found = crate::lyrics::from_text("[00:01.00] A test line");
    crate::lyrics::store(&path, &found);
    let stale = std::time::SystemTime::now() - Duration::from_secs(60 * 60 * 24 * 60);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(stale))
        .unwrap();
    assert!(crate::lyrics::cached(&path).is_none());
    assert_eq!(
        spotify_lyrics(None, "spotify:track:test", &root).await,
        found
    );
    assert!(
        std::fs::metadata(&path)
            .unwrap()
            .modified()
            .unwrap()
            .elapsed()
            .unwrap()
            > Duration::from_secs(60 * 60 * 24 * 30)
    );
    assert!(
        spotify_lyrics(None, "spotify:track:other", &root)
            .await
            .is_none()
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// Old "none"s stop counting, old finds keep working, and a new "none"
/// asks again after a week.
#[tokio::test]
async fn spotify_lyrics_answers_are_versioned_and_a_none_is_short_lived() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-spotify-lyrics-v2-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let found = crate::lyrics::from_text("[00:01.00] A test line");

    crate::lyrics::store(&root.join("spotify-kept.json"), &found);
    assert_eq!(
        spotify_lyrics(None, "spotify:track:kept", &root).await,
        found
    );

    let old_none = root.join("spotify-gone.json");
    crate::lyrics::store(&old_none, &None);
    assert_eq!(crate::lyrics::cached(&old_none), Some(None), "as it was");
    assert!(
        spotify_lyrics(None, "spotify:track:gone", &root)
            .await
            .is_none()
    );

    let none = root.join("spotify-v2-none.json");
    crate::lyrics::store(&none, &None);
    assert_eq!(crate::lyrics::cached(&none), Some(None), "fresh");
    let eight_days = std::time::SystemTime::now() - Duration::from_secs(60 * 60 * 24 * 8);
    std::fs::File::options()
        .write(true)
        .open(&none)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(eight_days))
        .unwrap();
    assert_eq!(crate::lyrics::cached(&none), None, "and gone in a week");
    std::fs::remove_dir_all(root).unwrap();
}

/// Avoids shared playlist search after a successful session read.
#[tokio::test]
async fn made_for_you_uses_shared_search_only_after_session_failure() {
    let session_playlist = Playlist {
        id: "session".into(),
        ..Default::default()
    };
    let (result, personalized, expired) =
        with_shared_made_for_you_fallback(Ok(vec![session_playlist.clone()]), || async {
            panic!("the successful session must not search")
        })
        .await;
    assert_eq!(result.unwrap(), vec![session_playlist]);
    assert!(personalized);
    assert!(expired.is_empty());

    let (result, personalized, expired) =
        with_shared_made_for_you_fallback(Err(ApiError::RateLimited), || async {
            Ok(vec![Playlist {
                id: "shared".into(),
                ..Default::default()
            }])
        })
        .await;
    assert_eq!(result.unwrap()[0].id, "shared");
    assert!(!personalized);
    assert!(expired.is_empty());
}

/// A successful shared fallback must not conceal a rejected personal grant.
#[tokio::test]
async fn made_for_you_preserves_expiration_across_fallback_results() {
    for fallback_error in [None, Some(ApiSource::Shared), Some(ApiSource::Personal)] {
        let (result, personalized, expired) = with_shared_made_for_you_fallback(
            Err(ApiError::SignInExpired {
                api_source: ApiSource::Personal,
            }),
            || async {
                match fallback_error {
                    Some(api_source) => Err(ApiError::SignInExpired { api_source }),
                    None => Ok(Vec::new()),
                }
            },
        )
        .await;
        assert_eq!(result.is_ok(), fallback_error.is_none());
        assert!(!personalized);
        assert_eq!(
            expired,
            if fallback_error == Some(ApiSource::Shared) {
                vec![ApiSource::Personal, ApiSource::Shared]
            } else {
                vec![ApiSource::Personal]
            }
        );
    }
}

/// Limits fallback results to Spotify-owned lists with playable contexts.
#[test]
fn shared_suggestions_are_spotify_owned_and_exclude_dj() {
    let mut playlist = Playlist {
        name: "Daily Mix 3".into(),
        uri: "spotify:playlist:mix".into(),
        ..Default::default()
    };
    playlist.owner.id = Some("spotify".into());
    assert!(shared_made_for_you_match(&playlist, "Daily Mix"));
    playlist.name = "Daily Mix Party".into();
    assert!(!shared_made_for_you_match(&playlist, "Daily Mix"));
    playlist.name = "Daily Mix 3".into();
    playlist.owner.id = Some("other".into());
    playlist.owner.display_name = Some("Spotify".into());
    assert!(!shared_made_for_you_match(&playlist, "Daily Mix"));
    playlist.owner.id = None;
    assert!(!shared_made_for_you_match(&playlist, "Daily Mix"));
    playlist.owner.id = Some("spotify".into());
    playlist.uri = UNSUPPORTED_DJ_URI.into();
    assert!(!shared_made_for_you_match(&playlist, "Daily Mix"));
}

#[tokio::test]
async fn connect_shuffle_play_waits_for_shuffle_before_starting_playback() {
    let request = PlayRequest::context("spotify:playlist:abc");
    let shuffle = crate::sonos::command_body(RemoteAction::Shuffle, None, 0, true, "").unwrap();
    let play =
        crate::sonos::command_body(RemoteAction::Play, Some(&request), 0, false, "").unwrap();
    let sent = std::sync::Mutex::new(Vec::new());
    let shuffled = tokio::sync::Notify::new();
    let sending = shuffle_then_play(shuffle.clone(), play.clone(), |body| {
        let is_shuffle = body["command"]["endpoint"] == "set_shuffling_context";
        sent.lock().unwrap().push(body);
        let shuffled = &shuffled;
        async move {
            if is_shuffle {
                shuffled.notified().await;
            }
            Ok(())
        }
    });
    tokio::pin!(sending);
    std::future::poll_fn(|cx| {
        assert!(std::future::Future::poll(sending.as_mut(), cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    assert_eq!(
        sent.lock().unwrap().as_slice(),
        std::slice::from_ref(&shuffle)
    );
    assert_eq!(shuffle["command"]["value"], true);
    shuffled.notify_one();
    sending.await.unwrap();
    assert_eq!(*sent.lock().unwrap(), [shuffle, play]);
}

#[tokio::test]
async fn connect_shuffle_play_preserves_errors_and_skips_play_when_shuffle_fails() {
    let request = PlayRequest::context("spotify:playlist:abc");
    let shuffle = crate::sonos::command_body(RemoteAction::Shuffle, None, 0, true, "").unwrap();
    let play =
        crate::sonos::command_body(RemoteAction::Play, Some(&request), 0, false, "").unwrap();
    for failed_endpoint in ["set_shuffling_context", "play"] {
        let mut sent = Vec::new();
        let result = shuffle_then_play(shuffle.clone(), play.clone(), |body| {
            let failed = body["command"]["endpoint"] == failed_endpoint;
            sent.push(body);
            std::future::ready(if failed {
                Err(ApiError::Network(failed_endpoint.into()))
            } else {
                Ok(())
            })
        })
        .await;
        assert!(matches!(result, Err(ApiError::Network(error)) if error == failed_endpoint));
        if failed_endpoint == "set_shuffling_context" {
            assert_eq!(sent.as_slice(), std::slice::from_ref(&shuffle));
        } else {
            assert_eq!(sent, [shuffle.clone(), play.clone()]);
        }
    }
}

#[test]
fn six_session_drops_in_ten_minutes_give_up() {
    let start = Instant::now();
    let mut reconnects = Vec::new();
    for i in 0..RECONNECT_LIMIT {
        let at = start + Duration::from_secs(i as u64);
        assert!(
            !session_drops_exhausted(&mut reconnects, at),
            "attempt {i} should still reconnect"
        );
        reconnects.push(at);
    }
    assert!(session_drops_exhausted(
        &mut reconnects,
        start + Duration::from_secs(30)
    ));
}

#[test]
fn session_drops_outside_the_window_do_not_count() {
    let start = Instant::now();
    let mut reconnects = vec![start; RECONNECT_LIMIT];
    assert!(!session_drops_exhausted(
        &mut reconnects,
        start + RECONNECT_WINDOW + Duration::from_secs(1)
    ));
    assert!(reconnects.is_empty());
}

#[test]
fn an_engine_change_during_connect_is_deferred() {
    let mut pending = false;
    assert!(defer_engine_replace(true, &mut pending));
    assert!(pending);
    assert!(!defer_engine_replace(false, &mut pending));
    assert!(pending, "finishing the attempt owns clearing the request");
}

/// #999: stalled playback reconnects its session three times in ten
/// minutes at most, so a network that is only slow is not reconnected
/// over and over; the window lets it try again later.
#[test]
fn stalled_playback_reconnects_three_times_in_ten_minutes() {
    let start = Instant::now();
    let (mut recoveries, mut total) = (Vec::new(), Vec::new());
    for _ in 0..STALL_RECOVERY_LIMIT {
        assert!(stall_recovery_allowed(&mut recoveries, &mut total, start));
    }
    assert!(!stall_recovery_allowed(&mut recoveries, &mut total, start));
    assert_eq!(
        recoveries.len(),
        STALL_RECOVERY_LIMIT,
        "a refusal is not counted"
    );
    assert!(stall_recovery_allowed(
        &mut recoveries,
        &mut total,
        start + RECONNECT_WINDOW
    ));
}

/// Recoveries that worked are taken back, but a route where each one
/// only seems to (the session comes back, the audio never does) still
/// stops after six in half an hour.
#[test]
fn stall_recoveries_that_worked_still_stop_at_six_in_half_an_hour() {
    let start = Instant::now();
    let (mut recoveries, mut total) = (Vec::new(), Vec::new());
    let mut allowed = 0;
    for stall in 0..20u64 {
        let at = start + Duration::from_secs(12 * stall);
        if stall_recovery_allowed(&mut recoveries, &mut total, at) {
            allowed += 1;
            recoveries.pop();
        }
    }
    assert_eq!(allowed, STALL_TOTAL_LIMIT);
    assert!(stall_recovery_allowed(
        &mut recoveries,
        &mut total,
        start + STALL_TOTAL_WINDOW
    ));
}

/// #999: a stall reported while the session is already reconnecting,
/// or with no engine, needs nothing: that reconnect's pickup loads the
/// song again. A late check for an engine already replaced does
/// nothing either.
#[test]
fn a_stall_during_a_reconnect_waits_for_its_pickup() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("stall-reconnect");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));

    worker.on_playback_stalled();
    worker.engine_busy = true;
    worker.on_playback_stalled();
    worker.engine_attempt = 3;
    worker.check_stalled_session(2);

    assert!(worker.stall_recoveries.is_empty());
    assert!(worker.reconnects.is_empty());
    assert!(worker.resume.is_some(), "the pickup still stands");
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::Playback(LocalPlayback::Failed(_))))
    );
}

#[test]
fn test_session_drop_when_unreachable_preserves_resume_and_skips_drop_counter() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("drop-unreachable");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");
    worker.network_reachable = false;
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));
    worker.reconnect_engine();
    assert!(worker.resume.is_some());
    assert!(worker.waiting_for_network);
    assert!(worker.reconnects.is_empty());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::WaitingForNetwork)))
    );
}

#[test]
fn test_network_restored_triggers_resume_and_reconnection() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("network-restored");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");
    worker.playback_grant = Some(Credentials::with_password("alice", "grant"));
    worker.network_reachable = false;
    worker.waiting_for_network = true;
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));

    let (commands, receiver) = mpsc::unbounded_channel();
    commands.send(Command::NetworkStatus(true)).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));

    assert!(!worker.waiting_for_network);
    assert!(worker.network_reachable);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Connecting)))
    );
}

#[test]
fn test_stale_connection_outcome_ignored() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("stale-outcome");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");
    worker.engine_attempt = 2;
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));
    let session_generation = worker.album_type_lookup.session_generation;

    worker.on_engine_connected(session_generation, None, Some("stale failure".into()), 1);

    assert!(worker.resume.is_some());
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::Playback(LocalPlayback::Failed(_))))
    );
}

#[test]
fn test_user_stop_clears_waiting_resume() {
    let (runtime, mut worker, _events) = super::authorization_tests::worker("user-load-clears");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");
    worker.waiting_for_network = true;
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));

    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::Player(PlayerCommand::Load(
            crate::player::LoadSpec::default(),
        )))
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));

    assert!(worker.resume.is_none());
    assert!(worker.waiting_for_network);
}

#[test]
fn test_connection_failure_while_offline_does_not_clear_resume() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("offline-failure");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");
    worker.network_reachable = false;
    worker.engine_attempt = 1;
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));
    let session_generation = worker.album_type_lookup.session_generation;

    worker.on_engine_connected(session_generation, None, Some("timed out".into()), 1);

    assert!(worker.resume.is_some());
    assert!(worker.waiting_for_network);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::WaitingForNetwork)))
    );
}

#[test]
fn test_offline_first_connection_failure_retains_credentials_for_recovery() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("offline-first-connect");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");
    assert!(worker.playback_grant.is_none());
    assert!(worker.pending_playback_grant.is_none());

    worker.network_reachable = false;
    let creds = Credentials::with_password("alice", "streaming-token");
    worker.connect_engine(creds);
    assert!(worker.pending_playback_grant.is_some());

    let session_generation = worker.album_type_lookup.session_generation;
    let attempt = worker.engine_attempt;
    worker.on_engine_connected(session_generation, None, Some("timed out".into()), attempt);

    assert!(worker.waiting_for_network);
    assert!(worker.pending_playback_grant.is_some());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::WaitingForNetwork)))
    );

    let (commands, receiver) = mpsc::unbounded_channel();
    commands.send(Command::NetworkStatus(true)).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));

    assert!(!worker.waiting_for_network);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Connecting)))
    );
}

#[test]
fn test_online_connection_failure_clears_pending_credentials() {
    let (runtime, mut worker, events) =
        super::authorization_tests::worker("online-connect-failure");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");
    worker.network_reachable = true;
    let creds = Credentials::with_password("alice", "bad-token");
    worker.connect_engine(creds);
    assert!(worker.pending_playback_grant.is_some());

    let session_generation = worker.album_type_lookup.session_generation;
    let attempt = worker.engine_attempt;
    worker.on_engine_connected(
        session_generation,
        None,
        Some("bad credentials".into()),
        attempt,
    );

    assert!(!worker.waiting_for_network);
    assert!(worker.pending_playback_grant.is_none());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Failed(_))))
    );
}

#[test]
fn test_reauthorization_during_outage_prefers_new_credentials_over_older_grant() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("reauth-during-outage");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");

    // Existing older playback grant
    worker.playback_grant = Some(Credentials::with_password("alice", "stale-grant"));

    // User reauthorizes with new credentials while offline
    worker.network_reachable = false;
    let new_creds = Credentials::with_password("alice", "fresh-token");
    worker.connect_engine(new_creds.clone());

    // Attempt fails while offline
    let session_generation = worker.album_type_lookup.session_generation;
    let attempt = worker.engine_attempt;
    worker.on_engine_connected(session_generation, None, Some("timed out".into()), attempt);

    assert!(worker.waiting_for_network);
    assert_eq!(worker.pending_playback_grant, Some(new_creds.clone()));

    // When network returns, resume_engine must prefer the new pending credentials over stale grant
    let (commands, receiver) = mpsc::unbounded_channel();
    commands.send(Command::NetworkStatus(true)).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));

    assert!(!worker.waiting_for_network);
    assert_eq!(worker.pending_playback_grant, Some(new_creds));
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Connecting)))
    );
}

#[test]
fn test_resume_engine_while_offline_suspends_and_does_not_connect() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("offline-resume-guard");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");

    worker.playback_grant = Some(Credentials::with_password("alice", "grant"));
    worker.network_reachable = false;
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));

    worker.resume_engine();

    assert!(worker.waiting_for_network);
    assert!(!worker.engine_busy);
    assert!(worker.resume.is_some());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::WaitingForNetwork)))
    );
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::Playback(LocalPlayback::Connecting)))
    );
}

#[test]
fn test_resume_engine_without_credentials_does_not_emit_waiting_for_network() {
    let (runtime, mut worker, events) = super::authorization_tests::worker("offline-no-grant");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");

    assert!(worker.playback_grant.is_none());
    assert!(worker.pending_playback_grant.is_none());
    worker.network_reachable = false;

    worker.resume_engine();

    assert!(!worker.waiting_for_network);
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::Playback(LocalPlayback::WaitingForNetwork)))
    );
}

#[test]
fn test_outage_ending_before_failed_attempt_reports_retries_and_preserves_resume() {
    let (runtime, mut worker, events) =
        super::authorization_tests::worker("outage-ends-before-failure");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");

    worker.playback_grant = Some(Credentials::with_password("alice", "grant"));
    worker.engine_attempt = 1;
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));
    let session_generation = worker.album_type_lookup.session_generation;

    // Connection was in flight when outage occurred
    worker.engine_busy = true;
    let (commands, receiver) = mpsc::unbounded_channel();
    // Network went down
    commands.send(Command::NetworkStatus(false)).unwrap();
    // Network returned before engine attempt finished
    commands.send(Command::NetworkStatus(true)).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));

    assert!(worker.network_reachable);
    assert!(worker.waiting_for_network);

    // Now the failed engine connection from during the outage reports
    worker.on_engine_connected(
        session_generation,
        None,
        Some("Connecting to Spotify timed out".into()),
        1,
    );

    // It must preserve resume, not emit Failed, and schedule a retry
    assert!(worker.resume.is_some());
    let recorded = events.try_iter().collect::<Vec<_>>();
    assert!(
        recorded
            .iter()
            .all(|event| !matches!(event, Event::Playback(LocalPlayback::Failed(_))))
    );
    assert!(
        recorded
            .iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Connecting)))
    );
}

#[test]
fn test_terminal_credential_failure_after_outage_is_not_retried() {
    let (runtime, mut worker, events) =
        super::authorization_tests::worker("terminal-failure-after-outage");
    let _entered = runtime.enter();
    super::authorization_tests::verify(&mut worker, ApiSource::Shared, "alice");

    worker.playback_grant = Some(Credentials::with_password("alice", "grant"));
    worker.engine_attempt = 1;
    worker.resume = Some(PlaybackResume::Track(crate::player::LoadSpec::default()));
    let session_generation = worker.album_type_lookup.session_generation;

    // Waiting for network flagged from an outage
    worker.waiting_for_network = true;
    worker.network_reachable = true;

    // Terminal credential error reported
    worker.on_engine_connected(
        session_generation,
        None,
        Some("Spotify rejected the saved sign-in. Please sign in again.".into()),
        1,
    );

    assert!(!worker.waiting_for_network);
    assert!(worker.resume.is_none());
    assert!(worker.pending_playback_grant.is_none());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Failed(_))))
    );
}

#[test]
fn remove_playlist_rows_without_session_explains_local_vs_repeated_need() {
    let (_runtime, worker, events) =
        super::authorization_tests::worker("remove-rows-without-session");

    worker.remove_playlist_rows(
        "edit".into(),
        vec![session_reads::RemovedRow {
            uri: "spotify:local:Artist:Album:Song:180".into(),
            position: Some(0),
            copy: Some(0),
        }],
    );
    worker.remove_playlist_rows(
        "edit".into(),
        vec![session_reads::RemovedRow {
            uri: "spotify:track:twice".into(),
            position: Some(1),
            copy: Some(1),
        }],
    );

    let messages: Vec<String> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Api(response) => match *response {
                ApiResponse::PlaylistItemsChanged {
                    result: Err(error), ..
                } => Some(error.to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        messages,
        vec![
            "Removing a local file from a playlist needs local playback. Try again when connected.",
            "Removing one copy of a repeated song needs local playback. Try again when connected.",
        ]
    );
}
