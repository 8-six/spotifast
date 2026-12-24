use super::*;
use crate::app::testing::*;

/// A save that waits for the disk on the UI thread fails debug builds
/// and tests, so one that would freeze the window cannot come back
/// unnoticed. (A release build logs it and still writes.)
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "UI thread")]
fn a_save_that_waits_for_the_disk_is_refused_on_the_ui_thread() {
    let dir = std::env::temp_dir().join(format!(
        "spotifast-ui-thread-save-{:016x}",
        rand::random::<u64>()
    ));
    fastframe_file::mark_ui_thread();
    Settings::default().save(&dir.join("settings.json"));
}

/// Settings, session and history saved on the UI thread are handed to
/// the file writer: the thread never waits for the disk (which panics
/// in tests), and everything is on the disk after a flush.
#[test]
fn saving_from_the_ui_thread_never_waits_for_the_disk() {
    let mut app = test_app("saves-off-the-ui-thread");
    fastframe_file::mark_ui_thread();
    app.settings.theme = ThemeChoice::Light;
    app.plays.record(
        crate::api::models::Track {
            uri: "spotify:track:a".into(),
            ..Default::default()
        },
        jiff::Timestamp::now(),
    );
    app.save_state();
    app.flush_files();
    app.plays.save(&app.files, &app.dirs.history_file());
    assert!(app.flush_files());
    assert_eq!(
        Settings::load(&app.dirs.settings_file()).theme,
        ThemeChoice::Light
    );
    assert!(app.dirs.session_file().exists());
    assert_eq!(
        crate::history::History::load(&app.dirs.history_file())
            .plays()
            .len(),
        1
    );
    app.backend.shutdown();
    let _ = std::fs::remove_dir_all(app.dirs.config.parent().unwrap());
}

/// Drawing the remembered song must not be mistaken for a song that
/// started: that would rewind the very position it exists to show.
#[test]
fn showing_the_remembered_song_keeps_its_position() {
    use crate::api::models::Track;
    let mut app = headless_app();
    app.resume_track = Some("spotify:track:abc".into());
    app.resume_position_ms = 19_566;
    app.track_cache.insert(
        "abc".into(),
        Track {
            id: Some("abc".into()),
            uri: "spotify:track:abc".into(),
            duration_ms: 264_000,
            ..Default::default()
        },
    );
    app.on_now_playing_changed();
    assert_eq!(app.resume_position_ms, 19_566);
    app.save_session();
    app.flush_files();
    assert_eq!(
        app.resume_position_ms, 19_566,
        "closing again must not lose the position"
    );
}

/// A saved equalizer preset keeps the preamp with the bands, replaces
/// one of the same name, comes back exactly when chosen, turning the
/// equalizer on, and can be deleted (#702).
#[test]
fn saved_equalizer_presets_keep_their_preamp_and_bands() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    let correction = [1.2, 0.0, -1.9, -2.0, 0.0, 1.6, 1.6, 2.6, 0.0, -4.4];
    app.settings.eq_preamp_db = -3.0;
    app.settings.eq_bands_db = correction;
    app.apply(Action::SaveEqPreset("  AirPods ".into()), &ctx);
    app.apply(Action::SaveEqPreset("   ".into()), &ctx);
    assert_eq!(
        app.settings.eq_user_presets,
        [crate::settings::UserEqPreset {
            name: "AirPods".into(),
            preamp_db: -3.0,
            bands_db: correction,
        }]
    );

    app.apply(Action::ApplyEqPreset(0), &ctx);
    app.settings.eq_preamp_db = 0.0;
    app.settings.eq_on = false;
    app.apply(Action::ApplyUserEqPreset("AirPods".into()), &ctx);
    assert_eq!(app.settings.eq_bands_db, correction);
    assert_eq!(app.settings.eq_preamp_db, -3.0);
    assert!(app.settings.eq_on);
    assert_eq!(app.eq.lock().unwrap().bands_db, correction);

    app.settings.eq_preamp_db = -6.0;
    app.apply(Action::SaveEqPreset("AirPods".into()), &ctx);
    assert_eq!(
        app.settings.eq_user_presets.len(),
        1,
        "saved again in place"
    );
    assert_eq!(app.settings.eq_user_presets[0].preamp_db, -6.0);

    app.apply(Action::DeleteEqPreset("AirPods".into()), &ctx);
    assert!(app.settings.eq_user_presets.is_empty());
    assert_eq!(app.settings.eq_bands_db, correction, "the sound stays");
    app.backend.shutdown();
}

/// Playing music keeps the saved resume point fresh on its own, so a
/// session that ends without a goodbye resumes close to where it was.
#[test]
fn playing_music_saves_the_resume_point_now_and_again() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    let ctx = egui::Context::default();
    let pass = |app: &mut App| {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.background_frame(ui.ctx());
        });
        output.textures_delta.clear();
    };
    pass(&mut app);
    let saved = app.last_session_save;

    pass(&mut app);
    assert_eq!(app.last_session_save, saved, "no save while it is fresh");

    app.last_session_save = Instant::now() - SESSION_REFRESH - Duration::from_secs(1);
    app.session_dirty = false;
    pass(&mut app);
    assert!(!app.session_dirty);
    assert!(
        app.last_session_save.elapsed() < SESSION_REFRESH,
        "saved again"
    );
}

/// A song already cached with its album is not asked for again.
#[test]
fn a_song_cached_with_its_album_is_not_asked_for_again() {
    use crate::api::models::Track;
    let mut app = headless_app();
    app.track_cache.insert(
        "bars".into(),
        Track {
            id: Some("bars".into()),
            uri: "spotify:track:bars".into(),
            album: Some(Album {
                id: "either-or".into(),
                name: "Either/Or".into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    play_locally(&mut app, "spotify:track:bars");
    assert!(!app.track_requests.contains("bars"));
    app.backend.shutdown();
}

#[test]
fn failed_proxy_migration_preserves_the_original_until_storage_is_confirmed() {
    let mut app = test_app("proxy-migration-settings");
    app.offline = false;
    std::fs::create_dir_all(&app.dirs.config).unwrap();
    let original = r#"{"proxy_mode":"http","proxy_host":"127.0.0.1","proxy_port":"8080","proxy_password":"dummy-legacy-secret"}"#;
    std::fs::write(app.dirs.settings_file(), original).unwrap();
    app.settings = Settings::load(&app.dirs.settings_file());
    app.applied_proxy_preferences = app.settings.proxy_preferences();
    app.settings.theme = crate::settings::ThemeChoice::Light;
    app.settings.proxy_host = "other.example".into();
    app.save_settings();
    app.flush_files();
    assert_eq!(
        std::fs::read_to_string(app.dirs.settings_file()).unwrap(),
        original
    );
    assert!(
        !app.settings_dirty,
        "do not retry every frame while storage is pending"
    );
    app.handle_proxy_password_stored();
    app.flush_files();
    let saved = Settings::load(&app.dirs.settings_file());
    assert_eq!(saved.theme, crate::settings::ThemeChoice::Light);
    assert_eq!(
        saved.proxy_host, "127.0.0.1",
        "unapplied draft is not saved"
    );
    assert!(saved.proxy_password.is_empty());
    assert!(!saved.proxy_password_legacy);
    assert!(
        !std::fs::read_to_string(app.dirs.settings_file())
            .unwrap()
            .contains("dummy-legacy-secret")
    );
}

#[test]
fn a_separate_legacy_password_cannot_be_rebound_by_saving_a_new_address() {
    let seed = test_app("proxy-migration-separate");
    let dirs = seed.dirs.clone();
    drop(seed);
    std::fs::create_dir_all(&dirs.state).unwrap();
    let settings = Settings {
        proxy_mode: crate::settings::ProxyMode::Http,
        proxy_host: "127.0.0.1".into(),
        proxy_port: "8080".into(),
        ..Default::default()
    };
    settings.save(&dirs.settings_file());
    std::fs::write(dirs.proxy_secret_file(), "dummy-legacy-secret").unwrap();
    let original = std::fs::read(dirs.settings_file()).unwrap();
    let mut app = App::new(
        &Waker::default(),
        dirs,
        settings,
        AppOptions {
            media_controls: false,
            restore_sign_in: false,
            tray: false,
            autostart: false,
        },
    );
    assert!(app.settings.proxy_password_legacy);
    app.settings.proxy_host = "other.example".into();
    app.request_proxy(false);
    app.handle_proxy_applied(
        app.proxy_request,
        app.settings.proxy_config().unwrap(),
        Ok(false),
    );
    app.flush_files();
    assert_eq!(std::fs::read(app.dirs.settings_file()).unwrap(), original);
    // An unlocked native store can finish the launch-time migration while
    // this test runs, in which case deleting the plaintext file is right.
    // If migration is still pending, changing the address must leave the
    // only surviving copy untouched.
    match std::fs::read_to_string(app.dirs.proxy_secret_file()) {
        Ok(password) => assert_eq!(password, "dummy-legacy-secret"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("could not read the legacy proxy password: {error}"),
    }
}

#[test]
fn late_proxy_password_restore_respects_form_edits_and_applied_settings() {
    for edited in [false, true] {
        let mut app = test_app(if edited {
            "proxy-restored-edit"
        } else {
            "proxy-restored-initial"
        });
        app.settings.proxy_mode = crate::settings::ProxyMode::Http;
        app.settings.proxy_host = "127.0.0.1".into();
        app.settings.proxy_port = "8080".into();
        let mut stored = app.settings.clone();
        stored.proxy_password = "dummy-saved-password".into();
        app.proxy_form_edited = edited;
        app.handle_proxy_restored(
            stored.proxy_config().unwrap(),
            stored.proxy_password_record().unwrap(),
        );
        assert_eq!(app.settings.proxy_password.is_empty(), edited);
        app.settings.proxy_mode = crate::settings::ProxyMode::Off;
        app.request_proxy(false);
        app.handle_proxy_applied(
            app.proxy_request,
            crate::settings::ProxyConfig::Off,
            Ok(false),
        );
        app.settings.proxy_password.clear();
        app.handle_proxy_restored(
            stored.proxy_config().unwrap(),
            stored.proxy_password_record().unwrap(),
        );
        assert_eq!(app.applied_proxy, crate::settings::ProxyConfig::Off);
        assert!(app.settings.proxy_password.is_empty());
    }
}

#[test]
fn a_rejected_proxy_change_does_not_announce_success() {
    let mut app = test_app("proxy-rejected");
    app.backend.set_offline(true);
    let original = app.applied_proxy.clone();
    let failed = crate::settings::ProxyConfig::Invalid("Proxy port must be a number".into());
    app.request_proxy(false);
    app.handle_proxy_applied(
        app.proxy_request,
        failed,
        Err("Unable to build the configured client".into()),
    );
    assert_eq!(app.applied_proxy, original);
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("could not be applied"))
    );
    app.backend.shutdown();
}

#[test]
fn saving_other_settings_keeps_proxy_drafts_out_of_the_next_launch() {
    let mut app = test_app("proxy-persisted-draft");
    app.backend.set_offline(true);
    app.settings.proxy_mode = crate::settings::ProxyMode::Http;
    app.settings.proxy_host = "127.0.0.1".into();
    app.settings.proxy_port = "8080".into();
    app.settings.proxy_password = "dummy-private-password".into();
    app.settings.theme = ThemeChoice::Light;
    app.save_settings();
    app.flush_files();
    let saved = Settings::load(&app.dirs.settings_file());
    assert_eq!(saved.proxy_mode, crate::settings::ProxyMode::System);
    assert_eq!(saved.theme, ThemeChoice::Light);
    assert!(
        !std::fs::read_to_string(app.dirs.settings_file())
            .unwrap()
            .contains("dummy-private-password")
    );
    assert!(
        !app.dirs.proxy_secret_file().exists(),
        "never write a plaintext password beside settings"
    );
    app.request_proxy(false);
    let request = app.proxy_request;
    let accepted = app.settings.proxy_config().unwrap();
    // An acknowledgement for port 8080 arrives after another form edit.
    app.settings.proxy_port = "8090".into();
    app.handle_proxy_applied(request, accepted, Ok(false));
    assert_eq!(
        app.settings.proxy_port, "8090",
        "keep the draft being edited"
    );
    app.flush_files();
    assert_eq!(Settings::load(&app.dirs.settings_file()).proxy_port, "8080");
    app.backend.shutdown();
}

#[test]
fn an_old_proxy_acknowledgement_cannot_replace_a_newer_applied_policy() {
    let mut app = test_app("proxy-stale-ack");
    app.backend.set_offline(true);
    app.settings.proxy_mode = crate::settings::ProxyMode::Http;
    app.settings.proxy_host = "127.0.0.1".into();
    app.settings.proxy_port = "8080".into();
    app.request_proxy(false);
    let first = app.proxy_request;
    let old = app.settings.proxy_config().unwrap();
    app.settings.proxy_port = "8090".into();
    app.request_proxy(false);
    let newest = app.settings.proxy_config().unwrap();
    app.handle_proxy_applied(app.proxy_request, newest.clone(), Ok(false));
    app.handle_proxy_applied(first, old, Ok(false));
    assert_eq!(app.applied_proxy, newest);
    app.flush_files();
    assert_eq!(Settings::load(&app.dirs.settings_file()).proxy_port, "8090");
    app.backend.shutdown();
}

#[test]
fn manual_proxy_edits_remain_drafts_until_apply() {
    let mut app = test_app("proxy-draft");
    app.backend.set_offline(true);
    let original = app.applied_proxy.clone();
    app.settings.proxy_mode = crate::settings::ProxyMode::Http;
    app.settings.proxy_host = "127.0.0.1".into();
    app.settings.proxy_port = "8080".into();

    app.actions.push(Action::RestartEngine);
    app.apply_actions(&egui::Context::default());
    assert_eq!(app.applied_proxy, original);

    app.actions.push(Action::ApplyProxy);
    app.apply_actions(&egui::Context::default());
    assert_eq!(
        app.applied_proxy, original,
        "wait for the transport to build"
    );
    app.handle_proxy_applied(
        app.proxy_request,
        app.settings.proxy_config().unwrap(),
        Ok(true),
    );
    assert!(matches!(
        app.applied_proxy,
        crate::settings::ProxyConfig::Http(_)
    ));
}
