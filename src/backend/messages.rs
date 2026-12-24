//! What the interface and the worker say to each other.

use super::*;

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Clone, Debug, PartialEq)]
pub enum AuthStatus {
    Starting,
    SignedOut,
    WaitingForBrowser {
        url: String,
    },
    Connecting,
    Connected {
        username: String,
    },
    Failed(String),
    /// Spotify turned the sign-in down for a reason the sign-in screen
    /// explains in the listener's language and shows how to fix.
    Refused(SignInProblem),
}

/// Why Spotify turned a sign-in down, for the sign-in screen to explain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInProblem {
    /// What was pasted is not shaped like a Client ID.
    MalformedClientId,
    /// Spotify has never issued the Client ID.
    UnknownClient,
    /// The personal app does not let this account in: it is not the
    /// account that created the app, or that account has no Premium.
    AccountNotAllowed,
    /// Spotify refused the grant from before 0.14.2 that came through the
    /// app Spotifast used to share, and there is no personal app to go on.
    SharedRetired,
    /// Spotify refused the personal app's saved grant.
    Expired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteAction {
    Play,
    Pause,
    Next,
    Previous,
    Seek,
    /// Echo the adjustment's serial so late replies cannot settle a newer one.
    Volume {
        request: u64,
    },
    Shuffle,
    Repeat,
}

/// Which of the two readers of the recently-played endpoint an answer
/// belongs to: the shelf on Home, or the Recents tab in the queue panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecentsFor {
    Home,
    Panel,
}

#[derive(Clone, Debug)]
pub enum ApiRequest {
    Me,
    Devices,
    PlaybackState {
        seq: u64,
    },
    Queue {
        seq: u64,
    },
    RecentlyPlayed {
        /// Request owner. Home and Recents use separate generation counters,
        /// so generation alone cannot route the response.
        who: RecentsFor,
        generation: u64,
        before: Option<String>,
        limit: u32,
    },
    TopTracks {
        period: TopPeriod,
        offset: u32,
        full: bool,
        generation: u64,
    },
    TopArtists {
        generation: u64,
    },
    Recommendations {
        seed_tracks: Vec<String>,
        seed_artists: Vec<String>,
        generation: u64,
    },
    MadeForYou {
        generation: u64,
        force: bool,
    },
    /// The latest releases from the artists the account follows.
    NewReleases {
        generation: u64,
    },
    /// Every song of these releases, for the New releases page.
    NewReleaseTracks {
        albums: Vec<Album>,
        generation: u64,
    },
    /// The songs hidden in Spotify's playlists, over the playback session.
    HiddenSongs {
        generation: u64,
    },
    /// Hide a song in one of Spotify's playlists, or show it again.
    SetHiddenInPlaylist {
        playlist_uri: String,
        track_uri: String,
        hidden: bool,
    },
    MyPlaylists {
        offset: u32,
        generation: u64,
    },
    Playlist {
        id: String,
        generation: u64,
    },
    /// A playlist's cover from the Web API, which composes the mosaic the
    /// session's header lacks.
    PlaylistCover {
        id: String,
        from_library: bool,
    },
    PlaylistItems {
        id: String,
        offset: u32,
        generation: u64,
        /// Part of loading the whole list for a sorted or filtered table:
        /// read a far bigger page over the session when it can, since the
        /// order is not final, nor the matches found, until the last row.
        bulk: bool,
    },
    /// A slice of a playlist read only for who added its songs; the rows
    /// on screen stay untouched.
    PlaylistSample {
        id: String,
        offset: u32,
        generation: u64,
    },
    CreatePlaylist {
        name: String,
        public: bool,
        description: String,
    },
    UploadPlaylistCover {
        id: String,
        request: u64,
        previous_urls: Vec<String>,
        cover: crate::playlist_cover::Cover,
    },
    UpdatePlaylist {
        id: String,
        name: Option<String>,
        description: Option<String>,
        public: Option<bool>,
        collaborative: Option<bool>,
    },
    CheckPlaylistDuplicates {
        playlist_id: String,
        playlist_name: String,
        items: Vec<PlayableItem>,
        position: Option<u32>,
    },
    /// Whether a playlist holds a song, answered by the playback session
    /// alone: paging a long playlist for a check mark is not worth Web API
    /// quota.
    PlaylistHolds {
        id: String,
        uri: String,
    },
    AddToPlaylist {
        playlist_id: String,
        playlist_name: String,
        uris: Vec<String>,
        position: Option<u32>,
    },
    RemoveFromPlaylist {
        playlist_id: String,
        uris: Vec<String>,
        snapshot_id: Option<String>,
    },
    ReorderPlaylist {
        playlist_id: String,
        range_start: u32,
        insert_before: u32,
        snapshot_id: Option<String>,
    },
    FollowPlaylist {
        id: String,
        follow: bool,
    },
    SavedTracks {
        offset: u32,
        generation: u64,
    },
    SavedAlbums {
        offset: u32,
    },
    FollowedArtists {
        after: Option<String>,
    },
    SavedShows {
        offset: u32,
    },
    SavedEpisodes {
        offset: u32,
    },
    SetSaved {
        uris: Vec<String>,
        saved: bool,
    },
    Contains {
        uris: Vec<String>,
    },
    Search {
        query: String,
        serial: u64,
    },
    SearchCatalogue {
        query: String,
        serial: u64,
    },
    SearchPlaylists {
        query: String,
        serial: u64,
    },
    /// The next page of one kind of result (`kind` as the search request's
    /// `type` names it), for a search page filtered to that kind.
    SearchMore {
        query: String,
        kind: String,
        offset: u32,
        serial: u64,
    },
    /// Search for one kind of thing and report the best match, to play it:
    /// how `spotifast play-search` plays a song by its name.
    PlaySearch {
        kind: String,
        query: String,
        serial: u64,
    },
    Artist {
        id: String,
    },
    ArtistTopTracks {
        id: String,
        generation: u64,
    },
    ArtistAlbums {
        id: String,
        groups: String,
        offset: u32,
    },
    RelatedArtists {
        id: String,
    },
    /// Playlists made around an artist, such as Spotify's This Is ones,
    /// found by the artist's name.
    ArtistPlaylists {
        id: String,
        name: String,
    },
    Album {
        id: String,
    },
    AlbumTracks {
        id: String,
        offset: u32,
        generation: u64,
    },
    AlbumQueueTracks {
        id: String,
        offset: u32,
        request: u64,
    },
    Show {
        id: String,
    },
    ShowEpisodes {
        id: String,
        offset: u32,
    },
    /// The newest episodes of a few saved podcasts, for Home. The shows
    /// are read together, as many at once as the client lets requests
    /// run; a rate limit, quota or lost sign-in stops the rest.
    HomeEpisodes {
        shows: Vec<Show>,
        generation: u64,
    },
    Track {
        id: String,
    },
    /// Several tracks in as few reads as Spotify allows.
    Tracks {
        ids: Vec<String>,
    },
    /// One episode, asked for by a link to it: the podcast it belongs to
    /// is the page that opens.
    Episode {
        id: String,
    },
    Remote {
        action: RemoteAction,
        device_id: Option<String>,
        play: Option<PlayRequest>,
        position_ms: u32,
        percent: u8,
        flag: bool,
        repeat: String,
    },
    Transfer {
        device_id: String,
        play: bool,
    },
    /// Shuffle on, then start the context, one after the other: sent as two
    /// independent requests they race, and shuffle sometimes lost.
    ShufflePlay {
        device_id: Option<String>,
        play: PlayRequest,
    },
    AddToQueue {
        uri: String,
        device_id: Option<String>,
        label: String,
    },
    AddManyToQueue {
        request: u64,
        uris: Vec<String>,
        device_id: Option<String>,
    },
}

impl ApiRequest {
    /// Identifies reads that share the background request concurrency limit.
    pub(super) fn background(&self) -> bool {
        matches!(
            self,
            Self::PlaybackState { .. }
                | Self::RecentlyPlayed { .. }
                | Self::TopTracks { .. }
                | Self::TopArtists { .. }
                | Self::Recommendations { .. }
                | Self::MadeForYou { .. }
                | Self::NewReleases { .. }
                | Self::NewReleaseTracks { .. }
                | Self::HiddenSongs { .. }
                | Self::MyPlaylists { .. }
                | Self::PlaylistCover { .. }
                | Self::PlaylistSample { .. }
                | Self::Contains { .. }
        )
    }
}

#[derive(Debug)]
pub enum ApiResponse {
    Me(ApiResult<User>),
    Devices(ApiResult<Vec<Device>>),
    PlaybackState {
        seq: u64,
        result: ApiResult<Option<PlaybackState>>,
    },
    Queue {
        seq: u64,
        result: ApiResult<Queue>,
    },
    RecentlyPlayed {
        who: RecentsFor,
        generation: u64,
        limit: u32,
        result: ApiResult<CursorPage<PlayHistory>>,
    },
    TopTracks {
        period: TopPeriod,
        offset: u32,
        full: bool,
        generation: u64,
        result: ApiResult<Page<Track>>,
    },
    TopArtists {
        generation: u64,
        result: ApiResult<Vec<Artist>>,
    },
    Recommendations {
        generation: u64,
        result: ApiResult<Vec<Track>>,
    },
    MadeForYou {
        generation: u64,
        personalized: bool,
        result: ApiResult<Vec<Playlist>>,
        top_mixes: ApiResult<Vec<Playlist>>,
        /// Every section of the account's Home.
        home: ApiResult<Vec<crate::home_sections::HomeShelf>>,
    },
    NewReleases {
        generation: u64,
        result: ApiResult<Vec<Album>>,
    },
    NewReleaseTracks {
        generation: u64,
        result: ApiResult<Vec<Track>>,
    },
    HiddenSongs {
        generation: u64,
        result: ApiResult<Vec<(String, String)>>,
    },
    HiddenInPlaylistSet {
        playlist_uri: String,
        track_uri: String,
        hidden: bool,
        result: ApiResult<()>,
    },
    MyPlaylists {
        offset: u32,
        generation: u64,
        result: ApiResult<Page<Playlist>>,
    },
    Playlist {
        id: String,
        generation: u64,
        result: ApiResult<Playlist>,
    },
    PlaylistCover {
        id: String,
        result: ApiResult<Vec<crate::api::models::Image>>,
    },
    PlaylistItems {
        id: String,
        offset: u32,
        generation: u64,
        result: ApiResult<Page<PlaylistItem>>,
    },
    PlaylistSample {
        id: String,
        generation: u64,
        result: ApiResult<Page<PlaylistItem>>,
    },
    PlaylistCreated(ApiResult<Playlist>),
    PlaylistCoverUploaded {
        id: String,
        request: u64,
        previous_urls: Vec<String>,
        cover: crate::playlist_cover::Cover,
        result: ApiResult<()>,
    },
    PlaylistUpdated {
        id: String,
        result: ApiResult<()>,
    },
    PlaylistHolds {
        id: String,
        uri: String,
        result: ApiResult<bool>,
    },
    PlaylistDuplicatesChecked {
        playlist_id: String,
        playlist_name: String,
        items: Vec<PlayableItem>,
        position: Option<u32>,
        result: ApiResult<Vec<String>>,
    },
    PlaylistItemsChanged {
        id: String,
        message: String,
        /// Whether the write added songs, so the playlist has some even
        /// while every count read so far is from before.
        added: bool,
        result: ApiResult<Option<String>>,
    },
    PlaylistFollowChanged {
        id: String,
        followed: bool,
        result: ApiResult<()>,
    },
    SavedTracks {
        offset: u32,
        generation: u64,
        account_id: Option<String>,
        result: ApiResult<Page<SavedTrack>>,
    },
    SavedAlbums {
        offset: u32,
        result: ApiResult<Page<SavedAlbum>>,
    },
    FollowedArtists {
        after: Option<String>,
        result: ApiResult<CursorPage<Artist>>,
    },
    SavedShows {
        offset: u32,
        result: ApiResult<Page<SavedShow>>,
    },
    SavedEpisodes {
        offset: u32,
        result: ApiResult<Page<SavedEpisode>>,
    },
    SavedChanged {
        uris: Vec<String>,
        saved: bool,
        result: ApiResult<()>,
    },
    Contains {
        uris: Vec<String>,
        result: ApiResult<Vec<bool>>,
    },
    SearchStarted {
        query: String,
        serial: u64,
        split: bool,
    },
    Search {
        query: String,
        serial: u64,
        result: ApiResult<SearchResults>,
    },
    SearchPlaylists {
        query: String,
        serial: u64,
        result: ApiResult<Page<Playlist>>,
    },
    SearchMore {
        query: String,
        kind: String,
        offset: u32,
        serial: u64,
        result: ApiResult<SearchResults>,
    },
    /// The URI of the best match for a [`ApiRequest::PlaySearch`], or `None`
    /// when nothing matched.
    PlaySearch {
        query: String,
        serial: u64,
        result: ApiResult<Option<String>>,
    },
    Artist {
        id: String,
        result: ApiResult<Artist>,
    },
    ArtistTopTracks {
        id: String,
        generation: u64,
        result: ApiResult<Vec<Track>>,
    },
    ArtistAlbums {
        id: String,
        groups: String,
        offset: u32,
        result: ApiResult<Page<Album>>,
    },
    RelatedArtists {
        id: String,
        result: ApiResult<Vec<Artist>>,
    },
    ArtistPlaylists {
        id: String,
        result: ApiResult<Vec<Playlist>>,
    },
    Album {
        id: String,
        result: ApiResult<Album>,
    },
    AlbumTracks {
        id: String,
        offset: u32,
        generation: u64,
        result: ApiResult<Page<Track>>,
    },
    AlbumQueueTracks {
        offset: u32,
        request: u64,
        result: ApiResult<Page<Track>>,
    },
    Show {
        id: String,
        result: ApiResult<Show>,
    },
    ShowEpisodes {
        id: String,
        offset: u32,
        result: ApiResult<Page<Episode>>,
    },
    /// Each show with its newest episodes, in the order asked for.
    HomeEpisodes {
        generation: u64,
        result: ApiResult<Vec<(Show, Vec<Episode>)>>,
    },
    Track {
        id: String,
        result: ApiResult<Track>,
    },
    /// The answer to [`ApiRequest::Tracks`], one for each id.
    Tracks(Vec<(String, ApiResult<Track>)>),
    Episode {
        id: String,
        result: ApiResult<Episode>,
    },
    Remote {
        action: RemoteAction,
        result: ApiResult<()>,
    },
    Transferred {
        device_id: String,
        result: ApiResult<()>,
    },
    QueueAdded {
        label: String,
        result: ApiResult<()>,
    },
    QueueBatchAdded {
        request: u64,
        added: usize,
        result: ApiResult<()>,
    },
}

pub enum PlaylistCacheRows {
    Replace(Vec<PlaylistItem>),
    Append {
        previous_rows: usize,
        previous_offset: u32,
        items: Vec<PlaylistItem>,
    },
}

/// Work for the playlist cache writer, done in the order it was queued.
pub(super) enum PlaylistCacheJob {
    Write(PlaylistCacheWrite),
    /// Remove every account's cached playlist pages, after the writes
    /// before it and before the ones after it.
    Purge(std::path::PathBuf),
}

impl PlaylistCacheJob {
    pub(super) fn into_write(self) -> Option<PlaylistCacheWrite> {
        match self {
            Self::Write(write) => Some(write),
            Self::Purge(_) => None,
        }
    }
}

pub(super) struct PlaylistCacheWrite {
    pub(super) path: std::path::PathBuf,
    pub(super) account_id: String,
    pub(super) id: String,
    pub(super) generation: u64,
    pub(super) snapshot: String,
    pub(super) rows: PlaylistCacheRows,
    pub(super) total: u32,
    pub(super) next_offset: Option<u32>,
}

/// What the app asks of its login registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutostartRequest {
    /// Read what the system has registered.
    Read,
    /// Register this way, or remove the registration with `None`.
    Set(Option<fastframe_autostart::Start>),
}

/// Spotifast's registration to start at login. The hidden start passes
/// `--start-hidden`, which the command line takes.
pub fn autostart() -> fastframe_autostart::Autostart {
    fastframe_autostart::Autostart::new("spotifast", "Spotifast")
}

pub enum Command {
    Soloist {
        enabled: bool,
        key: Option<String>,
        prefs: crate::soloist::quality::Prefs,
    },
    SoloistDevice(Option<crate::api::models::Device>),
    SoloistUpdate {
        generation: u64,
        update: crate::soloist::Update,
    },
    OpenThemesFolder,
    /// Create a folder if needed and open it in the file manager, off the UI
    /// thread: on Linux the launcher can wait until the file manager quits.
    OpenFolder(std::path::PathBuf),
    /// Read or change the login registration, off the UI thread: it reads
    /// and writes a file, the registry or D-Bus, and the Flatpak portal may
    /// ask the person first.
    Autostart(AutostartRequest),
    /// Read the names of this computer's audio outputs, off the UI thread.
    ListOutputDevices,
    ProxyRestored {
        lease: CredentialLease,
        result: Result<crate::credentials::Loaded, crate::credentials::Error>,
    },
    CredentialsRestored {
        slot: CredentialSlot,
        lease: CredentialLease,
        result: Result<crate::credentials::Loaded, crate::credentials::Error>,
    },
    CheckPlaylistCover {
        id: String,
        request: u64,
        cover: crate::playlist_cover::Cover,
        images: Vec<crate::api::models::Image>,
    },
    ChoosePlaylistCover {
        id: String,
        request: u64,
        selected:
            std::pin::Pin<Box<dyn std::future::Future<Output = Option<rfd::FileHandle>> + Send>>,
    },
    ChooseLocalFilesFolder {
        selected:
            std::pin::Pin<Box<dyn std::future::Future<Output = Option<rfd::FileHandle>> + Send>>,
    },
    /// Find the songs in the local files folder, off the UI thread, as the
    /// player does when it starts.
    ScanLocalFiles(Vec<std::path::PathBuf>),
    /// Start (or restart) the Web API sign-in in the browser.
    SignIn {
        request: u64,
        config: ProxyConfig,
        /// The listener's own app, from the sign-in screen.
        client_id: Option<String>,
    },
    CancelSignIn,
    SignOut,
    /// Authorize local playback on this computer (a separate browser grant).
    AuthorizePlayback,
    /// Reload the engine config (audio settings changed).
    RestartEngine(EngineConfig),
    /// Remove cached audio on the disk worker, keeping the active cache's accounting.
    ClearAudioCache,
    /// The disk worker finished clearing cached audio.
    AudioCacheClearFinished(Result<crate::storage::AudioCleared, crate::storage::ClearAudioError>),
    /// Rebuild the HTTP client. Restart local playback only when its HTTP
    /// proxy changed; Off, System, and SOCKS5 share a direct engine connection.
    ApplyProxy {
        request: u64,
        config: ProxyConfig,
    },
    Player(PlayerCommand),
    Api(ApiRequest),
    ApiFinished {
        generation: u64,
        home_account: Option<AccountId>,
        response: Box<ApiResponse>,
        expired: Vec<ApiSource>,
        shared_lease: CredentialLease,
        personal_lease: CredentialLease,
    },
    Accent {
        url: String,
    },
    Shutdown,
    /// Internal: the Web API browser flow produced a grant.
    WebSignedIn {
        source: ApiSource,
        token: Box<crate::auth::StoredToken>,
        lease: CredentialLease,
        attempt: u64,
    },
    WebVerified {
        source: ApiSource,
        token: Box<crate::auth::StoredToken>,
        user: Box<User>,
        lease: CredentialLease,
        attempt: u64,
    },
    WebVerificationFailed {
        source: ApiSource,
        lease: CredentialLease,
        attempt: u64,
        error: ApiError,
    },
    /// Internal: a Web API browser flow or verification ended (success or not).
    SignInEnded {
        source: ApiSource,
        attempt: u64,
    },
    /// Internal: the playback browser flow ended without a credential.
    PlaybackAuthEnded {
        attempt: u64,
    },
    /// Internal: the playback grant produced a streaming access token.
    PlaybackAuthorized {
        access_token: String,
        lease: CredentialLease,
        attempt: u64,
    },
    /// Internal: an engine connection attempt finished.
    EngineConnected {
        session_generation: u64,
        engine: Box<Option<Engine>>,
        error: Option<String>,
        lease: CredentialLease,
        attempt: u64,
    },
    /// OS reports network reachability changed.
    NetworkStatus(bool),
    /// Internal: librespot's session ended on its own.
    Reconnect,
    /// Internal: the local player went quiet while it played or loaded.
    PlaybackStalled,
    /// Internal: the session ended for stalled playback has had time to
    /// notice; replace engine `attempt` if it is still here.
    StalledSessionCheck {
        attempt: u64,
    },
    /// Internal: the backoff after a failed engine connection has passed.
    RetryEngine {
        generation: u64,
    },
    /// Look for Spotify Connect receivers on the local network.
    DiscoverReceivers,
    /// Send the account to a receiver so it joins Spotify Connect.
    ActivateReceiver(Box<crate::zeroconf::Receiver>),
    /// Ask GitHub whether a newer release exists. Manual checks report every
    /// outcome; the daily check only announces a new release.
    CheckForUpdates {
        manual: bool,
        source: crate::updates::Source,
    },
    DownloadUpdate {
        release: crate::updates::Release,
        source: crate::updates::Source,
    },
    InstallUpdate {
        prepared: Box<crate::updates::Prepared>,
        arguments: Vec<String>,
    },
    /// The words of a track, from LRCLIB.
    Lyrics(Box<LyricsRequest>),
    /// The account's playlist tree, folders and all, from the session.
    Rootlist,
    /// Internal: a rootlist read completed for this signed-in session.
    RootlistFinished {
        generation: u64,
        result: Result<crate::player::Rootlist, String>,
    },
    /// Check that a reconnect's pickup really started, and try again if not.
    VerifyResume,
    /// Add, replace, or remove the optional personal Web API application.
    ConfigurePersonalWebApp(Option<String>),
    /// Read a playlist's cached items from disk.
    LoadPlaylistCache {
        id: String,
        generation: u64,
        /// The same for a playlist, as in `LoadLikedSongsCache`.
        account: Option<String>,
    },
    /// Remember a playlist prefix on disk under its snapshot.
    StorePlaylistCache {
        id: String,
        generation: u64,
        snapshot: String,
        rows: PlaylistCacheRows,
        total: u32,
        next_offset: Option<u32>,
    },
    /// Resolve user ids to display names through the streaming session.
    UserNames(Vec<String>),
    /// Read Spotify's play counts for an album's songs or an artist's
    /// popular songs, by the album's or the artist's URI.
    PlayCounts {
        uri: String,
        generation: u64,
    },
    /// Read what friends are listening to through the streaming session,
    /// for the app's request generation.
    FriendActivity(u64),
    LoadLikedSongsCache {
        generation: u64,
        /// The last confirmed account, to read its songs before Spotify has
        /// confirmed it again.
        account: Option<String>,
    },
    StoreLikedSongsCache(crate::liked::Cache),
    /// Read an account's last playlist list and Home shelves: the verified
    /// account's, or before Spotify answers, the one last confirmed here.
    LoadAccountCaches {
        generation: u64,
        account: Option<String>,
    },
    StoreLibraryCache(crate::account_cache::Cache<Vec<Playlist>>),
    StoreHomeCache(crate::account_cache::Cache<crate::model::HomeSnapshot>),
    /// Resolve the precise type of Web API singles through the streaming session.
    AlbumTypes(Vec<String>),
    /// Ask the streaming session which saved shows are audiobooks.
    AudiobookShows(Vec<String>),
    /// Read the headers of library playlists the Web API listed blank
    /// through the streaming session.
    PlaylistHeaders(Vec<String>),
    /// Who made the song at this URI, over the streaming session.
    Credits(String),
    /// Resolve Spotify's radio seeded by `seed` through the streaming session.
    Radio {
        seed: String,
        generation: u64,
    },
    SetPrereleaseSaved {
        uri: String,
        saved: bool,
        generation: u64,
    },
    /// Remove exactly these rows of a playlist through the streaming
    /// session, leaving the song's other copies (#937). Answers as
    /// `ApiResponse::PlaylistItemsChanged`.
    RemovePlaylistRows {
        playlist_id: String,
        rows: Vec<session_reads::RemovedRow>,
    },
    PrereleaseSaved {
        session_generation: u64,
        uri: String,
        saved: bool,
        generation: u64,
        result: Result<(), String>,
    },
    /// Resolve a countdown page once local playback is ready.
    Prerelease {
        uri: String,
        generation: u64,
    },
    PrereleaseResolved {
        session_generation: u64,
        uri: String,
        generation: u64,
        result: Result<Box<crate::prerelease::Prerelease>, String>,
    },
    /// Internal: a radio finished resolving for the session it started in.
    RadioResolved {
        session_generation: u64,
        seed: String,
        generation: u64,
        result: Result<Vec<crate::api::models::Track>, String>,
    },
    /// Internal: an audiobook lookup finished for the session it started in.
    AudiobookShowsResolved {
        session_generation: u64,
        audiobooks: Vec<String>,
    },
    /// Internal: one playlist header read finished for the session and
    /// engine it started on. `None` when the session could not read it.
    PlaylistHeaderResolved {
        id: String,
        session_generation: u64,
        engine_generation: u64,
        header: Option<crate::api::models::Playlist>,
    },
    /// Internal: one batch of precise album type lookups finished.
    AlbumTypeResolved {
        uris: Vec<String>,
        session_generation: u64,
        engine_generation: u64,
        result: Result<HashMap<String, bool>, String>,
    },
}

pub struct LyricsRequest {
    /// The track the answer is for, so a stale one is ignored.
    pub uri: String,
    pub query: crate::lyrics::Query,
    /// The local file a `spotify:local:` track plays from, whose own
    /// lyrics come before LRCLIB's.
    pub local_file: Option<std::path::PathBuf>,
}

pub enum Event {
    Soloist(crate::soloist::Update),
    AudioCacheCleared(Result<crate::storage::AudioCleared, crate::storage::ClearAudioError>),
    /// The folder picked in the local files dialog; `None` when cancelled.
    LocalFilesFolderChosen(Option<std::path::PathBuf>),
    /// The songs in `folder`, by the `spotify:local:` URIs they play for.
    LocalFiles {
        folders: Vec<std::path::PathBuf>,
        uris: Arc<crate::app::LocalFiles>,
    },
    ProxyRestored {
        config: ProxyConfig,
        password: Option<crate::credentials::ProxyPassword>,
    },
    ProxyPasswordStored,
    ProxyStorageFailed(crate::credentials::Error),
    ProxyApplied {
        request: u64,
        config: ProxyConfig,
        result: Result<bool, String>,
    },
    /// Whether this copy can install the release just checked, or what the
    /// update window says instead.
    UpdateSupport(crate::updates::Support),
    UpdateProgress {
        received: u64,
        total: u64,
    },
    UpdateDownloaded(Result<Box<crate::updates::Prepared>, String>),
    UpdateInstalling(Result<(), String>),
    PlaylistCoverChecked {
        id: String,
        request: u64,
        images: Vec<crate::api::models::Image>,
        result: Result<bool, String>,
    },
    PlaylistCoverChosen {
        id: String,
        request: u64,
        result: Result<Option<crate::playlist_cover::Cover>, String>,
    },
    Auth(AuthStatus),
    Playback(LocalPlayback),
    /// Receivers seen on the local network that Spotify has not listed.
    Receivers(Vec<crate::zeroconf::Receiver>),
    /// This computer's audio outputs, for the device picker.
    OutputDevices(Result<Vec<fastframe_audio::DeviceInfo>, String>),
    /// Local playback opened on the device an older build saved by `name`,
    /// whose `id` the setting holds from now on.
    AudioDeviceFound {
        name: String,
        id: String,
    },
    /// Cast advertisements ready before the final browse/probe reconciliation.
    ReceiversProgress(crate::zeroconf::ReceiverUpdates),
    /// The login registration after `request`: what the system has now, or
    /// why the change failed.
    Autostart {
        request: AutostartRequest,
        result: Result<fastframe_autostart::State, String>,
    },
    ReceiverActivated {
        name: String,
        result: Result<(), String>,
    },
    Local(Box<LocalState>),
    /// Playback on another device changed; poll it now rather than later.
    RemoteChanged,
    RemoteTakeover {
        from: String,
        device: String,
    },
    LocalHistory(crate::player::LocalHistory),
    /// The volume Spotify pushed for the device playing elsewhere, by its
    /// Connect id, on librespot's 0 to 65535 scale.
    RemoteVolume {
        device_id: String,
        volume: u16,
    },
    Api(Box<ApiResponse>),
    /// The colours drawn from a cover, the accent first, for the
    /// visualizer: none when it has none to give, so nothing asks again, or
    /// why it could not be read for now.
    Accent {
        url: String,
        palette: Result<Vec<[u8; 3]>, String>,
    },
    Error(String),
    /// A folder from `Command::OpenFolder` could not be created or opened.
    FolderNotOpened {
        folder: std::path::PathBuf,
        error: String,
    },
    /// GitHub answered an update check, or the request failed.
    UpdateChecked {
        manual: bool,
        result: Result<Option<crate::updates::Release>, String>,
    },
    /// Track lyrics, or `None` when unavailable.
    Lyrics {
        uri: String,
        result: Result<Option<crate::lyrics::Lyrics>, String>,
    },
    /// The account's playlist tree, folders and all, and which of its
    /// playlists take songs from this account.
    Rootlist {
        result: Result<crate::player::Rootlist, String>,
    },
    /// The result of reading a playlist cache for this load generation.
    PlaylistCache {
        account_id: String,
        id: String,
        generation: u64,
        cache: Option<PlaylistCache>,
    },
    PlaylistCacheStored {
        account_id: String,
        id: String,
        generation: u64,
        snapshot: String,
        success: bool,
    },
    /// What friends are listening to, newest first, or why it could not be
    /// read, answering the request of `generation`.
    FriendActivity {
        generation: u64,
        result: Result<Vec<session_reads::FriendActivity>, String>,
    },
    /// A user id resolved to a display name and avatar (each `None` when
    /// nothing answers).
    UserName {
        id: String,
        name: Option<String>,
        image: Option<String>,
    },
    /// The lookup of a user id got no answer, as when Spotify rate limits
    /// it. Unlike a profile without a name, it is worth asking again.
    UserNameFailed {
        id: String,
    },
    /// Play counts by track URI for the album or artist `uri`, or why they
    /// could not be read.
    PlayCounts {
        uri: String,
        generation: u64,
        result: Result<session_reads::PageMetadata, String>,
    },
    /// Saved shows that Spotify's metadata marks as audiobooks. librespot
    /// cannot play them, so the Podcasts shelf leaves them out.
    AudiobookShows(Vec<String>),
    /// The header the streaming session read for a library playlist the
    /// Web API listed blank.
    PlaylistHeader(Box<crate::api::models::Playlist>),
    /// Who made the song at `uri`.
    Credits {
        uri: String,
        result: Result<crate::credits::TrackCredits, String>,
    },
    /// The songs of the radio seeded by `seed`, for the request `generation`.
    Radio {
        seed: String,
        generation: u64,
        result: Result<Vec<crate::api::models::Track>, String>,
    },
    Prerelease {
        uri: String,
        generation: u64,
        result: Result<Box<crate::prerelease::Prerelease>, String>,
    },
    PrereleaseSaved {
        uri: String,
        saved: bool,
        generation: u64,
        result: Result<(), String>,
    },
    /// Whether Spotify's internal metadata positively identifies an album as an EP.
    AlbumType {
        uri: String,
        result: Result<bool, String>,
    },
    /// The verified personal Web API app, or `None` when it is disabled.
    WebApp {
        client_id: Option<String>,
    },
    /// Whether a shared grant from before 0.14.2 is signed in.
    SharedGrant(bool),
    LikedSongsCache {
        account_id: String,
        generation: u64,
        cache: Option<crate::liked::Cache>,
    },
    /// OS reports network reachability changed.
    NetworkStatus(bool),
    AccountCaches {
        account_id: String,
        generation: u64,
        playlists: Option<Vec<Playlist>>,
        home: Option<crate::model::HomeSnapshot>,
    },
}

/// The state of playback on this computer, independent of Web API sign-in.
#[derive(Clone, Debug, PartialEq)]
pub enum LocalPlayback {
    /// Not authorized; local playback is unavailable but the app still works.
    Unavailable,
    /// The browser is open for the playback grant.
    Authorizing,
    /// Connecting the librespot engine.
    Connecting,
    /// Network path is unavailable; reconnection suspended pending reachability.
    WaitingForNetwork,
    /// This computer is a ready Spotify Connect device.
    Ready {
        device_id: String,
    },
    Failed(String),
}
