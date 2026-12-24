//! Downloads in the interface: the control on a collection's header, the
//! entries of item menus, the mark on a song row and the Downloads page.
//!
//! A download plays from disk but Spotify still authorises each play, which
//! is what the page says; nothing here calls it offline listening.

use egui::{Align, CornerRadius, Layout, Rect, Sense, Ui, Vec2, pos2, vec2};

use crate::app::App;
use crate::downloads::DownloadAction;
use crate::downloads::index::{Group, Kind, LIKED, Library, Problem, State, Status};
use crate::i18n::{Locale, gettext, ngettext};
use crate::model::{Action, Dialog, Page};
use crate::theme::{self, Icon, Palette};

use super::line::Line;
use super::widgets::{self, menu_item, menu_item_enabled};

fn act(app: &mut App, action: DownloadAction) {
    app.actions.push(Action::Downloads(action));
}

fn problem_text(locale: Locale, problem: &Problem) -> String {
    match problem {
        Problem::Unavailable => {
            gettext(locale, "Spotify does not offer this to your account").into()
        }
        Problem::NoSpace => gettext(locale, "Not enough free space on the disk").into(),
        Problem::Limit => gettext(locale, "The download space limit is reached").into(),
        Problem::Failed(why) => why.clone(),
    }
}

/// "3 of 12", or the share of a single file.
fn progress_text(locale: Locale, done: usize, total: usize, received: u64, size: u64) -> String {
    if total > 1 {
        // Translators: {done} and {total} are counts of songs.
        gettext(locale, "{done} of {total}")
            .replace("{done}", &done.to_string())
            .replace("{total}", &total.to_string())
    } else {
        received
            .saturating_mul(100)
            .checked_div(size)
            .map_or_else(String::new, |percent| format!("{percent}%"))
    }
}

/// What a status says in words.
fn status_text(locale: Locale, status: &Status) -> String {
    match status {
        Status::Preparing => gettext(locale, "Preparing download…").into(),
        Status::Waiting {
            done,
            total,
            received,
            size,
        } => format!(
            "{} {}",
            gettext(locale, "Downloading…"),
            progress_text(locale, *done, *total, *received, *size)
        ),
        Status::Paused { done, total } => format!(
            "{} {}",
            gettext(locale, "Download paused"),
            progress_text(locale, *done, *total, 0, 0)
        ),
        Status::Done { size, .. } => format!(
            "{} • {}",
            gettext(locale, "Downloaded"),
            crate::storage::format_bytes(*size)
        ),
        Status::Problem { problem, .. } => problem_text(locale, problem),
    }
}

fn update_label(locale: Locale) -> std::borrow::Cow<'static, str> {
    gettext(locale, "Download again at this quality")
}

/// The entries an item's menu has for downloading it. Nothing when downloads
/// cannot work.
pub(crate) fn menu_items(ui: &mut fastframe_ui::MenuUi<'_>, app: &mut App, uri: &str, name: &str) {
    if Kind::of(uri).is_none() || !app.can_download() {
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    let (asked, found) = app
        .backend
        .downloads()
        .read(|library| (library.group(uri).is_some(), library.status(uri)));
    if !asked {
        // A song a downloaded playlist or album holds goes with it.
        if found.is_some() {
            menu_item_enabled(
                ui,
                &palette,
                Some(Icon::CircleArrowDown),
                &gettext(locale, "Downloaded with its playlist or album"),
                false,
            );
        } else if menu_item(
            ui,
            &palette,
            Some(Icon::Download),
            &gettext(locale, "Download"),
        ) {
            act(
                app,
                DownloadAction::Add {
                    uri: uri.to_owned(),
                    name: name.to_owned(),
                },
            );
        }
        return;
    }
    match found {
        Some(Status::Preparing | Status::Waiting { .. }) => {
            if menu_item(
                ui,
                &palette,
                Some(Icon::Pause),
                &gettext(locale, "Pause download"),
            ) {
                act(app, DownloadAction::Pause(uri.to_owned()));
            }
        }
        Some(Status::Paused { .. }) => {
            if menu_item(
                ui,
                &palette,
                Some(Icon::Play),
                &gettext(locale, "Resume download"),
            ) {
                act(app, DownloadAction::Resume(uri.to_owned()));
            }
        }
        Some(Status::Problem { .. }) => {
            if menu_item(
                ui,
                &palette,
                Some(Icon::Refresh),
                &gettext(locale, "Retry download"),
            ) {
                act(app, DownloadAction::Retry(uri.to_owned()));
            }
        }
        Some(Status::Done { .. }) | None => {}
    }
    let quality = app.download_quality();
    let outdated = app
        .backend
        .downloads()
        .read(|library| library.count_outdated(Some(uri), quality));
    if outdated > 0 && menu_item(ui, &palette, Some(Icon::Refresh), &update_label(locale)) {
        act(app, DownloadAction::Update(Some(uri.to_owned())));
    }
    if menu_item(
        ui,
        &palette,
        Some(Icon::Trash),
        &gettext(locale, "Remove download"),
    ) {
        act(app, DownloadAction::Remove(uri.to_owned()));
    }
}

/// The download control beside a collection's play button, with its progress.
pub(crate) fn header_button(app: &mut App, ui: &mut Ui, uri: &str, name: &str) {
    if Kind::of(uri).is_none() || !app.can_download() {
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    let group = app.backend.downloads().read(|library| {
        library
            .group(uri)
            .is_some()
            .then(|| library.status(uri))
            .flatten()
    });
    let Some(found) = group else {
        if theme::icon_button(
            ui,
            Icon::Download,
            26.0,
            palette.secondary,
            palette.text,
            &gettext(locale, "Download"),
        )
        .clicked()
        {
            act(
                app,
                DownloadAction::Add {
                    uri: uri.to_owned(),
                    name: name.to_owned(),
                },
            );
        }
        return;
    };
    let (icon, color) = match &found {
        Status::Done { .. } => (Icon::CircleArrowDown, palette.accent),
        Status::Problem { .. } => (Icon::CircleAlert, palette.danger),
        Status::Paused { .. } => (Icon::Pause, palette.secondary),
        Status::Preparing | Status::Waiting { .. } => (Icon::CircleArrowDown, palette.text),
    };
    let button = theme::icon_button(ui, icon, 26.0, color, color, &status_text(locale, &found));
    fastframe_ui::Menu::new().show(&button, |menu| {
        menu.ui().set_min_width(200.0);
        menu_items(menu, app, uri, name);
    });
    if let Status::Waiting {
        done,
        total,
        received,
        size,
    } = found
    {
        ui.add_space(-12.0);
        theme::subtle(
            ui,
            &palette,
            &progress_text(locale, done, total, received, size),
        );
    }
}

/// What a song or episode's row shows of its download.
pub(crate) fn mark(app: &App, uri: &str) -> Option<(Icon, egui::Color32)> {
    // Cheap first: this runs for every row.
    app.downloads_account()?;
    app.backend.downloads().read(|library| {
        library.mark(uri).map(|state| match state {
            State::Done => (Icon::CircleArrowDown, app.palette.accent),
            State::Waiting => (Icon::CircleArrowDown, app.palette.dim),
            State::Problem(_) => (Icon::CircleAlert, app.palette.danger),
        })
    })
}

/// The small mark before a song's artists: downloaded, or on its way.
pub(crate) fn row_mark(line: &mut Line<'_>, app: &App, uri: &str) {
    let Some((icon, color)) = mark(app, uri) else {
        return;
    };
    let rect = line.square(14.0);
    theme::paint_icon(line.ui(), icon, rect, 14.0, color);
}

/// Where a group's page is.
fn page_of(uri: &str) -> Option<Page> {
    if uri == LIKED {
        return Some(Page::LikedSongs);
    }
    Page::from_uri(uri)
}

struct Entry {
    group: Group,
    title: String,
    subtitle: String,
    image: Option<String>,
    status: Status,
    /// Downloaded at another quality than the streaming one.
    outdated: bool,
}

fn entries(library: &Library, locale: Locale, quality: u16) -> Vec<Entry> {
    library
        .groups
        .iter()
        .rev()
        .filter_map(|group| {
            let status = library.status(&group.uri)?;
            let first = group.members.first().and_then(|uri| library.items.get(uri));
            let title = if group.uri == LIKED {
                gettext(locale, "Liked Songs").into_owned()
            } else if group.kind.is_single() {
                first
                    .map(|item| item.title.clone())
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| group.name.clone())
            } else {
                group.name.clone()
            };
            let kind = match group.kind {
                Kind::Song => first.map(|item| item.subtitle.clone()).unwrap_or_default(),
                Kind::Episode => first.map(|item| item.subtitle.clone()).unwrap_or_default(),
                Kind::Album => gettext(locale, "Album").into_owned(),
                Kind::Playlist => gettext(locale, "Playlist").into_owned(),
                Kind::Show => gettext(locale, "Podcast").into_owned(),
                Kind::Liked => String::new(),
            };
            Some(Entry {
                title,
                subtitle: kind,
                image: group
                    .image
                    .clone()
                    .or_else(|| first.and_then(|item| item.image.clone())),
                outdated: library.count_outdated(Some(&group.uri), quality) > 0,
                group: group.clone(),
                status,
            })
        })
        .collect()
}

fn fraction(status: &Status) -> Option<f32> {
    match status {
        Status::Waiting {
            done,
            total,
            received,
            size,
        } if *total > 0 => Some(if *total == 1 && *size > 0 {
            *received as f32 / *size as f32
        } else {
            *done as f32 / *total as f32
        }),
        _ => None,
    }
}

/// The order of what is still on its way: moving, then paused, then stuck.
/// Finished downloads rank last and have a section of their own.
fn rank(status: &Status) -> u8 {
    match status {
        Status::Preparing | Status::Waiting { .. } => 0,
        Status::Paused { .. } => 1,
        Status::Problem { .. } => 2,
        Status::Done { .. } => 3,
    }
}

const ROW_HEIGHT: f32 = 60.0;
const ROW_COVER: f32 = 48.0;

/// What a row plays: the group itself, or the one song or episode.
fn play_action(app: &App, group: &Group) -> Option<Action> {
    Some(match group.kind {
        Kind::Song => Action::PlayUris {
            uris: vec![group.uri.clone()],
            index: 0,
        },
        Kind::Episode => Action::PlayEpisode {
            uri: group.uri.clone(),
            resume_ms: None,
        },
        _ => Action::PlayContext {
            uri: context_of(app, &group.uri)?,
            offset_uri: None,
            offset_index: None,
        },
    })
}

/// The context Spotify plays a group's songs in.
fn context_of(app: &App, uri: &str) -> Option<String> {
    if uri == LIKED {
        app.user
            .as_ref()
            .map(|user| crate::link::liked_songs_uri(&user.id))
    } else {
        Some(uri.to_owned())
    }
}

/// The play button over a row's cover, shown under the pointer, with the
/// keyboard or while it is what plays.
fn row_play(app: &mut App, ui: &mut Ui, group: &Group, cover: Rect, over: bool) {
    let palette = app.palette;
    let context_here = app.playing_context_uri().is_some()
        && app.playing_context_uri() == context_of(app, &group.uri);
    let playing_here = context_here && app.believed_playing();
    let id = ui.unique_id().with("play");
    let focused = ui.memory(|memory| memory.has_focus(id));
    let shown = crate::motion::transition(
        ui.ctx(),
        id.with("shown"),
        over || focused || context_here,
        crate::motion::STANDARD,
        crate::motion::QUICK,
    );
    if shown > 0.0 {
        ui.painter().rect_filled(
            cover,
            CornerRadius::same(theme::CONTROL_RADIUS),
            egui::Color32::from_black_alpha((110.0 * shown) as u8),
        );
    }
    // Always there for the keyboard, painted only once shown.
    let label = gettext(app.locale, if playing_here { "Pause" } else { "Play" });
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cover)
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    child.multiply_opacity(shown);
    let icon = if playing_here {
        Icon::PauseFilled
    } else {
        Icon::PlayFilled
    };
    let response = theme::filled_button_in_cell(
        &child,
        id,
        cover.shrink(8.0),
        icon,
        32.0,
        palette.accent,
        palette.accent_hover,
        palette.on_accent,
        &label,
    );
    if response.clicked() {
        if context_here {
            app.actions.push(Action::TogglePlay);
        } else if let Some(action) = play_action(app, group) {
            app.actions.push(action);
        }
    }
}

fn entry_row(app: &mut App, ui: &mut Ui, palette: &Palette, entry: &Entry) {
    let locale = app.locale;
    let uri = entry.group.uri.clone();
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    // Claimed before its buttons, so theirs win the clicks over them.
    let response = ui.interact(row, ui.unique_id().with("row"), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &entry.title)
    });
    let over = ui.rect_contains_pointer(row);
    let lit = crate::motion::transition(
        ui.ctx(),
        response.id.with("lit"),
        over || response.has_focus(),
        crate::motion::QUICK,
        crate::motion::QUICK,
    );
    if lit > 0.0 {
        ui.painter().rect_filled(
            row,
            CornerRadius::same(theme::CONTROL_RADIUS),
            widgets::row_hover_fill(palette).gamma_multiply(lit),
        );
    }
    let cover = Rect::from_min_size(
        pos2(row.left() + 8.0, row.center().y - ROW_COVER / 2.0),
        Vec2::splat(ROW_COVER),
    );
    let fallback = if entry.group.uri == LIKED {
        Icon::HeartFilled
    } else {
        Icon::Music
    };
    let mut art = ui.new_child(egui::UiBuilder::new().max_rect(cover));
    widgets::cover(
        &mut art,
        palette,
        entry.image.as_deref(),
        ROW_COVER,
        6.0,
        fallback,
    );
    row_play(app, ui, &entry.group, cover, over);

    let mut buttons = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row.shrink2(vec2(8.0, 0.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    row_controls(app, &mut buttons, palette, entry);

    let left = cover.right() + 12.0;
    let right = (buttons.min_rect().left() - 12.0).max(left);
    let progress = fraction(&entry.status);
    let middle = row.center().y - if progress.is_some() { 5.0 } else { 0.0 };
    let painter = ui.painter().with_clip_rect(row);
    crate::bidi::paint_line(
        &painter,
        left,
        right,
        middle - 9.0,
        &entry.title,
        theme::medium(14.5),
        palette.text,
    );
    let mut state = status_text(locale, &entry.status);
    if entry.outdated {
        state = format!("{state} • {}", gettext(locale, "Other quality"));
    }
    let line = if entry.subtitle.is_empty() {
        state
    } else {
        format!("{} • {state}", entry.subtitle)
    };
    let color = match entry.status {
        Status::Problem { .. } => palette.danger,
        _ => palette.secondary,
    };
    crate::bidi::paint_line(
        &painter,
        left,
        right,
        middle + 9.0,
        &line,
        theme::regular(12.5),
        color,
    );
    if let Some(fraction) = progress {
        let fraction = crate::motion::tween(
            ui.ctx(),
            response.id.with("progress"),
            fraction.clamp(0.0, 1.0),
            crate::motion::STANDARD,
            crate::motion::ENTER,
        );
        let track = Rect::from_min_size(
            pos2(left, middle + 20.0),
            vec2((right - left).min(240.0), 3.0),
        );
        paint_bar(ui, palette, track, fraction, palette.accent);
    }
    theme::focus_ring(ui, &response);
    if response.clicked() {
        match page_of(&uri).filter(|_| !entry.group.kind.is_single()) {
            Some(page) => app.actions.push(Action::Open(page)),
            None => {
                if let Some(action) = play_action(app, &entry.group) {
                    app.actions.push(action);
                }
            }
        }
    }
}

/// A thin track filled to `fraction`.
fn paint_bar(ui: &Ui, palette: &Palette, track: Rect, fraction: f32, fill: egui::Color32) {
    let radius = CornerRadius::same(2);
    ui.painter()
        .rect_filled(track, radius, palette.surface_active);
    let mut done = track;
    done.set_width(track.width() * fraction.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, radius, fill);
}

/// A row's own buttons, from the right.
fn row_controls(app: &mut App, ui: &mut Ui, palette: &Palette, entry: &Entry) {
    let locale = app.locale;
    let uri = &entry.group.uri;
    if theme::row_icon_button(
        ui,
        Icon::Trash,
        18.0,
        palette.secondary,
        palette.text,
        &gettext(locale, "Remove download"),
    )
    .clicked()
    {
        act(app, DownloadAction::Remove(uri.clone()));
    }
    let control = match entry.status {
        Status::Preparing | Status::Waiting { .. } => Some((
            Icon::Pause,
            gettext(locale, "Pause download"),
            DownloadAction::Pause(uri.clone()),
        )),
        Status::Paused { .. } => Some((
            Icon::Play,
            gettext(locale, "Resume download"),
            DownloadAction::Resume(uri.clone()),
        )),
        Status::Problem { .. } => Some((
            Icon::Refresh,
            gettext(locale, "Retry download"),
            DownloadAction::Retry(uri.clone()),
        )),
        Status::Done { .. } => None,
    };
    if entry.outdated
        && theme::row_icon_button(
            ui,
            Icon::Refresh,
            18.0,
            palette.accent,
            palette.accent_hover,
            &update_label(locale),
        )
        .clicked()
    {
        act(app, DownloadAction::Update(Some(uri.clone())));
    }
    if let Some((icon, label, action)) = control
        && theme::row_icon_button(ui, icon, 18.0, palette.secondary, palette.text, &label).clicked()
    {
        act(app, action);
    }
}

/// Pause, resume and retry for everything, with removal behind More.
fn toolbar(app: &mut App, ui: &mut Ui, paused: bool, working: bool, problems: bool) {
    let palette = app.palette;
    let locale = app.locale;
    ui.horizontal(|ui| {
        let all = if paused {
            Some((
                Icon::Play,
                gettext(locale, "Resume all"),
                DownloadAction::ResumeAll,
            ))
        } else if working {
            Some((
                Icon::Pause,
                gettext(locale, "Pause all"),
                DownloadAction::PauseAll,
            ))
        } else {
            None
        };
        if let Some((icon, label, action)) = all
            && theme::soft_button(ui, &palette, Some(icon), &label, false).clicked()
        {
            act(app, action);
        }
        if problems
            && theme::soft_button(
                ui,
                &palette,
                Some(Icon::Refresh),
                &gettext(locale, "Retry all"),
                false,
            )
            .clicked()
        {
            act(app, DownloadAction::RetryAll);
        }
        let more = theme::icon_button(
            ui,
            Icon::Ellipsis,
            18.0,
            palette.secondary,
            palette.text,
            &gettext(locale, "More"),
        );
        fastframe_ui::Menu::new().show(&more, |menu| {
            menu.ui().set_min_width(200.0);
            if menu_item(
                menu,
                &palette,
                Some(Icon::Trash),
                &gettext(locale, "Remove all"),
            ) {
                app.actions
                    .push(Action::ShowDialog(Dialog::ConfirmRemoveDownloads));
            }
        });
    });
}

/// The quiet note that some downloads are at another quality, with the
/// button that fetches them again.
fn quality_banner(app: &mut App, ui: &mut Ui, outdated: usize) {
    let palette = app.palette;
    let locale = app.locale;
    // Translators: {count} is a number of downloads.
    let note = ngettext(
        locale,
        "{count} download uses another quality",
        "{count} downloads use another quality",
        u32::try_from(outdated).unwrap_or(u32::MAX),
    )
    .replace("{count}", &outdated.to_string());
    egui::Frame::new()
        .fill(palette.surface)
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(egui::Margin::symmetric(16, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let wide = ui.available_width() > 560.0;
            let words = |ui: &mut Ui| {
                theme::text(ui, &note, theme::regular(13.0), palette.text);
            };
            let mut again = false;
            let button = |ui: &mut Ui| {
                theme::soft_button(
                    ui,
                    &palette,
                    Some(Icon::Refresh),
                    &update_label(locale),
                    false,
                )
                .clicked()
            };
            if wide {
                ui.horizontal(|ui| {
                    ui.set_height(30.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        again = button(ui);
                        ui.with_layout(Layout::left_to_right(Align::Center), words);
                    });
                });
            } else {
                words(ui);
                ui.add_space(8.0);
                again = button(ui);
            }
            if again {
                act(app, DownloadAction::Update(None));
            }
        });
}

pub(crate) fn page(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(8.0);
    theme::text(
        ui,
        gettext(locale, "Downloads"),
        theme::bold(28.0),
        palette.text,
    );
    if !app.can_download() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Download,
            &gettext(locale, "Downloads are not available"),
            &gettext(
                locale,
                "They need Premium and Spotifast's own player, not Soloist.",
            ),
        );
        return;
    }
    let quality = app.download_quality();
    let (found, paused, bytes, outdated) = app.backend.downloads().read(|library| {
        (
            entries(library, locale, quality),
            library.paused,
            library.bytes(),
            library.count_outdated(None, quality),
        )
    });
    let summary = gettext(
        locale,
        "Downloads play from this computer but need a connection to play. {size} used.",
    )
    .replace("{size}", &crate::storage::format_bytes(bytes));
    ui.add(
        egui::Label::new(
            egui::RichText::new(summary)
                .font(theme::regular(13.0))
                .color(palette.secondary),
        )
        .wrap(),
    );
    let limit = app.settings.download_limit_mb * 1024 * 1024;
    if limit > 0 {
        ui.add_space(8.0);
        let (track, _) =
            ui.allocate_exact_size(vec2(ui.available_width().min(320.0), 4.0), Sense::hover());
        let used = bytes as f32 / limit as f32;
        let fill = if used >= 1.0 {
            palette.danger
        } else {
            palette.accent
        };
        paint_bar(ui, &palette, track, used, fill);
    }
    ui.add_space(12.0);
    if found.is_empty() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Download,
            &gettext(locale, "Nothing downloaded yet"),
            &gettext(
                locale,
                "Download songs, albums, playlists and episodes from their menus.",
            ),
        );
        return;
    }
    let working = found
        .iter()
        .any(|entry| matches!(entry.status, Status::Preparing | Status::Waiting { .. }));
    let problems = found
        .iter()
        .any(|entry| matches!(entry.status, Status::Problem { .. }));
    toolbar(app, ui, paused, working, problems);
    if outdated > 0 {
        ui.add_space(12.0);
        quality_banner(app, ui, outdated);
    }
    let mut found = found;
    found.sort_by_key(|entry| rank(&entry.status));
    let split = found.partition_point(|entry| rank(&entry.status) < 3);
    let (going, done) = found.split_at(split);
    for (heading, entries) in [
        (gettext(locale, "In progress"), going),
        (gettext(locale, "Downloaded"), done),
    ] {
        if entries.is_empty() {
            continue;
        }
        ui.add_space(20.0);
        theme::text(ui, heading, theme::bold(18.0), palette.text);
        ui.add_space(8.0);
        for entry in entries {
            ui.push_id(&entry.group.uri, |ui| entry_row(app, ui, &palette, entry));
            ui.add_space(2.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What moves comes first, then paused, then stuck; only finished
    /// downloads belong to the section below.
    #[test]
    fn downloads_on_their_way_lead_and_finished_ones_come_last() {
        let waiting = Status::Waiting {
            done: 1,
            total: 2,
            received: 0,
            size: 0,
        };
        let paused = Status::Paused { done: 1, total: 2 };
        let stuck = Status::Problem {
            problem: Problem::NoSpace,
            done: 0,
            total: 1,
        };
        let done = Status::Done { total: 1, size: 1 };
        let mut order = [&done, &stuck, &paused, &waiting];
        order.sort_by_key(|status| rank(status));
        assert!(order == [&waiting, &paused, &stuck, &done]);
        assert!(rank(&stuck) < 3 && rank(&done) == 3);
    }
}
