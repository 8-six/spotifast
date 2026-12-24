//! The version, its links and its credits.

use egui::{Ui, Vec2};

use super::{Row, Section};
use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Dialog};
use crate::theme::{self, Icon};
use crate::ui::widgets;

/// The GitHub release page of the running version, opened by About's
/// Release notes button. Every release is tagged `v` and its version.
pub(super) const RELEASE_NOTES_URL: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/releases/tag/v",
    env!("CARGO_PKG_VERSION")
);

/// fastframe's site, opened by About's fastframe button. fastframe is the
/// shared desktop layer Spotifast is built on, so it is named there by name.
const FASTFRAME_URL: &str = "https://fastframe.dev";

pub(super) fn sections(app: &App) -> Vec<Section> {
    let locale = app.locale;
    let words = [
        gettext(
            locale,
            "Built with Rust, egui, fastframe, and librespot. Not affiliated with Spotify.",
        ),
        gettext(locale, "Check for updates"),
        gettext(locale, "Release notes"),
        gettext(locale, "Keyboard shortcuts"),
        gettext(locale, "Source code"),
    ];
    vec![Section::new(
        gettext(locale, "About"),
        vec![
            Row::whole(
                format!("Spotifast {}", env!("CARGO_PKG_VERSION")),
                |app, ui| {
                    card(app, ui);
                    false
                },
            )
            .keywords(words.join(" ")),
        ],
    )]
}

fn card(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let built_with = gettext(
        locale,
        "Built with Rust, egui, fastframe, and librespot. Not affiliated with Spotify.",
    );
    let check_for_updates = gettext(locale, "Check for updates");
    let checking = gettext(locale, "Checking…");
    let keyboard_shortcuts = gettext(locale, "Keyboard shortcuts");
    let release_notes = gettext(locale, "Release notes");
    let source_code = gettext(locale, "Source code");
    ui.horizontal(|ui| {
        let (logo, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
        theme::logo(ui, logo.center(), 40.0);
        ui.vertical(|ui| {
            theme::text(
                ui,
                format!("Spotifast {}", env!("CARGO_PKG_VERSION")),
                theme::semibold(15.0),
                palette.text,
            );
            theme::text(
                ui,
                built_with.as_ref(),
                theme::regular(13.0),
                palette.secondary,
            );
        });
    });
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let check_label = if app.update_checking {
            &checking
        } else {
            &check_for_updates
        };
        if theme::soft_button(ui, &palette, Some(Icon::Refresh), check_label, false).clicked()
            && !app.update_checking
        {
            app.actions.push(Action::CheckForUpdates);
        }
        if theme::soft_button(
            ui,
            &palette,
            Some(Icon::ExternalLink),
            &release_notes,
            false,
        )
        .clicked()
        {
            app.actions
                .push(Action::OpenUrl(RELEASE_NOTES_URL.to_owned()));
        }
        if theme::soft_button(ui, &palette, Some(Icon::Info), &keyboard_shortcuts, false).clicked()
        {
            app.actions.push(Action::ShowDialog(Dialog::Shortcuts));
        }
        if theme::soft_button(ui, &palette, Some(Icon::ExternalLink), &source_code, false).clicked()
        {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(env!("CARGO_PKG_REPOSITORY")));
        }
        // fastframe is a name, so the label stays untranslated.
        if theme::soft_button(ui, &palette, Some(Icon::ExternalLink), "fastframe", false).clicked()
        {
            app.actions.push(Action::OpenUrl(FASTFRAME_URL.to_owned()));
        }
    });
    ui.add_space(14.0);
    if widgets::credit(ui, &palette, locale) {
        app.actions
            .push(Action::OpenUrl(widgets::AUTHOR_URL.to_owned()));
    }
    ui.add_space(10.0);
}
