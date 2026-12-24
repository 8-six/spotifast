//! Songs played from files on this computer.

use super::*;

pub(super) const LOCAL_URI_PREFIX: &str = "spotify:local:";

/// The files in the local files folder, found by the `spotify:local:` URI a
/// playlist lists each by.
#[derive(Default)]
pub struct LocalFiles {
    pub(super) exact: HashMap<String, std::path::PathBuf>,
    /// The player's own lookup, so a song shows as playable exactly when the
    /// player would find a file for it, small differences included (#1116).
    pub(super) player: librespot_playback::local_file::LocalFileLookup,
}

impl LocalFiles {
    pub fn get(&self, uri: &str) -> Option<&std::path::Path> {
        if let Some(path) = self.exact.get(&local_file_key(uri)) {
            return Some(path);
        }
        self.player
            .get(&librespot_core::SpotifyUri::from_uri(uri).ok()?)
    }

    pub fn len(&self) -> usize {
        self.exact.len()
    }

    pub fn is_empty(&self) -> bool {
        self.exact.is_empty()
    }
}

impl From<librespot_playback::local_file::LocalFileLookup> for LocalFiles {
    fn from(player: librespot_playback::local_file::LocalFileLookup) -> Self {
        let exact = player
            .iter()
            .map(|(uri, path)| (uri.to_uri(), path.to_path_buf()))
            .collect();
        Self { exact, player }
    }
}

impl From<HashMap<String, std::path::PathBuf>> for LocalFiles {
    fn from(exact: HashMap<String, std::path::PathBuf>) -> Self {
        Self {
            exact,
            ..Self::default()
        }
    }
}

/// A `spotify:local:` URI as the player keys it, parsed and written back as
/// librespot does; empty for any other URI.
pub(crate) fn local_file_key(uri: &str) -> String {
    if !uri.starts_with(LOCAL_URI_PREFIX) {
        return String::new();
    }
    librespot_core::SpotifyUri::from_uri(uri)
        .map(|uri| uri.to_uri())
        .unwrap_or_default()
}

impl App {
    /// Plays local files from `folder` as well.
    pub(crate) fn add_local_folder(&mut self, folder: &std::path::Path) {
        if self.settings.add_local_folder(folder) {
            self.local_folders_changed();
        }
    }

    /// Stops playing local files from `folder`; from all of them for `None`.
    pub(crate) fn remove_local_folder(&mut self, folder: Option<&std::path::Path>) {
        let before = self.settings.local_folders.len();
        self.settings
            .local_folders
            .retain(|held| folder.is_some_and(|folder| std::path::Path::new(held) != folder));
        if self.settings.local_folders.len() != before {
            self.local_folders_changed();
        }
    }

    /// The player reads the folders when it starts, so it restarts.
    fn local_folders_changed(&mut self) {
        self.settings_dirty = true;
        self.local_files = None;
        self.forget_local_library();
        self.scan_local_files();
        self.actions.push(Action::RestartEngine);
    }

    pub(super) fn scan_local_files(&self) {
        let folders = self.settings.local_folders();
        if !folders.is_empty() {
            self.backend.send(Command::ScanLocalFiles(folders));
        }
    }

    /// The file in the local files folder that `uri` plays from.
    pub fn local_file(&self, uri: &str) -> Option<&std::path::Path> {
        if !uri.starts_with(LOCAL_URI_PREFIX) {
            return None;
        }
        let (_, files) = self.local_files.as_ref()?;
        files.get(uri)
    }

    /// The cover embedded in the local file `uri` plays from, unless it
    /// was read and holds none (#1001).
    pub fn local_art(&self, uri: &str) -> Option<String> {
        let url = crate::local_tags::art_url(self.local_file(uri)?);
        (!self.backend.art().is_coverless(&url)).then_some(url)
    }

    /// The cover for `item` drawn about `pixels` wide: Spotify's, or for a
    /// local file the one in the file.
    pub fn item_image(&self, item: &PlayableItem, pixels: u32) -> Option<String> {
        item.image(pixels)
            .map(str::to_string)
            .or_else(|| self.local_art(item.uri()))
    }

    /// Whether `item` can start playback here: a local file only when the
    /// local files folder holds it.
    pub fn row_playable(&self, item: &PlayableItem) -> bool {
        crate::ui::widgets::row_playable(item) || self.local_file(item.uri()).is_some()
    }
}

#[cfg(test)]
mod tests;
