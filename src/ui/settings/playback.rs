//! The player on this computer, local files and Spotify Soloist.

use egui::Ui;

use super::{Row, Section, Text, text_field};
use crate::app::App;
use crate::backend::LocalPlayback;
use crate::i18n::{gettext, ngettext, pgettext};
use crate::model::Action;
use crate::theme::{self, Icon};

pub(super) fn sections(app: &App) -> Vec<Section> {
    let locale = app.locale;
    let built_in = !app.settings.soloist_enabled;
    vec![
        player(app),
        Section::new(
            gettext(locale, "Local files"),
            vec![local_files(app).when(built_in)],
        ),
        crate::ui::soloist::section(app),
    ]
}

/// The built-in player: hidden while Soloist plays in its place.
fn player(app: &App) -> Section {
    let locale = app.locale;
    let built_in = !app.settings.soloist_enabled;
    let (status, detail, action) = match &app.local_playback {
        LocalPlayback::Ready { .. } => (
            pgettext(locale, "playback status", "Ready"),
            gettext(locale, "This computer is a Spotify Connect device."),
            None,
        ),
        LocalPlayback::Authorizing => (
            pgettext(locale, "playback status", "Setting up"),
            gettext(locale, "Finish authorizing in your browser."),
            None,
        ),
        LocalPlayback::Connecting => (
            pgettext(locale, "playback status", "Connecting"),
            gettext(locale, "Connecting to Spotify…"),
            None,
        ),
        LocalPlayback::WaitingForNetwork => (
            pgettext(locale, "playback status", "Waiting for network"),
            gettext(
                locale,
                "Waiting for network connectivity to resume playback.",
            ),
            None,
        ),
        LocalPlayback::Failed(message) => (
            pgettext(locale, "playback status", "Unavailable"),
            message.clone().into(),
            Some(gettext(locale, "Try again")),
        ),
        LocalPlayback::Unavailable => (
            pgettext(locale, "playback status", "Not set up"),
            gettext(
                locale,
                "Requires Spotify Premium and a one-time browser sign-in.",
            ),
            Some(gettext(locale, "Enable playback here")),
        ),
    };
    Section::new(
        gettext(locale, "Playback on this computer"),
        vec![
            Row::new(
                // Translators: {status} is a playback state such as Ready or Not set up.
                gettext(locale, "Status: {status}").replace("{status}", &status),
                detail,
                |app, ui| status_control(app, ui, action),
            )
            .when(built_in),
            Row::new(
                gettext(locale, "Device name"),
                gettext(locale, "How this computer appears in Spotify Connect."),
                |app, ui| {
                    let mut name = std::mem::take(&mut app.settings.device_name);
                    let edit = egui::TextEdit::singleline(&mut name).font(theme::regular(14.0));
                    let changed = text_field(app, ui, edit, 200.0).changed();
                    app.settings.device_name = name;
                    changed
                },
            )
            .restarts_player()
            .when(built_in),
            Row::switch(
                gettext(locale, "Autoplay"),
                gettext(locale, "Keep playing similar songs when your music ends."),
                |settings| &mut settings.autoplay,
            )
            .restarts_player()
            .when(built_in),
            Row::switch(
                gettext(locale, "Gapless playback"),
                gettext(locale, "Play tracks without silence between them."),
                |settings| &mut settings.gapless,
            )
            .restarts_player()
            .when(built_in),
            crossfade(app).when(built_in),
            Row::choice(
                gettext(locale, "Output buffer"),
                gettext(
                    locale,
                    "More buffering can prevent clicks on busy computers. Less buffering makes controls respond sooner.",
                ),
                [50, 100, 200].map(|ms: u32| (ms, format!("{ms} ms").into())).into(),
                app.settings.audio_buffer_ms,
                |app, ms| {
                    app.settings.audio_buffer_ms = ms;
                    true
                },
            )
            .restarts_player()
            .when(built_in && cfg!(windows)),
        ],
    )
}

/// How long songs fade into each other. Changes apply as they are made;
/// only an output that stops between songs has to be restarted first.
fn crossfade(app: &App) -> Row {
    let locale = app.locale;
    let mut choices = vec![(0, pgettext(locale, "crossfade", "Off"))];
    choices.extend([2, 4, 6, 8, 12].map(|seconds: u8| (seconds, format!("{seconds} s").into())));
    let row = Row::choice(
        gettext(locale, "Crossfade"),
        gettext(
            locale,
            "Fade each song into the next. Songs that follow each other on an album still play without a fade.",
        ),
        choices,
        app.settings.crossfade_seconds,
        |app, seconds| {
            app.settings.crossfade_seconds = seconds;
            app.mix.set_crossfade_seconds(seconds);
            true
        },
    );
    if app.settings.gapless {
        row
    } else {
        row.restarts_player()
    }
}

fn status_control(app: &mut App, ui: &mut Ui, action: Option<Text>) -> bool {
    let palette = app.palette;
    if let Some(label) = action {
        if theme::pill_button(ui, &palette, &label, true).clicked() {
            app.actions.push(Action::EnablePlayback);
        }
    } else if app.local_ready {
        let reconnect = gettext(app.locale, "Reconnect");
        if theme::soft_button(ui, &palette, Some(Icon::Refresh), &reconnect, false).clicked() {
            app.actions.push(Action::RestartEngine);
        }
    }
    false
}

fn local_files(app: &App) -> Row {
    let locale = app.locale;
    let choose = gettext(locale, "Choose folder");
    let remove = gettext(locale, "Remove");
    let open = gettext(locale, "Open folder");
    let has_folder = !app.settings.local_folders().is_empty();
    let labels = (choose.clone(), remove.clone(), open.clone());
    let measure = move |ui: &Ui| {
        // Pill buttons are a little wider than soft ones; the open button
        // carries an icon.
        let pill = |label: &str| theme::soft_button_width(ui, label) + 16.0;
        let (choose, remove, open) = &labels;
        let folder = pill(remove) + theme::soft_button_width(ui, open) + 34.0;
        pill(choose) + if has_folder { folder } else { 0.0 }
    };
    Row::sized(
        gettext(locale, "Folder on this computer"),
        local_files_detail(app),
        measure,
        move |app, ui| {
            let palette = app.palette;
            // Laid right to left, so the rightmost button goes first.
            ui.spacing_mut().item_spacing.x = 6.0;
            if has_folder {
                if theme::pill_button(ui, &palette, &remove, false).clicked() {
                    app.actions.push(Action::ForgetLocalFilesFolder);
                }
                if theme::soft_button(ui, &palette, Some(Icon::ExternalLink), &open, false)
                    .clicked()
                {
                    app.actions.push(Action::OpenLocalFilesFolder);
                }
            }
            if theme::pill_button(ui, &palette, &choose, false).clicked() {
                app.actions.push(Action::ChooseLocalFilesFolder);
            }
            false
        },
    )
}

/// What the local files row says: the folder and how many songs it holds,
/// or what a folder is for.
fn local_files_detail(app: &App) -> String {
    let locale = app.locale;
    let folders = app.settings.local_folders();
    if folders.is_empty() {
        return gettext(
            locale,
            "Play the local files your playlists list from a folder on this computer.",
        )
        .into_owned();
    };
    let folder = folders
        .iter()
        .map(|folder| folder.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    match &app.local_files {
        Some((_, uris)) => ngettext(
            locale,
            // Translators: {count} is a number of songs, {folder} a folder on this computer.
            "{count} song in {folder}",
            "{count} songs in {folder}",
            uris.len() as u32,
        )
        .replace("{count}", &uris.len().to_string())
        .replace("{folder}", &folder),
        // Translators: {folder} is a folder on this computer.
        None => gettext(locale, "Looking for songs in {folder}…").replace("{folder}", &folder),
    }
}
