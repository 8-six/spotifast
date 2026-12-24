//! Placeholders shaped like what is loading, with a slow wave of light
//! passing over them. The wave holds still with less motion and out of
//! focus, and asks for no frames unless something of it is on screen.

use std::time::Duration;

use egui::{Color32, CornerRadius, Painter, Rect, Sense, Ui, Vec2, pos2, vec2};

use crate::i18n::{Locale, gettext};
use crate::theme::{self, Palette};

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
    const PAD: f32 = 12.0;
    let height = PAD + CARD_ART + 10.0 + 14.0 + 6.0 + 10.0 + PAD;
    cards_sized(ui, palette, locale, count, round, height);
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
    cards_sized(ui, palette, locale, count, round, height);
}

/// Draws placeholder covers and text at an explicitly chosen row height.
fn cards_sized(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    count: usize,
    round: bool,
    height: f32,
) {
    const PAD: f32 = 12.0;
    let mut wave = None;
    for index in 0..count {
        let (rect, response) = ui.allocate_exact_size(vec2(CARD_WIDTH, height), Sense::hover());
        if index == 0 {
            announce(&response, locale);
        }
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let wave = wave.get_or_insert_with(|| Wave::new(ui, palette, ui.clip_rect()));
        let art = Rect::from_min_size(rect.min + vec2(PAD, PAD), Vec2::splat(CARD_ART));
        let radius = if round { CARD_ART / 2.0 } else { 6.0 };
        wave.block(art, radius as u8);
        wave.line(
            pos2(art.left(), art.bottom() + 12.0),
            CARD_ART * share(index, 0),
            12.0,
        );
        wave.line(
            pos2(art.left(), art.bottom() + 32.0),
            CARD_ART * share(index, 1),
            9.0,
        );
    }
}

/// Placeholder header of a playlist, album, artist or show whose details are
/// not known yet: cover, label, title, details and the play button, at the
/// loaded header's sizes.
pub fn hero(ui: &mut Ui, palette: &Palette, locale: Locale, round: bool) {
    let cover = if ui.available_width() > 720.0 {
        212.0
    } else {
        160.0
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), cover + 16.0 + 56.0 + 12.0),
        Sense::hover(),
    );
    announce(&response, locale);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let wave = Wave::new(ui, palette, rect.intersect(ui.clip_rect()));
    let art = Rect::from_min_size(rect.min + vec2(0.0, 8.0), Vec2::splat(cover));
    let radius = if round {
        (cover / 2.0) as u8
    } else {
        theme::RADIUS
    };
    wave.block(art, radius);
    let left = art.right() + 24.0;
    let room = (rect.right() - left).max(0.0);
    let middle = art.center().y;
    wave.line(pos2(left, middle - 52.0), 72.0_f32.min(room), 12.0);
    wave.line(pos2(left, middle - 26.0), (room * 0.6).min(420.0), 42.0);
    wave.line(pos2(left, middle + 34.0), (room * 0.45).min(320.0), 12.0);
    let play = Rect::from_min_size(pos2(rect.left(), art.bottom() + 24.0), Vec2::splat(56.0));
    wave.block(play, theme::button_radius(play.width()) as u8);
    for index in 0..2 {
        let at = pos2(
            play.right() + 24.0 + index as f32 * 52.0,
            play.center().y - 14.0,
        );
        wave.block(
            Rect::from_min_size(at, Vec2::splat(28.0)),
            theme::button_radius(28.0) as u8,
        );
    }
}

/// The window's shape while a saved sign-in is being restored and nothing is
/// cached yet: every region where it will be, so the first frame is never
/// blank or the sign-in card. `message` says what is awaited.
pub fn shell(ui: &mut Ui, palette: &Palette, library: f32, message: &str) {
    let window = ui.max_rect();
    ui.painter().rect_filled(window, 0.0, palette.window);
    let gap = f32::from(theme::PANEL_GAP);
    let bar = theme::top_bar_height() + theme::titlebar_inset(ui.ctx());
    let player = window.bottom() - theme::PLAYER_BAR_HEIGHT;
    let wave = Wave::new(ui, palette, window);
    let top = window.top() + bar / 2.0;

    // The top bar: navigation, search, account.
    for index in 0..2 {
        let at = pos2(window.left() + 24.0 + index as f32 * 40.0, top - 16.0);
        wave.block(
            Rect::from_min_size(at, Vec2::splat(32.0)),
            theme::CONTROL_RADIUS,
        );
    }
    let search = (window.width() * 0.34).clamp(200.0, 440.0);
    wave.block(
        Rect::from_center_size(pos2(window.center().x, top), vec2(search, 34.0)),
        theme::CONTROL_RADIUS,
    );
    wave.block(
        Rect::from_center_size(pos2(window.right() - 42.0, top), Vec2::splat(36.0)),
        theme::CONTROL_RADIUS,
    );

    // The library.
    let side = Rect::from_min_max(
        pos2(window.left() + gap, window.top() + bar),
        pos2(window.left() + gap + library, player),
    );
    let panel = |rect: Rect| {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme::RADIUS), palette.panel);
    };
    panel(side);
    let page = Rect::from_min_max(
        pos2(side.right() + gap, side.top()),
        pos2(window.right() - gap, player),
    );
    panel(page);
    let wave = Wave::new(ui, palette, window);
    wave.line(side.min + vec2(16.0, 20.0), 88.0, 16.0);
    let mut y = side.top() + 56.0;
    let mut index = 0;
    while y + 52.0 <= side.bottom() {
        let art = Rect::from_min_size(pos2(side.left() + 16.0, y + 4.0), Vec2::splat(44.0));
        wave.block(art, theme::CONTROL_RADIUS);
        let room = side.right() - art.right() - 28.0;
        wave.line(
            pos2(art.right() + 12.0, y + 14.0),
            room * share(index, 0),
            11.0,
        );
        wave.line(
            pos2(art.right() + 12.0, y + 31.0),
            room * share(index, 1),
            9.0,
        );
        y += 56.0;
        index += 1;
    }

    // The page: greeting, quick tiles and a shelf.
    let inner = page.shrink2(vec2(24.0, 24.0));
    let wave = Wave::new(ui, palette, page);
    wave.line(inner.min, 220.0_f32.min(inner.width()), 30.0);
    let columns = ((inner.width() / 300.0) as usize).clamp(2, 4);
    let tile = (inner.width() - 10.0 * (columns - 1) as f32) / columns as f32;
    let tiles_top = inner.top() + 56.0;
    for index in 0..columns * 2 {
        let at = pos2(
            inner.left() + (index % columns) as f32 * (tile + 10.0),
            tiles_top + (index / columns) as f32 * 68.0,
        );
        wave.block(
            Rect::from_min_size(at, vec2(tile, 60.0)),
            theme::CONTROL_RADIUS,
        );
    }
    let shelf = tiles_top + 2.0 * 68.0 + 24.0;
    wave.line(pos2(inner.left(), shelf), 140.0, 18.0);
    let mut x = inner.left();
    while x < inner.right() {
        let art = Rect::from_min_size(pos2(x, shelf + 36.0), Vec2::splat(CARD_ART));
        wave.block(art, theme::CONTROL_RADIUS);
        wave.line(pos2(x, art.bottom() + 12.0), CARD_ART * 0.7, 12.0);
        x += CARD_WIDTH + CARD_GAP / 2.0;
    }

    // The player bar.
    let wave = Wave::new(ui, palette, window);
    let middle = player + theme::PLAYER_BAR_HEIGHT / 2.0;
    let art = Rect::from_min_size(pos2(window.left() + 16.0, middle - 28.0), Vec2::splat(56.0));
    wave.block(art, theme::CONTROL_RADIUS);
    wave.line(pos2(art.right() + 12.0, middle - 12.0), 120.0, 11.0);
    wave.line(pos2(art.right() + 12.0, middle + 6.0), 80.0, 9.0);
    wave.block(
        Rect::from_center_size(pos2(window.center().x, middle - 10.0), Vec2::splat(36.0)),
        theme::CONTROL_RADIUS,
    );
    let seek = (window.width() * 0.3).clamp(200.0, 560.0);
    wave.block(
        Rect::from_center_size(pos2(window.center().x, middle + 24.0), vec2(seek, 4.0)),
        2,
    );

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
}
