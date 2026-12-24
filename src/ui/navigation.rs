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
/// The block's whole height, which the window's shape while starting draws
/// too.
pub(crate) const HEIGHT: f32 = 2.0 * PADDING + 3.0 * ROW + 2.0 * GAP;

/// Draws the block's rows in `block`; `rail` keeps the icons alone.
pub(super) fn show(app: &mut App, ui: &mut egui::Ui, block: Rect, rail: bool) {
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
    let mut ui = ui.new_child(UiBuilder::new().max_rect(block.shrink(PADDING)));
    ui.spacing_mut().item_spacing.y = GAP;
    for (page, icon, label) in places {
        let lit = match page {
            Page::Home => matches!(app.page(), Page::Home | Page::TopSongs | Page::NewReleases),
            _ => *app.page() == page,
        };
        if row(&mut ui, &app.palette, icon, &label, lit, rail).clicked() {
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
    rail: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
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
        let glyph = if rail {
            rect
        } else {
            Rect::from_center_size(pos2(rect.left() + 21.0, rect.center().y), Vec2::splat(18.0))
        };
        theme::paint_icon(ui, icon, glyph, 18.0, color);
        if !rail {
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
    if rail {
        response.on_hover_text(label)
    } else {
        response
    }
}
