use super::*;
use crate::app::testing::*;

/// A cover that could not be read, its bytes not decoding say, is asked
/// for again after a pause, a few times at most, and once more when the
/// network comes back.
#[test]
fn a_cover_that_could_not_be_read_is_asked_for_again_a_few_times() {
    let mut app = test_app("accent-retry");
    let url = "http://127.0.0.1:9/offline";
    let mut reads = 0;
    for _ in 0..ACCENT_READS + 2 {
        app.tint_for(Some(url));
        if app.accent_pending.contains(url) {
            reads += 1;
            app.handle_backend_events(vec![Event::Accent {
                url: url.into(),
                palette: Err("the cover's bytes do not decode".into()),
            }]);
            app.tint_for(Some(url));
            assert!(!app.accent_pending.contains(url), "not at once");
            if reads < ACCENT_READS {
                let wake = app
                    .next_accent_retry(Instant::now())
                    .expect("a frame comes for the next read");
                assert!(wake <= ACCENT_RETRY * 2, "{wake:?}");
            }
        }
        if let Some(failed) = app.accent_failed.get_mut(url) {
            failed.retry_at = Instant::now() - Duration::from_millis(1);
        }
    }
    assert_eq!(reads, ACCENT_READS);
    assert_eq!(app.next_accent_retry(Instant::now()), None, "given up on");
    app.on_network_restored();
    app.tint_for(Some(url));
    assert!(app.accent_pending.contains(url), "the network came back");
}

/// A change of colours keeps the old ones until the window's picture of
/// them arrives, or a short wait passes without one, then applies.
#[test]
fn a_colour_change_waits_for_the_picture_of_the_old_colours() {
    let ctx = egui::Context::default();
    let mut app = test_app("theme-reveal");
    app.reveal_theme_changes = true;
    let frame = |app: &mut App, time: f64| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| app.apply_theme(ui.ctx()),
        );
        output.textures_delta.clear();
        output
    };
    ctx.set_theme(egui::ThemePreference::Dark);
    frame(&mut app, 0.0);
    assert_eq!(app.palette, Palette::dark(), "the first colours at once");

    ctx.set_theme(egui::ThemePreference::Light);
    let output = frame(&mut app, 0.1);
    assert_eq!(app.palette, Palette::dark(), "held for the picture");
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Screenshot(_)))
    );
    frame(&mut app, 0.2);
    assert_eq!(app.palette, Palette::dark());
    frame(&mut app, 0.5);
    assert_eq!(app.palette, Palette::light(), "no picture came: apply");
}

#[test]
fn custom_theme_cache_preserves_first_frame_and_settings_after_file_removal_or_corruption() {
    let mut app = test_app("custom-theme-restart");
    app.backend.shutdown();
    let ctx = egui::Context::default();
    let directory = app.dirs.config.join("themes");
    let file = directory.join("local.json");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        &file,
        br##"{"base":"light","colors":{"accent":"#8c3fa5"}}"##,
    )
    .unwrap();
    app.settings.theme = ThemeChoice::Dark;
    app.settings.audio_cache_mb = 777;
    app.settings.custom_theme = Some("local.json".into());
    assert!(
        !app.custom_themes.loading(),
        "construction never starts theme discovery"
    );
    app.load_custom_themes(&Waker::default());
    wait_for_custom_themes(&mut app, &ctx);
    app.apply_theme(&ctx);
    let mut expected = Palette::light();
    expected.accent = egui::Color32::from_rgb(140, 63, 165);
    assert_eq!(app.palette, expected);
    app.save_settings();
    app.flush_files();
    let accepted = Settings::load(&app.dirs.settings_file());
    assert!(accepted.custom_theme_cache.is_some());

    for contents in [
        None,
        Some("{broken"),
        Some(r##"{"colors":{"accent":"#bad"}}"##),
    ] {
        if let Some(contents) = contents {
            std::fs::write(&file, contents).unwrap();
        } else {
            std::fs::remove_file(&file).unwrap();
        }
        let mut restored = App::new(
            &Waker::default(),
            app.dirs.clone(),
            Settings::load(&app.dirs.settings_file()),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        restored.backend.shutdown();
        assert_eq!(
            restored.palette, expected,
            "even the first window clear uses the accepted palette"
        );
        let ctx = egui::Context::default();
        restored.attach(&ctx);
        restored.apply_theme(&ctx);
        assert_eq!(ctx.theme(), egui::Theme::Light);
        assert_eq!(restored.palette, expected);
        restored.load_custom_themes(&Waker::default());
        wait_for_custom_themes(&mut restored, &ctx);
        restored.apply_theme(&ctx);
        assert_eq!(restored.palette, expected);
        assert!(
            theme::catalog_detail(
                &restored.custom_themes,
                crate::i18n::Locale::English,
                Some("local.json")
            )
            .contains("last usable")
        );
        restored.save_settings();
        restored.flush_files();
        assert_eq!(Settings::load(&restored.dirs.settings_file()), accepted);
    }
    std::fs::remove_dir_all(app.dirs.config.parent().unwrap()).unwrap();
}

/// What a scan reports when Omarchy is (or is not) followed.
fn show_system_theme(
    app: &mut App,
    ctx: &egui::Context,
    theme: Option<theme::CustomTheme>,
    follows: bool,
) {
    app.custom_themes = theme::Catalog::preview(theme.into_iter().collect(), follows);
    app.adopt_custom_themes(ctx);
}

fn wait_for_custom_themes(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.custom_themes.loading() {
        app.poll_custom_themes(ctx);
        assert!(Instant::now() < deadline, "theme worker did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn following_omarchy_is_automatic_live_and_never_overrides_an_explicit_choice() {
    let mut app = test_app("system-omarchy");
    app.backend.shutdown();
    let ctx = egui::Context::default();
    app.settings = Settings::default();
    app.window_hidden = true;
    app.resume_track = Some("spotify:track:playing".into());
    app.resume_position_ms = 123_000;
    let theme = theme::CustomTheme {
        filename: "omarchy.json".into(),
        palette: Palette::light(),
    };
    show_system_theme(&mut app, &ctx, Some(theme.clone()), true);
    app.apply_theme(&ctx);
    assert_eq!(app.palette, theme.palette);
    assert_eq!(app.settings.theme, ThemeChoice::System);
    assert!(app.settings.custom_theme.is_none());
    app.save_settings();
    app.flush_files();
    let saved = Settings::load(&app.dirs.settings_file());
    assert_eq!(saved.fixed_palette(), Some(theme.palette));

    show_system_theme(&mut app, &ctx, None, true);
    app.apply_theme(&ctx);
    assert_eq!(
        app.palette, theme.palette,
        "missing colours retain the last palette"
    );
    for (choice, expected) in [
        (ThemeChoice::Dark, Palette::dark()),
        (ThemeChoice::Light, Palette::light()),
    ] {
        app.apply(Action::SetTheme(choice), &ctx);
        let mut updated = theme.clone();
        updated.palette.accent = egui::Color32::RED;
        show_system_theme(&mut app, &ctx, Some(updated), true);
        app.apply_theme(&ctx);
        assert_eq!(app.palette, expected);
    }
    app.apply(Action::SetTheme(ThemeChoice::System), &ctx);
    assert_eq!(app.palette.accent, egui::Color32::RED);
    let custom = theme::CustomTheme {
        filename: "mine.json".into(),
        palette: Palette::dark(),
    };
    app.custom_themes = theme::Catalog::preview(vec![custom.clone()], false);
    app.apply(Action::SetCustomTheme(custom.filename.clone()), &ctx);
    show_system_theme(&mut app, &ctx, Some(theme), true);
    app.apply_theme(&ctx);
    assert_eq!(app.palette, custom.palette);
    app.apply(Action::SetTheme(ThemeChoice::System), &ctx);
    show_system_theme(&mut app, &ctx, None, false);
    assert!(app.settings.system_theme_cache.is_none());
    assert_eq!(app.theme_preference(), egui::ThemePreference::System);
    assert!(app.window_hidden);
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:playing"));
    assert_eq!(app.resume_position_ms, 123_000);
    std::fs::remove_dir_all(app.dirs.config.parent().unwrap()).unwrap();
}

/// Follow system shows the chosen light palette in light mode and the
/// dark one in dark mode, switching live as the system does; a palette
/// of the other base is refused, and Omarchy still wins (#619).
#[test]
fn follow_system_switches_between_the_chosen_light_and_dark_palettes() {
    let mut app = headless_app();
    app.reveal_theme_changes = false;
    let ctx = egui::Context::default();
    app.settings.theme = ThemeChoice::System;
    let named = |filename: &str, mut palette: Palette, accent| {
        palette.accent = accent;
        theme::CustomTheme {
            filename: filename.into(),
            palette,
        }
    };
    let latte = named("Latte.json", Palette::light(), egui::Color32::RED);
    let mocha = named("Mocha.json", Palette::dark(), egui::Color32::BLUE);
    app.custom_themes = theme::Catalog::preview(vec![latte.clone(), mocha.clone()], false);
    let light = fastframe_theme::Base::Light;
    let dark = fastframe_theme::Base::Dark;
    app.apply(Action::SetPairTheme(light, Some("Mocha.json".into())), &ctx);
    app.apply(Action::SetPairTheme(dark, Some("Latte.json".into())), &ctx);
    app.apply(
        Action::SetPairTheme(dark, Some("missing.json".into())),
        &ctx,
    );
    assert!(
        app.settings.theme_pair.is_default(),
        "each slot takes its own base"
    );
    app.apply(Action::SetPairTheme(light, Some("Latte.json".into())), &ctx);
    app.apply(Action::SetPairTheme(dark, Some("Mocha.json".into())), &ctx);
    assert!(app.settings_dirty);
    assert_eq!(app.theme_preference(), egui::ThemePreference::System);

    let system = |app: &mut App, theme| {
        ctx.options_mut(|options| options.fallback_theme = theme);
        #[cfg(target_os = "linux")]
        {
            app.system_appearance = Some(crate::appearance::SystemAppearance::fixed(
                theme == egui::Theme::Dark,
            ));
        }
        app.apply_theme(&ctx);
    };
    system(&mut app, egui::Theme::Light);
    assert_eq!(ctx.theme(), egui::Theme::Light);
    assert_eq!(app.palette, latte.palette);
    system(&mut app, egui::Theme::Dark);
    assert_eq!(ctx.theme(), egui::Theme::Dark);
    assert_eq!(app.palette, mocha.palette);

    // Spotifast's own Light for light mode again.
    app.apply(Action::SetPairTheme(light, None), &ctx);
    system(&mut app, egui::Theme::Light);
    assert_eq!(app.palette, Palette::light());
    assert_eq!(app.settings.theme_pair.filename(dark), Some("Mocha.json"));

    // The dark palette's file disappears: its last colours stay.
    app.custom_themes = theme::Catalog::preview(Vec::new(), false);
    app.adopt_custom_themes(&ctx);
    system(&mut app, egui::Theme::Dark);
    assert_eq!(app.palette, mocha.palette);

    // One palette for everything still overrides the pair.
    app.custom_themes = theme::Catalog::preview(vec![latte.clone()], false);
    app.apply(Action::SetCustomTheme("Latte.json".into()), &ctx);
    system(&mut app, egui::Theme::Dark);
    assert_eq!(app.palette, latte.palette);
    app.apply(Action::SetTheme(ThemeChoice::System), &ctx);
    system(&mut app, egui::Theme::Dark);
    assert_eq!(app.palette, mocha.palette, "the pair comes back");

    // Following Omarchy shows its palette, as before.
    let omarchy = named("omarchy.json", Palette::light(), egui::Color32::GREEN);
    show_system_theme(&mut app, &ctx, Some(omarchy.clone()), true);
    app.apply_theme(&ctx);
    assert_eq!(app.palette, omarchy.palette);
}

/// winit reports no system theme on Linux, so "Follow system" takes
/// the desktop portal's preference, and a fixed choice ignores it.
#[cfg(target_os = "linux")]
#[test]
fn follow_system_uses_the_desktops_preference_on_linux() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.settings.theme = ThemeChoice::System;
    ctx.set_theme(app.theme_preference());
    app.system_appearance = Some(crate::appearance::SystemAppearance::fixed(false));
    app.apply_theme(&ctx);
    assert_eq!(ctx.theme(), egui::Theme::Light);
    assert_eq!(app.palette, Palette::light());

    app.system_appearance = Some(crate::appearance::SystemAppearance::fixed(true));
    app.apply_theme(&ctx);
    assert_eq!(ctx.theme(), egui::Theme::Dark);

    app.settings.theme = ThemeChoice::Dark;
    ctx.set_theme(app.theme_preference());
    app.system_appearance = Some(crate::appearance::SystemAppearance::fixed(false));
    app.apply_theme(&ctx);
    assert_eq!(ctx.theme(), egui::Theme::Dark, "a chosen theme wins");
}

#[test]
fn custom_theme_reload_updates_the_selected_palette_without_showing_the_window() {
    let mut app = test_app("custom-theme-reload");
    app.backend.shutdown();
    let ctx = egui::Context::default();
    let directory = app.dirs.config.join("themes");
    let file = directory.join("omarchy.json");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(&file, br#"{"base":"dark"}"#).unwrap();
    app.settings.custom_theme = Some("omarchy.json".into());
    app.load_custom_themes(&Waker::default());
    wait_for_custom_themes(&mut app, &ctx);
    app.apply_theme(&ctx);
    assert_eq!(app.palette, Palette::dark());

    app.window_hidden = true;
    app.settings.volume = 37;
    app.resume_track = Some("spotify:track:playing".into());
    app.resume_position_ms = 123_000;
    let queue: std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>> = Default::default();
    app.control_commands = Some(queue.clone());
    for (contents, expected) in [
        (r#"{"base":"light"}"#, Palette::light()),
        ("broken", Palette::light()),
        (r#"{"base":"dark"}"#, Palette::dark()),
    ] {
        std::fs::write(&file, contents).unwrap();
        queue.lock().unwrap().push(ControlCommand::ReloadThemes);
        app.handle_control_commands();
        assert!(matches!(app.actions.as_slice(), [Action::ReloadThemes]));
        let action = app.actions.pop().unwrap();
        app.apply(action, &ctx);
        wait_for_custom_themes(&mut app, &ctx);
        app.apply_theme(&ctx);
        assert_eq!(app.palette, expected);
        assert!(app.window_hidden);
        assert_eq!(app.settings.volume, 37);
        assert_eq!(app.resume_track.as_deref(), Some("spotify:track:playing"));
        assert_eq!(app.resume_position_ms, 123_000);
        assert_eq!(app.settings.custom_theme.as_deref(), Some("omarchy.json"));
    }

    app.apply(Action::SetTheme(ThemeChoice::Light), &ctx);
    app.apply(Action::ReloadThemes, &ctx);
    wait_for_custom_themes(&mut app, &ctx);
    app.apply_theme(&ctx);
    assert_eq!(
        app.palette,
        Palette::light(),
        "a hook never selects a custom theme"
    );
    assert!(app.settings.custom_theme.is_none());
    std::fs::remove_dir_all(app.dirs.config.parent().unwrap()).unwrap();
}

#[test]
fn custom_theme_worker_does_not_block_selection_or_restore_a_stale_choice() {
    let mut app = test_app("custom-theme-worker");
    app.backend.shutdown();
    let ctx = egui::Context::default();
    let directory = app.dirs.config.join("themes");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("old.json"), br#"{"base":"dark"}"#).unwrap();
    app.settings.custom_theme = Some("old.json".into());
    app.load_custom_themes(&Waker::default());
    app.apply(Action::SetTheme(ThemeChoice::Light), &ctx);
    assert_eq!(app.palette, Palette::light());
    assert!(app.custom_themes.loading());
    wait_for_custom_themes(&mut app, &ctx);
    app.apply_theme(&ctx);
    assert_eq!(app.palette, Palette::light());
    assert!(app.custom_themes.find("old.json").is_some());
    assert!(app.settings.custom_theme.is_none());
    assert!(app.settings.custom_theme_cache.is_none());
    std::fs::remove_dir_all(app.dirs.config.parent().unwrap()).unwrap();
}

#[test]
fn custom_theme_changes_egui_base_and_colors_together_and_builtin_choices_remain_available() {
    let mut app = test_app("custom-theme");
    let ctx = egui::Context::default();
    app.settings.theme = ThemeChoice::System;
    let mut palette = Palette::light();
    palette.accent = egui::Color32::RED;
    app.custom_themes = theme::Catalog::preview(
        vec![theme::CustomTheme {
            filename: "local.json".into(),
            palette,
        }],
        false,
    );
    app.apply(Action::SetCustomTheme("local.json".into()), &ctx);
    assert_eq!(app.palette, palette);
    assert_eq!(
        app.settings.theme,
        ThemeChoice::System,
        "custom selection preserves the built-in choice"
    );
    assert_eq!(ctx.theme(), egui::Theme::Light);
    assert!(!ctx.global_style().visuals.dark_mode);
    assert_eq!(ctx.global_style().visuals.panel_fill, palette.panel);
    let accepted = app.settings.clone();
    app.apply(Action::SetCustomTheme("missing.json".into()), &ctx);
    assert_eq!(
        app.settings, accepted,
        "an unavailable selection cannot erase usable settings"
    );
    app.apply(Action::SettingsChanged, &ctx);
    assert_eq!(
        ctx.theme(),
        egui::Theme::Light,
        "unrelated settings must keep the custom base"
    );
    for choice in ThemeChoice::ALL {
        app.apply(Action::SetTheme(choice), &ctx);
        assert_eq!(app.settings.theme, choice);
        assert!(app.settings.custom_theme.is_none());
        assert!(app.settings.custom_theme_cache.is_none());
        if choice != ThemeChoice::System {
            assert_eq!(app.palette.dark, choice == ThemeChoice::Dark);
        }
    }
}
