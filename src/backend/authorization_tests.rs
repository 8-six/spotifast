#[test]
fn failed_connect_resolution_keeps_only_current_cast_results() {
    let cast = crate::zeroconf::Receiver {
        name: "Current Cast".into(),
        device_id: Some("cast".into()),
        address: "192.0.2.1".parse().unwrap(),
        port: 8009,
        path: "/".into(),
        cast: true,
    };
    let connect = crate::zeroconf::Receiver {
        cast: false,
        ..cast.clone()
    };
    let final_rows = receiver_snapshot(vec![connect, cast.clone()], |_| {
        Err(anyhow::anyhow!("HTTP client initialization failed"))
    });
    assert_eq!(final_rows, [cast]);
    // A service removed during the browse must not survive through progress.
    assert!(receiver_snapshot(Vec::new(), |_| Err(anyhow::anyhow!("failed"))).is_empty());
    assert!(receiver_snapshot(final_rows, |_| Ok(Vec::new())).is_empty());
}

#[test]
fn opening_the_picker_again_does_not_start_a_second_receiver_scan() {
    let (runtime, mut worker, _) = worker("coalesce-receiver-scan");
    let _entered = runtime.enter();
    let pending = runtime.spawn(std::future::pending::<()>());
    let id = pending.id();
    worker.receiver_discovery = Some(pending);
    worker.discover_receivers();
    assert_eq!(worker.receiver_discovery.as_ref().unwrap().id(), id);
    worker.receiver_discovery.take().unwrap().abort();
}
use super::*;

#[test]
fn playlist_cache_store_does_not_hold_up_the_command_loop() {
    let (runtime, mut worker, events) = worker("playlist-cache-command-loop");
    worker
        .api
        .install(ApiSource::Shared, AccountId::new("alice"))
        .unwrap();
    let path = worker
        .dirs
        .account_playlist_cache_dir("alice")
        .join("mix.json");
    let root = worker.dirs.cache.parent().unwrap().to_path_buf();
    let lock = playlist_cache_lock(&path).unwrap();
    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::StorePlaylistCache {
            id: "mix".into(),
            generation: 1,
            snapshot: "old".into(),
            rows: PlaylistCacheRows::Replace(vec![PlaylistItem::default()]),
            total: 1,
            next_offset: None,
        })
        .unwrap();
    commands
        .send(Command::ConfigurePersonalWebApp(None))
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    let thread = std::thread::spawn(move || runtime.block_on(worker.run(receiver)));

    let deadline = Instant::now() + Duration::from_secs(2);
    let handled_next_command = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break false;
        }
        match events.recv_timeout(remaining) {
            Ok(Event::WebApp { client_id: None }) => break true,
            Ok(_) => continue,
            Err(_) => break false,
        }
    };
    drop(lock);
    thread.join().unwrap();
    assert!(
        handled_next_command,
        "a pending disk write blocked the command loop"
    );
    assert_eq!(read_playlist_manifest(&path).unwrap().snapshot, "old");
    std::fs::remove_dir_all(root).unwrap();
}

/// Signing out removes every account's cached library: playlist pages,
/// the playlist list, Home and Liked Songs. A playlist page still being
/// written when it happens is removed with the rest, not left behind.
#[test]
fn signing_out_removes_the_account_caches_after_pending_writes() {
    let (runtime, mut worker, _events) = worker("sign-out-purges-caches");
    worker
        .api
        .install(ApiSource::Shared, AccountId::new("alice"))
        .unwrap();
    let root = worker.dirs.cache.parent().unwrap().to_path_buf();
    let others = [
        worker.dirs.library_cache_file("alice"),
        worker.dirs.home_cache_file("alice"),
        worker.dirs.liked_songs_cache_file("alice"),
        worker
            .dirs
            .account_playlist_cache_dir("bob")
            .join("theirs.json"),
    ];
    for file in &others {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"{}").unwrap();
    }
    let path = worker
        .dirs
        .account_playlist_cache_dir("alice")
        .join("mix.json");
    let dirs = worker.dirs.account_cache_dirs();
    // The page write waits on this lock while the sign-out arrives.
    let lock = playlist_cache_lock(&path).unwrap();
    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::StorePlaylistCache {
            id: "mix".into(),
            generation: 1,
            snapshot: "old".into(),
            rows: PlaylistCacheRows::Replace(vec![PlaylistItem::default()]),
            total: 1,
            next_offset: None,
        })
        .unwrap();
    commands.send(Command::SignOut).unwrap();
    commands.send(Command::Shutdown).unwrap();
    let thread = std::thread::spawn(move || runtime.block_on(worker.run(receiver)));
    std::thread::sleep(Duration::from_millis(200));
    drop(lock);
    thread.join().unwrap();

    for dir in &dirs {
        assert!(!dir.exists(), "{} was left behind", dir.display());
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// The account caches go in command order: an account that signs in
/// right after a sign-out keeps what it stores, even while a page of
/// the previous account still holds the removal of the pages back.
#[test]
fn a_sign_in_right_after_sign_out_keeps_its_caches() {
    let (runtime, mut worker, events) = worker("sign-out-then-sign-in");
    worker
        .api
        .install(ApiSource::Shared, AccountId::new("alice"))
        .unwrap();
    let api = worker.api.clone();
    let root = worker.dirs.cache.parent().unwrap().to_path_buf();
    let theirs = [
        worker.dirs.library_cache_file("alice"),
        worker.dirs.home_cache_file("alice"),
    ];
    for file in &theirs {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"{}").unwrap();
    }
    let mine = [
        worker.dirs.library_cache_file("carol"),
        worker.dirs.home_cache_file("carol"),
    ];
    let path = worker
        .dirs
        .account_playlist_cache_dir("alice")
        .join("mix.json");
    let lock = playlist_cache_lock(&path).unwrap();
    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::StorePlaylistCache {
            id: "mix".into(),
            generation: 1,
            snapshot: "old".into(),
            rows: PlaylistCacheRows::Replace(vec![PlaylistItem::default()]),
            total: 1,
            next_offset: None,
        })
        .unwrap();
    commands.send(Command::SignOut).unwrap();
    let thread = std::thread::spawn(move || runtime.block_on(worker.run(receiver)));
    let deadline = Instant::now() + Duration::from_secs(5);
    let signed_out = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(remaining) {
            Ok(Event::Auth(AuthStatus::SignedOut)) => break true,
            Ok(_) => continue,
            Err(_) => break false,
        }
    };
    api.install(ApiSource::Shared, AccountId::new("carol"))
        .unwrap();
    commands
        .send(Command::StoreLibraryCache(
            crate::account_cache::Cache::new("carol".into(), Vec::new()),
        ))
        .unwrap();
    commands
        .send(Command::StoreHomeCache(crate::account_cache::Cache::new(
            "carol".into(),
            crate::model::HomeSnapshot::default(),
        )))
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    drop(lock);
    thread.join().unwrap();

    assert!(signed_out);
    for file in &theirs {
        assert!(!file.exists(), "{} was left behind", file.display());
    }
    assert!(
        !path.exists(),
        "the previous account's page was left behind"
    );
    for file in &mine {
        assert!(file.exists(), "{} was removed", file.display());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn playlist_cache_writer_rejects_excess_snapshots_without_blocking_commands() {
    let (runtime, mut worker, events) = worker("playlist-cache-bounded-writes");
    worker
        .api
        .install(ApiSource::Shared, AccountId::new("alice"))
        .unwrap();
    let path = worker
        .dirs
        .account_playlist_cache_dir("alice")
        .join("mix.json");
    let root = worker.dirs.cache.parent().unwrap().to_path_buf();
    let lock = playlist_cache_lock(&path).unwrap();
    let (commands, receiver) = mpsc::unbounded_channel();
    for generation in 0..4 {
        commands
            .send(Command::StorePlaylistCache {
                id: "mix".into(),
                generation,
                snapshot: format!("snapshot-{generation}"),
                rows: PlaylistCacheRows::Replace(vec![PlaylistItem::default()]),
                total: 1,
                next_offset: None,
            })
            .unwrap();
    }
    commands
        .send(Command::ConfigurePersonalWebApp(None))
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    let thread = std::thread::spawn(move || runtime.block_on(worker.run(receiver)));

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut rejected = 0;
    let handled_next_command = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break false;
        }
        match events.recv_timeout(remaining) {
            Ok(Event::PlaylistCacheStored { success: false, .. }) => rejected += 1,
            Ok(Event::WebApp { client_id: None }) => break true,
            Ok(_) => {}
            Err(_) => break false,
        }
    };
    drop(lock);
    thread.join().unwrap();
    assert!(
        handled_next_command,
        "cache writes blocked the command loop"
    );
    assert!(rejected >= 2, "only one write may wait behind the writer");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test(start_paused = true)]
async fn engine_deadline_reaches_final_access_point_after_stalled_retries() {
    let started = tokio::time::Instant::now();
    let mut attempts = Vec::new();
    let result = connect_engine_with_deadline(async {
        // Resolver and other setup work also spend the outer budget.
        tokio::time::sleep(Duration::from_secs(10)).await;
        // Model the pinned librespot cap: six APs, two five-second
        // connection attempts per AP. The final retry succeeds.
        for ap in 0..6 {
            for retry in 0..2 {
                attempts.push((ap, retry));
                if (ap, retry) == (5, 1) {
                    return ap;
                }
                assert!(
                    tokio::time::timeout(Duration::from_secs(5), std::future::pending::<()>())
                        .await
                        .is_err()
                );
            }
        }
        unreachable!("the final fallback should connect");
    })
    .await;

    assert_eq!(result.unwrap(), 5);
    assert_eq!(
        attempts,
        (0..6).flat_map(|ap| [(ap, 0), (ap, 1)]).collect::<Vec<_>>()
    );
    assert_eq!(started.elapsed(), Duration::from_secs(65));
}

#[test]
fn proxy_changes_compare_with_the_running_engine() {
    const CHILD: &str = "SPOTIFAST_PROXY_SNAPSHOT_TEST";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "backend::authorization_tests::proxy_changes_compare_with_the_running_engine",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("NO_PROXY", "*")
            .env("no_proxy", "*")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    // The system proxy has been removed since the engine connected.
    // Resolve it in a child process so the test never alters desktop settings
    // or the environment used by concurrently running tests.
    assert_eq!(ProxyConfig::System.librespot_url(), None);
    let old_url = reqwest::Url::parse("http://127.0.0.1:7890/").unwrap();
    let (runtime, mut worker, _) = worker("proxy-snapshot");
    let _entered = runtime.enter();
    worker.engine_config.proxy = ProxyConfig::System;
    worker.engine_proxy = Some(old_url.clone());
    worker.signed_in = true;
    worker.engine_busy = true;
    worker.change_proxy(1, ProxyConfig::Off, None);
    assert!(
        worker.engine_restart_pending,
        "Off must discard an in-flight connection using the former system proxy"
    );
    assert_eq!(worker.engine_proxy, Some(old_url));
    assert_eq!(worker.engine_config.proxy, ProxyConfig::Off);

    let http = crate::settings::Settings {
        proxy_mode: crate::settings::ProxyMode::Http,
        proxy_host: "127.0.0.1".into(),
        proxy_port: "7890".into(),
        ..Default::default()
    };
    let socks = crate::settings::Settings {
        proxy_mode: crate::settings::ProxyMode::Socks,
        ..http.clone()
    };
    let other = crate::settings::Settings {
        proxy_port: "7891".into(),
        ..http.clone()
    };
    // Every choice is compared with the old connection, even after a
    // previous Apply has updated the saved policy while reconnecting.
    for (next, restart) in [
        (ProxyConfig::System, true),
        (socks.proxy_config().unwrap(), true),
        (other.proxy_config().unwrap(), true),
        (http.proxy_config().unwrap(), false),
    ] {
        assert_eq!(worker.apply_proxy(next).unwrap(), restart);
    }
    worker.engine_proxy = None;
    for (next, restart) in [
        (ProxyConfig::Off, false),
        (ProxyConfig::System, false),
        (socks.proxy_config().unwrap(), false),
        (http.proxy_config().unwrap(), true),
    ] {
        assert_eq!(worker.apply_proxy(next).unwrap(), restart);
    }
}

#[test]
fn proxy_restoration_defers_work_without_blocking_shutdown() {
    let (runtime, mut worker, _) = worker("proxy-restore-barrier");
    worker.restoring_proxy = true;
    let mut audio = worker.engine_config.clone();
    audio.proxy = ProxyConfig::System;
    let (commands, receiver) = mpsc::unbounded_channel();
    commands.send(Command::RestartEngine(audio)).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(1), worker.run(receiver))
            .await
            .unwrap();
    });
    assert_eq!(worker.waiting_for_proxy.len(), 1);
    assert_eq!(worker.engine_config.proxy, ProxyConfig::Off);
}

#[test]
fn a_refusal_for_a_restricted_device_sends_the_command_over_connect() {
    let refused = |status, message: &str| ApiResponse::Remote {
        action: RemoteAction::Pause,
        result: Err(ApiError::Status {
            status,
            message: message.into(),
        }),
    };
    assert!(!refused_as_restricted(&refused(
        403,
        "Player command failed: Restriction violated"
    )));
    assert!(refused_as_restricted(&refused(
        403,
        "Player command failed: Restricted device"
    )));
    assert!(!refused_as_restricted(&refused(
        403,
        "Player command failed: Premium required"
    )));
    assert!(!refused_as_restricted(&refused(404, "Restricted device")));
    assert!(!refused_as_restricted(&ApiResponse::Remote {
        action: RemoteAction::Pause,
        result: Ok(()),
    }));
    let batch = |added| ApiResponse::QueueBatchAdded {
        request: 1,
        added,
        result: Err(ApiError::Status {
            status: 403,
            message: "Restricted device".into(),
        }),
    };
    assert!(refused_as_restricted(&batch(0)));
    assert!(!refused_as_restricted(&batch(2)));

    let pause = |device_id: Option<&str>| ApiRequest::Remote {
        action: RemoteAction::Pause,
        device_id: device_id.map(str::to_string),
        play: None,
        position_ms: 0,
        percent: 0,
        flag: false,
        repeat: String::new(),
    };
    assert_eq!(command_device(&pause(Some("move"))), Some(Some("move")));
    assert_eq!(command_device(&pause(None)), Some(None));
    assert_eq!(command_device(&ApiRequest::Devices), None);
}

/// A session that drops on its own comes back at the level being heard,
/// exactly, not at the level the app launched with. Music turned down
/// to 5% after launch used to come back at the previous session's 80%.
#[test]
fn a_dropped_session_comes_back_at_the_level_being_heard() {
    let (runtime, mut worker, _) = worker("reconnect-volume");
    worker.signed_in = true;
    worker.engine_config.initial_volume = crate::app::percent_to_volume(80);
    worker.heard = Some(Heard::at(crate::app::percent_to_volume(5)));
    let (commands, receiver) = mpsc::unbounded_channel();
    commands.send(Command::Reconnect).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(1), worker.run(receiver))
            .await
            .unwrap();
    });
    assert_eq!(
        worker.engine_config.initial_volume,
        crate::app::percent_to_volume(5),
        "the next engine must start where the last one was heard"
    );
    assert!(
        worker.heard.is_none(),
        "what was heard goes with its engine"
    );
}

/// Signing out takes the engine down outside the reconnect path. The
/// engine that playback is enabled with afterwards starts where the last
/// one was heard as well.
#[test]
fn signing_out_keeps_the_level_being_heard_for_the_next_engine() {
    let (runtime, mut worker, _) = worker("sign-out-volume");
    let _entered = runtime.enter();
    worker.signed_in = true;
    worker.engine_config.initial_volume = crate::app::percent_to_volume(80);
    worker.heard = Some(Heard::at(crate::app::percent_to_volume(5)));
    worker.sign_out();
    assert_eq!(
        worker.engine_config.initial_volume,
        crate::app::percent_to_volume(5)
    );
    assert!(worker.heard.is_none());
}

#[test]
fn signing_out_discards_restricted_devices_and_late_discovery_results() {
    let (runtime, mut worker, _) = worker("sign-out-connect");
    let _entered = runtime.enter();
    let previous = Arc::clone(&worker.connect);
    let device = Device {
        id: Some("sonos".into()),
        is_restricted: true,
        ..Default::default()
    };
    previous.observe_playing(1, Some(&device), None);
    assert_eq!(
        worker.connect.restricted_target(None).as_deref(),
        Some("sonos")
    );
    worker.sign_out();
    previous.remember(&[crate::zeroconf::Receiver {
        name: "Old discovery".into(),
        device_id: Some("late-speaker".into()),
        address: "127.0.0.1".parse().unwrap(),
        port: 1400,
        path: "/spotifyzc".into(),
        cast: false,
    }]);
    assert_eq!(worker.connect.restricted_target(None), None);
    assert_eq!(worker.connect.restricted_target(Some("sonos")), None);
    assert_eq!(worker.connect.restricted_target(Some("late-speaker")), None);
}

#[test]
fn an_invalid_saved_proxy_keeps_restored_network_work_blocked() {
    let (runtime, mut worker, events) = worker("proxy-restore-invalid");
    let _entered = runtime.enter();
    let invalid = ProxyConfig::Invalid("Proxy port must be a number".into());
    worker.engine_config.proxy = invalid.clone();
    worker.restoring_proxy = true;
    worker.on_proxy_restored(
        worker.credentials.lease(CredentialSlot::Proxy),
        Ok(crate::credentials::Loaded {
            grant: None,
            warning: None,
        }),
    );
    assert!(worker.http.client().is_err());
    assert!(!worker.restoring_proxy);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::ProxyRestored { config, .. } if config == invalid))
    );
}

#[test]
fn explicit_proxy_apply_can_complete_before_native_restoration() {
    let (runtime, mut worker, events) = worker("proxy-restore-apply");
    let _entered = runtime.enter();
    worker.restoring_proxy = true;
    let old = worker.credentials.lease(CredentialSlot::Proxy);
    worker.change_proxy(1, ProxyConfig::System, None);
    assert!(!worker.restoring_proxy);
    assert!(worker.http.client().is_ok());
    worker.on_proxy_restored(
        old,
        Ok(crate::credentials::Loaded {
            grant: None,
            warning: None,
        }),
    );
    assert_eq!(worker.engine_config.proxy, ProxyConfig::System);
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::ProxyRestored { .. }))
    );
}

#[test]
fn audio_settings_cannot_revert_a_proxy_waiting_for_its_ui_acknowledgement() {
    let (runtime, mut worker, _) = worker("proxy-audio-restart");
    let old_audio = worker.engine_config.clone();
    let settings = crate::settings::Settings {
        proxy_mode: crate::settings::ProxyMode::Http,
        proxy_host: "127.0.0.1".into(),
        proxy_port: "8080".into(),
        ..Default::default()
    };
    let proxy = settings.proxy_config().unwrap();
    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::ApplyProxy {
            request: 1,
            config: proxy.clone(),
        })
        .unwrap();
    commands.send(Command::RestartEngine(old_audio)).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));
    assert_eq!(worker.engine_config.proxy, proxy);
}

#[test]
fn a_rejected_proxy_change_does_not_replace_the_live_configuration() {
    let (runtime, mut worker, events) = worker("rejected-proxy");
    let _entered = runtime.enter();
    let original = worker.engine_config.proxy.clone();
    let bad = ProxyConfig::Invalid("Proxy port must be a number".into());
    worker.change_proxy(1, bad.clone(), None);
    assert_eq!(worker.engine_config.proxy, original);
    assert!(!worker.engine_restart_pending);
    assert!(worker.http.client().is_ok());
    let answers: Vec<_> = events.try_iter().collect();
    assert_eq!(answers.len(), 1);
    assert!(
        matches!(&answers[0], Event::ProxyApplied { config, result: Err(_), .. } if config == &bad)
    );
}

#[test]
fn expired_grants_are_forgotten_and_a_new_sign_in_completes_without_restart() {
    let (runtime, mut worker, events) = worker("expired-then-sign-in");
    runtime.block_on(async {
        verify(&mut worker, ApiSource::Shared, "alice");
        let old = worker.credentials.lease(CredentialSlot::Shared);
        let grant = StoredGrant::Web(crate::auth::StoredToken {
            client_id: "dummy-shared-client".into(),
            access_token: "dummy-expired-access".into(),
            refresh_token: "dummy-rejected-refresh".into(),
            ..Default::default()
        });
        old.save(grant).await.unwrap();
        worker.on_web_verification_failed(
            ApiSource::Shared,
            ApiError::SignInExpired {
                api_source: ApiSource::Shared,
            },
        );
        assert!(!old.current());
        assert!(!worker.signed_in);
        assert!(
            worker
                .credentials
                .lease(CredentialSlot::Shared)
                .load()
                .await
                .unwrap()
                .grant
                .is_none()
        );
        let _ = events.try_iter().collect::<Vec<_>>();
        verify(&mut worker, ApiSource::Shared, "alice");
        assert!(worker.signed_in);
        assert!(
            events
                .try_iter()
                .any(|event| matches!(event, Event::Auth(AuthStatus::Connected { .. })))
        );
    });
}

/// Spotify refusing the shared grant of a listener who also has a
/// personal app leaves them signed in with it; refusing the personal
/// app's grant too, the last one, signs them out.
#[test]
fn a_refused_shared_grant_leaves_the_personal_app_signed_in() {
    let (runtime, mut worker, events) = worker("refused-shared-keeps-personal");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    verify(&mut worker, ApiSource::Personal, "alice");
    let _ = events.try_iter().collect::<Vec<_>>();
    let finished = |worker: &Worker, expired: ApiSource| Command::ApiFinished {
        generation: *worker.session.borrow(),
        home_account: None,
        response: Box::new(ApiResponse::Me(Err(ApiError::SignInExpired {
            api_source: expired,
        }))),
        expired: vec![expired],
        shared_lease: worker.credentials.lease(CredentialSlot::Shared),
        personal_lease: worker.credentials.lease(CredentialSlot::Personal),
    };
    let (commands, receiver) = mpsc::unbounded_channel();
    commands.send(finished(&worker, ApiSource::Shared)).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));
    assert!(worker.signed_in);
    assert!(!worker.api.has_shared());
    assert!(worker.api.personal_ready());
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Auth(AuthStatus::Failed(_))))
    );

    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(finished(&worker, ApiSource::Personal))
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));
    assert!(!worker.signed_in);
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Auth(AuthStatus::Refused(SignInProblem::Expired))
    )));
}

/// The sign-in screen's button signs in with the Client ID typed there,
/// and its problems show on that screen rather than as a toast behind
/// it. What cannot be a Client ID never reaches the browser, and shared
/// access takes no new sign-ins.
#[test]
fn the_sign_in_screen_signs_in_with_the_listeners_own_app() {
    let _turn = WEB_PORT.lock().unwrap_or_else(|poison| poison.into_inner());
    let (runtime, mut worker, events) = worker("sign-in-with-personal");
    let _entered = runtime.enter();
    // Held by this test, so the sign-in below finds it taken. Another test
    // process may hold it for a moment: wait for our turn rather than rely
    // on theirs lasting long enough.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let _occupied = loop {
        match std::net::TcpListener::bind(("127.0.0.1", crate::auth::WEB_REDIRECT_PORT)) {
            Ok(listener) => break listener,
            Err(error) => {
                assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
                assert!(std::time::Instant::now() < deadline, "port never freed");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    };
    for typed in [
        None,
        Some("".into()),
        Some("https://developer.spotify.com".into()),
    ] {
        worker.sign_in(typed);
        let received: Vec<_> = events.try_iter().collect();
        assert!(received.iter().any(|event| matches!(
            event,
            Event::Auth(AuthStatus::Refused(SignInProblem::MalformedClientId))
        )));
        assert_eq!(worker.authorization_attempt, 0);
    }

    worker.sign_in_source(ApiSource::Shared);
    assert!(worker.cancel_signin.is_none());
    assert_eq!(
        worker.api.state(ApiSource::Shared),
        SessionState::Unavailable
    );

    let id = "0123456789abcdef0123456789abcdef";
    worker.sign_in(Some(format!(" {id} ")));
    assert_eq!(worker.web_client_id.as_deref(), Some(id));
    let received: Vec<_> = events.try_iter().collect();
    assert!(received.iter().any(|event| matches!(event,
        Event::Auth(AuthStatus::Failed(message)) if message.contains("8989")
    )));
    assert!(
        !received
            .iter()
            .any(|event| matches!(event, Event::Error(_)))
    );
    assert_eq!(
        worker.api.state(ApiSource::Shared),
        SessionState::Unavailable
    );
}

/// Choosing another app in Settings while it is the only grant, and
/// never finishing its sign-in, returns to the sign-in screen rather
/// than leaving an app that nothing answers.
#[test]
fn an_unfinished_switch_of_the_only_app_returns_to_sign_in() {
    let (runtime, mut worker, events) = worker("unfinished-switch");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Personal, "alice");
    worker.api.clear(ApiSource::Personal);
    worker.authorizing_source = Some(ApiSource::Personal);
    let _ = events.try_iter().collect::<Vec<_>>();
    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::SignInEnded {
            source: ApiSource::Personal,
            attempt: worker.authorization_attempt,
        })
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));
    assert!(!worker.signed_in);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Auth(AuthStatus::SignedOut)))
    );
}

/// Spotify refusing the shared grant with nothing else signed in sends
/// the listener to set up their own app, and says why; a personal app
/// that does not let the account in says that instead.
#[test]
fn refusals_say_what_to_do() {
    let (runtime, mut worker, events) = worker("refusals");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.on_web_verification_failed(
        ApiSource::Shared,
        ApiError::SignInExpired {
            api_source: ApiSource::Shared,
        },
    );
    let received: Vec<_> = events.try_iter().collect();
    assert!(received.iter().any(|event| matches!(
        event,
        Event::Auth(AuthStatus::Refused(SignInProblem::SharedRetired))
    )));
    assert!(
        received
            .iter()
            .any(|event| matches!(event, Event::SharedGrant(false)))
    );
    assert!(
        !received
            .iter()
            .any(|event| matches!(event, Event::Error(_)))
    );

    worker
        .api
        .set_state(ApiSource::Personal, SessionState::Authorizing);
    worker.on_web_verification_failed(
        ApiSource::Personal,
        ApiError::Status {
            status: 403,
            message: "Check settings on developer.spotify.com/dashboard".into(),
        },
    );
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Auth(AuthStatus::Refused(SignInProblem::AccountNotAllowed))
    )));
}

#[test]
fn old_api_and_verification_errors_cannot_sign_out_a_new_session() {
    let (runtime, mut worker, events) = worker("old-api-after-sign-in");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    let generation = *worker.session.borrow();
    let shared = worker.credentials.lease(CredentialSlot::Shared);
    let personal = worker.credentials.lease(CredentialSlot::Personal);
    worker.sign_out();
    verify(&mut worker, ApiSource::Shared, "bob");
    let _ = events.try_iter().collect::<Vec<_>>();
    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::ApiFinished {
            generation,
            home_account: None,
            response: Box::new(ApiResponse::Me(Err(ApiError::SignInExpired {
                api_source: ApiSource::Shared,
            }))),
            expired: vec![ApiSource::Shared],
            shared_lease: shared.clone(),
            personal_lease: personal,
        })
        .unwrap();
    commands
        .send(Command::WebVerificationFailed {
            source: ApiSource::Shared,
            lease: shared,
            attempt: 0,
            error: ApiError::SignInExpired {
                api_source: ApiSource::Shared,
            },
        })
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));
    assert!(worker.signed_in);
    assert_eq!(worker.api.account(), Some(AccountId::new("bob")));
    assert!(events.try_iter().next().is_none());
}

#[test]
fn prerelease_waits_for_restore_and_reports_a_missing_playback_grant() {
    let (_runtime, mut worker, events) = worker("prerelease-cold-start");
    worker.signed_in = true;
    worker.restore_pending[CredentialSlot::Playback.index()] = true;
    worker.prerelease_waiting = Some(("spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL".into(), 4));
    worker.start_prerelease();
    assert!(worker.prerelease_waiting.is_some());
    assert!(events.try_recv().is_err());
    worker.on_credentials_restored(
        CredentialSlot::Playback,
        worker.credentials.lease(CredentialSlot::Playback),
        Ok(crate::credentials::Loaded {
            grant: None,
            warning: None,
        }),
    );
    assert!(worker.prerelease_waiting.is_none());
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Prerelease {
            generation: 4,
            result: Err(_),
            ..
        }
    )));
}

/// #1552: folders open on the backend, so demo mode, which keeps
/// Spotify requests off, must still let them through.
#[test]
fn offline_backend_still_opens_folders_but_not_spotify_requests() {
    assert!(Backend::runs_offline(&Command::OpenFolder(
        "/tmp/skins".into()
    )));
    assert!(!Backend::runs_offline(&Command::SoloistDevice(None)));
}

/// Tests drop their app without shutting it down. Every one used to leave
/// its threads running, until macOS refused to start another.
#[test]
fn dropping_a_backend_ends_its_worker() {
    let root = std::env::temp_dir().join(format!("spotifast-backend-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dirs = AppDirs {
        config: root.join("config"),
        state: root.join("state"),
        cache: root.join("cache"),
    };
    let config = crate::app::engine_config(
        &dirs,
        &crate::settings::Settings::default(),
        ProxyConfig::Off,
        crate::vis::AudioTap::new(),
        crate::eq::shared(),
        Default::default(),
    );
    let mut backend = Backend::spawn(dirs, config, None, Waker::default(), false);
    let thread = backend.thread.take().unwrap();
    // Dropped as the app drops it: with its thread still running.
    let (finished, wait) = std::sync::mpsc::channel();
    backend.thread = Some(std::thread::spawn(move || {
        let _ = thread.join();
        let _ = finished.send(());
    }));
    drop(backend);

    wait.recv_timeout(Duration::from_secs(20))
        .expect("the worker still runs after its backend was dropped");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn offline_prerelease_without_playback_credentials_reports_authorization_before_reconnect() {
    let (runtime, mut worker, events) = worker("prerelease-offline-no-grant");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    let uri = "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL";
    let (commands, receiver) = mpsc::unbounded_channel();
    commands.send(Command::NetworkStatus(false)).unwrap();
    commands
        .send(Command::Prerelease {
            uri: uri.into(),
            generation: 8,
        })
        .unwrap();
    commands.send(Command::NetworkStatus(true)).unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));

    assert!(worker.prerelease_waiting.is_none());
    assert!(!worker.waiting_for_network);
    assert!(!worker.engine_busy);
    let received = events.try_iter().collect::<Vec<_>>();
    let failure = received.iter().position(|event| {
        matches!(
            event,
            Event::Prerelease {
                uri: returned_uri,
                generation: 8,
                result: Err(error),
            } if returned_uri == uri && error.contains("playback authorization")
        )
    });
    let reconnected = received
        .iter()
        .position(|event| matches!(event, Event::NetworkStatus(true)));
    assert!(failure.unwrap() < reconnected.unwrap());
}

#[test]
fn prerelease_waits_for_network_without_losing_the_pending_page() {
    let (runtime, mut worker, events) = worker("prerelease-offline");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.playback_grant = Some(Credentials::with_password("alice", "grant"));
    worker.network_reachable = false;
    worker.prerelease_waiting = Some(("spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL".into(), 5));
    worker.start_prerelease();
    assert!(worker.prerelease_waiting.is_some());
    assert!(worker.waiting_for_network);
    assert!(!worker.engine_busy);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Prerelease { .. }))
    );
}

#[test]
fn prerelease_waits_with_fresh_pending_credentials_while_offline() {
    let (runtime, mut worker, events) = worker("prerelease-pending-offline");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.pending_playback_grant = Some(Credentials::with_password("alice", "fresh-grant"));
    worker.network_reachable = false;
    worker.prerelease_waiting = Some(("spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL".into(), 7));
    worker.start_prerelease();
    assert!(worker.prerelease_waiting.is_some());
    assert!(worker.waiting_for_network);
    assert!(worker.pending_playback_grant.is_some());
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Prerelease { .. }))
    );
}

#[test]
fn terminal_playback_failure_finishes_a_queued_prerelease() {
    let (runtime, mut worker, events) = worker("prerelease-terminal-error");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.prerelease_waiting = Some(("spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL".into(), 6));
    worker.on_engine_connected(
        worker.album_type_lookup.session_generation,
        None,
        Some("bad credentials".into()),
        worker.engine_attempt,
    );
    assert!(worker.prerelease_waiting.is_none());
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Prerelease {
            generation: 6,
            result: Err(_),
            ..
        }
    )));
}

/// Successful fallback cards still revoke the expired personal grant on the command loop.
#[test]
fn successful_home_fallback_clears_only_the_expired_personal_grant() {
    let (runtime, mut worker, events) = worker("home-fallback-expiration");
    let _entered = runtime.enter();
    for source in [ApiSource::Shared, ApiSource::Personal] {
        worker.api.install(source, AccountId::new("alice")).unwrap();
    }
    let personal_lease = worker.credentials.lease(CredentialSlot::Personal);
    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::ApiFinished {
            generation: *worker.session.borrow(),
            home_account: Some(AccountId::new("alice")),
            response: Box::new(ApiResponse::MadeForYou {
                generation: 1,
                personalized: false,
                result: Ok(Vec::new()),
                top_mixes: Err(ApiError::RateLimited),
                home: Ok(Vec::new()),
            }),
            expired: vec![ApiSource::Personal],
            shared_lease: worker.credentials.lease(CredentialSlot::Shared),
            personal_lease: personal_lease.clone(),
        })
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));
    assert!(!personal_lease.current());
    assert!(!worker.api.personal_ready());
    assert_eq!(worker.api.account(), Some(AccountId::new("alice")));
    assert!(events.try_iter().any(|event| matches!(
        event, Event::Api(response) if matches!(response.as_ref(),
            ApiResponse::MadeForYou { personalized: false, result: Ok(_), .. })
    )));
}

/// A Home answer cannot cross account replacement or grant renewal without sign-out.
#[test]
fn late_home_answers_are_discarded_after_reauthorization() {
    for replace_account in [false, true] {
        let (runtime, mut worker, events) = worker("late-home-reauthorization");
        let _entered = runtime.enter();
        worker
            .api
            .install(ApiSource::Shared, AccountId::new("alice"))
            .unwrap();
        let shared_lease = worker.credentials.lease(CredentialSlot::Shared);
        let personal_lease = worker.credentials.lease(CredentialSlot::Personal);
        if replace_account {
            worker.api.clear(ApiSource::Shared);
            worker
                .api
                .install(ApiSource::Shared, AccountId::new("bob"))
                .unwrap();
        } else {
            worker.credentials.invalidate(CredentialSlot::Shared);
        }
        let (commands, receiver) = mpsc::unbounded_channel();
        commands
            .send(Command::ApiFinished {
                generation: *worker.session.borrow(),
                home_account: Some(AccountId::new("alice")),
                response: Box::new(ApiResponse::MadeForYou {
                    generation: 1,
                    personalized: true,
                    result: Ok(vec![Playlist {
                        id: "old-account".into(),
                        ..Default::default()
                    }]),
                    top_mixes: Ok(Vec::new()),
                    home: Ok(Vec::new()),
                }),
                expired: Vec::new(),
                shared_lease,
                personal_lease,
            })
            .unwrap();
        commands.send(Command::Shutdown).unwrap();
        runtime.block_on(worker.run(receiver));
        assert!(
            events
                .try_iter()
                .all(|event| !matches!(event, Event::Api(_)))
        );
    }
}

/// Top mixes open like Made for you cards once a Home answer names their owner.
#[test]
fn home_answers_record_top_mix_ownership() {
    let (runtime, mut worker, events) = worker("home-top-mixes-access");
    let _entered = runtime.enter();
    worker
        .api
        .install(ApiSource::Shared, AccountId::new("alice"))
        .unwrap();
    let mix = Playlist {
        id: "mix".into(),
        owner: Owner {
            id: Some("spotify".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let (commands, receiver) = mpsc::unbounded_channel();
    commands
        .send(Command::ApiFinished {
            generation: *worker.session.borrow(),
            home_account: Some(AccountId::new("alice")),
            response: Box::new(ApiResponse::MadeForYou {
                generation: 1,
                personalized: true,
                result: Ok(Vec::new()),
                top_mixes: Ok(vec![mix]),
                home: Ok(Vec::new()),
            }),
            expired: Vec::new(),
            shared_lease: worker.credentials.lease(CredentialSlot::Shared),
            personal_lease: worker.credentials.lease(CredentialSlot::Personal),
        })
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));
    assert_eq!(
        worker.api.playlist_access("mix"),
        crate::api::PlaylistAccess::External
    );
    assert!(events.try_iter().any(|event| matches!(
        event, Event::Api(response) if matches!(response.as_ref(),
            ApiResponse::MadeForYou { top_mixes: Ok(mixes), .. } if mixes.len() == 1)
    )));
}

#[test]
fn audio_cache_clear_works_without_sign_in_and_waits_for_reconnection() {
    let (runtime, mut worker, _) = worker("audio-clear");
    let (send, mut commands) = tokio::sync::mpsc::unbounded_channel();
    worker.commands = send;
    let root = worker.dirs.audio_cache_dir();
    std::fs::create_dir_all(root.join("nested")).unwrap();
    std::fs::write(root.join("nested/track"), [0; 27]).unwrap();
    worker.engine_busy = true;
    worker.start_audio_cache_clear();
    assert!(!worker.audio_cache_clearing);
    assert!(root.join("nested/track").exists());
    worker.engine_busy = false;
    {
        let _entered = runtime.enter();
        worker.start_audio_cache_clear();
    }
    // The command loop is free again before the disk work has finished,
    // and a second request does not start a second clear.
    assert!(worker.audio_cache_clearing);
    worker.start_audio_cache_clear();
    let Some(Command::AudioCacheClearFinished(result)) = runtime.block_on(commands.recv()) else {
        panic!("expected the clear's answer");
    };
    assert_eq!(result.unwrap().bytes, 27);
    assert!(commands.try_recv().is_err(), "one clear, one answer");
    assert!(!worker.signed_in);
    assert!(!root.join("nested/track").exists());
}

#[test]
fn a_connection_waits_for_the_audio_clear_and_keeps_its_grant() {
    let (_runtime, mut worker, _) = worker("audio-clear-connect");
    worker.audio_cache_clearing = true;
    worker.connect_engine(Credentials::with_password("alice", "grant"));
    assert!(!worker.engine_busy);
    assert!(worker.pending_playback_grant.is_some());
}

pub(super) fn worker(
    name: &str,
) -> (
    tokio::runtime::Runtime,
    Worker,
    std::sync::mpsc::Receiver<Event>,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let root = std::env::temp_dir().join(format!("spotifast-auth-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dirs = AppDirs {
        config: root.join("config"),
        state: root.join("state"),
        cache: root.join("cache"),
    };
    let settings = crate::settings::Settings::default();
    let config = crate::app::engine_config(
        &dirs,
        &settings,
        ProxyConfig::Off,
        crate::vis::AudioTap::new(),
        crate::eq::shared(),
        Default::default(),
    );
    let http = Http::new(crate::http::plain_client());
    let art = ArtLoader::new(http.clone(), runtime.handle().clone(), dirs.art_cache_dir());
    let (sender, events) = std::sync::mpsc::channel();
    let (commands, _) = mpsc::unbounded_channel();
    let worker = Worker::new(
        dirs,
        config,
        Some("personal".into()),
        http,
        art,
        Arc::new(NetActivity::default()),
        sender,
        commands,
        Waker::default(),
    );
    (runtime, worker, events)
}

/// Tests that bind the personal app's callback port take turns.
static WEB_PORT: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn occupied_login_port_reports_persistent_failure_before_browser_sign_in() {
    let _turn = WEB_PORT.lock().unwrap_or_else(|poison| poison.into_inner());
    let (runtime, mut worker, events) = worker("occupied-login-port");
    let _entered = runtime.enter();
    let _occupied =
        std::net::TcpListener::bind(("127.0.0.1", crate::auth::WEB_REDIRECT_PORT)).unwrap();
    for _ in 0..2 {
        worker.sign_in_source(ApiSource::Personal);
        let received: Vec<_> = events.try_iter().collect();
        assert!(received.iter().any(|event| matches!(event,
            Event::Auth(AuthStatus::Failed(message)) if message.contains("8989")
        )));
        assert!(
            !received
                .iter()
                .any(|event| matches!(event, Event::Auth(AuthStatus::WaitingForBrowser { .. })))
        );
        assert!(worker.cancel_signin.is_none());
        assert!(worker.authorizing_source.is_none());
        assert_eq!(worker.authorization_attempt, 0);
    }
}

/// Tests that bind the playback callback port take turns.
static PLAYBACK_PORT: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn failed(events: &std::sync::mpsc::Receiver<Event>) -> Vec<String> {
    events
        .try_iter()
        .filter_map(|event| match event {
            Event::Playback(LocalPlayback::Failed(message)) => Some(message),
            _ => None,
        })
        .collect()
}

/// A connection reset with the network up is retried with the saved
/// grant, quietly and with a growing backoff (#818).
#[test]
fn failed_engine_connection_retries_with_the_saved_grant() {
    let (runtime, mut worker, events) = worker("engine-retry");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.playback_grant = Some(Credentials::with_password("alice", "dummy-grant"));
    let session = worker.album_type_lookup.session_generation;
    let reset = "Couldn't reach Spotify: connection reset";

    worker.connect_engine(Credentials::with_password("alice", "dummy-grant"));
    worker.on_engine_connected(session, None, Some(reset.into()), worker.engine_attempt);
    assert_eq!(failed(&events), [reset]);
    assert_eq!(worker.engine_retries, 1);
    assert!(worker.playback_grant.is_some());

    // A retry superseded by something newer does nothing.
    worker.retry_engine(worker.engine_retry_generation - 1);
    assert!(!worker.engine_busy);

    worker.retry_engine(worker.engine_retry_generation);
    assert!(worker.engine_busy);
    assert!(worker.engine_retry_quiet);
    let received: Vec<_> = events.try_iter().collect();
    assert!(
        !received
            .iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Connecting))),
        "a background retry flickered the status"
    );
    worker.on_engine_connected(session, None, Some(reset.into()), worker.engine_attempt);
    assert!(
        failed(&events).is_empty(),
        "a quiet retry repeated the error"
    );
    assert_eq!(worker.engine_retries, 2);
    assert!(!worker.engine_retry_quiet);
}

/// A rejected grant is not retried in the background, and nothing is
/// retried while the network is down.
#[test]
fn rejected_grant_and_offline_failures_are_not_retried() {
    let (runtime, mut worker, events) = worker("engine-retry-rejected");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.playback_grant = Some(Credentials::with_password("alice", "dummy-grant"));
    let session = worker.album_type_lookup.session_generation;

    worker.connect_engine(Credentials::with_password("alice", "dummy-grant"));
    worker.on_engine_connected(
        session,
        None,
        Some("Spotify rejected the saved sign-in. Please sign in again.".into()),
        worker.engine_attempt,
    );
    assert_eq!(failed(&events).len(), 1);
    assert_eq!(worker.engine_retries, 0);

    worker.network_reachable = false;
    worker.connect_engine(Credentials::with_password("alice", "dummy-grant"));
    worker.on_engine_connected(
        session,
        None,
        Some("timed out".into()),
        worker.engine_attempt,
    );
    assert!(worker.waiting_for_network);
    assert_eq!(worker.engine_retries, 0);
}

/// "Set up playback here" reconnects with a saved grant instead of
/// clearing it and opening the browser (#818, #824).
#[test]
fn set_up_playback_reconnects_with_the_saved_grant_first() {
    let (runtime, mut worker, events) = worker("set-up-with-saved-grant");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.playback_grant = Some(Credentials::with_password("alice", "dummy-grant"));
    let lease = worker.credentials.lease(CredentialSlot::Playback);
    let attempt = worker.authorization_attempt;
    let _ = events.try_iter().count();

    worker.authorize_playback();

    assert!(worker.engine_busy);
    assert!(worker.authorize_if_rejected);
    assert!(worker.cancel_signin.is_none());
    assert_eq!(worker.authorization_attempt, attempt);
    assert!(lease.current(), "the saved grant was invalidated");
    let received: Vec<_> = events.try_iter().collect();
    assert!(
        received
            .iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Connecting)))
    );
    assert!(
        !received
            .iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Authorizing)))
    );

    // Only Spotify rejecting the grant goes to the browser. The port is
    // held so the browser flow stops at its port check and opens nothing.
    let _port = PLAYBACK_PORT.lock().unwrap_or_else(|p| p.into_inner());
    let _occupied =
        std::net::TcpListener::bind(("127.0.0.1", crate::auth::PLAYBACK_REDIRECT_PORT)).unwrap();
    let session = worker.album_type_lookup.session_generation;
    worker.on_engine_connected(
        session,
        None,
        Some("Spotify rejected the saved sign-in. Please sign in again.".into()),
        worker.engine_attempt,
    );
    let messages = failed(&events);
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("8898"), "{messages:?}");
    assert!(!worker.authorize_if_rejected);
}

/// Clicking while a background retry is connecting shows that attempt
/// rather than starting another one.
#[test]
fn set_up_playback_during_a_quiet_retry_shows_it() {
    let (runtime, mut worker, events) = worker("set-up-during-retry");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.playback_grant = Some(Credentials::with_password("alice", "dummy-grant"));
    worker.engine_retry_quiet = true;
    worker.connect_engine(Credentials::with_password("alice", "dummy-grant"));
    let engine_attempt = worker.engine_attempt;
    let _ = events.try_iter().count();

    worker.authorize_playback();

    assert_eq!(worker.engine_attempt, engine_attempt);
    assert!(!worker.engine_retry_quiet);
    assert!(worker.authorize_if_rejected);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Connecting)))
    );
}

/// A busy playback callback port reports the conflict and leaves the
/// saved playback grant alone, without opening the browser (#899).
#[test]
fn occupied_playback_port_keeps_the_saved_grant() {
    let _port = PLAYBACK_PORT.lock().unwrap_or_else(|p| p.into_inner());
    let (runtime, mut worker, events) = worker("occupied-playback-port");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    let saved = worker.credentials.lease(CredentialSlot::Playback);
    runtime
        .block_on(saved.save(StoredGrant::Playback(Credentials::with_password(
            "alice",
            "dummy-saved-grant",
        ))))
        .unwrap();
    let _ = events.try_iter().count();
    let _occupied =
        std::net::TcpListener::bind(("127.0.0.1", crate::auth::PLAYBACK_REDIRECT_PORT)).unwrap();
    let attempt = worker.authorization_attempt;

    worker.authorize_playback();

    let received: Vec<_> = events.try_iter().collect();
    assert!(received.iter().any(|event| matches!(event,
        Event::Playback(LocalPlayback::Failed(message)) if message.contains("8898")
    )));
    assert!(
        !received
            .iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Authorizing)))
    );
    assert!(worker.cancel_signin.is_none());
    assert_eq!(worker.authorization_attempt, attempt);
    assert!(saved.current(), "the saved grant was invalidated");
    assert!(matches!(
        runtime.block_on(saved.load()).unwrap().grant,
        Some(StoredGrant::Playback(grant)) if grant.username.as_deref() == Some("alice")
    ));
}

#[test]
fn cover_confirmation_checks_the_largest_image_without_spotify_credentials() {
    use std::io::{Read, Write};
    for matches in [false, true] {
        let (runtime, mut worker, events) = worker("cover-check");
        let pixels = image::RgbImage::from_pixel(24, 24, image::Rgb([20, 40, 200]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        pixels
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let cover = crate::playlist_cover::prepare(bytes.get_ref()).unwrap();
        let returned = if matches {
            cover.jpeg.clone()
        } else {
            let earlier = image::RgbImage::from_pixel(24, 24, image::Rgb([200, 20, 40]));
            let mut bytes = std::io::Cursor::new(Vec::new());
            earlier
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            crate::playlist_cover::prepare(bytes.get_ref())
                .unwrap()
                .jpeg
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|part| part == b"\r\n\r\n") {
                let count = socket.read(&mut buffer).unwrap();
                assert!(count > 0 && request.len() < 8192);
                request.extend_from_slice(&buffer[..count]);
            }
            let request = String::from_utf8(request).unwrap().to_lowercase();
            assert!(request.starts_with("get /full "));
            assert!(!request.contains("authorization:"));
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",returned.len()).unwrap();
            socket.write_all(&returned).unwrap();
        });
        let images = vec![
            crate::api::models::Image {
                url: format!("http://{address}/thumbnail"),
                width: Some(64),
                height: Some(64),
            },
            crate::api::models::Image {
                url: format!("http://{address}/full"),
                width: Some(640),
                height: Some(640),
            },
        ];
        let (commands, receiver) = mpsc::unbounded_channel();
        commands
            .send(Command::CheckPlaylistCover {
                id: "pl1".into(),
                request: 7,
                cover,
                images: images.clone(),
            })
            .unwrap();
        runtime.block_on(async {
            let controller = async {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                loop {
                    if let Ok(event) = events.try_recv() {
                        match event {
                            Event::PlaylistCoverChecked {
                                id,
                                request,
                                images: checked,
                                result,
                            } => {
                                assert_eq!(id, "pl1");
                                assert_eq!(request, 7);
                                assert_eq!(checked, images);
                                assert_eq!(result, Ok(matches));
                                commands.send(Command::Shutdown).unwrap();
                                break;
                            }
                            _ => panic!("unexpected event during isolated cover check"),
                        }
                    }
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "cover check timed out"
                    );
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            tokio::join!(worker.run(receiver), controller);
        });
        server.join().unwrap();
    }
}

#[test]
fn old_protected_web_grants_wait_for_cover_consent_without_erasing_credentials() {
    for slot in [CredentialSlot::Shared, CredentialSlot::Personal] {
        let (runtime, mut worker, events) = worker("cover-consent");
        let lease = worker.credentials.lease(slot);
        let token = crate::auth::StoredToken {
            client_id: if slot == CredentialSlot::Shared {
                "dummy-shared-client".into()
            } else {
                "personal".into()
            },
            access_token: "dummy-access".into(),
            refresh_token: "dummy-refresh".into(),
            expires_at: u64::MAX,
            scope: crate::auth::WEB_SCOPES
                .iter()
                .filter(|scope| **scope != "ugc-image-upload")
                .copied()
                .collect::<Vec<_>>()
                .join(" "),
        };
        runtime
            .block_on(lease.save(StoredGrant::Web(token)))
            .unwrap();
        worker.restore_pending[slot.index()] = true;
        let loaded = runtime.block_on(lease.load());
        worker.on_credentials_restored(slot, lease.clone(), loaded);
        assert!(!worker.restore_pending[slot.index()]);
        assert!(worker.web_tokens[slot.index()].is_none());
        assert!(!worker.signed_in);
        let emitted: Vec<_> = events.try_iter().collect();
        // A shared grant cannot be renewed, so it points at the
        // listener's own app; a personal app is renewed by signing in
        // with it, or in Settings (#634).
        let advice = if slot == CredentialSlot::Shared {
            "Sign in with your Client ID."
        } else {
            "with Sign in or in Settings, under Account."
        };
        assert!(emitted.iter().any(|event| matches!(event,
                Event::Error(message)
                    if message.contains("permissions changed") && message.ends_with(advice))));
        assert!(
            emitted
                .iter()
                .any(|event| matches!(event, Event::Auth(AuthStatus::SignedOut)))
        );
        assert!(lease.current());
        assert!(matches!(runtime.block_on(lease.load()).unwrap().grant,
                Some(StoredGrant::Web(saved)) if saved.refresh_token == "dummy-refresh"));
    }
}

#[test]
fn signout_rejects_late_restore_browser_verification_and_engine_results() {
    let (runtime, mut worker, events) = worker("late-authorization-results");
    let shared = worker.credentials.lease(CredentialSlot::Shared);
    let playback = worker.credentials.lease(CredentialSlot::Playback);
    let attempt = worker.authorization_attempt;
    let album_type_session = worker.album_type_lookup.session_generation;
    let token = crate::auth::StoredToken {
        client_id: "dummy-shared-client".into(),
        access_token: "dummy-access".into(),
        refresh_token: "dummy-refresh".into(),
        ..Default::default()
    };
    let (commands, receiver) = mpsc::unbounded_channel();
    commands.send(Command::SignOut).unwrap();
    commands
        .send(Command::CredentialsRestored {
            slot: CredentialSlot::Playback,
            lease: playback.clone(),
            result: Ok(crate::credentials::Loaded {
                grant: Some(StoredGrant::Playback(Credentials::with_password(
                    "dummy-account",
                    "dummy-grant",
                ))),
                warning: None,
            }),
        })
        .unwrap();
    commands
        .send(Command::WebSignedIn {
            source: ApiSource::Shared,
            token: Box::new(token.clone()),
            lease: shared.clone(),
            attempt,
        })
        .unwrap();
    commands
        .send(Command::WebVerified {
            source: ApiSource::Shared,
            token: Box::new(token),
            user: Box::new(User {
                id: "dummy-account".into(),
                product: Some("premium".into()),
                ..Default::default()
            }),
            lease: shared,
            attempt,
        })
        .unwrap();
    commands
        .send(Command::PlaybackAuthorized {
            access_token: "dummy-streaming-token".into(),
            lease: playback.clone(),
            attempt,
        })
        .unwrap();
    commands
        .send(Command::EngineConnected {
            session_generation: album_type_session,
            engine: Box::new(None),
            error: Some("late engine error".into()),
            lease: playback,
            attempt,
        })
        .unwrap();
    commands.send(Command::Shutdown).unwrap();
    runtime.block_on(worker.run(receiver));
    assert!(!worker.signed_in);
    assert!(!worker.engine_busy);
    assert!(worker.playback_grant.is_none());
    assert!(worker.web_tokens.iter().all(Option::is_none));
    assert!(worker.api.account().is_none());
    assert!(events.try_iter().all(|event| !matches!(
        event,
        Event::Auth(AuthStatus::Connected { .. })
            | Event::Playback(
                LocalPlayback::Connecting
                    | LocalPlayback::WaitingForNetwork
                    | LocalPlayback::Ready { .. }
                    | LocalPlayback::Failed(_)
            )
    )));
    let _ = std::fs::remove_dir_all(worker.dirs.state.parent().unwrap());
}

#[test]
fn restored_playback_requires_the_verified_account() {
    let (runtime, mut worker, events) = worker("playback-account-mismatch");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    worker.playback_grant = Some(Credentials::with_password("bob", "dummy-reusable-grant"));
    worker.resume_engine();
    assert!(!worker.engine_busy);
    assert!(worker.engine.is_none());
    assert!(!playback_account_matches(
        worker.playback_grant.as_ref().unwrap(),
        worker.api.account()
    ));
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Failed(_))))
    );
}

#[test]
fn engine_cache_never_writes_a_playback_grant_file() {
    let (_runtime, worker, _) = worker("memory-playback-cache");
    let cache = worker.engine_config.open_cache().unwrap();
    let cloned = cache.clone();
    cache.save_credentials(&Credentials::with_password("dummy-account", "dummy-grant"));
    assert!(cloned.credentials().is_some());
    assert!(
        !worker
            .dirs
            .credentials_dir()
            .join("credentials.json")
            .exists()
    );
    let _ = std::fs::remove_dir_all(worker.dirs.state.parent().unwrap());
}

#[test]
fn search_requests_keep_their_scope_when_personal_readiness_changes() {
    let (_runtime, worker, _) = worker("search-routing");
    for ready in [false, true] {
        worker.api.set_state(
            ApiSource::Personal,
            if ready {
                SessionState::Ready {
                    account: AccountId::new("alice"),
                }
            } else {
                SessionState::Unavailable
            },
        );
        assert_eq!(
            operation_for(
                &worker.api,
                &ApiRequest::Search {
                    query: "q".into(),
                    serial: 1,
                }
            ),
            Operation::PlaylistSearch
        );
        assert_eq!(
            operation_for(
                &worker.api,
                &ApiRequest::SearchCatalogue {
                    query: "q".into(),
                    serial: 1,
                }
            ),
            Operation::CatalogSearch
        );
        assert_eq!(
            operation_for(
                &worker.api,
                &ApiRequest::SearchPlaylists {
                    query: "q".into(),
                    serial: 1,
                }
            ),
            Operation::PlaylistSearch
        );
    }
}

#[test]
fn new_empty_queries_and_signout_cancel_searches_waiting_for_shared_access() {
    let (runtime, mut worker, _) = worker("search-cancellation");
    runtime.block_on(async {
        for cancel in 0..3 {
            worker
                .api
                .set_state(ApiSource::Shared, SessionState::Authorizing);
            worker.search("old".into(), 1);
            tokio::task::yield_now().await;
            let old = worker.search_tasks[0].clone();
            assert!(!old.is_finished(), "old search waits for shared access");
            match cancel {
                0 => worker.search("new".into(), 2),
                1 => worker.search(String::new(), 2),
                _ => worker.sign_out(),
            }
            tokio::task::yield_now().await;
            assert!(old.is_finished(), "abandoned search was cancelled");
            worker.cancel_search();
        }
    });
}

pub(super) fn verify(worker: &mut Worker, source: ApiSource, account: &str) {
    worker.api.set_state(source, SessionState::Authorizing);
    worker.on_web_verified(
        source,
        crate::auth::StoredToken {
            client_id: if source == ApiSource::Personal {
                "personal"
            } else {
                "dummy-shared-client"
            }
            .into(),
            ..Default::default()
        },
        User {
            id: account.into(),
            display_name: Some("Listener".into()),
            product: Some("premium".into()),
            ..Default::default()
        },
    );
}

#[test]
fn personal_verification_unblocks_sign_in_while_shared_verification_waits() {
    let (runtime, mut worker, events) = worker("personal-first");
    let _entered = runtime.enter();
    worker
        .api
        .set_state(ApiSource::Shared, SessionState::Authorizing);
    verify(&mut worker, ApiSource::Personal, "alice");
    assert!(worker.signed_in);
    assert_eq!(worker.premium, Some(true));
    assert_eq!(
        worker.api.state(ApiSource::Shared),
        SessionState::Authorizing
    );
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(
        emitted
            .iter()
            .any(|event| matches!(event, Event::Auth(AuthStatus::Connected { .. })))
    );
    assert!(emitted.iter().any(|event| matches!(event, Event::Api(response) if matches!(response.as_ref(), ApiResponse::Me(Ok(user)) if user.id == "alice"))));
    let credentials =
        playback_credentials(worker.api.account(), "dummy-streaming-token".into()).unwrap();
    assert_eq!(credentials.username.as_deref(), Some("alice"));
    assert_eq!(credentials.auth_data, b"dummy-streaming-token");
    verify(&mut worker, ApiSource::Shared, "alice");
    assert!(worker.signed_in);
    assert_eq!(worker.api.account(), Some(AccountId::new("alice")));
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Auth(AuthStatus::Connected { .. })))
    );
}

/// The rootlist carries the edit permission for a playlist shared by
/// invitation, and its request is sent once, when the playlist library
/// finishes. A cached web token can finish that before the engine
/// connects, so the request has to wait rather than be dropped.
/// A header read that finishes while the sign-in has lapsed is not
/// shown. It frees the queue rather than holding it forever, and goes
/// back to the front so it is read again first once the sign-in returns.
#[test]
fn a_playlist_header_finishing_while_signed_out_is_read_again() {
    let (runtime, mut worker, events) = worker("playlist-header-lapse");
    let _entered = runtime.enter();
    worker
        .playlist_header_lookup
        .enqueue(vec!["read".into(), "next".into()]);
    let request = worker
        .playlist_header_lookup
        .next(*worker.session.borrow())
        .expect("read before the lapse");
    worker.signed_in = false;

    worker.on_playlist_header_resolved(
        request,
        Some(crate::api::models::Playlist {
            id: "read".into(),
            name: "This Is TUYU".into(),
            ..Default::default()
        }),
    );

    assert!(worker.playlist_header_lookup.active.is_none());
    assert_eq!(worker.playlist_header_lookup.pending, ["read", "next"]);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::PlaylistHeader(_))),
        "nothing is shown while signed out"
    );

    worker.signed_in = true;
    let retry = worker
        .playlist_header_lookup
        .next(*worker.session.borrow())
        .expect("read again after the sign-in returns");
    assert_eq!(retry.id, "read");
}

#[test]
fn a_rootlist_request_before_the_engine_waits_for_it() {
    let (runtime, mut worker, events) = worker("rootlist-before-engine");
    let _entered = runtime.enter();
    assert!(worker.engine.is_none());

    worker.signed_in = true;
    worker.fetch_rootlist();
    worker.fetch_rootlist();
    assert!(worker.rootlist_pending);

    let (commands, mut results) = mpsc::unbounded_channel();
    worker.commands = commands;
    runtime.block_on(async {
        let fetched = || async {
            Ok(crate::player::Rootlist {
                entries: vec![crate::player::RootlistEntry::Playlist(
                    "spotify:playlist:shared".into(),
                )],
                editable: ["spotify:playlist:shared".into()].into(),
            })
        };
        worker.start_pending_rootlist(Some(fetched()));
        worker.start_pending_rootlist(Some(fetched()));
        let Command::RootlistFinished { generation, result } = results.recv().await.unwrap() else {
            panic!("expected the deferred rootlist");
        };
        assert!(
            result
                .as_ref()
                .unwrap()
                .editable
                .contains("spotify:playlist:shared")
        );
        worker.on_rootlist_finished(generation, result);
        tokio::task::yield_now().await;
        assert!(
            results.try_recv().is_err(),
            "engine readiness fetches only once"
        );
        assert!(!worker.rootlist_pending);
    });
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Rootlist { result: Ok(_) })
    ));
}

#[test]
fn signout_cancels_pending_and_completed_rootlist_work() {
    let (runtime, mut worker, events) = worker("rootlist-signout");
    let _entered = runtime.enter();
    worker.signed_in = true;
    worker.fetch_rootlist();
    let generation = *worker.session.borrow();
    worker.sign_out();
    assert!(!worker.rootlist_pending);
    worker.fetch_rootlist();
    assert!(
        !worker.rootlist_pending,
        "signed-out work must not be deferred"
    );
    events.try_iter().for_each(drop);
    worker.signed_in = true;
    worker.on_rootlist_finished(generation, Err("previous account".into()));
    assert!(
        events.try_recv().is_err(),
        "late results cannot reach a new account"
    );
    assert!(!worker.rootlist_pending);
}

#[test]
fn premium_without_local_playback_keeps_album_type_work_bounded() {
    let (runtime, mut worker, _) = worker("album-types-without-playback");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    assert_eq!(worker.premium, Some(true));
    assert!(worker.playback_grant.is_none());
    assert!(worker.engine.is_none());

    worker.fetch_album_types(
        (0..MAX_PENDING_ALBUM_TYPES + 10)
            .map(|index| format!("spotify:album:{index}"))
            .collect(),
    );

    assert!(worker.album_type_lookup.active.is_none());
    assert_eq!(
        worker.album_type_lookup.pending.len(),
        MAX_PENDING_ALBUM_TYPES
    );
    assert_eq!(worker.album_type_lookup.seen.len(), MAX_PENDING_ALBUM_TYPES);
}

/// A batch's answer reaches the app as one result per asked release,
/// unless an engine replaced since it started answered it.
#[test]
fn a_batch_of_album_types_reports_each_release_once_and_only_when_current() {
    let (runtime, mut worker, events) = worker("album-type-batch");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    events.try_iter().for_each(drop);
    let (ep, gone) = (
        "spotify:album:ep".to_string(),
        "spotify:album:gone".to_string(),
    );
    worker
        .album_type_lookup
        .enqueue(true, None, vec![ep.clone(), gone.clone()]);
    let request = worker.album_type_lookup.next().expect("one batch");
    let answer = || Ok(HashMap::from([(ep.clone(), true)]));

    let retired = super::AlbumTypeRequest {
        engine_generation: request.engine_generation.wrapping_add(1),
        ..request.clone()
    };
    worker.on_album_type_resolved(retired, answer());
    assert!(
        events.try_recv().is_err(),
        "another engine's answer is dropped"
    );

    worker.on_album_type_resolved(request, answer());
    let reported: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::AlbumType { uri, result } => Some((uri, result)),
            _ => None,
        })
        .collect();
    assert_eq!(
        reported,
        [
            (ep, Ok(true)),
            (gone, Err("album metadata unavailable".to_string())),
        ]
    );
    assert!(worker.album_type_lookup.active.is_none());
}

#[test]
fn a_mismatched_grant_cannot_replace_the_verified_playback_account() {
    let (runtime, mut worker, events) = worker("mismatch");
    let _entered = runtime.enter();
    verify(&mut worker, ApiSource::Shared, "alice");
    let _ = events.try_iter().collect::<Vec<_>>();
    verify(&mut worker, ApiSource::Personal, "bob");
    assert_eq!(worker.api.account(), Some(AccountId::new("alice")));
    assert_eq!(
        worker.api.state(ApiSource::Personal),
        SessionState::Unavailable
    );
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );
}

#[test]
fn a_playback_browser_result_after_sign_out_cannot_start_an_engine() {
    let (_runtime, mut worker, events) = worker("signed-out");
    worker.engine_busy = true;
    worker.on_playback_authorized("dummy-streaming-token".into());
    assert!(!worker.engine_busy);
    assert!(worker.engine.is_none());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Playback(LocalPlayback::Failed(_))))
    );
    assert!(playback_credentials(Some(AccountId::new("")), "dummy".into()).is_none());
}
