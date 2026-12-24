//! Toasts and the one-off banners.

use super::*;

/// How long a toast stays on screen, its fades included.
pub(crate) const TOAST_LIFETIME: Duration = Duration::from_millis(3200);

/// Identical errors arriving closer than this are one event, not several:
/// a queued click can ask for playback again before the last answer lands.
pub(super) const TOAST_DEDUPE: Duration = Duration::from_secs(3);

/// The banner suggesting a personal app appears at most this often.
pub(super) const SLOW_BANNER_INTERVAL: jiff::SignedDuration = jiff::SignedDuration::from_hours(24);

/// A "too many requests" answer older than this no longer brings up the
/// banner: Spotify has likely caught up by the time a dialog closes.
pub(super) const SLOW_BANNER_FRESH: Duration = Duration::from_secs(60);

/// Whether a day has passed since the banner last appeared. A missing,
/// unreadable or future time (a clock set back) does not hold it back.
pub(super) fn slow_banner_due(last: Option<&str>, now: jiff::Timestamp) -> bool {
    let Some(last) = last.and_then(|value| value.parse::<jiff::Timestamp>().ok()) else {
        return true;
    };
    let elapsed = now.duration_since(last);
    elapsed < jiff::SignedDuration::ZERO || elapsed >= SLOW_BANNER_INTERVAL
}

impl App {
    pub fn toast(&mut self, message: impl Into<String>) {
        self.toasts.push(Toast {
            message: message.into(),
            kind: ToastKind::Info,
            created: Instant::now(),
        });
        self.toasts.truncate(4);
    }

    pub fn toast_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        log::warn!("{message}");
        if self.toasts.last().is_some_and(|toast| {
            toast.kind == ToastKind::Error
                && toast.message == message
                && toast.created.elapsed() < TOAST_DEDUPE
        }) {
            return;
        }
        self.toasts.push(Toast {
            message,
            kind: ToastKind::Error,
            created: Instant::now(),
        });
    }

    /// A connected Premium listener still on the shared grant from before
    /// 0.14.2, without a personal app, who could set one up, and nothing
    /// else is asking for their attention.
    pub(super) fn could_suggest_personal_app(&self) -> bool {
        self.shared_grant
            && self
                .settings
                .web_client_id
                .as_deref()
                .is_none_or(|id| id.trim().is_empty())
            && self.web_app.is_none()
            && self.is_connected()
            && !self.offline
            && self.user.as_ref().and_then(|user| user.product.as_deref()) == Some("premium")
            && self.dialog.is_none()
            && !self.show_devices
            && self.page() != &Page::Settings
    }

    pub(super) fn maybe_suggest_personal_app(&mut self) {
        if self.settings.personal_app_intro_seen || !self.could_suggest_personal_app() {
            return;
        }
        self.dialog = Some(Dialog::PersonalAppIntro);
    }

    /// The listener answered the introduction: it counts as today's
    /// suggestion, so the banner does not follow straight after it.
    pub(super) fn intro_answered(&mut self, now: jiff::Timestamp) {
        self.settings.personal_app_intro_seen = true;
        self.settings.slow_app_banner.shown_at = Some(now.to_string());
        self.settings_dirty = true;
    }

    /// Brings up the "Spotify is being slow" banner after Spotify recently
    /// told the shared app it sent too many requests: at most once a day,
    /// and never after the listener closed it three times.
    pub(super) fn maybe_show_slow_banner(&mut self, now: jiff::Timestamp) {
        if self.slow_banner {
            // A personal app arrived, or the account changed.
            let personal = self
                .settings
                .web_client_id
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
                || self.web_app.is_some();
            if personal || !self.is_connected() {
                self.slow_banner = false;
            }
            return;
        }
        let banner = &self.settings.slow_app_banner;
        if !self
            .shared_rate_limited_at
            .is_some_and(|at| at.elapsed() < SLOW_BANNER_FRESH)
            || banner.dismissals >= crate::settings::SlowAppBanner::MAX_DISMISSALS
            || !slow_banner_due(banner.shown_at.as_deref(), now)
            || !self.could_suggest_personal_app()
        {
            return;
        }
        self.slow_banner = true;
        self.settings.slow_app_banner.shown_at = Some(now.to_string());
        self.settings_dirty = true;
    }
}

#[cfg(test)]
mod tests;
