//! Navigation arrows, search, and the account menu above every page.

use std::borrow::Cow;
use std::sync::Arc;

use egui::{Align, CornerRadius, Galley, Layout, Sense, Vec2, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, BackgroundActivity, Page};
use crate::theme::{self, Icon, Palette};

/// The gap the bar keeps between everything it lays out.
const ITEM_SPACING: f32 = 8.0;
/// The bar's own side padding; the page's is wider.
const BAR_PADDING: f32 = 16.0;
/// The account avatar, and the icon in each of the three buttons beside it.
const AVATAR_SIZE: f32 = 36.0;
const ICON_BUTTON_ICON: f32 = 19.0;
/// `theme::icon_button` pads its icon by 12 px.
const ICON_BUTTON_SIZE: f32 = ICON_BUTTON_ICON + 12.0;
const SPINNER_SIZE: f32 = 15.0;
/// A badge is as tall as its text plus this, and as wide as its text plus
/// the padding its own label needs.
const BADGE_PADDING_Y: f32 = 12.0;
const DEVICE_BADGE_PADDING: f32 = 28.0;
/// The text starts 24 px in; leave 8 px after it to match the space before
/// the icon.
const UPDATE_BADGE_PADDING: f32 = 32.0;
/// The width the search field aims for, the most it ever takes, and the
/// least it shrinks to before the badges give up their labels instead.
const SEARCH_IDEAL: f32 = 200.0;
const SEARCH_MAX: f32 = 270.0;
const SEARCH_FLOOR: f32 = 130.0;
// After the badges collapse, a right panel can leave less than 130 points.
// Keep the original 80-point minimum inside the page's own toolbar.
const SEARCH_MIN: f32 = 80.0;
/// Everything at the right end whose width never changes: the bar's
/// padding, the avatar, the gap the account menu leaves, the settings button
/// and the spacing between them. The spinner and the badges are measured on
/// top of it because they come and go.
const RIGHT_CONTROLS_WIDTH: f32 = BAR_PADDING + AVATAR_SIZE + 4.0 + NAV_SIDE + 3.0 * ITEM_SPACING;

/// What precedes the field until the bar has drawn once: the page padding,
/// the back, forward and Home buttons and the gaps after them.
const LEAD_GUESS: f32 =
    BAR_PADDING + 2.0 * NAV_SIDE + 3.0 * TAB_ICON_WIDTH + 3.0 * ITEM_SPACING + 3.0 * TAB_GAP;
/// The space between two tabs.
const TAB_GAP: f32 = 4.0;
/// The side of the back and forward squares.
const NAV_SIDE: f32 = 36.0;
/// The tabs' height, and the width of one showing its icon alone.
const TAB_HEIGHT: f32 = 38.0;
const TAB_ICON_WIDTH: f32 = 38.0;
/// A labelled tab's room beside its word: padding, icon and gap.
const TAB_CHROME: f32 = 12.0 + 17.0 + 8.0 + 14.0;
/// A badge collapsed to its icon: a square as tall as its 12.5 pt label.
const BADGE_CHIP: f32 = 15.0 + BADGE_PADDING_Y;

fn lead_id() -> egui::Id {
    egui::Id::unique("topbar-lead")
}

/// The narrowest the bar, and so the page under it, can be before its
/// controls run into each other: the narrowest field, with the spinner and
/// both badges as icons. Counting them even while they are away keeps the
/// panels and the window from changing width as they come and go.
pub fn least_width(ctx: &egui::Context) -> f32 {
    let lead = ctx
        .data(|data| data.get_temp(lead_id()))
        .unwrap_or(LEAD_GUESS);
    least_width_after(lead)
}

fn least_width_after(lead: f32) -> f32 {
    lead + SEARCH_MIN
        + RIGHT_CONTROLS_WIDTH
        + SPINNER_SIZE
        + ITEM_SPACING
        + 2.0 * (ITEM_SPACING + BADGE_CHIP)
}

/// How the top bar divides itself for one window width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TopbarFit {
    /// How wide the search field may be.
    search: f32,
    /// Whether the badges have the room to spell themselves out.
    labels: bool,
}

/// Divide the bar. The search field keeps the half it has always had, but
/// never so much that the right end has to reach over it, and the badges
/// fall back to their icons before the field shrinks past reading size.
///
/// `labelled` and `icons` are what the badges ask for with and without their
/// text, each already including the spacing that precedes it.
fn topbar_fit(room: f32, controls: f32, labelled: f32, icons: f32) -> TopbarFit {
    // SEARCH_IDEAL is above SEARCH_FLOOR, so the clamp below is well ordered.
    let ideal = (room * 0.5).clamp(SEARCH_IDEAL, SEARCH_MAX);
    let labels = room - controls - labelled >= SEARCH_FLOOR;
    let badges = if labels { labelled } else { icons };
    TopbarFit {
        search: (room - controls - badges).clamp(SEARCH_MIN, ideal),
        labels,
    }
}

/// The places the top bar's tabs lead to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Home,
    Library,
    Downloads,
}

impl Tab {
    /// The tab a page sits under; search, the queue and settings sit under
    /// none.
    fn of(page: &Page) -> Option<Self> {
        Some(match page {
            Page::Home | Page::TopSongs | Page::NewReleases => Self::Home,
            Page::LikedSongs
            | Page::Playlists
            | Page::Albums
            | Page::Artists
            | Page::Podcasts
            | Page::Episodes
            | Page::Playlist(_)
            | Page::Album(_)
            | Page::Artist(_)
            | Page::ArtistLikedSongs(_)
            | Page::Show(_)
            | Page::Radio(_)
            | Page::Stats
            | Page::SmartShuffle
            | Page::LocalFiles => Self::Library,
            Page::Downloads => Self::Downloads,
            Page::Search | Page::Queue | Page::Settings => return None,
        })
    }

    fn page(self) -> Page {
        match self {
            Self::Home => Page::Home,
            Self::Library => Page::Playlists,
            Self::Downloads => Page::Downloads,
        }
    }
}

fn tab_list(locale: Locale) -> [(Tab, Icon, Cow<'static, str>); 3] {
    [
        (Tab::Home, Icon::House, gettext(locale, "Home")),
        (Tab::Library, Icon::Library, gettext(locale, "Library")),
        (Tab::Downloads, Icon::Download, gettext(locale, "Downloads")),
    ]
}

/// A tab: its icon, and its word while there is room; filled while the page
/// shown is under it.
fn tab_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    named: bool,
    lit: bool,
) -> egui::Response {
    let color = if lit { palette.text } else { palette.secondary };
    let galley = named.then(|| {
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::medium(13.5), color)
    });
    let width = galley
        .as_ref()
        .map_or(TAB_ICON_WIDTH, |galley| galley.size().x + TAB_CHROME);
    let (rect, response) = ui.allocate_exact_size(vec2(width, TAB_HEIGHT), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), lit, label)
    });
    if ui.is_rect_visible(rect) {
        if lit || response.hovered() || response.has_focus() {
            let fill = if lit {
                palette.surface
            } else {
                palette.surface_hover
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(theme::BUTTON_RADIUS), fill);
        }
        let glyph = if named {
            egui::Rect::from_min_size(
                pos2(rect.left() + 12.0, rect.center().y - 8.5),
                Vec2::splat(17.0),
            )
        } else {
            egui::Rect::from_center_size(rect.center(), Vec2::splat(17.0))
        };
        theme::paint_icon(ui, icon, glyph, 17.0, color);
        if let Some(galley) = galley {
            let at = pos2(glyph.right() + 8.0, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(at, galley, color);
        }
    }
    theme::focus_ring(ui, &response);
    if named {
        response
    } else {
        response.on_hover_text(label)
    }
}

/// The search field, which opens the Search page as it is used.
fn search_box(app: &mut App, ui: &mut egui::Ui, width: f32) {
    let palette = app.palette;
    let locale = app.locale;
    let id = egui::Id::unique("global-search");
    let before = app.search.query.clone();
    if app.search.focus_requested {
        app.search.focus_requested = false;
        // As in browsers, select the query on focus so typing replaces
        // it. Apply the selection before the field draws: egui handles
        // typed text inside `TextEdit::show`, so a character arriving
        // this frame must already see the selection.
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let end = app.search.query.chars().count();
        if end > 0 {
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(end),
                )));
            state.store(ui.ctx(), id);
        }
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    let selected = egui::TextEdit::load_state(ui.ctx(), id)
        .and_then(|state| state.cursor.char_range())
        .is_some_and(|range| !range.is_empty());
    // Elsewhere the field rests empty: an old query in the bar reads
    // as part of the page. It is kept, and shows again on Search.
    // The query also stays while the keyboard is on the field's Clear
    // button, or the button would leave from under it and drop the focus
    // back to the window's start.
    let active = id.with("active");
    let showing = matches!(app.page(), Page::Search)
        || ui.memory(|memory| memory.has_focus(id))
        || ui.data(|data| data.get_temp::<bool>(active).unwrap_or(false));
    let mut resting = String::new();
    let response = super::widgets::search_field(
        ui,
        &palette,
        app.locale,
        id,
        if showing {
            &mut app.search.query
        } else {
            &mut resting
        },
        &gettext(locale, "What do you want to play?"),
        width,
    );
    let within = ui
        .memory(|memory| memory.focused())
        .and_then(|focused| ui.ctx().read_response(focused))
        // The response is the text's own rect; the button stands a little
        // to its side.
        .is_some_and(|focused| {
            response
                .rect
                .expand2(vec2(40.0, 10.0))
                .contains(focused.rect.center())
        });
    let on_field = response.has_focus() || within;
    ui.data_mut(|data| data.insert_temp(active, on_field));
    // Clear empties the field and hands it focus in the same frame.
    // Neither should leave the page: only typing a query does.
    let cleared = app.search.query.is_empty() && !before.is_empty();
    // Tabbing past the field must not leave the page: a click, the
    // search shortcut and typing do.
    let tabbed = ui.input(|input| input.key_pressed(egui::Key::Tab));
    if response.gained_focus() && !tabbed && !cleared && !matches!(app.page(), Page::Search) {
        app.actions.push(Action::Open(Page::Search));
    }
    if app.search.query != before {
        // Typing over a selection, or emptying the field, starts a
        // new query rather than editing the last one.
        if selected || app.search.query.is_empty() {
            app.actions.push(Action::EndSearchRun);
        }
        app.search.typed_at = Some(std::time::Instant::now());
        if !cleared && !matches!(app.page(), Page::Search) {
            app.actions.push(Action::Open(Page::Search));
        }
    }
    if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
        let query = app.search.query.clone();
        app.actions.push(Action::Search(query));
    }
    if response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        response.surrender_focus();
    }
}

/// What a badge asks of the bar, including the spacing before it.
fn badge_width(galley: Option<&Arc<Galley>>, padding: f32, labels: bool) -> f32 {
    galley.map_or(0.0, |galley| {
        ITEM_SPACING
            + if labels {
                galley.size().x + padding
            } else {
                galley.size().y + BADGE_PADDING_Y
            }
    })
}

/// A pill at the right end of the bar: an icon with its label, or the icon
/// alone once the bar is too narrow to spare the room for words.
fn badge(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    galley: Arc<Galley>,
    padding: f32,
    labels: bool,
) -> egui::Response {
    let height = galley.size().y + BADGE_PADDING_Y;
    let size = if labels {
        vec2(galley.size().x + padding, height)
    } else {
        Vec2::splat(height)
    };
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    // Collapsed to its icon the badge has no text on screen, so its label
    // reaches a screen reader as the widget's name.
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), galley.text())
    });
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(theme::RADIUS),
            palette.accent.gamma_multiply(0.16),
        );
    }
    let icon_center = if labels {
        pos2(rect.left() + 14.0, rect.center().y)
    } else {
        rect.center()
    };
    icon.image(palette.accent, 13.0).paint_at(
        ui,
        egui::Rect::from_center_size(icon_center, Vec2::splat(13.0)),
    );
    if labels {
        ui.painter().galley(
            pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0),
            galley,
            palette.accent,
        );
    }
    response
}

fn nav_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(NAV_SIDE),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tooltip));
    if ui.is_rect_visible(rect) {
        let radius = theme::button_radius(rect.height());
        let fill = if enabled && (response.hovered() || response.has_focus()) {
            palette.surface_hover
        } else {
            palette.surface
        };
        ui.painter().rect_filled(rect, radius, fill);
        let color = if !enabled {
            palette.dim
        } else if response.hovered() || response.has_focus() {
            palette.text
        } else {
            palette.secondary
        };
        theme::paint_icon(ui, icon, rect, 18.0, color);
    }
    theme::focus_ring(ui, &response);
    if enabled {
        response.on_hover_text(tooltip)
    } else {
        response
    }
}

/// How tall the bar is in a window `width` wide: the bar itself, the room
/// macOS keeps for its traffic lights, and the caption row it moves under
/// when the window is too narrow to share it.
pub fn height(ctx: &egui::Context, width: f32) -> f32 {
    super::window_controls_reservation(ctx, width).topbar_top
        + theme::top_bar_height()
        + theme::titlebar_inset(ctx)
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let width = ui.available_width();
    let window_controls = super::window_controls_reservation(ui.ctx(), width);
    let left_controls = super::linux_left_controls_width(ui.ctx());
    // Where the titlebar used to be: the bar grows upwards into that space and
    // its empty parts drag the window.
    let inset = theme::titlebar_inset(ui.ctx());
    let content_height = theme::top_bar_height() + inset;
    if fastframe_titlebar::enabled() {
        fastframe_titlebar::drag(
            ui,
            egui::Rect::from_min_size(
                ui.cursor().min,
                vec2(width, content_height + window_controls.topbar_top),
            ),
        );
    }
    // Balance the visible Windows header, including the gap below the
    // control row.
    let top_padding = if cfg!(windows) && fastframe_titlebar::enabled() {
        4.0
    } else {
        0.0
    };
    ui.add_space(window_controls.topbar_top + top_padding);
    ui.allocate_ui_with_layout(
        vec2(width, content_height - top_padding),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(BAR_PADDING + left_controls);
            ui.spacing_mut().item_spacing.x = ITEM_SPACING;
            if nav_button(
                ui,
                &palette,
                Icon::ChevronLeft,
                app.can_go_back(),
                &gettext(locale, "Back"),
            )
            .clicked()
            {
                app.actions.push(Action::Back);
            }
            if nav_button(
                ui,
                &palette,
                Icon::ChevronRight,
                app.can_go_forward(),
                &gettext(locale, "Forward"),
            )
            .clicked()
            {
                app.actions.push(Action::Forward);
            }
            let (line, _) = ui.allocate_exact_size(vec2(1.0, 24.0), Sense::hover());
            ui.painter().rect_filled(line, 0.0, palette.outline);
            // The badges sit at the right end but grow with their text, so
            // measure them here, before the search field takes its share.
            let remote_now = app
                .now_playing()
                .filter(|now| !now.local && !app.targets_own_soloist());
            let device_icon = remote_now
                .as_ref()
                .and_then(|now| now.device_kind.as_deref())
                .map_or(Icon::Speaker, crate::ui::devices::device_icon);
            let device_galley = remote_now.map(|now| {
                let label = match now.device_name {
                    Some(device) => {
                        // Translators: {device} is the name of the device playing the music.
                        gettext(locale, "Playing on {device}").replace("{device}", &device)
                    }
                    None => gettext(locale, "Playing on another device").into_owned(),
                };
                ui.painter()
                    .layout_no_wrap(label, theme::medium(12.5), palette.accent)
            });
            let update = app.update.clone();
            let update_galley = update.as_ref().map(|update| {
                let label = match &app.update_download {
                    crate::updates::DownloadState::Ready(_) => {
                        gettext(locale, "Update ready").into_owned()
                    }
                    crate::updates::DownloadState::Downloading { .. } => {
                        gettext(locale, "Downloading update…").into_owned()
                    }
                    _ => {
                        // Translators: {version} is a version number such as 1.2.0.
                        gettext(locale, "Update to {version}").replace("{version}", &update.version)
                    }
                };
                ui.painter()
                    .layout_no_wrap(label, theme::medium(12.5), palette.accent)
            });
            // Ask once, so the bar reserves room for exactly the spinner it
            // then draws.
            let activity = app.background_activity();
            let busy = activity.is_some();
            let badges = |labels: bool| {
                badge_width(device_galley.as_ref(), DEVICE_BADGE_PADDING, labels)
                    + badge_width(update_galley.as_ref(), UPDATE_BADGE_PADDING, labels)
            };
            let controls = RIGHT_CONTROLS_WIDTH
                + if !app.network_reachable {
                    ICON_BUTTON_SIZE + 4.0
                } else {
                    0.0
                }
                + if busy {
                    SPINNER_SIZE + ITEM_SPACING
                } else {
                    0.0
                };

            let tabs = tab_list(locale);
            let words: f32 = tabs
                .iter()
                .map(|(_, _, label)| {
                    ui.painter()
                        .layout_no_wrap(label.to_string(), theme::medium(13.5), palette.text)
                        .size()
                        .x
                })
                .sum();
            ui.spacing_mut().item_spacing.x = TAB_GAP;
            let gaps = tabs.len() as f32 * TAB_GAP;
            let room = (ui.available_width() - window_controls.topbar_width).max(0.0);
            // The tabs lose their words first, then the badges theirs.
            let named_width = words + tabs.len() as f32 * TAB_CHROME + gaps;
            let named = room - controls - badges(true) - named_width >= SEARCH_FLOOR;
            for (tab, icon, label) in &tabs {
                let lit = Tab::of(app.page()) == Some(*tab);
                if tab_button(ui, &palette, *icon, label, named, lit).clicked() {
                    app.actions.push(Action::Open(tab.page()));
                }
            }
            // What sits before the search field: the padding, the arrows and
            // the tabs as icons, and any window buttons. The window keeps
            // room for it (`least_width`).
            let drawn = width - ui.available_width() + window_controls.topbar_width;
            let spare_words = if named {
                named_width - (tabs.len() as f32 * TAB_ICON_WIDTH + gaps)
            } else {
                0.0
            };
            ui.ctx()
                .data_mut(|data| data.insert_temp(lead_id(), drawn - spare_words));
            let search_room = (ui.available_width() - window_controls.topbar_width).max(0.0);
            let fit = topbar_fit(search_room, controls, badges(true), badges(false));
            ui.spacing_mut().item_spacing.x = ITEM_SPACING;

            // The search field sits between the badges and Settings, and is
            // drawn first so Tab goes from the tabs to it.
            let offline = if app.network_reachable {
                0.0
            } else {
                ICON_BUTTON_SIZE + 4.0 + ITEM_SPACING
            };
            let after = window_controls.topbar_width
                + BAR_PADDING
                + AVATAR_SIZE
                + offline
                + 4.0
                + ITEM_SPACING
                + NAV_SIDE
                + ITEM_SPACING;
            let bar = ui.max_rect();
            let field = egui::Rect::from_min_size(
                pos2(bar.right() - after - fit.search, bar.top()),
                vec2(fit.search, bar.height()),
            );
            let mut field_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(field)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            search_box(app, &mut field_ui, fit.search);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(window_controls.topbar_width);
                ui.add_space(BAR_PADDING);
                // Account.
                let (name, avatar) = app
                    .user
                    .as_ref()
                    .map(|user| {
                        (
                            user.name().to_string(),
                            pick_image(&user.images, app.art_px(28.0)).map(str::to_string),
                        )
                    })
                    .unwrap_or_default();
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::splat(AVATAR_SIZE), Sense::click());
                let account_label = if name.is_empty() {
                    gettext(locale, "Account")
                } else {
                    name.as_str().into()
                };
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &account_label)
                });
                if ui.is_rect_visible(rect) {
                    let fill = if response.hovered() || response.has_focus() {
                        palette.surface_hover
                    } else {
                        palette.surface
                    };
                    ui.painter().circle_filled(rect.center(), 18.0, fill);
                    let inner = egui::Rect::from_center_size(rect.center(), Vec2::splat(28.0));
                    match avatar.as_deref() {
                        Some(url) => super::widgets::paint_cover(
                            ui,
                            &palette,
                            Some(url),
                            inner,
                            14.0,
                            Icon::User,
                            Some(app.backend.art()),
                        ),
                        None => {
                            let initial = name
                                .chars()
                                .next()
                                .unwrap_or('?')
                                .to_uppercase()
                                .to_string();
                            ui.painter()
                                .circle_filled(inner.center(), 14.0, palette.accent);
                            ui.painter().text(
                                inner.center(),
                                egui::Align2::CENTER_CENTER,
                                initial,
                                theme::bold(13.0),
                                palette.on_accent,
                            );
                        }
                    }
                }
                theme::focus_ring(ui, &response);
                let response = response.on_hover_text(&name);
                fastframe_ui::Menu::new()
                    .min_width(200.0)
                    .max_width(200.0)
                    .placement(fastframe_ui::PopoverPlacement::BottomEnd)
                    .show(&response, |menu| {
                        let ui = menu.ui();
                        ui.add_space(4.0);
                        // The plan sits right under the name, as one block:
                        // a row of its own each would put a control's height
                        // between them (#1038).
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                theme::text(ui, &name, theme::semibold(14.0), palette.text);
                                if let Some(product) =
                                    app.user.as_ref().and_then(|user| user.product.clone())
                                {
                                    theme::text(
                                        ui,
                                        capitalize(&product),
                                        theme::regular(12.0),
                                        palette.secondary,
                                    );
                                }
                            });
                        });
                        let ui = menu;
                        super::widgets::menu_separator(ui, &palette);
                        if super::widgets::menu_item(
                            ui,
                            &palette,
                            Some(Icon::Music),
                            &gettext(locale, "Your listening"),
                        ) {
                            app.actions.push(Action::Open(Page::Stats));
                        }
                        if super::widgets::menu_item(
                            ui,
                            &palette,
                            Some(Icon::Disc),
                            &gettext(locale, "Local files"),
                        ) {
                            app.actions
                                .push(Action::OpenLocalLibrary(Default::default()));
                        }
                        if super::widgets::menu_item(
                            ui,
                            &palette,
                            Some(Icon::Settings),
                            &gettext(locale, "Settings"),
                        ) {
                            app.actions.push(Action::Open(Page::Settings));
                        }
                        if super::widgets::menu_item(
                            ui,
                            &palette,
                            Some(Icon::Download),
                            &gettext(locale, "Downloads"),
                        ) {
                            app.actions.push(Action::Open(Page::Downloads));
                        }
                        if super::widgets::menu_item(
                            ui,
                            &palette,
                            Some(Icon::Info),
                            &gettext(locale, "Keyboard shortcuts"),
                        ) {
                            app.actions
                                .push(Action::ShowDialog(crate::model::Dialog::Shortcuts));
                        }
                        super::widgets::menu_separator(ui, &palette);
                        if super::widgets::menu_item(
                            ui,
                            &palette,
                            Some(Icon::LogOut),
                            &gettext(locale, "Sign out"),
                        ) {
                            app.actions.push(Action::SignOut);
                        }
                    });
                if !app.network_reachable {
                    ui.add_space(4.0);
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(ICON_BUTTON_SIZE), Sense::hover());
                    if ui.is_rect_visible(rect) {
                        // A square of the bar's own fill, as its other
                        // buttons, with the warning colour to be noticed.
                        let fill = if response.hovered() {
                            palette.surface_hover
                        } else {
                            palette.surface
                        };
                        ui.painter().rect_filled(rect, theme::BUTTON_RADIUS, fill);
                        theme::paint_icon(
                            ui,
                            Icon::WifiOff,
                            rect,
                            ICON_BUTTON_ICON,
                            palette.warning,
                        );
                    }
                    response.on_hover_text(gettext(
                        locale,
                        "Spotifast is offline. Reconnecting automatically when connection returns.",
                    ));
                }
                ui.add_space(4.0);
                if nav_button(
                    ui,
                    &palette,
                    Icon::Settings,
                    true,
                    &gettext(locale, "Settings"),
                )
                .clicked()
                {
                    app.actions.push(Action::Open(Page::Settings));
                }
                // Its field is already drawn here.
                ui.add_space(fit.search + ITEM_SPACING);
                // A quiet spinner once the app has been at something in the
                // background for a while, long enough that fast requests
                // never flash it.
                if let Some(activity) = activity {
                    let hint = match activity {
                        BackgroundActivity::Library => gettext(locale, "Updating your library…"),
                        BackgroundActivity::Updates => gettext(locale, "Checking for updates…"),
                        BackgroundActivity::Spotify => gettext(locale, "Waiting for Spotify…"),
                    };
                    theme::spinner(ui, SPINNER_SIZE, palette.secondary)
                        .on_hover_text(hint.as_ref());
                }
                // Where playback is.
                if let Some(galley) = device_galley {
                    let device = galley.text().to_owned();
                    let response = badge(
                        ui,
                        &palette,
                        device_icon,
                        galley,
                        DEVICE_BADGE_PADDING,
                        fit.labels,
                    );
                    // Without its label the badge still has to say where
                    // playback went.
                    let response = if fit.labels {
                        response
                    } else {
                        response.on_hover_text(device)
                    };
                    if response.clicked() {
                        app.actions.push(Action::ToggleDevicesPopup);
                    }
                }
                // A newer release. Most people never visit a releases page,
                // so the app says so, quietly, until they do.
                if let (Some(galley), Some(update)) = (update_galley, update)
                    && badge(
                        ui,
                        &palette,
                        Icon::Info,
                        galley,
                        UPDATE_BADGE_PADDING,
                        fit.labels,
                    )
                    .on_hover_text(
                        // Translators: {version} is a version number such as 1.2.0.
                        gettext(locale, "Version {version} is available.")
                            .replace("{version}", &update.version),
                    )
                    .clicked()
                {
                    app.actions.push(Action::ShowUpdate);
                }
            });
        },
    );
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod topbar_fit_tests {
    use super::*;

    // What the badges measure on a bar showing "Playing on MacBook de Luis"
    // and "Update to 0.7.1", each including the spacing before it.
    const DEVICE: f32 = ITEM_SPACING + 176.0;
    const UPDATE: f32 = ITEM_SPACING + 152.0;
    // Collapsed, a badge is a square chip as tall as its text.
    const CHIP: f32 = ITEM_SPACING + 15.0 + BADGE_PADDING_Y;

    /// The narrowest bar the app can produce: a 760 px window, its sidebar,
    /// and the navigation buttons all taken out.
    const NARROWEST_BAR: f32 = 398.0;

    fn right_end(room: f32, labelled: f32, icons: f32) -> f32 {
        let fit = topbar_fit(room, RIGHT_CONTROLS_WIDTH, labelled, icons);
        let badges = if fit.labels { labelled } else { icons };
        RIGHT_CONTROLS_WIDTH + badges - (room - fit.search)
    }

    #[test]
    fn a_wide_bar_keeps_the_field_it_always_had() {
        let fit = topbar_fit(2000.0, RIGHT_CONTROLS_WIDTH, DEVICE + UPDATE, CHIP * 2.0);
        assert_eq!(fit.search, SEARCH_MAX);
        assert!(fit.labels);
        // Half the room, as before, while half still fits.
        let fit = topbar_fit(500.0, RIGHT_CONTROLS_WIDTH, 0.0, 0.0);
        assert_eq!(fit.search, 250.0);
    }

    #[test]
    fn the_right_end_never_reaches_over_the_search_field() {
        let mut room = NARROWEST_BAR;
        while room <= 2400.0 {
            for (labelled, icons) in [
                (0.0, 0.0),
                (DEVICE, CHIP),
                (UPDATE, CHIP),
                (DEVICE + UPDATE, CHIP * 2.0),
            ] {
                let over = right_end(room, labelled, icons);
                assert!(
                    over <= 0.0,
                    "badges overlap the field by {over} px on a {room} px bar"
                );
            }
            room += 1.0;
        }
    }

    #[test]
    fn a_right_panel_can_narrow_search_after_the_badges_collapse() {
        let room = RIGHT_CONTROLS_WIDTH + CHIP * 2.0 + 100.0;
        let fit = topbar_fit(room, RIGHT_CONTROLS_WIDTH, DEVICE + UPDATE, CHIP * 2.0);
        assert!(!fit.labels);
        assert_eq!(fit.search, 100.0);
        assert_eq!(right_end(room, DEVICE + UPDATE, CHIP * 2.0), 0.0);
    }

    #[test]
    fn a_narrow_bar_trades_the_badge_labels_for_their_icons() {
        assert!(topbar_fit(1400.0, RIGHT_CONTROLS_WIDTH, DEVICE, CHIP).labels);
        // The 1080 px window of the report that started this.
        assert!(topbar_fit(952.0, RIGHT_CONTROLS_WIDTH, DEVICE + UPDATE, CHIP * 2.0).labels);
        assert!(!topbar_fit(NARROWEST_BAR, RIGHT_CONTROLS_WIDTH, DEVICE, CHIP).labels);
    }

    /// At the least width the panels leave it, the bar still holds the
    /// spinner and both badges beside the narrowest field (#624).
    #[test]
    fn the_least_width_holds_every_control_beside_the_field() {
        let lead = LEAD_GUESS;
        let room = least_width_after(lead) - lead;
        let controls = RIGHT_CONTROLS_WIDTH + SPINNER_SIZE + ITEM_SPACING;
        let fit = topbar_fit(room, controls, DEVICE + UPDATE, CHIP * 2.0);
        assert!(!fit.labels);
        assert_eq!(fit.search, SEARCH_MIN);
        assert!(controls + CHIP * 2.0 + fit.search <= room);
    }

    #[test]
    fn the_field_stays_readable_however_tight_the_bar_gets() {
        let mut room = NARROWEST_BAR;
        while room <= 2400.0 {
            let fit = topbar_fit(room, RIGHT_CONTROLS_WIDTH, DEVICE + UPDATE, CHIP * 2.0);
            assert!(fit.search >= SEARCH_FLOOR, "field is {} px", fit.search);
            assert!(fit.search <= SEARCH_MAX);
            room += 1.0;
        }
    }
}
