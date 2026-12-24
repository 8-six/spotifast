//! Spotifast's look for fastframe-ui's components: fastframe's own look
//! customised to Spotifast's shapes, drawn in Spotifast's palette, and the
//! button styles Spotifast's controls draw with.
//!
//! The palette fills fastframe-ui's colours through the sixteen base
//! names every fastframe palette shares, so a theme file, Omarchy's palette
//! or the album-art tint reach the components the same way they reach
//! Spotifast's own views.

use egui::{Color32, Rect, StrokeKind, Vec2};
use fastframe_ui::{
    BaseColors, ButtonConfiguration, ButtonStyle, Colors, ControlSizes, Elevation, Look, PerSize,
    ShadowColors, ShadowShape, Size, Theme, Tokens,
};

use crate::theme::{CONTROL_RADIUS, Icon, Palette, RADIUS};

/// fastframe-ui's colours from a Spotifast palette.
pub fn colors(palette: &Palette) -> Colors {
    let mut colors = Colors::from_base(
        "Spotifast",
        palette.dark,
        &BaseColors {
            window: palette.window,
            panel: palette.panel,
            surface: palette.surface,
            surface_hover: palette.surface_hover,
            surface_active: palette.surface_active,
            outline: palette.outline,
            text: palette.text,
            secondary: palette.secondary,
            accent: palette.accent,
            accent_hover: palette.accent_hover,
            on_accent: palette.on_accent,
            danger: palette.danger,
            warning: palette.warning,
            popover: palette.overlay,
            // egui::Modal's backdrop, which the dialogs always had.
            scrim: Color32::from_black_alpha(if palette.dark { 150 } else { 80 }),
        },
    );
    colors.shadows = ShadowColors::uniform(palette.shadow, palette.shadow, palette.shadow);
    // The song table sits on the page as the song lists always did: no
    // background, header band or line under the header. Its rows and
    // headings are its style's (`ui::collection::SongTableStyle`).
    colors.table.background = Color32::TRANSPARENT;
    colors.table.head = Color32::TRANSPARENT;
    colors.table.row_border = Color32::TRANSPARENT;
    colors
}

/// The heights Spotifast's controls come in, by fastframe-ui size: the
/// 28-point icon button, the 30-point soft button and 30-point toolbar
/// icons, the 32-point pill, and the player's 38-point controls.
const HEIGHTS: [f32; 4] = [28.0, 32.0, 32.0, 38.0];

/// Spotifast's look: fastframe's, with Spotifast's corners, control
/// heights, menu rows and shadows, in `palette`.
pub fn look(palette: &Palette) -> Look {
    let colors = colors(palette);
    Look::fastframe()
        .named("Spotifast")
        .with_theme(Theme::uniform("Spotifast", colors))
        .with_shape(|shape| {
            // Controls round at 6, cards and menus at 8 (theme.rs RADIUS).
            shape.radius = f32::from(CONTROL_RADIUS);
            shape.radius_lg = f32::from(RADIUS);
            let [xsmall, small, medium, large] = HEIGHTS;
            shape.controls = ControlSizes {
                heights: PerSize::new(xsmall, small, medium, large),
                paddings: PerSize::new(8.0, 12.0, 18.0, 20.0),
                text_sizes: PerSize::new(12.0, 13.0, 13.0, 14.0),
                icon_sizes: PerSize::new(16.0, 15.0, 19.0, 26.0),
                gaps: PerSize::new(4.0, 6.0, 6.0, 8.0),
            };
            shape.elevation = Elevation::uniform(
                ShadowShape::down(1, 3),
                ShadowShape::down(6, 20),
                ShadowShape::down(6, 24),
            );
            // Descriptions under a setting's title, at 12.5.
            shape.type_scale.subheadline.size = 12.5;
            let metrics = &mut shape.metrics;
            // Menus: 28-point rows, text 10 in, the icon's 16 and 10 to the
            // label, 6 around the rows (widgets.rs before fastframe-ui).
            metrics.menu.row_height = 28.0;
            metrics.menu.padding = 6.0;
            metrics.menu.inset = 10.0;
            metrics.menu.icon = 16.0;
            metrics.menu.icon_gap = 10.0;
            metrics.menu.separator = 9.0;
            metrics.popover.radius = fastframe_ui::metrics::Corner::Points(f32::from(RADIUS));
            metrics.dialog.radius = fastframe_ui::metrics::Corner::Points(f32::from(RADIUS + 2));
            // Settings rows sit back to back with their text at the top, as
            // Spotifast's did; the space between them is the caller's.
            metrics.settings.row_height = 0.0;
            metrics.settings.row_padding = 0.0;
        })
}

/// Draws fastframe-ui's components in Spotifast's look and `palette`,
/// keeping the egui style [`crate::theme::apply`] builds.
pub fn apply(ctx: &egui::Context, palette: &Palette) {
    fastframe_ui::set_look(ctx, look(palette));
}

/// The size whose height is nearest `edge` points, for a control that
/// used to take its own size.
pub fn size_for(edge: f32) -> Size {
    let index = HEIGHTS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - edge).abs().total_cmp(&(*b - edge).abs()))
        .map_or(1, |(index, _)| index);
    [Size::XSmall, Size::Small, Size::Medium, Size::Large][index]
}

/// An icon button: its glyph on a quiet rounded square, the same surface for
/// every one. A play triangle is moved by its optical offset
/// ([`crate::theme::play_glyph_offset`]).
pub struct IconStyle {
    pub icon: Icon,
    pub size: f32,
    pub color: Color32,
    pub hover: Color32,
    /// Outlined at rest; a button in a list row is not.
    pub boxed: bool,
}

impl ButtonStyle for IconStyle {
    fn paint(&self, ui: &egui::Ui, button: &ButtonConfiguration<'_>) {
        let state = button.state;
        let tint = if !state.enabled {
            self.color.gamma_multiply(0.5)
        } else if state.hovered || state.focused {
            self.hover
        } else {
            self.color
        };
        let size = if state.pressed {
            self.size * 0.92
        } else {
            self.size
        };
        let radius = crate::theme::button_radius(button.rect.height());
        if state.enabled && (state.hovered || state.pressed || state.focused) {
            button.painter().rect_filled(
                button.rect,
                radius,
                button
                    .tokens()
                    .foreground
                    .gamma_multiply(crate::theme::CONTROL_WASH),
            );
        }
        if self.boxed {
            button.painter().rect_stroke(
                button.rect,
                radius,
                egui::Stroke::new(1.0, button.tokens().border),
                StrokeKind::Inside,
            );
        }
        let icon_rect = Rect::from_center_size(
            button.rect.center() + crate::theme::play_glyph_offset(self.icon, size),
            Vec2::splat(size),
        );
        self.icon.image(tint, size).paint_at(ui, icon_rect);
        focus_ring(ui, button);
    }
}

/// The quiet button of row and header actions: an outline that washes on
/// hover, inverted while selected. Filter chips are its round `pill`.
pub struct SoftStyle {
    pub pill: bool,
}

impl ButtonStyle for SoftStyle {
    fn paint(&self, ui: &egui::Ui, button: &ButtonConfiguration<'_>) {
        let theme = button.tokens();
        let state = button.state;
        // A wash of the text colour rather than a surface, so a resting
        // button shows on a panel and on a card alike.
        let fill = if state.selected {
            theme.foreground
        } else if state.hovered {
            theme.foreground.gamma_multiply(crate::theme::CONTROL_WASH)
        } else {
            Color32::TRANSPARENT
        };
        let text = if state.selected {
            theme.background
        } else {
            theme.foreground
        };
        let radius = if self.pill {
            button.rect.height() / 2.0
        } else {
            f32::from(RADIUS)
        };
        button.paint_frame(radius, fill, None);
        if !state.selected {
            button.painter().rect_stroke(
                button.rect,
                radius,
                egui::Stroke::new(1.0, theme.border),
                StrokeKind::Inside,
            );
        }
        button.paint_content(ui, text, false);
        focus_ring(ui, button);
    }

    fn font(
        &self,
        _ctx: &egui::Context,
        _theme: &Tokens,
        _size: Size,
        _tint: Option<fastframe_ui::Tint>,
    ) -> egui::FontId {
        crate::theme::medium(13.0)
    }
}

/// Spotifast's focus ring: the accent, two points out, on any button.
fn focus_ring(ui: &egui::Ui, button: &ButtonConfiguration<'_>) {
    if button.state.focused {
        button.painter().rect_stroke(
            button.rect.expand(2.0),
            crate::theme::button_radius(button.rect.height()).min(f32::from(RADIUS)) + 2.0,
            crate::theme::focus_stroke(ui),
            StrokeKind::Outside,
        );
    }
}

/// The styles, shared so a `Button::style` can borrow them for `'static`.
/// A button with no box until it is pointed at, for a list's own row of
/// controls.
pub struct QuietStyle;
pub static QUIET: QuietStyle = QuietStyle;

impl ButtonStyle for QuietStyle {
    fn paint(&self, ui: &egui::Ui, button: &ButtonConfiguration<'_>) {
        let theme = button.tokens();
        let state = button.state;
        if state.hovered || state.pressed {
            button.paint_frame(
                f32::from(RADIUS),
                theme.foreground.gamma_multiply(crate::theme::CONTROL_WASH),
                None,
            );
        }
        button.paint_content(ui, theme.muted_foreground, false);
        focus_ring(ui, button);
    }

    fn font(
        &self,
        _ctx: &egui::Context,
        _theme: &Tokens,
        _size: Size,
        _tint: Option<fastframe_ui::Tint>,
    ) -> egui::FontId {
        crate::theme::medium(12.5)
    }
}

pub static SOFT: SoftStyle = SoftStyle { pill: false };
pub static CHIP: SoftStyle = SoftStyle { pill: true };

/// The settings switch: fastframe's switch with the controls' corners in
/// place of a pill, so its track and thumb match every other control.
pub struct SwitchStyle;

/// The gap between a switch's thumb and its track's edge.
const SWITCH_INSET: f32 = 2.0;

impl fastframe_ui::ToggleStyle for SwitchStyle {
    fn paint(&self, ui: &egui::Ui, toggle: &fastframe_ui::ToggleConfiguration<'_>) {
        let theme = fastframe_ui::tokens(ui.ctx());
        let track = toggle.indicator;
        let on = if toggle.is_on {
            toggle.tint.map_or(theme.primary.background, |tint| {
                tint.fill(&theme).background
            })
        } else {
            // The theme's own switch colour is a surface, which a dialog
            // on the same surface swallows: the off track must still show.
            theme.muted_foreground.gamma_multiply(0.55)
        };
        let on = if toggle.state.enabled {
            on
        } else {
            on.gamma_multiply(0.5)
        };
        let radius = f32::from(CONTROL_RADIUS).min(track.height() / 2.0);
        let painter = toggle.painter();
        painter.rect_filled(track, radius, on);
        let thumb = track.height() - 2.0 * SWITCH_INSET;
        let travel = track.width() - thumb - 2.0 * SWITCH_INSET;
        let thumb = Rect::from_min_size(
            egui::pos2(
                track.left() + SWITCH_INSET + travel * toggle.progress.clamp(0.0, 1.0),
                track.center().y - thumb / 2.0,
            ),
            Vec2::splat(thumb),
        );
        painter.rect_filled(
            thumb,
            (radius - SWITCH_INSET).max(1.0),
            theme.controls.switch_thumb,
        );
        let label = if toggle.state.enabled {
            theme.foreground
        } else {
            theme.muted_foreground
        };
        toggle.paint_label(ui, label);
        toggle.paint_focus_ring(&theme, track, radius);
    }

    fn layout(&self, size: Size) -> fastframe_ui::ToggleLayout {
        fastframe_ui::toggle_styles::Switch.layout(size)
    }

    fn role(&self) -> egui::accesskit::Role {
        egui::accesskit::Role::Switch
    }
}

/// The text button of main actions such as Follow or Save: filled for the
/// primary action, outlined otherwise, with the controls' corners.
pub struct ActionStyle;

impl ButtonStyle for ActionStyle {
    fn paint(&self, ui: &egui::Ui, button: &ButtonConfiguration<'_>) {
        let theme = button.tokens();
        let radius = f32::from(RADIUS);
        if button.paint_colors(ui, theme, radius) {
            return;
        }
        let state = button.state;
        let hovered = state.enabled && state.hovered;
        let text = if button.role == fastframe_ui::ButtonRole::Primary {
            let fill = if hovered {
                theme.primary.hover
            } else {
                theme.primary.background
            };
            button.paint_frame(radius, fill, None);
            theme.primary.foreground
        } else {
            let edge = if hovered {
                theme.foreground
            } else {
                theme.muted_foreground
            };
            button.painter().rect_stroke(
                button.rect,
                radius,
                egui::Stroke::new(1.0, edge),
                StrokeKind::Inside,
            );
            theme.foreground
        };
        let text = if state.enabled {
            text
        } else {
            text.gamma_multiply(0.5)
        };
        button.paint_focus_ring(theme, radius);
        button.paint_content(ui, text, false);
    }

    fn font(
        &self,
        ctx: &egui::Context,
        theme: &Tokens,
        size: Size,
        tint: Option<fastframe_ui::Tint>,
    ) -> egui::FontId {
        fastframe_ui::button_styles::Pill.font(ctx, theme, size, tint)
    }
}
