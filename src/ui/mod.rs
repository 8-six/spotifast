//! Window layout: panels, overlays, keyboard shortcuts.

use std::sync::Arc;

pub mod artist;
pub mod collection;
mod cover_theme;
pub(crate) mod devices;
mod dialogs;
pub(crate) mod downloads;
mod flight;
pub mod flow;
pub(crate) mod friends;
pub mod home;
mod keys;
pub mod library;
mod line;
pub mod login;
mod lyrics;
pub mod new_releases;
mod now_playing;
pub mod player_bar;
mod prerelease;
pub mod queue;
pub mod radio;
pub mod search;
pub mod settings;
pub mod show;
pub mod sidebar;
mod skeleton;
pub mod smart_shuffle;
mod soloist;
pub mod stats;
pub mod topbar;
mod update;
pub mod widgets;

use egui::{Align2, Color32, Context, CornerRadius, Frame, Id, Margin, Rect, Stroke, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::backend::AuthStatus;
use crate::i18n::gettext;
use crate::model::{Action, Loadable, Page, ToastKind};
use crate::theme::{self, Icon};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let ctx = &ctx;
    ctx.data_mut(|data| data.insert_temp(widgets::locale_id(), app.locale));
    keys::handle(app, ctx);
    // A start that restores a sign-in shows the last account's cached
    // library at once; Spotify's answer replaces it.
    let signed_in = (app.is_connected() && app.user.is_some()) || app.previewing();
    let connecting = matches!(app.auth, AuthStatus::Connecting | AuthStatus::Starting)
        || (app.is_connected() && app.user.is_none());
    if !signed_in && connecting {
        // A saved sign-in being restored: the window's shape, never the
        // sign-in card.
        player_bar::end_tint_session(ctx);
        startup_shell(app, ui);
        toasts(app, ctx, 20.0);
        caption_buttons(ui, &app.palette, app.locale);
        fastframe_titlebar::resize(ui);
        return;
    }
    if !signed_in {
        player_bar::end_tint_session(ctx);
        login::show(app, ui);
        keep_room_for_panels(app, ctx);
        update::show(app, ctx);
        toasts(app, ctx, 20.0);
        caption_buttons(ui, &app.palette, app.locale);
        fastframe_titlebar::resize(ui);
        return;
    }
    let soloist_view = app.soloist_view();
    if soloist_view != crate::app::SoloistView::App {
        player_bar::end_tint_session(ctx);
        if soloist_view == crate::app::SoloistView::Loading {
            startup_shell(app, ui);
        } else {
            soloist::onboarding(app, ui);
        }
        keep_room_for_panels(app, ctx);
        toasts(app, ctx, 20.0);
        caption_buttons(ui, &app.palette, app.locale);
        fastframe_titlebar::resize(ui);
        return;
    }
    measure_right_panel(app, ctx, ui.max_rect().width());
    // The frame draws with the playing cover's colours under the dynamic
    // theme; the app's own palette comes back once it is drawn.
    let own_palette = app.palette;
    app.palette = cover_theme::begin(app, ctx);
    // The window's colour shows between the rounded panels.
    ui.painter()
        .rect_filled(ui.max_rect(), 0.0, app.palette.window);
    if titlebar_spans_window(cfg!(target_os = "macos"), fastframe_titlebar::enabled()) {
        fastframe_titlebar::drag(
            ui,
            Rect::from_min_size(
                ui.max_rect().min,
                vec2(
                    ui.max_rect().width(),
                    theme::top_bar_height() + theme::titlebar_inset(ui.ctx()),
                ),
            ),
        );
    }
    let playing_view = now_playing::progress(app, ctx);
    player_bar::show(app, ui);
    // The room above the player bar, which the Now Playing view covers.
    let above = ui.available_rect_before_wrap();
    divide(ui, &app.palette, above.bottom());
    if app.lyrics_fullscreen.is_some() {
        lyrics::fullscreen(app, ui);
    } else if playing_view < 1.0 {
        // One bar spans the window above every panel, as in Spotify's own
        // layout: the navigation, Home and search, and the window's buttons.
        let height = topbar::height(ui.ctx(), ui.max_rect().width());
        egui::Panel::top("topbar")
            .exact_size(height)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new())
            .show(ui, |ui| topbar::show(app, ui));
        divide(ui, &app.palette, ui.available_rect_before_wrap().top());
        if app.settings.sidebar_visible {
            sidebar::show(app, ui);
        }
        let beside = right_panel_fits(ctx);
        if beside && app.show_queue_panel {
            queue::side_panel(app, ui);
        }
        if beside && app.show_lyrics_panel {
            lyrics::side_panel(app, ui);
        }
        if beside && app.show_friends_panel {
            friends::side_panel(app, ui);
        }
        let room = ui.available_rect_before_wrap();
        central(app, ui);
        if !beside && app.show_friends_panel {
            friends::overlay(app, ctx, room);
        }
    }
    if playing_view > 0.0 {
        now_playing::show(app, ui, above, playing_view);
    }
    keep_room_for_panels(app, ctx);
    devices::popup(app, ctx);
    dialogs::show(app, ctx);
    update::show(app, ctx);
    widgets::drag_ghost(ctx, &app.palette, app.locale);
    toasts(app, ctx, theme::PLAYER_BAR_HEIGHT + 16.0);
    caption_buttons(ui, &app.palette, app.locale);
    fastframe_titlebar::resize(ui);
    app.palette = own_palette;
}

/// The thin line across the window between two of its regions.
fn divide(ui: &egui::Ui, palette: &theme::Palette, y: f32) {
    ui.painter().hline(
        ui.max_rect().x_range(),
        y - 0.5,
        egui::Stroke::new(1.0, palette.outline),
    );
}

fn startup_shell(app: &App, ui: &mut egui::Ui) {
    let message = if app.soloist_waiting() && app.is_connected() {
        app.soloist_wait_message()
    } else {
        gettext(app.locale, "Connecting to Spotify…")
    };
    let library = if app.settings.sidebar_visible {
        app.settings.sidebar_width.clamp(
            SIDEBAR_MIN_WIDTH,
            (ui.max_rect().width() * 0.3).max(SIDEBAR_MIN_WIDTH),
        )
    } else {
        0.0
    };
    let palette = app.palette;
    skeleton::shell(ui, &palette, library, &message);
}

/// Prefer room for the library and page without demanding a window wider
/// than its monitor. Keep the base minimum on very small screens. The right
/// panel is never counted: it closes when the window has no room for it.
fn main_min_width(page: f32, sidebar: bool, monitor: Option<f32>) -> f32 {
    let sidebar = if sidebar { SIDEBAR_MIN_WIDTH } else { 0.0 };
    let desired = sidebar + page;
    // Keep room for the native window frame on a portrait display, even
    // when the library would prefer more width than the screen can hold.
    let available = monitor
        .filter(|width| width.is_finite() && *width > 0.0)
        .map_or(f32::INFINITY, |width| (width - 16.0).floor());
    desired.min(available).max(crate::window::MAIN_MIN_SIZE[0])
}

/// The page's least width beside an open right panel.
const PAGE_MIN_BESIDE_PANEL: f32 = 480.0;
/// The window's edges and the gaps between three columns.
const PANEL_GAP_ROOM: f32 = 32.0;
/// How much wider than it closed at the window must be before a panel closed
/// for room opens again, so a resize at the edge does not flicker it.
const REOPEN_MARGIN: f32 = 46.0;

/// Whether a window `width` wide holds the right panel at its narrowest
/// beside the library and a page of `page` points. `open` is whether it held
/// it last time.
fn holds_right_panel(width: f32, page: f32, sidebar: bool, open: bool) -> bool {
    let sidebar = if sidebar { SIDEBAR_MIN_WIDTH } else { 0.0 };
    let needed =
        page.max(PAGE_MIN_BESIDE_PANEL) + theme::SIDE_PANEL_MIN_WIDTH + sidebar + PANEL_GAP_ROOM;
    width >= needed + if open { 0.0 } else { REOPEN_MARGIN }
}

fn right_panel_id() -> Id {
    Id::unique("right-panel-fits")
}

fn measure_right_panel(app: &App, ctx: &Context, width: f32) {
    let open = right_panel_fits(ctx);
    let fits = holds_right_panel(
        width,
        topbar::least_width(ctx),
        app.settings.sidebar_visible,
        open,
    );
    ctx.data_mut(|data| data.insert_temp(right_panel_id(), fits));
}

/// Whether the window has room for the right panel. While it has none the
/// queue opens as a page, lyrics open full screen and friends open over the
/// page, without changing which panel the person left open.
pub(crate) fn right_panel_fits(ctx: &Context) -> bool {
    ctx.data(|data| data.get_temp(right_panel_id()))
        .unwrap_or(true)
}

/// What the queue button and its keys do at this width.
pub(crate) fn queue_action(app: &App, ctx: &Context) -> Action {
    if app.lyrics_fullscreen.is_some() || right_panel_fits(ctx) {
        Action::ToggleQueuePanel
    } else if matches!(app.page(), Page::Queue) {
        Action::Back
    } else {
        Action::Open(Page::Queue)
    }
}

/// What the lyrics button and its key do at this width.
pub(crate) fn lyrics_action(app: &App, ctx: &Context) -> Action {
    if right_panel_fits(ctx) {
        Action::ToggleLyricsPanel
    } else {
        Action::SetLyricsFullscreen(app.lyrics_fullscreen.is_none())
    }
}

/// The sidebar's narrowest width.
pub(crate) const SIDEBAR_MIN_WIDTH: f32 = 210.0;

/// Raise the window's minimum width to keep the library and a page wide
/// enough for its top bar (#624). The monitor's width caps this request so
/// portrait displays can hold it. Window managers that tile ignore it.
///
/// Full-screen lyrics draw no sidebar, so they ask for no room for it, and a
/// screen narrower than the minimum, such as a portrait monitor, holds the
/// full-screen window without a minimum wider than itself (#783).
fn keep_room_for_panels(app: &App, ctx: &Context) {
    if crate::window::fixed_size() {
        return;
    }
    let panels = app.lyrics_fullscreen.is_none()
        && ((app.is_connected() && app.user.is_some()) || app.previewing())
        && app.soloist_view() == crate::app::SoloistView::App;
    let width = main_min_width(
        topbar::least_width(ctx),
        panels && app.settings.sidebar_visible,
        ctx.input(|input| input.viewport().monitor_size.map(|size| size.x)),
    )
    .round();
    let id = Id::unique("main-min-width");
    let target = (width, ctx.pixels_per_point());
    // The backend stores a physical minimum. Apply it on startup and again
    // after a DPI or zoom change, even when the logical width stays the same.
    if ctx.data(|data| data.get_temp::<(f32, f32)>(id)) != Some(target) {
        ctx.data_mut(|data| data.insert_temp(id, target));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(vec2(
            width,
            crate::window::MAIN_MIN_SIZE[1],
        )));
    }
}

/// How a resizable side panel fits beside the page.
pub(crate) struct PanelFit {
    /// The widths the panel may take this frame.
    pub range: std::ops::RangeInclusive<f32>,
    /// Whether the room the page needs holds the panel under the width the
    /// person chose for it.
    pub yielding: bool,
}

/// Fit a side panel between `range` and the page beside it. The panel gives
/// up width, down to its minimum, so the page keeps `room_for_page`, the
/// least its top bar needs (#624). The width chosen for the panel stays in
/// the settings and comes back once the window widens again.
///
/// `room` is what the panel and everything after it share. `ui` is the one
/// the panel is shown in: since egui 0.37 a panel's id comes from its parent
/// `Ui` and its salt.
pub(crate) fn yielding_panel(
    ui: &egui::Ui,
    id: &str,
    range: std::ops::RangeInclusive<f32>,
    chosen: f32,
    room: f32,
) -> PanelFit {
    let (min, max) = range.into_inner();
    let max = max.min(room).max(min);
    let width = chosen.clamp(min, max);
    // egui remembers the width the panel last drew at. While nobody drags
    // its handle, hand it back the chosen width, either way: a resize made
    // elsewhere (the fullscreen queue column shares the queue width) shows
    // here too, and the panel never writes a stale width back over it.
    let ctx = ui.ctx();
    let id = ui.make_persistent_id(id);
    if !ctx.is_being_dragged(id.with("__resize"))
        && let Some(mut state) = egui::containers::panel::PanelState::load(ctx, id)
        && (state.outer_rect.width() - width).abs() > 0.5
    {
        state.outer_rect.set_width(width);
        ctx.data_mut(|data| data.insert_persisted(id, state));
    }
    PanelFit {
        range: min..=max,
        yielding: max < chosen - 0.5,
    }
}

/// Whether the person is dragging the resize handle of the panel `id`
/// shown in `ui` right now.
pub(crate) fn panel_dragged(ui: &egui::Ui, id: &str) -> bool {
    ui.ctx()
        .is_being_dragged(ui.make_persistent_id(id).with("__resize"))
}

/// Whether a panel's new width is one the person chose: it moved while not
/// held back by the page, or by their own drag.
pub(crate) fn panel_width_chosen(ui: &egui::Ui, id: &str, fit: &PanelFit) -> bool {
    !fit.yielding || panel_dragged(ui, id)
}

/// The id of the panel `id` shown in the root `Ui`, as the app shows its
/// side panels and player bar.
#[cfg(test)]
pub(crate) fn root_panel_id(id: &str) -> Id {
    egui::ViewportId::ROOT.root_ui_id().with(id)
}

/// Keeps the most recent loading preview of each metadata type available to
/// the loaded hero as an artwork fallback. The fixed typed slot bounds this to
/// one playlist, album, artist, and show instead of scanning known metadata on
/// every loaded frame.
fn loading_preview<T>(
    ctx: &Context,
    key: &str,
    details: &Loadable<T>,
    known: impl FnOnce() -> Option<T>,
) -> Option<Arc<T>>
where
    T: Send + Sync + 'static,
{
    let memory_id = Id::unique("collection-loading-preview");
    let key = Id::unique(key);
    if details.get().is_some() {
        ctx.data(|data| data.get_temp::<(Id, Arc<T>)>(memory_id))
            .filter(|(stored_key, _)| *stored_key == key)
            .map(|(_, preview)| preview)
    } else {
        let preview = known().map(Arc::new);
        ctx.data_mut(|data| match &preview {
            Some(preview) => {
                data.insert_temp(memory_id, (key, Arc::clone(preview)));
            }
            None => data.remove::<(Id, Arc<T>)>(memory_id),
        });
        preview
    }
}

fn page_tint(app: &mut App) -> Option<Color32> {
    let page = app.page().clone();
    let image = match &page {
        Page::Playlist(id) => app
            .playlist_pages
            .get(id)
            .and_then(|page| page.playlist.get())
            .or_else(|| app.known_playlist(id))
            .and_then(|playlist| pick_image(&playlist.images, 64))
            .map(str::to_string),
        Page::Album(id) => app
            .album_pages
            .get(id)
            .and_then(|page| page.album.get())
            .or_else(|| app.known_album(id))
            .and_then(|album| pick_image(&album.images, 64))
            .map(str::to_string),
        Page::Artist(id) | Page::ArtistLikedSongs(id) => app
            .artist_pages
            .get(id)
            .and_then(|page| page.artist.get())
            .or_else(|| app.known_artist(id))
            .and_then(|artist| pick_image(&artist.images, 64))
            .map(str::to_string),
        Page::Show(id) => app
            .show_pages
            .get(id)
            .and_then(|page| page.show.get())
            .or_else(|| app.known_show(id))
            .and_then(|show| pick_image(&show.images, 64))
            .map(str::to_string),
        Page::Radio(seed) => pick_image(&app.radio_images(seed), 64).map(str::to_string),
        Page::LikedSongs => {
            return app
                .settings
                .accent_from_art
                .then_some(Color32::from_rgb(0x50, 0x38, 0xc8));
        }
        _ => None,
    };
    if !app.settings.accent_from_art && image.is_some() {
        return None;
    }
    match image {
        Some(url) => app.tint_for(Some(&url)).or_else(|| app.now_playing_tint()),
        None => app.now_playing_tint(),
    }
}

fn central(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let tint = page_tint(app);
    let gaps = theme::panel_gaps(true, true);
    let response = egui::CentralPanel::default()
        .frame(theme::panel_frame(&palette, gaps))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let page = app.page().clone();
            let overview = matches!(
                page,
                Page::Home | Page::Search | Page::Settings | Page::Queue
            );
            // The wash belongs to the page's hero, so it scrolls away with
            // it. The page's offset is known once it has been laid out, so
            // the previous frame's serves.
            let scrolled_id = Id::unique(("page-scrolled", page.encode()));
            let scrolled = ui
                .ctx()
                .data(|data| data.get_temp::<f32>(scrolled_id))
                .unwrap_or(0.0);
            let countdown = matches!(&page, Page::Album(id)
                if app.album_pages.get(id).is_some_and(|page| page.prerelease.is_some()));
            // Countdown pages own their hero gradient. The generic artwork wash
            // otherwise leaves an unrelated color band behind the search bar.
            if !countdown && let Some((top, bottom)) = header_wash(&palette, overview, tint) {
                widgets::paint_vertical_gradient(ui, header_rect(rect, scrolled), top, bottom);
            }
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            // egui fades a scrolled page's edge into the panel's plain
            // colour, which shows as a pale band over a cover's tint; the
            // page casts a shadow under the header instead.
            ui.spacing_mut().scroll.fade.strength = 0.0;
            ui.add_space(8.0);
            // One banner at a time: a song that will not play matters more
            // than a slow app, which waits its turn.
            if app.dialog.is_none() && page != Page::Settings {
                if app.soloist_waiting() {
                    soloist::banner(app, ui);
                } else if app.audio_key_banner {
                    audio_key_banner(app, ui);
                } else if app.slow_banner {
                    slow_banner(app, ui);
                }
            }
            let page_key = page.encode();
            flight::turn(ui.ctx(), &page_key);
            let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if let Some((_, offset)) = app.restore_scroll.take().filter(|(at, _)| *at == page_key) {
                area = area.vertical_scroll_offset(offset);
            }
            let scroll = crate::autoscroll::show(
                ui,
                ("page", &page_key),
                area,
                egui::Vec2b::new(false, true),
                |ui| {
                    Frame::new()
                        .inner_margin(Margin {
                            left: widgets::PAGE_PADDING as i8,
                            right: widgets::PAGE_PADDING as i8,
                            top: 4,
                            bottom: 48,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            // A page that replaces another fades in as it
                            // rises into place.
                            let arrived = crate::motion::enter(
                                ui.ctx(),
                                Id::unique("page-enter"),
                                Id::unique(&page_key).value(),
                                crate::motion::EMPHASIS,
                            );
                            if arrived < 1.0 {
                                ui.multiply_opacity(arrived);
                                ui.add_space(crate::motion::RISE * (1.0 - arrived));
                            }
                            match page {
                                Page::Home => home::show(app, ui),
                                Page::TopSongs => collection::top_songs(app, ui),
                                Page::Stats => stats::page(app, ui),
                                Page::SmartShuffle => smart_shuffle::page(app, ui),
                                Page::NewReleases => new_releases::page(app, ui),
                                Page::Search => search::show(app, ui),
                                Page::LikedSongs => collection::liked(app, ui),
                                Page::Albums | Page::Artists | Page::Podcasts | Page::Episodes => {
                                    library::show(app, ui, page)
                                }
                                Page::Playlist(id) => collection::playlist(app, ui, &id),
                                Page::Album(id) => collection::album(app, ui, &id),
                                Page::Artist(id) => artist::show(app, ui, &id),
                                Page::ArtistLikedSongs(id) => artist::liked_songs(app, ui, &id),
                                Page::Show(id) => show::show(app, ui, &id),
                                Page::Radio(seed) => radio::radio(app, ui, &seed),
                                Page::Queue => queue::page(app, ui),
                                Page::Downloads => downloads::page(app, ui),
                                Page::Settings => settings::show(app, ui),
                            }
                        });
                    if app.dialog.is_none() && !app.show_devices {
                        keys::scroll_page(ui);
                    }
                },
            );
            flight::show(app, ui);
            app.page_scroll = Some((page_key, scroll.state.clamped_offset().y));
            ui.ctx()
                .data_mut(|data| data.insert_temp(scrolled_id, scroll.state.clamped_offset().y));
            header_shadow(
                ui,
                scroll.inner_rect,
                scroll.state.clamped_offset().y,
                palette.dark,
            );
        });
    theme::round_panel(ui, response.response.rect, gaps, &palette);
}

/// Where the "Why?" link of the slow-app banner leads.
const SLOW_BANNER_GUIDE: &str = "https://spotifast.rocks/troubleshooting/#rate-limits";
/// Where the "Why?" link of the audio-key banner leads.
pub const AUDIO_KEY_GUIDE: &str = "https://spotifast.rocks/troubleshooting/#audio-key";

/// A strip under the top bar suggesting a personal app, after Spotify
/// told the shared app, which only listeners signed in before 0.14.2 still
/// use, that it sent too many requests. It stays put while the
/// page scrolls, and goes when it is closed.
fn slow_banner(app: &mut App, ui: &mut egui::Ui) {
    let locale = app.locale;
    banner(
        app,
        ui,
        &gettext(locale, "Spotify is being slow on the shared sign-in."),
        &gettext(
            locale,
            "Spotifast no longer offers the shared sign-in, and Spotify can stop accepting it at any time. Register Spotifast and you won't have to wait.",
        ),
        false,
        vec![
            (
                gettext(locale, "Register Spotifast"),
                Action::OpenPersonalAppSetup,
            ),
            (
                // Translators: a button that opens a page explaining why
                // the banner it sits in appeared.
                gettext(locale, "Why?"),
                Action::OpenUrl(SLOW_BANNER_GUIDE.into()),
            ),
        ],
        Some(Action::CloseSlowBanner),
    );
}

/// A strip under the top bar after Spotify refused the key that decrypts a
/// song on this computer, offering another Spotify device, which fetches
/// its own audio, and the guide's explanation.
fn audio_key_banner(app: &mut App, ui: &mut egui::Ui) {
    let locale = app.locale;
    banner(
        app,
        ui,
        &gettext(
            locale,
            "Spotify won't let this computer play this song right now.",
        ),
        &gettext(
            locale,
            "Spotify refused the key that unlocks the audio. Spotifast can't fix that, but it sometimes clears up on its own. You can still play on your phone or another Spotify device.",
        ),
        false,
        vec![
            (
                gettext(locale, "Play on another device"),
                Action::PlayOnAnotherDevice,
            ),
            (
                gettext(locale, "Why?"),
                Action::OpenUrl(AUDIO_KEY_GUIDE.into()),
            ),
        ],
        Some(Action::CloseAudioKeyBanner),
    );
}

/// A notice under the top bar: a bold line, with a spinner while `busy`, a
/// sentence or two, its buttons with the main one first, and a close button
/// unless the notice goes by itself.
fn banner(
    app: &mut App,
    ui: &mut egui::Ui,
    title: &str,
    text: &str,
    busy: bool,
    buttons: Vec<(std::borrow::Cow<'static, str>, Action)>,
    close: Option<Action>,
) {
    let palette = app.palette;
    let locale = app.locale;
    Frame::new()
        .outer_margin(Margin {
            left: widgets::PAGE_PADDING as i8,
            right: widgets::PAGE_PADDING as i8,
            top: 0,
            bottom: 8,
        })
        .fill(palette.surface)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin {
            left: 16,
            right: 6,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if let Some(close) = close
                    && theme::icon_button(
                        ui,
                        Icon::X,
                        16.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "Close banner"),
                    )
                    .clicked()
                {
                    app.actions.push(close);
                }
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                    ui.horizontal(|ui| {
                        if busy {
                            theme::spinner(ui, 14.0, palette.accent);
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(title)
                                    .font(theme::bold(14.0))
                                    .color(palette.text),
                            )
                            .wrap(),
                        );
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .font(theme::regular(13.0))
                                .color(palette.secondary),
                        )
                        .wrap(),
                    );
                    if !buttons.is_empty() {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for (index, (label, action)) in buttons.into_iter().enumerate() {
                                if theme::pill_button(ui, &palette, &label, index == 0).clicked() {
                                    app.actions.push(action);
                                }
                            }
                        });
                    }
                });
            });
        });
}

/// The gradient behind a page's header, top to bottom: the art's colour
/// blended into the page's panel, stronger on a cover's own page than on an
/// overview, or else the palette's `tint` fading out, whose alpha is its
/// strength. `None` leaves the plain window.
fn header_wash(
    palette: &theme::Palette,
    overview: bool,
    art: Option<Color32>,
) -> Option<(Color32, Color32)> {
    // A cover without a hue would only lay a grey band over the page.
    let art = art.filter(|art| crate::images::has_hue([art.r(), art.g(), art.b()]));
    if let Some(art) = art {
        // A light page takes a soft wash, or a bright cover floods it.
        let strength = match (palette.dark, overview) {
            (true, false) => 0.85,
            (true, true) => 0.45,
            (false, false) => 0.28,
            (false, true) => 0.2,
        };
        return Some((blend(palette.panel, art, strength), palette.panel));
    }
    (palette.tint.a() > 0).then_some((palette.tint, Color32::TRANSPARENT))
}

/// Where the header's wash is painted: the top of the panel, moved up by
/// how far the page has scrolled, so it leaves with the hero.
fn header_rect(panel: Rect, scrolled: f32) -> Rect {
    Rect::from_min_size(
        panel.min - vec2(0.0, scrolled.max(0.0)),
        vec2(panel.width(), 340.0),
    )
}

/// The shadow the header casts on a page scrolled under it, deepening over
/// the first few points of scrolling. Dark in both themes, lighter over a
/// light page.
fn header_shadow(ui: &egui::Ui, page: Rect, scrolled: f32, dark: bool) {
    let depth = (scrolled / 24.0).clamp(0.0, 1.0);
    if depth <= 0.0 {
        return;
    }
    let strength = if dark { 110.0 } else { 36.0 };
    let rect = Rect::from_min_size(page.min, vec2(page.width(), 14.0));
    widgets::paint_vertical_gradient(
        ui,
        rect,
        egui::Color32::from_black_alpha((strength * depth) as u8),
        egui::Color32::TRANSPARENT,
    );
}

/// Without a native title bar, the top of every panel drags the window, not
/// only the page's top bar.
const fn titlebar_spans_window(on_macos: bool, custom_titlebar: bool) -> bool {
    on_macos || custom_titlebar
}

/// The room the top bar's own controls need beside the caption buttons.
const TOPBAR_MIN_CONTENT: f32 = 510.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WindowControlsReservation {
    pub topbar_width: f32,
    pub topbar_top: f32,
}

/// The caption buttons on the right belong to the top bar, which spans the
/// window: beside its controls, or above them when the window is too narrow.
fn controls_reservation(
    footprint: fastframe_titlebar::Footprint,
    topbar_width: f32,
) -> WindowControlsReservation {
    let reserve = footprint.reserve(topbar_width, TOPBAR_MIN_CONTENT);
    WindowControlsReservation {
        topbar_width: reserve.inline_width,
        topbar_top: reserve.push_down,
    }
}

/// The width left-hand Linux caption buttons take at the top bar's start.
pub(super) fn linux_left_controls_width(ctx: &egui::Context) -> f32 {
    if !cfg!(target_os = "linux") {
        return 0.0;
    }
    fastframe_titlebar::footprint(ctx, theme::CUSTOM_TOP_BAR_HEIGHT).left
}

pub(super) fn window_controls_reservation(
    ctx: &egui::Context,
    topbar_width: f32,
) -> WindowControlsReservation {
    controls_reservation(
        fastframe_titlebar::footprint(ctx, theme::CUSTOM_TOP_BAR_HEIGHT),
        topbar_width,
    )
}

/// Draws the caption buttons over the window's top corners in the palette's
/// colours: Windows' glyphs in the secondary text colour, GNOME's round
/// buttons in the text colour on the hover surface.
fn caption_buttons(ui: &mut egui::Ui, palette: &theme::Palette, locale: crate::i18n::Locale) {
    let style = fastframe_titlebar::Style {
        icon: if cfg!(target_os = "linux") {
            palette.text
        } else {
            palette.secondary
        },
        button: palette.surface_hover,
        header_height: theme::CUSTOM_TOP_BAR_HEIGHT,
    };
    // Literal calls, so xgettext extracts each label.
    let minimize = gettext(locale, "Minimize");
    let maximize = gettext(locale, "Maximize");
    let restore = gettext(locale, "Restore");
    let close = gettext(locale, "Close");
    let labels = fastframe_titlebar::Labels {
        minimize: &minimize,
        maximize: &maximize,
        restore: &restore,
        close: &close,
    };
    fastframe_titlebar::controls(ui, &style, &labels);
}

pub fn blend(base: Color32, tint: Color32, amount: f32) -> Color32 {
    // Mixed as the screen shows colours, not in linear light, where a few
    // percent of a bright tint turns a near-black panel mid grey.
    let mut color = base.lerp_to_gamma(tint, amount);
    color[3] = 255;
    color
}

/// How long a toast takes to fade in, and to fade out at the end of its
/// life.
const TOAST_FADE_IN: f32 = 0.15;
const TOAST_FADE_OUT: f32 = 0.4;

/// How much of a toast `age` seconds old shows: it fades in and, at the end
/// of its life, out.
fn toast_opacity(age: f32) -> f32 {
    let life = crate::app::TOAST_LIFETIME.as_secs_f32();
    if age < TOAST_FADE_IN {
        age / TOAST_FADE_IN
    } else {
        ((life - age) / TOAST_FADE_OUT).clamp(0.0, 1.0)
    }
}

/// When the toasts of these `ages` next need a frame: at once while one
/// fades, otherwise when the next starts to fade out.
/// `None` with no toasts.
pub(crate) fn toast_wake(ages: impl Iterator<Item = f32>) -> Option<std::time::Duration> {
    let life = crate::app::TOAST_LIFETIME.as_secs_f32();
    ages.map(|age| {
        let fades_out = life - TOAST_FADE_OUT;
        let wait = if age < TOAST_FADE_IN || age >= fades_out {
            0.0
        } else {
            fades_out - age
        };
        std::time::Duration::from_secs_f32(wait.max(0.0))
    })
    .min()
}

fn toasts(app: &mut App, ctx: &egui::Context, bottom_offset: f32) {
    if app.toasts.is_empty() {
        return;
    }
    let palette = app.palette;
    egui::Area::new(egui::Id::unique("toasts"))
        .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -bottom_offset))
        .order(egui::Order::Tooltip)
        .interactable(false)
        // Each toast fades itself in; the area's own fade would ask for
        // frames at the display's rate on top.
        .fade_in(false)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for toast in &app.toasts {
                let age = toast.created.elapsed().as_secs_f32();
                ui.set_opacity(toast_opacity(age));
                Frame::new()
                    .fill(palette.overlay)
                    .stroke(Stroke::new(1.0, palette.outline))
                    .corner_radius(CornerRadius::same(theme::RADIUS))
                    .inner_margin(Margin::symmetric(14, 10))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 4],
                        blur: 16,
                        spread: 0,
                        color: palette.shadow,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (icon, color) = match toast.kind {
                                ToastKind::Info => (Icon::CircleCheck, palette.accent),
                                ToastKind::Error => (Icon::CircleAlert, palette.danger),
                            };
                            theme::icon(ui, icon, 16.0, color);
                            // Laid out at its own width. The area
                            // remembers its size, so after a short toast a
                            // label left to wrap at the area's width broke
                            // long messages on every word.
                            let galley = ui.painter().layout(
                                toast.message.clone(),
                                theme::medium(13.5),
                                palette.text,
                                280.0,
                            );
                            ui.add(egui::Label::new(galley));
                        });
                    });
            }
        });
}

#[cfg(test)]
mod toast_tests {
    use super::*;
    use std::time::Duration;

    /// Toasts ask for frames only while one fades in or out, and wait for
    /// the next fade otherwise.
    #[test]
    fn toasts_wake_the_window_only_to_fade() {
        let wake = |ages: &[f32]| toast_wake(ages.iter().copied());
        assert_eq!(wake(&[]), None);
        assert_eq!(wake(&[0.05]), Some(Duration::ZERO));
        let held = wake(&[1.0]).unwrap().as_secs_f32();
        assert!((held - 1.8).abs() < 1e-3, "{held}");
        assert_eq!(wake(&[1.0, 2.9]), Some(Duration::ZERO));
        assert!(toast_opacity(0.05) < 0.5);
        assert_eq!(toast_opacity(1.0), 1.0);
        assert!(toast_opacity(3.1) < 0.5);
    }
}

#[cfg(test)]
mod window_chrome_tests {
    use super::*;
    use fastframe_titlebar::Footprint;

    /// Windows' three buttons in its 48-point header.
    const BUTTONS: Footprint = Footprint {
        left: 0.0,
        right: 3.0 * 36.0 + 5.0,
        height: theme::CUSTOM_TOP_BAR_HEIGHT,
    };

    #[test]
    fn the_side_panels_drag_a_window_without_a_native_title_bar() {
        assert!(titlebar_spans_window(true, false));
        assert!(titlebar_spans_window(false, true));
        assert!(!titlebar_spans_window(false, false));
    }

    #[test]
    fn caption_space_belongs_to_the_top_bar() {
        let values = |footprint| {
            let space = controls_reservation(footprint, f32::INFINITY);
            [space.topbar_width, space.topbar_top]
        };
        assert_eq!(values(BUTTONS), [BUTTONS.right, 0.0]);
        // No buttons on the right: full screen, the native frame, macOS's
        // traffic lights, or a GNOME layout with them all on the left.
        let none = Footprint {
            left: 50.0,
            ..Footprint::default()
        };
        assert_eq!(values(none), [0.0; 2]);
    }

    #[test]
    fn narrow_windows_window_stacks_caption_space_above_the_topbar() {
        let narrow = TOPBAR_MIN_CONTENT + BUTTONS.right - 1.0;
        let space = controls_reservation(BUTTONS, narrow);
        assert_eq!(space.topbar_width, 0.0);
        assert_eq!(space.topbar_top, BUTTONS.height);

        let inline = controls_reservation(BUTTONS, TOPBAR_MIN_CONTENT + BUTTONS.right);
        assert_eq!(inline.topbar_width, BUTTONS.right);
        assert_eq!(inline.topbar_top, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_minimum_fits_a_portrait_monitor() {
        let desired = main_min_width(900.0, true, None);
        assert!(desired > 1080.0);
        for monitor in [1080.0, 864.0] {
            let width = main_min_width(900.0, true, Some(monitor));
            assert_eq!(width, desired.min(monitor - 16.0));
            assert!(width < monitor);
        }
        assert_eq!(main_min_width(900.0, true, Some(2560.0)), desired);
        for monitor in [0.0, f32::NAN, f32::INFINITY] {
            assert_eq!(main_min_width(900.0, true, Some(monitor)), desired);
        }
        assert_eq!(main_min_width(0.0, false, None), 760.0);
        assert_eq!(main_min_width(600.0, true, Some(720.0)), 760.0);
    }

    /// The right panel closes before the page or the library get too narrow,
    /// and reopens only with some room to spare.
    #[test]
    fn the_right_panel_gives_way_to_the_page() {
        assert!(holds_right_panel(1002.0, 420.0, true, true));
        assert!(!holds_right_panel(1001.0, 420.0, true, true));
        assert!(!holds_right_panel(1047.0, 420.0, true, false));
        assert!(holds_right_panel(1048.0, 420.0, true, false));
        assert!(holds_right_panel(800.0, 420.0, false, true), "no library");
        assert!(!holds_right_panel(1002.0, 600.0, true, true), "wider page");
    }

    /// A page fades from its cover's colour while art tints the interface,
    /// otherwise from the palette's own wash, and from nothing when the
    /// palette has none.
    #[test]
    fn the_header_fades_from_the_art_or_the_palettes_wash() {
        let mut palette = theme::Palette::dark();
        assert_eq!(header_wash(&palette, false, None), None);

        let art = Color32::from_rgb(0x50, 0x38, 0xc8);
        let (page, _) = header_wash(&palette, false, Some(art)).unwrap();
        let (overview, _) = header_wash(&palette, true, Some(art)).unwrap();
        assert_eq!(page, blend(palette.panel, art, 0.85));
        assert_eq!(overview, blend(palette.panel, art, 0.45));
        let light = theme::Palette::light();
        let (soft, _) = header_wash(&light, false, Some(art)).unwrap();
        assert_eq!(soft, blend(light.panel, art, 0.28), "gentler on light");

        palette.tint = Color32::from_black_alpha(24);
        assert_eq!(
            header_wash(&palette, false, None),
            Some((palette.tint, Color32::TRANSPARENT))
        );
        assert_eq!(
            header_wash(&palette, false, Some(art)).unwrap().0,
            page,
            "art wins over the wash"
        );
    }

    /// The wash sits at the top of an unscrolled page and leaves with the
    /// hero as the page scrolls, instead of staying behind the page.
    #[test]
    fn the_header_wash_scrolls_away_with_the_page() {
        let panel = Rect::from_min_size(egui::pos2(0.0, 80.0), vec2(800.0, 600.0));
        assert_eq!(header_rect(panel, 0.0).min, panel.min);
        assert_eq!(header_rect(panel, 0.0).width(), 800.0);
        assert_eq!(header_rect(panel, 120.0).min.y, panel.min.y - 120.0);
        assert_eq!(header_rect(panel, 120.0).max.y, panel.min.y + 220.0);
        assert!(
            header_rect(panel, 400.0).max.y < panel.min.y,
            "gone once scrolled past"
        );
        assert_eq!(
            header_rect(panel, -5.0).min,
            panel.min,
            "no overscroll bounce"
        );
    }

    /// The header casts a shadow only on a page scrolled under it, and it
    /// is black in both themes, never the page's own colour.
    #[test]
    fn the_header_shadow_appears_once_the_page_scrolls() {
        let ctx = egui::Context::default();
        let page = Rect::from_min_size(egui::pos2(0.0, 80.0), vec2(800.0, 600.0));
        let shadows = |scrolled: f32, dark: bool| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                header_shadow(ui, page, scrolled, dark);
            });
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) => Some(mesh.vertices.clone()),
                    _ => None,
                })
                .flatten()
                .collect::<Vec<_>>()
        };
        assert!(
            shadows(0.0, true).is_empty(),
            "nothing at the top of the page"
        );
        for dark in [true, false] {
            let vertices = shadows(40.0, dark);
            let top = vertices
                .iter()
                .find(|vertex| vertex.pos.y == page.top())
                .expect("a shadow along the page's top edge");
            assert!(top.color.a() > 0);
            assert_eq!((top.color.r(), top.color.g(), top.color.b()), (0, 0, 0));
        }
    }
}
