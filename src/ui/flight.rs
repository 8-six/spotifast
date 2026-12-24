//! The cover that travels from the card it was opened from into its page's
//! header, and back to the card on the way back.
//!
//! A card records its cover when it is clicked. The next page that draws a
//! header cover receives it: the header leaves its own cover out while the
//! travelling one is on its way. Going back to where it came from sends it
//! the other way. With less motion asked for, nothing travels.

use egui::{Context, Id, Rect, Ui, UiBuilder};

use crate::app::App;
use crate::theme::Icon;

use super::widgets;

/// How long after a click a page change still counts as that click's.
const FRESH: f64 = 0.6;

/// A cover where a card drew it.
#[derive(Clone)]
struct Cover {
    rect: Rect,
    url: String,
    radius: f32,
}

/// A card's cover and the header cover it became.
#[derive(Clone)]
struct Trip {
    page: String,
    from: String,
    card: Cover,
    header: Option<(Rect, f32)>,
}

#[derive(Clone, Default)]
struct State {
    /// The page last drawn.
    page: String,
    clicked: Option<(Cover, f64)>,
    /// Trips out, newest last, so each way back finds its own.
    trips: Vec<Trip>,
    /// The flight under way: its trip, whether it returns, and its number.
    flying: Option<(Trip, bool, u32)>,
    flights: u32,
}

fn state_id() -> Id {
    Id::unique("cover-flight")
}

fn load(ctx: &Context) -> State {
    ctx.data(|data| data.get_temp(state_id()))
        .unwrap_or_default()
}

fn store(ctx: &Context, state: State) {
    ctx.data_mut(|data| data.insert_temp(state_id(), state));
}

/// Remembers the cover of a card being opened.
pub(crate) fn leave(ctx: &Context, rect: Rect, url: Option<&str>, radius: f32) {
    let Some(url) = url else {
        return;
    };
    let mut state = load(ctx);
    let now = ctx.input(|input| input.time);
    state.clicked = Some((
        Cover {
            rect,
            url: url.to_string(),
            radius,
        },
        now,
    ));
    store(ctx, state);
}

/// Notices a change of page, before the page draws.
pub(crate) fn turn(ctx: &Context, page: &str) {
    let mut state = load(ctx);
    if state.page == page {
        return;
    }
    let now = ctx.input(|input| input.time);
    let from = std::mem::replace(&mut state.page, page.to_string());
    let clicked = state.clicked.take().filter(|(_, at)| now - at < FRESH);
    let returning = state
        .trips
        .last()
        .is_some_and(|trip| trip.page == from && trip.from == page);
    state.flying = None;
    if let Some((card, _)) = clicked {
        state.flights += 1;
        let trip = Trip {
            page: page.to_string(),
            from,
            card,
            header: None,
        };
        state.flying = Some((trip.clone(), false, state.flights));
        state.trips.push(trip);
    } else if returning && let Some(trip) = state.trips.pop() {
        if trip.header.is_some() {
            state.flights += 1;
            state.flying = Some((trip, true, state.flights));
        }
    } else if !from.is_empty() {
        // Gone somewhere else: the ways back are no longer the way back.
        if !state.trips.iter().any(|trip| trip.page == from) {
            state.trips.clear();
        }
    }
    store(ctx, state);
}

fn progress(ctx: &Context, number: u32) -> f32 {
    crate::motion::appear(
        ctx,
        state_id().with(("flight", number)),
        crate::motion::EMPHASIS,
    )
}

/// Tells where the page's header cover is, and whether to leave it out
/// because it is still on its way.
pub(crate) fn land(ui: &Ui, rect: Rect, radius: f32) -> bool {
    let ctx = ui.ctx();
    let mut state = load(ctx);
    let page = state.page.clone();
    if let Some(trip) = state.trips.iter_mut().rev().find(|trip| trip.page == page) {
        trip.header = Some((rect, radius));
    }
    let mut away = false;
    if let Some((trip, false, number)) = &mut state.flying
        && trip.page == page
    {
        trip.header = Some((rect, radius));
        away = progress(ctx, *number) < 1.0;
    }
    store(ctx, state);
    away
}

/// Draws the travelling cover over the page.
pub(crate) fn show(app: &App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let mut state = load(&ctx);
    let Some((trip, returning, number)) = state.flying.clone() else {
        return;
    };
    let t = progress(&ctx, number);
    let Some((header, header_radius)) = trip.header.filter(|_| t < 1.0) else {
        // Landed, or the page has no header cover to receive it.
        state.flying = None;
        store(&ctx, state);
        return;
    };
    let (from, to, radius) = if returning {
        (
            header,
            trip.card.rect,
            egui::lerp(header_radius..=trip.card.radius, t),
        )
    } else {
        (
            trip.card.rect,
            header,
            egui::lerp(trip.card.radius..=header_radius, t),
        )
    };
    let lerp = |a: egui::Pos2, b: egui::Pos2| a + (b - a) * t;
    let rect = Rect::from_min_max(lerp(from.min, to.min), lerp(from.max, to.max));
    let window = ctx.content_rect();
    let mut above = ui.new_child(UiBuilder::new().max_rect(window).id_salt("cover-flight"));
    above.set_clip_rect(window);
    widgets::paint_shadow(&above, &app.palette, rect, radius);
    widgets::paint_cover(
        &above,
        &app.palette,
        Some(&trip.card.url),
        rect,
        radius,
        Icon::Music,
        Some(app.backend.art()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    fn frame(ctx: &Context, time: f64, run: impl FnOnce(&Ui)) {
        let mut run = Some(run);
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                if let Some(run) = run.take() {
                    run(ui);
                }
            },
        );
        output.textures_delta.clear();
    }

    #[test]
    fn a_clicked_cover_travels_to_the_header_and_back_again() {
        let ctx = Context::default();
        let card = Rect::from_min_size(pos2(10.0, 400.0), vec2(150.0, 150.0));
        let header = Rect::from_min_size(pos2(300.0, 90.0), vec2(212.0, 212.0));
        frame(&ctx, 0.0, |ui| turn(ui.ctx(), "home"));
        frame(&ctx, 1.0, |ui| leave(ui.ctx(), card, Some("cover"), 6.0));
        frame(&ctx, 1.02, |ui| {
            turn(ui.ctx(), "album");
            assert!(land(ui, header, 6.0), "the header waits for it");
        });
        frame(&ctx, 1.1, |ui| assert!(land(ui, header, 6.0)));
        frame(&ctx, 2.0, |ui| {
            assert!(!land(ui, header, 6.0), "it has arrived");
        });
        frame(&ctx, 3.0, |ui| turn(ui.ctx(), "home"));
        let state = load(&ctx);
        assert!(matches!(state.flying, Some((_, true, _))), "and returns");
    }

    #[test]
    fn a_page_reached_without_a_card_has_nothing_travelling() {
        let ctx = Context::default();
        let header = Rect::from_min_size(pos2(0.0, 0.0), vec2(212.0, 212.0));
        frame(&ctx, 0.0, |ui| turn(ui.ctx(), "home"));
        frame(&ctx, 5.0, |ui| {
            turn(ui.ctx(), "album");
            assert!(!land(ui, header, 6.0));
        });
    }

    #[test]
    fn less_motion_means_no_travel() {
        let ctx = Context::default();
        crate::motion::apply(&ctx, true);
        let card = Rect::from_min_size(pos2(10.0, 400.0), vec2(150.0, 150.0));
        frame(&ctx, 0.0, |ui| turn(ui.ctx(), "home"));
        frame(&ctx, 1.0, |ui| leave(ui.ctx(), card, Some("cover"), 6.0));
        frame(&ctx, 1.02, |ui| {
            turn(ui.ctx(), "album");
            assert!(!land(ui, card, 6.0), "the header is there at once");
        });
    }
}
