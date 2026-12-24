//! The now-playing bar along the bottom of the window.

use egui::{Align, Color32, Frame, Layout, Margin, Rect, Sense, UiBuilder, Vec2, pos2, vec2};

use crate::api::models::PlayableItem;
use crate::app::{App, NowPlaying};
use crate::crossfade::Sleep;
use crate::i18n::{gettext, ngettext};
use crate::model::{Action, DragTrack, Page};
use crate::player::RepeatMode;
use crate::theme::{self, Icon};
use crate::util;
use std::time::Instant;

use super::widgets::{PlaylistChecks, SliderEvent, edge_slider, thin_slider};

/// How much of the playing art's tint the bar's fill carries.
const TINT_STRENGTH: f32 = 0.12;
/// How long the bar takes to cross over to a new song's tint, with the rest
/// of the cover's colours.
const TINT_FADE_SECONDS: f32 = crate::motion::COLOR;
const TINT_SESSION_ID: &str = "player-bar-tint-session";
/// The playlist checklist a liked song's heart opens.
const LIKED_POPUP_ID: &str = "player-bar-liked-playlists";
/// How strongly the visualizer shows through behind the controls: the
/// spectrum's bars fade from their foot to their top, with a glow around
/// them, a brighter cap above, and a pulse along the foot with the bass.
const SPECTRUM_ALPHA: (f32, f32) = (0.28, 0.08);
const GLOW_ALPHA: f32 = 0.12;
const PEAK_ALPHA: f32 = 0.7;
const PULSE_ALPHA: f32 = 0.35;
/// The peak cap's thickness, and its gap above the band.
const PEAK_HEIGHT: f32 = 2.0;
const PEAK_GAP: f32 = 2.0;
/// The waveform's line, as layers from the widest glow to the core, the
/// shading under it, and its mirrored echo.
const WAVE_LAYERS: [(f32, f32); 3] = [(9.0, 0.06), (4.0, 0.16), (1.6, 0.85)];
const WAVE_FILL_ALPHA: f32 = 0.14;
const WAVE_ECHO_ALPHA: f32 = 0.18;
/// How much more strongly the visualizer paints over a light bar.
const LIGHT_STRENGTH: f32 = 1.5;
/// The gap between spectrum bars.
const SPECTRUM_GAP: f32 = 2.0;

/// Forget this bar's animation session while the sign-in screen is shown.
pub(crate) fn end_tint_session(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<u64>(egui::Id::unique(TINT_SESSION_ID)));
}

/// The bar alone, taking its place and drawn in it at once.
#[cfg(test)]
pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let place = reserve(app, ui);
    draw(app, ui, place);
}

/// Takes the bar's place at the window's foot and returns it. The bar is
/// drawn there by [`draw`] after the page, so that Tab reaches it last, in
/// the order the window is read.
pub fn reserve(app: &App, ui: &mut egui::Ui) -> Rect {
    egui::Panel::bottom("player-bar")
        .exact_size(theme::PLAYER_BAR_HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().fill(app.palette.window))
        .show(ui, |_| {})
        .response
        .rect
}

pub fn draw(app: &mut App, ui: &mut egui::Ui, place: Rect) {
    let palette = app.palette;
    // A rounded panel of its own, like the others above it.
    let fill = eased_fill(ui.ctx(), palette.panel, app.now_playing_tint());
    let inner = place - margins();
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("player-bar")
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(place);
    let ui = &mut child;
    {
        let now = app.now_playing();
        // The whole panel, behind everything else.
        let behind = ui.max_rect();
        ui.painter().rect_filled(behind, theme::PANEL_RADIUS, fill);
        // What the controls share: the panel within its padding, above
        // the seek line.
        let rect = Rect::from_min_max(
            pos2(behind.left() + BAR_INSET, behind.top()),
            pos2(
                behind.right() - BAR_INSET - GROUP_PADDING,
                behind.bottom() - 2.0,
            ),
        );
        if visualizer(app, ui, behind, now.as_ref()) {
            // Out of focus the visualizer holds and asks for nothing.
            if ui.input(|input| input.focused) {
                theme::visualiser_frame(ui.ctx(), app.visualiser_fps());
            }
        }
        // Its empty space is the visualizer's control, as Winamp's
        // visualizer was: a click moves to the next mode. The controls
        // drawn after it take their own clicks.
        let empty = (app.settings.player_bar_vis_click && app.visualizers_available()).then(|| {
            ui.interact(
                behind,
                ui.scope_id().with("player-bar-visualizer"),
                Sense::click(),
            )
        });
        if empty.as_ref().is_some_and(egui::Response::clicked) {
            app.actions.push(Action::CyclePlayerBarVis);
        }
        let width = rect.width();
        let side = (width * 0.32).clamp(240.0, 440.0);
        // The bar's middle, above the seek line. The transport stands in
        // the middle of the panel, whatever the padding beside it.
        let cy = rect.center().y;
        let left = Rect::from_min_size(rect.min, vec2(side, rect.height()));
        let center = Rect::from_center_size(
            pos2(behind.center().x, cy),
            vec2((width - 2.0 * side).max(0.0), rect.height()),
        );

        // egui's cross-axis centring is unreliable across nested layouts of
        // mixed heights, so each region is placed in an explicit band that
        // is sized to its content and centred on the bar's midline.
        // While Now Playing has the song, its words here hand over to it.
        let handed = super::now_playing::shown_progress(ui.ctx());
        ui.scope(|ui| {
            ui.multiply_opacity(1.0 - handed);
            if handed >= 1.0 {
                ui.disable();
            }
            now_playing_block(app, ui, left, now.as_ref());
        });

        transport(app, ui, now.as_ref(), center);
        seek_line(app, ui, now.as_ref(), behind);
        // Rounds the visualizer's and the seek line's corners too.
        theme::round_panel(ui, behind, Margin::ZERO, &palette);

        let right_band =
            Rect::from_min_size(pos2(rect.right() - side, cy - 16.0), vec2(side, 32.0));
        let mut right_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(right_band)
                .layout(Layout::right_to_left(Align::Center)),
        );
        let transport_right = center.center().x + transport_width() / 2.0 + GROUP_PADDING;
        let badge = extras(app, &mut right_ui, now.as_ref(), transport_right);
        // An open tooltip stays while the pointer is inside its widget's
        // rect, and this one spans the bar: offer it only while the empty
        // space itself is hovered, not the controls over it. The format
        // badge takes no clicks, so egui also calls the space behind it
        // hovered; its own tooltip is the one to show there (#1512).
        if let Some(empty) = empty
            && empty.hovered()
            && !badge.is_some_and(|badge| badge.hovered())
        {
            empty.on_hover_text_at_pointer(gettext(app.locale, "Click to change the visualizer"));
        }
    }
}

fn margins() -> Margin {
    Margin {
        left: theme::PANEL_GAP,
        right: theme::PANEL_GAP,
        top: 0,
        bottom: theme::PANEL_GAP,
    }
}

/// Draws the chosen spectrum or waveform of the song playing on this
/// computer across `rect`, in colours drawn from the cover. It reads the
/// post-equalizer, pre-volume sound, so the volume never moves it. Returns whether it is still moving.
fn visualizer(app: &mut App, ui: &egui::Ui, rect: Rect, now: Option<&NowPlaying>) -> bool {
    use crate::settings::PlayerBarVis;
    use crate::vis;
    let mode = app.settings.player_bar_vis;
    let sounding = app.visualizer_sounding(now);
    let dark = ui.visuals().dark_mode;
    let colours = vis_colours(app.now_playing_palette(), app.palette.accent, dark);
    // Over a light bar the same colour paints more strongly, or white
    // would wash it out.
    let strength = if dark { 1.0 } else { LIGHT_STRENGTH };
    let painter = ui.painter().with_clip_rect(rect);
    match mode {
        PlayerBarVis::Off => false,
        PlayerBarVis::Spectrum => {
            if !sounding && app.player_bar_analyser.settled() {
                return false;
            }
            let samples = if sounding {
                app.tap.window(vis::WIDE_SAMPLES, app.visualizer_lag())
            } else {
                Vec::new()
            };
            let levels = app
                .player_bar_analyser
                .step(&samples, std::time::Instant::now());
            let peaks = app.player_bar_analyser.peaks();
            spectrum(&painter, rect, &levels, &peaks, &colours, strength);
            sounding || !app.player_bar_analyser.settled()
        }
        PlayerBarVis::Waveform => {
            if !sounding {
                return false;
            }
            // Winamp's scope with a column every eight points or so.
            let count = (rect.width() / 8.0).clamp(75.0, 320.0) as usize;
            let samples = app
                .tap
                .window(count * vis::SCOPE_STEP, app.visualizer_lag());
            waveform(
                &painter,
                rect,
                &vis::scope_line(&samples, count),
                &colours,
                strength,
            );
            true
        }
    }
}

/// The visualizer's colours, swept across from the bass to the treble. With
/// colour from album art they are the cover's own: its hues in the cover's
/// order, then its grey, drawn as a plain grey even when it is a near-black
/// with a cast, so the bass and its pulse carry a hue whenever the cover has
/// one. Otherwise they are the theme's accent for the bass, and the same
/// turned a sixth of the way round the colour wheel for the treble. Each hue
/// is made vivid, then all are kept to a band of
/// brightness, so the words the bars pass behind always stand out: no lighter
/// than [`DARK_CEILING`] under the dark theme's white text, no darker than
/// [`LIGHT_FLOOR`] under the light theme's dark text.
fn vis_colours(art: Option<&[[u8; 3]]>, accent: Color32, dark: bool) -> Vec<Color32> {
    use crate::images::has_hue;
    use egui::ecolor::Hsva;
    let keep = |mut colour: Hsva, vivid: bool| {
        colour.s = if vivid { colour.s.max(0.55) } else { 0.0 };
        colour.v = 1.0;
        colour.a = 1.0;
        within_brightness(Color32::from(colour), dark)
    };
    if let Some(art) = art.filter(|art| !art.is_empty()) {
        let colours = |vivid: bool| {
            art.iter()
                .filter(move |&&rgb| has_hue(rgb) == vivid)
                .map(move |&rgb| keep(Hsva::from_srgb(rgb), vivid))
        };
        return colours(true).chain(colours(false)).collect();
    }
    let low = Hsva::from(accent);
    let mut high = low;
    high.h = (high.h + 1.0 / 6.0).fract();
    vec![keep(low, true), keep(high, true)]
}

/// The colour `at` the given fraction of the way along `colours`, from the
/// first at 0 to the last at 1.
fn swept(colours: &[Color32], at: f32) -> Color32 {
    let Some(last) = colours.len().checked_sub(1) else {
        return Color32::TRANSPARENT;
    };
    if last == 0 {
        return colours[0];
    }
    let place = at.clamp(0.0, 1.0) * last as f32;
    let index = (place as usize).min(last - 1);
    colours[index].lerp_to_gamma(colours[index + 1], place - index as f32)
}

/// The most luminance a visualizer colour has under the dark theme, and the
/// band it is kept in under the light theme, as relative luminance from 0
/// to 1. On white the colour must be dark enough to show at all yet light
/// enough that dark words stay clear over it.
const DARK_CEILING: f32 = 0.35;
const LIGHT_FLOOR: f32 = 0.2;
const LIGHT_CEILING: f32 = 0.4;

/// `colour` with its hue kept and its brightness moved into the band the
/// theme's text reads against: darkened towards black when too light,
/// lightened towards white when too dark.
fn within_brightness(colour: Color32, dark: bool) -> Color32 {
    let linear = egui::Rgba::from(colour);
    let luminance = 0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b();
    let ceiling = if dark { DARK_CEILING } else { LIGHT_CEILING };
    let adjusted = if luminance > ceiling {
        linear * (ceiling / luminance)
    } else if !dark && luminance < LIGHT_FLOOR {
        let toward_white = (LIGHT_FLOOR - luminance) / (1.0 - luminance).max(f32::EPSILON);
        egui::Rgba::from_rgb(
            linear.r() + (1.0 - linear.r()) * toward_white,
            linear.g() + (1.0 - linear.g()) * toward_white,
            linear.b() + (1.0 - linear.b()) * toward_white,
        )
    } else {
        linear
    };
    Color32::from(egui::Rgba::from_rgb(
        adjusted.r(),
        adjusted.g(),
        adjusted.b(),
    ))
}

/// Adds a rectangle shaded from `top` to `bottom`.
fn shaded(mesh: &mut egui::Mesh, rect: Rect, top: Color32, bottom: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
}

/// Bars rising from the foot of the player bar, swept across the
/// visualizer's colours from the bass to the treble, with a soft glow, a
/// peak cap hanging above each, and the whole foot of the bar breathing with
/// the bass.
fn spectrum(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    peaks: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    let bands = levels.len() as f32;
    let width = (rect.width() - SPECTRUM_GAP * (bands - 1.0)) / bands;
    // A full band reaches the top, with room above for its cap.
    let reach = rect.height() - PEAK_GAP - PEAK_HEIGHT - 1.0;
    let mut mesh = egui::Mesh::default();

    // The bass pulse: a glow along the foot, as strong as the low bands.
    let bass = levels.iter().take(levels.len() / 8).copied().sum::<f32>()
        / (levels.len() / 8).max(1) as f32;
    let pulse = Rect::from_min_max(pos2(rect.left(), rect.center().y), rect.right_bottom());
    shaded(
        &mut mesh,
        pulse,
        Color32::TRANSPARENT,
        swept(colours, 0.0).gamma_multiply(PULSE_ALPHA * strength * bass * bass),
    );

    for (index, (level, peak)) in levels.iter().zip(peaks).enumerate() {
        let left = rect.left() + index as f32 * (width + SPECTRUM_GAP);
        let colour = swept(colours, index as f32 / (bands - 1.0));
        let height = level * reach;
        if height >= 1.0 {
            let bar = Rect::from_min_max(
                pos2(left, rect.bottom() - height),
                pos2(left + width, rect.bottom()),
            );
            // The glow: the bar again, wider and fainter.
            shaded(
                &mut mesh,
                bar.expand2(vec2(SPECTRUM_GAP, 3.0)),
                colour.gamma_multiply(GLOW_ALPHA * strength * 0.3),
                colour.gamma_multiply(GLOW_ALPHA * strength),
            );
            let (foot, top) = (SPECTRUM_ALPHA.0 * strength, SPECTRUM_ALPHA.1 * strength);
            shaded(
                &mut mesh,
                bar,
                colour.gamma_multiply(foot + (top - foot) * level),
                colour.gamma_multiply(foot),
            );
        }
        let cap = peak * reach;
        if cap >= 2.0 {
            let y = rect.bottom() - cap - PEAK_GAP;
            shaded(
                &mut mesh,
                Rect::from_min_max(pos2(left, y - PEAK_HEIGHT), pos2(left + width, y)),
                colour.gamma_multiply(PEAK_ALPHA),
                colour.gamma_multiply(PEAK_ALPHA),
            );
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The wave as a neon line in layers of glow, swept across the visualizer's
/// colours from the bass to the treble, over a faint shading down to the
/// midline and a dim mirrored echo.
fn waveform(
    painter: &egui::Painter,
    rect: Rect,
    trace: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    if trace.len() < 2 {
        return;
    }
    let reach = rect.height() * 0.46;
    let step = rect.width() / (trace.len() - 1) as f32;
    let midline = rect.center().y;
    let point =
        |index: usize, value: f32| pos2(rect.left() + index as f32 * step, midline - value * reach);
    let colour_at = |index: usize| swept(colours, index as f32 / (trace.len() - 1) as f32);

    // The shading between the wave and the midline.
    let mut mesh = egui::Mesh::default();
    for index in 0..trace.len() - 1 {
        let colour = colour_at(index).gamma_multiply(WAVE_FILL_ALPHA * strength);
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(point(index, trace[index]), colour);
        mesh.colored_vertex(point(index + 1, trace[index + 1]), colour);
        mesh.colored_vertex(pos2(point(index + 1, 0.0).x, midline), Color32::TRANSPARENT);
        mesh.colored_vertex(pos2(point(index, 0.0).x, midline), Color32::TRANSPARENT);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    painter.add(egui::Shape::mesh(mesh));

    // Short runs of line, so the colour can sweep along the wave.
    let run = 8;
    let stroke = |mirror: f32, width: f32, alpha: f32| {
        let mut start = 0;
        while start < trace.len() - 1 {
            let end = (start + run).min(trace.len() - 1);
            let points = (start..=end)
                .map(|index| point(index, trace[index] * mirror))
                .collect();
            let colour = colour_at((start + end) / 2).gamma_multiply(alpha);
            painter.add(egui::Shape::line(points, egui::Stroke::new(width, colour)));
            start = end;
        }
    };
    stroke(-0.6, 1.0, WAVE_ECHO_ALPHA);
    for (width, alpha) in WAVE_LAYERS {
        stroke(1.0, width, alpha);
    }
}

/// Ease the final fill's RGB. Untinted custom panels keep their alpha while
/// the colour returns to the panel colour.
fn eased_fill(ctx: &egui::Context, panel: Color32, tint: Option<Color32>) -> Color32 {
    let target = tint.map_or(panel, |tint| super::blend(panel, tint, TINT_STRENGTH));
    // Color32 stores premultiplied RGB, so interpolate unmultiplied channels.
    let [r, g, b, _] = target.to_srgba_unmultiplied();
    // A new pass after sign-out gets new ids without clearing other animations.
    let pass = ctx.cumulative_pass_nr();
    let session = ctx.data_mut(|data| {
        *data.get_temp_mut_or_insert_with(egui::Id::unique(TINT_SESSION_ID), || pass)
    });
    let channel = |axis: &'static str, value: u8| {
        ctx.animate_value_with_time(
            egui::Id::unique(("player-bar-tint", session, axis)),
            f32::from(value),
            crate::motion::seconds(ctx, TINT_FADE_SECONDS),
        )
        .round() as u8
    };
    let eased = [channel("r", r), channel("g", g), channel("b", b)];
    if eased == [r, g, b] {
        target
    } else {
        Color32::from_rgba_unmultiplied(eased[0], eased[1], eased[2], target.a())
    }
}

/// The playing song's More button: its menu, and the views the bar may have
/// no room for.
fn song_more(app: &mut App, ui: &mut egui::Ui, at: egui::Pos2, song: Option<&PlayableItem>) {
    let Some(item) = song else {
        return;
    };
    let palette = app.palette;
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_center_size(at, Vec2::splat(30.0)))
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    let response = theme::icon_button(
        &mut child,
        Icon::Ellipsis,
        17.0,
        palette.secondary,
        palette.text,
        &gettext(app.locale, "More"),
    );
    let context = app.editable_context_playlist();
    fastframe_ui::Menu::new().show(&response, |menu| {
        super::widgets::item_menu(menu, app, item, context.as_ref(), None);
        super::widgets::menu_separator(menu, &palette);
        let inside = app.lyrics_fullscreen.is_some();
        let label = if inside {
            gettext(app.locale, "Leave full screen (Esc)")
        } else {
            gettext(app.locale, "Full screen lyrics")
        };
        if super::widgets::menu_item(menu, &palette, Some(Icon::Expand), &label) {
            app.actions.push(Action::SetLyricsFullscreen(!inside));
        }
        let label = gettext(app.locale, "Listening activity");
        if super::widgets::menu_item(menu, &palette, Some(Icon::Users), &label) {
            app.actions.push(Action::ToggleFriendsPanel);
        }
    });
}

fn now_playing_block(app: &mut App, ui: &mut egui::Ui, region: Rect, now: Option<&NowPlaying>) {
    let palette = app.palette;
    let cy = region.center().y;
    let cover_rect = Rect::from_center_size(
        pos2(region.left() + BAR_COVER / 2.0, cy),
        Vec2::splat(BAR_COVER),
    );
    let corners = f32::from(theme::CONTROL_RADIUS);

    let Some(now) = now else {
        super::widgets::paint_cover(ui, &palette, None, cover_rect, corners, Icon::Music, None);
        let text_left = cover_rect.right() + 12.0;
        let text_rect = Rect::from_min_size(
            pos2(text_left, cy - 17.0),
            vec2((region.right() - text_left - 8.0).max(40.0), 34.0),
        );
        let mut text_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(text_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        text_ui.spacing_mut().item_spacing.y = 2.0;
        theme::text(
            &mut text_ui,
            gettext(app.locale, "Nothing playing"),
            theme::medium(14.0),
            palette.secondary,
        );
        theme::text(
            &mut text_ui,
            gettext(app.locale, "Pick a song, album, or playlist"),
            theme::regular(12.0),
            palette.dim,
        );
        return;
    };

    ui.ctx().data_mut(|data| {
        data.insert_temp(super::now_playing::bar_cover_id(), cover_rect);
    });
    // While the large cover is out, its place in the bar stays empty.
    if !app.now_playing_open {
        super::widgets::playing_cover(
            ui,
            &palette,
            app.backend.art(),
            "player-bar",
            app.small_art(now, cover_rect.width()),
            cover_rect,
            corners,
        );
    }
    let song = app.now_playing_item();
    let drag_sense = if song.is_some() {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let cover_response = ui
        .interact(
            cover_rect,
            egui::Id::unique("now-playing-cover"),
            drag_sense,
        )
        .on_hover_cursor(if song.is_some() {
            egui::CursorIcon::Grab
        } else {
            egui::CursorIcon::Default
        });
    theme::focus_ring(ui, &cover_response);
    // Hovering the cover offers to dock the art large at the sidebar's
    // bottom, the way Spotify expands it. (#92)
    let art_available = now.art_url.is_some() || now.art_small.is_some();
    let expand_rect = Rect::from_center_size(
        pos2(cover_rect.right() - 10.0, cover_rect.top() + 10.0),
        Vec2::splat(18.0),
    );
    let offer_expand = art_available && !app.settings.art_expanded && app.settings.sidebar_visible;
    let over_expand = offer_expand && ui.rect_contains_pointer(expand_rect);
    let label = gettext(app.locale, "Open Now Playing");
    cover_response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &*label));
    if cover_response.clicked() && !over_expand {
        super::now_playing::toggle(app, ui.ctx());
    }
    if offer_expand && (cover_response.hovered() || over_expand) {
        let expand = ui.interact(
            expand_rect,
            egui::Id::unique("now-playing-art-expand"),
            Sense::click(),
        );
        theme::dot(
            ui.painter(),
            expand_rect.center(),
            9.0,
            palette.panel.gamma_multiply(0.9),
        );
        Icon::ChevronUp.image(palette.text, 12.0).paint_at(
            ui,
            Rect::from_center_size(expand_rect.center(), Vec2::splat(12.0)),
        );
        if expand.clicked() {
            app.settings.art_expanded = true;
            app.actions.push(Action::SettingsChanged);
        }
    }
    let text_left = cover_rect.right() + 12.0;
    let text_width = (region.right() - text_left - SONG_TOOLS).max(40.0);
    let album = (!now.is_episode && !now.album_name.is_empty()).then_some(now.album_name.as_str());
    let displayed_text_width: f32 = {
        let title =
            ui.painter()
                .layout_no_wrap(now.title.clone(), theme::medium(14.0), palette.text);
        let subtitle = ui.painter().layout_no_wrap(
            match album {
                Some(album) => format!("{} - {album}", now.subtitle),
                None => now.subtitle.clone(),
            },
            theme::regular(12.0),
            palette.secondary,
        );
        title.size().x.max(subtitle.size().x).min(text_width)
    };
    let info_rect = Rect::from_min_size(pos2(text_left, cy - 18.0), vec2(text_width, 36.0));

    let mut text_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(info_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text_ui.set_clip_rect(info_rect.intersect(ui.clip_rect()));
    text_ui.spacing_mut().item_spacing.y = 2.0;
    // A title with nowhere to go reads as plain text: only a real
    // destination earns the link's underline.
    let title_response = if now.album_id.is_some() || now.show_id.is_some() {
        theme::link(&mut text_ui, &now.title, theme::medium(14.0), palette.text)
    } else {
        theme::text(&mut text_ui, &now.title, theme::medium(14.0), palette.text)
    }
    .interact(drag_sense);
    if title_response.clicked() {
        if let Some(id) = &now.album_id {
            app.actions.push(Action::Open(Page::Album(id.clone())));
        } else if let Some(id) = &now.show_id {
            app.actions.push(Action::Open(Page::Show(id.clone())));
        }
    }
    let mut responses = vec![cover_response, title_response];
    text_ui.horizontal_top(|ui| {
        if now.artists.is_empty() {
            // An episode: the line under the title is the show's name, a
            // link only when the show's page exists.
            let response = if now.show_id.is_some() {
                theme::link(ui, &now.subtitle, theme::regular(12.0), palette.secondary)
            } else {
                theme::text(ui, &now.subtitle, theme::regular(12.0), palette.secondary)
            }
            .interact(drag_sense);
            if response.clicked()
                && let Some(id) = &now.show_id
            {
                app.actions.push(Action::Open(Page::Show(id.clone())));
            }
            responses.push(response);
        } else {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (index, artist) in now.artists.iter().enumerate() {
                if index > 0 {
                    theme::text(ui, ", ", theme::regular(12.0), palette.secondary);
                }
                let response = if artist.id.is_some() {
                    theme::link(ui, &artist.name, theme::regular(12.0), palette.secondary)
                } else {
                    theme::text(ui, &artist.name, theme::regular(12.0), palette.secondary)
                }
                .interact(drag_sense);
                if response.clicked()
                    && let Some(id) = &artist.id
                {
                    app.actions.push(Action::Open(Page::Artist(id.clone())));
                }
                responses.push(response);
            }
            if let Some(album) = album {
                theme::text(ui, " - ", theme::regular(12.0), palette.secondary);
                let response = if now.album_id.is_some() {
                    theme::link(ui, album, theme::regular(12.0), palette.secondary)
                } else {
                    theme::text(ui, album, theme::regular(12.0), palette.secondary)
                }
                .interact(drag_sense);
                if response.clicked()
                    && let Some(id) = &now.album_id
                {
                    app.actions.push(Action::Open(Page::Album(id.clone())));
                }
                responses.push(response);
            }
        }
    });
    // The heart and More share one outlined group after the words.
    let group_left = text_left + displayed_text_width + 14.0;
    let heart_x = group_left + GROUP_PADDING + 15.0;
    let more_x = if now.is_episode {
        heart_x
    } else {
        heart_x + 32.0
    };
    // An episode Spotify has given no item for has neither button, and no
    // empty frame.
    if !now.is_episode || song.is_some() {
        group(
            ui,
            &palette,
            Rect::from_min_max(
                pos2(group_left, cy - GROUP_HEIGHT / 2.0),
                pos2(more_x + 15.0 + GROUP_PADDING, cy + GROUP_HEIGHT / 2.0),
            ),
        );
    }
    song_more(app, ui, pos2(more_x, cy), song.as_ref());
    if responses
        .iter()
        .any(|response| response.drag_started_by(egui::PointerButton::Primary))
        && let Some(item) = &song
    {
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragTrack {
                title: item.name().to_string(),
                image: app.item_image(item, 64),
                items: vec![item.clone()],
                from: None,
                source_playlist: None,
                from_queue: false,
            },
        );
    }

    // The playing thing answers the same right-click menu as a table row,
    // from the cover or the words.
    if let Some(item) = &song {
        let context = app.editable_context_playlist();
        for response in &responses {
            fastframe_ui::Menu::new().show_context(response, |ui| {
                super::widgets::item_menu(ui, app, item, context.as_ref(), None)
            });
        }
    }

    if !now.is_episode && !util::is_local_file(&now.uri) {
        let saved = app.is_saved(&now.uri).unwrap_or(false);
        // A liked heart stays green under the pointer, like shuffle.
        let (icon, color, hover, tooltip) = if saved {
            (
                Icon::HeartFilled,
                palette.accent,
                palette.accent_hover,
                gettext(app.locale, "Add to playlist"),
            )
        } else {
            (
                Icon::Heart,
                palette.secondary,
                palette.text,
                gettext(app.locale, "Save to Liked Songs"),
            )
        };
        let heart_rect = Rect::from_center_size(pos2(heart_x, cy), Vec2::splat(30.0));
        let mut heart_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(heart_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        let response = theme::icon_button(&mut heart_ui, icon, 17.0, color, hover, &tooltip);
        let popup_id = egui::Id::unique(LIKED_POPUP_ID);
        let query_id = popup_id.with("query");
        let checks_id = popup_id.with("checks");
        // What the menu holds while open, dropped once it closes.
        let forget = |ui: &mut egui::Ui| {
            ui.data_mut(|data| {
                data.remove::<String>(query_id);
                data.remove::<PlaylistChecks>(checks_id);
            });
        };
        // A liked song's heart opens a checklist of Liked Songs and the
        // playlists, as Spotify's phone app does: checks change nothing
        // until Done, and a click outside drops them. The first click on a
        // song not yet liked still likes it at once (#792).
        match song.as_ref().filter(|_| saved) {
            None => {
                egui::Popup::close_id(ui.ctx(), popup_id);
                forget(ui);
                if response.clicked() {
                    app.actions.push(Action::ToggleSaved(now.uri.clone()));
                }
            }
            Some(item) => {
                let shown = fastframe_ui::Menu::new()
                    .id(popup_id)
                    .close_on_click_outside(true)
                    .show(&response, |menu| {
                        let ui = menu.ui();
                        let stored = ui.data(|data| data.get_temp::<String>(query_id));
                        let fresh = stored.is_none();
                        let mut query = stored.unwrap_or_default();
                        let mut checks = ui
                            .data(|data| data.get_temp::<PlaylistChecks>(checks_id))
                            .filter(|checks| checks.uri == item.uri())
                            .unwrap_or_else(|| {
                                let checks = PlaylistChecks::new(app, item);
                                if checks.has_unread() {
                                    app.actions
                                        .push(Action::FindInPlaylists(checks.uri.clone()));
                                }
                                checks
                            });
                        checks.learn(app);
                        let before = app.actions.len();
                        let field = super::widgets::playlist_picker(
                            ui,
                            app,
                            std::slice::from_ref(item),
                            &mut query,
                            Some(&mut checks),
                        );
                        if fresh {
                            field.request_focus();
                        }
                        super::widgets::picker_separator(ui, &palette);
                        let done = ui
                            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                                theme::pill_button(ui, &palette, &gettext(app.locale, "Done"), true)
                            })
                            .inner
                            .clicked();
                        if done {
                            if !checks.liked {
                                app.actions.push(Action::ToggleSaved(now.uri.clone()));
                            }
                            let changes = checks.changes(app, item);
                            app.actions.extend(changes);
                        }
                        ui.data_mut(|data| {
                            data.insert_temp(query_id, query);
                            data.insert_temp(checks_id, checks);
                        });
                        // Done or New playlist closes it.
                        if done || app.actions.len() > before {
                            menu.close();
                        }
                    });
                if shown.is_none() {
                    forget(ui);
                }
            }
        }
    }
}

/// The transport's button widths: icon buttons occupy icon size + 12; the
/// disc is 36.
const TRANSPORT_WIDTHS: [f32; 5] = [32.0, 32.0, 36.0, 32.0, 32.0];
const TRANSPORT_GAP: f32 = 4.0;
/// The room between the panel's edge and what it holds.
const BAR_INSET: f32 = 8.0;
/// The playing cover, inset in the panel.
const BAR_COVER: f32 = 50.0;
/// An outlined group of controls: its height, and the room inside its line.
const GROUP_HEIGHT: f32 = 38.0;
const GROUP_PADDING: f32 = 3.0;
/// What follows the song's words: the group of the heart and More.
const SONG_TOOLS: f32 = 14.0 + 2.0 * GROUP_PADDING + 62.0 + 8.0;

/// The outline and soft fill behind a group of controls.
fn group_shape(palette: &theme::Palette, rect: Rect) -> egui::Shape {
    egui::epaint::RectShape::new(
        rect,
        theme::BUTTON_RADIUS + 1,
        palette.text.gamma_multiply(0.035),
        theme::hairline(palette),
        egui::StrokeKind::Inside,
    )
    .into()
}

fn group(ui: &egui::Ui, palette: &theme::Palette, rect: Rect) {
    ui.painter().add(group_shape(palette, rect));
}

/// The transport's buttons from Shuffle to Repeat, centred in the bar.
fn transport_width() -> f32 {
    TRANSPORT_WIDTHS.iter().sum::<f32>() + TRANSPORT_GAP * 4.0
}

/// The id of the transport's `name` button, drawn in its cell without the
/// child Ui it once had: the id the child took from `ui` stays taken, so
/// the bar's later widgets keep theirs.
fn transport_id(ui: &mut egui::Ui, name: &'static str) -> egui::Id {
    ui.skip_ahead_auto_ids(1);
    ui.scope_id().with(("transport", name))
}

/// Whether the transport draws its loading spinner in place of play/pause.
/// A song already playing keeps its pause control while another play is
/// pending: a request queued behind a connecting engine must not take away
/// the control for what is sounding now.
pub(crate) fn transport_shows_spinner(loading: bool, pending: bool, playing: bool) -> bool {
    !playing && (loading || pending)
}

fn transport(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, region: Rect) {
    let palette = app.palette;
    // Everything here is placed with explicit rects, on the bar's one
    // centre line with the song and the tools.
    let cy = region.center().y;
    let enabled = now.is_some_and(|now| now.can_control) || app.is_connected();
    let playing = now.is_some_and(|now| now.playing);
    let loading = now.is_some_and(|now| now.loading);
    let shuffle = now.map_or_else(|| app.playing_context_shuffle(), |now| now.shuffle);
    let repeat = now.map(|now| now.repeat).unwrap_or_default();
    let dim = if enabled {
        palette.secondary
    } else {
        palette.dim
    };

    group(
        ui,
        &palette,
        Rect::from_center_size(
            pos2(region.center().x, cy),
            vec2(transport_width() + 2.0 * GROUP_PADDING, GROUP_HEIGHT + 4.0),
        ),
    );
    let widths = TRANSPORT_WIDTHS;
    let mut x = region.center().x - transport_width() / 2.0;
    let mut slot = |width: f32| {
        let rect = Rect::from_center_size(pos2(x + width / 2.0, cy), vec2(width, 40.0));
        x += width + TRANSPORT_GAP;
        rect
    };
    let centered = |ui: &mut egui::Ui, rect: Rect| {
        ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        )
    };
    let hidden = ui.opacity() == 0.0;

    let shuffle_color = if shuffle { palette.accent } else { dim };
    let id = transport_id(ui, "shuffle");
    let shuffle_button = theme::icon_button_in_cell(
        ui,
        id,
        slot(widths[0]),
        Icon::Shuffle,
        18.0,
        shuffle_color,
        if shuffle {
            palette.accent_hover
        } else {
            palette.text
        },
        hidden,
        &gettext(app.locale, "Shuffle"),
    );
    shuffle_button.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::CheckBox,
            ui.is_enabled(),
            shuffle,
            gettext(app.locale, "Shuffle"),
        )
    });
    if shuffle_button.clicked() {
        app.actions.push(Action::ToggleShuffle);
    }

    let id = transport_id(ui, "previous");
    if theme::icon_button_in_cell(
        ui,
        id,
        slot(widths[1]),
        Icon::SkipBackFilled,
        18.0,
        dim,
        palette.text,
        hidden,
        &gettext(app.locale, "Previous"),
    )
    .clicked()
    {
        app.actions.push(Action::Previous);
    }

    let disc = slot(widths[2]);
    if transport_shows_spinner(loading, app.any_play_pending(), playing) {
        let mut cell = centered(ui, disc);
        theme::button_spinner(
            &mut cell,
            36.0,
            palette.accent,
            palette.on_accent,
            &gettext(app.locale, "Loading…"),
        );
    } else {
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        let id = transport_id(ui, "play");
        if theme::filled_button_in_cell(
            ui,
            id,
            disc,
            icon,
            36.0,
            palette.accent,
            palette.accent_hover,
            palette.on_accent,
            &if playing {
                gettext(app.locale, "Pause")
            } else {
                gettext(app.locale, "Play")
            },
        )
        .clicked()
        {
            app.actions.push(Action::TogglePlay);
        }
    }

    let id = transport_id(ui, "next");
    if theme::icon_button_in_cell(
        ui,
        id,
        slot(widths[3]),
        Icon::SkipForwardFilled,
        18.0,
        dim,
        palette.text,
        hidden,
        &gettext(app.locale, "Next"),
    )
    .clicked()
    {
        app.actions.push(Action::Next);
    }

    let (repeat_icon, repeat_color, tooltip) = match repeat {
        RepeatMode::Off => (Icon::Repeat, dim, gettext(app.locale, "Repeat")),
        RepeatMode::Context => (
            Icon::Repeat,
            palette.accent,
            gettext(app.locale, "Repeat one"),
        ),
        RepeatMode::Track => (
            Icon::Repeat1,
            palette.accent,
            gettext(app.locale, "Repeat off"),
        ),
    };
    let id = transport_id(ui, "repeat");
    if theme::icon_button_in_cell(
        ui,
        id,
        slot(widths[4]),
        repeat_icon,
        18.0,
        repeat_color,
        if repeat == RepeatMode::Off {
            palette.text
        } else {
            palette.accent_hover
        },
        hidden,
        &tooltip,
    )
    .clicked()
    {
        app.actions.push(Action::CycleRepeat);
    }
}

/// The seek line along the bottom edge of the bar, the panel wide.
fn seek_line(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, bar: Rect) {
    let palette = app.palette;
    let (position, duration) = now
        .map(|now| (now.position_ms, now.duration_ms))
        .unwrap_or((0, 0));
    let fraction = if duration > 0 {
        position as f32 / duration as f32
    } else {
        0.0
    };
    // The id a child Ui once took stays taken, so the bar's later ids keep.
    ui.skip_ahead_auto_ids(1);
    // Narrow, the bar drops the times: the pointer says both.
    let short = !ui.data(|data| data.get_temp(times_id()).unwrap_or(false));
    match edge_slider(
        ui,
        &palette,
        egui::Id::unique("seek-slider"),
        &gettext(app.locale, "Playback position (%)"),
        fraction,
        bar,
        |at| {
            let time = util::format_duration_ms((at * duration as f32) as u32);
            if short {
                format!("{time} / {}", util::format_duration_ms(duration))
            } else {
                time
            }
        },
    ) {
        SliderEvent::Dragging(value) => app.seek_preview = Some(value),
        SliderEvent::Committed(value) => {
            app.seek_preview = None;
            if duration > 0 {
                app.actions
                    .push(Action::Seek((value * duration as f32) as u32));
            }
        }
        SliderEvent::None => {}
    }
}

/// The volume slider, shorter in a narrow window to leave room for the
/// tools beside it.
fn volume_width(window: f32) -> f32 {
    // Grows with the window, so the tools beside it never come and go as
    // it widens.
    ((window - 700.0) * 0.1).clamp(64.0, 92.0)
}

/// Whether one more icon button, to the left of those drawn, keeps clear of
/// the transport, which ends at `transport_right`.
fn tool_fits(ui: &egui::Ui, transport_right: f32) -> bool {
    let button = 18.0 + theme::ICON_BUTTON_PAD + 1.0;
    let left = ui.cursor().right() - button;
    left - transport_right >= 10.0
}

/// The controls at the bar's right end. Gives the format badge, which has a
/// tooltip but takes no clicks, when it is drawn.
fn extras(
    app: &mut App,
    ui: &mut egui::Ui,
    now: Option<&NowPlaying>,
    transport_right: f32,
) -> Option<egui::Response> {
    let palette = app.palette;
    ui.spacing_mut().item_spacing.x = 2.0;
    let tools = Group::start(ui);
    let volume = now
        .map(|now| now.volume_percent)
        .unwrap_or_else(|| crate::app::volume_to_percent(app.local.volume));
    let shown = match app.volume_preview {
        Some(fraction) => (fraction * 100.0).round() as u8,
        None => volume,
    };
    // Some remote devices, such as a phone playing over Bluetooth, refuse
    // volume changes from other apps: show their volume but don't offer to
    // change it.
    let adjustable = !app.soloist_waiting() && now.is_none_or(|now| now.can_set_volume);
    // The bar's last control, right of the volume, like Spotify's. It gives
    // way before anything else, once Listening activity has; **F** stays.
    let window = ui.ctx().content_rect().width();
    let beside = super::right_panel_fits(ui.ctx());
    let queue_open = (app.show_queue_panel && (beside || app.lyrics_fullscreen.is_some()))
        || matches!(app.page(), Page::Queue);
    let queue_button = theme::icon_button(
        ui,
        Icon::ListVideo,
        18.0,
        if queue_open {
            palette.accent
        } else {
            palette.secondary
        },
        palette.text,
        &gettext(app.locale, "Queue"),
    );
    // The songs queued by hand, counted on the button.
    let queued = app.manual_queue.len();
    if queued > 0 && ui.is_rect_visible(queue_button.rect) {
        let badge = Rect::from_center_size(
            queue_button.rect.right_top() + vec2(-6.0, 7.0),
            Vec2::splat(14.0),
        );
        ui.painter().rect_filled(badge, 5.0, palette.accent);
        ui.painter().text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            queued.min(99).to_string(),
            theme::semibold(9.5),
            palette.on_accent,
        );
    }
    if queue_button.clicked() {
        let action = super::queue_action(app, ui.ctx());
        app.actions.push(action);
    }
    // A dragged song dropped on the queue button queues it, same as the
    // "Add to queue" menu item.
    if let Some(track) = queue_button.dnd_release_payload::<DragTrack>() {
        app.actions.push(Action::QueueMany {
            songs: track
                .items
                .iter()
                .map(|item| (item.uri().to_string(), item.name().to_string()))
                .collect(),
        });
    }
    let remote = now.is_some_and(|now| !now.local) && !app.targets_own_soloist();
    // Playing elsewhere, the button shows that device's own icon.
    let icon = now
        .filter(|_| remote)
        .and_then(|now| now.device_kind.as_deref())
        .map_or(Icon::Speaker, super::devices::device_icon);
    let devices = theme::icon_button(
        ui,
        icon,
        18.0,
        if remote {
            palette.accent
        } else {
            palette.secondary
        },
        palette.text,
        &gettext(app.locale, "Connect to a device"),
    );
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique(super::devices::BUTTON_RECT_ID),
            devices.rect,
        )
    });
    if devices.clicked() {
        app.actions.push(Action::ToggleDevicesPopup);
    }
    if theme::icon_button(
        ui,
        Icon::Mic,
        18.0,
        if app.show_lyrics_panel && beside {
            palette.accent
        } else {
            palette.secondary
        },
        palette.text,
        &gettext(app.locale, "Lyrics"),
    )
    .clicked()
    {
        let action = super::lyrics_action(app, ui.ctx());
        app.actions.push(action);
    }
    tools.end(ui, &palette);
    let tools = Group::start(ui);
    ui.add_space(6.0);
    let controls = ui.add_enabled_ui(adjustable, |ui| {
        match thin_slider(
            ui,
            &palette,
            egui::Id::unique("volume-slider"),
            &gettext(app.locale, "Volume (%)"),
            shown as f32 / 100.0,
            volume_width(window),
            Some(0.05),
        ) {
            SliderEvent::Dragging(value) => {
                app.volume_preview = Some(value);
                app.actions
                    .push(Action::PreviewVolume((value * 100.0).round() as u8));
            }
            SliderEvent::Committed(value) => {
                app.volume_preview = None;
                app.actions
                    .push(Action::SetVolume((value * 100.0).round() as u8));
            }
            SliderEvent::None => {}
        }
        let volume_icon = match shown {
            0 => Icon::VolumeX,
            1..=33 => Icon::Volume,
            34..=66 => Icon::Volume1,
            _ => Icon::Volume2,
        };
        if theme::icon_button(
            ui,
            volume_icon,
            18.0,
            palette.secondary,
            palette.text,
            &if shown == 0 {
                gettext(app.locale, "Unmute")
            } else {
                gettext(app.locale, "Mute")
            },
        )
        .clicked()
        {
            app.actions.push(Action::ToggleMute);
        }
    });
    if !adjustable {
        ui.interact(
            controls.response.rect,
            egui::Id::unique("volume-fixed"),
            egui::Sense::hover(),
        )
        .on_hover_text(gettext(
            app.locale,
            "This device's volume can't be changed from Spotifast",
        ));
    }
    tools.end(ui, &palette);
    times(app, ui, now, transport_right);
    let tools = Group::start(ui);
    sleep_button(app, ui, now, transport_right);
    speed_button(app, ui, now, transport_right);
    // Full screen comes before Listening activity; **F** stays without it.
    if tool_fits(ui, transport_right) {
        let inside = app.lyrics_fullscreen.is_some();
        let (icon, tip) = if inside {
            (Icon::Shrink, gettext(app.locale, "Leave full screen (Esc)"))
        } else {
            (Icon::Expand, gettext(app.locale, "Full screen lyrics"))
        };
        if theme::icon_button(ui, icon, 18.0, palette.secondary, palette.text, &tip).clicked() {
            app.actions.push(Action::SetLyricsFullscreen(!inside));
        }
    }
    // The Listening activity button is the first to go in a narrow window,
    // so it never crowds the transport.
    if tool_fits(ui, transport_right)
        && theme::icon_button(
            ui,
            Icon::Users,
            18.0,
            if app.show_friends_panel {
                palette.accent
            } else {
                palette.secondary
            },
            palette.text,
            &gettext(app.locale, "Listening activity"),
        )
        .clicked()
    {
        app.actions.push(Action::ToggleFriendsPanel);
    }
    tools.end(ui, &palette);
    stream_badge(app, ui, now, transport_right)
}

/// A run of tools laid out from right to left, outlined together once the
/// last is drawn.
struct Group {
    shape: egui::layers::ShapeIdx,
    right: f32,
}

/// The room between two groups' outlines, their inner padding included.
const GROUP_GAP: f32 = 8.0 + 2.0 * GROUP_PADDING;

impl Group {
    fn start(ui: &egui::Ui) -> Self {
        Self {
            shape: ui.painter().add(egui::Shape::Noop),
            right: ui.cursor().right(),
        }
    }

    /// Outlines what was drawn since the start, and leaves room after it.
    fn end(self, ui: &mut egui::Ui, palette: &theme::Palette) {
        let left = ui.cursor().right() + ui.spacing().item_spacing.x;
        if self.right - left < 1.0 {
            return;
        }
        let cy = ui.max_rect().center().y;
        let rect = Rect::from_min_max(
            pos2(left - GROUP_PADDING, cy - GROUP_HEIGHT / 2.0),
            pos2(self.right + GROUP_PADDING, cy + GROUP_HEIGHT / 2.0),
        );
        ui.painter().set(self.shape, group_shape(palette, rect));
        ui.add_space(GROUP_GAP - ui.spacing().item_spacing.x);
    }
}

fn times_id() -> egui::Id {
    egui::Id::unique("player-bar-times")
}

/// The time played and the song's length, left of the volume, where there
/// is room for them.
fn times(app: &App, ui: &mut egui::Ui, now: Option<&NowPlaying>, transport_right: f32) {
    let shown = now.is_some_and(|now| {
        let palette = app.palette;
        let position = match app.seek_preview {
            Some(fraction) => (fraction * now.duration_ms as f32) as u32,
            None => now.position_ms,
        };
        let layout = |time: u32, color| {
            ui.painter()
                .layout_no_wrap(util::format_duration_ms(time), theme::regular(12.0), color)
        };
        let total = layout(now.duration_ms, palette.secondary);
        let played = layout(position, palette.text);
        // The first keeps the second's width, so the count never pushes.
        let column = total.size().x.max(played.size().x);
        let slash = 13.0;
        let width = 2.0 * column + slash;
        // The tools drawn after them keep their room first.
        let mut tools = 2.0 * 32.0 + GROUP_GAP;
        if now.local {
            tools += 32.0;
        }
        if app.speed_applies(now) {
            tools += SPEED_WIDTH;
        }
        if ui.cursor().right() - width - GROUP_GAP - tools - transport_right < 12.0 {
            return false;
        }
        let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
        let at = |galley: &std::sync::Arc<egui::Galley>, right: f32| {
            pos2(
                right - galley.size().x,
                rect.center().y - galley.size().y / 2.0,
            )
        };
        let painter = ui.painter();
        painter.galley(at(&total, rect.right()), total.clone(), palette.secondary);
        painter.galley(
            at(&played, rect.right() - column - slash),
            played.clone(),
            palette.text,
        );
        painter.text(
            pos2(rect.right() - column - slash / 2.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            "/",
            theme::regular(12.0),
            palette.dim,
        );
        ui.add_space(GROUP_GAP - ui.spacing().item_spacing.x);
        true
    });
    ui.data_mut(|data| data.insert_temp(times_id(), shown));
}

/// The playing episode's speed, and a menu to change it. Shown only while
/// the built-in player plays an episode, and only with room for it.
fn speed_button(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, transport_right: f32) {
    let Some(now) = now.filter(|now| app.speed_applies(now)) else {
        return;
    };
    let left = ui.cursor().right() - SPEED_WIDTH;
    if left - transport_right < TRANSPORT_GAP {
        return;
    }
    let palette = app.palette;
    let speed = app.playback_speed(now);
    let label = speed_label(speed);
    let tip = gettext(app.locale, "Playback speed");
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(SPEED_WIDTH, 24.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{tip}: {label}"))
    });
    let colour = if response.hovered() || response.has_focus() {
        palette.text
    } else if speed == 100 {
        palette.secondary
    } else {
        palette.accent
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        &label,
        theme::semibold(13.0),
        colour,
    );
    let response = response.on_hover_text(tip);
    fastframe_ui::Menu::new().show(&response, |menu| {
        for percent in crate::app::PODCAST_SPEEDS {
            let icon = (percent == speed).then_some(Icon::Check);
            if super::widgets::menu_item(menu, &palette, icon, &speed_label(percent)) {
                app.actions.push(Action::SetPodcastSpeed(percent));
            }
        }
    });
}

/// The sleep timer, offered while the built-in player plays here, and only
/// with room for it.
fn sleep_button(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, transport_right: f32) {
    let timer = app.mix.sleep();
    let here = now.filter(|now| now.local && !now.resuming && !app.settings.soloist_enabled);
    let Some(now) = here else {
        return;
    };
    let width = 18.0 + theme::ICON_BUTTON_PAD;
    let left = ui.cursor().right() - width;
    if left - transport_right < TRANSPORT_GAP {
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    let tip = match timer {
        Some(Sleep::At(at)) => {
            let left = at.saturating_duration_since(Instant::now());
            // The count in the tooltip is told by the minute.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
            let minutes = left.as_secs().div_ceil(60) as u32;
            ngettext(
                locale,
                // Translators: {count} is a number of minutes.
                "The music stops in {count} minute",
                "The music stops in {count} minutes",
                minutes,
            )
            .replace("{count}", &minutes.to_string())
        }
        Some(Sleep::EndOfSong) if now.is_episode => {
            gettext(locale, "Stops at the end of this episode").into_owned()
        }
        Some(Sleep::EndOfSong) => gettext(locale, "Stops at the end of this song").into_owned(),
        None => gettext(locale, "Sleep timer").into_owned(),
    };
    let colour = if timer.is_some() {
        palette.accent
    } else {
        palette.secondary
    };
    let response = theme::icon_button(ui, Icon::Moon, 18.0, colour, palette.text, &tip);
    let episode = now.is_episode;
    fastframe_ui::Menu::new().show(&response, |menu| {
        for minutes in SLEEP_MINUTES {
            let label = ngettext(locale, "{count} minute", "{count} minutes", minutes)
                .replace("{count}", &minutes.to_string());
            if super::widgets::menu_item(menu, &palette, None, &label) {
                let at = Instant::now() + std::time::Duration::from_secs(u64::from(minutes) * 60);
                app.actions.push(Action::SetSleepTimer(Some(Sleep::At(at))));
            }
        }
        let end = if episode {
            gettext(locale, "End of this episode")
        } else {
            gettext(locale, "End of this song")
        };
        let check = (timer == Some(Sleep::EndOfSong)).then_some(Icon::Check);
        if super::widgets::menu_item(menu, &palette, check, &end) {
            app.actions
                .push(Action::SetSleepTimer(Some(Sleep::EndOfSong)));
        }
        if timer.is_some()
            && super::widgets::menu_item(
                menu,
                &palette,
                Some(Icon::X),
                &gettext(locale, "Turn off the timer"),
            )
        {
            app.actions.push(Action::SetSleepTimer(None));
        }
    });
}

const SLEEP_MINUTES: [u32; 5] = [5, 15, 30, 45, 60];

/// "1×" or "1.5×".
fn speed_label(percent: u32) -> String {
    if percent.is_multiple_of(100) {
        format!("{}×", percent / 100)
    } else {
        format!("{}.{}×", percent / 100, percent / 10 % 10)
    }
}

const SPEED_WIDTH: f32 = 34.0;

fn stream_badge(
    app: &App,
    ui: &mut egui::Ui,
    now: Option<&NowPlaying>,
    transport_right: f32,
) -> Option<egui::Response> {
    let stream = now.and_then(|now| app.soloist_stream(&now.uri))?;
    let palette = app.palette;
    let colour = if stream.lossless() {
        palette.accent
    } else {
        palette.secondary
    };
    let font = theme::semibold(12.0);
    let galley = ui.painter().layout_no_wrap(stream.label(), font, colour);
    let padding = vec2(6.0, 2.0);
    let size = galley.size() + padding * 2.0;
    let left = ui.cursor().right() - size.x;
    if left - transport_right < TRANSPORT_GAP {
        return None;
    }
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0, colour),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + padding, galley, colour);
    Some(response.on_hover_text(stream_detail(
        app.locale,
        stream,
        app.settings.soloist_normalize,
    )))
}

fn stream_detail(
    locale: crate::i18n::Locale,
    stream: &crate::soloist::quality::Stream,
    normalize: bool,
) -> String {
    let mut lines = vec![format!(
        "{}: {}",
        gettext(locale, "Format"),
        if stream.lossless() {
            format!("{} ({})", stream.codec_name(), gettext(locale, "lossless"))
        } else {
            stream.codec_name()
        }
    )];
    if let Some(bits) = stream.bit_depth() {
        lines.push(format!("{}: {bits}-bit", gettext(locale, "Bit depth")));
    }
    lines.push(format!(
        "{}: {} kHz",
        gettext(locale, "Sample rate"),
        stream.khz()
    ));
    if stream.average_bitrate > 0 {
        lines.push(format!(
            "{}: {} kbps",
            gettext(locale, "Bitrate"),
            stream.kbps()
        ));
    }
    if stream.bitrate > 0 {
        lines.push(format!(
            "{}: {} kbps",
            gettext(locale, "Quality tier"),
            stream.bitrate / 1000
        ));
    }
    if !stream.sample_format.is_empty() {
        lines.push(format!(
            "{}: {}",
            gettext(locale, "Decoded as"),
            stream.sample_format
        ));
    }
    if !stream.output.is_empty() {
        lines.push(format!("{}: {}", gettext(locale, "Output"), stream.output));
    }
    let normalization = match stream.gain_db {
        _ if !normalize => gettext(locale, "Off").into_owned(),
        Some(gain) => format!("{} ({gain:+.1} dB)", stream.normalization),
        None if stream.normalization.is_empty() => gettext(locale, "On").into_owned(),
        None => stream.normalization.clone(),
    };
    lines.push(format!(
        "{}: {normalization}",
        gettext(locale, "Normalization")
    ));
    lines.join("\n")
}

#[cfg(test)]
mod player_bar_tint_tests {
    use super::*;
    use crate::theme::Palette;

    /// Run one frame at `time` and report the bar's actual fill.
    fn frame(ctx: &egui::Context, time: f64, panel: Color32, tint: Option<Color32>) -> Color32 {
        let mut fill = Color32::PLACEHOLDER;
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| fill = eased_fill(ui.ctx(), panel, tint),
        );
        output.textures_delta.clear();
        fill
    }

    #[test]
    fn a_song_without_art_preserves_translucent_panel() {
        for panel in [
            Palette::dark().panel,
            Palette::light().panel,
            Color32::from_rgba_unmultiplied(80, 120, 180, 128),
        ] {
            let ctx = egui::Context::default();
            assert_eq!(frame(&ctx, 0.0, panel, None), panel);
            let art = Color32::from_rgb(200, 40, 90);
            frame(&ctx, 0.1, panel, Some(art));
            frame(&ctx, 0.8, panel, Some(art));
            assert_eq!(frame(&ctx, 0.9, panel, None).a(), panel.a());
            assert_eq!(frame(&ctx, 1.6, panel, None), panel);
        }
    }

    #[test]
    fn the_first_frame_shows_the_tint_without_fading_in() {
        let ctx = egui::Context::default();
        let panel = Palette::dark().panel;
        let art = Color32::from_rgb(200, 40, 90);
        assert_eq!(
            frame(&ctx, 0.0, panel, Some(art)),
            super::super::blend(panel, art, TINT_STRENGTH)
        );
    }

    #[test]
    fn first_art_after_an_untinted_frame_fades_in() {
        let ctx = egui::Context::default();
        let panel = Palette::dark().panel;
        let art = Color32::from_rgb(220, 140, 160);
        let target = super::super::blend(panel, art, TINT_STRENGTH);
        let fade = f64::from(TINT_FADE_SECONDS);

        assert_eq!(frame(&ctx, 0.0, panel, None), panel);
        assert_eq!(frame(&ctx, 0.1, panel, Some(art)), panel);
        let middle = frame(&ctx, 0.1 + fade / 2.0, panel, Some(art));
        assert_ne!(middle, panel);
        assert_ne!(middle, target);
        assert_eq!(frame(&ctx, 0.1 + fade, panel, Some(art)), target);
    }

    #[test]
    fn changing_songs_mid_fade_continues_from_the_visible_colour() {
        let ctx = egui::Context::default();
        let panel = Palette::dark().panel;
        let first = Color32::from_rgb(20, 40, 60);
        let second = Color32::from_rgb(220, 140, 160);
        let third = Color32::from_rgb(40, 230, 30);
        let first_fill = super::super::blend(panel, first, TINT_STRENGTH);
        let second_fill = super::super::blend(panel, second, TINT_STRENGTH);
        let third_fill = super::super::blend(panel, third, TINT_STRENGTH);
        let fade = f64::from(TINT_FADE_SECONDS);

        assert_eq!(frame(&ctx, 0.0, panel, Some(first)), first_fill);
        assert_eq!(frame(&ctx, 0.05, panel, Some(second)), first_fill);
        let middle = frame(&ctx, 0.2, panel, Some(second));
        assert_ne!(middle, first_fill);
        assert_ne!(middle, second_fill);
        assert_eq!(frame(&ctx, 0.2, panel, Some(third)), middle);
        assert_ne!(frame(&ctx, 0.2 + fade / 2.0, panel, Some(third)), middle);
        assert_eq!(frame(&ctx, 0.2 + fade, panel, Some(third)), third_fill);
    }

    #[test]
    fn a_new_session_does_not_reuse_the_previous_tint() {
        let ctx = egui::Context::default();
        let panel = Palette::dark().panel;
        let first = Color32::from_rgb(20, 40, 60);
        let second = Color32::from_rgb(220, 140, 160);
        let next_session = Color32::from_rgb(40, 230, 30);

        frame(&ctx, 0.0, panel, Some(first));
        frame(&ctx, 0.1, panel, Some(second));
        assert_ne!(
            frame(&ctx, 0.2, panel, Some(second)),
            super::super::blend(panel, second, TINT_STRENGTH)
        );

        end_tint_session(&ctx);
        assert_eq!(
            frame(&ctx, 0.21, panel, Some(next_session)),
            super::super::blend(panel, next_session, TINT_STRENGTH)
        );

        end_tint_session(&ctx);
        assert_eq!(frame(&ctx, 0.22, panel, None), panel);
    }

    /// However light or dark the cover or the theme's accent, the
    /// visualizer's colours stay in the band the theme's text reads against,
    /// and keep their hue.
    #[test]
    fn visualizer_colours_stay_behind_the_words() {
        let luminance = |colour: Color32| {
            let linear = egui::Rgba::from(colour);
            0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b()
        };
        for base in [
            Color32::from_rgb(255, 240, 80),
            Color32::from_rgb(20, 30, 90),
            Color32::WHITE,
            Color32::BLACK,
            Color32::from_rgb(30, 215, 96),
        ] {
            let art = [[base.r(), base.g(), base.b()]];
            for (art, accent) in [(Some(&art[..]), Color32::RED), (None, base)] {
                for colour in vis_colours(art, accent, true) {
                    assert!(
                        luminance(colour) <= DARK_CEILING + 0.01,
                        "{base:?} on dark: {colour:?}"
                    );
                }
                for colour in vis_colours(art, accent, false) {
                    assert!(
                        (LIGHT_FLOOR - 0.01..=LIGHT_CEILING + 0.01).contains(&luminance(colour)),
                        "{base:?} on light: {colour:?}"
                    );
                }
            }
        }
        // A yellow cover stays yellow, only deeper.
        let low = vis_colours(Some(&[[255, 240, 80]]), Color32::RED, true)[0];
        assert!(low.r() > low.b() && low.g() > low.b(), "{low:?}");
    }

    /// With colour from album art the bars take the cover's own colours,
    /// its accent at the bass and its last colour at the treble, and a grey
    /// cover's bars stay grey. Without, they turn the theme's accent.
    #[test]
    fn visualizer_sweeps_across_the_covers_colours() {
        let art = [[200, 40, 40], [40, 200, 60], [40, 40, 200]];
        let colours = vis_colours(Some(&art), Color32::WHITE, true);
        assert_eq!(colours.len(), 3);
        let [red, green, blue] = [colours[0], colours[1], colours[2]];
        assert!(red.r() > red.g() && red.r() > red.b(), "{red:?}");
        assert!(green.g() > green.r() && green.g() > green.b(), "{green:?}");
        assert!(blue.b() > blue.r() && blue.b() > blue.g(), "{blue:?}");
        assert_eq!(swept(&colours, 0.0), red);
        assert_eq!(swept(&colours, 0.5), green);
        assert_eq!(swept(&colours, 1.0), blue);
        assert_eq!(swept(&colours[..1], 0.7), red);

        let spread = |c: Color32| c.r().max(c.g()).max(c.b()) - c.r().min(c.g()).min(c.b());
        for cover in [[150, 140, 140], [40, 20, 8]] {
            let grey = vis_colours(Some(&[cover]), Color32::RED, true)[0];
            assert!(spread(grey) < 4, "{cover:?} stays grey: {grey:?}");
        }
        // A grey accent gives the bass to the cover's hue.
        let colours = vis_colours(
            Some(&[[150, 140, 140], [200, 40, 40]]),
            Color32::WHITE,
            true,
        );
        assert!(colours[0].r() > colours[0].g() * 2, "{colours:?}");
        assert!(spread(colours[1]) < 24, "{colours:?}");

        let accent = Color32::from_rgb(30, 215, 96);
        assert_eq!(vis_colours(None, accent, true).len(), 2);
    }
}

#[cfg(test)]
mod transport_tests {
    use super::transport_shows_spinner;

    /// A restored song that is already playing keeps its pause control
    /// while a play waits for the engine (#1324).
    #[test]
    fn a_playing_song_keeps_its_pause_button_while_a_play_is_pending() {
        assert!(!transport_shows_spinner(false, true, true));
        assert!(transport_shows_spinner(false, true, false));
        assert!(!transport_shows_spinner(true, false, true));
        assert!(transport_shows_spinner(true, false, false));
    }
}
