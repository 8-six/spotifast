use super::*;
use crate::app::testing::*;

/// Only a release that installs on its own downloads in the background:
/// not a new major version, not with Update automatically off, and not
/// the version a person went back from. Those wait for the window.
#[test]
fn only_a_release_that_installs_on_its_own_downloads_by_itself() {
    use crate::updates::{DownloadState, Installation, Kind, Offer, VERSION, policy};
    let major: u64 = VERSION.split('.').next().unwrap().parse().unwrap();
    let next = format!("{major}.999.0");
    let left = format!("{major}.998.0");
    let cases = [
        ("same major", next.clone(), true, None, true),
        ("new major", format!("{}.0.0", major + 1), true, None, false),
        ("switched off", next.clone(), false, None, false),
        // Went back from `left`: it is offered, never installed on its own.
        ("went back", left.clone(), true, Some(left.clone()), false),
        // A release newer than the one they left is automatic again.
        ("past it", next.clone(), true, Some(left.clone()), true),
    ];
    for (why, version, automatic, newest_run, downloads) in cases {
        let mut app = headless_app();
        app.settings.update_automatically = automatic;
        app.settings.newest_run = newest_run;
        app.update = Some(crate::updates::Release {
            version,
            url: "https://example.invalid/release".into(),
            published_at: None,
        });
        app.handle_backend_events(vec![Event::UpdateSupport(Ok(Installation {
            executable: "/test/spotifast".into(),
            kind: Kind::Portable,
        }))]);
        app.apply_actions(&egui::Context::default());
        assert_eq!(
            matches!(app.update_download, DownloadState::Downloading { .. }),
            downloads,
            "{why}"
        );
        assert_eq!(
            app.update_offer() == Some(Offer::Automatic),
            downloads,
            "{why}"
        );
    }
    // The newest version that ran only moves forward.
    let mut app = headless_app();
    app.settings.newest_run = Some(format!("{major}.998.0"));
    app.remember_newest_run();
    assert_eq!(
        app.settings.newest_run,
        Some(policy::newest_run(VERSION, Some(&left)))
    );
    app.settings.newest_run = Some("0.0.1".into());
    app.remember_newest_run();
    assert_eq!(app.settings.newest_run.as_deref(), Some(VERSION));
}

#[test]
fn update_checks_leave_the_popup_closed_until_requested() {
    for manual in [false, true] {
        let mut app = headless_app();
        app.handle_backend_events(vec![Event::UpdateChecked {
            manual,
            result: Ok(Some(crate::updates::Release {
                version: "1.2.3".into(),
                url: "https://github.com/crmne/spotifast/releases/tag/v1.2.3".into(),
                published_at: None,
            })),
        }]);
        let ctx = egui::Context::default();
        app.apply_actions(&ctx);
        assert!(app.update.is_some());
        assert!(!app.show_update);
        app.apply(Action::ShowUpdate, &ctx);
        assert!(app.show_update);
    }
}

/// A release that turns out not to sign this copy's download is out all
/// the same: the window says how to get it, not that the download broke.
#[test]
fn a_download_the_release_does_not_sign_becomes_the_notice() {
    use crate::updates::{DownloadState, Manager, Notice, Route};
    let mut app = headless_app();
    app.update = Some(crate::updates::Release {
        version: "1.2.3".into(),
        url: "https://github.com/crmne/spotifast/releases/tag/v1.2.3".into(),
        published_at: None,
    });
    app.update_download = DownloadState::Downloading {
        received: 0,
        total: 0,
    };
    let notice = Notice {
        reason: "The release has no signed download".into(),
        route: Some(Route::Managed {
            manager: Manager::Aur,
            command: Some("yay -Syu spotifast-bin".into()),
        }),
    };
    app.handle_backend_events(vec![
        Event::UpdateSupport(Err(notice.clone())),
        Event::UpdateDownloaded(Err("missing asset".into())),
    ]);
    assert!(matches!(app.update_download, DownloadState::Idle));
    assert_eq!(app.update_support, Some(Err(notice)));
    // A download that breaks for any other reason still says so.
    app.update_support = None;
    app.update_download = DownloadState::Downloading {
        received: 0,
        total: 0,
    };
    app.handle_backend_events(vec![Event::UpdateDownloaded(Err("reset".into()))]);
    assert!(matches!(app.update_download, DownloadState::Failed(_)));
}

#[test]
fn a_manual_update_check_reports_its_result() {
    let mut app = headless_app();
    app.update = Some(crate::updates::Release {
        version: "1.2.3".into(),
        url: "https://github.com/crmne/spotifast/releases/tag/v1.2.3".into(),
        published_at: None,
    });
    app.update_checking = true;
    app.handle_backend_events(vec![Event::UpdateChecked {
        manual: true,
        result: Ok(None),
    }]);

    assert!(!app.update_checking);
    assert_eq!(app.update, None);
    assert_eq!(
        app.toasts.last().map(|toast| toast.message.as_str()),
        Some("Spotifast is up to date")
    );

    app.toasts.clear();
    app.update_checking = true;
    app.handle_backend_events(vec![Event::UpdateChecked {
        manual: true,
        result: Err("GitHub is unavailable".into()),
    }]);

    assert!(!app.update_checking);
    assert_eq!(
        app.toasts.last().map(|toast| toast.message.as_str()),
        Some("Couldn't check for updates: GitHub is unavailable")
    );
    assert_eq!(
        app.toasts.last().map(|toast| &toast.kind),
        Some(&ToastKind::Error)
    );
}

/// An MSI update Windows finishes at the next restart is installed, so
/// it reads as information. A rolled-back update is still an error.
#[test]
fn an_update_windows_finishes_on_restart_is_information() {
    let mut app = headless_app();
    app.report_update_failure(fastframe_update::Launch::RESTART_TO_FINISH.into());
    let toast = app.toasts.last().unwrap();
    assert_eq!(
        toast.message,
        "The update is installed. Restart your computer to finish it."
    );
    assert_eq!(toast.kind, ToastKind::Info);

    app.report_update_failure(fastframe_update::Launch::RESTORED.into());
    let toast = app.toasts.last().unwrap();
    assert_eq!(toast.message, fastframe_update::Launch::RESTORED);
    assert_eq!(toast.kind, ToastKind::Error);
}

#[test]
fn the_daily_update_check_only_announces_a_new_release() {
    let mut app = headless_app();
    app.update_checking = true;
    app.handle_backend_events(vec![Event::UpdateChecked {
        manual: false,
        result: Ok(None),
    }]);
    assert!(
        app.toasts.is_empty(),
        "the current release needs no daily toast"
    );

    app.update_checking = true;
    app.handle_backend_events(vec![Event::UpdateChecked {
        manual: false,
        result: Ok(Some(crate::updates::Release {
            version: "1.2.3".into(),
            url: "https://github.com/crmne/spotifast/releases/tag/v1.2.3".into(),
            published_at: None,
        })),
    }]);

    assert_eq!(
        app.update.as_ref().map(|release| release.version.as_str()),
        Some("1.2.3")
    );
    assert_eq!(
        app.toasts.last().map(|toast| toast.message.as_str()),
        Some("Spotifast 1.2.3 is available")
    );
}
