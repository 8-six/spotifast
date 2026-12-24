//! The equalizer and the audio folders.

use super::*;

impl App {
    /// Creates a config folder if needed and opens it in the file manager.
    /// The backend does it off the UI thread, because on Linux the launcher
    /// can wait until the file manager quits (#1552).
    pub(super) fn open_folder(&mut self, folder: std::path::PathBuf) {
        self.backend.send(Command::OpenFolder(folder));
    }

    /// Tells that a folder from `open_folder` could not be opened.
    pub(super) fn folder_not_opened(&mut self, folder: &std::path::Path, error: &str) {
        self.toast_error(
            // Translators: {folder} is a folder path and {error} is an error message.
            gettext(self.locale, "Couldn't open {folder}: {error}")
                .replace("{folder}", &folder.display().to_string())
                .replace("{error}", error),
        );
    }

    /// Sends equalizer settings to the player and marks them for saving.
    pub(super) fn push_eq(&mut self) {
        if let Ok(mut shared) = self.eq.lock() {
            *shared = eq_settings(&self.settings);
        }
        self.settings_dirty = true;
    }
}
