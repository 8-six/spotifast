//! Who is signed in, and the Client ID the app signs in with.

use egui::{Align, Layout, Ui};

use super::{PERSONAL_APP_FOCUS_ID, Row, Section, text_field};
use crate::api::models::pick_image;
use crate::app::App;
use crate::i18n::gettext;
use crate::model::Action;
use crate::theme::{self, Icon};
use crate::ui::widgets;

const SETUP_URL: &str = "https://spotifast.rocks/getting-started/#make-a-spotify-app";

pub(super) fn sections(app: &App) -> Vec<Section> {
    let locale = app.locale;
    let wanted = app
        .settings
        .web_client_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let in_use = wanted.is_some() && app.web_app.as_deref() == wanted;
    let has_id = wanted.is_some();
    let sign_out = gettext(locale, "Sign out");
    let account = gettext(locale, "Account");
    vec![
        Section::new(
            account.clone(),
            vec![Row::whole(format!("{sign_out} {account}"), |app, ui| {
                profile(app, ui);
                false
            })],
        ),
        Section::new(
            gettext(locale, "Spotify registration"),
            vec![
                Row::new(
                    gettext(locale, "Client ID"),
                    if app.shared_grant && !in_use {
                        gettext(
                            locale,
                            "You're still on the shared sign-in Spotifast used before, which Spotify can stop accepting at any time. Register Spotifast to keep listening.",
                        )
                    } else {
                        gettext(
                            locale,
                            "Spotifast connects with the Client ID you registered with Spotify.",
                        )
                    },
                    client_id_field,
                ),
                Row::new(
                    gettext(locale, "Register Spotifast"),
                    gettext(
                        locale,
                        "It takes about two minutes in Spotify's developer dashboard.",
                    ),
                    |app, ui| {
                        let palette = app.palette;
                        let guide = gettext(app.locale, "Setup guide");
                        if theme::pill_button(ui, &palette, &guide, false).clicked() {
                            app.actions.push(Action::OpenUrl(SETUP_URL.into()));
                        }
                        false
                    },
                )
                .when(!in_use),
                Row::note(
                    gettext(locale, "Spotifast registered"),
                    if app.shared_grant {
                        gettext(
                            locale,
                            "Supported requests use your Client ID. Other requests use the shared sign-in.",
                        )
                    } else {
                        gettext(
                            locale,
                            "Spotifast uses your Client ID for Spotify's Web API.",
                        )
                    },
                )
                .when(in_use),
                Row::new(
                    gettext(locale, "Authorize your Client ID"),
                    gettext(
                        locale,
                        "Spotify opens in your browser to verify the account.",
                    ),
                    |app, ui| {
                        let palette = app.palette;
                        let authorize = gettext(app.locale, "Authorize");
                        if theme::pill_button(ui, &palette, &authorize, true).clicked() {
                            app.actions.push(Action::ConfigurePersonalWebApp);
                        }
                        false
                    },
                )
                .when(!in_use && has_id),
            ],
        ),
    ]
}

/// The signed-in account, with the way out of it.
fn profile(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let avatar = app
            .user
            .as_ref()
            .and_then(|user| pick_image(&user.images, app.art_px(56.0)).map(str::to_string));
        widgets::cover(ui, &palette, avatar.as_deref(), 56.0, 28.0, Icon::User);
        ui.vertical(|ui| {
            let name = app
                .user
                .as_ref()
                .map(|user| user.name().to_string())
                .unwrap_or_default();
            let product = app
                .user
                .as_ref()
                .and_then(|user| user.product.clone())
                .map(|product| match product.as_str() {
                    "premium" => "Spotify Premium".to_string(),
                    "free" | "open" => {
                        gettext(locale, "Spotify Free, local playback needs Premium").into_owned()
                    }
                    other => other.to_string(),
                })
                .unwrap_or_default();
            // Spotify does not tell every app the plan: a name alone sits
            // beside the middle of the picture.
            if product.is_empty() && !app.local.connected {
                ui.add_space(17.0);
            }
            theme::text(ui, name, theme::semibold(16.0), palette.text);
            if !product.is_empty() {
                theme::text(ui, product, theme::regular(13.0), palette.secondary);
            }
            if let Some(username) = app.local.connected.then(|| app.local.username.clone())
                && !username.is_empty()
            {
                theme::text(
                    ui,
                    // Translators: {username} is the Spotify account's user name.
                    gettext(locale, "Connected as {username}").replace("{username}", &username),
                    theme::regular(12.0),
                    palette.dim,
                );
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::pill_button(ui, &palette, &gettext(locale, "Sign out"), false).clicked() {
                app.actions.push(Action::SignOut);
            }
        });
    });
    ui.add_space(10.0);
}

/// What is typed stays a draft while it is empty: clearing the field must not
/// forget the app the session signs in with.
fn client_id_field(app: &mut App, ui: &mut Ui) -> bool {
    let draft_id = egui::Id::unique("personal-web-client-id-draft");
    let mut client_id = ui
        .data(|data| data.get_temp::<String>(draft_id))
        .unwrap_or_else(|| app.settings.web_client_id.clone().unwrap_or_default());
    let hint = egui::RichText::new(gettext(app.locale, "Client ID")).color(app.palette.dim);
    let edit = egui::TextEdit::singleline(&mut client_id)
        .id(egui::Id::unique("personal-web-client-id"))
        .hint_text(hint)
        .font(theme::regular(13.0));
    // Wide enough to show a whole Client ID, 32 characters.
    let response = text_field(app, ui, edit, 270.0);
    let focus_id = egui::Id::unique(PERSONAL_APP_FOCUS_ID);
    if ui
        .data_mut(|data| data.remove_temp::<bool>(focus_id))
        .unwrap_or(false)
    {
        response.scroll_to_me(Some(Align::Center));
        response.request_focus();
    }
    if !response.changed() {
        return false;
    }
    let trimmed = client_id.trim().to_string();
    if trimmed.is_empty() {
        ui.data_mut(|data| data.insert_temp(draft_id, client_id));
        return false;
    }
    ui.data_mut(|data| data.remove_temp::<String>(draft_id));
    app.settings.web_client_id = Some(trimmed);
    true
}

/// Soloist supplies audio, while this separate Spotify approval supplies
/// library features. Reuse the existing grant without changing players.
pub(in crate::ui) fn spotify_access_control(app: &mut App, ui: &mut egui::Ui) {
    use crate::backend::LocalPlayback;
    let locale = app.locale;
    let palette = app.palette;
    let (status, busy, action) = match &app.local_playback {
        LocalPlayback::Ready { .. } => (gettext(locale, "Connected"), false, None),
        LocalPlayback::Authorizing => (
            gettext(locale, "Finish authorizing in your browser."),
            true,
            None,
        ),
        LocalPlayback::Connecting => (gettext(locale, "Connecting to Spotify…"), true, None),
        LocalPlayback::WaitingForNetwork => (gettext(locale, "Waiting for network…"), true, None),
        LocalPlayback::Unavailable => ("".into(), false, Some(gettext(locale, "Authorize"))),
        LocalPlayback::Failed(_) => ("".into(), false, Some(gettext(locale, "Try again"))),
    };
    if let Some(action) = action {
        let mut response = theme::pill_button(ui, &palette, &action, true);
        if let LocalPlayback::Failed(error) = &app.local_playback {
            response = response.on_hover_text(error);
        }
        if response.clicked() {
            app.actions.push(Action::EnablePlayback);
        }
    } else {
        ui.horizontal_wrapped(|ui| {
            if busy {
                theme::spinner(ui, 14.0, palette.secondary);
            }
            let galley = crate::bidi::layout(
                ui.painter(),
                &status,
                theme::regular(13.0),
                palette.secondary,
                ui.available_width(),
                usize::MAX,
                None,
            );
            ui.add(egui::Label::new(galley));
        });
    }
}
