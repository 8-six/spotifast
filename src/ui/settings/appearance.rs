//! Themes, the playing song on screen, and the interface.

use egui::{Align, CornerRadius, Layout, Ui, Vec2};

use super::{Row, Section};
use crate::app::App;
use crate::i18n::{gettext, pgettext};
use crate::model::Action;
use crate::settings::{AmbientLight, LanguageChoice, PlayerBarVis, ThemeChoice};
use crate::theme::{self, Icon, Palette};

/// The guide to writing a palette file for the themes folder.
const THEMES_GUIDE_URL: &str = "https://spotifast.rocks/settings-and-files/#custom-themes";
const ZOOM_STEP: f32 = 0.1;

pub(super) fn sections(app: &App) -> Vec<Section> {
    vec![colours(app), now_playing(app), interface(app)]
}

fn colours(app: &App) -> Section {
    let locale = app.locale;
    let theme_name = gettext(locale, "Theme");
    let detail = theme::catalog_detail(
        &app.custom_themes,
        locale,
        app.settings.custom_theme.as_deref(),
    );
    let detail = if !detail.is_empty() {
        detail
    } else if app.custom_themes.follows_omarchy() {
        gettext(locale, "Follow system uses your Omarchy colours.")
    } else {
        gettext(
            locale,
            "Follow system uses your desktop's light or dark appearance.",
        )
    };
    Section::new(
        theme_name.clone(),
        vec![
            Row::sized(
                theme_name,
                detail,
                // Wide enough for the two buttons side by side.
                move |ui| {
                    theme::soft_button_width(ui, &gettext(locale, "How to make a theme"))
                        + theme::soft_button_width(ui, &gettext(locale, "Open themes folder"))
                        + 6.0
                },
                |app, ui| {
                    theme_picker(app, ui);
                    false
                },
            ),
            pair_row(app, fastframe_theme::Base::Light),
            pair_row(app, fastframe_theme::Base::Dark),
            Row::switch(
                gettext(locale, "Colour from album art"),
                gettext(
                    locale,
                    "Use the current cover's colour on pages and the player bar.",
                ),
                |settings| &mut settings.accent_from_art,
            ),
            Row::switch(
                gettext(locale, "Dynamic theme"),
                gettext(
                    locale,
                    "Take the accent colour and a trace of the panels' colour from the playing cover.",
                ),
                |settings| &mut settings.dynamic_theme,
            ),
        ],
    )
}

/// Follow system's own light and dark palettes. Omarchy's palette already
/// follows the desktop, so they are offered only without it.
fn pair_row(app: &App, base: fastframe_theme::Base) -> Row {
    let locale = app.locale;
    let (title, usage) = match base {
        fastframe_theme::Base::Light => (
            gettext(locale, "Light mode theme"),
            gettext(
                locale,
                "Used while your computer is in light mode. Only light themes are listed.",
            ),
        ),
        fastframe_theme::Base::Dark => (
            gettext(locale, "Dark mode theme"),
            gettext(
                locale,
                "Used while your computer is in dark mode. Only dark themes are listed.",
            ),
        ),
    };
    let detail = theme::pair_detail(&app.custom_themes, locale, &app.settings.theme_pair, base);
    let name = title.clone();
    Row::new(
        title,
        if detail.is_empty() { usage } else { detail },
        move |app, ui| {
            pair_picker(app, ui, base, &name);
            false
        },
    )
    .when(
        app.settings.custom_theme.is_none()
            && app.settings.theme == ThemeChoice::System
            && !app.custom_themes.follows_omarchy(),
    )
}

fn now_playing(app: &App) -> Section {
    let locale = app.locale;
    let visualizers = app.visualizers_available();
    Section::new(
        gettext(locale, "Now playing"),
        vec![
            Row::choice(
                gettext(locale, "Ambient light"),
                gettext(
                    locale,
                    "A soft light in the playing cover's colours moves behind the panels while music plays.",
                ),
                vec![
                    (AmbientLight::Off, gettext(locale, "Off")),
                    (AmbientLight::Glow, gettext(locale, "Glow")),
                    (AmbientLight::Aurora, gettext(locale, "Aurora")),
                    (AmbientLight::Breathe, gettext(locale, "Breathe")),
                ],
                app.settings.ambient_light,
                |app, light| {
                    app.settings.ambient_light = light;
                    true
                },
            ),
            Row::choice(
                gettext(locale, "Player bar visualizer"),
                gettext(
                    locale,
                    "Show the song moving behind the player bar's controls while it plays here.",
                ),
                vec![
                    (PlayerBarVis::Off, gettext(locale, "Off")),
                    (PlayerBarVis::Spectrum, gettext(locale, "Spectrum")),
                    (PlayerBarVis::Waveform, gettext(locale, "Waveform")),
                ],
                app.settings.player_bar_vis,
                |app, mode| {
                    app.settings.player_bar_vis = mode;
                    true
                },
            )
            .when(visualizers),
            Row::switch(
                gettext(locale, "Click player bar to change visualizer"),
                gettext(
                    locale,
                    "Allow clicks on empty player bar space to cycle the visualizer.",
                ),
                |settings| &mut settings.player_bar_vis_click,
            )
            .when(visualizers),
            Row::new(
                gettext(locale, "Frame rate"),
                gettext(
                    locale,
                    "How often the player bar visualizer draws. Lower rates use fewer resources.",
                ),
                |app, ui| {
                    let palette = app.palette;
                    let screen = app.visualiser_screen_hz();
                    let current = app.settings.visualizer_fps;
                    let Some(rate) = frame_rate_dial(ui, &palette, app.locale, screen, current)
                    else {
                        return false;
                    };
                    app.settings.visualizer_fps = rate;
                    true
                },
            )
            .when(visualizers),
        ],
    )
}

fn interface(app: &App) -> Section {
    let locale = app.locale;
    let titlebar = gettext(locale, "Custom title bar");
    Section::new(
        // Translators: a group of settings: language, zoom, compact lists and the title bar.
        gettext(locale, "Interface"),
        vec![
            Row::new(
                gettext(locale, "Language"),
                gettext(
                    locale,
                    "System follows your computer's language. Untranslated text stays in English.",
                ),
                |app, ui| {
                    language_picker(app, ui);
                    false
                },
            ),
            Row::new(
                gettext(locale, "Interface zoom"),
                crate::ui::keys::platform_shortcut(
                    &gettext(
                        locale,
                        "Ctrl+Plus and Ctrl+Minus work anywhere; Ctrl+0 resets.",
                    ),
                    &gettext(
                        locale,
                        "Cmd+Plus and Cmd+Minus work anywhere; Cmd+0 resets.",
                    ),
                )
                .to_owned(),
                zoom_control,
            ),
            Row::switch(
                gettext(locale, "Compact library sidebar"),
                gettext(locale, "Show names without covers in the sidebar."),
                |settings| &mut settings.sidebar_compact,
            ),
            Row::switch(
                gettext(locale, "Compact track list"),
                gettext(locale, "Show each track on one line without a cover."),
                |settings| &mut settings.tracklist_compact,
            ),
            Row::new(
                titlebar.clone(),
                gettext(
                    locale,
                    "Draw Spotifast's own title bar and window buttons instead of the desktop's.",
                ),
                move |app, ui| {
                    let palette = app.palette;
                    let mut custom = app.settings.custom_titlebar;
                    if crate::ui::widgets::switch(ui, &palette, &titlebar, &mut custom).changed() {
                        app.actions.push(Action::SetCustomTitlebar(custom));
                    }
                    false
                },
            )
            .when(cfg!(target_os = "linux") || app.windows_controls_visible()),
        ],
    )
}

fn zoom_control(app: &mut App, ui: &mut Ui) -> bool {
    let palette = app.palette;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let mut zoom = app.settings.zoom;
        // Laid right to left, so the plus goes first.
        if theme::soft_button(ui, &palette, None, "+", false).clicked() {
            zoom = (zoom + ZOOM_STEP).min(2.5);
        }
        let shown = format!("{:.0}%", zoom * 100.0);
        theme::text(ui, shown, theme::medium(13.5), palette.text);
        if theme::soft_button(ui, &palette, None, "-", false).clicked() {
            zoom = (zoom - ZOOM_STEP).max(0.5);
        }
        if (zoom - app.settings.zoom).abs() > 0.001 {
            app.settings.zoom = zoom;
            ui.ctx().set_zoom_factor(zoom);
            app.mark_settings_dirty();
        }
    });
    false
}

fn theme_picker(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let theme_title = gettext(locale, "Theme");
    let theme_guide = gettext(locale, "How to make a theme");
    let themes_folder = gettext(locale, "Open themes folder");
    ui.with_layout(Layout::top_down(Align::Max), |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let selected = app
            .settings
            .custom_theme
            .as_deref()
            .map(|filename| fastframe_theme::display_name(filename).into())
            .unwrap_or_else(|| app.settings.theme.label(locale));
        let response = egui::ComboBox::from_id_salt("appearance_theme")
            .selected_text(selected.as_ref())
            .width(200.0_f32.min(ui.available_width()))
            .show_ui(ui, |ui| {
                for choice in ThemeChoice::ALL {
                    if ui
                        .selectable_label(
                            app.settings.custom_theme.is_none() && app.settings.theme == choice,
                            choice.label(locale).as_ref(),
                        )
                        .clicked()
                    {
                        app.actions.push(Action::SetTheme(choice));
                    }
                }
                if app.custom_themes.picker_themes().next().is_some() {
                    ui.separator();
                }
                for theme in app.custom_themes.picker_themes() {
                    if ui
                        .selectable_label(
                            app.settings.custom_theme.as_deref() == Some(theme.filename.as_str()),
                            fastframe_theme::display_name(&theme.filename),
                        )
                        .clicked()
                    {
                        app.actions
                            .push(Action::SetCustomTheme(theme.filename.clone()));
                    }
                }
            });
        response.response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(
                egui::Role::ComboBox,
                ui.is_enabled(),
                theme_title.as_ref(),
            );
            info.current_text_value = Some(selected.to_string());
            info
        });
        // The guide to writing a theme sits beside the folder
        // it goes in, and above it when both do not fit.
        let (guide, folder) = (&theme_guide, &themes_folder);
        let gap = 6.0;
        let mut buttons = |ui: &mut egui::Ui| {
            if theme::soft_button(ui, &palette, Some(Icon::Globe), guide, false).clicked() {
                app.actions.push(Action::OpenUrl(THEMES_GUIDE_URL.into()));
            }
            if theme::soft_button(ui, &palette, Some(Icon::ExternalLink), folder, false).clicked() {
                app.actions.push(Action::OpenThemesFolder);
            }
        };
        let both = theme::soft_button_width(ui, guide) + theme::soft_button_width(ui, folder) + gap;
        if ui.available_width() >= both {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                buttons(ui);
            });
        } else {
            ui.spacing_mut().item_spacing.y = gap;
            buttons(ui);
        }
    });
}

/// A band's frequency the short way: 60, 170, 1K, 16K.
/// The interface language: System first, then each language by its own name,
/// so a reader can find theirs whatever language the app is showing.
/// Follow system's palette for light or dark mode: Spotifast's own, or a
/// palette file of that base.
fn pair_picker(app: &mut App, ui: &mut egui::Ui, base: fastframe_theme::Base, name: &str) {
    let locale = app.locale;
    let own = match base {
        fastframe_theme::Base::Light => ThemeChoice::Light,
        fastframe_theme::Base::Dark => ThemeChoice::Dark,
    }
    .label(locale);
    let current = app.settings.theme_pair.filename(base).map(str::to_owned);
    let selected = current.as_deref().map_or_else(
        || own.clone(),
        |filename| fastframe_theme::display_name(filename).to_owned().into(),
    );
    let salt = match base {
        fastframe_theme::Base::Light => "appearance_light_theme",
        fastframe_theme::Base::Dark => "appearance_dark_theme",
    };
    let response = egui::ComboBox::from_id_salt(salt)
        .selected_text(selected.as_ref())
        .width(200.0_f32.min(ui.available_width()))
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(current.is_none(), own.as_ref())
                .clicked()
                && current.is_some()
            {
                app.actions.push(Action::SetPairTheme(base, None));
            }
            let mut themes = app.custom_themes.pair_themes(base).peekable();
            if themes.peek().is_some() {
                ui.separator();
            }
            for theme in themes {
                let chosen = current.as_deref() == Some(theme.filename.as_str());
                if ui
                    .selectable_label(chosen, fastframe_theme::display_name(&theme.filename))
                    .clicked()
                    && !chosen
                {
                    app.actions
                        .push(Action::SetPairTheme(base, Some(theme.filename.clone())));
                }
            }
        });
    response.response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), name);
        info.current_text_value = Some(selected.to_string());
        info
    });
}

fn language_picker(app: &mut App, ui: &mut egui::Ui) {
    let locale = app.locale;
    let system = pgettext(locale, "language", "System");
    let current = app.settings.language;
    let selected = match current {
        LanguageChoice::System => system.clone(),
        LanguageChoice::Locale(chosen) => chosen.native_name().into(),
    };
    let response = egui::ComboBox::from_id_salt("interface_language")
        .selected_text(selected.as_ref())
        .width(200.0_f32.min(ui.available_width()))
        // As many languages as a menu holds before it scrolls, not five.
        .height(1000.0)
        .show_ui(ui, |ui| {
            let choices = std::iter::once((LanguageChoice::System, system.clone())).chain(
                crate::i18n::LOCALES
                    .iter()
                    .map(|&each| (LanguageChoice::Locale(each), each.native_name().into())),
            );
            for (choice, label) in choices {
                if ui
                    .selectable_label(current == choice, label.as_ref())
                    .clicked()
                    && current != choice
                {
                    app.actions.push(Action::SetLanguage(choice));
                }
            }
        });
    let name = gettext(locale, "Language");
    response.response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), name.as_ref());
        info.current_text_value = Some(selected.to_string());
        info
    });
}

/// Fills a settings slider's rail up to the handle with the accent. The
/// rail keeps the theme's colours and rounding: egui carries that fill past
/// the handle's centre by the widgets' corner radius, so a pill radius here
/// would show the accent beyond the handle.
pub(super) fn slider_rail_style(style: &mut egui::Style, palette: &Palette) {
    style.visuals.selection.bg_fill = palette.accent;
    style.visuals.slider_trailing_fill = true;
}

/// Shapes a settings slider's value box like the pill-shaped buttons in the
/// other settings rows.
pub(super) fn slider_value_style(style: &mut egui::Style, palette: &Palette) {
    style.visuals.widgets.inactive.bg_fill = palette.surface;
    style.visuals.widgets.hovered.bg_fill = palette.surface_hover;
    style.visuals.widgets.active.bg_fill = palette.surface_active;
    let pill = CornerRadius::same(theme::CONTROL_RADIUS);
    for widget in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        widget.corner_radius = pill;
    }
    style
        .text_styles
        .insert(egui::TextStyle::Button, theme::medium(13.0));
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
}

/// A settings slider with its value box beside it, where egui's own slider
/// would put it. The two are drawn apart so each keeps its own rounding;
/// `slider` and `value` set up each part for `number` over `range`.
pub(super) fn setting_slider<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    palette: &Palette,
    number: &mut N,
    range: std::ops::RangeInclusive<N>,
    slider: impl FnOnce(egui::Slider<'_>) -> egui::Slider<'_>,
    value: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> egui::Response {
    ui.horizontal(|ui| {
        let moved = ui
            .scope(|ui| {
                slider_rail_style(ui.style_mut(), palette);
                ui.add(slider(egui::Slider::new(number, range.clone())).show_value(false))
            })
            .inner;
        let typed = ui
            .scope(|ui| {
                slider_value_style(ui.style_mut(), palette);
                ui.add(value(egui::DragValue::new(number).range(range)))
            })
            .inner;
        moved | typed
    })
    .inner
}

/// A frame-rate dial: 30, 60, the screen's rate once known, the current rate
/// and Uncapped. Returns the rate a move lands on.
fn frame_rate_dial(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
    screen_hz: u32,
    fps: u32,
) -> Option<u32> {
    // The dial stops at the rates worth having and passes
    // through nothing in between, the way a gear lever does.
    let stops = crate::vis::fps_stops(screen_hz, fps);
    let last = stops.len().saturating_sub(1);
    let mut at = stops.iter().position(|rate| *rate == fps).unwrap_or(1);
    let labels: Vec<String> = stops
        .iter()
        .map(|rate| crate::vis::fps_label(locale, *rate, screen_hz))
        .collect();
    let shown = labels.clone();
    let typed = stops.clone();
    let changed = setting_slider(
        ui,
        palette,
        &mut at,
        0..=last,
        |slider| slider.step_by(1.0),
        // A drag moves one stop every twenty points.
        |value| {
            value
                .speed(0.05)
                .custom_formatter(move |value, _| {
                    shown
                        .get((value.round().max(0.0) as usize).min(shown.len() - 1))
                        .cloned()
                        .unwrap_or_default()
                })
                .custom_parser(move |text| {
                    // A rate typed in lands on the nearest stop, since
                    // the stops are all this dial can hold.
                    let text = text.trim().to_lowercase();
                    if text.starts_with("un") {
                        return Some(typed.len().saturating_sub(1) as f64);
                    }
                    let wanted: u32 = text
                        .trim_end_matches("fps")
                        .trim()
                        .split(',')
                        .next()?
                        .trim()
                        .parse()
                        .ok()?;
                    typed
                        .iter()
                        .enumerate()
                        .filter(|(_, rate)| **rate > 0)
                        .min_by_key(|(_, rate)| rate.abs_diff(wanted))
                        .map(|(index, _)| index as f64)
                })
        },
    )
    .changed();
    if changed {
        stops.get(at).copied()
    } else {
        None
    }
}
