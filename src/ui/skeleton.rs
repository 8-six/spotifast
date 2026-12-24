//! Placeholders shaped like what is loading, with a slow wave of light
//! passing over them. The wave holds still with less motion and out of
//! focus, and asks for no frames unless something of it is on screen.

use std::time::Duration;

use egui::{Color32, CornerRadius, Painter, Rect, Sense, Ui, Vec2, pos2, vec2};

use crate::i18n::{Locale, gettext};
use crate::theme::{self, Palette};

use super::collection::{HEADER_GAP, HEADER_HEIGHT};
use super::widgets::{CARD_ART, CARD_GAP, CARD_WIDTH};

/// How often the wave moves: slow light needs no more.
const FRAME: Duration = Duration::from_millis(50);
/// Seconds for the wave to pass a point and come round again.
const PERIOD: f64 = 1.8;
/// Points across the screen one period of the wave spans.
const SPAN: f32 = 1400.0;

/// This frame's wave. Make one only for something on screen, since it asks
/// for the next frame.
pub struct Wave {
    painter: Painter,
    base: Color32,
    crest: Color32,
    /// Where the wave is, or `None` while it holds still.
    time: Option<f64>,
}

impl Wave {
    pub fn new(ui: &Ui, palette: &Palette, clip: Rect) -> Self {
        let moving = !crate::motion::reduced(ui.ctx()) && ui.input(|input| input.focused);
        let time = moving.then(|| {
            ui.ctx().request_repaint_after(FRAME);
            ui.input(|input| input.time)
        });
        Self {
            painter: ui.painter_at(clip),
            base: palette.surface.lerp_to_gamma(palette.surface_hover, 0.35),
            crest: palette.surface_active,
            time,
        }
    }

    fn fill(&self, rect: Rect) -> Color32 {
        let Some(time) = self.time else {
            return self.base;
        };
        let along = f64::from((rect.center().x + rect.center().y * 0.4) / SPAN);
        let turn = ((time / PERIOD - along).rem_euclid(1.0) * std::f64::consts::TAU) as f32;
        let lift = turn.cos().max(0.0);
        self.base.lerp_to_gamma(self.crest, lift * lift)
    }

    /// One block, with `radius` corners.
    pub fn block(&self, rect: Rect, radius: u8) {
        self.painter
            .rect_filled(rect, CornerRadius::same(radius), self.fill(rect));
    }

    /// A line of text `width` wide and `height` tall with its top left at `at`.
    pub fn line(&self, at: egui::Pos2, width: f32, height: f32) {
        self.block(
            Rect::from_min_size(at, vec2(width.max(0.0), height)),
            theme::RADIUS_SMALL,
        );
    }
}

/// How wide a text line is, as a share of its room: varied by row so the
/// placeholder reads as a list rather than a grid.
fn share(index: usize, line: usize) -> f32 {
    const SHARES: [f32; 5] = [0.62, 0.48, 0.71, 0.55, 0.4];
    SHARES[(index * 2 + line) % SHARES.len()] * if line == 0 { 1.0 } else { 0.7 }
}

fn announce(response: &egui::Response, locale: Locale) {
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, gettext(locale, "Loading…"))
    });
}

/// Placeholder song rows: number, cover, title and artist, and on a wide
/// page the album and the length. Screen readers hear Loading….
pub fn rows(ui: &mut Ui, palette: &Palette, locale: Locale, count: usize) {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::ROW_HEIGHT * count as f32),
        Sense::hover(),
    );
    announce(&response, locale);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let wave = Wave::new(ui, palette, rect.intersect(ui.clip_rect()));
    let wide = rect.width() >= 560.0;
    let album_at = rect.left() + rect.width() * 0.52;
    for index in 0..count {
        let top = rect.top() + theme::ROW_HEIGHT * index as f32;
        let middle = top + theme::ROW_HEIGHT / 2.0;
        wave.line(pos2(rect.left() + 18.0, middle - 5.0), 10.0, 10.0);
        let cover = Rect::from_min_size(pos2(rect.left() + 48.0, middle - 20.0), Vec2::splat(40.0));
        wave.block(cover, theme::RADIUS_SMALL);
        let left = cover.right() + 14.0;
        let end = if wide {
            album_at - 24.0
        } else {
            rect.right() - 80.0
        };
        let room = (end - left).clamp(0.0, 360.0);
        wave.line(pos2(left, middle - 13.0), room * share(index, 0), 11.0);
        wave.line(pos2(left, middle + 5.0), room * share(index, 1), 9.0);
        if wide {
            wave.line(
                pos2(album_at, middle - 5.0),
                (rect.width() * 0.26) * share(index + 2, 0),
                10.0,
            );
        }
        wave.line(pos2(rect.right() - 52.0, middle - 5.0), 30.0, 10.0);
    }
}

/// The song table's column widths. The table and its placeholder share
/// them, so nothing moves when the songs arrive.
pub mod columns {
    pub const NUMBER: f32 = 52.0;
    pub const COVER: f32 = 54.0;
    pub const ADDED_BY: f32 = 130.0;
    pub const ADDED: f32 = 120.0;
    pub const PLAYS: f32 = 120.0;
    pub const HEART: f32 = 36.0;
    pub const DURATION: f32 = 56.0;
    pub const MORE: f32 = 44.0;
    /// The table widths past which these columns show.
    pub const ALBUM_FROM: f32 = 584.0;
    pub const ADDED_FROM: f32 = 784.0;
    pub const ADDED_BY_FROM: f32 = 944.0;
    pub const PLAYS_FROM: f32 = 584.0;

    /// The album column's width in a table `width` wide.
    pub fn album(width: f32) -> f32 {
        (width * 0.28).clamp(140.0, 360.0)
    }
}

/// What the song table that is loading will show.
#[derive(Clone, Copy, Default)]
pub struct TableShape {
    pub cover: bool,
    pub album: bool,
    pub added: bool,
    pub added_by: bool,
    pub plays: bool,
    /// The one-line rows of the compact track list.
    pub thin: bool,
    /// An artist's Popular: five rows under no header.
    pub popular: bool,
}

/// Where each column of a table starts, for the columns it shows.
struct Lefts {
    cover: Option<f32>,
    title: f32,
    title_end: f32,
    album: Option<(f32, f32)>,
    added_by: Option<f32>,
    added: Option<f32>,
    plays: Option<f32>,
    duration_end: f32,
}

fn lefts(rect: Rect, shape: TableShape) -> Lefts {
    let width = rect.width();
    let mut right = rect.right() - columns::MORE;
    let duration_end = right - 6.0;
    right -= columns::DURATION + columns::HEART;
    let mut take = |shown: bool, wide: f32| {
        shown.then(|| {
            right -= wide;
            right
        })
    };
    let plays = take(shape.plays && width > columns::PLAYS_FROM, columns::PLAYS);
    let added = take(shape.added && width > columns::ADDED_FROM, columns::ADDED);
    let added_by = take(
        shape.added_by && width > columns::ADDED_BY_FROM,
        columns::ADDED_BY,
    );
    let album_width = columns::album(width);
    let album = take(shape.album && width > columns::ALBUM_FROM, album_width)
        .map(|left| (left, album_width));
    let cover = (shape.cover && !shape.thin).then(|| rect.left() + columns::NUMBER);
    let title = rect.left() + columns::NUMBER + cover.map_or(0.0, |_| columns::COVER);
    Lefts {
        cover,
        title,
        title_end: right,
        album,
        added_by,
        added,
        plays,
        duration_end,
    }
}

/// The placeholder of a song table: its header and as many rows as the
/// window shows, fading out toward the bottom. Screen readers hear Loading….
pub fn songs(ui: &mut Ui, palette: &Palette, locale: Locale, shape: TableShape) {
    let height = if shape.thin {
        theme::THIN_ROW_HEIGHT
    } else {
        theme::ROW_HEIGHT
    };
    let header = if shape.popular {
        0.0
    } else {
        HEADER_HEIGHT + HEADER_GAP
    };
    let count = if shape.popular {
        5
    } else {
        let room = ui.clip_rect().bottom() - ui.cursor().top() - header;
        (room / height).ceil().clamp(3.0, 20.0) as usize
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), header + height * count as f32),
        Sense::hover(),
    );
    announce(&response, locale);
    if !ui.is_rect_visible(rect) {
        return;
    }
    // The rows reach past the page's text, as the table's do.
    let rect = rect.expand2(vec2(super::collection::ROW_REACH, 0.0));
    let mut wave = Wave::new(
        ui,
        palette,
        rect.intersect(
            ui.clip_rect()
                .expand2(vec2(super::collection::ROW_REACH, 0.0)),
        ),
    );
    let at = lefts(rect, shape);
    for index in 0..count {
        if !shape.popular {
            let along = index as f32 / count as f32;
            wave.painter.set_opacity(1.0 - 0.85 * along * along);
        }
        let middle = rect.top() + header + height * (index as f32 + 0.5);
        wave.line(pos2(rect.left() + 24.0, middle - 5.0), 10.0, 10.0);
        if let Some(left) = at.cover {
            let cover = Rect::from_min_size(pos2(left + 2.0, middle - 21.0), Vec2::splat(42.0));
            wave.block(cover, theme::RADIUS_SMALL);
        }
        let room = (at.title_end - at.title - 24.0).clamp(0.0, 360.0);
        if shape.thin {
            wave.line(pos2(at.title, middle - 5.0), room * share(index, 0), 10.0);
        } else {
            wave.line(pos2(at.title, middle - 13.0), room * share(index, 0), 11.0);
            wave.line(pos2(at.title, middle + 5.0), room * share(index, 1), 9.0);
        }
        if let Some((left, width)) = at.album {
            wave.line(
                pos2(left, middle - 5.0),
                (width - 16.0) * share(index + 2, 0),
                10.0,
            );
        }
        for (left, width) in [(at.added_by, 48.0), (at.added, 72.0), (at.plays, 76.0)] {
            if let Some(left) = left {
                wave.line(pos2(left, middle - 5.0), width, 10.0);
            }
        }
        wave.line(pos2(at.duration_end - 28.0, middle - 5.0), 28.0, 10.0);
    }
}

/// Placeholder rows for a narrow panel such as the queue: cover and two
/// lines.
pub fn compact_rows(ui: &mut Ui, palette: &Palette, locale: Locale, count: usize) {
    let height = theme::COMPACT_ROW_HEIGHT;
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), height * count as f32),
        Sense::hover(),
    );
    announce(&response, locale);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let wave = Wave::new(ui, palette, rect.intersect(ui.clip_rect()));
    for index in 0..count {
        let middle = rect.top() + height * (index as f32 + 0.5);
        let cover = Rect::from_min_size(pos2(rect.left() + 8.0, middle - 18.0), Vec2::splat(36.0));
        wave.block(cover, theme::RADIUS_SMALL);
        let left = cover.right() + 12.0;
        let room = (rect.right() - left - 48.0).max(0.0);
        wave.line(pos2(left, middle - 12.0), room * share(index, 0), 10.0);
        wave.line(pos2(left, middle + 4.0), room * share(index, 1), 8.0);
    }
}

/// [`rows`] on a page, [`compact_rows`] in a narrow panel.
pub fn list(ui: &mut Ui, palette: &Palette, locale: Locale, count: usize) {
    if ui.available_width() >= 560.0 {
        rows(ui, palette, locale, count);
    } else {
        compact_rows(ui, palette, locale, count);
    }
}

/// Placeholder lines of lyrics.
pub fn lyric_lines(ui: &mut Ui, palette: &Palette, locale: Locale, count: usize, size: f32) {
    let step = size * 2.2;
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), step * count as f32),
        Sense::hover(),
    );
    announce(&response, locale);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let wave = Wave::new(ui, palette, rect.intersect(ui.clip_rect()));
    for index in 0..count {
        wave.line(
            pos2(rect.left() + 4.0, rect.top() + step * index as f32 + 4.0),
            (rect.width() - 8.0) * (share(index, 0) + 0.2),
            size * 0.8,
        );
    }
}

/// Placeholder cards for a shelf or grid that is loading, the size of the
/// cards it will show.
pub fn cards(ui: &mut Ui, palette: &Palette, locale: Locale, count: usize, round: bool) {
    let height = super::widgets::card_height(ui, CARD_ART);
    cards_sized(ui, palette, locale, count, round, CARD_ART, height);
}

/// [`cards`] for a leading shelf, whose cards are larger.
pub fn large_cards(ui: &mut Ui, palette: &Palette, locale: Locale, count: usize) {
    let art = super::widgets::LARGE_CARD_ART;
    let height = super::widgets::card_height(ui, art);
    cards_sized(ui, palette, locale, count, false, art, height);
}

/// The placeholder of a section's heading.
pub fn heading(ui: &mut Ui, palette: &Palette, locale: Locale) {
    let (rect, response) = ui.allocate_exact_size(vec2(140.0, 24.0), Sense::hover());
    announce(&response, locale);
    if ui.is_rect_visible(rect) {
        Wave::new(ui, palette, rect.intersect(ui.clip_rect()))
            .block(rect.shrink2(vec2(0.0, 3.0)), 4);
    }
}

/// One placeholder block the size of a tile that is loading.
pub fn tile(ui: &mut Ui, palette: &Palette, locale: Locale, size: Vec2) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    announce(&response, locale);
    if ui.is_rect_visible(rect) {
        Wave::new(ui, palette, rect.intersect(ui.clip_rect())).block(rect, 10);
    }
}

/// Fills a previous card grid's height with placeholders. Each row uses at
/// least the loaded card height, including its two subtitle lines, and shares
/// any extra room (such as the old Load more button) across the rows.
pub fn cards_filling(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    count: usize,
    round: bool,
    min_height: f32,
) {
    let spacing = CARD_GAP / 2.0;
    let columns = ((ui.available_width() + spacing) / (CARD_WIDTH + spacing))
        .floor()
        .max(1.0) as usize;
    let rows = count.max(1).div_ceil(columns);
    let height = ((min_height - CARD_GAP * rows.saturating_sub(1) as f32) / rows as f32)
        .max(super::widgets::card_row_height(ui));
    cards_sized(ui, palette, locale, count, round, CARD_ART, height);
}

/// Draws placeholder covers and text at an explicitly chosen row height.
fn cards_sized(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    count: usize,
    round: bool,
    size: f32,
    height: f32,
) {
    const PAD: f32 = 12.0;
    let mut wave = None;
    for index in 0..count {
        let (rect, response) =
            ui.allocate_exact_size(vec2(size + 2.0 * PAD, height), Sense::hover());
        if index == 0 {
            announce(&response, locale);
        }
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let wave = wave.get_or_insert_with(|| Wave::new(ui, palette, ui.clip_rect()));
        let art = Rect::from_min_size(rect.min + vec2(PAD, PAD), Vec2::splat(size));
        let radius = if round { size / 2.0 } else { 6.0 };
        wave.block(art, radius.min(127.0) as u8);
        wave.line(
            pos2(art.left(), art.bottom() + 12.0),
            size * share(index, 0),
            12.0,
        );
        wave.line(
            pos2(art.left(), art.bottom() + 32.0),
            size * share(index, 1),
            9.0,
        );
    }
}

/// Placeholder header of a playlist, album, artist or show whose details are
/// not known yet: cover, label, title, details and the play button, at the
/// loaded header's sizes.
pub fn hero(ui: &mut Ui, palette: &Palette, locale: Locale, round: bool, find: bool) {
    // The loaded header's spaces: the band around a 104-point cover, then the
    // find and order row.
    let cover = 104.0;
    let under = if find { 36.0 + 36.0 + 10.0 } else { 36.0 };
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), 22.0 + cover + under),
        Sense::hover(),
    );
    announce(&response, locale);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let pad = super::widgets::PAGE_PADDING;
    let band = Rect::from_min_max(
        pos2(rect.left() - pad, rect.top() - 40.0),
        pos2(rect.right() + pad, rect.top() + 22.0 + cover + 22.0),
    );
    super::collection::paint_band(ui, palette, band, None);
    let wave = Wave::new(ui, palette, band.intersect(ui.clip_rect().expand(pad)));
    let art = Rect::from_min_size(rect.min + vec2(0.0, 22.0), Vec2::splat(cover));
    let radius = if round {
        (cover / 2.0) as u8
    } else {
        theme::RADIUS
    };
    wave.block(art, radius);
    let left = art.right() + 24.0;
    let room = (rect.right() - left).max(0.0);
    let middle = art.center().y;
    wave.line(pos2(left, middle - 24.0), (room * 0.4).min(320.0), 24.0);
    wave.line(pos2(left, middle + 14.0), (room * 0.3).min(260.0), 11.0);
    let play = Rect::from_center_size(pos2(rect.right() - 24.0, middle), Vec2::splat(48.0));
    wave.block(play, theme::button_radius(48.0) as u8);
    let wave = Wave::new(ui, palette, rect.intersect(ui.clip_rect()));
    let find_shown = find;
    let find_rect = Rect::from_min_size(
        pos2(rect.left(), band.bottom() + 14.0),
        vec2(320.0_f32.min(rect.width()), 36.0),
    );
    if find_shown {
        wave.block(find_rect, theme::BUTTON_RADIUS);
    }
}

/// The window's shape while a saved sign-in is being restored and nothing is
/// cached yet: every region where it will be, so the first frame is never
/// blank or the sign-in card. `library` is the panel's width, and `message`
/// says what is awaited.
pub fn shell(ui: &mut Ui, palette: &Palette, library: f32, message: &str) {
    let window = ui.max_rect();
    ui.painter().rect_filled(window, 0.0, palette.window);
    let gap = f32::from(theme::PANEL_GAP);
    let bar = theme::top_bar_height() + theme::titlebar_inset(ui.ctx());
    let player = window.bottom() - theme::PLAYER_BAR_HEIGHT;
    // The top bar sits on the window itself, where a light palette's soft fill
    // would not show.
    let mut chrome = *palette;
    if !palette.dark {
        chrome.surface = palette.surface_active;
    }
    let wave = Wave::new(ui, &chrome, window);
    let top = window.top() + theme::titlebar_inset(ui.ctx()) + theme::top_bar_height() / 2.0;
    let block = |left: f32, middle: f32, size: Vec2| {
        wave.block(
            Rect::from_min_size(pos2(left, middle - size.y / 2.0), size),
            theme::BUTTON_RADIUS,
        );
    };

    // The top bar: back and forward, the search field from the page's edge,
    // then settings and the account at its end.
    let square = Vec2::splat(36.0);
    block(window.left() + 16.0, top, square);
    block(window.left() + 60.0, top, square);
    let right = window.right();
    block(right - 52.0, top, square);
    block(right - 100.0, top, square);
    let left = (window.left() + library + gap).max(window.left() + 104.0);
    let room = right - 108.0 - left;
    block(left, top, vec2((room * 0.6).clamp(80.0, 400.0), 34.0));

    let panel = |rect: Rect| {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme::PANEL_RADIUS), palette.panel);
    };
    let rail = library <= super::sidebar::RAIL_WIDTH;
    let column = player - gap - window.top() - bar;
    let short = super::navigation::short(column, rail);
    let places = Rect::from_min_max(
        pos2(window.left() + gap, window.top() + bar),
        pos2(
            window.left() + library,
            window.top() + bar + super::navigation::height(column, rail),
        ),
    );
    let side = Rect::from_min_max(
        pos2(places.left(), places.bottom() + gap),
        pos2(places.right(), player - gap),
    );
    let page = Rect::from_min_max(
        pos2(side.right() + gap, places.top()),
        pos2(window.right() - gap, player - gap),
    );
    let bottom = Rect::from_min_max(
        pos2(window.left() + gap, player),
        pos2(window.right() - gap, window.bottom() - gap),
    );
    for rect in [places, side, page, bottom] {
        panel(rect);
        theme::round_panel(ui, rect, egui::Margin::ZERO, palette);
    }
    let wave = Wave::new(ui, palette, window);

    // Home, Downloads and the statistics.
    for (index, width) in [44.0, 82.0, 96.0].into_iter().enumerate() {
        let mut middle = places.top() + 24.0 + index as f32 * 38.0;
        let x = if short {
            middle = places.center().y;
            places.left() + places.width() * (index as f32 + 0.5) / 3.0 - 9.0
        } else if rail {
            places.center().x - 9.0
        } else {
            places.left() + 18.0
        };
        wave.block(
            Rect::from_min_size(pos2(x, middle - 9.0), Vec2::splat(18.0)),
            4,
        );
        if !rail && !short {
            wave.line(pos2(x + 30.0, middle - 5.0), width, 11.0);
        }
    }

    // The library: heading, pills, the find row and its rows; a rail keeps
    // only the covers.
    let mut y = side.top() + 16.0;
    if !rail {
        wave.line(pos2(side.left() + 18.0, y + 3.0), 72.0, 15.0);
        y += 38.0;
        let mut x = side.left() + 12.0;
        for width in [32.0, 64.0, 60.0, 56.0] {
            if x + width > side.right() - 12.0 {
                break;
            }
            wave.block(
                Rect::from_min_size(pos2(x, y), vec2(width, 28.0)),
                theme::BUTTON_RADIUS,
            );
            x += width + 6.0;
        }
        // The find glyph and the order button.
        wave.block(
            Rect::from_min_size(pos2(side.left() + 18.0, y + 48.0), Vec2::splat(16.0)),
            4,
        );
        wave.block(
            Rect::from_min_size(pos2(side.right() - 128.0, y + 48.0), vec2(112.0, 16.0)),
            4,
        );
        y += 82.0;
    }
    let mut index = 0;
    while y + 50.0 <= side.bottom() {
        let left = if rail {
            side.center().x - 20.0
        } else {
            side.left() + 19.0
        };
        let art = Rect::from_min_size(pos2(left, y + 6.0), Vec2::splat(38.0));
        wave.block(art, 6);
        if !rail {
            let room = side.right() - art.right() - 40.0;
            wave.line(
                pos2(art.right() + 12.0, y + 13.0),
                room * share(index, 0),
                11.0,
            );
            wave.line(
                pos2(art.right() + 12.0, y + 30.0),
                room * share(index, 1),
                9.0,
            );
        }
        y += 50.0;
        index += 1;
    }

    // Home: its pills, the places to go on with and a shelf.
    let wave = Wave::new(ui, palette, page);
    let left = page.left() + 32.0;
    let width = (page.width() - 64.0).max(0.0);
    let mut x = left;
    for pill in [32.0, 52.0, 70.0] {
        wave.block(
            Rect::from_min_size(pos2(x, page.top() + 12.0), vec2(pill, 28.0)),
            theme::BUTTON_RADIUS,
        );
        x += pill + 8.0;
    }
    let mut y = page.top() + 65.0;
    wave.line(pos2(left, y), 250.0_f32.min(width), 18.0);
    y += 37.0;
    let columns = if width >= 720.0 { 3 } else { 1 };
    let tile = (width - 12.0 * (columns - 1) as f32) / columns as f32;
    let height = if columns == 1 { 64.0 } else { 120.0 };
    for index in 0..3 {
        let at = pos2(
            left + (index % columns) as f32 * (tile + 12.0),
            y + (index / columns) as f32 * (height + 12.0),
        );
        wave.block(
            Rect::from_min_size(at, vec2(tile, height)),
            theme::PANEL_RADIUS,
        );
    }
    y += 3_usize.div_ceil(columns) as f32 * (height + 12.0) + 25.0;
    wave.line(pos2(left, y), 170.0_f32.min(width), 18.0);
    y += 45.0;
    let mut x = left;
    while x < page.right() - 32.0 {
        let size = super::widgets::LARGE_CARD_ART;
        let art = Rect::from_min_size(pos2(x, y), Vec2::splat(size));
        wave.block(art, 6);
        wave.line(pos2(x, art.bottom() + 12.0), size * 0.62, 12.0);
        wave.line(pos2(x, art.bottom() + 32.0), size * 0.34, 9.0);
        x += size + 31.0;
    }

    // The player bar: the cover, the song, the transport and the tools.
    let wave = Wave::new(ui, palette, window);
    let middle = bottom.center().y - 1.0;
    let art = Rect::from_center_size(pos2(bottom.left() + 33.0, middle), Vec2::splat(50.0));
    wave.block(art, theme::CONTROL_RADIUS);
    wave.line(pos2(art.right() + 12.0, middle - 13.0), 92.0, 11.0);
    wave.line(pos2(art.right() + 12.0, middle + 5.0), 120.0, 9.0);
    for (offset, size) in [
        (0.0, vec2(186.0, 42.0)),
        (bottom.width() / 2.0 - 54.0, vec2(94.0, 38.0)),
        (bottom.width() / 2.0 - 162.0, vec2(106.0, 38.0)),
    ] {
        wave.block(
            Rect::from_center_size(pos2(bottom.center().x + offset, middle), size),
            theme::BUTTON_RADIUS,
        );
    }

    // What is awaited, centred over the window.
    let galley = crate::bidi::layout(
        ui.painter(),
        message,
        theme::medium(14.0),
        palette.text,
        (window.width() - 96.0).max(0.0),
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    let spacing = ui.spacing().item_spacing.x;
    let width = 18.0 + spacing + galley.size().x;
    let group = Rect::from_center_size(window.center(), vec2(width, 20.0));
    ui.painter().rect_filled(
        group.expand2(vec2(20.0, 14.0)),
        CornerRadius::same(theme::RADIUS),
        palette.overlay,
    );
    let spinner = Rect::from_min_size(
        pos2(group.left(), group.center().y - 9.0),
        Vec2::splat(18.0),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(spinner));
    theme::spinner(&mut child, 18.0, palette.accent);
    let text = Rect::from_min_size(
        pos2(
            spinner.right() + spacing,
            group.center().y - galley.size().y / 2.0,
        ),
        galley.size(),
    );
    let response = ui.allocate_rect(text, Sense::hover());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, message.to_string()));
    ui.painter().galley(text.min, galley, palette.text);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The delay egui is left with after a few frames of placeholder rows.
    fn delay(focused: bool, reduced: bool, visible: bool) -> Duration {
        let ctx = egui::Context::default();
        crate::motion::apply(&ctx, reduced);
        let mut delay = Duration::ZERO;
        for frame in 1..=4 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    focused,
                    time: Some(f64::from(frame) / 60.0),
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    if !visible {
                        ui.set_clip_rect(Rect::NOTHING);
                    }
                    rows(ui, &Palette::dark(), Locale::default(), 3);
                },
            );
            output.textures_delta.clear();
            delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        delay
    }

    #[test]
    fn the_wave_moves_slowly_and_only_while_it_can_be_seen() {
        let moving = delay(true, false, true);
        assert!(
            (Duration::from_millis(40)..Duration::from_millis(60)).contains(&moving),
            "{moving:?}"
        );
        for (focused, reduced, visible) in [
            (false, false, true),
            (true, true, true),
            (true, false, false),
        ] {
            assert!(
                delay(focused, reduced, visible) > Duration::from_secs(1),
                "still: focused {focused}, reduced {reduced}, visible {visible}"
            );
        }
    }

    /// The placeholder's columns start where the table's do, and leave a
    /// narrow table as the table's leave it.
    #[test]
    fn placeholder_columns_sit_where_the_table_puts_them() {
        let shape = TableShape {
            cover: true,
            album: true,
            added: true,
            added_by: true,
            ..TableShape::default()
        };
        let table = |width| lefts(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 1.0)), shape);
        let wide = table(966.0);
        assert_eq!(wide.cover, Some(columns::NUMBER));
        assert_eq!(wide.title, columns::NUMBER + columns::COVER);
        assert_eq!(wide.added, Some(966.0 - 44.0 - 56.0 - 36.0 - 120.0));
        assert_eq!(wide.added_by, wide.added.map(|left| left - 130.0));
        let narrow = table(500.0);
        assert!(narrow.album.is_none() && narrow.added.is_none() && narrow.added_by.is_none());
    }
}
