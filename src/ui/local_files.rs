//! The local files page: every song in the chosen folders, by album, artist
//! or song, and the folders themselves.

use std::sync::Arc;

use egui::{Align2, CornerRadius, Sense, Ui, Vec2, pos2, vec2};

use crate::api::models::{ArtistRef, PlayableItem, Track};
use crate::app::{App, Target};
use crate::i18n::{Locale, gettext, ngettext};
use crate::local_library::{Group, Index};
use crate::model::{Action, Loadable, LocalView};
use crate::theme::{self, Icon};

use super::widgets;

const ROW_HEIGHT: f32 = 52.0;
const ART: f32 = 40.0;
/// The find field's width, and the least it shares the pills' line with.
const FIND_WIDTH: f32 = 280.0;
const FIND_MIN: f32 = 180.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(8.0);
    theme::text(
        ui,
        gettext(locale, "Local files"),
        theme::bold(28.0),
        palette.text,
    );
    ui.add_space(12.0);
    folders(app, ui);
    ui.add_space(12.0);

    if app.settings.local_folders().is_empty() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Disc,
            &gettext(locale, "No folders yet"),
            &gettext(
                locale,
                "Add a folder to browse and play the MP3, MP4 and FLAC files in it.",
            ),
        );
        return;
    }
    let index = match &app.local_index {
        Loadable::Loaded(index) => index.clone(),
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, None);
            return;
        }
        Loadable::Loading | Loadable::NotLoaded => {
            widgets::loading_row(ui, &palette, locale);
            return;
        }
    };
    if index.songs.is_empty() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Music,
            &gettext(locale, "No songs found"),
            &gettext(locale, "These folders hold no files Spotifast can play."),
        );
        return;
    }
    if !plays_here(app) {
        theme::paragraph(
            ui,
            gettext(
                locale,
                "Local files play only on this computer's built-in player.",
            ),
            theme::regular(13.0),
            palette.secondary,
        );
        ui.add_space(8.0);
    }

    let view = app.local_view.clone();
    match &view {
        LocalView::Album(artist, name) => {
            let group = index
                .albums
                .iter()
                .find(|album| album.artist == *artist && album.name == *name);
            detail(app, ui, &index, group, LocalView::Albums);
        }
        LocalView::Artist(name) => {
            let group = index.artists.iter().find(|artist| artist.name == *name);
            detail(app, ui, &index, group, LocalView::Artists);
        }
        LocalView::Albums | LocalView::Artists | LocalView::Songs => {
            browse(app, ui, &index, &view);
        }
    }
}

/// Whether playing a local file would reach the player that can.
fn plays_here(app: &App) -> bool {
    app.local_ready && matches!(app.target(), Target::Local)
}

/// The chosen folders and Add folder, one row that wraps.
fn folders(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let remove = gettext(locale, "Remove folder");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for folder in app.settings.local_folders() {
            if folder_pill(ui, &palette, &folder.display().to_string(), &remove) {
                app.actions.push(Action::RemoveLocalFolder(folder.clone()));
            }
        }
        let add = gettext(locale, "Add folder");
        if theme::soft_button(ui, &palette, Some(Icon::Plus), &add, false).clicked() {
            app.actions.push(Action::ChooseLocalFilesFolder);
        }
    });
}

/// A folder's path with the button that forgets it. Painted at one size, so
/// the row wraps between folders. True when the button is used.
fn folder_pill(ui: &mut Ui, palette: &theme::Palette, path: &str, remove: &str) -> bool {
    const TEXT_MAX: f32 = 320.0;
    const BUTTON: f32 = 28.0;
    let room = (ui.max_rect().width() - BUTTON - 16.0).clamp(0.0, TEXT_MAX);
    let galley = crate::bidi::layout(
        ui.painter(),
        path,
        theme::regular(13.0),
        palette.secondary,
        room,
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    let size = vec2(12.0 + galley.size().x + 4.0 + BUTTON + 2.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.on_hover_text(path);
    ui.painter()
        .rect_filled(rect, theme::BUTTON_RADIUS, palette.surface);
    ui.painter().galley(
        pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
        galley,
        palette.secondary,
    );
    let button = egui::Rect::from_center_size(
        pos2(rect.right() - 2.0 - BUTTON / 2.0, rect.center().y),
        Vec2::splat(BUTTON),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(button).layout(
        egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
    ));
    theme::icon_button(
        &mut child,
        Icon::X,
        14.0,
        palette.secondary,
        palette.text,
        remove,
    )
    .clicked()
}

/// The kind pills and the find field on one line, the field at its end. A
/// window without the room puts the field below.
fn pills_and_find(app: &mut App, ui: &mut Ui, options: &[(u8, &str)], current: u8) {
    let palette = app.palette;
    let locale = app.locale;
    let pills = |app: &mut App, ui: &mut Ui| {
        for (value, label) in options {
            if theme::chip(ui, label, *value == current).clicked() {
                app.actions.push(Action::ShowLocal(match value {
                    1 => LocalView::Artists,
                    2 => LocalView::Songs,
                    _ => LocalView::Albums,
                }));
            }
        }
    };
    let find = |app: &mut App, ui: &mut Ui| {
        let hint = gettext(locale, "Search local files");
        let id = ui.make_persistent_id("local-filter");
        let width = ui.available_width().min(FIND_WIDTH);
        widgets::search_field(
            ui,
            &palette,
            locale,
            id,
            &mut app.local_filter,
            &hint,
            width,
        );
    };
    // The pills' own width, so the line is chosen before anything is drawn.
    let pill_width: f32 = options
        .iter()
        .map(|(_, label)| {
            let text = ui.painter().layout_no_wrap(
                (*label).to_string(),
                theme::medium(13.0),
                palette.text,
            );
            text.size().x + 32.0
        })
        .sum();
    if ui.available_width() >= pill_width + FIND_MIN {
        // As tall as the find field from the start, so both centre on it.
        let size = vec2(ui.available_width(), 34.0);
        let row = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, row, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            pills(app, ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                find(app, ui);
            });
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            pills(app, ui);
        });
        ui.add_space(8.0);
        find(app, ui);
    }
}

fn browse(app: &mut App, ui: &mut Ui, index: &Arc<Index>, view: &LocalView) {
    let locale = app.locale;
    let labels = [
        (0u8, gettext(locale, "Albums")),
        (1, gettext(locale, "Artists")),
        (2, gettext(locale, "Songs")),
    ];
    let options: Vec<(u8, &str)> = labels.iter().map(|(v, l)| (*v, l.as_ref())).collect();
    let current = match view {
        LocalView::Artists => 1,
        LocalView::Songs => 2,
        _ => 0,
    };
    pills_and_find(app, ui, &options, current);
    ui.add_space(10.0);

    let query = app.local_filter.clone();
    let holds = |songs: &[usize]| {
        query.trim().is_empty() || songs.iter().any(|&song| index.matches(song, &query))
    };
    match view {
        LocalView::Songs => {
            let songs: Vec<usize> = (0..index.songs.len())
                .filter(|&song| holds(&[song]))
                .collect();
            song_rows(app, ui, index, &songs);
        }
        LocalView::Artists => {
            let shown: Vec<&Group> = index.artists.iter().filter(|g| holds(&g.songs)).collect();
            group_rows(app, ui, index, &shown, true);
        }
        _ => {
            let shown: Vec<&Group> = index.albums.iter().filter(|g| holds(&g.songs)).collect();
            group_rows(app, ui, index, &shown, false);
        }
    }
}

fn unknown(locale: Locale, name: &str, artist: bool) -> String {
    if !name.is_empty() {
        return name.to_string();
    }
    if artist {
        gettext(locale, "Unknown artist").into_owned()
    } else {
        gettext(locale, "Unknown album").into_owned()
    }
}

fn count_label(locale: Locale, count: usize) -> String {
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    ngettext(locale, "{count} song", "{count} songs", count).replace("{count}", &count.to_string())
}

struct Row<'a> {
    number: Option<usize>,
    image: Option<String>,
    fallback: Icon,
    title: &'a str,
    subtitle: &'a str,
    trailing: String,
    playing: bool,
}

fn draw_row(app: &mut App, ui: &mut Ui, id: egui::Id, row: Row<'_>) -> egui::Response {
    let palette = app.palette;
    let width = ui.available_width();
    let (_, rect) = ui.allocate_space(vec2(width, ROW_HEIGHT));
    let response = ui.interact(rect, id, Sense::click());
    let name = format!("{}, {}", row.title, row.subtitle);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone()));
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), palette.surface_hover);
    }
    let mut left = rect.left() + 8.0;
    if let Some(number) = row.number {
        ui.painter().text(
            pos2(left + 26.0, rect.center().y),
            Align2::RIGHT_CENTER,
            number,
            theme::regular(13.5),
            palette.secondary,
        );
        left += 38.0;
    }
    let art =
        egui::Rect::from_center_size(pos2(left + ART / 2.0, rect.center().y), Vec2::splat(ART));
    widgets::paint_cover(
        ui,
        &palette,
        row.image.as_deref(),
        art,
        4.0,
        row.fallback,
        Some(app.backend.art()),
    );
    let trailing =
        ui.painter()
            .layout_no_wrap(row.trailing, theme::regular(12.5), palette.secondary);
    let trailing_left = rect.right() - 10.0 - trailing.size().x;
    ui.painter().galley(
        pos2(trailing_left, rect.center().y - trailing.size().y / 2.0),
        trailing,
        palette.secondary,
    );
    let left = art.right() + 12.0;
    let width = (trailing_left - 12.0 - left).max(0.0);
    let color = if row.playing {
        palette.accent
    } else {
        palette.text
    };
    for (text, font, color, y) in [
        (row.title, theme::medium(14.0), color, rect.center().y - 9.0),
        (
            row.subtitle,
            theme::regular(12.5),
            palette.secondary,
            rect.center().y + 9.0,
        ),
    ] {
        let galley = crate::bidi::layout(
            ui.painter(),
            text,
            font,
            color,
            width,
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        ui.painter()
            .galley(pos2(left, y - galley.size().y / 2.0), galley, color);
    }
    response
}

fn group_rows(app: &mut App, ui: &mut Ui, index: &Arc<Index>, groups: &[&Group], artists: bool) {
    let locale = app.locale;
    widgets::virtual_rows(ui, groups.len(), ROW_HEIGHT, |ui, at| {
        let group = groups[at];
        let first = group.songs.first().and_then(|&song| index.songs.get(song));
        let image = first.and_then(|song| app.local_art(&song.uri));
        let title = unknown(locale, &group.name, artists);
        let subtitle = if artists {
            count_label(locale, group.songs.len())
        } else {
            let artist = unknown(locale, &group.artist, true);
            match group.year {
                Some(year) => format!("{artist} · {year}"),
                None => artist,
            }
        };
        let trailing = if artists {
            String::new()
        } else {
            count_label(locale, group.songs.len())
        };
        let id = ui.make_persistent_id(("local-group", artists, at));
        let response = draw_row(
            app,
            ui,
            id,
            Row {
                number: None,
                image,
                fallback: if artists { Icon::User } else { Icon::Disc },
                title: &title,
                subtitle: &subtitle,
                trailing,
                playing: false,
            },
        );
        if response.clicked() {
            app.actions.push(Action::ShowLocal(if artists {
                LocalView::Artist(group.name.clone())
            } else {
                LocalView::Album(group.artist.clone(), group.name.clone())
            }));
        }
    });
}

/// One album or one artist's songs, with a Play button and a way back.
fn detail(app: &mut App, ui: &mut Ui, index: &Arc<Index>, group: Option<&Group>, back: LocalView) {
    let palette = app.palette;
    let locale = app.locale;
    let back_label = match back {
        LocalView::Artists => gettext(locale, "Artists"),
        _ => gettext(locale, "Albums"),
    };
    if theme::soft_button(ui, &palette, Some(Icon::ChevronLeft), &back_label, false).clicked() {
        app.actions.push(Action::ShowLocal(back.clone()));
    }
    ui.add_space(10.0);
    let Some(group) = group else {
        return;
    };
    let is_artist = back == LocalView::Artists;
    theme::text(
        ui,
        unknown(locale, &group.name, is_artist),
        theme::bold(22.0),
        palette.text,
    );
    let seconds = index.duration(&group.songs).as_secs();
    let minutes = u32::try_from(seconds / 60).unwrap_or(u32::MAX);
    let length = ngettext(locale, "{count} minute", "{count} minutes", minutes)
        .replace("{count}", &minutes.to_string());
    theme::text(
        ui,
        format!("{} · {length}", count_label(locale, group.songs.len())),
        theme::regular(13.0),
        palette.secondary,
    );
    ui.add_space(10.0);
    let play = ui
        .add_enabled_ui(plays_here(app), |ui| {
            theme::filled_button(
                ui,
                Icon::PlayFilled,
                48.0,
                palette.accent,
                palette.accent_hover,
                palette.on_accent,
                &gettext(locale, "Play"),
            )
        })
        .inner;
    if play.clicked() {
        app.actions.push(Action::PlayUris {
            uris: uris(index, &group.songs),
            index: 0,
        });
    }
    ui.add_space(10.0);
    song_rows(app, ui, index, &group.songs);
}

fn uris(index: &Index, songs: &[usize]) -> Vec<String> {
    songs
        .iter()
        .filter_map(|&song| index.songs.get(song))
        .map(|song| song.uri.clone())
        .collect()
}

fn song_rows(app: &mut App, ui: &mut Ui, index: &Arc<Index>, songs: &[usize]) {
    let locale = app.locale;
    let playing = app.now_playing().map(|now| now.uri);
    widgets::virtual_rows(ui, songs.len(), ROW_HEIGHT, |ui, at| {
        let Some(song) = index.songs.get(songs[at]) else {
            return;
        };
        let image = app.local_art(&song.uri);
        let title = song.title.clone();
        let subtitle = format!(
            "{} · {}",
            unknown(locale, &song.artist, true),
            unknown(locale, &song.album, false)
        );
        let id = ui.make_persistent_id(("local-song", at, &song.uri));
        let response = draw_row(
            app,
            ui,
            id,
            Row {
                number: Some(at + 1),
                image,
                fallback: Icon::Music,
                title: &title,
                subtitle: &subtitle,
                trailing: crate::util::format_duration_ms(song.duration_ms),
                playing: playing.as_deref() == Some(song.uri.as_str()),
            },
        );
        if response.clicked() && plays_here(app) {
            app.actions.push(Action::PlayUris {
                uris: uris(index, songs),
                index: at as u32,
            });
        }
        let track = Track {
            uri: song.uri.clone(),
            name: song.title.clone(),
            duration_ms: song.duration_ms,
            artists: vec![ArtistRef {
                name: song.artist.clone(),
                ..ArtistRef::default()
            }],
            is_local: true,
            ..Track::default()
        };
        fastframe_ui::Menu::new()
            .id(ui.make_persistent_id(("local-menu", at)))
            .show_context(&response, |ui| {
                widgets::item_menu(ui, app, &PlayableItem::Track(track), None, None);
            });
    });
}
