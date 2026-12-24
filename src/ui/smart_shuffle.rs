//! The smart shuffle page: the mix in the order it plays, with every song
//! that was mixed in marked and removable.

use egui::{Align2, CornerRadius, Sense, Ui, Vec2, pos2, vec2};

use crate::api::models::{PlayableItem, Track};
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext};
use crate::model::{Action, Page};
use crate::smart_shuffle::{Entry, State};
use crate::theme::{self, Icon};

use super::collection::{Hero, HeroArt, hero, hero_actions_id, hero_images};
use super::widgets;

/// The page smart shuffle mixes for this context: a playlist or Liked Songs.
pub fn source_of(context_uri: &str) -> Option<Page> {
    if context_uri.ends_with(":collection") {
        return Some(Page::LikedSongs);
    }
    context_uri
        .strip_prefix("spotify:playlist:")
        .map(|id| Page::Playlist(id.to_string()))
}

const ROW_HEIGHT: f32 = theme::ROW_HEIGHT;
const ART: f32 = 44.0;
const PLAY_SIDE: f32 = 48.0;

pub fn page(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let Some(mix) = &app.smart else {
        ui.add_space(8.0);
        theme::text(
            ui,
            gettext(locale, "Smart shuffle"),
            theme::bold(28.0),
            palette.text,
        );
        ui.add_space(4.0);
        theme::paragraph(
            ui,
            gettext(
                locale,
                "Spreads out artists, keeps recently played songs for later, and mixes in songs from the list's station.",
            ),
            theme::regular(13.5),
            palette.secondary,
        );
        ui.add_space(12.0);
        widgets::empty_state(
            ui,
            &palette,
            Icon::Shuffle,
            &gettext(locale, "No mix yet"),
            &gettext(
                locale,
                "Choose Smart shuffle on a playlist or on Liked Songs.",
            ),
        );
        return;
    };
    let state = match &mix.state {
        State::Gathering => State::Gathering,
        State::Failed(error) => State::Failed(error.clone()),
        State::Ready(entries) => State::Ready(entries.clone()),
    };
    let without = mix.without_additions;
    let source = mix.source.clone();
    let note = match &state {
        State::Ready(entries) => Some(note(locale, entries, without)),
        _ => None,
    };
    header(app, ui, &source, note);
    actions(app, ui, matches!(state, State::Ready(_)));
    let entries = match state {
        State::Gathering => {
            widgets::loading_row(ui, &palette, locale);
            return;
        }
        State::Failed(error) => {
            widgets::error_row(ui, app, &error, None);
            if theme::soft_button(ui, &palette, None, &gettext(locale, "Try again"), false)
                .clicked()
            {
                app.actions.push(Action::SmartShuffleAgain);
            }
            return;
        }
        State::Ready(entries) => entries,
    };
    let removable = app.smart_can_remove();
    widgets::virtual_rows(ui, entries.len(), ROW_HEIGHT, |ui, index| {
        row(app, ui, index, &entries[index], removable);
    });
}

/// How many songs the station added, or why it added none.
fn note(locale: Locale, entries: &[Entry], without: bool) -> String {
    if without {
        return gettext(
            locale,
            "No station songs could be added. They come from playback on this computer.",
        )
        .into_owned();
    }
    let added = entries.iter().filter(|entry| entry.added).count() as u32;
    ngettext(
        locale,
        "{count} song added from this list's station",
        "{count} songs added from this list's station",
        added,
    )
    .replace("{count}", &added.to_string())
}

/// The band a song list has, with the mixed list's cover and name.
fn header(app: &mut App, ui: &mut Ui, source: &Page, note: Option<String>) {
    let name = app.smart_source_name();
    let playlist = match source {
        Page::Playlist(id) => app
            .playlist_pages
            .get(id)
            .and_then(|page| page.playlist.get())
            .map(|playlist| playlist.images.clone()),
        _ => None,
    };
    let art = HeroArt::of(app);
    let images = playlist.as_deref().map_or_else(Default::default, |images| {
        hero_images(images, None, false, art)
    });
    hero(
        app,
        ui,
        Hero {
            images,
            liked: matches!(source, Page::LikedSongs),
            kind: gettext(app.locale, "Smart shuffle"),
            title: &name,
            description: None,
            byline: note.map(|note| (note, None)).into_iter().collect(),
            byline_tooltip: None,
            avatar: None,
            round: false,
            spare: Vec::new(),
        },
    );
}

/// Play and Shuffle again, beside the header where it left room.
fn actions(app: &mut App, ui: &mut Ui, ready: bool) {
    let beside = ui.data_mut(|data| {
        let rect = data.get_temp::<egui::Rect>(hero_actions_id());
        data.remove::<egui::Rect>(hero_actions_id());
        rect
    });
    if !ready {
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    let again = gettext(locale, "Shuffle again");
    // Beside the header where it left room, as an icon where that room is
    // narrow, and under it where it left none.
    let named = beside
        .is_none_or(|rect| rect.width() >= theme::soft_button_width(ui, &again) + PLAY_SIDE + 16.0);
    let buttons = |app: &mut App, ui: &mut Ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if theme::filled_button(
            ui,
            Icon::PlayFilled,
            PLAY_SIDE,
            palette.accent,
            palette.accent_hover,
            palette.on_accent,
            &gettext(locale, "Play"),
        )
        .clicked()
        {
            app.actions.push(Action::SmartShufflePlay(0));
        }
        let shuffle = if named {
            theme::soft_button(ui, &palette, Some(Icon::Shuffle), &again, false)
        } else {
            theme::icon_button(
                ui,
                Icon::Shuffle,
                26.0,
                palette.secondary,
                palette.text,
                &again,
            )
        };
        if shuffle.clicked() {
            app.actions.push(Action::SmartShuffleAgain);
        }
    };
    match beside {
        Some(rect) => {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            buttons(app, &mut child);
        }
        None => {
            ui.horizontal(|ui| buttons(app, ui));
            ui.add_space(8.0);
        }
    }
}

fn row(app: &mut App, ui: &mut Ui, index: usize, entry: &Entry, removable: bool) {
    let palette = app.palette;
    let locale = app.locale;
    let track: &Track = &entry.track;
    let width = ui.available_width();
    let (_, rect) = ui.allocate_space(vec2(width, ROW_HEIGHT));
    let id = ui.make_persistent_id(("smart-row", index, &track.uri));
    let response = ui.interact(rect, id, Sense::click());
    let artists = track
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let playing = app
        .now_playing()
        .is_some_and(|now| now.uri == entry.track.uri);
    let name = format!("{}. {}, {artists}", index + 1, track.name);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone()));
    // The playing row is filled, as in the song lists.
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, theme::BUTTON_RADIUS, palette.surface_hover);
    } else if playing {
        ui.painter()
            .rect_filled(rect, theme::BUTTON_RADIUS, palette.surface);
    }
    let title_color = if playing {
        palette.accent
    } else {
        palette.text
    };
    ui.painter().text(
        pos2(rect.left() + 34.0, rect.center().y),
        Align2::RIGHT_CENTER,
        index + 1,
        theme::regular(13.5),
        palette.secondary,
    );
    let art = egui::Rect::from_center_size(
        pos2(rect.left() + 46.0 + ART / 2.0, rect.center().y),
        Vec2::splat(ART),
    );
    let image = track
        .album
        .as_ref()
        .and_then(|album| crate::api::models::pick_image(&album.images, 64));
    widgets::paint_cover(ui, &palette, image, art, 6.0, Icon::Music, None);

    let length = ui.painter().layout_no_wrap(
        crate::util::format_duration_ms(track.duration_ms),
        theme::regular(12.5),
        palette.secondary,
    );
    let mut right = rect.right() - 10.0 - length.size().x;
    ui.painter().galley(
        pos2(right, rect.center().y - length.size().y / 2.0),
        length,
        palette.secondary,
    );
    right -= 16.0;
    // Room for the remove button on every row, so the lengths line up.
    if !entry.added {
        right -= 36.0;
    }
    if entry.added {
        let remove =
            egui::Rect::from_center_size(pos2(right - 14.0, rect.center().y), Vec2::splat(28.0));
        if removable {
            let button = ui
                .new_child(egui::UiBuilder::new().max_rect(remove))
                .scope(|ui| {
                    theme::icon_button(
                        ui,
                        Icon::X,
                        16.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "Remove from this mix"),
                    )
                })
                .inner;
            if button.clicked() {
                app.actions
                    .push(Action::SmartShuffleRemove(track.uri.clone()));
            }
        }
        right = remove.left() - 8.0;
        let badge = ui.painter().layout_no_wrap(
            gettext(locale, "Added").into_owned(),
            theme::medium(11.5),
            palette.accent,
        );
        let size = badge.size() + vec2(12.0, 6.0);
        let badge_rect =
            egui::Rect::from_min_size(pos2(right - size.x, rect.center().y - size.y / 2.0), size);
        ui.painter()
            .rect_filled(badge_rect, CornerRadius::same(4), palette.surface_active);
        ui.painter()
            .galley(badge_rect.min + vec2(6.0, 3.0), badge, palette.accent);
        right = badge_rect.left() - 8.0;
    }

    let left = art.right() + 12.0;
    let width = (right - left).max(0.0);
    let line = |text: &str, font, color, y: f32| {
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
    line(
        &track.name,
        theme::medium(14.0),
        title_color,
        rect.center().y - 9.0,
    );
    line(
        &artists,
        theme::regular(12.5),
        palette.secondary,
        rect.center().y + 9.0,
    );

    if response.clicked() {
        app.actions.push(Action::SmartShufflePlay(index));
    }
    fastframe_ui::Menu::new()
        .id(ui.make_persistent_id(("smart-menu", index)))
        .show_context(&response, |ui| {
            if entry.added
                && removable
                && widgets::menu_item(
                    ui,
                    &palette,
                    Some(Icon::X),
                    &gettext(locale, "Remove from this mix"),
                )
            {
                app.actions
                    .push(Action::SmartShuffleRemove(track.uri.clone()));
            }
            widgets::item_menu(ui, app, &PlayableItem::Track(track.clone()), None, None);
        });
}

impl App {
    /// The name of the list the mix shuffles.
    fn smart_source_name(&self) -> String {
        match self.smart.as_ref().map(|mix| &mix.source) {
            Some(Page::Playlist(id)) => self
                .playlist_pages
                .get(id)
                .and_then(|page| page.playlist.get())
                .map(|playlist| playlist.name.clone())
                .unwrap_or_else(|| gettext(self.locale, "Playlist").into_owned()),
            _ => gettext(self.locale, "Liked Songs").into_owned(),
        }
    }
}
