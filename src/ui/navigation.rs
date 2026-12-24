//! The sidebar's own places, in a block above the Library: Home, Downloads
//! and the listening statistics.

use std::borrow::Cow;

use egui::{CornerRadius, Rect, Sense, UiBuilder, Vec2, pos2, vec2};

use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Page};
use crate::theme::{self, Icon};

const ROW: f32 = 36.0;
const GAP: f32 = 2.0;
const PADDING: f32 = 6.0;
/// Below this height the sidebar's column puts the places side by side as
/// icons, so the Library keeps its rows.
const SHORT: f32 = 480.0;

/// Whether a column `height` tall and wide enough for names puts the places
/// in one line of icons.
pub(crate) fn short(height: f32, rail: bool) -> bool {
    !rail && height < SHORT
}

/// The block's height in a column `height` tall, which the window's shape
/// while starting draws too.
pub(crate) fn height(height: f32, rail: bool) -> f32 {
    if short(height, rail) {
        2.0 * PADDING + ROW
    } else {
        2.0 * PADDING + 3.0 * ROW + 2.0 * GAP
    }
}

/// Draws the block's rows in `block`; `rail` keeps the icons alone, and
/// `short` puts those side by side.
pub(super) fn show(app: &mut App, ui: &mut egui::Ui, block: Rect, rail: bool, short: bool) {
    let locale = app.locale;
    let places: [(Page, Icon, Cow<'static, str>); 3] = [
        (Page::Home, Icon::House, gettext(locale, "Home")),
        (
            Page::Downloads,
            Icon::Download,
            gettext(locale, "Downloads"),
        ),
        (
            Page::Stats,
            Icon::TrendingUp,
            gettext(locale, "Your listening"),
        ),
    ];
    let inside = block.shrink(PADDING);
    let layout = if short {
        egui::Layout::left_to_right(egui::Align::Min)
    } else {
        egui::Layout::top_down(egui::Align::Min)
    };
    let mut ui = ui.new_child(UiBuilder::new().max_rect(inside).layout(layout));
    ui.spacing_mut().item_spacing = Vec2::splat(GAP);
    let width = if short {
        (inside.width() - 2.0 * GAP) / 3.0
    } else {
        inside.width()
    };
    for (page, icon, label) in places {
        let lit = match page {
            Page::Home => matches!(app.page(), Page::Home | Page::TopSongs | Page::NewReleases),
            _ => *app.page() == page,
        };
        let bare = rail || short;
        if row(&mut ui, &app.palette, icon, &label, lit, bare, width).clicked() {
            app.actions.push(Action::Open(page));
        }
    }
}

fn row(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    icon: Icon,
    label: &str,
    lit: bool,
    bare: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), lit, label)
    });
    let pointed = response.hovered() || response.has_focus();
    if ui.is_rect_visible(rect) {
        let radius = CornerRadius::same(theme::BUTTON_RADIUS);
        if lit {
            ui.painter().rect(
                rect,
                radius,
                palette.surface,
                theme::hairline(palette),
                egui::StrokeKind::Inside,
            );
        } else if pointed {
            ui.painter()
                .rect_filled(rect, radius, palette.surface_hover);
        }
        let color = if lit || pointed {
            palette.text
        } else {
            palette.secondary
        };
        let glyph = if bare {
            rect
        } else {
            Rect::from_center_size(pos2(rect.left() + 21.0, rect.center().y), Vec2::splat(18.0))
        };
        theme::paint_icon(ui, icon, glyph, 18.0, color);
        if !bare {
            let left = rect.left() + 42.0;
            let galley = crate::bidi::layout(
                ui.painter(),
                label,
                theme::medium(13.5),
                color,
                (rect.right() - left - 8.0).max(0.0),
                1,
                Some(crate::bidi::ELLIPSIS),
            );
            let at = pos2(left, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(at, galley, color);
        }
    }
    theme::focus_ring(ui, &response);
    if bare {
        response.on_hover_text(label)
    } else {
        response
    }
}
