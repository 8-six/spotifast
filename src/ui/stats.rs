//! Listening statistics: what was played on this computer, by period. All of
//! it comes from [`crate::stats`], so the page needs no network.

use std::sync::Arc;

use egui::{Align2, Sense, Ui, Vec2, pos2, vec2};

use crate::api::models::{Album, Image, PlayableItem, Track};
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext};
use crate::model::{Action, Page, RowContext};
use crate::stats::{Period, Song, Summary};
use crate::theme::{self, Icon};

use super::skeleton;
use super::widgets;

/// Rows of artists and of albums shown; the songs list shows all it has.
const SHORT_LIST: usize = 10;
const ROW_HEIGHT: f32 = theme::ROW_HEIGHT;
const ART: f32 = 44.0;
/// Below this width artists and albums stack instead of sitting side by side.
const TWO_COLUMNS: f32 = 640.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(8.0);
    theme::text(
        ui,
        gettext(locale, "Your listening"),
        theme::bold(28.0),
        palette.text,
    );
    ui.add_space(4.0);
    theme::paragraph(
        ui,
        gettext(
            locale,
            "Counted from what was played on this computer. It is never uploaded.",
        ),
        theme::regular(13.5),
        palette.secondary,
    );
    ui.add_space(16.0);

    let labels: Vec<_> = Period::ALL
        .iter()
        .map(|period| (*period, period_label(locale, *period)))
        .collect();
    let options: Vec<_> = labels
        .iter()
        .map(|(period, label)| (*period, label.as_ref()))
        .collect();
    if let Some(period) = widgets::wrapped_chips(ui, &palette, &options, app.stats_period) {
        app.actions.push(Action::SetStatsPeriod(period));
    }
    ui.add_space(14.0);

    let now = jiff::Timestamp::now().as_second();
    let (summary, coming) = app.stats_ranking(now);
    if coming {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
    let Some(summary) = summary else {
        placeholder(ui, &palette, locale);
        return;
    };
    if summary.plays == 0 {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Music,
            &gettext(locale, "Nothing to show yet"),
            &gettext(
                locale,
                "Songs you play on this computer appear here after about thirty seconds.",
            ),
        );
        return;
    }
    totals(ui, &palette, locale, &summary);
    ui.add_space(24.0);

    if ui.available_width() >= TWO_COLUMNS {
        ui.columns(2, |columns| {
            artists(app, &mut columns[0], &summary);
            albums(app, &mut columns[1], &summary);
        });
    } else {
        artists(app, ui, &summary);
        ui.add_space(20.0);
        albums(app, ui, &summary);
    }
    ui.add_space(24.0);
    songs(app, ui, &summary);
    ui.add_space(24.0);
    clearing(app, ui);
    ui.add_space(16.0);
}

/// The totals and the two rankings, in placeholders where they will stand.
fn placeholder(ui: &mut Ui, palette: &theme::Palette, locale: Locale) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = f32::from(theme::PANEL_GAP);
        for _ in 0..2 {
            skeleton::tile(ui, palette, locale, vec2(160.0, 64.0));
        }
    });
    ui.add_space(24.0);
    let ranking = |ui: &mut Ui| {
        skeleton::heading(ui, palette, locale);
        ui.add_space(4.0);
        skeleton::compact_rows(ui, palette, locale, 6);
    };
    if ui.available_width() >= TWO_COLUMNS {
        ui.columns(2, |columns| {
            ranking(&mut columns[0]);
            ranking(&mut columns[1]);
        });
    } else {
        ranking(ui);
    }
}

/// The button that deletes the statistics, asking once before it does.
fn clearing(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.horizontal_wrapped(|ui| {
        if app.stats_clear_armed {
            theme::text(
                ui,
                gettext(
                    locale,
                    "Delete all listening statistics? This cannot be undone.",
                ),
                theme::regular(13.0),
                palette.secondary,
            );
            if theme::soft_button(ui, &palette, None, &gettext(locale, "Delete"), false).clicked() {
                app.actions.push(Action::ClearStats(true));
            }
            if theme::soft_button(ui, &palette, None, &gettext(locale, "Cancel"), false).clicked() {
                app.actions.push(Action::ClearStats(false));
            }
        } else if theme::soft_button(
            ui,
            &palette,
            Some(Icon::Trash),
            &gettext(locale, "Clear statistics"),
            false,
        )
        .clicked()
        {
            app.actions.push(Action::ClearStats(false));
        }
    });
}

pub fn period_label(locale: Locale, period: Period) -> std::borrow::Cow<'static, str> {
    match period {
        Period::Week => gettext(locale, "Last 7 days"),
        Period::Month => gettext(locale, "Last 4 weeks"),
        Period::HalfYear => gettext(locale, "Last 6 months"),
        Period::Year => gettext(locale, "Last 12 months"),
        Period::AllTime => gettext(locale, "All time"),
    }
}

fn plays_label(locale: Locale, plays: u32) -> String {
    ngettext(locale, "{count} play", "{count} plays", plays).replace("{count}", &plays.to_string())
}

/// How much was played and for how long, a tile each.
fn totals(ui: &mut Ui, palette: &theme::Palette, locale: Locale, summary: &Summary) {
    let minutes = u32::try_from(summary.listened_ms / 60_000).unwrap_or(u32::MAX);
    let time = ngettext(locale, "{count} minute", "{count} minutes", minutes)
        .replace("{count}", &minutes.to_string());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(f32::from(theme::PANEL_GAP));
        for figure in [plays_label(locale, summary.plays), time] {
            let galley =
                ui.painter()
                    .layout_no_wrap(figure.clone(), theme::bold(22.0), palette.text);
            let size = vec2((galley.size().x + 36.0).max(160.0), 64.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Label, true, figure.as_str())
            });
            ui.painter()
                .rect_filled(rect, theme::PANEL_RADIUS, palette.surface);
            ui.painter().galley(
                pos2(rect.left() + 18.0, rect.center().y - galley.size().y / 2.0),
                galley,
                palette.text,
            );
        }
    });
}

/// A ranked row: position, picture, two lines and the number of plays.
struct Row<'a> {
    rank: usize,
    image: Option<&'a str>,
    fallback: Icon,
    round: bool,
    title: &'a str,
    subtitle: Option<&'a str>,
    plays: u32,
    clickable: bool,
}

fn ranked_row(app: &mut App, ui: &mut Ui, id: egui::Id, row: Row<'_>) -> egui::Response {
    let palette = app.palette;
    let locale = app.locale;
    let width = ui.available_width();
    let (_, rect) = ui.allocate_space(vec2(width, ROW_HEIGHT));
    let sense = if row.clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let name = format!("{}. {}", row.rank, row.title);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, row.clickable, name.clone()));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    if row.clickable && (response.hovered() || response.has_focus()) {
        ui.painter()
            .rect_filled(rect, theme::BUTTON_RADIUS, palette.surface_hover);
    }
    ui.painter().text(
        pos2(rect.left() + 26.0, rect.center().y),
        Align2::RIGHT_CENTER,
        row.rank,
        theme::regular(13.5),
        palette.secondary,
    );
    let art = egui::Rect::from_center_size(
        pos2(rect.left() + 38.0 + ART / 2.0, rect.center().y),
        Vec2::splat(ART),
    );
    let radius = if row.round { ART / 2.0 } else { 6.0 };
    widgets::paint_cover(ui, &palette, row.image, art, radius, row.fallback, None);

    let count = ui.painter().layout_no_wrap(
        plays_label(locale, row.plays),
        theme::regular(12.5),
        palette.secondary,
    );
    let count_left = rect.right() - 10.0 - count.size().x;
    ui.painter().galley(
        pos2(count_left, rect.center().y - count.size().y / 2.0),
        count,
        palette.secondary,
    );

    let left = art.right() + 12.0;
    let width = (count_left - 12.0 - left).max(0.0);
    let line = |ui: &Ui, text: &str, font, color, y: f32| {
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
    };
    match row.subtitle {
        Some(subtitle) => {
            line(
                ui,
                row.title,
                theme::medium(14.0),
                palette.text,
                rect.center().y - 9.0,
            );
            line(
                ui,
                subtitle,
                theme::regular(12.5),
                palette.secondary,
                rect.center().y + 9.0,
            );
        }
        None => line(
            ui,
            row.title,
            theme::medium(14.0),
            palette.text,
            rect.center().y,
        ),
    }
    response
}

fn artists(app: &mut App, ui: &mut Ui, summary: &Summary) {
    let palette = app.palette;
    theme::section_title(ui, &palette, &gettext(app.locale, "Top artists"));
    for (index, row) in summary.artists.iter().take(SHORT_LIST).enumerate() {
        let image = row.item.id.as_deref().and_then(|id| picture_of(app, id));
        let response = ranked_row(
            app,
            ui,
            ui.make_persistent_id(("stats-artist", index)),
            Row {
                rank: index + 1,
                image: image.as_deref(),
                fallback: Icon::User,
                round: true,
                title: &row.item.name,
                subtitle: None,
                plays: row.plays,
                clickable: row.item.id.is_some(),
            },
        );
        if response.clicked()
            && let Some(id) = &row.item.id
        {
            app.actions.push(Action::Open(Page::Artist(id.clone())));
        }
    }
}

/// An artist's picture, when the library or Home already has it. No request
/// is made for one.
fn picture_of(app: &App, id: &str) -> Option<String> {
    app.library
        .artists
        .items
        .iter()
        .chain(app.home.top_artists.get().into_iter().flatten())
        .find(|artist| artist.id == id)
        .and_then(|artist| crate::api::models::pick_image(&artist.images, 64))
        .map(str::to_string)
}

fn albums(app: &mut App, ui: &mut Ui, summary: &Summary) {
    let palette = app.palette;
    theme::section_title(ui, &palette, &gettext(app.locale, "Top albums"));
    for (index, row) in summary.albums.iter().take(SHORT_LIST).enumerate() {
        let response = ranked_row(
            app,
            ui,
            ui.make_persistent_id(("stats-album", index)),
            Row {
                rank: index + 1,
                image: row.item.image.as_deref(),
                fallback: Icon::Music,
                round: false,
                title: &row.item.name,
                subtitle: Some(&row.item.artists),
                plays: row.plays,
                clickable: row.item.id.is_some(),
            },
        );
        if response.clicked()
            && let Some(id) = &row.item.id
        {
            app.actions.push(Action::Open(Page::Album(id.clone())));
        }
    }
}

fn track_of(song: &Song) -> Track {
    Track {
        id: song.id.clone(),
        name: song.name.clone(),
        uri: song.uri.clone(),
        duration_ms: song.duration_ms,
        artists: song.artists.clone(),
        album: Some(Album {
            id: song.album_id.clone().unwrap_or_default(),
            name: song.album.clone(),
            images: song
                .image
                .iter()
                .map(|url| Image {
                    url: url.clone(),
                    width: None,
                    height: None,
                })
                .collect(),
            ..Album::default()
        }),
        ..Track::default()
    }
}

fn songs(app: &mut App, ui: &mut Ui, summary: &Summary) {
    let palette = app.palette;
    let locale = app.locale;
    theme::section_title(ui, &palette, &gettext(locale, "Top songs"));
    let uris: Arc<[String]> = summary
        .songs
        .iter()
        .map(|row| row.item.uri.clone())
        .collect::<Vec<_>>()
        .into();
    for (index, row) in summary.songs.iter().enumerate() {
        let artists = row
            .item
            .artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let response = ranked_row(
            app,
            ui,
            ui.make_persistent_id(("stats-song", index)),
            Row {
                rank: index + 1,
                image: row.item.image.as_deref(),
                fallback: Icon::Music,
                round: false,
                title: &row.item.name,
                subtitle: Some(&artists),
                plays: row.plays,
                clickable: true,
            },
        );
        if response.clicked() {
            app.actions.push(Action::PlayUris {
                uris: uris.to_vec(),
                index: index as u32,
            });
        }
        let context = RowContext::Uris(Arc::clone(&uris));
        fastframe_ui::Menu::new()
            .id(ui.make_persistent_id(("stats-song-menu", index)))
            .show_context(&response, |ui| {
                widgets::item_menu(
                    ui,
                    app,
                    &PlayableItem::Track(track_of(&row.item)),
                    Some(&context),
                    Some(index),
                );
            });
    }
}
