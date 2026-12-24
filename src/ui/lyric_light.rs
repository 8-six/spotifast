//! The light on the lyrics: it fills the line being sung as it is sung, the
//! lines around it soften with distance, long instrumental stretches count
//! down on three dots, and lines settle on a spring when the song moves on.
//!
//! Everything here paints over a line's galley, which egui lays out once and
//! keeps, so a frame only moves and recolours what is already there.

use std::sync::Arc;

use egui::{Color32, Galley, Id, Pos2, Rect, Vec2, pos2, vec2};

use crate::lyrics::Line;

/// An instrumental stretch this long counts down on dots.
const LONG_GAP_MS: u32 = 4_000;
/// The width over which the light's edge fades, in points.
const SOFT_EDGE: f32 = 24.0;
const EDGE_STEPS: u32 = 4;
/// How fast a line's spring settles, per second.
const SPRING: f32 = 11.0;
/// How long after the line above it each line starts to move, in seconds.
const STAGGER: f32 = 0.045;

/// How far the light has passed along `galley`, as a share of the total width
/// of its rows. With word timings it follows the words; with a line time only,
/// it passes over the line until the next one starts. Word timings are only
/// ever the source's own.
pub(crate) fn progress(
    line: &Line,
    galley: &Galley,
    position_ms: u32,
    next_ms: Option<u32>,
) -> f32 {
    let Some(at_ms) = line.at_ms else {
        return 1.0;
    };
    if position_ms < at_ms {
        return 0.0;
    }
    let share = |from: u32, to: u32| {
        if to <= from {
            1.0
        } else {
            ((position_ms.saturating_sub(from)) as f32 / (to - from) as f32).min(1.0)
        }
    };
    let end_ms = next_ms.unwrap_or(at_ms + 4_000);
    let current = line
        .words
        .iter()
        .rposition(|word| word.at_ms <= position_ms);
    let Some(current) = current else {
        return if line.words.is_empty() {
            share(at_ms, end_ms)
        } else {
            0.0
        };
    };
    // Right-to-left words are reordered when laid out, so their byte offsets
    // do not say where they are: the line is lit as a whole.
    if crate::bidi::is_rtl(&line.text) {
        return share(at_ms, end_ms);
    }
    let total = total_width(galley);
    if total <= 0.0 {
        return 1.0;
    }
    let word = line.words[current];
    let start = current.checked_sub(1).map_or(0, |i| line.words[i].end);
    let next = line
        .words
        .get(current + 1)
        .map_or(end_ms, |next| next.at_ms);
    let from = width_before(galley, &line.text, start as usize);
    let to = width_before(galley, &line.text, word.end as usize);
    (from + (to - from) * share(word.at_ms, next)) / total
}

fn total_width(galley: &Galley) -> f32 {
    galley.rows.iter().map(|row| row.rect().width()).sum()
}

/// The width of the rows' text before byte `end` of `text`.
fn width_before(galley: &Galley, text: &str, end: usize) -> f32 {
    let chars = text
        .get(..end)
        .map_or_else(|| text.chars().count(), |before| before.chars().count());
    let cursor = galley.pos_from_cursor(egui::text::CCursor::new(chars));
    let mut width = 0.0;
    for row in &galley.rows {
        let rect = row.rect();
        if cursor.center().y > rect.bottom() {
            width += rect.width();
        } else {
            return width + (cursor.left() - rect.left()).clamp(0.0, rect.width());
        }
    }
    width
}

/// Paints `galley` again in `color` as far as `lit` (a share of its width),
/// with a soft leading edge and a faint glow.
pub(crate) fn fill(
    painter: &egui::Painter,
    origin: Pos2,
    galley: &Arc<Galley>,
    lit: f32,
    color: Color32,
    right_to_left: bool,
) {
    let mut left = lit.clamp(0.0, 1.0) * total_width(galley);
    if lit >= 1.0 {
        // No edge to soften once the whole line is lit.
        left += SOFT_EDGE;
    }
    for row in &galley.rows {
        if left <= 0.0 {
            break;
        }
        let rect = row.rect().translate(origin.to_vec2());
        let reach = left.min(rect.width() + SOFT_EDGE);
        left -= rect.width();
        for step in 0..=EDGE_STEPS {
            // The solid part, then ever fainter slivers past its edge.
            let strength = 1.0 - step as f32 / (EDGE_STEPS + 1) as f32;
            let sliver = SOFT_EDGE / EDGE_STEPS as f32;
            let solid = (reach - SOFT_EDGE / 2.0).max(0.0);
            let (from, to) = if step == 0 {
                (0.0, solid)
            } else {
                (
                    solid + sliver * (step - 1) as f32,
                    solid + sliver * step as f32,
                )
            };
            let to = to.min(rect.width());
            if to <= from {
                continue;
            }
            let (min, max) = if right_to_left {
                (rect.right() - to, rect.right() - from)
            } else {
                (rect.left() + from, rect.left() + to)
            };
            // Room for ascenders, accents and the glow above and below.
            let clip =
                Rect::from_min_max(pos2(min, rect.top() - 4.0), pos2(max, rect.bottom() + 4.0))
                    .intersect(painter.clip_rect());
            let clipped = painter.with_clip_rect(clip);
            let glow = color.gamma_multiply(0.07 * strength);
            for offset in ring(2.0) {
                clipped.galley_with_override_text_color(origin + offset, Arc::clone(galley), glow);
            }
            clipped.galley_with_override_text_color(
                origin,
                Arc::clone(galley),
                color.gamma_multiply(strength),
            );
        }
    }
}

fn ring(radius: f32) -> [Vec2; 4] {
    let d = radius * std::f32::consts::FRAC_1_SQRT_2;
    [vec2(-d, -d), vec2(d, -d), vec2(-d, d), vec2(d, d)]
}

/// Paints `galley` in `color`, softened by `radius` points: faint copies
/// around a fainter line, which together are as light as the line was.
pub(crate) fn soften(
    painter: &egui::Painter,
    origin: Pos2,
    galley: &Arc<Galley>,
    color: Color32,
    radius: f32,
) {
    if radius < 0.25 {
        painter.galley(origin, Arc::clone(galley), color);
        return;
    }
    // Two rings, so the copies run together rather than showing as doubles.
    let paint = |offset: Vec2, light: f32| {
        painter.galley_with_override_text_color(
            origin + offset,
            Arc::clone(galley),
            color.gamma_multiply(light),
        );
    };
    paint(Vec2::ZERO, 0.16);
    for offset in ring(radius).into_iter().chain([
        vec2(radius, 0.0),
        vec2(-radius, 0.0),
        vec2(0.0, radius),
        vec2(0.0, -radius),
    ]) {
        paint(offset, 0.085);
    }
    for offset in ring(radius / 2.0) {
        paint(offset, 0.11);
    }
}

/// Whether the stretch from `at_ms` to `next_ms` is long enough for dots, and
/// how far through it `position_ms` is.
pub(crate) fn gap(at_ms: u32, next_ms: u32, position_ms: u32) -> Option<f32> {
    let length = next_ms.checked_sub(at_ms)?;
    (length >= LONG_GAP_MS)
        .then(|| (position_ms.saturating_sub(at_ms) as f32 / length as f32).min(1.0))
}

/// Three dots that fill one after another, in a line `size` tall from `at`.
pub(crate) fn dots(painter: &egui::Painter, at: Pos2, size: f32, filled: f32, color: Color32) {
    let radius = size * 0.16;
    for dot in 0..3 {
        let center = at + vec2(radius + dot as f32 * radius * 3.2, size * 0.62);
        let lit = (filled * 3.0 - dot as f32).clamp(0.0, 1.0);
        painter.circle_filled(center, radius, color.gamma_multiply(0.25));
        if lit > 0.0 {
            painter.circle_filled(
                center,
                radius * (0.4 + 0.6 * lit),
                color.gamma_multiply(lit),
            );
        }
    }
}

/// The move the lines are still making after the words scrolled to a new
/// line.
#[derive(Clone, Copy, Default)]
struct Shift {
    /// Where the words started on screen.
    top: Option<f32>,
    /// How far they moved up, and when.
    by: f32,
    since: f64,
}

/// How far below its place each line still is.
#[derive(Clone, Copy)]
pub(crate) struct Settling {
    by: f32,
    elapsed: f32,
    first: usize,
}

impl Settling {
    pub(crate) fn offset(self, line: usize) -> f32 {
        let delay = STAGGER * line.saturating_sub(self.first) as f32;
        let t = (self.elapsed - delay).max(0.0);
        self.by * (1.0 + SPRING * t) * (-SPRING * t).exp()
    }

    fn moving(self) -> bool {
        self.by != 0.0 && self.elapsed < 1.2
    }
}

/// Notes where the words now start and returns what is left of their last
/// move, which the lines near `active` begin first. Asks for frames while
/// lines still move. With `animate` off the words are simply where they are.
pub(crate) fn settle(
    ctx: &egui::Context,
    id: Id,
    top: f32,
    active: Option<usize>,
    animate: bool,
) -> Settling {
    let now = ctx.input(|input| input.time);
    let mut shift: Shift = ctx.data(|data| data.get_temp(id)).unwrap_or_default();
    let moved = shift.top.map_or(0.0, |last| last - top);
    if !animate {
        shift.by = 0.0;
    } else if moved.abs() > 0.5 {
        shift.by = moved;
        shift.since = now;
    }
    shift.top = Some(top);
    ctx.data_mut(|data| data.insert_temp(id, shift));
    let settling = Settling {
        by: shift.by,
        elapsed: (now - shift.since) as f32,
        first: active.unwrap_or(0).saturating_sub(2),
    };
    if settling.moving() {
        ctx.request_repaint();
    }
    settling
}

/// Where a galley allocated at `rect` is painted from, whatever its alignment.
pub(crate) fn origin(rect: Rect, galley: &Galley) -> Pos2 {
    rect.min - galley.rect.min.to_vec2()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::Word;

    fn line(words: Vec<Word>) -> Line {
        Line {
            at_ms: Some(1_000),
            text: "one two".into(),
            words,
        }
    }

    fn galley(ctx: &egui::Context, text: &str) -> Arc<Galley> {
        let mut galley = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            galley = Some(ui.painter().layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(20.0),
                Color32::WHITE,
            ));
        });
        output.textures_delta.clear();
        galley.unwrap()
    }

    #[test]
    fn a_line_with_only_its_time_is_lit_evenly_until_the_next() {
        let ctx = egui::Context::default();
        let galley = galley(&ctx, "one two");
        let line = line(Vec::new());
        assert_eq!(progress(&line, &galley, 500, Some(3_000)), 0.0);
        assert!((progress(&line, &galley, 2_000, Some(3_000)) - 0.5).abs() < 1e-3);
        assert_eq!(progress(&line, &galley, 9_000, Some(3_000)), 1.0);
    }

    #[test]
    fn word_timings_light_each_word_in_its_own_time() {
        let ctx = egui::Context::default();
        let galley = galley(&ctx, "one two");
        let line = line(vec![
            Word {
                at_ms: 1_000,
                end: 4,
            },
            Word {
                at_ms: 2_000,
                end: 7,
            },
        ]);
        let first = progress(&line, &galley, 1_999, Some(3_000));
        assert!(first > 0.4 && first < 0.75, "the first word: {first}");
        assert!(progress(&line, &galley, 2_500, Some(3_000)) > first);
        assert!((progress(&line, &galley, 3_000, Some(3_000)) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn only_long_gaps_count_down_and_the_spring_settles_each_line_in_turn() {
        assert_eq!(gap(1_000, 2_000, 1_500), None);
        assert_eq!(gap(1_000, 11_000, 6_000), Some(0.5));
        let settling = Settling {
            by: 40.0,
            elapsed: 0.1,
            first: 2,
        };
        assert!(settling.offset(2) < settling.offset(5), "later lines lag");
        assert_eq!(settling.offset(12), 40.0, "not started yet");
        let settled = Settling {
            elapsed: 3.0,
            ..settling
        };
        assert!(settled.offset(2) < 0.01 && !settled.moving());
    }
}
