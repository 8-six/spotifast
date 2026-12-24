use super::*;
use crate::app::testing::*;

#[test]
fn premium_listeners_discover_personal_apps_before_requests_slow_down() {
    let mut app = test_app("personal-app-intro");
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.shared_grant = true;
    app.user = Some(User {
        product: Some("premium".into()),
        ..User::default()
    });
    // Having seen an old transient toast does not count as seeing the intro.
    app.settings.personal_app_nudge_at = Some("2026-09-09T10:00:00Z".into());
    app.maybe_suggest_personal_app();
    assert!(matches!(app.dialog, Some(Dialog::PersonalAppIntro)));
    assert!(!app.settings.personal_app_intro_seen);
    app.actions.push(Action::CloseDialog);
    app.apply_actions(&egui::Context::default());
    assert!(app.settings.personal_app_intro_seen);
    assert!(app.dialog.is_none());
    let saved = serde_json::to_string(&app.settings).unwrap();
    let mut restarted = test_app("personal-app-intro-restart");
    restarted.settings = serde_json::from_str(&saved).unwrap();
    restarted.auth = app.auth.clone();
    restarted.user = app.user.clone();
    restarted.shared_grant = true;
    restarted.maybe_suggest_personal_app();
    assert!(restarted.dialog.is_none(), "dismissal survives a restart");
    assert!(app.toasts.is_empty(), "the old daily reminder is replaced");
}

#[test]
fn personal_app_intro_defers_while_another_surface_is_in_use() {
    let mut app = test_app("personal-app-intro-defer");
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.shared_grant = true;
    app.user = Some(User {
        product: Some("premium".into()),
        ..User::default()
    });
    app.dialog = Some(Dialog::Shortcuts);
    app.maybe_suggest_personal_app();
    assert!(matches!(app.dialog, Some(Dialog::Shortcuts)));
    app.dialog = None;
    app.show_devices = true;
    app.maybe_suggest_personal_app();
    assert!(app.dialog.is_none());
    app.show_devices = false;
    app.open(Page::Settings);
    app.maybe_suggest_personal_app();
    assert!(app.dialog.is_none());
    app.open(Page::Home);
    app.maybe_suggest_personal_app();
    assert!(matches!(app.dialog, Some(Dialog::PersonalAppIntro)));
    app.handle_auth(AuthStatus::SignedOut);
    assert!(app.dialog.is_none());
    assert!(!app.settings.personal_app_intro_seen);
}

fn premium_on_shared_app(name: &str) -> App {
    let mut app = test_app(name);
    app.auth = AuthStatus::Connected {
        username: "listener".into(),
    };
    app.user = Some(User {
        product: Some("premium".into()),
        ..User::default()
    });
    app.settings.personal_app_intro_seen = true;
    app.shared_grant = true;
    app
}

fn local_retry(sequence: u64) -> LocalState {
    LocalState {
        playback: Playback::Loading,
        loading: true,
        track_sequence: sequence,
        ..LocalState::default()
    }
}

#[test]
fn a_refused_audio_key_brings_up_its_banner_instead_of_a_toast() {
    let mut app = test_app("audio-key-banner");
    app.handle_local(local_refusal(1));
    assert!(app.audio_key_banner);
    assert!(app.toasts.is_empty(), "the banner says it, not a toast");

    // Trying again and failing again keeps the one banner.
    app.handle_local(local_retry(1));
    assert!(app.audio_key_banner, "a retry does not take it away");
    app.handle_local(local_refusal(1));
    assert!(app.audio_key_banner);
    assert!(app.toasts.is_empty());

    // A song that plays here takes it away.
    app.handle_local(local_retry(2));
    app.handle_local(local_playing(2));
    assert!(!app.audio_key_banner);
}

#[test]
fn a_closed_audio_key_banner_waits_for_a_song_to_play() {
    let ctx = egui::Context::default();
    let mut app = test_app("audio-key-banner-closed");
    app.handle_local(local_refusal(1));
    app.apply(Action::CloseAudioKeyBanner, &ctx);
    assert!(!app.audio_key_banner);

    // The same failure again only toasts, in plain words.
    app.handle_local(local_retry(1));
    app.handle_local(local_refusal(1));
    assert!(!app.audio_key_banner, "closed until a song plays");
    assert_eq!(app.toasts.len(), 1);
    assert_eq!(
        app.toasts[0].message,
        "Spotify won't let this computer play this song right now."
    );

    // After a song played, the next refusal is news again.
    app.handle_local(local_retry(2));
    app.handle_local(local_playing(2));
    app.handle_local(local_retry(3));
    app.handle_local(local_refusal(3));
    assert!(app.audio_key_banner);
    assert_eq!(app.toasts.len(), 1);
}

#[test]
fn a_rate_limited_shared_app_brings_up_the_slow_banner_for_premium() {
    let mut app = premium_on_shared_app("slow-banner");
    let now: jiff::Timestamp = "2026-10-21T09:00:00Z".parse().unwrap();
    app.maybe_show_slow_banner(now);
    assert!(!app.slow_banner, "no rate limit, no banner");

    app.shared_rate_limited_at = Some(Instant::now());
    app.maybe_show_slow_banner(now);
    assert!(app.slow_banner);
    assert!(app.dialog.is_none(), "the banner is not a dialog");
    assert_eq!(
        app.settings.slow_app_banner.shown_at.as_deref(),
        Some("2026-10-21T09:00:00Z")
    );
    assert!(app.settings_dirty, "the time it appeared must be saved");

    app.apply(Action::CloseSlowBanner, &egui::Context::default());
    assert!(!app.slow_banner);
    assert_eq!(app.settings.slow_app_banner.dismissals, 1);

    // An old rate limit does not bring it back once a day has passed.
    let tomorrow = now + SLOW_BANNER_INTERVAL;
    app.shared_rate_limited_at = Instant::now().checked_sub(SLOW_BANNER_FRESH);
    app.maybe_show_slow_banner(tomorrow);
    assert!(!app.slow_banner);
}

#[test]
fn the_slow_banner_waits_for_premium_on_the_shared_app() {
    let now: jiff::Timestamp = "2026-10-21T09:00:00Z".parse().unwrap();
    let mut app = premium_on_shared_app("slow-banner-eligibility");
    app.shared_rate_limited_at = Some(Instant::now());
    for product in [None, Some("free"), Some("open")] {
        app.user = Some(User {
            product: product.map(str::to_string),
            ..User::default()
        });
        app.maybe_show_slow_banner(now);
        assert!(!app.slow_banner, "{product:?}");
    }
    app.user = Some(User {
        product: Some("premium".into()),
        ..User::default()
    });
    app.settings.web_client_id = Some("personal-client".into());
    app.maybe_show_slow_banner(now);
    assert!(!app.slow_banner, "a configured personal app");
    app.settings.web_client_id = None;
    app.web_app = Some("personal-client".into());
    app.maybe_show_slow_banner(now);
    assert!(!app.slow_banner, "an active personal app");
    app.web_app = None;
    app.offline = true;
    app.maybe_show_slow_banner(now);
    assert!(!app.slow_banner, "offline");
    app.offline = false;
    app.dialog = Some(Dialog::Shortcuts);
    app.maybe_show_slow_banner(now);
    assert!(!app.slow_banner, "a dialog is up");
    app.dialog = None;
    app.open(Page::Settings);
    app.maybe_show_slow_banner(now);
    assert!(!app.slow_banner, "on the Settings page");
    app.open(Page::Home);
    app.maybe_show_slow_banner(now);
    assert!(app.slow_banner);

    // Setting up a personal app takes the banner away.
    app.web_app = Some("personal-client".into());
    app.maybe_show_slow_banner(now);
    assert!(!app.slow_banner);
    assert_eq!(app.settings.slow_app_banner.dismissals, 0);
}

#[test]
fn the_slow_banner_shows_once_a_day_and_stops_after_three_closes() {
    let mut app = premium_on_shared_app("slow-banner-frequency");
    let ctx = egui::Context::default();
    let mut now: jiff::Timestamp = "2026-10-21T09:00:00Z".parse().unwrap();
    for closed in 1..=crate::settings::SlowAppBanner::MAX_DISMISSALS {
        app.shared_rate_limited_at = Some(Instant::now());
        app.maybe_show_slow_banner(now);
        assert!(app.slow_banner, "day {closed}");
        app.apply(Action::CloseSlowBanner, &ctx);
        app.maybe_show_slow_banner(now + jiff::SignedDuration::from_hours(23));
        assert!(!app.slow_banner, "at most once a day");
        assert_eq!(app.settings.slow_app_banner.dismissals, closed);
        now += SLOW_BANNER_INTERVAL;
    }
    app.shared_rate_limited_at = Some(Instant::now());
    app.maybe_show_slow_banner(now + SLOW_BANNER_INTERVAL);
    assert!(!app.slow_banner, "closed three times, never again");

    // The count survives a restart.
    let saved = serde_json::to_string(&app.settings).unwrap();
    let mut restarted = premium_on_shared_app("slow-banner-frequency-restart");
    restarted.settings = serde_json::from_str(&saved).unwrap();
    restarted.shared_rate_limited_at = Some(Instant::now());
    restarted.maybe_show_slow_banner(now + SLOW_BANNER_INTERVAL);
    assert!(!restarted.slow_banner);
}

#[test]
fn answering_the_intro_counts_as_todays_slow_banner() {
    let mut app = premium_on_shared_app("slow-banner-after-intro");
    app.settings.personal_app_intro_seen = false;
    app.maybe_suggest_personal_app();
    assert!(matches!(app.dialog, Some(Dialog::PersonalAppIntro)));
    app.shared_rate_limited_at = Some(Instant::now());
    app.maybe_show_slow_banner(jiff::Timestamp::now());
    assert!(!app.slow_banner, "not over the intro");
    app.apply(Action::CloseDialog, &egui::Context::default());
    app.maybe_show_slow_banner(jiff::Timestamp::now());
    assert!(!app.slow_banner, "not straight after the intro either");
    assert_eq!(app.settings.slow_app_banner.dismissals, 0);
}

#[test]
fn missing_invalid_and_future_banner_times_do_not_hold_it_back() {
    let now: jiff::Timestamp = "2026-10-21T09:00:00Z".parse().unwrap();
    assert!(slow_banner_due(None, now));
    assert!(slow_banner_due(Some("not a timestamp"), now));
    assert!(slow_banner_due(Some("2026-10-22T09:00:00Z"), now));
    assert!(!slow_banner_due(Some("2026-10-21T08:00:00Z"), now));
}

#[test]
fn identical_error_toasts_are_collapsed() {
    let mut app = headless_app();
    app.toast_error("Couldn't start playback: Device not found.");
    app.toast_error("Couldn't start playback: Device not found.");
    assert_eq!(app.toasts.len(), 1, "the same failure is shown once");

    app.toast_error("Couldn't skip: Device not found.");
    assert_eq!(app.toasts.len(), 2, "a different failure is still news");

    // Once the newest toast has faded, saying it again is news too.
    app.toasts.last_mut().unwrap().created = Instant::now() - Duration::from_secs(5);
    app.toast_error("Couldn't skip: Device not found.");
    assert_eq!(app.toasts.len(), 3);
}
