//! Themes and the colours taken from cover art.

use super::*;

/// How long a cover whose colour could not be read waits to be asked again,
/// doubling after each failure, and how many times it is read in all.
pub(super) const ACCENT_RETRY: Duration = Duration::from_secs(5);

pub(super) const ACCENT_READS: u32 = 3;

/// A cover whose colour could not be read: how often it failed, and when to
/// ask for it again.
pub(super) struct AccentFailure {
    pub(super) failures: u32,
    pub(super) retry_at: Instant,
}

impl App {
    /// The artwork width to ask Spotify for, for art drawn `points` wide on
    /// the window's display.
    pub fn art_px(&self, points: f32) -> u32 {
        crate::api::models::art_target(self.pixels_per_point, points)
    }

    /// The playing art for a cover drawn `points` wide: the small rendition
    /// while it is sharp enough, the large one once the display needs more
    /// pixels than the small one has.
    pub fn small_art<'a>(&self, now: &'a NowPlaying, points: f32) -> Option<&'a str> {
        let small = now.art_small.as_deref();
        let large = now.art_url.as_deref();
        if self.art_px(points) > crate::api::models::SMALL_ART_WIDTH {
            large.or(small)
        } else {
            small.or(large)
        }
    }

    /// The colour to tint the interface with, from the playing art.
    pub fn now_playing_tint(&self) -> Option<Color32> {
        if !self.settings.accent_from_art {
            return None;
        }
        let now = self.now_playing()?;
        let url = now.art_small.or(now.art_url)?;
        self.accents.get(&url).copied()
    }

    /// The playing art's colours, the accent first, for the visualizer.
    pub fn now_playing_palette(&self) -> Option<&[[u8; 3]]> {
        if !self.settings.accent_from_art {
            return None;
        }
        let now = self.now_playing()?;
        let url = now.art_small.or(now.art_url)?;
        self.art_palettes.get(&url).map(Vec::as_slice)
    }

    /// The colours read from the cover at `url`, the most striking first,
    /// or none until [`App::tint_for`] has read them.
    pub fn art_colors(&self, url: &str) -> &[[u8; 3]] {
        self.art_palettes.get(url).map_or(&[], Vec::as_slice)
    }

    pub fn tint_for(&mut self, url: Option<&str>) -> Option<Color32> {
        let url = url?;
        if let Some(color) = self.accents.get(url) {
            return Some(*color);
        }
        // Pages ask every frame: a cover found to have no colour is not read
        // again, and one that could not be read waits before the next try,
        // longer each time, and is given up on after a few.
        if self.accent_missing.contains(url)
            || self.accent_failed.get(url).is_some_and(|failed| {
                failed.failures >= ACCENT_READS || Instant::now() < failed.retry_at
            })
        {
            return None;
        }
        if self.accent_pending.insert(url.to_string()) {
            self.backend.send(Command::Accent {
                url: url.to_string(),
            });
        }
        None
    }

    /// How long until the next read of a cover whose colour could not be
    /// read is due, so a frame comes for it even while the window is idle.
    pub(super) fn next_accent_retry(&self, now: Instant) -> Option<Duration> {
        self.accent_failed
            .values()
            .filter(|failed| failed.failures < ACCENT_READS && failed.retry_at > now)
            .map(|failed| failed.retry_at - now)
            .min()
    }

    /// Called at launch or by the local reload command. Construction and window
    /// attachment never scan theme files.
    pub fn load_custom_themes(&mut self, waker: &Waker) {
        let waker = waker.clone();
        // The saved choices are read first: the one palette, and Follow
        // system's light and dark ones.
        let selected = self
            .settings
            .custom_theme
            .clone()
            .into_iter()
            .chain(self.settings.theme_pair.filenames());
        self.custom_themes
            .start(self.dirs.config.join("themes"), selected, move || {
                waker.wake()
            });
    }

    /// Adds the desktop's palettes (Omarchy on Linux) for a normal launch.
    pub fn enable_desktop_themes(&mut self) {
        theme::enable_desktop_themes(&mut self.custom_themes);
    }

    pub(super) fn poll_custom_themes(&mut self, ctx: &egui::Context) {
        // The themes folder or Omarchy's current theme changed on disk.
        if self.custom_themes.needs_reload() {
            self.actions.push(Action::ReloadThemes);
        }
        if self.custom_themes.poll() {
            self.adopt_custom_themes(ctx);
        }
    }

    /// Takes the selected and the desktop's palettes from a finished scan.
    pub(super) fn adopt_custom_themes(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        if let Some(filename) = &self.settings.custom_theme
            && let Some(theme) = self.custom_themes.find(filename)
            && self.settings.custom_theme_cache.as_ref() != Some(theme)
        {
            // Use the current selection, never the selection captured by the scan.
            self.settings.custom_theme_cache = Some(theme.clone());
            changed = true;
        }
        if self.custom_themes.follows_omarchy() {
            if let Some(theme) = self.custom_themes.system_theme()
                && self.settings.system_theme_cache.as_ref() != Some(theme)
            {
                self.settings.system_theme_cache = Some(theme.clone());
                changed = true;
            }
        } else if self.settings.system_theme_cache.take().is_some() {
            changed = true;
        }
        // An edited light or dark palette shows its new colours.
        if self.settings.theme_pair.refresh(&self.custom_themes) {
            changed = true;
        }
        if changed {
            self.mark_settings_dirty();
            ctx.set_theme(self.theme_preference());
        }
    }

    /// The palette file's colours to show while the system is `dark` or
    /// light, `None` for Spotifast's own Light or Dark.
    pub(super) fn custom_palette(&self, dark: bool) -> Option<Palette> {
        self.settings.cached_palette(dark)
    }

    pub(super) fn theme_preference(&self) -> egui::ThemePreference {
        // One palette fixes light or dark; Follow system's light and dark
        // palettes keep following the system.
        if let Some(palette) = self.settings.fixed_palette() {
            return if palette.dark {
                egui::ThemePreference::Dark
            } else {
                egui::ThemePreference::Light
            };
        }
        match self.settings.theme {
            ThemeChoice::Dark => egui::ThemePreference::Dark,
            ThemeChoice::Light => egui::ThemePreference::Light,
            ThemeChoice::System => egui::ThemePreference::System,
        }
    }

    pub(super) fn apply_theme(&mut self, ctx: &egui::Context) {
        // winit reports no system theme on Linux, so "Follow system" falls
        // back to what the desktop portal says.
        #[cfg(target_os = "linux")]
        if let Some(dark) = self
            .system_appearance
            .as_ref()
            .and_then(crate::appearance::SystemAppearance::dark)
        {
            let theme = if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            };
            if ctx.options(|options| options.fallback_theme) != theme {
                ctx.options_mut(|options| options.fallback_theme = theme);
            }
        }
        let dark = ctx.theme() == egui::Theme::Dark;
        let palette = self.custom_palette(dark).unwrap_or_else(|| {
            if dark {
                Palette::dark()
            } else {
                Palette::light()
            }
        });
        if self.applied_dark != Some(dark) || self.palette != palette {
            // The first colours need no reveal.
            if self.reveal_theme_changes && !self.motion.reduced() && self.applied_dark.is_some() {
                self.theme_transition.begin(ctx);
                if self.theme_transition.holding(ctx) {
                    return;
                }
            }
            self.palette = palette;
            theme::apply(ctx, &self.palette);
            crate::motion::apply(ctx, self.motion.reduced());
            self.applied_dark = Some(dark);
            self.accents.clear();
            self.accent_pending.clear();
            self.accent_missing.clear();
            self.accent_failed.clear();
        }
    }
}

#[cfg(test)]
mod tests;
