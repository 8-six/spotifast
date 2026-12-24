//! How Spotifast lives on the computer, its proxy and its updates.

use egui::Ui;

use super::{Row, Section};
use crate::app::App;
use crate::i18n::{gettext, pgettext};
use crate::model::Action;
use crate::settings::{ProxyMode, TrayIcon};
use crate::theme;
use crate::ui::widgets;

pub(super) fn sections(app: &App) -> Vec<Section> {
    vec![application(app), proxy(app), updates(app)]
}

fn application(app: &App) -> Section {
    let locale = app.locale;
    let start_choice = app.start_with_computer();
    Section::new(
        gettext(locale, "Application"),
        vec![
            Row::switch(
                gettext(locale, "Keep music playing when the window closes"),
                crate::ui::keys::platform_shortcut(
                    &gettext(
                        locale,
                        "Spotifast hides to the system tray. Quit from the tray menu or with Ctrl+Q.",
                    ),
                    // macOS has a menu bar where the others have a tray (#1006).
                    &gettext(
                        locale,
                        "Spotifast hides to the menu bar. Quit from its menu-bar icon or with Cmd+Q.",
                    ),
                )
                .to_owned(),
                |settings| &mut settings.keep_playing_in_background,
            ),
            Row::choice(
                gettext(locale, "Start with your computer"),
                start_with_computer_detail(
                    locale,
                    app.autostart,
                    start_choice,
                    app.settings.keep_playing_in_background,
                ),
                start_with_computer_choices(locale).into(),
                start_choice,
                |app, start| {
                    app.actions.push(Action::SetStartWithComputer(start));
                    false
                },
            )
            .when(
                app.autostart
                    .is_some_and(|state| state != fastframe_autostart::State::Unsupported),
            ),
            // The macOS menu bar already draws its icon black or white to match.
            Row::choice(
                gettext(locale, "Tray icon"),
                gettext(locale, "White or black can match your panel or taskbar."),
                vec![
                    (TrayIcon::Colour, pgettext(locale, "tray icon", "Colour")),
                    (TrayIcon::White, pgettext(locale, "tray icon", "White")),
                    (TrayIcon::Black, pgettext(locale, "tray icon", "Black")),
                ],
                app.settings.tray_icon,
                |app, icon| {
                    app.settings.tray_icon = icon;
                    true
                },
            )
            .when(!cfg!(target_os = "macos")),
            // Applied by the app's next pass (App::sync_dock_icon).
            Row::switch(
                gettext(locale, "Show in Dock"),
                gettext(
                    locale,
                    "When off, Spotifast lives in the menu bar and leaves Cmd+Tab. Open it from its menu-bar icon.",
                ),
                |settings| &mut settings.mac_show_in_dock,
            )
            .when(cfg!(target_os = "macos")),
            Row::switch(
                gettext(locale, "MacBook notch widget"),
                gettext(
                    locale,
                    "Show interactive Now Playing widget when hovering over the notch.",
                ),
                |settings| &mut settings.mac_notch_widget,
            )
            .when(cfg!(target_os = "macos")),
            Row::switch(
                gettext(locale, "Middle-click autoscroll"),
                gettext(
                    locale,
                    "Middle-click a list, then move the pointer to scroll it. Off by default, because a middle click usually pastes on Linux.",
                ),
                |settings| &mut settings.middle_click_autoscroll,
            )
            .when(cfg!(target_os = "linux")),
        ],
    )
}

fn proxy(app: &App) -> Section {
    let locale = app.locale;
    Section::new(
        gettext(locale, "Proxy"),
        vec![
            Row::under(
                pgettext(locale, "proxy", "Mode"),
                gettext(
                    locale,
                    "Off ignores environment variables. System uses them, and the OS proxy on macOS and Windows.",
                ),
                proxy_controls,
            )
            .keywords(format!(
                "{} {}",
                gettext(locale, "Mode, host, port, username and password"),
                gettext(
                    locale,
                    "Off, System, HTTP or SOCKS5 proxy for network requests.",
                ),
            )),
        ],
    )
}

/// The four modes on a line of their own, so they read Off, System, HTTP,
/// SOCKS5, then what the chosen one needs.
fn proxy_controls(app: &mut App, ui: &mut Ui) -> bool {
    let palette = app.palette;
    let locale = app.locale;
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::splat(6.0);
        for choice in ProxyMode::ALL {
            let on = app.settings.proxy_mode == choice;
            if theme::soft_button(ui, &palette, None, &choice.label(locale), on).clicked() && !on {
                app.settings.proxy_mode = choice;
                changed = true;
                app.actions.push(Action::ProxyEdited);
                if !choice.is_manual() {
                    app.actions.push(Action::ApplyProxy);
                }
            }
        }
    });
    ui.add_space(10.0);
    match app.settings.proxy_mode {
        ProxyMode::Off => {
            theme::subtle(ui, &palette, &gettext(locale, "Not using a proxy."));
        }
        ProxyMode::System => {
            theme::subtle(ui, &palette, &gettext(locale, "Using the system proxy."));
        }
        ProxyMode::Http | ProxyMode::Socks => {
            if widgets::proxy_manual_form(
                ui,
                &palette,
                locale,
                &mut app.settings.proxy_host,
                &mut app.settings.proxy_port,
                &mut app.settings.proxy_username,
                &mut app.settings.proxy_password,
            ) {
                changed = true;
                app.actions.push(Action::ProxyEdited);
            }
            ui.add_space(6.0);
            widgets::proxy_scope_note(ui, &palette, locale, app.settings.proxy_mode);
            ui.add_space(10.0);
            let apply = gettext(locale, "Apply settings");
            if theme::pill_button(ui, &palette, &apply, true).clicked() {
                app.actions.push(Action::ApplyProxy);
            }
        }
    }
    ui.add_space(10.0);
    changed
}

fn updates(app: &App) -> Section {
    let locale = app.locale;
    Section::new(
        gettext(locale, "Updates"),
        vec![
            Row::switch(
                gettext(locale, "Automatic update checks"),
                gettext(
                    locale,
                    "Checks GitHub once a day. No personal data is sent.",
                ),
                |settings| &mut settings.check_for_updates,
            ),
            Row::switch(
                gettext(locale, "Update automatically"),
                gettext(
                    locale,
                    "Downloads new releases in the background and installs them the next time Spotifast starts.",
                ),
                |settings| &mut settings.update_automatically,
            ),
        ],
    )
}

/// The choices for starting with the computer, left to right when side by
/// side and top to bottom in a column.
pub(super) fn start_with_computer_choices(
    locale: crate::i18n::Locale,
) -> [(
    Option<fastframe_autostart::Start>,
    std::borrow::Cow<'static, str>,
); 3] {
    use fastframe_autostart::Start;
    [
        (None, pgettext(locale, "start with your computer", "Off")),
        (Some(Start::Window), gettext(locale, "With the window")),
        (
            Some(Start::Hidden),
            if cfg!(target_os = "macos") {
                gettext(locale, "In the menu bar")
            } else {
                gettext(locale, "In the tray")
            },
        ),
    ]
}

/// What the row says under its title: how to finish a registration the
/// system holds for approval, why a start in the tray opens the window
/// while nothing keeps Spotifast there, or what the choices do.
pub(super) fn start_with_computer_detail(
    locale: crate::i18n::Locale,
    state: Option<fastframe_autostart::State>,
    choice: Option<fastframe_autostart::Start>,
    keeps_running: bool,
) -> std::borrow::Cow<'static, str> {
    use fastframe_autostart::{Start, State};
    if matches!(state, Some(State::NeedsApproval(_))) && choice.is_some() {
        gettext(
            locale,
            "Allow Spotifast in System Settings, General, Login Items.",
        )
    } else if choice == Some(Start::Hidden) && !keeps_running {
        if cfg!(target_os = "macos") {
            gettext(
                locale,
                "Starting in the menu bar needs Keep music playing when the window closes. Until then, the window opens.",
            )
        } else {
            gettext(
                locale,
                "Starting in the tray needs Keep music playing when the window closes. Until then, the window opens.",
            )
        }
    } else if cfg!(target_os = "macos") {
        gettext(
            locale,
            "Open Spotifast when you log in, with its window or in the menu bar.",
        )
    } else {
        gettext(
            locale,
            "Open Spotifast when you log in, with its window or in the tray.",
        )
    }
}
