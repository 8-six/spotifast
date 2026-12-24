//! Audio quality and the equalizer.

use egui::{CornerRadius, Frame, Margin, Ui, Vec2};

use super::{Row, Section};
use crate::app::App;
use crate::i18n::{gettext, pgettext};
use crate::model::Action;
use crate::theme::{self, Icon, Palette};
use crate::ui::widgets;

pub(super) fn sections(app: &App) -> Vec<Section> {
    let locale = app.locale;
    let built_in = !app.settings.soloist_enabled;
    let mut quality = vec![
        Row::choice(
            gettext(locale, "Audio quality"),
            gettext(locale, "Higher bitrates use more data and cache space."),
            vec![
                (96, gettext(locale, "Normal · 96 kbps")),
                (160, gettext(locale, "High · 160 kbps")),
                (320, gettext(locale, "Very high · 320 kbps")),
            ],
            app.settings.bitrate,
            |app, kbps| {
                app.settings.bitrate = kbps;
                true
            },
        )
        .restarts_player()
        .when(built_in),
        Row::switch(
            gettext(locale, "Normalize volume"),
            gettext(locale, "Keep loud and quiet tracks at a similar level."),
            |settings| &mut settings.normalisation,
        )
        .restarts_player()
        .when(built_in),
    ];
    quality.extend(crate::ui::soloist::sound_rows(app));
    let equalizer = gettext(locale, "Equalizer");
    let presets = crate::eq::PRESETS.iter().map(|preset| preset.name);
    let saved = app.settings.eq_user_presets.iter();
    let names: Vec<&str> = presets
        .chain(saved.map(|preset| preset.name.as_str()))
        .collect();
    let words = format!(
        "{} {} {} dB {} {}",
        gettext(locale, "Presets"),
        // Translators: a search keyword for the equalizer's preamplifier slider.
        gettext(locale, "Preamp"),
        // Translators: a search keyword for the equalizer's frequency band sliders.
        gettext(locale, "Bands"),
        // Translators: a search keyword for saving equalizer presets.
        gettext(locale, "Save preset"),
        names.join(" "),
    );
    let available = app.audio_processing_available();
    vec![
        Section::new(gettext(locale, "Quality and volume"), quality),
        Section::new(
            equalizer.clone(),
            vec![
                Row::new(
                    equalizer.clone(),
                    gettext(
                        locale,
                        "A ten-band equalizer for playback on this computer. It does not affect other devices.",
                    ),
                    move |app, ui| {
                        let palette = app.palette;
                        let mut on = app.settings.eq_on;
                        if widgets::switch(ui, &palette, &equalizer, &mut on).changed() {
                            app.actions.push(Action::ToggleEq);
                        }
                        false
                    },
                )
                .when(available),
                Row::whole(words, |app, ui| {
                    equalizer_controls(app, ui);
                    false
                })
                .when(available),
                mono_row(app).when(available),
                balance_row(app).when(available),
            ],
        ),
    ]
}

fn mono_row(app: &App) -> Row {
    let mono = gettext(app.locale, "Mono audio");
    Row::new(
        mono.clone(),
        gettext(
            app.locale,
            "Play the same sound in both channels, for playback on this computer.",
        ),
        move |app, ui| {
            let palette = app.palette;
            let mut on = app.settings.mono;
            if widgets::switch(ui, &palette, &mono, &mut on).changed() {
                app.actions.push(Action::ToggleMono);
            }
            false
        },
    )
}

/// Nearer the middle than this, the balance is centred.
const BALANCE_SNAP: f32 = 0.05;

/// The balance a slider position of 0 to 1 means, from -1 (left) to 1.
fn balance_at(position: f32) -> f32 {
    let balance = (position * 2.0 - 1.0).clamp(-1.0, 1.0);
    if balance.abs() < BALANCE_SNAP {
        0.0
    } else {
        balance
    }
}

fn balance_text(locale: crate::i18n::Locale, balance: f32) -> String {
    let percent = (balance.abs() * 100.0).round() as u32;
    let text = if percent == 0 {
        gettext(locale, "Centre")
    } else if balance < 0.0 {
        gettext(locale, "Left {percent}%")
    } else {
        gettext(locale, "Right {percent}%")
    };
    text.replace("{percent}", &percent.to_string())
}

fn balance_row(app: &App) -> Row {
    let balance = gettext(app.locale, "Balance");
    Row::sized(
        balance.clone(),
        gettext(
            app.locale,
            "Favour the left or right channel on this computer. Double-click to centre it.",
        ),
        |_| 260.0,
        move |app, ui| {
            let palette = app.palette;
            let locale = app.locale;
            let value = app.settings.balance;
            let id = ui.make_persistent_id("balance");
            // Laid right to left: the value goes first.
            theme::text(
                ui,
                balance_text(locale, value),
                theme::regular(12.5),
                palette.secondary,
            );
            let (_, rect) = ui.allocate_space(Vec2::new(160.0, 16.0));
            let event = widgets::thin_slider_at(
                ui,
                &palette,
                id,
                &balance,
                (value + 1.0) / 2.0,
                rect,
                Some(0.05),
            );
            let centred = ui.rect_contains_pointer(rect)
                && ui.input(|input| {
                    input
                        .pointer
                        .button_double_clicked(egui::PointerButton::Primary)
                });
            let picked = match event {
                _ if centred => Some(0.0),
                widgets::SliderEvent::Dragging(at) | widgets::SliderEvent::Committed(at) => {
                    Some(balance_at(at))
                }
                widgets::SliderEvent::None => None,
            };
            if let Some(picked) = picked.filter(|picked| *picked != value) {
                app.actions.push(Action::SetBalance(picked));
            }
            false
        },
    )
}

/// Presets, the curve they draw and a slider for each band.
fn equalizer_controls(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    // The built-in presets, then the ones saved here (#702), which
    // carry their preamp too and are the current one when both match.
    let built_in = crate::eq::PRESETS.len();
    let user_presets = app.settings.eq_user_presets.clone();
    let names: Vec<(usize, &str)> = crate::eq::PRESETS
        .iter()
        .map(|preset| preset.name)
        .chain(user_presets.iter().map(|preset| preset.name.as_str()))
        .enumerate()
        .collect();
    let current_user = user_presets.iter().position(|preset| {
        preset.bands_db == app.settings.eq_bands_db && preset.preamp_db == app.settings.eq_preamp_db
    });
    let current = current_user
        .map(|index| built_in + index)
        .or_else(|| {
            crate::eq::PRESETS
                .iter()
                .position(|preset| preset.bands_db == app.settings.eq_bands_db)
        })
        .unwrap_or(usize::MAX);
    if let Some(picked) = widgets::wrapped_chips(ui, &palette, &names, current) {
        app.actions.push(match picked.checked_sub(built_in) {
            Some(user) => Action::ApplyUserEqPreset(user_presets[user].name.clone()),
            None => Action::ApplyEqPreset(picked),
        });
    }
    ui.add_space(8.0);
    eq_preset_controls(
        app,
        ui,
        current_user.map(|index| user_presets[index].name.as_str()),
    );
    ui.add_space(10.0);
    eq_curve(ui, &palette, &crate::app::eq_settings(&app.settings));
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let on = app.settings.eq_on;
        let mut preamp = app.settings.eq_preamp_db;
        if eq_slider(
            ui,
            &palette,
            // Translators: short label under the equalizer's preamplifier slider.
            &pgettext(locale, "equalizer", "Pre"),
            &mut preamp,
            on,
        ) {
            app.actions.push(Action::SetEqPreamp(preamp));
        }
        for (band, hz) in crate::eq::BANDS.iter().enumerate() {
            let mut gain = app.settings.eq_bands_db[band];
            if eq_slider(ui, &palette, &hertz(*hz), &mut gain, on) {
                app.actions.push(Action::SetEqBand(band, gain));
            }
        }
    });
    ui.add_space(10.0);
}

/// Saving the equalizer as a named preset, and deleting the saved preset
/// that is in use (#702).
pub(super) fn eq_preset_controls(app: &mut App, ui: &mut egui::Ui, current: Option<&str>) {
    let palette = app.palette;
    let locale = app.locale;
    let name_id = ui.make_persistent_id("eq-preset-name");
    let mut name = ui.data(|data| data.get_temp::<String>(name_id).unwrap_or_default());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let field = Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 6))
            .stroke(theme::hairline(&palette))
            .show(ui, |ui| {
                widgets::text_edit(
                    ui,
                    locale,
                    egui::TextEdit::singleline(&mut name)
                        .hint_text(gettext(locale, "Preset name"))
                        .font(theme::regular(14.0))
                        .frame(egui::Frame::NONE)
                        .desired_width(160.0),
                )
            })
            .inner;
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        let ready = !name.trim().is_empty();
        let saved = ui
            .add_enabled_ui(ready, |ui| {
                theme::soft_button(
                    ui,
                    &palette,
                    Some(Icon::Plus),
                    &gettext(locale, "Save preset"),
                    false,
                )
            })
            .inner
            .clicked();
        if ready && (saved || entered) {
            app.actions
                .push(Action::SaveEqPreset(name.trim().to_string()));
            name.clear();
        }
        if let Some(current) = current
            && theme::soft_button(
                ui,
                &palette,
                Some(Icon::Trash),
                // Translators: {name} is the name of an equalizer preset the user saved.
                &gettext(locale, "Delete “{name}”").replace("{name}", current),
                false,
            )
            .clicked()
        {
            app.actions
                .push(Action::DeleteEqPreset(current.to_string()));
        }
    });
    ui.data_mut(|data| data.insert_temp(name_id, name));
}

fn hertz(hz: f32) -> String {
    if hz >= 1000.0 {
        format!("{}K", (hz / 1000.0).round() as u32)
    } else {
        format!("{}", hz.round() as u32)
    }
}

/// One vertical slider in the app's own style: the track filled from
/// 0 dB, the handle in the middle when flat, a double-click to put it
/// back there. Returns whether it moved.
fn eq_slider(ui: &mut egui::Ui, palette: &Palette, label: &str, value: &mut f32, on: bool) -> bool {
    use egui::{Rect, Stroke, pos2, vec2};
    let range = crate::eq::RANGE_DB;
    ui.vertical(|ui| {
        let (rect, response) =
            ui.allocate_exact_size(vec2(30.0, 118.0), egui::Sense::click_and_drag());
        let track = Rect::from_center_size(rect.center(), vec2(4.0, rect.height() - 20.0));
        let y_of = |db: f32| track.bottom() - (db + range) / (2.0 * range) * track.height();
        let mut changed = false;
        if response.double_clicked() {
            *value = 0.0;
            changed = true;
        } else if (response.dragged() || response.clicked())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let db = (track.bottom() - pos.y) / track.height() * 2.0 * range - range;
            let db = (db.clamp(-range, range) * 10.0).round() / 10.0;
            if db != *value {
                *value = db;
                changed = true;
            }
        }
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            painter.rect_filled(track, 2.0, palette.surface_active);
            let fill = if on { palette.accent } else { palette.dim };
            let (top, bottom) = (y_of(value.max(0.0)), y_of(value.min(0.0)));
            painter.rect_filled(
                Rect::from_min_max(pos2(track.left(), top), pos2(track.right(), bottom)),
                2.0,
                fill,
            );
            painter.hline(
                (track.left() - 3.0)..=(track.right() + 3.0),
                y_of(0.0),
                Stroke::new(1.0, palette.dim),
            );
            let handle = pos2(track.center().x, y_of(*value));
            theme::dot(painter, handle, 7.0, palette.text);
            if response.hovered() || response.dragged() {
                painter.text(
                    pos2(track.center().x, rect.top() + 2.0),
                    egui::Align2::CENTER_TOP,
                    format!("{value:+.1}"),
                    theme::regular(11.0),
                    palette.secondary,
                );
            }
        }
        theme::text(ui, label, theme::regular(11.5), palette.secondary);
        changed
    })
    .inner
}

/// The equalizer's response over the audible range, the bands marked on
/// it: the shape says what a row of numbers cannot.
fn eq_curve(ui: &mut egui::Ui, palette: &Palette, settings: &crate::eq::EqSettings) {
    use egui::{Shape, Stroke, pos2, vec2};
    let width = ui.available_width().min(720.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 120.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS as f32, palette.surface);
    let plot = rect.shrink2(vec2(10.0, 12.0));
    let (low, high) = (20f32.log10(), 20_000f32.log10());
    let x_of = |hz: f32| plot.left() + (hz.log10() - low) / (high - low) * plot.width();
    let y_of = |db: f32| {
        plot.center().y
            - db.clamp(-crate::eq::RANGE_DB, crate::eq::RANGE_DB) / crate::eq::RANGE_DB
                * plot.height()
                / 2.0
    };
    for db in [-12.0, -6.0, 0.0, 6.0, 12.0] {
        let color = if db == 0.0 {
            palette.dim
        } else {
            palette.outline
        };
        painter.hline(plot.x_range(), y_of(db), Stroke::new(1.0, color));
    }
    for hz in crate::eq::BANDS {
        painter.vline(x_of(hz), plot.y_range(), Stroke::new(1.0, palette.outline));
    }
    let curve = settings.curve();
    let points: Vec<egui::Pos2> = (0..=240)
        .map(|step| {
            let t = step as f32 / 240.0;
            let hz = 10f32.powf(low + t * (high - low));
            pos2(plot.left() + t * plot.width(), y_of(curve.db_at(hz)))
        })
        .collect();
    let color = if settings.on {
        palette.accent
    } else {
        palette.dim
    };
    painter.add(Shape::line(points, Stroke::new(2.0, color)));
    for (hz, db) in crate::eq::BANDS.iter().zip(settings.bands_db) {
        theme::dot(
            painter,
            pos2(x_of(*hz), y_of(db + settings.preamp_db)),
            3.0,
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_balance_snaps_to_the_centre() {
        assert_eq!(balance_at(0.0), -1.0);
        assert_eq!(balance_at(1.0), 1.0);
        for near in [0.48, 0.5, 0.52] {
            assert_eq!(balance_at(near), 0.0, "{near}");
        }
        assert!(balance_at(0.6) > 0.0);
        let locale = crate::i18n::Locale::default();
        assert_eq!(balance_text(locale, 0.0), "Centre");
        assert_eq!(balance_text(locale, -0.25), "Left 25%");
        assert_eq!(balance_text(locale, 1.0), "Right 100%");
    }
}
