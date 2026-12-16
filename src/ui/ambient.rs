//! The light that moves behind the panels while music plays, and the theme
//! that takes its colours from the playing cover.
//!
//! The light is a few soft shapes painted on the window under the panels,
//! which turn slightly translucent so it shows through them. Each shape is
//! a small mesh of a few hundred triangles whose colour fades to nothing
//! at its edge, so no blur pass or shader is needed. It moves slowly and
//! redraws at a low rate, less out of focus, and holds still with reduced
//! motion.

use std::time::Duration;

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, Context, Id, Pos2, Rect, pos2, vec2};

use crate::app::App;
use crate::settings::AmbientLight;
use crate::theme::Palette;

/// How long the light takes to rise when music starts and to fade when it
/// stops.
const FADE_SECONDS: f32 = 1.2;
/// How opaque the panels stay at full light, so pages stay readable.
const PANEL_OPACITY: f32 = 0.9;
/// How much of the player bar's fill gives way to the light.
const PLAYER_BAR_CLEAR: f32 = 0.7;
/// Segments around each glow, and rings from its centre to its edge.
const SEGMENTS: usize = 40;
const RINGS: usize = 5;
/// Columns along each aurora ribbon.
const COLUMNS: usize = 48;

fn strength_id() -> Id {
    Id::unique("ambient-light-strength")
}

/// How strong the light is this frame, from 0 (none) to 1, as [`begin`]
/// set it.
pub fn strength(ctx: &Context) -> f32 {
    ctx.data(|data| data.get_temp(strength_id())).unwrap_or(0.0)
}

/// The colour the player bar fills with under the light.
pub fn player_bar_fill(ctx: &Context, fill: Color32) -> Color32 {
    let strength = strength(ctx);
    if strength > 0.0 {
        fill.gamma_multiply(1.0 - PLAYER_BAR_CLEAR * strength)
    } else {
        fill
    }
}

/// Works out this frame's light and returns the palette the frame draws
/// with: the cover's colours under the dynamic theme, and panels that let
/// the light through. The caller puts the app's own palette back after
/// the frame.
pub fn begin(app: &mut App, ctx: &Context) -> Palette {
    let now = app.now_playing();
    let playing = now.as_ref().is_some_and(|now| now.playing);
    // Ask for the cover's colours, which arrive in a later frame.
    if app.settings.ambient_light != AmbientLight::Off || app.settings.dynamic_theme {
        let url = now.and_then(|now| now.art_small.or(now.art_url));
        let _ = app.tint_for(url.as_deref());
    }
    let on = app.settings.ambient_light != AmbientLight::Off && playing;
    let strength = crate::motion::toggle(ctx, strength_id().with("eased"), on, FADE_SECONDS);
    ctx.data_mut(|data| data.insert_temp(strength_id(), strength));
    let mut palette = app.palette;
    if app.settings.dynamic_theme
        && let Some(cover) = cover_colors(app).first()
    {
        palette = themed(palette, eased(ctx, "theme", *cover));
    }
    // egui's own widgets and the shared components take the same accent.
    let applied = (
        palette.accent,
        palette.panel,
        app.palette.window,
        app.palette.dark,
    );
    let applied_id = Id::unique("ambient-applied-palette");
    if ctx.data(|data| data.get_temp(applied_id)) != Some(applied) {
        ctx.data_mut(|data| data.insert_temp(applied_id, applied));
        crate::theme::apply(ctx, &palette);
    }
    if strength > 0.0 {
        let opacity = 1.0 - (1.0 - PANEL_OPACITY) * strength;
        palette.panel = palette.panel.gamma_multiply(opacity);
        if on && !app.motion.reduced() {
            let every = match app.budget {
                crate::power::Budget::Normal => Some(50),
                crate::power::Budget::Saver => Some(100),
                crate::power::Budget::Background => None,
            };
            if let Some(ms) = every {
                ctx.request_repaint_after(Duration::from_millis(ms));
            }
        }
    }
    palette
}

/// The playing cover's colours, the most striking first, or none while
/// nothing with art plays or its colours are still being read.
fn cover_colors(app: &App) -> Vec<Color32> {
    let Some(now) = app.now_playing() else {
        return Vec::new();
    };
    let Some(url) = now.art_small.or(now.art_url) else {
        return Vec::new();
    };
    app.art_colors(&url)
        .iter()
        .map(|[r, g, b]| Color32::from_rgb(*r, *g, *b))
        .collect()
}

/// Moves a colour towards `target` over a second, so a new song's colours
/// arrive gently.
fn eased(ctx: &Context, name: &'static str, target: Color32) -> Color32 {
    let [r, g, b, _] = target.to_array();
    let channel = |axis: &'static str, value: u8| {
        ctx.animate_value_with_time(
            Id::unique(("ambient-eased", name, axis)),
            f32::from(value),
            crate::motion::seconds(ctx, 1.0),
        )
        .round() as u8
    };
    Color32::from_rgb(channel("r", r), channel("g", g), channel("b", b))
}

/// Relative luminance, from 0 for black to 1 for white.
fn luminance(color: Color32) -> f32 {
    let rgba = egui::Rgba::from(color);
    0.2126 * rgba.r() + 0.7152 * rgba.g() + 0.0722 * rgba.b()
}

/// `color` lightened on a dark palette, or darkened on a light one, until
/// text and icons in it stand out from the panels.
fn readable(color: Color32, dark: bool) -> Color32 {
    let (towards, limit) = if dark {
        (Color32::WHITE, 0.28)
    } else {
        (Color32::BLACK, 0.18)
    };
    let mut out = color;
    for step in 1..=10 {
        let ok = if dark {
            luminance(out) >= limit
        } else {
            luminance(out) <= limit
        };
        if ok {
            break;
        }
        out = super::blend(color, towards, step as f32 * 0.08);
    }
    out
}

/// `color` with enough saturation and brightness to stand as an accent: a
/// cover's muddy brown becomes a clear orange, and on a light palette a pale
/// colour deepens.
fn vivid(color: Color32, dark: bool) -> Color32 {
    let mut hsva = egui::ecolor::Hsva::from(color);
    hsva.s = hsva.s.clamp(0.45, 0.9);
    hsva.v = if dark {
        hsva.v.max(0.85)
    } else {
        hsva.v.min(0.6)
    };
    readable(Color32::from(hsva), dark)
}

/// `palette` with the cover's colour as its accent and a trace of it in
/// the window and panels.
pub fn themed(palette: Palette, cover: Color32) -> Palette {
    let accent = vivid(cover, palette.dark);
    let on_accent = if luminance(accent) > 0.4 {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let towards_text = if palette.dark {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    Palette {
        accent,
        accent_hover: super::blend(accent, towards_text, 0.12),
        on_accent,
        window: super::blend(palette.window, cover, 0.05),
        panel: super::blend(palette.panel, cover, 0.06),
        ..palette
    }
}

/// Colours for the light: the cover's, made bright enough to glow, or
/// the accent and its neighbours when the cover has none.
fn light_colors(app: &App, palette: &Palette) -> [Color32; 3] {
    let cover = cover_colors(app);
    let pick = |index: usize, fallback: Color32| {
        cover
            .get(index)
            .or_else(|| cover.first())
            .copied()
            .unwrap_or(fallback)
    };
    let accent = palette.accent;
    let glow = |color: Color32| vivid(color, true);
    [
        glow(pick(0, accent)),
        glow(pick(
            1,
            super::blend(accent, Color32::from_rgb(40, 90, 220), 0.6),
        )),
        glow(pick(
            2,
            super::blend(accent, Color32::from_rgb(200, 60, 160), 0.6),
        )),
    ]
}

/// Paints the light over the window's fill in `rect`, behind the panels.
pub fn paint(app: &App, ui: &egui::Ui, rect: Rect) {
    let strength = strength(ui.ctx());
    if strength <= 0.0 {
        return;
    }
    let palette = app.palette;
    let colors = light_colors(app, &palette);
    let time = if app.motion.reduced() {
        0.0
    } else {
        ui.input(|input| input.time) as f32
    };
    // A light theme washes out under strong colour.
    let alpha = strength * if palette.dark { 0.45 } else { 0.3 };
    let mut mesh = Mesh::default();
    match app.settings.ambient_light {
        AmbientLight::Off => return,
        AmbientLight::Glow => glow_shapes(&mut mesh, rect, time, colors, alpha),
        AmbientLight::Aurora => aurora_shapes(&mut mesh, rect, time, colors, alpha),
        AmbientLight::Breathe => breathe_shapes(&mut mesh, rect, time, colors, alpha),
    }
    ui.painter().add(mesh);
}

/// A point that drifts around `(x, y)` (fractions of `rect`) on a slow
/// loop `period` seconds long.
fn drift(rect: Rect, x: f32, y: f32, time: f32, period: f32, phase: f32) -> Pos2 {
    let turn = std::f32::consts::TAU * (time / period + phase);
    pos2(
        rect.left() + rect.width() * (x + 0.12 * turn.cos()),
        rect.top() + rect.height() * (y + 0.10 * (turn * 1.3).sin()),
    )
}

/// Glow: three wide pools of the cover's colours drifting under the
/// panels, the look most players use.
fn glow_shapes(mesh: &mut Mesh, rect: Rect, time: f32, colors: [Color32; 3], alpha: f32) {
    let size = rect.width().max(rect.height());
    let spots = [
        (0.18, 0.20, 29.0, 0.0, 0.62),
        (0.82, 0.30, 37.0, 0.35, 0.55),
        (0.50, 0.92, 43.0, 0.7, 0.6),
    ];
    for ((x, y, period, phase, reach), color) in spots.into_iter().zip(colors) {
        let center = drift(rect, x, y, time, period, phase);
        glow(
            mesh,
            center,
            vec2(size * reach, size * reach * 0.75),
            color,
            alpha,
        );
    }
}

/// Aurora: three ribbons of colour that wave slowly across the top of the
/// window.
fn aurora_shapes(mesh: &mut Mesh, rect: Rect, time: f32, colors: [Color32; 3], alpha: f32) {
    let bands = [
        (0.10, 0.22, 0.9, 0.0),
        (0.24, 0.18, 1.3, 2.1),
        (0.40, 0.14, 0.7, 4.2),
    ];
    for ((y, thickness, waves, phase), color) in bands.into_iter().zip(colors) {
        ribbon(
            mesh,
            rect,
            rect.top() + rect.height() * y,
            rect.height() * thickness,
            waves,
            time * 0.12 + phase,
            color,
            alpha * 0.9,
        );
    }
    // A low pool keeps the player bar in the same light.
    glow(
        mesh,
        pos2(rect.center().x, rect.bottom()),
        vec2(rect.width() * 0.6, rect.height() * 0.3),
        colors[0],
        alpha * 0.6,
    );
}

/// Breathe: one large light under the player bar and one above the page
/// that swell and settle slowly, like breathing.
fn breathe_shapes(mesh: &mut Mesh, rect: Rect, time: f32, colors: [Color32; 3], alpha: f32) {
    let breath = 0.5 + 0.5 * (std::f32::consts::TAU * time / 7.0).sin();
    let size = rect.width().max(rect.height());
    glow(
        mesh,
        pos2(rect.center().x, rect.bottom()),
        vec2(size * (0.55 + 0.1 * breath), size * (0.3 + 0.06 * breath)),
        colors[0],
        alpha * (0.7 + 0.3 * breath),
    );
    glow(
        mesh,
        pos2(rect.left() + rect.width() * 0.3, rect.top()),
        vec2(size * (0.4 + 0.08 * (1.0 - breath)), size * 0.25),
        colors[1],
        alpha * (0.5 + 0.3 * (1.0 - breath)),
    );
}

fn faded(color: Color32, alpha: f32) -> Color32 {
    let [r, g, b, _] = color.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, (alpha.clamp(0.0, 1.0) * 255.0) as u8)
}

/// An elliptical pool of `color` around `center` with `radius` on each
/// axis, strongest in the middle and gone at its edge.
fn glow(mesh: &mut Mesh, center: Pos2, radius: egui::Vec2, color: Color32, alpha: f32) {
    let first = mesh.vertices.len() as u32;
    mesh.vertices.push(Vertex {
        pos: center,
        uv: WHITE_UV,
        color: faded(color, alpha),
    });
    for ring in 1..=RINGS {
        let t = ring as f32 / RINGS as f32;
        // Smooth falloff: steep near the edge, so the pool has no rim.
        let fall = (1.0 - t) * (1.0 - t);
        for segment in 0..SEGMENTS {
            let angle = std::f32::consts::TAU * segment as f32 / SEGMENTS as f32;
            mesh.vertices.push(Vertex {
                pos: center + vec2(angle.cos() * radius.x, angle.sin() * radius.y) * t,
                uv: WHITE_UV,
                color: faded(color, alpha * fall),
            });
        }
    }
    let at =
        |ring: usize, segment: usize| first + 1 + (ring * SEGMENTS + segment % SEGMENTS) as u32;
    for segment in 0..SEGMENTS {
        mesh.add_triangle(first, at(0, segment), at(0, segment + 1));
    }
    for ring in 0..RINGS - 1 {
        for segment in 0..SEGMENTS {
            let [a, b] = [at(ring, segment), at(ring, segment + 1)];
            let [c, d] = [at(ring + 1, segment), at(ring + 1, segment + 1)];
            mesh.add_triangle(a, c, b);
            mesh.add_triangle(b, c, d);
        }
    }
}

/// A band of `color` across `rect` whose middle follows a slow wave
/// around `y`, solid along its middle and gone at both edges.
#[expect(clippy::too_many_arguments, reason = "the band's own shape")]
fn ribbon(
    mesh: &mut Mesh,
    rect: Rect,
    y: f32,
    thickness: f32,
    waves: f32,
    phase: f32,
    color: Color32,
    alpha: f32,
) {
    let first = mesh.vertices.len() as u32;
    for column in 0..=COLUMNS {
        let t = column as f32 / COLUMNS as f32;
        let x = rect.left() + rect.width() * t;
        let angle = std::f32::consts::TAU * (t * waves) + phase;
        let middle = y + thickness * 0.6 * angle.sin();
        let half = thickness * (0.75 + 0.25 * (angle * 0.7).cos());
        // Fade towards the window's sides too.
        let side = (std::f32::consts::PI * t).sin();
        for (offset, strength) in [(-half, 0.0), (0.0, alpha * side), (half, 0.0)] {
            mesh.vertices.push(Vertex {
                pos: pos2(x, middle + offset),
                uv: WHITE_UV,
                color: faded(color, strength),
            });
        }
    }
    for column in 0..COLUMNS as u32 {
        let here = first + column * 3;
        let next = here + 3;
        for row in 0..2 {
            mesh.add_triangle(here + row, next + row, here + row + 1);
            mesh.add_triangle(here + row + 1, next + row, next + row + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dark_cover_is_lightened_until_it_reads_on_dark_panels() {
        let navy = Color32::from_rgb(10, 14, 60);
        assert!(luminance(navy) < 0.28);
        assert!(luminance(readable(navy, true)) >= 0.28);
        let pale = Color32::from_rgb(240, 236, 200);
        assert!(luminance(readable(pale, false)) <= 0.18);
        // A colour that already reads is kept.
        let green = Color32::from_rgb(30, 215, 96);
        assert_eq!(readable(green, true), green);
    }

    #[test]
    fn a_muddy_cover_becomes_a_clear_accent() {
        let brown = Color32::from_rgb(90, 70, 50);
        let accent = egui::ecolor::Hsva::from(vivid(brown, true));
        assert!(accent.s >= 0.44 && accent.v >= 0.84, "{accent:?}");
    }

    #[test]
    fn the_dynamic_theme_keeps_text_readable_on_its_accent() {
        for cover in [
            Color32::from_rgb(250, 240, 120),
            Color32::from_rgb(20, 20, 90),
            Color32::from_rgb(200, 30, 30),
        ] {
            for base in [Palette::dark(), Palette::light()] {
                let themed = themed(base, cover);
                let gap = (luminance(themed.accent) - luminance(themed.on_accent)).abs();
                assert!(gap > 0.35, "{cover:?} on {}", base.dark);
                assert_eq!(themed.text, base.text);
            }
        }
    }

    #[test]
    fn each_light_is_a_small_mesh_that_fades_out_at_its_edges() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0));
        let colors = [Color32::RED, Color32::GREEN, Color32::BLUE];
        for paint in [glow_shapes, aurora_shapes, breathe_shapes] {
            let mut mesh = Mesh::default();
            paint(&mut mesh, rect, 12.5, colors, 0.5);
            assert!(mesh.is_valid());
            // Cheap to draw: a few thousand triangles at most.
            assert!(mesh.indices.len() / 3 < 3_000, "{}", mesh.indices.len() / 3);
            assert!(mesh.vertices.iter().any(|vertex| vertex.color.a() == 0));
            assert!(mesh.vertices.iter().all(|vertex| vertex.color.a() <= 128));
        }
    }
}
