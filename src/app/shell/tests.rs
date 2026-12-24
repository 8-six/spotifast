use super::*;
use crate::app::testing::*;

/// A narrow window takes width from the side panels before the top bar
/// runs out of room (#624), and the widths the listener chose come back
/// once the window widens. With the Queue open, the window's minimum
/// grows to the panels' least widths and the page's.
#[test]
fn a_new_window_opens_settings_where_the_last_one_was() {
    let draw = |ctx: &egui::Context, app: &mut App| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 500.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
        output.textures_delta.clear();
    };
    let mut app = test_app("scroll-survives-the-window");
    let ctx = egui::Context::default();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.settings_area = crate::ui::settings::Area::Appearance;
    app.apply(Action::Open(Page::Settings), &ctx);
    app.page_scroll = Some((Page::Settings.encode(), 300.0));
    app.restore_scroll = app.page_scroll.clone();
    for _ in 0..3 {
        draw(&ctx, &mut app);
    }
    assert_eq!(app.page_scroll.as_ref().map(|at| at.1), Some(300.0));

    let ctx = egui::Context::default();
    app.attach(&ctx);
    for _ in 0..3 {
        draw(&ctx, &mut app);
    }
    assert_eq!(app.page_scroll.as_ref().map(|at| at.1), Some(300.0));
}

/// The title bar choice is saved and, because decorations are fixed when
/// a window is created, replaces only the main window's native window.
/// The mini player picks it up the next time the main window opens.
#[test]
fn choosing_the_custom_title_bar_recreates_only_the_main_window() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.apply(Action::SetCustomTitlebar(true), &ctx);
    assert!(app.settings.custom_titlebar);
    assert!(app.switch_intent, "the main window is replaced");
    assert_eq!(
        fastframe_titlebar::enabled(),
        cfg!(any(windows, target_os = "linux"))
    );

    app.switch_intent = false;
    app.apply(Action::SetCustomTitlebar(true), &ctx);
    assert!(!app.switch_intent, "an unchanged choice keeps the window");

    app.apply(Action::SetCustomTitlebar(false), &ctx);
    assert!(!app.settings.custom_titlebar);
    assert!(!fastframe_titlebar::enabled());
}

/// #704: a window size saved below the minimum is not restored, so the
/// window opens at its default size. The position is kept.
#[test]
fn a_saved_window_below_its_minimum_opens_at_the_default_size() {
    let root = std::env::temp_dir().join(format!(
        "spotifast-undersized-window-test-{}",
        std::process::id()
    ));
    let dirs = || AppDirs {
        config: root.join("config"),
        state: root.join("state"),
        cache: root.join("cache"),
    };
    std::fs::create_dir_all(&dirs().state).unwrap();
    for (saved, expected) in [
        (Some([64.0, 64.0]), None),
        (Some([1240.0, 800.0]), Some([1240.0, 800.0])),
    ] {
        SessionState {
            window_size: saved,
            window_pos: Some([100.0, 150.0]),
            ..SessionState::default()
        }
        .save(&dirs().session_file());
        let mut app = App::new(
            &Waker::default(),
            dirs(),
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        assert_eq!(app.window_geometry.size, expected, "{saved:?}");
        assert_eq!(app.window_geometry.position, Some([100.0, 150.0]));
        app.backend.shutdown();
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A window left maximized or full screen comes back that way, instead of
/// being restored down by the session's size and position.
#[test]
fn a_window_that_fills_the_screen_keeps_its_state_over_the_session_geometry() {
    // On Windows only fullscreen lyrics make the frameless main window
    // full screen, so a restored full screen is left instead; see
    // a_window_closed_in_fullscreen_lyrics_returns_to_its_previous_mode.
    let cases: &[(&str, Option<bool>, Option<bool>)] = if cfg!(windows) {
        &[("maximized", Some(true), None)]
    } else {
        &[
            ("maximized", Some(true), None),
            ("full screen", None, Some(true)),
        ]
    };
    for &(name, maximized, fullscreen) in cases {
        let mut app = headless_app();
        app.window_geometry.size = Some([1024.0, 768.0]);
        app.window_geometry.position = Some([100.0, 150.0]);

        let ctx = egui::Context::default();
        let mut raw_input = egui::RawInput::default();
        let viewport = raw_input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default();
        viewport.maximized = maximized;
        viewport.fullscreen = fullscreen;

        let mut output = ctx.run_ui(raw_input, |_ui| app.attach(&ctx));
        output.textures_delta.clear();
        let commands = &output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("the root viewport")
            .commands;
        assert!(
            !commands.iter().any(|command| matches!(
                command,
                egui::ViewportCommand::InnerSize(_) | egui::ViewportCommand::OuterPosition(_)
            )),
            "a {name} window is neither resized nor moved: {commands:?}"
        );
        app.backend.shutdown();
    }
}

/// Closing the app in fullscreen lyrics leaves eframe to restore the
/// window full screen without them, and on Windows nothing else could
/// leave it. The next start returns it to the mode the lyrics came from.
#[test]
fn a_window_closed_in_fullscreen_lyrics_returns_to_its_previous_mode() {
    use crate::settings::WindowMode;
    use egui::ViewportCommand::{Fullscreen, InnerSize, Maximized};
    let ordinary = WindowMode::default();
    let maximized = WindowMode {
        maximized: true,
        ..WindowMode::default()
    };
    let full_screen = WindowMode {
        fullscreen: true,
        ..WindowMode::default()
    };
    for (left, expected) in [
        (Some(ordinary), vec![Fullscreen(false)]),
        (Some(maximized), vec![Fullscreen(false), Maximized(true)]),
        (Some(full_screen), vec![Fullscreen(true)]),
        // Nothing remembered: only macOS keeps the restored state.
        (
            None,
            if STARTS_WINDOWED {
                vec![Fullscreen(false)]
            } else {
                vec![]
            },
        ),
    ] {
        let mut app = headless_app();
        app.window_geometry.size = Some([1024.0, 768.0]);
        app.session_lyrics_fullscreen_from = left;

        let ctx = egui::Context::default();
        let input = |fullscreen| {
            let mut raw_input = egui::RawInput::default();
            raw_input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .fullscreen = Some(fullscreen);
            raw_input
        };
        // On Windows eframe turns the restored full screen on after the
        // app is created, so only the first frame sees it.
        let mut commands = Vec::new();
        for mut output in [
            ctx.run_ui(input(false), |_ui| app.attach(&ctx)),
            ctx.run_ui(input(true), |_ui| app.leave_restored_full_screen(&ctx)),
        ] {
            output.textures_delta.clear();
            commands.extend(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .clone(),
            );
        }
        let modes: Vec<_> = commands
            .iter()
            .filter(|command| matches!(command, Fullscreen(_) | Maximized(_)))
            .cloned()
            .collect();
        assert_eq!(modes, expected, "{left:?}");
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, InnerSize(_))),
            "{left:?}: the size was the builder's, before the window existed"
        );
        assert_eq!(app.session_lyrics_fullscreen_from, None);
        app.backend.shutdown();
    }
}

#[test]
fn a_demo_window_keeps_its_requested_geometry_over_the_saved_session() {
    let mut app = headless_app();
    crate::demo::populate(&mut app);
    app.window_geometry.size = Some([1100.0, 700.0]);
    app.window_geometry.position = Some([100.0, 150.0]);

    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(Default::default(), |_ui| app.attach(&ctx));
    output.textures_delta.clear();
    let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        !commands.iter().any(|command| matches!(
            command,
            egui::ViewportCommand::InnerSize(_) | egui::ViewportCommand::OuterPosition(_)
        )),
        "the last real session must not move or resize the demo: {commands:?}"
    );
    app.backend.shutdown();
}

/// No tray, or closing set to quit: a start in the tray opens the window.
#[test]
fn a_hidden_start_without_a_way_back_opens_the_window() {
    use fastframe_shell::Resident;
    let mut app = test_app("hidden-start-no-tray");
    assert!(app.tray.is_none());
    assert!(!Resident::start_hidden(&mut app));
    assert!(!app.window_hidden);
    app.backend.shutdown();
}

/// A tray no panel shows yet may only be early at login; with none by
/// the deadline the window opens, since nothing could bring it back.
#[test]
fn a_hidden_start_waits_for_a_panel_then_shows_the_window() {
    let mut app = test_app("hidden-start-tray-wait");
    let started = Instant::now();
    app.tray_wait = Some(started + TRAY_WAIT);
    app.check_tray_wait(started + Duration::from_secs(5), false);
    assert!(!app.wants_show, "still early");
    app.check_tray_wait(started + TRAY_WAIT, false);
    assert!(app.wants_show, "no panel came");
    assert_eq!(app.tray_wait, None);

    app.wants_show = false;
    app.tray_wait = Some(started + TRAY_WAIT);
    app.check_tray_wait(started + Duration::from_secs(5), true);
    assert_eq!(app.tray_wait, None, "a panel shows the item");
    app.check_tray_wait(started + TRAY_WAIT, false);
    assert!(!app.wants_show);
    app.backend.shutdown();
}

/// The Tray icon setting picks the tray's rendition on Linux and
/// Windows, Colour being today's icon; the macOS menu bar keeps its
/// template image whatever the file says (#128).
#[test]
fn the_tray_icon_setting_picks_the_rendition_except_on_macos() {
    use crate::settings::TrayIcon;
    use fastframe_tray::IconColour;
    let renditions = [TrayIcon::Colour, TrayIcon::White, TrayIcon::Black].map(tray_icon_colour);
    if cfg!(target_os = "macos") {
        assert_eq!(renditions, [IconColour::Original; 3]);
    } else {
        assert_eq!(
            renditions,
            [IconColour::Original, IconColour::White, IconColour::Black]
        );
    }
}

/// Closing hides to the tray only when the tray can take the app, and
/// never overrides a quit or a switch between windows. The decision runs
/// in the logic pass, so it also holds for a minimised window, whose
/// drawing eframe skips.
#[test]
fn a_close_request_hides_to_the_tray_from_the_logic_pass() {
    use fastframe_shell::{Closed, Resident};
    let mut app = headless_app();
    app.note_close_request(true, false);
    assert_eq!(app.closed(), Closed::Quit, "no tray to hide to");
    app.note_close_request(false, true);
    assert_eq!(app.closed(), Closed::Quit, "nothing asked to close");
    app.note_close_request(true, true);
    assert_eq!(app.closed(), Closed::Hide);

    let mut app = headless_app();
    app.quit_requested = true;
    app.note_close_request(true, true);
    assert_eq!(app.closed(), Closed::Quit, "Quit from the tray wins");
}

/// A SIGTERM quits the way the Quit command does, so the shutdown stops
/// Soloist and saves the state, from the window or the tray alike.
#[test]
fn a_request_to_end_the_process_quits_once() {
    use fastframe_shell::{Headless, Resident};
    let mut app = headless_app();
    app.quit_when_asked(false);
    assert!(app.actions.is_empty());
    app.quit_when_asked(true);
    assert!(matches!(app.actions.as_slice(), [Action::Quit]));
    let ctx = egui::Context::default();
    Resident::window_gone(&mut app);
    assert_eq!(app.headless_frame(&ctx), Headless::Quit);
    app.quit_when_asked(true);
    assert!(
        app.actions.is_empty(),
        "a quit under way is not asked again"
    );
}

/// A menu-bar pick made while Spotifast runs in the tray is applied by
/// the headless tick, not held until a window opens: playback items act
/// at once, an item that goes somewhere in the window opens it there,
/// and editing, with no text field to act on, is dropped.
#[test]
fn the_tray_applies_menu_bar_picks() {
    use crate::mac_menu::MenuCommand;
    use fastframe_shell::{Headless, Resident};
    let mut app = headless_app();
    let ctx = egui::Context::default();
    Resident::window_gone(&mut app);
    app.actions.clear();
    app.menu_picks = vec![MenuCommand::Copy, MenuCommand::Settings];
    app.handle_app_menu(&ctx);
    assert!(matches!(
        app.actions.as_slice(),
        [Action::ShowWindow, Action::Open(Page::Settings)]
    ));
    app.actions.clear();
    app.menu_picks = vec![MenuCommand::Settings];
    ctx.begin_pass(egui::RawInput::default());
    let answer = app.headless_frame(&ctx);
    ctx.end_pass().textures_delta.clear();
    assert!(app.menu_picks.is_empty(), "the tick read it");
    assert_eq!(answer, Headless::Show);
    assert!(matches!(app.page(), Page::Settings));
}

/// Quit wins over everything, a switch between the main window and the
/// mini player reopens at once, and closing to the tray runs headless
/// until Show or Quit.
#[test]
fn the_shell_learns_what_a_closed_window_means() {
    use fastframe_shell::{Closed, Headless, Resident};
    let mut app = headless_app();
    let ctx = egui::Context::default();
    assert_eq!(app.closed(), Closed::Quit);
    app.hide_intent = true;
    assert_eq!(app.closed(), Closed::Hide);
    app.switch_intent = true;
    assert_eq!(app.closed(), Closed::Reopen);
    app.quit_requested = true;
    assert_eq!(app.closed(), Closed::Quit);
    app.quit_requested = false;
    Resident::window_gone(&mut app);
    assert!(app.window_hidden && !app.hide_intent);
    assert_eq!(
        app.headless_frame(&ctx),
        Headless::Wait,
        "a sleep until the next pass asked for, which a wake cuts short"
    );
    app.wants_show = true;
    assert_eq!(app.headless_frame(&ctx), Headless::Show);
    app.quit_requested = true;
    assert_eq!(app.headless_frame(&ctx), Headless::Quit);
}

/// A replaced window, as when the mini player's taskbar setting
/// changes, is titled with the playing song again, not left as
/// "Spotifast".
#[test]
fn a_new_window_is_titled_with_the_playing_song() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.attach(&ctx);
    app.window_title = "Bonobo - Rosewood".into();
    app.attach(&ctx);
    assert!(
        app.window_title.is_empty(),
        "the next frame sends the title again"
    );
}

/// A window in the Dock is drawn no frames, so the one frame a Show
/// request buys has to be the frame that brings it back. Focus alone
/// leaves it down there, and nothing asks again.
#[test]
fn showing_a_minimized_window_restores_it_before_focusing_it() {
    // #given a window exists, minimized rather than closed
    let mut app = headless_app();
    let ctx = egui::Context::default();
    assert!(!app.window_hidden, "a window this app still owns");

    // #when something asks for the window: the Dock, the tray, or
    // `spotifast show`
    let mut output = ctx.run_ui(Default::default(), |ui| {
        app.apply(Action::ShowWindow, ui.ctx());
    });
    output.textures_delta.clear();

    // #then
    let commands = &output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .expect("the root viewport")
        .commands;
    assert!(
        commands.contains(&egui::ViewportCommand::Minimized(false)),
        "asked to show, but never asked to come out of the Dock: {commands:?}"
    );
    assert!(
        commands.contains(&egui::ViewportCommand::Focus),
        "restored but left behind whatever is in front of it: {commands:?}"
    );
}

#[test]
fn repeated_show_requests_never_close_or_hide_the_window() {
    for hidden in [false, true] {
        let mut app = headless_app();
        app.window_hidden = hidden;
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            app.apply(Action::ShowWindow, ui.ctx());
            app.apply(Action::ShowWindow, ui.ctx());
        });
        output.textures_delta.clear();
        assert!(!app.hide_intent);
        assert_eq!(app.wants_show, hidden);
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(!commands.contains(&egui::ViewportCommand::Close));
        if !hidden {
            assert!(commands.contains(&egui::ViewportCommand::Focus));
        }
        app.backend.shutdown();
    }
}

/// The daily update check waits for a connection that is not metered,
/// and, where the app follows the system's word on it, for the internet.
/// Where it does not (Windows), a "no internet" hint holds nothing back.
#[test]
fn a_metered_connection_puts_off_the_update_check() {
    for (metered, online, follows, checked, why) in [
        (false, true, true, true, "not checked on a free network"),
        (true, true, false, false, "checked on a metered network"),
        (false, false, true, false, "checked without internet"),
        (
            false,
            false,
            false,
            true,
            "held by a hint it does not follow",
        ),
    ] {
        let mut app = headless_app();
        app.settings.check_for_updates = true;
        app.last_update_check = None;
        app.follows_reachability = follows;
        change_power(&app, |conditions| {
            conditions.metered = metered;
            conditions.online = online;
        });
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.background_frame(ui.ctx());
        });
        output.textures_delta.clear();
        assert_eq!(app.last_update_check.is_some(), checked, "{why}");
    }
}

/// An automatic download put off on a metered connection starts once the
/// connection is not, rather than at the next daily check, and not while
/// the connection is down: a download that fails would stop the next
/// automatic one.
#[test]
fn an_update_held_on_a_metered_connection_downloads_when_it_is_not() {
    use crate::updates::{DownloadState, Installation, Kind};
    let mut app = headless_app();
    app.settings.update_automatically = true;
    app.settings.check_for_updates = false;
    // Where the app follows the system's word on reaching the internet.
    app.follows_reachability = true;
    app.update = Some(crate::updates::Release {
        version: "0.999.0".into(),
        url: "https://example.invalid/release".into(),
        published_at: None,
    });
    change_power(&app, |conditions| conditions.metered = true);
    app.handle_backend_events(vec![Event::UpdateSupport(Ok(Installation {
        executable: "/test/spotifast".into(),
        kind: Kind::Portable,
    }))]);
    let ctx = egui::Context::default();
    let pass = |app: &mut App| {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.background_frame(ui.ctx());
        });
        output.textures_delta.clear();
    };
    pass(&mut app);
    assert!(
        matches!(app.update_download, DownloadState::Idle),
        "downloaded on a metered network"
    );

    // A metered connection that drops reads as neither metered nor
    // online: still nothing to download over.
    change_power(&app, |conditions| {
        conditions.metered = false;
        conditions.online = false;
    });
    pass(&mut app);
    assert!(
        matches!(app.update_download, DownloadState::Idle),
        "downloaded without internet"
    );

    change_power(&app, |conditions| conditions.online = true);
    pass(&mut app);
    assert!(matches!(
        app.update_download,
        DownloadState::Downloading { .. }
    ));
}

/// A step held while automatic downloads are off waits for them to be
/// turned back on, rather than being dropped when the network comes back.
#[test]
fn a_held_update_waits_for_automatic_downloads_to_be_turned_on() {
    use crate::updates::{DownloadState, Installation, Kind};
    let mut app = headless_app();
    app.settings.update_automatically = true;
    app.settings.check_for_updates = false;
    app.update = Some(crate::updates::Release {
        version: "0.999.0".into(),
        url: "https://example.invalid/release".into(),
        published_at: None,
    });
    change_power(&app, |conditions| conditions.metered = true);
    app.handle_backend_events(vec![Event::UpdateSupport(Ok(Installation {
        executable: "/test/spotifast".into(),
        kind: Kind::Portable,
    }))]);
    let ctx = egui::Context::default();
    let pass = |app: &mut App| {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.background_frame(ui.ctx());
        });
        output.textures_delta.clear();
    };
    pass(&mut app);
    assert!(app.held_update.is_some());

    app.settings.update_automatically = false;
    change_power(&app, |conditions| conditions.metered = false);
    pass(&mut app);
    assert!(matches!(app.update_download, DownloadState::Idle));
    assert!(app.held_update.is_some(), "dropped while turned off");

    app.settings.update_automatically = true;
    pass(&mut app);
    assert!(matches!(
        app.update_download,
        DownloadState::Downloading { .. }
    ));
}

#[test]
fn native_fullscreen_exit_restores_the_previous_window_mode() {
    for was_fullscreen in [false, true] {
        let mut app = headless_app();
        app.lyrics_fullscreen = Some(was_fullscreen);
        app.lyrics_fullscreen_seen = true;
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .fullscreen = Some(false);
        let mut output = ctx.run_ui(input, |ui| app.frame_ui(ui));
        output.textures_delta.clear();
        assert_eq!(app.lyrics_fullscreen, None);
        assert!(!app.lyrics_fullscreen_seen);
        let commands: Vec<_> = output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .filter_map(|command| {
                if let egui::ViewportCommand::Fullscreen(value) = command {
                    Some(*value)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(commands, vec![was_fullscreen]);
    }
}

/// Windows leaves the main window far under its minimum when the monitor
/// it was on goes away (#704). The window asks for its minimum back, once
/// for each size it is left at, and never as the mini player or while
/// minimized.
#[test]
fn a_main_window_left_under_its_minimum_asks_for_it_back() {
    fn frame(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        minimized: bool,
    ) -> Vec<egui::Vec2> {
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.minimized = Some(minimized);
        viewport.inner_rect = Some(egui::Rect::from_min_size(egui::pos2(40.0, 40.0), size));
        let mut output = ctx.run_ui(input, |ui| app.refit_undersized_window(ui.ctx()));
        output.textures_delta.clear();
        output
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .map(|viewport| viewport.commands)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|command| match command {
                egui::ViewportCommand::InnerSize(size) => Some(size),
                _ => None,
            })
            .collect()
    }
    let min = egui::Vec2::from(crate::window::MAIN_MIN_SIZE);
    let tiny = egui::vec2(247.0, 261.0);
    let mut app = headless_app();
    let ctx = egui::Context::default();
    assert_eq!(frame(&ctx, &mut app, egui::vec2(1240.0, 800.0), false), []);
    assert_eq!(frame(&ctx, &mut app, tiny, false), [min]);
    // The system keeps it there: asked once, not every frame.
    assert_eq!(frame(&ctx, &mut app, tiny, false), []);
    // Left that small again later, it asks again.
    assert_eq!(frame(&ctx, &mut app, min, false), []);
    assert_eq!(frame(&ctx, &mut app, tiny, false), [min]);

    let ctx = egui::Context::default();
    assert_eq!(frame(&ctx, &mut app, tiny, true), []);
    app.backend.shutdown();
}

#[test]
fn leaving_lyrics_fullscreen_keeps_window_bounds_until_native_restore() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    app.lyrics_fullscreen = Some(false);
    app.lyrics_fullscreen_seen = true;
    app.window_geometry.size = Some([900.0, 650.0]);
    app.window_geometry.position = Some([100.0, 80.0]);
    // Escape is applied while the viewport still reports the old screen.
    app.actions.push(Action::SetLyricsFullscreen(false));
    for _ in 0..2 {
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.fullscreen = Some(true);
        viewport.inner_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1080.0),
        ));
        viewport.outer_rect = viewport.inner_rect;
        let mut output = ctx.run_ui(input, |ui| {
            app.frame_ui(ui);
            app.remember_geometry(ui.ctx());
        });
        output.textures_delta.clear();
        assert_eq!(app.lyrics_fullscreen, None);
        assert_eq!(app.window_geometry.size, Some([900.0, 650.0]));
        assert_eq!(app.window_geometry.position, Some([100.0, 80.0]));
    }
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.fullscreen = Some(false);
    viewport.inner_rect = Some(egui::Rect::from_min_size(
        egui::pos2(120.0, 100.0),
        egui::vec2(940.0, 680.0),
    ));
    viewport.outer_rect = viewport.inner_rect;
    let mut output = ctx.run_ui(input, |ui| {
        app.frame_ui(ui);
        app.remember_geometry(ui.ctx());
    });
    output.textures_delta.clear();
    assert_eq!(app.window_geometry.size, Some([940.0, 680.0]));
    assert_eq!(app.window_geometry.position, Some([120.0, 100.0]));
    app.backend.shutdown();
}

/// Settings takes Spotifast out of the Dock only while its menu-bar
/// item is there to bring a closed window back (#837).
#[test]
fn the_dock_icon_goes_only_while_the_menu_bar_item_stays() {
    assert!(super::shows_in_dock(true, true));
    assert!(!super::shows_in_dock(false, true));
    assert!(super::shows_in_dock(false, false), "no way back without it");
    assert!(super::shows_in_dock(true, false));
}

/// Dock menu picks wait in their own queue, which the application reads
/// with or without a window, and never in the menu bar's, which only a
/// window reads. A pick in the tray would otherwise wait for a window.
#[cfg(target_os = "macos")]
#[test]
fn dock_menu_picks_become_playback_actions_without_a_window() {
    use crate::mac_menu::{self, MenuCommand};
    let mut app = headless_app();
    let _ = mac_menu::drain_dock_commands();
    mac_menu::push_dock_command(MenuCommand::PlayPause);
    mac_menu::push_dock_command(MenuCommand::Next);
    mac_menu::push_dock_command(MenuCommand::Previous);
    assert!(mac_menu::drain_commands().is_empty());
    app.actions.clear();
    app.handle_dock_menu();
    assert!(matches!(
        app.actions.as_slice(),
        [Action::TogglePlay, Action::Next, Action::Previous]
    ));
    assert!(mac_menu::drain_dock_commands().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn notch_commands_become_playback_actions_without_a_window() {
    use crate::notch::{self, NotchCommand};
    let mut app = headless_app();
    let _ = notch::drain_commands();
    notch::push_command(NotchCommand::PlayPause);
    notch::push_command(NotchCommand::Next);
    notch::push_command(NotchCommand::Seek(45_000));
    app.actions.clear();
    app.handle_notch_commands();
    assert!(matches!(
        app.actions.as_slice(),
        [Action::TogglePlay, Action::Next, Action::Seek(45_000)]
    ));
    assert!(notch::drain_commands().is_empty());
}

/// eframe runs only the logic of a hidden, minimised or occluded window,
/// so the logic pass alone must ask for the next one. Otherwise a window
/// on another workspace sleeps until something else wakes it, and stops
/// polling the playing device and updating the media controls.
#[test]
fn logic_pass_alone_schedules_the_next_one_while_playing() {
    let mut app = headless_app();
    app.local.track = Some(crate::player::LocalTrack {
        uri: "spotify:track:a".into(),
        ..Default::default()
    });
    app.local.playback = Playback::Playing;
    assert!(app.now_playing().is_some_and(|now| now.playing));

    let ctx = egui::Context::default();
    let delays = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&delays);
    ctx.set_request_repaint_callback(move |info| {
        seen.lock().unwrap().push(info.delay);
    });
    // The first pass settles start-up work (zoom, fonts) that asks for an
    // immediate pass of its own; the steady state is what matters.
    for _ in 0..3 {
        delays.lock().unwrap().clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.background_frame(ui.ctx());
        });
        output.textures_delta.clear();
    }

    let soonest = delays.lock().unwrap().iter().copied().min();
    assert!(
        soonest.is_some_and(|delay| delay > Duration::ZERO && delay <= Duration::from_millis(250)),
        "a hidden window's logic must wake again within 250 ms while playing, \
             without spinning; asked for {soonest:?}"
    );
}

#[test]
fn playlist_row_cache_rebuilds_for_edits_refreshes_and_window_jumps() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.playlist_pages.insert(
        "rows".into(),
        PlaylistPage {
            items: PagedList {
                items: vec![cached_playlist_row("spotify:track:first")],
                total: Some(100),
                next_offset: Some(1),
                loaded_once: true,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let cached = |app: &mut App, owner_name: &str| {
        let page = app.playlist_pages.remove("rows").unwrap();
        let result = crate::ui::collection::playlist_cached_table_items(
            app,
            "rows",
            page.generation,
            &page.items,
            None,
            owner_name,
        );
        app.playlist_pages.insert("rows".into(), page);
        result
    };
    let (rows, _, _) = cached(&mut app, "");
    let first = Arc::as_ptr(&rows);
    drop(rows);

    let (rows, _, _) = cached(&mut app, "renamed owner");
    assert_ne!(Arc::as_ptr(&rows), first);
    let first = Arc::as_ptr(&rows);
    drop(rows);

    let page = app.playlist_pages.get_mut("rows").unwrap();
    page.items
        .items
        .insert(0, cached_playlist_row("spotify:track:added"));
    page.items.revision += 1;
    let (rows, positions, _) = cached(&mut app, "renamed owner");
    assert_ne!(Arc::as_ptr(&rows), first);
    assert_eq!(rows[0].0.uri(), "spotify:track:added");
    assert_eq!(positions.as_slice(), [0, 1]);
    drop(rows);
    drop(positions);

    app.handle_api(ApiResponse::PlaylistItems {
        id: "rows".into(),
        offset: 0,
        generation: 0,
        result: Ok(crate::api::models::Page {
            items: vec![cached_playlist_row("spotify:track:refreshed")],
            total: 100,
            limit: 1,
            offset: 0,
            next: Some("next".into()),
        }),
    });
    let (rows, positions, _) = cached(&mut app, "renamed owner");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0.uri(), "spotify:track:refreshed");
    assert_eq!(positions.as_slice(), [0]);
    drop(rows);
    drop(positions);

    app.playlist_pages
        .get_mut("rows")
        .unwrap()
        .items
        .window_request = Some(50);
    app.handle_api(ApiResponse::PlaylistItems {
        id: "rows".into(),
        offset: 50,
        generation: 0,
        result: Ok(crate::api::models::Page {
            items: vec![cached_playlist_row("spotify:track:window")],
            total: 100,
            limit: 1,
            offset: 50,
            next: Some("next".into()),
        }),
    });
    let (rows, positions, _) = cached(&mut app, "renamed owner");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0.uri(), "spotify:track:window");
    assert_eq!(positions.as_slice(), [0]);
}

#[test]
fn playlist_window_reads_wait_for_an_optimistic_snapshot_to_be_confirmed() {
    for unconfirmed in [false, true] {
        let mut app = headless_app();
        app.backend.set_offline(true);
        app.playlist_pages.insert(
            "edited".into(),
            PlaylistPage {
                generation: 7,
                items: PagedList {
                    items: (0..50)
                        .map(|index| cached_playlist_row(&format!("spotify:track:edited_{index}")))
                        .collect(),
                    total: Some(1_000),
                    next_offset: Some(50),
                    loaded_once: true,
                    ..Default::default()
                },
                optimistic_snapshot: unconfirmed.then(|| "written".into()),
                ..Default::default()
            },
        );
        app.load_window(Page::Playlist("edited".into()), 750);
        if unconfirmed {
            assert!(
                app.backend.take_playlist_item_requests().is_empty(),
                "a distant read would describe the old playlist snapshot"
            );
            let rows = &app.playlist_pages["edited"].items;
            assert_eq!(rows.base_offset, 0);
            assert_eq!(rows.items.len(), 50);
            assert_eq!(
                rows.items[0].playable().unwrap().uri(),
                "spotify:track:edited_0"
            );
            assert!(!rows.loading);
        } else {
            assert_eq!(
                app.backend.take_playlist_item_requests(),
                [("edited".into(), 750, 7)]
            );
        }
        app.backend.shutdown();
    }
}

/// A repeated song in a window that does not start at the first row keeps
/// the Web API's removal by URI, which needs no local playback.
#[test]
fn removing_a_repeated_song_from_a_later_window_still_removes_by_uri() {
    let once = "spotify:track:once";
    let twice = "spotify:track:twice";
    let mut app = headless_app();
    app.backend.set_offline(true);
    playlist_with_rows(&mut app, &[once, twice, twice]);
    let page = app.playlist_pages.get_mut("edit").unwrap();
    page.items.base_offset = 100;
    page.items.total = Some(103);
    app.apply(
        Action::RemoveFromPlaylist {
            playlist_id: "edit".into(),
            uris: vec![twice.into()],
            positions: vec![101],
        },
        &egui::Context::default(),
    );
    assert!(app.backend.take_playlist_row_removals().is_empty());
}

#[test]
fn an_overlapping_window_can_extend_a_restored_partial_prefix() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let mut items = PagedList::default();
    items.restore_cached(
        vec![cached_playlist_row("spotify:track:cached"); 499],
        1000,
        Some(499),
    );
    app.playlist_pages.insert(
        "overlap".into(),
        PlaylistPage {
            items,
            cache_restored_through: Some(499),
            tail_checked: true,
            ..Default::default()
        },
    );
    app.load_window(Page::Playlist("overlap".into()), 499);
    app.handle_api(ApiResponse::PlaylistItems {
        id: "overlap".into(),
        offset: 450,
        generation: 0,
        result: Ok(crate::api::models::Page {
            items: vec![cached_playlist_row("spotify:track:fresh"); 50],
            total: 1000,
            offset: 450,
            limit: 50,
            next: Some("next".into()),
        }),
    });
    let items = &app.playlist_pages["overlap"].items;
    assert!(!items.loading);
    assert_eq!(items.items.len(), 500);
    assert_eq!(items.next_offset, Some(500));
}

#[test]
fn late_disk_prefix_does_not_replace_a_pending_distant_window() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let mut items = PagedList::default();
    items.restore_cached(
        vec![cached_playlist_row("spotify:track:first"); 50],
        1000,
        Some(50),
    );
    items.window_at(720, 50);
    app.playlist_pages.insert(
        "late".into(),
        PlaylistPage {
            generation: 7,
            items_generation: 7,
            tail_checked: true,
            playlist: Loadable::Loaded(Playlist {
                snapshot_id: Some("same".into()),
                ..Default::default()
            }),
            items,
            pending_cache: Some(PlaylistCache {
                snapshot: "same".into(),
                items: vec![cached_playlist_row("spotify:track:cached"); 500],
                total: 1000,
                next_offset: Some(500),
                appendable: false,
            }),
            ..Default::default()
        },
    );
    app.try_adopt_playlist_cache("late");
    let page = &app.playlist_pages["late"];
    assert_eq!(page.items.base_offset, 700);
    assert!(page.items.loading);
    assert_eq!(page.items.windows.get(&0).map(Vec::len), Some(500));
}

#[test]
fn sorting_an_album_invalidates_the_in_flight_window() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.load_generation = 7;
    app.album_pages.insert(
        "album".into(),
        AlbumPage {
            generation: 7,
            tracks: PagedList {
                base_offset: 150,
                total: Some(200),
                loading: true,
                window_request: Some(150),
                next_offset: Some(150),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    app.table_sorts.insert(
        Page::Album("album".into()),
        TableSort {
            column: SortColumn::Title,
            ascending: true,
        },
    );
    app.load_more(Page::Album("album".into()));
    let generation = app.album_pages["album"].generation;
    app.handle_api(ApiResponse::AlbumTracks {
        id: "album".into(),
        offset: 0,
        generation,
        result: Ok(crate::api::models::Page {
            items: vec![Track::default(); 50],
            total: 200,
            offset: 0,
            limit: 50,
            next: Some("next".into()),
        }),
    });
    app.handle_api(ApiResponse::AlbumTracks {
        id: "album".into(),
        offset: 150,
        generation: 7,
        result: Ok(crate::api::models::Page {
            items: vec![Track::default(); 50],
            total: 200,
            offset: 150,
            limit: 50,
            next: None,
        }),
    });
    assert_eq!(app.album_pages["album"].tracks.items.len(), 50);
    assert_eq!(app.album_pages["album"].tracks.next_offset, Some(50));
}

#[test]
fn album_window_from_an_evicted_generation_cannot_replace_current_rows() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.album_pages.insert(
        "album".into(),
        AlbumPage {
            generation: 8,
            ..Default::default()
        },
    );
    app.handle_api(ApiResponse::AlbumTracks {
        id: "album".into(),
        offset: 150,
        generation: 7,
        result: Ok(crate::api::models::Page {
            items: vec![Track::default()],
            total: 200,
            ..Default::default()
        }),
    });
    assert!(app.album_pages["album"].tracks.items.is_empty());
}

/// What a Raycast script sends becomes the same action a menu pick or a
/// media key would produce.
#[test]
fn a_control_command_becomes_the_action_it_names() {
    // #given
    let mut app = headless_app();
    let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
    app.control_commands = Some(std::sync::Arc::clone(&queue));

    // #when
    queue.lock().expect("the queue").extend([
        ControlCommand::Next,
        ControlCommand::Previous,
        ControlCommand::SeekBy(-15_000),
        ControlCommand::VolumeBy(10),
        ControlCommand::SetVolume(240),
        ControlCommand::ToggleShuffle,
        ControlCommand::Show,
    ]);
    app.handle_control_commands();

    // #then
    assert!(
        matches!(
            app.actions.as_slice(),
            [
                Action::Next,
                Action::Previous,
                Action::SeekBy(-15_000),
                Action::VolumeBy(10),
                // A percentage above the scale is clamped, not wrapped.
                Action::SetVolume(100),
                Action::ToggleShuffle,
                Action::ShowWindow,
            ]
        ),
        "{:?}",
        app.actions
    );
    assert!(queue.lock().expect("the queue").is_empty());
}

/// Control clients can set state, seek, play a URI, and transfer playback.
#[test]
fn a_key_can_ask_for_a_state_rather_than_a_toggle() {
    // #given
    let mut app = headless_app();
    let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
    app.control_commands = Some(std::sync::Arc::clone(&queue));

    // #when
    queue.lock().expect("the queue").extend([
        ControlCommand::SetShuffle(true),
        ControlCommand::SetRepeat(RepeatMode::Track),
        ControlCommand::SeekTo(90_000),
        ControlCommand::PlayUri("spotify:playlist:pl1".to_owned()),
        ControlCommand::Transfer("abc123".to_owned()),
        ControlCommand::RefreshDevices,
        // Nothing is playing in a headless app, so there is no track to
        // save and this one falls away rather than erroring.
        ControlCommand::ToggleSaved,
    ]);
    app.handle_control_commands();

    // #then
    assert!(
        matches!(
            app.actions.as_slice(),
            [
                Action::SetShuffle(true),
                Action::SetRepeat(RepeatMode::Track),
                Action::Seek(90_000),
                Action::PlayContext {
                    offset_uri: None,
                    offset_index: None,
                    ..
                },
                Action::Transfer(_),
                Action::RefreshDevices,
            ]
        ),
        "{:?}",
        app.actions
    );
    assert!(queue.lock().expect("the queue").is_empty());
}

/// New snapshot fields are appended so older clients keep working.
#[test]
fn the_snapshot_appends_what_a_key_needs_without_moving_what_was_there() {
    // #given
    let mut app = headless_app();
    app.handle_local(LocalState {
        playback: Playback::Playing,
        track: Some(crate::player::LocalTrack {
            uri: "spotify:track:t1".to_owned(),
            title: "Go".to_owned(),
            artists: vec![ArtistRef {
                name: "The Band".to_owned(),
                ..ArtistRef::default()
            }],
            album: "First".to_owned(),
            art_url: Some("https://i.scdn.co/image/abc".to_owned()),
            duration_ms: 200_000,
            ..Default::default()
        }),
        position_ms: 20_000,
        volume: percent_to_volume(35),
        shuffle: true,
        repeat: RepeatMode::Track,
        ..LocalState::default()
    });

    // #when
    let snapshot = app.control_snapshot();
    let fields: Vec<&str> = snapshot.split('\t').collect();

    // #then
    assert_eq!(
        fields,
        [
            // The nine a media key or a Raycast script already read.
            "playing",
            "Go",
            "The Band",
            "First",
            "20000",
            "200000",
            "35",
            "on",
            "track",
            // The three a Stream Deck key needs, appended.
            "https://i.scdn.co/image/abc",
            // Saved state is unknown before sign-in.
            "unknown",
            // Local playback is this computer, which Spotify has not
            // named because it is not a remote device.
            "Spotifast",
        ]
    );
    // No devices seen yet is an empty array, not an empty string, so a
    // client never special-cases the answer.
    assert_eq!(
        app.control_devices_snapshot(),
        crate::single_instance::NO_DEVICES
    );
}

/// `play` and `pause` say what state to end in, so the one that would
/// undo the current state does nothing.
#[test]
fn play_and_pause_do_not_toggle_the_wrong_way() {
    let mut app = headless_app();
    let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
    app.control_commands = Some(std::sync::Arc::clone(&queue));

    // Nothing is playing in a headless app, so `pause` has nothing to do
    // and `play` asks for the toggle.
    queue
        .lock()
        .expect("the queue")
        .extend([ControlCommand::Pause, ControlCommand::Play]);
    app.handle_control_commands();

    assert!(
        matches!(app.actions.as_slice(), [Action::TogglePlay]),
        "{:?}",
        app.actions
    );
}
