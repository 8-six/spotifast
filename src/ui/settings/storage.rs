//! What Spotifast keeps on the disk, and how to clear it.

use super::{Row, Section, Text};
use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, Dialog, Page};
use crate::storage::Size;
use crate::theme::{self, Icon};

pub(super) fn sections(app: &App) -> Vec<Section> {
    let locale = app.locale;
    let built_in = !app.settings.soloist_enabled;
    let [art, audio, history] = app.storage_usage.sizes;
    let audio_cache = gettext(locale, "Audio cache");
    let stored_in = |folder: std::path::PathBuf| {
        // Translators: {folder} is the path of a cache folder.
        gettext(locale, "Stored in {folder}").replace("{folder}", &folder.display().to_string())
    };
    let clear_audio = if app.clearing_audio_cache {
        gettext(locale, "Clearing…")
    } else {
        gettext(locale, "Clear audio")
    };
    let downloads = downloads(app);
    vec![
        downloads,
        Section::new(
            audio_cache.clone(),
            vec![
                Row::switch(
                    audio_cache.clone(),
                    gettext(locale, "Save downloaded audio for later playback."),
                    |settings| &mut settings.audio_cache,
                )
                .when(built_in),
                Row::choice(
                    gettext(locale, "Space limit"),
                    gettext(
                        locale,
                        "When the cache is full, the songs you played longest ago make room.",
                    ),
                    vec![
                        (512, "512 MB".into()),
                        (1024, "1 GB".into()),
                        (4096, "4 GB".into()),
                    ],
                    app.settings.audio_cache_mb,
                    |app, mb| {
                        app.settings.audio_cache_mb = mb;
                        true
                    },
                )
                .when(built_in && app.settings.audio_cache),
                clear_row(
                    sized(locale, audio_cache, audio),
                    stored_in(app.dirs.audio_cache_dir()),
                    clear_audio,
                    !app.clearing_audio_cache,
                    Action::ClearAudioCache,
                )
                .when(built_in),
            ],
        ),
        Section::new(
            gettext(locale, "Artwork and history"),
            vec![
                clear_row(
                    sized(locale, gettext(locale, "Artwork cache"), art),
                    stored_in(app.dirs.art_cache_dir()),
                    gettext(locale, "Clear artwork"),
                    true,
                    Action::ClearArtCache,
                ),
                clear_row(
                    sized(locale, gettext(locale, "Play history"), history),
                    gettext(
                        locale,
                        // Translators: {file} is the path of the play history file.
                        "Tracks played here are stored in {file}, with your listening statistics beside it. Neither is uploaded.",
                    )
                    .replace("{file}", &app.dirs.history_file().display().to_string()),
                    gettext(locale, "Clear history"),
                    true,
                    Action::ClearPlayHistory,
                ),
                Row::note(
                    gettext(locale, "Sign-in"),
                    gettext(
                        locale,
                        "Sign-ins are saved in the system credential store when available.",
                    ),
                ),
            ],
        ),
    ]
}

/// What downloads take, and how much they may.
fn downloads(app: &App) -> Section {
    let locale = app.locale;
    let available = app.can_download();
    let used = app.backend.downloads().read(|library| library.bytes());
    let title = gettext(locale, "Downloads");
    let gigabytes = |gb: u64| -> Text { format!("{gb} GB").into() };
    Section::new(
        title.clone(),
        vec![
            clear_row(
                sized(locale, title, Size::Bytes(used)),
                gettext(
                    locale,
                    "Downloaded songs play from this computer but need a connection to play.",
                )
                .into_owned(),
                gettext(locale, "Remove all"),
                used > 0,
                Action::ShowDialog(Dialog::ConfirmRemoveDownloads),
            )
            .when(available),
            Row::choice(
                gettext(locale, "Download quality"),
                gettext(
                    locale,
                    "A downloaded song plays at this quality, whatever you stream at.",
                ),
                vec![
                    (0, gettext(locale, "Same as streaming")),
                    (96, gettext(locale, "Normal · 96 kbps")),
                    (160, gettext(locale, "High · 160 kbps")),
                    (320, gettext(locale, "Very high · 320 kbps")),
                ],
                app.settings.download_quality,
                |app, kbps| {
                    app.settings.download_quality = kbps;
                    true
                },
            )
            .when(available),
            Row::choice(
                gettext(locale, "Download space limit"),
                gettext(locale, "Downloads stop when this much space is used."),
                vec![
                    (0, gettext(locale, "No limit")),
                    (1024, gigabytes(1)),
                    (4096, gigabytes(4)),
                    (16384, gigabytes(16)),
                    (65536, gigabytes(64)),
                ],
                app.settings.download_limit_mb,
                |app, mb| {
                    app.settings.download_limit_mb = mb;
                    true
                },
            )
            .when(available),
            Row::new(
                gettext(locale, "Downloaded music and podcasts"),
                gettext(locale, "See progress, problems and sizes."),
                |app, ui| {
                    let palette = app.palette;
                    let label = gettext(app.locale, "Open Downloads");
                    if theme::soft_button(ui, &palette, Some(Icon::Download), &label, false)
                        .clicked()
                    {
                        app.actions.push(Action::Open(Page::Downloads));
                    }
                    false
                },
            )
            .when(available),
        ],
    )
}

/// A title with the space its files take.
fn sized(locale: Locale, title: Text, size: Size) -> Text {
    let size = match size {
        Size::Checking => gettext(locale, "Checking…").into_owned(),
        Size::Bytes(bytes) => crate::storage::format_bytes(bytes),
        Size::Unavailable => gettext(locale, "Unavailable").into_owned(),
    };
    format!("{title} · {size}").into()
}

/// A row with the button that empties what it describes.
fn clear_row(title: Text, description: String, label: Text, ready: bool, action: Action) -> Row {
    Row::new(title, description, move |app, ui| {
        let palette = app.palette;
        let button = ui.add_enabled_ui(ready, |ui| {
            theme::soft_button(ui, &palette, Some(Icon::Trash), &label, false)
        });
        if button.inner.clicked() {
            app.actions.push(action);
        }
        false
    })
}
