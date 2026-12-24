//! Downloads in the interface: the control on a collection's header, the
//! entries of item menus, the mark on a song row and the Downloads page.
//!
//! A download plays from disk but Spotify still authorises each play, which
//! is what the page says; nothing here calls it offline listening.

use egui::{Align, CornerRadius, Layout, Sense, Ui, vec2};

use crate::app::App;
use crate::downloads::DownloadAction;
use crate::downloads::index::{Group, Kind, LIKED, Library, Problem, State, Status};
use crate::i18n::{Locale, gettext};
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
            "{} · {}",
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

fn entry_row(app: &mut App, ui: &mut Ui, palette: &Palette, entry: &Entry) {
    let locale = app.locale;
    let uri = entry.group.uri.clone();
    let row = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 60.0));
    let lit = crate::motion::transition(
        ui.ctx(),
        ui.unique_id().with("lit"),
        ui.rect_contains_pointer(row),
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
    ui.horizontal(|ui| {
        ui.set_height(60.0);
        ui.add_space(8.0);
        let fallback = if entry.group.uri == LIKED {
            Icon::HeartFilled
        } else {
            Icon::Music
        };
        widgets::cover(ui, palette, entry.image.as_deref(), 48.0, 6.0, fallback);
        ui.add_space(4.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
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
                && theme::icon_button(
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
                && theme::icon_button(ui, icon, 18.0, palette.secondary, palette.text, &label)
                    .clicked()
            {
                act(app, action);
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // The words sit in the middle of the row.
                ui.add_space(if fraction(&entry.status).is_some() {
                    8.0
                } else {
                    12.0
                });
                let title = theme::link(ui, &entry.title, theme::medium(14.5), palette.text);
                if title.clicked() {
                    let page = if entry.group.kind.is_single() {
                        None
                    } else {
                        page_of(&uri)
                    };
                    if let Some(page) = page {
                        app.actions.push(Action::Open(page));
                    }
                }
                let mut state = status_text(locale, &entry.status);
                if entry.outdated {
                    state = format!("{state} · {}", gettext(locale, "Other quality"));
                }
                let line = if entry.subtitle.is_empty() {
                    state
                } else {
                    format!("{} · {state}", entry.subtitle)
                };
                let color = match entry.status {
                    Status::Problem { .. } => palette.danger,
                    _ => palette.secondary,
                };
                theme::text(ui, line, theme::regular(12.5), color);
                if let Some(fraction) = fraction(&entry.status) {
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(ui.available_width().min(240.0), 3.0),
                        Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(2), palette.surface_active);
                    let mut done = rect;
                    done.set_width(rect.width() * fraction.clamp(0.0, 1.0));
                    ui.painter()
                        .rect_filled(done, CornerRadius::same(2), palette.accent);
                }
            });
        });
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
    ui.horizontal(|ui| {
        if paused {
            if theme::soft_button(
                ui,
                &palette,
                Some(Icon::Play),
                &gettext(locale, "Resume all"),
                false,
            )
            .clicked()
            {
                act(app, DownloadAction::ResumeAll);
            }
        } else if working
            && theme::soft_button(
                ui,
                &palette,
                Some(Icon::Pause),
                &gettext(locale, "Pause all"),
                false,
            )
            .clicked()
        {
            act(app, DownloadAction::PauseAll);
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
        if theme::soft_button(
            ui,
            &palette,
            Some(Icon::Trash),
            &gettext(locale, "Remove all"),
            false,
        )
        .clicked()
        {
            app.actions
                .push(Action::ShowDialog(Dialog::ConfirmRemoveDownloads));
        }
    });
    if outdated > 0 {
        ui.add_space(12.0);
        egui::Frame::new()
            .fill(palette.surface)
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(egui::Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(16.0, 8.0);
                    theme::text(
                        ui,
                        // Translators: {count} is a number of downloads.
                        gettext(
                            locale,
                            "Downloads made at another quality than the download quality: {count}",
                        )
                        .replace("{count}", &outdated.to_string()),
                        theme::regular(13.0),
                        palette.text,
                    );
                    if theme::soft_button(
                        ui,
                        &palette,
                        Some(Icon::Refresh),
                        &update_label(locale),
                        false,
                    )
                    .clicked()
                    {
                        act(app, DownloadAction::Update(None));
                    }
                });
            });
    }
    ui.add_space(12.0);
    for entry in &found {
        ui.push_id(&entry.group.uri, |ui| entry_row(app, ui, &palette, entry));
        ui.add_space(2.0);
    }
}
