//! The "Cover colour" theme: the window, the panels, the fills and the accent
//! take the playing cover's hue.

use egui::{Color32, Context, Id};

use crate::app::App;
use crate::theme::Palette;

fn cover_id() -> Id {
    Id::unique("cover-theme-colors")
}

/// The palette this frame draws with: the app's own, with the cover's colours
/// under the dynamic theme. The caller puts the app's own palette back after
/// the frame.
pub fn begin(app: &mut App, ctx: &Context) -> Palette {
    let now = app.now_playing();
    let url = now.and_then(|now| now.art_small.or(now.art_url));
    // Ask for the cover's colours, which arrive in a later frame.
    if app.settings.dynamic_theme {
        let _ = app.tint_for(url.as_deref());
    }
    let cover = remember_cover(ctx, url.as_deref().map(|url| app.art_colors(url)));
    let base = app.palette;
    let target = match cover.first() {
        Some(color) if app.settings.dynamic_theme => themed(base, *color),
        _ => base,
    };
    let palette = cross_fade(ctx, base, target);
    // egui's own widgets and the shared components take the same accent.
    let applied = (palette.accent, palette.panel, base.window, base.dark);
    let applied_id = Id::unique("cover-theme-applied");
    if ctx.data(|data| data.get_temp(applied_id)) != Some(applied) {
        ctx.data_mut(|data| data.insert_temp(applied_id, applied));
        crate::theme::apply(ctx, &palette);
    }
    palette
}

/// The playing cover's colours that have a hue, the most striking first.
/// `colors` is `None` while nothing with art plays, and empty while a new
/// cover's colours are still being read, when the last cover's are kept so
/// the interface never passes through its own accent between two songs. A
/// cover in black and white has no hue and leaves the interface its own.
fn remember_cover(ctx: &Context, colors: Option<&[[u8; 3]]>) -> Vec<Color32> {
    match colors {
        Some([]) => ctx
            .data(|data| data.get_temp(cover_id()))
            .unwrap_or_default(),
        colors => {
            let hues: Vec<Color32> = colors
                .unwrap_or_default()
                .iter()
                .filter(|rgb| crate::images::has_hue(**rgb))
                .map(|[r, g, b]| Color32::from_rgb(*r, *g, *b))
                .collect();
            ctx.data_mut(|data| data.insert_temp(cover_id(), hues.clone()));
            hues
        }
    }
}

/// Every colour the cover tints moves towards `target` together over
/// [`crate::motion::COLOR`]. A change of the palette underneath, such as
/// light to dark, has its own reveal, so it lands at once.
fn cross_fade(ctx: &Context, base: Palette, target: Palette) -> Palette {
    let id = Id::unique(("cover-theme-tint", base.dark, base.accent, base.panel));
    let fade = |name: &'static str, color: Color32| {
        crate::motion::tween_color(ctx, id.with(name), color, crate::motion::COLOR)
    };
    let accent = fade("accent", target.accent);
    Palette {
        accent,
        accent_hover: fade("accent-hover", target.accent_hover),
        on_accent: if accent == base.accent {
            base.on_accent
        } else {
            on_accent(accent)
        },
        window: fade("window", target.window),
        panel: fade("panel", target.panel),
        surface: fade("surface", target.surface),
        surface_hover: fade("surface-hover", target.surface_hover),
        surface_active: fade("surface-active", target.surface_active),
        outline: fade("outline", target.outline),
        overlay: fade("overlay", target.overlay),
        text: fade("text", target.text),
        secondary: fade("secondary", target.secondary),
        dim: fade("dim", target.dim),
        ..target
    }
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
    let [r, g, b, _] = color.to_array();
    // A grey has no hue to strengthen: saturating it would invent a red one.
    if !crate::images::has_hue([r, g, b]) {
        return readable(color, dark);
    }
    let mut hsva = egui::ecolor::Hsva::from(color);
    hsva.s = hsva.s.clamp(0.45, 0.9);
    hsva.v = if dark {
        hsva.v.max(0.85)
    } else {
        hsva.v.min(0.6)
    };
    readable(Color32::from(hsva), dark)
}

/// How much of the cover's hue the text takes.
const TEXT_TINT: f32 = 0.06;

/// `palette` in the cover's hue: its accent, and every surface in steps of
/// that hue, the window darkest on a dark palette, the panel a step lighter
/// and fills lighter again; on a light one, pale tints in the same order as
/// its greys. Text turns a little warm or cool with it.
pub fn themed(palette: Palette, cover: Color32) -> Palette {
    let accent = vivid(cover, palette.dark);
    let towards_text = if palette.dark {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    // Hue and saturation as they look: the cover's gamma-encoded channels,
    // not linear light.
    let [r, g, b, _] = cover.to_array().map(|channel| f32::from(channel) / 255.0);
    let (hue, saturation, _) = egui::ecolor::hsv_from_rgb([r, g, b]);
    let saturation = saturation.clamp(0.4, 0.75);
    // A surface's saturation, as a share of the cover's, and its value.
    let tone = |share: f32, value: f32| {
        let [r, g, b] = egui::ecolor::rgb_from_hsv((hue, saturation * share, value))
            .map(|channel| (channel * 255.0).round() as u8);
        Color32::from_rgb(r, g, b)
    };
    // window, panel, surface, hover, active, outline, overlay
    let steps: [(f32, f32); 7] = if palette.dark {
        [
            (1.0, 0.07),
            (0.9, 0.125),
            (0.8, 0.19),
            (0.75, 0.23),
            (0.7, 0.25),
            (0.75, 0.21),
            (0.8, 0.19),
        ]
    } else {
        [
            (0.14, 0.935),
            (0.05, 1.0),
            (0.13, 0.95),
            (0.14, 0.93),
            (0.11, 0.915),
            (0.14, 0.92),
            (0.07, 1.0),
        ]
    };
    let [
        window,
        panel,
        surface,
        surface_hover,
        surface_active,
        outline,
        overlay,
    ] = steps.map(|(share, value)| tone(share, value));
    let text = |color: Color32| super::blend(color, accent, TEXT_TINT);
    Palette {
        accent,
        accent_hover: super::blend(accent, towards_text, 0.12),
        on_accent: on_accent(accent),
        window,
        panel,
        surface,
        surface_hover,
        surface_active,
        outline,
        overlay,
        text: text(palette.text),
        secondary: text(palette.secondary),
        dim: text(palette.dim),
        ..palette
    }
}

/// Black or white, whichever reads on `accent`.
fn on_accent(accent: Color32) -> Color32 {
    if luminance(accent) > 0.4 {
        Color32::BLACK
    } else {
        Color32::WHITE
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
            }
        }
    }

    #[test]
    fn a_dark_theme_stays_dark_under_a_pale_cover() {
        let base = Palette::dark();
        let tinted = themed(base, Color32::from_rgb(230, 200, 120));
        assert!(tinted.panel.r() < 40, "{:?}", tinted.panel);
        for (lower, upper) in [
            (tinted.panel, tinted.surface),
            (tinted.surface, tinted.surface_hover),
            (tinted.surface_hover, tinted.surface_active),
        ] {
            assert!(luminance(upper) > luminance(lower));
        }
    }

    #[test]
    fn a_black_and_white_cover_leaves_the_interface_its_own_colours() {
        let ctx = Context::default();
        let greys = [[240, 240, 240], [20, 20, 20]];
        assert!(remember_cover(&ctx, Some(&greys)).is_empty());
        let grey = Color32::from_gray(140);
        assert_eq!(vivid(grey, true), readable(grey, true), "no invented hue");
    }

    #[test]
    fn the_last_covers_colours_stay_until_the_next_ones_arrive() {
        let ctx = Context::default();
        let red = [[200, 30, 30]];
        let kept = vec![Color32::from_rgb(200, 30, 30)];
        assert_eq!(remember_cover(&ctx, Some(&red)), kept);
        assert_eq!(remember_cover(&ctx, Some(&[])), kept, "still being read");
        assert!(remember_cover(&ctx, None).is_empty(), "nothing plays");
        assert!(remember_cover(&ctx, Some(&[])).is_empty());
    }

    /// Every hue keeps the text readable on every surface it colours, in
    /// both appearances.
    #[test]
    fn every_cover_hue_keeps_the_text_readable() {
        let contrast = |a: Color32, b: Color32| {
            let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
            a.max(b) / a.min(b)
        };
        for base in [Palette::dark(), Palette::light()] {
            for degrees in (0..360).step_by(5) {
                for (saturation, value) in [(1.0, 1.0), (0.6, 0.4), (0.3, 0.9)] {
                    let [r, g, b] =
                        egui::ecolor::rgb_from_hsv((degrees as f32 / 360.0, saturation, value))
                            .map(|channel| (channel * 255.0).round() as u8);
                    let palette = themed(base, Color32::from_rgb(r, g, b));
                    for surface in [
                        palette.window,
                        palette.panel,
                        palette.surface,
                        palette.surface_hover,
                        palette.surface_active,
                        palette.overlay,
                    ] {
                        for ink in [palette.text, palette.secondary] {
                            let ratio = contrast(ink, surface);
                            assert!(
                                ratio >= 4.5,
                                "{degrees}° {saturation} {value}: {ink:?} on {surface:?} is {ratio}"
                            );
                        }
                    }
                }
            }
        }
    }
}
