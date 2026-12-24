//! The Settings page: a menu of areas beside the chosen area's groups of rows.
//!
//! Each area is a module that lists its `Section`s. A `Row` carries its
//! own text and control, so the search and the page read the same list and a
//! row can move between groups without touching anything else.

mod about;
mod account;
mod appearance;
mod playback;
mod sound;
mod storage;
mod system;

use std::borrow::Cow;

use egui::{Align, CornerRadius, Frame, Layout, Margin, Stroke, Ui, Vec2};

use crate::app::App;
use crate::i18n::{Locale, gettext, pgettext};
use crate::model::{Action, Page};
use crate::theme::{self, Icon, Palette};

use super::widgets;

pub(super) use account::spotify_access_control;

/// Set while a playback setting waits for the player to restart.
const PLAYBACK_DIRTY_ID: &str = "playback-settings-dirty";
pub(crate) const PERSONAL_APP_FOCUS_ID: &str = "focus-personal-app-setup";
const SETTINGS_FILTER_ID: &str = "settings-filter";

/// The menu's width beside the rows.
const MENU_WIDTH: f32 = 184.0;
/// Between the menu and the rows.
const MENU_GAP: f32 = 28.0;
/// The widest the rows grow, so a control stays near its text.
const ROWS_WIDTH: f32 = 760.0;
/// Below this the menu turns into a row of chips over the rows.
const MENU_BREAKPOINT: f32 = 720.0;
/// Between two choices of one row.
const CHOICE_GAP: f32 = 6.0;

type Text = Cow<'static, str>;
/// Draws a row's control and says whether it changed the saved settings.
type Control = Box<dyn FnOnce(&mut App, &mut Ui) -> bool>;

/// The areas the menu lists, in its order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Area {
    #[default]
    Account,
    Playback,
    Sound,
    Appearance,
    Storage,
    System,
    About,
}

impl Area {
    const ALL: [Self; 7] = [
        Self::Account,
        Self::Playback,
        Self::Sound,
        Self::Appearance,
        Self::Storage,
        Self::System,
        Self::About,
    ];

    fn label(self, locale: Locale) -> Text {
        match self {
            Self::Account => gettext(locale, "Account"),
            Self::Playback => pgettext(locale, "settings", "Playback"),
            // Translators: the area of Settings with audio quality and the equalizer.
            Self::Sound => pgettext(locale, "settings", "Sound"),
            Self::Appearance => gettext(locale, "Appearance"),
            Self::Storage => gettext(locale, "Storage"),
            Self::System => pgettext(locale, "settings", "System"),
            Self::About => gettext(locale, "About"),
        }
    }

    /// The area a demo shot names, such as `settings-sound`.
    #[cfg(feature = "demo")]
    pub(crate) fn from_demo(name: &str) -> Option<Self> {
        Some(match name {
            "settings-account" => Self::Account,
            "settings-playback" => Self::Playback,
            "settings-sound" => Self::Sound,
            "settings-appearance" => Self::Appearance,
            "settings-storage" => Self::Storage,
            "settings-system" => Self::System,
            "settings-about" => Self::About,
            _ => return None,
        })
    }

    fn icon(self) -> Icon {
        match self {
            Self::Account => Icon::User,
            Self::Playback => Icon::CirclePlay,
            Self::Sound => Icon::AudioLines,
            Self::Appearance => Icon::Moon,
            Self::Storage => Icon::Disc,
            Self::System => Icon::Laptop,
            Self::About => Icon::Info,
        }
    }

    fn sections(self, app: &App) -> Vec<Section> {
        match self {
            Self::Account => account::sections(app),
            Self::Playback => playback::sections(app),
            Self::Sound => sound::sections(app),
            Self::Appearance => appearance::sections(app),
            Self::Storage => storage::sections(app),
            Self::System => system::sections(app),
            Self::About => about::sections(app),
        }
    }
}

/// How a row lays its control out.
enum Body {
    /// Text alone.
    Note,
    /// The control beside the text, as wide as the measure says.
    Beside(Box<dyn Fn(&Ui) -> f32>, Control),
    /// The control on lines of its own under the text.
    Under(Control),
    /// The control draws the whole row.
    Whole(Control),
}

/// One setting: what it says, the words a search finds it by, its control.
pub(super) struct Row {
    title: Text,
    description: Text,
    keywords: String,
    available: bool,
    restarts_player: bool,
    body: Body,
}

impl Row {
    fn with(title: impl Into<Text>, description: impl Into<Text>, body: Body) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            keywords: String::new(),
            available: true,
            restarts_player: false,
            body,
        }
    }

    /// A row that only says something.
    pub(super) fn note(title: impl Into<Text>, description: impl Into<Text>) -> Self {
        Self::with(title, description, Body::Note)
    }

    /// A row with a control of the usual width.
    pub(super) fn new(
        title: impl Into<Text>,
        description: impl Into<Text>,
        control: impl FnOnce(&mut App, &mut Ui) -> bool + 'static,
    ) -> Self {
        Self::sized(title, description, |_| 0.0, control)
    }

    /// A row whose control needs the width `measure` returns.
    fn sized(
        title: impl Into<Text>,
        description: impl Into<Text>,
        measure: impl Fn(&Ui) -> f32 + 'static,
        control: impl FnOnce(&mut App, &mut Ui) -> bool + 'static,
    ) -> Self {
        let body = Body::Beside(Box::new(measure), Box::new(control));
        Self::with(title, description, body)
    }

    /// A row whose control takes the full width under the text.
    fn under(
        title: impl Into<Text>,
        description: impl Into<Text>,
        control: impl FnOnce(&mut App, &mut Ui) -> bool + 'static,
    ) -> Self {
        Self::with(title, description, Body::Under(Box::new(control)))
    }

    /// A row drawn whole by its control; `title` is what a search finds.
    fn whole(
        title: impl Into<Text>,
        control: impl FnOnce(&mut App, &mut Ui) -> bool + 'static,
    ) -> Self {
        Self::with(title, "", Body::Whole(Box::new(control)))
    }

    /// A switch over one saved setting.
    fn switch(
        title: impl Into<Text>,
        description: impl Into<Text>,
        field: fn(&mut crate::settings::Settings) -> &mut bool,
    ) -> Self {
        let title = title.into();
        let name = title.clone();
        Self::new(title, description, move |app, ui| {
            let palette = app.palette;
            widgets::switch(ui, &palette, &name, field(&mut app.settings)).changed()
        })
    }

    /// One of a few choices, side by side where they fit and otherwise
    /// wrapped onto more lines. `pick` stores the choice and says whether settings changed.
    fn choice<T: Copy + PartialEq + 'static>(
        title: impl Into<Text>,
        description: impl Into<Text>,
        choices: Vec<(T, Text)>,
        current: T,
        pick: impl FnOnce(&mut App, T) -> bool + 'static,
    ) -> Self {
        let labels: Vec<Text> = choices.iter().map(|(_, label)| label.clone()).collect();
        let width = move |ui: &Ui| {
            labels
                .iter()
                .map(|label| theme::soft_button_width(ui, label))
                .sum::<f32>()
                + CHOICE_GAP * labels.len().saturating_sub(1) as f32
        };
        let measure = width.clone();
        Self::sized(title, description, measure, move |app, ui| {
            let palette = app.palette;
            let mut picked = None;
            let mut choose = |ui: &mut Ui, (value, label): &(T, Text)| {
                if theme::soft_button(ui, &palette, None, label, *value == current).clicked()
                    && *value != current
                {
                    picked = Some(*value);
                }
            };
            if ui.available_width() >= width(ui) {
                // Beside the words the control runs right to left, so the last
                // choice goes first; on a line of its own it reads forward.
                let backwards = ui.layout().prefer_right_to_left();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = CHOICE_GAP;
                    if backwards {
                        choices.iter().rev().for_each(|each| choose(ui, each));
                    } else {
                        choices.iter().for_each(|each| choose(ui, each));
                    }
                });
            } else {
                // As many to a line as fit, in reading order.
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(CHOICE_GAP, CHOICE_GAP);
                    choices.iter().for_each(|each| choose(ui, each));
                });
            }
            picked.is_some_and(|value| pick(app, value))
        })
    }

    /// Whether the row exists here: a platform, a player or a state.
    pub(super) fn when(mut self, available: bool) -> Self {
        self.available &= available;
        self
    }

    /// The built-in player reads the setting only when it starts.
    fn restarts_player(mut self) -> Self {
        self.restarts_player = true;
        self
    }

    /// More words a search finds the row by.
    pub(super) fn keywords(mut self, words: impl Into<String>) -> Self {
        self.keywords = words.into();
        self
    }

    fn matches(&self, needle: &str) -> bool {
        [&*self.title, &*self.description, &*self.keywords]
            .iter()
            .any(|text| text.to_lowercase().contains(needle))
    }

    fn show(self, app: &mut App, ui: &mut Ui) {
        let palette = app.palette;
        let changed = match self.body {
            Body::Note => {
                widgets::setting_note(ui, &palette, &self.title, &self.description);
                false
            }
            Body::Beside(measure, control) => {
                let width = measure(ui);
                let mut changed = false;
                widgets::setting_row_sized(
                    ui,
                    &palette,
                    &self.title,
                    &self.description,
                    width,
                    |ui| changed = control(app, ui),
                );
                changed
            }
            Body::Under(control) => {
                widgets::setting_note(ui, &palette, &self.title, &self.description);
                control(app, ui)
            }
            Body::Whole(control) => control(app, ui),
        };
        if changed {
            app.actions.push(Action::SettingsChanged);
            if self.restarts_player {
                set_player_restart_due(ui.ctx(), true);
            }
        }
    }
}

/// A titled group of rows on one card.
pub(super) struct Section {
    title: Text,
    keywords: String,
    rows: Vec<Row>,
}

impl Section {
    pub(super) fn new(title: impl Into<Text>, rows: Vec<Row>) -> Self {
        Self {
            title: title.into(),
            keywords: String::new(),
            rows,
        }
    }

    /// Words that find the whole group.
    pub(super) fn keywords(mut self, words: impl Into<String>) -> Self {
        self.keywords = words.into();
        self
    }

    /// Leave only the rows that exist here and answer to `needle`, which is
    /// trimmed and lowercase. The group's own name brings all its rows.
    fn filter(mut self, needle: &str, area: &str) -> Option<Self> {
        let whole = [&*self.title, &*self.keywords, area]
            .iter()
            .any(|text| text.to_lowercase().contains(needle));
        self.rows
            .retain(|row| row.available && (whole || row.matches(needle)));
        (!self.rows.is_empty()).then_some(self)
    }

    fn show(self, app: &mut App, ui: &mut Ui) {
        let palette = app.palette;
        theme::text(ui, self.title, theme::semibold(15.0), palette.text);
        ui.add_space(8.0);
        let restarts = self.rows.iter().any(|row| row.restarts_player);
        Frame::new()
            .fill(
                palette
                    .surface
                    .gamma_multiply(if palette.dark { 0.7 } else { 1.0 }),
            )
            .stroke(Stroke::new(1.0, palette.outline))
            .corner_radius(CornerRadius::same(theme::RADIUS + 2))
            // Every row leaves 10 points below itself for the next one, so the
            // bottom margin is that much less than the top one (#1037).
            .inner_margin(Margin {
                left: 20,
                right: 20,
                top: 16,
                bottom: 6,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (index, row) in self.rows.into_iter().enumerate() {
                    if index > 0 {
                        hairline(ui, &palette);
                    }
                    row.show(app, ui);
                }
                if restarts && player_restart_due(ui.ctx()) {
                    hairline(ui, &palette);
                    restart_player_row(app, ui);
                }
            });
        ui.add_space(24.0);
    }
}

/// The line between two rows, with the next row's space under it.
fn hairline(ui: &mut Ui, palette: &Palette) {
    let y = ui.cursor().top();
    ui.painter().hline(
        ui.max_rect().x_range(),
        y,
        Stroke::new(1.0, palette.text.gamma_multiply(0.08)),
    );
    ui.add_space(12.0);
}

fn player_restart_due(ctx: &egui::Context) -> bool {
    let id = egui::Id::unique(PLAYBACK_DIRTY_ID);
    ctx.data(|data| data.get_temp(id)).unwrap_or(false)
}

fn set_player_restart_due(ctx: &egui::Context, due: bool) {
    let id = egui::Id::unique(PLAYBACK_DIRTY_ID);
    ctx.data_mut(|data| data.insert_temp(id, due));
}

/// Offered under the changed rows: restarting interrupts the music, so the
/// listener chooses when.
fn restart_player_row(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(10.0);
        let apply = gettext(locale, "Apply and restart playback");
        if theme::pill_button(ui, &palette, &apply, true).clicked() {
            app.actions.push(Action::RestartEngine);
            set_player_restart_due(ui.ctx(), false);
        }
        theme::subtle(
            ui,
            &palette,
            &gettext(locale, "Restart local playback to apply these settings."),
        );
    });
    ui.add_space(10.0);
}

/// Forget the search text, so a flow that lands on a specific row (like the
/// Personal App setup) always finds that row visible and focusable.
pub(crate) fn clear_search(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<String>(egui::Id::unique(SETTINGS_FILTER_ID)));
}

/// The menu of areas. `current` is none while a search looks through them all.
fn menu(app: &App, ui: &mut Ui, current: Option<Area>) -> Option<Area> {
    let palette = app.palette;
    let mut picked = None;
    ui.spacing_mut().item_spacing.y = 2.0;
    for area in Area::ALL {
        let label = area.label(app.locale);
        let on = current == Some(area);
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), egui::Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), on, label.as_ref())
        });
        let hover = crate::motion::toggle(
            ui.ctx(),
            response.id,
            response.hovered(),
            crate::motion::QUICK,
        );
        let fill = if on {
            palette.surface_active
        } else {
            palette.surface_hover.gamma_multiply(hover)
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(theme::RADIUS), fill);
        if response.has_focus() {
            painter.rect_stroke(
                rect,
                CornerRadius::same(theme::RADIUS),
                Stroke::new(2.0, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        let ink = if on {
            palette.text
        } else {
            palette.secondary.lerp_to_gamma(palette.text, hover)
        };
        theme::paint_icon(
            ui,
            area.icon(),
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + 22.0, rect.center().y),
                Vec2::splat(17.0),
            ),
            17.0,
            ink,
        );
        let font = if on {
            theme::semibold(14.0)
        } else {
            theme::medium(14.0)
        };
        let galley = crate::bidi::layout(
            ui.painter(),
            &label,
            font,
            ink,
            rect.width() - 54.0,
            1,
            None,
        );
        let at = egui::pos2(rect.left() + 42.0, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, ink);
        if response.clicked() {
            picked = Some(area);
        }
    }
    picked
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let filter_id = egui::Id::unique(SETTINGS_FILTER_ID);
    #[cfg(feature = "demo")]
    if let Some(filter) = app.demo_settings_filter.take() {
        ui.data_mut(|data| data.insert_temp(filter_id, filter));
    }
    let mut filter: String = ui.data(|data| data.get_temp(filter_id)).unwrap_or_default();
    let area = app.settings_area;

    ui.add_space(8.0);
    let title = gettext(locale, "Settings");
    theme::text(ui, title, theme::bold(28.0), palette.text);
    ui.add_space(12.0);
    widgets::search_field(
        ui,
        &palette,
        locale,
        egui::Id::unique("settings-search-field"),
        &mut filter,
        &gettext(locale, "Search settings"),
        ui.available_width().min(400.0),
    );
    ui.add_space(16.0);
    let needle = filter.trim().to_lowercase();
    let searching = !needle.is_empty();
    let current = (!searching).then_some(area);

    let picked = if ui.available_width() < MENU_BREAKPOINT {
        let labels = Area::ALL.map(|area| (Some(area), area.label(locale)));
        let labels: Vec<_> = labels
            .iter()
            .map(|(area, label)| (*area, label.as_ref()))
            .collect();
        let picked = widgets::chips(ui, &palette, &labels, current).flatten();
        ui.add_space(16.0);
        rows(app, ui, area, &needle);
        picked
    } else {
        let full = ui.available_rect_before_wrap();
        // The menu keeps to the top of the window as the rows scroll by.
        let top = full.top().max(ui.clip_rect().top() + 12.0);
        let rows_x = full.left() + MENU_WIDTH + MENU_GAP;
        let rows_width = (full.width() - MENU_WIDTH - MENU_GAP).min(ROWS_WIDTH);
        let at = |x: f32, y: f32, width: f32| {
            egui::Rect::from_min_size(egui::pos2(x, y), Vec2::new(width, f32::INFINITY))
        };
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(at(rows_x, full.top(), rows_width))
                .layout(Layout::top_down(Align::Min)),
            |ui| rows(app, ui, area, &needle),
        );
        ui.new_child(
            egui::UiBuilder::new()
                .id_salt("settings-menu")
                .max_rect(at(full.left(), top, MENU_WIDTH))
                .layout(Layout::top_down(Align::Min)),
        )
        .scope(|ui| menu(app, ui, current))
        .inner
    };
    if let Some(picked) = picked {
        filter.clear();
        app.settings_area = picked;
        // Another area starts at its top, however far the last one scrolled.
        app.restore_scroll = Some((Page::Settings.encode(), 0.0));
    }
    ui.data_mut(|data| data.insert_temp(filter_id, filter));
}

/// The area's groups, or everything the search finds in any area.
fn rows(app: &mut App, ui: &mut Ui, area: Area, needle: &str) {
    let locale = app.locale;
    let areas: &[Area] = if needle.is_empty() {
        &[area]
    } else {
        &Area::ALL
    };
    let mut found = false;
    for area in areas {
        let label = area.label(locale);
        let mut measured = false;
        for section in area.sections(app) {
            let Some(section) = section.filter(needle, &label) else {
                continue;
            };
            if *area == Area::Storage && !measured {
                measured = true;
                app.storage_usage.update(&app.dirs, ui.ctx());
            }
            found = true;
            section.show(app, ui);
        }
    }
    if !found {
        let palette = app.palette;
        widgets::empty_state(
            ui,
            &palette,
            Icon::Search,
            // Translators: {query} is the text typed into the settings search field.
            &gettext(locale, "No settings for “{query}”").replace("{query}", needle),
            &gettext(locale, "Try fewer words, or check the spelling."),
        );
    }
}

/// A one-line text field in a row's control.
fn text_field(app: &App, ui: &mut Ui, edit: egui::TextEdit<'_>, width: f32) -> egui::Response {
    Frame::new()
        .fill(app.palette.surface)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            let edit = edit.frame(Frame::NONE).desired_width(width);
            widgets::text_edit(ui, app.locale, edit)
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::about::RELEASE_NOTES_URL;
    use super::appearance::{setting_slider, slider_rail_style, slider_value_style};
    use super::sound::eq_preset_controls;
    use super::system::{start_with_computer_choices, start_with_computer_detail};
    use super::{Row, Section};

    /// macOS has a menu bar where Linux and Windows have a tray, and the
    /// start-up choices say so (#1006).
    #[test]
    fn starting_hidden_names_the_menu_bar_on_macos_and_the_tray_elsewhere() {
        use fastframe_autostart::{Start, State};
        let locale = crate::i18n::Locale::English;
        let [_, _, (_, hidden)] = start_with_computer_choices(locale);
        let texts = [
            hidden.into_owned(),
            start_with_computer_detail(
                locale,
                Some(State::On(Start::Hidden)),
                Some(Start::Hidden),
                false,
            )
            .into_owned(),
            start_with_computer_detail(locale, Some(State::Off), None, true).into_owned(),
        ];
        for text in texts {
            if cfg!(target_os = "macos") {
                assert!(
                    text.contains("menu bar") && !text.contains("tray"),
                    "{text}"
                );
            } else {
                assert!(
                    text.contains("tray") && !text.contains("menu bar"),
                    "{text}"
                );
            }
        }
    }

    /// Save preset saves the typed name, and the saved preset in use offers
    /// its Delete (#702).
    #[test]
    fn equalizer_preset_controls_save_and_delete_by_name() {
        use crate::model::Action;
        use egui::accesskit::{Action as AccessibleAction, ActionRequest, TreeId};
        let root = std::env::temp_dir().join(format!(
            "spotifast-eq-presets-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let mut app = crate::app::App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            crate::settings::Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::install(&ctx);
        let frame = |app: &mut crate::app::App, current: Option<&str>, events| {
            app.actions.clear();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| eq_preset_controls(app, ui, current),
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        let click = |tree: &egui::accesskit::TreeUpdate, label: &str| {
            let (id, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap_or_else(|| panic!("missing {label}"));
            assert!(!node.is_disabled(), "{label} is enabled");
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                target_tree: TreeId::ROOT,
                target_node: *id,
                action: AccessibleAction::Click,
                data: None,
            })]
        };
        let tree = frame(&mut app, None, vec![]);
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Save preset") && node.is_disabled()),
            "nothing to save without a name"
        );
        assert!(
            !tree.nodes.iter().any(|(_, node)| node
                .label()
                .is_some_and(|label| label.starts_with("Delete"))),
            "a built-in preset cannot be deleted"
        );
        // Type into the field: focus it first, then send the text.
        let field = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == egui::accesskit::Role::TextInput)
            .map(|(id, _)| *id)
            .expect("the name field");
        frame(
            &mut app,
            None,
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                target_tree: TreeId::ROOT,
                target_node: field,
                action: AccessibleAction::Focus,
                data: None,
            })],
        );
        frame(&mut app, None, vec![egui::Event::Text("AirPods".into())]);
        let tree = frame(&mut app, None, vec![]);
        frame(&mut app, None, click(&tree, "Save preset"));
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::SaveEqPreset(name) if name == "AirPods")),
            "{:?}",
            app.actions
        );
        let tree = frame(&mut app, Some("AirPods"), vec![]);
        frame(&mut app, Some("AirPods"), click(&tree, "Delete “AirPods”"));
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::DeleteEqPreset(name) if name == "AirPods"))
        );
        app.backend.shutdown();
    }

    /// About names fastframe, and a search for it finds the button that
    /// opens fastframe.dev.
    #[test]
    fn about_links_to_fastframe() {
        use crate::model::Action;
        use egui::accesskit::{Action as AccessibleAction, ActionRequest, TreeId};
        let root = std::env::temp_dir().join(format!(
            "spotifast-about-fastframe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let mut app = crate::app::App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            crate::settings::Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::install(&ctx);
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique(super::SETTINGS_FILTER_ID),
                "fastframe".to_owned(),
            );
        });
        let frame = |app: &mut crate::app::App, events| {
            app.actions.clear();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| super::show(app, ui),
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        frame(&mut app, vec![]);
        let tree = frame(&mut app, vec![]);
        let (id, _) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("fastframe"))
            .expect("a fastframe button in About");
        frame(
            &mut app,
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                target_tree: TreeId::ROOT,
                target_node: *id,
                action: AccessibleAction::Click,
                data: None,
            })],
        );
        assert!(
            app.actions.iter().any(
                |action| matches!(action, Action::OpenUrl(url) if url == "https://fastframe.dev")
            ),
            "{:?}",
            app.actions
        );
        app.backend.shutdown();
    }

    #[test]
    fn release_notes_open_the_running_version_release_page() {
        assert_eq!(
            RELEASE_NOTES_URL,
            format!(
                "https://github.com/crmne/spotifast/releases/tag/v{}",
                env!("CARGO_PKG_VERSION")
            )
        );
    }

    fn shown(needle: &str) -> Vec<String> {
        let rows = vec![
            Row::note("Normalize volume", "Keep loud and quiet tracks level"),
            Row::note("Autoplay", "Keep playing similar songs").keywords("radio"),
            Row::note("Output buffer", "Only elsewhere").when(false),
        ];
        Section::new("Playback on this computer", rows)
            .filter(needle, "Player")
            .map(|section| {
                section
                    .rows
                    .into_iter()
                    .map(|row| row.title.into())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn an_empty_search_shows_every_row_that_exists_here() {
        assert_eq!(shown(""), ["Normalize volume", "Autoplay"]);
    }

    #[test]
    fn a_search_reads_titles_descriptions_and_keywords() {
        assert_eq!(shown("volume"), ["Normalize volume"]);
        assert_eq!(shown("quiet"), ["Normalize volume"]);
        assert_eq!(shown("radio"), ["Autoplay"]);
        assert!(shown("theme").is_empty());
        assert!(shown("buffer").is_empty(), "not a setting of this computer");
    }

    #[test]
    fn a_group_or_area_name_brings_all_its_rows() {
        for needle in ["this computer", "player"] {
            assert_eq!(shown(needle), ["Normalize volume", "Autoplay"], "{needle}");
        }
    }

    #[test]
    fn the_slider_fill_stops_under_its_handle() {
        let ctx = egui::Context::default();
        let palette = crate::theme::Palette::dark();
        crate::theme::install(&ctx);
        crate::theme::apply(&ctx, &palette);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let mut style = (**ui.style()).clone();
            slider_rail_style(&mut style, &palette);
            // egui paints the accent fill this far past the handle's centre,
            // and the handle's radius is at least this for a slider of the
            // settings' height.
            let overshoot = f32::from(style.visuals.widgets.inactive.corner_radius.nw);
            let handle = style.spacing.interact_size.y / 2.5;
            assert!(overshoot < handle, "{overshoot} >= {handle}");

            slider_value_style(&mut style, &palette);
            assert_eq!(
                style.visuals.widgets.inactive.corner_radius,
                egui::CornerRadius::same(crate::theme::CONTROL_RADIUS)
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_setting_slider_draws_its_rail_and_value_box() {
        let ctx = egui::Context::default();
        let palette = crate::theme::Palette::dark();
        crate::theme::install(&ctx);
        crate::theme::apply(&ctx, &palette);
        let mut value = 42u32;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let response =
                setting_slider(ui, &palette, &mut value, 2..=300, |s| s, |v| v.suffix(" s"));
            // The rail and the box sit side by side, so together they are
            // wider than the rail alone.
            assert!(response.rect.width() > ui.spacing().slider_width);
        });
        output.textures_delta.clear();
    }
}
