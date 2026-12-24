//! Reading the local folders for their page, off the UI thread.

use std::sync::Arc;
use std::sync::mpsc;

use super::*;
use crate::local_library::Index;

/// A scan on its way.
pub(super) type Scan = mpsc::Receiver<Index>;

impl App {
    /// Reads the folders, unless they are read or being read.
    pub(super) fn load_local_library(&mut self) {
        if self.local_scan.is_some() || !self.local_index.needs_load() {
            return;
        }
        let folders = self.settings.local_folders();
        if folders.is_empty() {
            return;
        }
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("local-library".into())
            .spawn(move || {
                let _ = send.send(crate::local_library::scan(&folders));
            });
        match spawned {
            Ok(_) => {
                self.local_scan = Some(receive);
                self.local_index = Loadable::Loading;
            }
            Err(error) => self.local_index = Loadable::Failed(error.to_string()),
        }
    }

    /// The folders changed: what was read, and any read on its way, is stale.
    pub(super) fn forget_local_library(&mut self) {
        self.local_scan = None;
        self.local_index = Loadable::NotLoaded;
        self.local_view = Default::default();
    }

    pub(super) fn poll_local_library(&mut self, ctx: &egui::Context) {
        let Some(scan) = &self.local_scan else {
            return;
        };
        match scan.try_recv() {
            Ok(index) => {
                self.local_index = Loadable::Loaded(Arc::new(index));
                self.local_scan = None;
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.local_index =
                    Loadable::Failed(gettext(self.locale, "Couldn't read the folders.").into());
                self.local_scan = None;
            }
        }
    }
}
