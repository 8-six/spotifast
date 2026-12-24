//! The Now Playing view: the playing cover lifted out of the player bar to
//! fill the window above it, with the words, what comes next and the artist
//! beside it. The player bar stays, so the transport and the seek bar are in
//! one place only.

use egui::{Color32, CornerRadius, Frame, Margin, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};

use crate::api::models::{ArtistRef, pick_image};
use crate::app::{App, NowPlaying};
use crate::i18n::{gettext, ngettext};
use crate::model::{Action, Loadable, Page};
use crate::theme::{self, Icon, Palette};
use crate::util;

use super::widgets;

/// From this width the cover stands beside the cards rather than above them.
const SIDE_BY_SIDE: f32 = 900.0;
const HEADER: f32 = 56.0;
/// The room under the large cover for the title, the artists and the heart.
const WORDS: f32 = 76.0;
const GAP: f32 = 32.0;
const CARD_GAP: f32 = 12.0;
/// The widest the stacked cards grow.
const STACK_WIDTH: f32 = 560.0;
/// How far the soft edge above the player bar reaches.
const EDGE: f32 = 24.0;

/// Where the player bar drew its cover last, so the large one can leave from
/// there and return to it.
pub(crate) fn bar_cover_id() -> egui::Id {
    egui::Id::unique("now-playing-bar-cover")
}

fn progress_id() -> egui::Id {
    egui::Id::unique("now-playing-progress")
}

/// How far the view was open this frame, for the player bar to hand over.
pub(crate) fn shown_progress(ctx: &egui::Context) -> f32 {
    ctx.data(|data| data.get_temp(progress_id())).unwrap_or(0.0)
}

/// What was open when the view was asked for, and what it has asked Spotify
/// about since.
#[derive(Clone)]
struct Session {
    shown: Shown,
    asked: Option<String>,
}

/// What was on screen underneath. A change to any of it, by a shortcut or a
/// link, is a wish to see it.
#[derive(Clone, PartialEq)]
struct Shown {
    page: String,
    panels: [bool; 3],
}

impl Session {
    fn over(app: &App) -> Self {
        Self {
            shown: shown(app),
            asked: None,
        }
    }
}

fn shown(app: &App) -> Shown {
    Shown {
        page: app.page().encode(),
        panels: [
            app.show_queue_panel,
            app.show_lyrics_panel,
            app.show_friends_panel,
        ],
    }
}

fn session_id() -> egui::Id {
    egui::Id::unique("now-playing-session")
}

/// Opens the view, or closes it if it is open.
pub(crate) fn toggle(app: &mut App, ctx: &egui::Context) {
    app.now_playing_open = !app.now_playing_open;
    if app.now_playing_open {
        ctx.data_mut(|data| data.insert_temp(session_id(), Session::over(app)));
    }
}

/// How far the view is open this frame, from 0 (gone) to 1 (covering the
/// window). It closes by itself on Esc, on going to another page or panel,
/// when nothing plays and for full-screen lyrics.
pub(crate) fn progress(app: &mut App, ctx: &egui::Context) -> f32 {
    if app.now_playing_open {
        let under = shown(app);
        let moved = ctx.data_mut(|data| {
            let session = data.get_temp_mut_or_insert_with(session_id(), || Session::over(app));
            session.shown != under
        });
        let escape = app.dialog.is_none()
            && !app.show_devices
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if moved || escape || app.lyrics_fullscreen.is_some() || app.now_playing().is_none() {
            app.now_playing_open = false;
        }
    }
    let progress = crate::motion::transition(
        ctx,
        egui::Id::unique("now-playing-open"),
        app.now_playing_open,
        crate::motion::EMPHASIS,
        crate::motion::STANDARD,
    );
    ctx.data_mut(|data| data.insert_temp(progress_id(), progress));
    progress
}

/// Draws the view over `region`, `progress` of the way open.
pub(crate) fn show(app: &mut App, ui: &mut Ui, region: Rect, progress: f32) {
    let Some(now) = app.now_playing() else {
        return;
    };
    ask(app, ui.ctx(), &now);
    let palette = app.palette;
    // The cover leaves the player bar on a spring; the rest fades in behind
    // it, the cards a beat after the wash.
    let travel = crate::motion::spring(
        ui.ctx(),
        egui::Id::unique("now-playing-travel"),
        f32::from(u8::from(app.now_playing_open)),
        crate::motion::SPRING_HERO,
        0.005,
    );
    let content = ((progress - 0.3) / 0.7).clamp(0.0, 1.0);

    let mut view = ui.new_child(UiBuilder::new().max_rect(region).id_salt("now-playing"));
    view.set_clip_rect(region);
    // Nothing under the view takes the pointer while it is up.
    view.interact(
        region,
        egui::Id::unique("now-playing-backdrop"),
        Sense::click_and_drag(),
    );
    wash(app, &view, region, progress, &now);

    let inner = region.shrink2(vec2(24.0_f32.min(region.width() / 20.0), 0.0));
    let header = Rect::from_min_size(inner.min, vec2(inner.width(), HEADER));
    let body = Rect::from_min_max(pos2(inner.left(), header.bottom()), inner.max);
    view.scope_builder(UiBuilder::new().max_rect(header), |ui| {
        ui.multiply_opacity(content);
        ui.horizontal_centered(|ui| {
            if theme::icon_button(
                ui,
                Icon::ChevronDown,
                22.0,
                palette.text,
                palette.text,
                &gettext(app.locale, "Close Now Playing"),
            )
            .clicked()
            {
                app.now_playing_open = false;
            }
            ui.add_space(8.0);
            theme::text(
                ui,
                gettext(app.locale, "Now playing"),
                theme::semibold(14.0),
                palette.text,
            );
        });
    });

    let wide = region.width() >= SIDE_BY_SIDE;
    let destination = if wide {
        let column = (body.width() * 0.45).clamp(320.0, 560.0);
        let side = column.min(body.height() - WORDS - 24.0).max(160.0).floor();
        let top = body.top() + ((body.height() - side - WORDS) / 2.0).max(0.0);
        let cover = Rect::from_min_size(
            pos2(body.left() + (column - side) / 2.0, top),
            Vec2::splat(side),
        );
        let words = Rect::from_min_size(
            pos2(cover.left(), cover.bottom() + 16.0),
            vec2(side, WORDS - 16.0),
        );
        view.scope_builder(UiBuilder::new().max_rect(words), |ui| {
            ui.multiply_opacity(content);
            title_block(app, ui, &now);
        });
        // Level with the cover's top.
        let cards = Rect::from_min_max(pos2(body.left() + column + GAP, cover.top()), body.max);
        view.scope_builder(UiBuilder::new().max_rect(cards), |ui| {
            ui.multiply_opacity(content);
            ui.add_space(crate::motion::RISE * (1.0 - content));
            scroll(ui, "now-playing-cards", |ui| cards_column(app, ui, &now));
        });
        cover
    } else {
        let side = (body.height() * 0.6)
            .clamp(160.0, 420.0)
            .min(body.width())
            .floor();
        let mut destination = Rect::from_min_size(
            pos2(body.center().x - side / 2.0, body.top()),
            Vec2::splat(side),
        );
        view.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            scroll(ui, "now-playing-stack", |ui| {
                let (slot, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::hover());
                destination = Rect::from_center_size(slot.center(), Vec2::splat(side));
                if progress >= 1.0 {
                    large_cover(app, ui, &now, destination);
                }
                ui.multiply_opacity(content);
                ui.add_space(16.0);
                // The words keep the cover's width, the cards one of their
                // own, both on the cover's centre line.
                centred(ui, side, |ui| title_block(app, ui, &now));
                ui.add_space(16.0);
                centred(ui, STACK_WIDTH, |ui| cards_column(app, ui, &now));
            });
        });
        destination
    };

    // What scrolls under the player bar fades out rather than being cut.
    let edge = Rect::from_min_max(pos2(region.left(), region.bottom() - EDGE), region.max);
    widgets::paint_vertical_gradient(
        &view,
        edge,
        Color32::TRANSPARENT,
        palette.window.gamma_multiply(progress),
    );

    if progress >= 1.0 {
        if wide {
            large_cover(app, &view, &now, destination);
        }
    } else {
        // In flight between the bar and its place.
        let from = view
            .ctx()
            .data(|data| data.get_temp::<Rect>(bar_cover_id()))
            .unwrap_or(destination);
        let lerp = |a: egui::Pos2, b: egui::Pos2| a + (b - a) * travel;
        let flying = Rect::from_min_max(
            lerp(from.min, destination.min),
            lerp(from.max, destination.max),
        );
        // It may cross the player bar's edge on the way.
        let mut above = ui.new_child(UiBuilder::new().max_rect(ui.ctx().content_rect()));
        above.set_clip_rect(ui.ctx().content_rect());
        large_cover(app, &above, &now, flying);
    }
}

/// Asks once per song for what the view shows beyond the player bar.
fn ask(app: &mut App, ctx: &egui::Context, now: &NowPlaying) {
    let asked = ctx.data_mut(|data| {
        let session = data.get_temp_mut_or_insert_with(session_id(), || Session::over(app));
        let asked = session.asked.as_deref() == Some(now.uri.as_str());
        session.asked = Some(now.uri.clone());
        asked
    });
    if asked || !app.now_playing_open {
        return;
    }
    app.request_lyrics();
    app.ensure_loaded(Page::Queue);
    if let Some(id) = now.artists.first().and_then(|artist| artist.id.clone()) {
        app.ensure_loaded(Page::Artist(id));
    }
}

/// The cover's colour fading down into the window's, held still.
fn wash(app: &mut App, ui: &Ui, region: Rect, progress: f32, now: &NowPlaying) {
    let palette = app.palette;
    ui.painter()
        .rect_filled(region, 0.0, palette.window.gamma_multiply(progress));
    let url = now.art_small.as_deref().or(now.art_url.as_deref());
    // In the dark theme the cover itself flows behind the view. The light
    // theme's dark words need the still wash.
    if palette.dark
        && app
            .lyrics_backdrop
            .texture(ui.ctx(), app.backend.art(), url)
            .is_some()
    {
        let pace = super::lyrics::backdrop_pace(app, ui.ctx());
        let colors = super::flow::colors(app.lyrics_backdrop.palette());
        if app.flow.paint(ui, region, 10.0, colors, progress, pace) {
            return;
        }
    }
    // A cover without a hue leaves the window its own colour.
    let Some(tint) = app
        .tint_for(url)
        .filter(|tint| crate::images::has_hue([tint.r(), tint.g(), tint.b()]))
    else {
        return;
    };
    let strength = if palette.dark { 0.7 } else { 0.3 };
    let top = super::blend(palette.window, tint, strength);
    let fade = Rect::from_min_size(region.min, vec2(region.width(), region.height() * 0.85));
    widgets::paint_vertical_gradient(
        ui,
        fade,
        top.gamma_multiply(progress),
        palette.window.gamma_multiply(progress),
    );
}

fn large_cover(app: &mut App, ui: &Ui, now: &NowPlaying, rect: Rect) {
    let radius = f32::from(theme::RADIUS);
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 16],
            blur: 48,
            spread: 0,
            color: app.palette.shadow,
        }
        .as_shape(rect, radius),
    );
    widgets::playing_cover(
        ui,
        &app.palette,
        app.backend.art(),
        "now-playing-view",
        app.small_art(now, rect.width()),
        rect,
        radius,
    );
}

/// Lays `add` out `width` wide at most, in the middle of the column.
fn centred(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    let width = width.min(ui.available_width());
    let side = (ui.available_width() - width) / 2.0;
    let at = ui.cursor().min + vec2(side, 0.0);
    let column = Rect::from_min_size(at, vec2(width, ui.available_height()));
    ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
        ui.set_width(width);
        add(ui);
    });
}

fn scroll(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            add(ui);
            ui.add_space(24.0);
        });
}

/// Title, artists and the heart.
fn title_block(app: &mut App, ui: &mut Ui, now: &NowPlaying) {
    let palette = app.palette;
    // The heart takes its place at the right first; the words get the rest.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        if !now.is_episode && !crate::util::is_local_file(&now.uri) {
            let saved = app.is_saved(&now.uri).unwrap_or(false);
            let (icon, color, label) = if saved {
                (
                    Icon::HeartFilled,
                    palette.accent,
                    gettext(app.locale, "Remove from Liked Songs"),
                )
            } else {
                (
                    Icon::Heart,
                    palette.secondary,
                    gettext(app.locale, "Save to Liked Songs"),
                )
            };
            if theme::icon_button(ui, icon, 24.0, color, palette.text, &label).clicked() {
                app.actions.push(Action::ToggleSaved(now.uri.clone()));
            }
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let title = if now.album_id.is_some() || now.show_id.is_some() {
                    theme::link(ui, &now.title, theme::bold(24.0), palette.text)
                } else {
                    theme::text(ui, &now.title, theme::bold(24.0), palette.text)
                };
                if title.clicked() {
                    if let Some(id) = &now.album_id {
                        app.actions.push(Action::Open(Page::Album(id.clone())));
                    } else if let Some(id) = &now.show_id {
                        app.actions.push(Action::Open(Page::Show(id.clone())));
                    }
                }
                if now.artists.is_empty() {
                    theme::text(ui, &now.subtitle, theme::regular(15.0), palette.secondary);
                } else {
                    artist_line(app, ui, &now.artists, 15.0);
                }
            });
        });
    });
}

fn artist_line(app: &mut App, ui: &mut Ui, artists: &[ArtistRef], size: f32) {
    let palette = app.palette;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (index, artist) in artists.iter().enumerate() {
            if index > 0 {
                theme::text(ui, ", ", theme::regular(size), palette.secondary);
            }
            match &artist.id {
                Some(id) => {
                    if theme::link(ui, &artist.name, theme::regular(size), palette.secondary)
                        .clicked()
                    {
                        app.actions.push(Action::Open(Page::Artist(id.clone())));
                    }
                }
                None => {
                    theme::text(ui, &artist.name, theme::regular(size), palette.secondary);
                }
            }
        }
    });
}

fn cards_column(app: &mut App, ui: &mut Ui, now: &NowPlaying) {
    ui.spacing_mut().item_spacing.y = CARD_GAP;
    let palette = app.palette;
    if !now.is_episode {
        card(ui, &palette, |ui| lyrics_card(app, ui, now));
    }
    card(ui, &palette, |ui| next_card(app, ui));
    artist_card(app, ui, now);
}

/// A flat surface holding one subject.
fn card(ui: &mut Ui, palette: &Palette, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(palette.surface.gamma_multiply(0.85))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            add(ui);
        });
}

/// A card's title with its one action at the right.
fn card_heading(ui: &mut Ui, palette: &Palette, title: &str, action: Option<&str>) -> bool {
    let mut clicked = false;
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            theme::text(ui, title, theme::bold(15.0), palette.text);
        },
        |ui| {
            if let Some(action) = action {
                clicked =
                    theme::link(ui, action, theme::semibold(13.0), palette.secondary).clicked();
            }
        },
    );
    ui.add_space(4.0);
    clicked
}

/// The height of one line in the lyrics card, and how many it shows.
const LYRIC_LINE: f32 = 30.0;
const LYRIC_LINES: usize = 4;

/// The line being sung and the few around it.
fn lyrics_card(app: &mut App, ui: &mut Ui, now: &NowPlaying) {
    let palette = app.palette;
    let locale = app.locale;
    let lyrics = match &app.lyrics {
        Loadable::Loaded(Some(lyrics))
            if app.lyrics_uri.as_deref() == Some(now.uri.as_str()) && !lyrics.instrumental =>
        {
            Some(lyrics.clone())
        }
        _ => None,
    };
    let open = gettext(locale, "Full screen lyrics");
    if card_heading(
        ui,
        &palette,
        &gettext(locale, "Lyrics"),
        lyrics.is_some().then_some(open.as_ref()),
    ) {
        app.actions.push(Action::SetLyricsFullscreen(true));
    }
    let Some(lyrics) = lyrics else {
        match &app.lyrics {
            Loadable::NotLoaded | Loadable::Loading => {
                super::skeleton::lyric_lines(ui, &palette, locale, 3, 16.0);
            }
            Loadable::Failed(_) => {
                theme::subtle(ui, &palette, &gettext(locale, "Couldn't fetch the lyrics."));
            }
            Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => {
                theme::subtle(ui, &palette, &gettext(locale, "Instrumental"));
            }
            Loadable::Loaded(_) => {
                theme::subtle(
                    ui,
                    &palette,
                    &gettext(locale, "No lyrics found for this track."),
                );
            }
        }
        return;
    };
    let active = lyrics.active_line(now.position_ms);
    // Where the sung line is, gliding one line when it moves on.
    let at = crate::motion::tween(
        ui.ctx(),
        egui::Id::unique("now-playing-line").with(&now.uri),
        active.unwrap_or(0) as f32,
        crate::motion::EMPHASIS,
        crate::motion::MOVE,
    );
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), LYRIC_LINE * LYRIC_LINES as f32),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    // The line before the sung one leads, once there is one.
    let top = (at - 1.0).max(0.0);
    for (index, line) in lyrics
        .lines
        .iter()
        .enumerate()
        .skip(top.floor() as usize)
        .take(LYRIC_LINES + 1)
    {
        let lit = if active.is_some() {
            (1.0 - (index as f32 - at).abs()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let color = palette
            .secondary
            .gamma_multiply(0.75)
            .lerp_to_gamma(palette.text, lit);
        let text = if line.text.is_empty() {
            "\u{266a}"
        } else {
            line.text.as_str()
        };
        crate::bidi::paint_line(
            &painter,
            rect.left(),
            rect.right(),
            rect.top() + LYRIC_LINE * (index as f32 - top + 0.5),
            text,
            theme::bold(18.0),
            color,
        );
    }
    // The line moves on while nothing else asks for a frame.
    if now.playing
        && let Some(next) = lyrics
            .lines
            .iter()
            .filter_map(|line| line.at_ms)
            .find(|at| *at > now.position_ms)
    {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(u64::from(
                next - now.position_ms,
            )));
    }
}

/// The next few songs.
fn next_card(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    if card_heading(
        ui,
        &palette,
        &gettext(locale, "Next up"),
        Some(&gettext(locale, "Open queue")),
    ) {
        app.now_playing_open = false;
        let action = super::queue_action(app, ui.ctx());
        // An open panel only needs uncovering.
        if !(app.show_queue_panel && matches!(action, Action::ToggleQueuePanel)) {
            app.actions.push(action);
        }
    }
    let upcoming: Vec<_> = match &app.queue {
        Loadable::Loaded(queue) => queue.queue.iter().take(3).cloned().collect(),
        Loadable::NotLoaded | Loadable::Loading => {
            super::skeleton::compact_rows(ui, &palette, locale, 3);
            return;
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, Some(Page::Queue));
            return;
        }
    };
    if upcoming.is_empty() {
        theme::subtle(ui, &palette, &gettext(locale, "Nothing queued"));
        return;
    }
    for item in upcoming {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let cover = Rect::from_min_size(pos2(rect.left(), rect.top() + 2.0), Vec2::splat(40.0));
        let art = app.item_image(&item, app.art_px(40.0));
        widgets::paint_cover(
            ui,
            &palette,
            art.as_deref(),
            cover,
            4.0,
            Icon::Music,
            Some(app.backend.art()),
        );
        let left = cover.right() + 12.0;
        let painter = ui.painter().with_clip_rect(rect);
        crate::bidi::paint_line(
            &painter,
            left,
            rect.right(),
            rect.top() + 14.0,
            item.name(),
            theme::medium(14.0),
            palette.text,
        );
        crate::bidi::paint_line(
            &painter,
            left,
            rect.right(),
            rect.top() + 32.0,
            &item.subtitle(),
            theme::regular(12.5),
            palette.secondary,
        );
    }
}

/// The first artist's picture and who listens to them.
fn artist_card(app: &mut App, ui: &mut Ui, now: &NowPlaying) {
    let palette = app.palette;
    let locale = app.locale;
    let Some(id) = now.artists.first().and_then(|artist| artist.id.clone()) else {
        return;
    };
    let Some(artist) = app
        .artist_pages
        .get(&id)
        .and_then(|page| page.artist.get())
        .cloned()
    else {
        return;
    };
    card(ui, &palette, |ui| {
        if card_heading(
            ui,
            &palette,
            &gettext(locale, "About the artist"),
            Some(&gettext(locale, "Open artist")),
        ) {
            app.actions.push(Action::Open(Page::Artist(id.clone())));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let (picture, _) = ui.allocate_exact_size(Vec2::splat(96.0), Sense::hover());
            widgets::paint_cover(
                ui,
                &palette,
                pick_image(&artist.images, app.art_px(96.0)),
                picture,
                48.0,
                Icon::User,
                Some(app.backend.art()),
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add_space(20.0);
                theme::text(ui, &artist.name, theme::bold(18.0), palette.text);
                let mut facts = Vec::new();
                if let Some(followers) = &artist.followers {
                    facts.push(
                        ngettext(
                            locale,
                            "{count} follower",
                            "{count} followers",
                            u32::try_from(followers.total).unwrap_or(u32::MAX),
                        )
                        .replace("{count}", &util::format_count(followers.total)),
                    );
                }
                facts.extend(artist.genres.iter().take(3).cloned());
                if !facts.is_empty() {
                    theme::subtle(ui, &palette, &facts.join(" \u{2022} "));
                }
            });
        });
    });
}
