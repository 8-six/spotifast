//! Songs and episodes kept on disk, still encrypted, to play without
//! streaming. Spotify authorises every play, so a connection is needed.

mod app;
pub mod engine;
pub mod files;
pub mod index;
pub mod source;
pub mod spotify;

use std::sync::Arc;

pub use app::DownloadAction;
pub(crate) use app::collection_uri;
pub use engine::{Downloads, Pace};

/// The queue the interface talks to, and the source the backend hands its
/// session to.
#[derive(Clone)]
pub struct Service {
    pub queue: Downloads,
    pub source: Arc<spotify::Spotify>,
}

impl Service {
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            queue: Downloads::new(changed),
            source: Arc::default(),
        }
    }

    /// The queue's task, to spawn once on the runtime.
    pub fn engine(
        &self,
        dirs: &crate::paths::AppDirs,
    ) -> impl Future<Output = ()> + Send + 'static {
        let files = files::Files::new(dirs.downloads_dir(), dirs.audio_cache_dir());
        self.queue
            .engine(self.source.clone(), files, Pace::default())
    }
}
