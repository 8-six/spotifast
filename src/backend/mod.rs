//! Bridge between the UI thread and asynchronous work.
//!
//! egui runs on the main thread and must never block. A dedicated tokio
//! runtime hosts the librespot engine, the Web API client, sign-in, and
//! artwork fetches; the two sides talk through channels. Every event wakes
//! the interface with `request_repaint`, so the app stays event-driven and
//! idle when nothing is happening.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use librespot_core::authentication::Credentials;
use tokio::sync::{mpsc, watch};

use crate::api::models::*;
use crate::api::{
    AccountId, ApiClient, ApiError, ApiGateway, ApiSource, NetActivity, Operation, PlayRequest,
    PlaylistId, SessionState, TokenProvider, WebTokens,
};
use crate::credentials::{
    Grant as StoredGrant, Lease as CredentialLease, Slot as CredentialSlot,
    Store as CredentialStore,
};
use crate::http::Http;
use crate::images::ArtLoader;
use crate::model::{PlaylistCache, TopPeriod};
use crate::paths::AppDirs;
use crate::player::{
    Engine, EngineConfig, EngineEvent, Heard, KeptPlayer, LocalState, PlaybackResume, PlayerCommand,
};
use crate::session_reads;
use crate::settings::ProxyConfig;

mod actions;
#[cfg(test)]
mod album_type_lookup_tests;
#[cfg(test)]
mod authorization_tests;
mod cache_queue;
#[cfg(test)]
mod cover_routing_tests;
mod devices;
mod engine_link;
mod lookups;
mod messages;
#[cfg(test)]
mod playlist_cache_tests;
mod playlist_files;
#[cfg(test)]
mod playlist_header_lookup_tests;
mod releases;
mod requests;
mod session_fallback;
#[cfg(test)]
mod session_tests;
mod sign_in;
#[cfg(test)]
mod tests;
mod transport;

use actions::*;
#[cfg(test)]
use devices::*;
#[cfg(test)]
use engine_link::*;
use lookups::*;
pub use messages::*;
use playlist_files::*;
#[cfg(all(test, feature = "demo"))]
pub(crate) use playlist_files::{read_playlist_cache_for_perf, write_playlist_cache_for_perf};
use releases::*;
pub use requests::*;
use session_fallback::*;
use sign_in::*;
use transport::*;

/// Background services (the runtime, MPRIS, the tray) outlive individual
/// windows: the window is destroyed when it closes to the tray and created
/// again on demand. They therefore hold this handle, which repaints
/// whichever window exists, instead of an `egui::Context`.
pub use fastframe_shell::Waker;

/// The interface's handle to the runtime.
pub struct Backend {
    pub soloist_output_volume: crate::soloist::OutputVolume,
    commands: mpsc::UnboundedSender<Command>,
    events: std::sync::mpsc::Receiver<Event>,
    art: ArtLoader,
    downloads: crate::downloads::Service,
    activity: Arc<NetActivity>,
    thread: Option<std::thread::JoinHandle<()>>,
    offline: bool,
    #[cfg(test)]
    network_statuses: std::sync::Mutex<Vec<bool>>,
    #[cfg(test)]
    playlist_item_requests: std::sync::Mutex<Vec<(String, u32, u64)>>,
    #[cfg(test)]
    playlist_item_bulk: std::sync::Mutex<Vec<bool>>,
    #[cfg(test)]
    playlist_sample_requests: std::sync::Mutex<Vec<(String, u32, u64)>>,
    #[cfg(test)]
    playlist_add_requests: std::sync::Mutex<Vec<ApiRequest>>,
    #[cfg(test)]
    remote_play_requests: std::sync::Mutex<Vec<ApiRequest>>,
    #[cfg(test)]
    remote_shuffle_requests: std::sync::Mutex<Vec<ApiRequest>>,
    #[cfg(test)]
    transfer_requests: std::sync::Mutex<Vec<ApiRequest>>,
    #[cfg(test)]
    queue_requests: std::sync::Mutex<Vec<ApiRequest>>,
    #[cfg(test)]
    queued_tracks: std::sync::Mutex<Vec<String>>,
    #[cfg(test)]
    player_commands: std::sync::Mutex<Vec<PlayerCommand>>,
    #[cfg(test)]
    album_type_requests: std::sync::Mutex<Vec<Vec<String>>>,
    #[cfg(test)]
    home_episode_requests: std::sync::Mutex<Vec<(Vec<String>, u64)>>,
    #[cfg(test)]
    library_cache_stores: std::sync::Mutex<Vec<crate::account_cache::Cache<Vec<Playlist>>>>,
    #[cfg(test)]
    playlist_row_removals: std::sync::Mutex<Vec<(String, Vec<session_reads::RemovedRow>)>>,
    #[cfg(test)]
    playlist_cache_loads: std::sync::Mutex<Vec<(String, u64)>>,
    #[cfg(test)]
    home_cache_stores:
        std::sync::Mutex<Vec<crate::account_cache::Cache<crate::model::HomeSnapshot>>>,
    #[cfg(test)]
    top_tracks_requests: std::sync::Mutex<Vec<(TopPeriod, u32, bool, u64)>>,
}

impl Backend {
    pub fn spawn(
        dirs: AppDirs,
        engine_config: EngineConfig,
        web_client_id: Option<String>,
        waker: Waker,
        restore_sign_in: bool,
    ) -> Self {
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = std::sync::mpsc::channel();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("spotifast-runtime")
            .enable_all()
            .build()
            .expect("unable to start the async runtime");
        let http = if restore_sign_in {
            Http::unavailable("Restoring proxy settings".into())
        } else {
            Http::from_proxy(&engine_config.proxy).unwrap_or_else(|error| {
                let _ = event_tx.send(Event::Error(format!(
                    "Network configuration failed: {error}"
                )));
                Http::unavailable(error)
            })
        };
        let art = ArtLoader::new(http.clone(), runtime.handle().clone(), dirs.art_cache_dir());
        let activity = Arc::new(NetActivity::default());

        let downloads_waker = waker.clone();
        let downloads = crate::downloads::Service::new(move || downloads_waker.wake());
        runtime.spawn(downloads.engine(&dirs));
        let worker_downloads = downloads.clone();

        let soloist_output_volume = crate::soloist::OutputVolume::default();
        let worker_output_volume = soloist_output_volume.clone();
        let worker_activity = Arc::clone(&activity);
        let worker_art = art.clone();
        let worker_commands = command_tx.clone();
        let thread = std::thread::Builder::new()
            .name("spotifast-backend".to_string())
            .spawn(move || {
                runtime.block_on(async move {
                    let mut worker = Worker::new(
                        dirs,
                        engine_config,
                        web_client_id,
                        http,
                        worker_art,
                        worker_activity,
                        event_tx,
                        worker_commands,
                        waker,
                    );
                    worker.soloist_output_volume = worker_output_volume;
                    worker.downloads = worker_downloads;
                    if restore_sign_in {
                        worker.restore_session();
                    }
                    worker.run(command_rx).await;
                });
                // Give librespot's own threads a moment to release the audio device.
                runtime.shutdown_timeout(Duration::from_secs(2));
            })
            .expect("unable to start the backend thread");

        Self {
            soloist_output_volume,
            commands: command_tx,
            events: event_rx,
            art,
            downloads,
            activity,
            thread: Some(thread),
            offline: false,
            #[cfg(test)]
            network_statuses: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            playlist_item_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            playlist_item_bulk: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            playlist_sample_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            playlist_add_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            remote_play_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            remote_shuffle_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            transfer_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            queue_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            queued_tracks: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            player_commands: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            album_type_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            home_episode_requests: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            library_cache_stores: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            playlist_row_removals: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            playlist_cache_loads: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            home_cache_stores: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            top_tracks_requests: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Live network activity, for the interface's busy indicator.
    pub fn activity(&self) -> &NetActivity {
        &self.activity
    }

    /// Stops Spotify-bound commands from leaving the process; artwork and
    /// shutdown still work. Used by the demo mode and by headless tests.
    #[cfg_attr(not(any(test, feature = "demo")), allow(dead_code))]
    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    pub fn send(&self, command: Command) {
        #[cfg(test)]
        if let Command::StoreLibraryCache(cache) = &command {
            self.library_cache_stores
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(cache.clone());
        }
        #[cfg(test)]
        if let Command::RemovePlaylistRows { playlist_id, rows } = &command {
            self.playlist_row_removals
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((playlist_id.clone(), rows.clone()));
        }
        #[cfg(test)]
        if let Command::LoadPlaylistCache { id, generation, .. } = &command {
            self.playlist_cache_loads
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((id.clone(), *generation));
        }
        #[cfg(test)]
        if let Command::StoreHomeCache(cache) = &command {
            self.home_cache_stores
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(cache.clone());
        }
        if self.offline && !Self::runs_offline(&command) {
            return;
        }
        let _ = self.commands.send(command);
    }

    /// Whether a command still runs while Spotify requests are off: artwork,
    /// local work like opening a folder, updates and shutdown.
    fn runs_offline(command: &Command) -> bool {
        matches!(
            command,
            Command::Accent { .. }
                | Command::ClearAudioCache
                | Command::OpenFolder(_)
                | Command::Shutdown
                | Command::CheckForUpdates { .. }
                | Command::DownloadUpdate { .. }
                | Command::InstallUpdate { .. }
        )
    }

    /// Construct the native dialog on the UI thread, then await and read it
    /// on the runtime. AppKit requires its window lookup on the main thread.
    pub fn choose_playlist_cover(&self, id: String, request: u64) {
        if self.offline {
            return;
        }
        let selected = rfd::AsyncFileDialog::new()
            .set_title("Choose playlist cover")
            .add_filter("JPEG or PNG image", &["jpg", "jpeg", "png"])
            .pick_file();
        self.send(Command::ChoosePlaylistCover {
            id,
            request,
            selected: Box::pin(selected),
        });
    }

    /// Construct the folder dialog on the UI thread, like the cover's.
    pub fn choose_local_files_folder(&self) {
        if self.offline {
            return;
        }
        let selected = rfd::AsyncFileDialog::new()
            .set_title("Choose the local files folder")
            .pick_folder();
        self.send(Command::ChooseLocalFilesFolder {
            selected: Box::pin(selected),
        });
    }

    pub fn api(&self, request: ApiRequest) {
        #[cfg(test)]
        if matches!(
            request,
            ApiRequest::AlbumQueueTracks { .. }
                | ApiRequest::AddToQueue { .. }
                | ApiRequest::AddManyToQueue { .. }
        ) {
            self.queue_requests.lock().unwrap().push(request.clone());
        }
        #[cfg(test)]
        if matches!(
            request,
            ApiRequest::Remote {
                action: RemoteAction::Play,
                ..
            } | ApiRequest::ShufflePlay { .. }
        ) {
            self.remote_play_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(request.clone());
        }
        #[cfg(test)]
        if matches!(
            request,
            ApiRequest::Remote {
                action: RemoteAction::Shuffle,
                ..
            }
        ) {
            self.remote_shuffle_requests
                .lock()
                .unwrap()
                .push(request.clone());
        }
        #[cfg(test)]
        if matches!(request, ApiRequest::Transfer { .. }) {
            self.transfer_requests.lock().unwrap().push(request.clone());
        }
        #[cfg(test)]
        if matches!(
            request,
            ApiRequest::AddToPlaylist { .. }
                | ApiRequest::CheckPlaylistDuplicates { .. }
                | ApiRequest::PlaylistHolds { .. }
                | ApiRequest::UpdatePlaylist { .. }
        ) {
            self.playlist_add_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(request.clone());
        }
        #[cfg(test)]
        if let ApiRequest::PlaylistItems {
            id,
            offset,
            generation,
            bulk,
        } = &request
        {
            self.playlist_item_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((id.clone(), *offset, *generation));
            self.playlist_item_bulk
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(*bulk);
        }
        #[cfg(test)]
        if let ApiRequest::PlaylistSample {
            id,
            offset,
            generation,
        } = &request
        {
            self.playlist_sample_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((id.clone(), *offset, *generation));
        }
        #[cfg(test)]
        if let ApiRequest::HomeEpisodes { shows, generation } = &request {
            self.home_episode_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((
                    shows.iter().map(|show| show.id.clone()).collect(),
                    *generation,
                ));
        }
        #[cfg(test)]
        if let ApiRequest::TopTracks {
            period,
            offset,
            full,
            generation,
        } = &request
        {
            self.top_tracks_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((*period, *offset, *full, *generation));
        }
        self.send(Command::Api(request));
    }

    #[cfg(test)]
    pub(crate) fn take_playlist_row_removals(
        &self,
    ) -> Vec<(String, Vec<session_reads::RemovedRow>)> {
        std::mem::take(
            &mut *self
                .playlist_row_removals
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub(crate) fn take_playlist_cache_loads(&self) -> Vec<(String, u64)> {
        std::mem::take(
            &mut *self
                .playlist_cache_loads
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub(crate) fn take_library_cache_stores(
        &self,
    ) -> Vec<crate::account_cache::Cache<Vec<Playlist>>> {
        std::mem::take(
            &mut *self
                .library_cache_stores
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub(crate) fn take_home_cache_stores(
        &self,
    ) -> Vec<crate::account_cache::Cache<crate::model::HomeSnapshot>> {
        std::mem::take(
            &mut *self
                .home_cache_stores
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub(crate) fn take_home_episode_requests(&self) -> Vec<(Vec<String>, u64)> {
        std::mem::take(
            &mut *self
                .home_episode_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub(crate) fn take_top_tracks_requests(&self) -> Vec<(TopPeriod, u32, bool, u64)> {
        std::mem::take(
            &mut *self
                .top_tracks_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub fn take_playlist_item_requests(&self) -> Vec<(String, u32, u64)> {
        std::mem::take(
            &mut *self
                .playlist_item_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    /// Whether each playlist page asked for since the last call was a bulk one.
    #[cfg(test)]
    pub fn take_playlist_item_bulk(&self) -> Vec<bool> {
        std::mem::take(
            &mut *self
                .playlist_item_bulk
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub fn take_playlist_sample_requests(&self) -> Vec<(String, u32, u64)> {
        std::mem::take(
            &mut *self
                .playlist_sample_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub fn take_playlist_add_requests(&self) -> Vec<ApiRequest> {
        std::mem::take(
            &mut *self
                .playlist_add_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub fn take_remote_play_requests(&self) -> Vec<ApiRequest> {
        std::mem::take(
            &mut *self
                .remote_play_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    #[cfg(test)]
    pub fn take_transfer_requests(&self) -> Vec<ApiRequest> {
        std::mem::take(&mut *self.transfer_requests.lock().unwrap())
    }

    #[cfg(test)]
    pub fn take_remote_shuffle_requests(&self) -> Vec<ApiRequest> {
        std::mem::take(&mut *self.remote_shuffle_requests.lock().unwrap())
    }

    #[cfg(test)]
    pub(crate) fn take_queue_requests(&self) -> Vec<ApiRequest> {
        std::mem::take(&mut *self.queue_requests.lock().unwrap())
    }

    #[cfg(test)]
    pub(crate) fn take_queued_tracks(&self) -> Vec<String> {
        std::mem::take(&mut *self.queued_tracks.lock().unwrap())
    }

    #[cfg(test)]
    pub(crate) fn take_player_commands(&self) -> Vec<PlayerCommand> {
        std::mem::take(&mut *self.player_commands.lock().unwrap())
    }

    pub fn player(&self, command: PlayerCommand) {
        #[cfg(test)]
        self.player_commands.lock().unwrap().push(command.clone());
        #[cfg(test)]
        if let PlayerCommand::AddToQueue(uri) = &command {
            self.queued_tracks.lock().unwrap().push(uri.clone());
        }
        self.send(Command::Player(command));
    }

    /// Whether the system says the internet can be reached. Without it the
    /// engine waits for it to come back instead of retrying.
    pub fn network_status(&self, reachable: bool) {
        #[cfg(test)]
        self.network_statuses
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(reachable);
        self.send(Command::NetworkStatus(reachable));
    }

    #[cfg(test)]
    pub fn take_network_statuses(&self) -> Vec<bool> {
        std::mem::take(
            &mut *self
                .network_statuses
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    pub(crate) fn album_types(&self, uris: Vec<String>) {
        #[cfg(test)]
        self.album_type_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(uris.clone());
        self.send(Command::AlbumTypes(uris));
    }

    #[cfg(test)]
    pub(crate) fn take_album_type_requests(&self) -> Vec<Vec<String>> {
        std::mem::take(
            &mut *self
                .album_type_requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    pub fn art(&self) -> &ArtLoader {
        &self.art
    }

    pub fn downloads(&self) -> &crate::downloads::Downloads {
        &self.downloads.queue
    }

    pub fn shutdown(&mut self) {
        self.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The worker holds a sender to its own queue, so the queue never closes by
/// itself: a backend dropped without [`Backend::shutdown`] would keep its
/// threads and files for as long as the process runs.
impl Drop for Backend {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.send(Command::Shutdown);
        }
    }
}

struct Worker {
    soloist_output_volume: crate::soloist::OutputVolume,
    /// Given this session as it comes and goes.
    downloads: crate::downloads::Service,
    soloist: Option<crate::soloist::Handle>,
    soloist_generation: u64,
    /// The Soloist key entered this session, kept for later starts in case
    /// the credential store could not save it (#1473). Signing out drops it.
    soloist_session_key: Option<String>,
    dirs: AppDirs,
    credentials: CredentialStore,
    web_tokens: [Option<Arc<WebTokens>>; 2],
    playback_grant: Option<Credentials>,
    /// Credentials retained from a connection attempt while offline before
    /// a durable grant has been stored, so recovery can reconnect when the
    /// network returns.
    pending_playback_grant: Option<Credentials>,
    restore_pending: [bool; 3],
    restoring_proxy: bool,
    waiting_for_proxy: VecDeque<Command>,
    spotify_restore_started: bool,
    proxy_revision: u64,
    authorization_attempt: u64,
    session: watch::Sender<u64>,
    engine_config: EngineConfig,
    /// The resolved proxy handed to the current or in-flight engine connection.
    engine_proxy: Option<reqwest::Url>,
    web_client_id: Option<String>,
    http: Http,
    /// Friends' names and avatars and their playlists' names, kept between
    /// Friend activity polls.
    friend_names: Arc<tokio::sync::Mutex<session_reads::FriendNames>>,
    api: Arc<ApiGateway>,
    made_for_you: Arc<crate::made_for_you::MadeForYou>,
    new_releases: Arc<crate::new_releases::NewReleases>,
    connect: Arc<crate::sonos::Controller>,
    /// Reopening or refreshing the picker reuses an in-flight browse.
    receiver_discovery: Option<tokio::task::JoinHandle<()>>,
    background_session: Arc<tokio::sync::Semaphore>,
    art: ArtLoader,
    events: std::sync::mpsc::Sender<Event>,
    commands: mpsc::UnboundedSender<Command>,
    waker: Waker,
    engine: Option<Arc<Engine>>,
    /// What the engine is heard at, so the engine that replaces it starts
    /// there. `engine_config` alone knows only the level the app launched
    /// with.
    heard: Option<Heard>,
    /// A rootlist fetch asked for before the engine existed, to run once it
    /// does. The rootlist carries invitation edit permissions, which no
    /// other request reports.
    rootlist_pending: bool,
    album_type_lookup: AlbumTypeLookup,
    /// Saved shows waiting for the streaming session to say which are audiobooks.
    audiobook_lookup: BTreeSet<String>,
    /// Library playlists the Web API listed blank, waiting for the streaming
    /// session to read their headers.
    playlist_header_lookup: PlaylistHeaderLookup,
    /// Radios asked for before the streaming session was ready, by seed.
    radio_waiting: BTreeMap<String, u64>,
    prerelease_waiting: Option<(String, u64)>,
    /// True while a playback grant or engine connection is in flight, so a
    /// second attempt does not pile up.
    engine_busy: bool,
    /// Cached audio is being cleared on the disk worker.
    audio_cache_clearing: bool,
    search_tasks: Vec<tokio::task::AbortHandle>,
    /// A user changed engine-affecting settings while the current connection
    /// attempt was in flight. Its result is stale and must not be installed.
    engine_restart_pending: bool,
    signed_in: bool,
    /// The plan, once the Web API has answered.
    premium: Option<bool>,
    cancel_signin: Option<watch::Sender<bool>>,
    authorizing_source: Option<ApiSource>,
    pending_authorization: Option<ApiSource>,
    reconnects: Vec<Instant>,
    /// What the engine was playing when it went down, to load again once
    /// the next one is up.
    resume: Option<PlaybackResume>,
    /// A pickup in flight: the load to repeat and how often it was tried.
    resume_verify: Option<(PlaybackResume, u8)>,
    /// The player of an engine whose session dropped, still playing what it
    /// had fetched, for the next engine to carry on with (#268).
    kept_player: Option<KeptPlayer>,
    /// When stalled playback last reconnected its session without the
    /// song playing again afterwards (#999).
    stall_recoveries: Vec<Instant>,
    /// Every stall reconnect, worked or not, for the hard cap.
    stall_total: Vec<Instant>,
    /// The reconnect under way is a stall recovery, whose pickup decides
    /// whether it counts.
    stall_pickup: bool,
    network_reachable: bool,
    waiting_for_network: bool,
    engine_attempt: u64,
    /// Failed engine connections in a row that the saved grant is retrying.
    engine_retries: usize,
    /// Bumped to drop a scheduled retry that is no longer wanted.
    engine_retry_generation: u64,
    /// The engine connection in flight is a background retry: it does not
    /// announce itself, and its failure keeps the error already shown.
    engine_retry_quiet: bool,
    /// The user asked to set up playback and the saved grant is being tried
    /// first. Only Spotify rejecting it opens the browser.
    authorize_if_rejected: bool,
}

impl Worker {
    /// Initialize account-scoped dispatch state, Home reader and session background budget.
    #[allow(clippy::too_many_arguments)]
    fn new(
        dirs: AppDirs,
        engine_config: EngineConfig,
        web_client_id: Option<String>,
        http: Http,
        art: ArtLoader,
        activity: Arc<NetActivity>,
        events: std::sync::mpsc::Sender<Event>,
        commands: mpsc::UnboundedSender<Command>,
        waker: Waker,
    ) -> Self {
        Self {
            soloist_output_volume: crate::soloist::OutputVolume::default(),
            downloads: crate::downloads::Service::new(|| {}),
            soloist: None,
            soloist_generation: 0,
            soloist_session_key: None,
            #[cfg(not(test))]
            credentials: CredentialStore::new(dirs.clone()),
            #[cfg(test)]
            credentials: CredentialStore::in_memory(dirs.clone()),
            web_tokens: [None, None],
            playback_grant: None,
            pending_playback_grant: None,
            restore_pending: [false; 3],
            restoring_proxy: false,
            waiting_for_proxy: VecDeque::new(),
            spotify_restore_started: false,
            proxy_revision: 0,
            authorization_attempt: 0,
            session: watch::channel(0).0,
            dirs,
            engine_config,
            engine_proxy: None,
            web_client_id,
            api: Arc::new(ApiGateway::new(http.clone(), activity)),
            made_for_you: Arc::new(crate::made_for_you::MadeForYou::new(http.clone())),
            new_releases: Arc::new(crate::new_releases::NewReleases::new(http.clone())),
            connect: Arc::default(),
            receiver_discovery: None,
            background_session: Arc::new(tokio::sync::Semaphore::new(4)),
            http,
            friend_names: Arc::default(),
            art,
            events,
            commands,
            waker,
            engine: None,
            heard: None,
            rootlist_pending: false,
            album_type_lookup: AlbumTypeLookup::default(),
            audiobook_lookup: BTreeSet::new(),
            playlist_header_lookup: PlaylistHeaderLookup::default(),
            radio_waiting: BTreeMap::new(),
            prerelease_waiting: None,
            engine_busy: false,
            audio_cache_clearing: false,
            search_tasks: Vec::new(),
            engine_restart_pending: false,
            signed_in: false,
            premium: None,
            cancel_signin: None,
            authorizing_source: None,
            pending_authorization: None,
            reconnects: Vec::new(),
            resume: None,
            resume_verify: None,
            kept_player: None,
            stall_recoveries: Vec::new(),
            stall_total: Vec::new(),
            stall_pickup: false,
            network_reachable: true,
            waiting_for_network: false,
            engine_attempt: 0,
            engine_retries: 0,
            engine_retry_generation: 0,
            engine_retry_quiet: false,
            authorize_if_rejected: false,
        }
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
        self.waker.wake();
    }

    async fn run(&mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        let account_caches = cache_queue::CacheQueue::spawn();
        let (cache_writes, cache_write_receiver) = mpsc::channel(1);
        let cache_writer = tokio::spawn(store_playlist_caches(
            cache_write_receiver,
            self.events.clone(),
            self.waker.clone(),
        ));
        while let Some(command) = commands.recv().await {
            self.share_session();
            if self.restoring_proxy
                && !matches!(
                    &command,
                    Command::ProxyRestored { .. }
                        | Command::ApplyProxy { .. }
                        | Command::SignIn { .. }
                        | Command::SignOut
                        | Command::CancelSignIn
                        | Command::Shutdown
                )
            {
                self.waiting_for_proxy.push_back(command);
                continue;
            }
            match command {
                Command::Soloist {
                    enabled,
                    key,
                    prefs,
                } => {
                    if enabled
                        && key.is_none()
                        && self.soloist.as_ref().is_some_and(|soloist| {
                            soloist.is_running()
                                && self
                                    .api
                                    .account()
                                    .as_ref()
                                    .is_some_and(|account| account.as_str() == soloist.account)
                        })
                    {
                        continue;
                    }
                    self.stop_soloist().await;
                    if !enabled {
                        self.emit(Event::Soloist(crate::soloist::Update::Status(
                            crate::soloist::Status::Off,
                        )));
                    }
                    // A rate-limited sign-in can still be unverified here.
                    // Saying so beats a button that seems to do nothing (#1137).
                    if enabled && self.api.account().is_none() {
                        self.emit(Event::Soloist(crate::soloist::Update::Status(
                            crate::soloist::Status::Failed(crate::soloist::Failure::NotSignedIn),
                        )));
                    }
                    if let Some(value) = &key {
                        self.soloist_session_key = Some(value.trim().to_owned());
                    }
                    if enabled && let Some(account) = self.api.account() {
                        let commands = self.commands.clone();
                        let generation = self.soloist_generation;
                        let notify = Arc::new(move |update| {
                            let _ = commands.send(Command::SoloistUpdate { generation, update });
                        });
                        self.soloist =
                            Some(crate::soloist::Handle::start(crate::soloist::Config {
                                dirs: self.dirs.clone(),
                                account: account.as_str().to_owned(),
                                key,
                                session_key: self.soloist_session_key.clone(),
                                lease: self.credentials.lease(CredentialSlot::Soloist),
                                http: self.http.clone(),
                                notify,
                                audio_config: self.engine_config.clone(),
                                output_volume: self.soloist_output_volume.clone(),
                                prefs,
                            }));
                    }
                }
                Command::SoloistDevice(device) => {
                    if let Some(soloist) = &self.soloist {
                        soloist.client.bind(device);
                    }
                }
                Command::SoloistUpdate { generation, update } => {
                    if generation == self.soloist_generation {
                        self.emit(Event::Soloist(update));
                    }
                }
                Command::ListOutputDevices => {
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    // Listing asks the sound system about every device,
                    // which can take a moment; nothing is opened.
                    tokio::task::spawn_blocking(move || {
                        let devices =
                            fastframe_audio::output_devices().map_err(|error| error.to_string());
                        let _ = events.send(Event::OutputDevices(devices));
                        waker.wake();
                    });
                }
                Command::Autostart(request) => {
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    tokio::task::spawn_blocking(move || {
                        let autostart = autostart();
                        let result = match request {
                            AutostartRequest::Read => Ok(autostart.state()),
                            AutostartRequest::Set(start) => {
                                autostart.set(start).map_err(|error| error.to_string())
                            }
                        };
                        let _ = events.send(Event::Autostart { request, result });
                        waker.wake();
                    });
                }
                Command::OpenThemesFolder => {
                    let directory = self.dirs.config.join("themes");
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    tokio::task::spawn_blocking(move || {
                        if let Err(error) = std::fs::create_dir_all(&directory)
                            .and_then(|()| crate::opener::open(&directory))
                        {
                            let _ = events.send(Event::Error(format!(
                                "Couldn't open the themes folder: {error}"
                            )));
                            waker.wake();
                        }
                    });
                }
                Command::OpenFolder(folder) => {
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    tokio::task::spawn_blocking(move || {
                        if let Err(error) = std::fs::create_dir_all(&folder)
                            .and_then(|()| crate::opener::open(&folder))
                        {
                            let _ = events.send(Event::FolderNotOpened {
                                folder,
                                error: error.to_string(),
                            });
                            waker.wake();
                        }
                    });
                }
                Command::ProxyRestored { lease, result } => self.on_proxy_restored(lease, result),
                Command::CredentialsRestored {
                    slot,
                    lease,
                    result,
                } => self.on_credentials_restored(slot, lease, result),
                Command::CheckPlaylistCover {
                    id,
                    request,
                    cover,
                    images,
                } => {
                    let art = self.art.clone();
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    let mut session = self.session.subscribe();
                    tokio::spawn(async move {
                        let result = tokio::select! {
                            _ = session.changed() => return,
                            result = async {
                                let url = crate::api::models::pick_image(&images, u32::MAX)
                                    .ok_or_else(|| "No playlist artwork yet.".to_string())?;
                                let bytes = art.fetch(url).await?;
                                tokio::task::spawn_blocking(move || cover.matches_remote(&bytes))
                                    .await.map_err(|_| "Couldn't check playlist artwork.".to_string())?
                            } => result,
                        };
                        let _ = events.send(Event::PlaylistCoverChecked {
                            id,
                            request,
                            images,
                            result,
                        });
                        waker.wake();
                    });
                }
                Command::ChooseLocalFilesFolder { selected } => {
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    tokio::spawn(async move {
                        let folder = selected.await.map(|folder| folder.path().to_path_buf());
                        let _ = events.send(Event::LocalFilesFolderChosen(folder));
                        waker.wake();
                    });
                }
                Command::ScanLocalFiles(folders) => {
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    tokio::spawn(async move {
                        let scanned = folders.clone();
                        let Ok(uris) =
                            tokio::task::spawn_blocking(move || local_files(&scanned)).await
                        else {
                            return;
                        };
                        let _ = events.send(Event::LocalFiles {
                            folders,
                            uris: Arc::new(uris),
                        });
                        waker.wake();
                    });
                }
                Command::ChoosePlaylistCover {
                    id,
                    request,
                    selected,
                } => {
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    tokio::spawn(async move {
                        let selected = selected.await;
                        let result = match selected {
                            None => Ok(None),
                            Some(file) => tokio::task::spawn_blocking(move || {
                                crate::playlist_cover::read(file.path()).map(Some)
                            })
                            .await
                            .unwrap_or_else(|_| {
                                Err("Couldn't prepare that image. Try another file.".into())
                            }),
                        };
                        let _ = events.send(Event::PlaylistCoverChosen {
                            id,
                            request,
                            result,
                        });
                        waker.wake();
                    });
                }
                Command::Shutdown => {
                    self.downloads.queue.flush().await;
                    break;
                }
                Command::SignIn {
                    request,
                    config,
                    client_id,
                } => self.change_proxy(request, config, Some(client_id)),
                Command::CancelSignIn => {
                    self.authorization_attempt += 1;
                    if let Some(cancel) = self.cancel_signin.take() {
                        self.credentials.invalidate(
                            self.authorizing_source
                                .map_or(CredentialSlot::Playback, web_slot),
                        );
                        let _ = cancel.send(true);
                    }
                    if let Some(source) = self.authorizing_source.take()
                        && matches!(self.api.state(source), SessionState::Authorizing)
                    {
                        self.api.clear(source);
                    }
                    self.pending_authorization = None;
                }
                Command::SignOut => {
                    self.stop_soloist().await;
                    self.sign_out();
                    if crate::soloist::forget(&self.dirs).await.is_err() {
                        self.emit(Event::Error("Could not remove Soloist pairing data. Check the application state directory's permissions.".into()));
                    }
                    // The account caches go in command order, so nothing a
                    // sign-in after this stores goes with them. The snapshots
                    // go behind their queued writes, before the next command.
                    // The playlist pages queue behind a page still being
                    // written and ahead of the next account's.
                    let snapshots = self.dirs.account_snapshot_dirs();
                    account_caches.push(async move {
                        for dir in snapshots {
                            log_cache_removal(&dir, tokio::fs::remove_dir_all(&dir).await);
                        }
                    });
                    account_caches.drain().await;
                    let purge = PlaylistCacheJob::Purge(self.dirs.playlist_cache_dir());
                    if cache_writes.send(purge).await.is_err() {
                        log::warn!("unable to remove the playlist caches: writer unavailable");
                    }
                }
                Command::AuthorizePlayback => self.authorize_playback(),
                Command::RestartEngine(mut config) => {
                    // Audio settings must not revert a proxy change whose UI
                    // acknowledgement was still in flight when this was clicked.
                    config.proxy = self.engine_config.proxy.clone();
                    self.engine_config = config;
                    self.replace_engine();
                }
                Command::ClearAudioCache => self.start_audio_cache_clear(),
                Command::AudioCacheClearFinished(result) => {
                    self.audio_cache_clearing = false;
                    self.emit(Event::AudioCacheCleared(result));
                    // A connection asked for during the clear waited for it.
                    self.resume_engine();
                }
                Command::ApplyProxy { request, config } => self.change_proxy(request, config, None),
                Command::Player(command) => {
                    if matches!(&command, PlayerCommand::Load(_)) {
                        self.resume = None;
                    }
                    match &self.engine {
                        // Until the new session picks the song up, it has
                        // nothing to pause: the player does it (#268).
                        Some(engine)
                            if command == PlayerCommand::Toggle
                                && engine.carrying()
                                && engine.keep_player().toggle() => {}
                        Some(engine) => {
                            if let Err(error) = engine.command(command) {
                                self.emit(Event::Error(format!("Playback error: {error}")));
                            }
                        }
                        // While the session reconnects, the song it left
                        // pauses and plays on its own player (#268).
                        None if command == PlayerCommand::Toggle
                            && self.kept_player.as_ref().is_some_and(KeptPlayer::toggle) => {}
                        None => {
                            if matches!(&command, PlayerCommand::Load(_)) {
                                // Something else chosen: the old song stops.
                                self.stop_kept_player();
                            }
                            self.emit(Event::Error(
                                "Local playback isn't set up on this computer yet".into(),
                            ))
                        }
                    }
                }
                Command::Api(ApiRequest::Search { query, serial }) => self.search(query, serial),
                // A newer search cancels a page still loading for the old one.
                Command::Api(request @ ApiRequest::SearchMore { .. }) => {
                    let task = self.dispatch(request);
                    self.search_tasks.push(task);
                }
                Command::Api(request) => {
                    if let ApiRequest::PlaybackState { seq } = &request {
                        self.connect.poll_sent(*seq, self.cluster_playing());
                    }
                    self.dispatch(request);
                }
                Command::ApiFinished {
                    generation,
                    home_account,
                    response,
                    expired,
                    shared_lease,
                    personal_lease,
                } => {
                    if generation != *self.session.borrow() {
                        continue;
                    }
                    // Home can finish after a browser reauthorization without
                    // an explicit sign-out. Bind successful cards to both the
                    // account and the grants that existed at dispatch.
                    if let ApiResponse::MadeForYou { generation, .. } = response.as_ref() {
                        if home_account.is_none() || home_account != self.api.account() {
                            continue;
                        }
                        if !shared_lease.current() || !personal_lease.current() {
                            // The same account renewed a grant. Retry under its
                            // current leases so this shelf does not stay loading.
                            self.dispatch(ApiRequest::MadeForYou {
                                generation: *generation,
                                force: false,
                            });
                            continue;
                        }
                    }
                    if expired.iter().any(|source| {
                        if *source == ApiSource::Shared {
                            !shared_lease.current()
                        } else {
                            !personal_lease.current()
                        }
                    }) {
                        continue;
                    }
                    for source in expired {
                        self.forget_web_grant(source);
                        self.emit(match source {
                            ApiSource::Personal => Event::WebApp { client_id: None },
                            ApiSource::Shared => Event::SharedGrant(false),
                        });
                        // Either grant carries the session alone when the
                        // other is gone; only losing the last one signs out.
                        let other_ready = match source {
                            ApiSource::Shared => self.api.personal_ready(),
                            ApiSource::Personal => matches!(
                                self.api.state(ApiSource::Shared),
                                SessionState::Ready { .. }
                            ),
                        };
                        if !other_ready {
                            self.signed_in = false;
                            self.emit(Event::Auth(AuthStatus::Refused(match source {
                                ApiSource::Shared => SignInProblem::SharedRetired,
                                ApiSource::Personal => SignInProblem::Expired,
                            })));
                        }
                    }
                    if let ApiResponse::Me(Ok(user)) = response.as_ref()
                        && self.signed_in
                        && self.api.account().as_ref().map(|account| account.as_str())
                            == Some(user.id.as_str())
                    {
                        self.on_account_checked(
                            user.product.as_deref().map(|product| product == "premium"),
                        );
                    }
                    match response.as_ref() {
                        ApiResponse::Devices(Ok(devices)) => self.connect.observe_devices(devices),
                        ApiResponse::PlaybackState {
                            seq,
                            result: Ok(state),
                        } => {
                            self.connect.observe_playing(
                                *seq,
                                state.as_ref().and_then(|state| state.device.as_ref()),
                                self.cluster_playing(),
                            );
                        }
                        ApiResponse::PlaybackState {
                            seq,
                            result: Err(_),
                        } => self.connect.poll_failed(*seq),
                        _ => {}
                    }
                    if let ApiResponse::MadeForYou {
                        result, top_mixes, ..
                    } = response.as_ref()
                    {
                        for playlists in [result, top_mixes].into_iter().flatten() {
                            self.api.observe_playlists(playlists);
                        }
                    }
                    self.emit(Event::Api(response));
                }
                Command::Accent { url } => self.accent(url),
                Command::WebSignedIn {
                    source,
                    token,
                    lease,
                    attempt,
                } => {
                    if lease.current()
                        && self.authorizing_source == Some(source)
                        && self.authorization_attempt == attempt
                    {
                        self.on_web_signed_in(source, *token);
                    } else if self.authorization_attempt == attempt {
                        self.finish_authorization(source);
                    }
                }
                Command::WebVerified {
                    source,
                    token,
                    user,
                    lease,
                    attempt,
                } => {
                    if lease.current() {
                        self.on_web_verified(source, *token, *user);
                    } else if self.authorization_attempt == attempt {
                        self.finish_authorization(source);
                    }
                }
                Command::WebVerificationFailed {
                    source,
                    lease,
                    attempt,
                    error,
                } => {
                    if lease.current() {
                        self.on_web_verification_failed(source, error);
                    }
                    if self.authorization_attempt == attempt {
                        self.finish_authorization(source);
                    }
                }
                Command::PlaybackAuthorized {
                    access_token,
                    lease,
                    attempt,
                } => {
                    if lease.current() {
                        self.on_playback_authorized(access_token);
                    } else {
                        self.finish_playback_authorization(attempt);
                    }
                }
                Command::EngineConnected {
                    session_generation,
                    engine,
                    error,
                    lease,
                    attempt,
                } => {
                    if lease.current() && self.signed_in {
                        self.on_engine_connected(session_generation, *engine, error, attempt);
                    } else if let Some(engine) = *engine {
                        engine.shutdown();
                    }
                }
                Command::NetworkStatus(reachable) => {
                    self.network_reachable = reachable;
                    self.emit(Event::NetworkStatus(reachable));
                    if !reachable {
                        self.waiting_for_network = true;
                    } else if self.engine.is_some() {
                        self.waiting_for_network = false;
                    } else if self.waiting_for_network && !self.engine_busy {
                        self.waiting_for_network = false;
                        self.resume_engine();
                    }
                }
                Command::SignInEnded { source, attempt } => {
                    if self.authorizing_source == Some(source)
                        && self.authorization_attempt == attempt
                    {
                        self.cancel_signin = None;
                        self.authorizing_source = None;
                        if matches!(self.api.state(source), SessionState::Authorizing) {
                            self.api.clear(source);
                        }
                        if let Some(pending) = self.pending_authorization.take() {
                            self.sign_in_source(pending);
                        } else if self.signed_in
                            && self.api.state(ApiSource::Personal) == SessionState::Unavailable
                            && self.api.state(ApiSource::Shared) == SessionState::Unavailable
                        {
                            // Choosing another app in Settings let go of the
                            // only grant, and its sign-in never finished:
                            // nothing is left to answer the app.
                            self.signed_in = false;
                            self.emit(Event::Auth(AuthStatus::SignedOut));
                        }
                    }
                }
                Command::PlaybackAuthEnded { attempt } => {
                    self.finish_playback_authorization(attempt)
                }
                Command::Reconnect => self.reconnect_engine(),
                Command::PlaybackStalled => self.on_playback_stalled(),
                Command::StalledSessionCheck { attempt } => self.check_stalled_session(attempt),
                Command::RetryEngine { generation } => self.retry_engine(generation),
                Command::DiscoverReceivers => self.discover_receivers(),
                Command::ActivateReceiver(receiver) => self.activate_receiver(*receiver),
                Command::CheckForUpdates { manual, source } => {
                    self.check_for_updates(manual, source)
                }
                Command::DownloadUpdate { release, source } => {
                    let proxy = self.engine_config.proxy.clone();
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    tokio::task::spawn_blocking(move || {
                        let result = crate::updates::updater(&proxy).and_then(|updater| {
                            let updater = updater.with_source(source);
                            let result = updater.download(&release, |received, total| {
                                let _ = events.send(Event::UpdateProgress { received, total });
                                waker.wake();
                            });
                            // A release that doesn't sign this copy's download
                            // is out all the same: say how to get it instead.
                            if let Err(error) = &result
                                && let Some(reason) =
                                    error.downcast_ref::<crate::updates::Unsupported>()
                            {
                                let notice =
                                    crate::updates::notice(&updater, reason, &release.version);
                                let _ = events.send(Event::UpdateSupport(Err(notice)));
                            }
                            result
                        });
                        let result = result.map(Box::new).map_err(|error| format!("{error:#}"));
                        let _ = events.send(Event::UpdateDownloaded(result));
                        waker.wake();
                    });
                }
                Command::InstallUpdate {
                    prepared,
                    arguments,
                } => {
                    let proxy = self.engine_config.proxy.clone();
                    let events = self.events.clone();
                    let waker = self.waker.clone();
                    tokio::task::spawn_blocking(move || {
                        let result = crate::updates::updater(&proxy)
                            .and_then(|updater| updater.handoff(*prepared, arguments))
                            .map_err(|error| format!("{error:#}"));
                        let _ = events.send(Event::UpdateInstalling(result));
                        waker.wake();
                    });
                }
                Command::Lyrics(request) => self.fetch_lyrics(*request),
                Command::Rootlist => self.fetch_rootlist(),
                Command::RootlistFinished { generation, result } => {
                    self.on_rootlist_finished(generation, result);
                }
                Command::VerifyResume => self.verify_resume(),
                Command::LoadPlaylistCache {
                    id,
                    generation,
                    account,
                } => self.load_playlist_cache(id, generation, account),
                Command::StorePlaylistCache {
                    id,
                    generation,
                    snapshot,
                    rows,
                    total,
                    next_offset,
                } => {
                    if let Some(account) = self.api.account() {
                        let account_id = account.as_str().to_string();
                        let path = self.dirs.playlist_cache_file(&account_id, &id);
                        if let Err(error) =
                            cache_writes.try_send(PlaylistCacheJob::Write(PlaylistCacheWrite {
                                path,
                                account_id,
                                id,
                                generation,
                                snapshot,
                                rows,
                                total,
                                next_offset,
                            }))
                            && let Some(write) = error.into_inner().into_write()
                        {
                            log::warn!(
                                "unable to queue playlist cache {}: writer unavailable",
                                write.path.display()
                            );
                            self.emit(Event::PlaylistCacheStored {
                                account_id: write.account_id,
                                id: write.id,
                                generation: write.generation,
                                snapshot: write.snapshot,
                                success: false,
                            });
                        }
                    } else {
                        self.emit(Event::PlaylistCacheStored {
                            account_id: String::new(),
                            id,
                            generation,
                            snapshot,
                            success: false,
                        });
                    }
                }
                Command::UserNames(ids) => self.fetch_user_names(ids),
                Command::PlayCounts { uri, generation } => self.fetch_play_counts(uri, generation),
                Command::FriendActivity(generation) => self.fetch_friend_activity(generation),
                Command::LoadLikedSongsCache {
                    generation,
                    account,
                } => {
                    if let Some(account_id) = self.cache_account(account) {
                        let path = self.dirs.liked_songs_cache_file(&account_id);
                        let events = self.events.clone();
                        let waker = self.waker.clone();
                        account_caches.push(async move {
                            let cache = crate::liked::read(&path, &account_id).await;
                            let _ = events.send(Event::LikedSongsCache {
                                account_id,
                                generation,
                                cache,
                            });
                            waker.wake();
                        });
                    }
                }
                Command::StoreLikedSongsCache(cache) => {
                    if self
                        .api
                        .account()
                        .is_some_and(|account| account.as_str() == cache.account_id)
                    {
                        let path = self.dirs.liked_songs_cache_file(&cache.account_id);
                        account_caches.push(async move {
                            if let Err(error) = crate::liked::write(&path, &cache).await {
                                log::warn!("unable to store Liked Songs cache: {error}");
                            }
                        });
                    }
                }
                Command::LoadAccountCaches {
                    generation,
                    account,
                } => {
                    if let Some(account_id) = account.or_else(|| {
                        self.api
                            .account()
                            .map(|account| account.as_str().to_string())
                    }) {
                        let library = self.dirs.library_cache_file(&account_id);
                        let home = self.dirs.home_cache_file(&account_id);
                        let events = self.events.clone();
                        let waker = self.waker.clone();
                        account_caches.push(async move {
                            let playlists = crate::account_cache::read(&library, &account_id).await;
                            let home = crate::account_cache::read(&home, &account_id).await;
                            let _ = events.send(Event::AccountCaches {
                                account_id,
                                generation,
                                playlists,
                                home,
                            });
                            waker.wake();
                        });
                    }
                }
                Command::StoreLibraryCache(cache) => {
                    if self
                        .api
                        .account()
                        .is_some_and(|account| account.as_str() == cache.account_id)
                    {
                        let path = self.dirs.library_cache_file(&cache.account_id);
                        account_caches.push(async move {
                            if let Err(error) = crate::account_cache::write(&path, &cache).await {
                                log::warn!("unable to store the playlist list cache: {error}");
                            }
                        });
                    }
                }
                Command::StoreHomeCache(cache) => {
                    if self
                        .api
                        .account()
                        .is_some_and(|account| account.as_str() == cache.account_id)
                    {
                        let path = self.dirs.home_cache_file(&cache.account_id);
                        account_caches.push(async move {
                            if let Err(error) = crate::account_cache::write(&path, &cache).await {
                                log::warn!("unable to store the Home cache: {error}");
                            }
                        });
                    }
                }
                Command::AlbumTypes(uris) => self.fetch_album_types(uris),
                Command::AudiobookShows(uris) => {
                    self.audiobook_lookup.extend(uris);
                    self.start_audiobook_lookup();
                }
                Command::PlaylistHeaders(ids) => {
                    self.playlist_header_lookup.enqueue(ids);
                    self.start_playlist_header_lookup();
                }
                Command::SetPrereleaseSaved {
                    uri,
                    saved,
                    generation,
                } => self.set_prerelease_saved(uri, saved, generation),
                Command::RemovePlaylistRows { playlist_id, rows } => {
                    self.remove_playlist_rows(playlist_id, rows)
                }
                Command::PrereleaseSaved {
                    session_generation,
                    uri,
                    saved,
                    generation,
                    result,
                } => {
                    if self.signed_in && session_generation == *self.session.borrow() {
                        self.emit(Event::PrereleaseSaved {
                            uri,
                            saved,
                            generation,
                            result,
                        });
                    }
                }
                Command::Prerelease { uri, generation } => {
                    self.prerelease_waiting = Some((uri, generation));
                    self.start_prerelease();
                }
                Command::PrereleaseResolved {
                    session_generation,
                    uri,
                    generation,
                    result,
                } => {
                    if self.signed_in && session_generation == *self.session.borrow() {
                        self.emit(Event::Prerelease {
                            uri,
                            generation,
                            result,
                        });
                    }
                }
                Command::Credits(uri) => self.read_credits(uri),
                Command::Radio { seed, generation } => {
                    self.radio_waiting.insert(seed, generation);
                    self.start_radio();
                }
                Command::RadioResolved {
                    session_generation,
                    seed,
                    generation,
                    result,
                } => {
                    if self.signed_in && session_generation == *self.session.borrow() {
                        self.emit(Event::Radio {
                            seed,
                            generation,
                            result,
                        });
                    }
                }
                Command::AudiobookShowsResolved {
                    session_generation,
                    audiobooks,
                } => {
                    if self.signed_in && session_generation == *self.session.borrow() {
                        self.emit(Event::AudiobookShows(audiobooks));
                    }
                }
                Command::PlaylistHeaderResolved {
                    id,
                    session_generation,
                    engine_generation,
                    header,
                } => self.on_playlist_header_resolved(
                    PlaylistHeaderRequest {
                        id,
                        session_generation,
                        engine_generation,
                    },
                    header,
                ),
                Command::AlbumTypeResolved {
                    uris,
                    session_generation,
                    engine_generation,
                    result,
                } => self.on_album_type_resolved(
                    AlbumTypeRequest {
                        uris,
                        session_generation,
                        engine_generation,
                    },
                    result,
                ),
                Command::ConfigurePersonalWebApp(client_id) => {
                    self.configure_personal_web_app(client_id)
                }
            }
        }
        if let Some(engine) = self.engine.take() {
            engine.shutdown();
        }
        self.stop_kept_player();
        self.stop_soloist().await;
        account_caches.finish().await;
        drop(cache_writes);
        let _ = cache_writer.await;
    }
}
