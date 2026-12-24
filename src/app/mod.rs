//! The application: state, event handling, and the actions views ask for.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::Color32;

use crate::api::PlayRequest;
use crate::api::models::{
    Album, Artist, ArtistRef, BlendMember, Device, PlayableItem, PlaybackState, Playlist,
    PlaylistItem, Queue, Show, Track, TrackCount, User, UserRef, pick_image,
};
use crate::backend::{
    ApiRequest, ApiResponse, AuthStatus, Backend, Command, Event, LocalPlayback, LyricsRequest,
    PLAYLIST_PAGE_SIZE, PlaylistCacheRows, RecentsFor, RemoteAction, Waker,
};
use crate::i18n::{Locale, gettext, ngettext};
use crate::model::QueueTab;
use crate::model::*;
use crate::paths::AppDirs;
use crate::player::{EngineConfig, LoadSpec, LocalState, Playback, PlayerCommand, RepeatMode};
use crate::settings::{CachedRootlist, SessionState, Settings, ThemeChoice};
use crate::single_instance::ControlCommand;
use crate::theme::{self, Palette};
use crate::util;
use fastframe_now_playing::{
    Command as MediaCommand, NowPlaying as MediaControls, Playback as MediaPlayback,
    Repeat as MediaRepeat, State as MediaState, Track as MediaTrack,
};

mod actions;
mod api_events;
mod app_updates;
mod appearance_state;
mod audio;
mod catalogue;
mod credits;
mod devices;
mod episodes;
mod events;
mod frame;
mod home;
mod launch;
mod library;
mod liked_ids;
mod liked_songs;
mod links;
mod local_files;
mod local_library;
mod media_controls;
mod notices;
mod now_playing;
mod pages;
#[cfg(all(test, feature = "demo"))]
mod perf;
mod persistence;
mod playback;
mod playback_queue;
mod playlist_cache;
mod playlist_covers;
mod playlist_edit;
mod previews;
mod radio;
mod recents;
mod remote_poll;
mod resume;
mod saved;
mod search;
mod selection;
mod shell;
mod smart;
mod social;
mod soloist;
mod speed;
mod start_play;
#[cfg(test)]
mod testing;
mod volume;

use appearance_state::*;
pub use catalogue::PlayCountRead;
use catalogue::*;
use devices::*;
pub use devices::{RemoteSnapshot, Target};
pub use launch::{AppOptions, engine_config, eq_settings};
use library::*;
pub use local_files::LocalFiles;
#[cfg(any(test, feature = "demo"))]
pub(crate) use local_files::local_file_key;
use local_files::*;
use media_controls::*;
pub(crate) use notices::TOAST_LIFETIME;
pub use now_playing::NowPlaying;
use now_playing::*;
use pages::*;
use persistence::*;
use playback::*;
use playback_queue::*;
use playlist_covers::*;
use playlist_edit::*;
use remote_poll::*;
use saved::*;
use search::*;
pub use shell::shows_in_dock;
use shell::*;
use social::*;
pub use soloist::SoloistView;
use soloist::*;
pub use speed::PODCAST_SPEEDS;
use start_play::*;
use volume::*;
pub use volume::{percent_to_volume, volume_to_percent};

pub struct App {
    pub dirs: AppDirs,
    pub(crate) storage_usage: crate::storage::Usage,
    pub(crate) clearing_audio_cache: bool,
    /// The page whose download, if any, was last asked to catch up.
    pub(crate) downloads_page_seen: Option<Page>,
    pub settings: Settings,
    /// Proxy policy actually handed to network workers. Manual form edits are
    /// drafts until Apply (or Sign in), so unrelated downloads and engine
    /// restarts must not observe them early.
    applied_proxy: crate::settings::ProxyConfig,
    applied_proxy_preferences: crate::settings::ProxyPreferences,
    pending_proxy_preferences: HashMap<u64, crate::settings::ProxyPreferences>,
    proxy_request: u64,
    last_proxy_applied: u64,
    proxy_form_edited: bool,
    settings_dirty: bool,
    last_settings_save: Instant,
    pub backend: Backend,
    media_controls: Option<MediaControls>,
    /// The desktop's light or dark preference, for "Follow system".
    #[cfg(target_os = "linux")]
    pub(crate) system_appearance: Option<crate::appearance::SystemAppearance>,
    /// The artwork the media controls were last given, and the URL it came
    /// from. Finding the file touches the disk and the controls are synced
    /// every frame, so the answer is kept until the artwork changes.
    media_art: Option<(String, PathBuf)>,
    tray: Option<fastframe_tray::Tray>,
    /// A hidden start's deadline for a panel to show the tray item: a start
    /// at login can beat the desktop's tray host, and without one by then
    /// the window opens, since nothing else could bring it back.
    tray_wait: Option<Instant>,
    /// What the system has registered to start Spotifast at login, as last
    /// read; `None` until the first answer.
    pub autostart: Option<fastframe_autostart::State>,
    /// The person's latest choice of how to start at login, shown until the
    /// system confirms it.
    pub autostart_wanted: Option<Option<fastframe_autostart::Start>>,
    /// A request to the login registration is on its way; the next waits
    /// for its answer, so two changes never race.
    autostart_busy: bool,
    /// Whether this run may touch the real login registration.
    autostart_live: bool,
    /// The requests a run without a live registration would have sent.
    #[cfg(test)]
    autostart_sent: Vec<crate::backend::AutostartRequest>,
    /// Whether the tray menu last offered Pause rather than Play.
    tray_playing: bool,
    /// The system's power and session state.
    power: crate::power::Power,
    /// Whether the system's word on reaching the internet goes to the
    /// backend, which then holds reconnection while there is none. macOS
    /// only: Windows's connectivity hint can say "no internet" on networks
    /// where Spotify still answers (a proxy, a blocked probe), and Linux
    /// reports nothing.
    follows_reachability: bool,
    /// The reachability the backend was last told.
    reachable: bool,
    /// Keeps local playback out of App Nap while it plays (macOS).
    playback_activity: Option<crate::power::Activity>,
    /// Keeps the computer from going to sleep on its own while local
    /// playback plays (#962).
    keep_awake: Option<crate::power::KeepAwake>,
    /// What the app may spend on drawing and polling, from the power state
    /// and the window's; worked out in each logic pass.
    pub budget: crate::power::Budget,
    /// How often the monitor showing the main window refreshes, in hertz,
    /// once it has said; 0 before. Not saved: the window may open on
    /// another screen next time.
    pub screen_hz: u32,
    /// Whether the desktop asks for less motion.
    pub motion: crate::motion::Motion,
    /// macOS: whether the Dock shows Spotifast as this window last made it,
    /// or `None` until the window applies it (winit puts an unbundled run
    /// back in the Dock as it launches).
    #[cfg(target_os = "macos")]
    dock_icon_shown: Option<bool>,
    pub window_hidden: bool,
    /// The window should close but the process should stay in the tray.
    pub hide_intent: bool,
    /// The outer loop should recreate the hidden window.
    pub wants_show: bool,
    /// The window should close and reopen at once, as when a setting fixed
    /// at window creation changes.
    pub switch_intent: bool,
    /// Commands from control clients (a second `spotifast <verb>` launch,
    /// a Raycast script, a link the desktop opens). Drained every frame.
    control_commands: Option<std::sync::Arc<std::sync::Mutex<Vec<ControlCommand>>>>,
    /// Now-playing snapshot for the control channel.
    control_now_playing: Option<std::sync::Arc<std::sync::Mutex<String>>>,
    /// The same, for its `devices` verb.
    control_devices: Option<std::sync::Arc<std::sync::Mutex<String>>>,
    /// Whether that device slot still matches [`Self::devices`]. The
    /// now-playing snapshot is rebuilt every frame because its position
    /// moves every frame; a device list changes when Spotify answers, which
    /// is seconds apart, so it is written when it changes instead.
    control_devices_stale: bool,
    /// Sample data is loaded; Spotify requests are disabled.
    pub offline: bool,
    /// OS reports network path is available.
    pub network_reachable: bool,
    pub palette: Palette,
    /// The language the interface is drawn in: [`Settings::language`]
    /// resolved against the operating system's preferred languages.
    pub locale: crate::i18n::Locale,
    #[cfg(any(test, feature = "demo"))]
    pub demo_windows_controls: bool,
    applied_dark: Option<bool>,
    /// Reveals new colours from the middle of the window outwards.
    theme_transition: fastframe_theme::Transition,
    /// Whether colour changes are revealed. Tests that check which palette
    /// applies, on a context that never draws, turn it off.
    pub(crate) reveal_theme_changes: bool,
    pub custom_themes: theme::Catalog,

    pub auth: AuthStatus,
    pub user: Option<User>,
    pub local_device_id: Option<String>,
    /// Ignore the previous local song until a Connect transfer reports its track.
    local_transfer_sequence: Option<u64>,
    /// The device playback is moving to, until Spotify answers or something
    /// else is chosen.
    transferring_to: Option<String>,
    /// Whether that switch asked for playback to carry on, while a 404 may
    /// still be tried again: nothing newer was asked for since.
    switch_retry: Option<bool>,
    /// The song Soloist is being handed back after a restart. Spotify can
    /// refuse that; the remembered song then starts there instead.
    soloist_handback: bool,
    /// Local playback is authorized and the engine is connected.
    pub local_ready: bool,
    local_history: crate::player::LocalHistory,
    /// Where in `local_history` a quick Previous has stepped back to. The
    /// song alone does not say: it can be in the history more than once.
    previous_step: Option<usize>,
    pub local_playback: LocalPlayback,
    pub soloist_status: crate::soloist::Status,
    pub soloist_audio: bool,
    pub soloist_streams: Vec<crate::soloist::quality::Stream>,
    pub soloist_prefs_changed: Option<Instant>,
    pub soloist_onboarding: crate::settings::SoloistOnboarding,
    /// The lyrics' translation was turned off in their header.
    pub lyrics_translation_hidden: bool,
    /// A sign-in the listener started, so this computer's player is set up
    /// once the account is known.
    enable_playback_after_sign_in: bool,
    pub soloist_key: String,
    pub soloist_device_id: Option<String>,
    pub soloist_update: Option<String>,
    soloist_select: bool,
    /// When `soloist_status` last became what it is now.
    pub(crate) soloist_status_at: Instant,
    /// The app has opened since sign-in, so the loading screen stays away.
    pub(crate) soloist_settled: bool,
    /// When Spotifast next starts a stopped player by itself.
    pub(crate) soloist_retry_at: Option<Instant>,
    soloist_retries: usize,
    soloist_bound_at: Option<Instant>,
    /// Music was playing on Soloist when it stopped.
    soloist_resume: bool,
    /// Setup was chosen in this run, not resumed from `session.json`.
    soloist_setup_chosen: bool,
    /// Setup is open for someone whose Soloist was already set up, who can
    /// leave it again without giving the player up.
    pub(crate) soloist_setup_optional: bool,
    pub local: LocalState,
    pub remote: Option<RemoteSnapshot>,
    remote_polled_at: Instant,
    /// The next poll is due now, whatever the interval.
    remote_poll_wanted: bool,
    remote_poll_pending: bool,
    /// When a poll last went out early for the end of a song on another
    /// device.
    remote_end_polled_at: Option<Instant>,
    /// When another device last accepted a command or a switch from here.
    remote_command_at: Option<Instant>,
    /// When another device last accepted a song to play (Play, Next or
    /// Previous): the shown clock of that song runs from here.
    remote_started_at: Option<Instant>,
    /// The position last shown for a song on another device.
    shown_clock: Option<ShownClock>,
    /// Serial of the newest playback poll sent; older answers are stale.
    remote_poll_seq: u64,
    /// The restorable session (sorts, recents, resume point) changed and
    /// should be written shortly, not only at exit.
    pub session_dirty: bool,
    last_session_save: Instant,
    /// The page on screen and how far down it was, for the next window.
    pub page_scroll: Option<(String, f32)>,
    /// The open area of Settings, kept while the window is closed.
    pub(crate) settings_area: crate::ui::settings::Area,
    /// What a new window takes up from `page_scroll` on its first frame.
    pub restore_scroll: Option<(String, f32)>,
    pub devices: Vec<Device>,
    /// Receivers seen on the local network. Spotify lists a receiver only
    /// once it has an account, so these are the ones it cannot see yet.
    pub receivers: Vec<crate::zeroconf::Receiver>,
    pub device_history: crate::device_history::DeviceHistory,
    pub episode_marks: crate::episode_marks::EpisodeMarks,
    /// The receiver currently being handed the account, by name.
    pub activating_receiver: Option<String>,
    /// Whether music was playing when the receiver was chosen. Activation
    /// can stop playback before the receiver is ready, so the transfer after
    /// it plays if music played then or plays now.
    activating_play: bool,
    pub devices_loading: bool,
    /// This computer's audio outputs, listed when the device picker asks.
    pub output_devices: Loadable<Vec<fastframe_audio::DeviceInfo>>,
    devices_fetched_at: Option<Instant>,
    /// The last device list read failed. A Soloist that just signed in is
    /// then looked for at the usual pace, not once a second, so a failing
    /// read does not stack up one error toast after another.
    devices_failed: bool,
    /// Why the last device list read failed, when it did. A 404 after a
    /// recent rate limit or server failure of the list is not the device.
    devices_failure: Option<DeviceReadFailure>,
    /// When that failure happened. Kept apart from `devices_fetched_at`,
    /// which a manual refresh clears before the new read arrives.
    devices_failed_at: Option<Instant>,
    pub selected_device: Option<String>,
    /// A switch reported while our own play or transfer was settling.
    deferred_takeover: Option<(String, String)>,
    transfer_started: Option<Instant>,
    /// The device polls last reported playing. A takeover counts from it
    /// even when the new device first reports paused.
    takeover_origin: Option<String>,
    /// The last poll sent before the listener's latest play or transfer
    /// settled. Its answer may describe playback from before that choice,
    /// so it never confirms a takeover.
    takeover_after_poll: Option<u64>,
    pub queue: Loadable<Queue>,
    queue_fetched_at: Option<Instant>,
    /// Latest queue request sequence. Older responses are discarded.
    queue_seq: u64,
    /// When to retry after a stale queue response.
    queue_recheck_at: Option<Instant>,
    queue_stale_retries: u8,
    /// Rows removed by Clear queue, used to detect stale responses.
    queue_cleared: Option<(std::collections::HashSet<String>, Instant)>,
    /// Upcoming context order before shuffle was toggled, used to detect lagging responses.
    queue_shuffle_pending: Option<QueueShufflePending>,
    /// When a local reorder or positional insert last landed, used to
    /// reject a fetch whose queued rows still show the pre-move order.
    queue_reorder_pending: Option<Instant>,
    /// Songs taken out of Playing next one by one, and when, used to
    /// reject a fetch that still has one right after the queued rows.
    queue_removed: Option<(std::collections::HashSet<String>, Instant)>,
    /// What the window's title bar says, as last set.
    window_title: String,

    pub library: Library,
    liked_songs: crate::liked::LikedSongs,
    liked_artist_counts: HashMap<String, usize>,
    liked_artist_counts_rev: u64,
    liked_recheck_at: Option<Instant>,
    pub home: HomeData,
    /// Local play history. See [`crate::history`].
    pub plays: crate::history::History,
    /// Listening statistics of the signed-in account, on this computer only.
    /// See [`crate::stats`].
    pub stats: crate::stats::Stats,
    /// The account `stats` belongs to.
    stats_account: Option<String>,
    /// Reads and writes `stats` off this thread.
    stats_disk: crate::stats::Disk,
    /// The account's statistics on their way; `stats` holds only the plays
    /// made since it was asked for, and is not saved until they arrive.
    stats_loading: Option<std::sync::mpsc::Receiver<crate::stats::Stats>>,
    /// An account has had statistics since the start of the run.
    stats_seeded: bool,
    /// Clearing the statistics was asked for and waits to be confirmed.
    pub stats_clear_armed: bool,
    /// The smart shuffle mix, while there is one.
    pub smart: Option<crate::smart_shuffle::Mix>,
    /// The period the statistics page shows.
    pub stats_period: crate::stats::Period,
    /// Writes settings, session and history off the UI thread.
    files: fastframe_file::Writer,
    /// Current track timing used to decide when a play counts.
    listening: Option<Listening>,
    pub recents: crate::model::CursorList<crate::api::models::PlayHistory>,
    /// The Recent tab's rows: what was played here and what
    /// Spotify knows of the other devices, as one list. Rebuilt when
    /// either side changes rather than every frame, and shared so that
    /// drawing it never copies the list.
    pub recents_view: std::sync::Arc<[crate::api::models::PlayHistory]>,
    pub recents_generation: u64,
    pub queue_tab: QueueTab,
    pub search: SearchState,
    pub playlist_pages: HashMap<String, PlaylistPage>,
    /// One checkpoint snapshot at a time, including pages evicted while it writes.
    playlist_cache_write_in_flight: bool,
    load_generation: u64,
    pub album_pages: HashMap<String, AlbumPage>,
    pub artist_pages: HashMap<String, ArtistPage>,
    /// Never reset on page eviction or account reset, so old replies cannot match.
    artist_top_tracks_generation: u64,
    pub show_pages: HashMap<String, ShowPage>,
    /// Radio pages by the seed's URI.
    pub radio_pages: HashMap<String, RadioPage>,
    /// Songs the account hid in Spotify's playlists, by playlist URI, as
    /// Spotify's apps hide them with "Hide in this playlist" (#779).
    pub hidden_songs: HashMap<String, HashSet<String>>,
    /// Changes whenever `hidden_songs` does, so playlist tables mark their
    /// rows again.
    pub hidden_songs_revision: u64,
    /// The song the heart's checklist last asked about.
    song_playlists_uri: String,
    /// Whether playlists not read in full hold that song, by playlist ID.
    /// None while the answer is on its way.
    song_playlists: HashMap<String, Option<bool>>,
    hidden_songs_generation: u64,
    hidden_songs_requested: bool,
    pub track_cache: HashMap<String, Track>,
    track_requests: HashSet<String>,
    /// Album URIs already resolved or attempted through librespot this session.
    album_types_requested: HashSet<String>,
    /// Saved shows Spotify marks as audiobooks, which librespot cannot play;
    /// the Podcasts shelf leaves them out.
    pub audiobook_shows: HashSet<String>,
    /// Saved shows already asked about.
    audiobooks_requested: HashSet<String>,
    /// Headers the streaming session read for library playlists the Web API
    /// listed blank, by playlist id, so a reloaded list fills at once.
    playlist_headers: HashMap<String, Playlist>,
    /// Blank library playlists already asked about.
    playlist_headers_requested: HashSet<String>,
    /// Album URIs positively identified as EPs by librespot.
    confirmed_ep_albums: HashSet<String>,
    /// Built table rows, keyed by page. Capped; dropped on reset and eviction.
    pub table_rows: HashMap<Page, TableRowsCache>,
    page_used: HashMap<Page, Instant>,
    track_used: HashMap<String, Instant>,

    pub history: Vec<Page>,
    pub history_index: usize,

    /// Who made the songs asked about this run, by URI. See
    /// [`App::request_credits`].
    pub track_credits: HashMap<String, Loadable<crate::credits::TrackCredits>>,
    /// The local folders as albums and artists, read when the page asks.
    pub local_index: Loadable<std::sync::Arc<crate::local_library::Index>>,
    local_scan: Option<local_library::Scan>,
    pub local_view: crate::model::LocalView,
    /// What the local files page is filtered by.
    pub local_filter: String,
    pub saved: HashMap<String, bool>,
    /// Hearts painted from disk. See `liked_ids.rs`.
    liked_ids: liked_ids::LikedIds,
    saved_pending: HashSet<String>,
    /// Spotify may expose one recording under several market-specific track
    /// URIs. Map those URIs to the recording identity returned by the API.
    track_recordings: HashMap<String, String>,
    /// `track_recordings` the other way round: each recording's URIs, so
    /// whether a recording is saved is answered from its own few URIs
    /// rather than by scanning every saved URI, once per track of a page.
    recording_uris: HashMap<String, HashSet<String>>,
    /// Known playlist-track availability for this account. Keep positive
    /// answers too, so an older disk cache cannot make a song unavailable
    /// again after the Web API has confirmed it can play.
    playlist_availability: HashMap<String, bool>,
    /// Recording identities for which at least one known URI is saved.
    saved_recordings: HashSet<String>,
    /// Optimistic library writes that a stale contains response must not undo.
    saved_writes: HashMap<String, bool>,
    pub accents: HashMap<String, Color32>,
    /// Each cover's colours, as read from the art, by the same URL.
    art_palettes: HashMap<String, Vec<[u8; 3]>>,
    accent_pending: HashSet<String>,
    /// Covers that gave no colour, so nothing reads them again.
    accent_missing: HashSet<String>,
    /// Covers that could not be read, for now or for good.
    accent_failed: HashMap<String, AccentFailure>,

    pub dialog: Option<Dialog>,
    /// Duplicate confirmations waiting for the open one to be answered, as
    /// the heart's Done can raise one for each playlist it adds to.
    duplicate_prompts: std::collections::VecDeque<Dialog>,
    cover_request: u64,
    cover_uploads: HashMap<String, u64>,
    /// Successful uploads stay visible while Spotify propagates the new image.
    uploaded_covers: std::collections::HashMap<String, crate::playlist_cover::PendingCover>,
    pub show_queue_panel: bool,
    pub show_lyrics_panel: bool,
    /// Friend activity takes the right panel's place, so at most one of the
    /// Queue, Lyrics and Friend activity is open.
    pub show_friends_panel: bool,
    /// The Now Playing view covers the window above the player bar.
    pub now_playing_open: bool,
    /// What friends last played. A refresh keeps the last answer on screen.
    pub friends: Loadable<Vec<crate::session_reads::FriendActivity>>,
    friends_in_flight: bool,
    friends_fetched_at: Option<Instant>,
    /// Bumped when the account changes, so an answer for the last one is
    /// dropped.
    friends_generation: u64,
    pub lyrics_fullscreen: Option<bool>,
    pub lyrics_fullscreen_seen: bool,
    lyrics_fullscreen_restoring: Option<bool>,
    lyrics_restore_maximized: bool,
    pub lyrics_backdrop: crate::images::LyricsBackdrop,
    /// The same art flowing on the GPU, where the window draws with OpenGL.
    pub flow: crate::ui::flow::Flow,
    pub softened_covers: crate::images::SoftenedCovers,
    /// The track the lyrics below are for.
    pub lyrics_uri: Option<String>,
    /// How many of `LYRICS_RETRIES` this song has used.
    lyrics_retries: usize,
    /// When to ask again for lyrics a busy service didn't answer for.
    lyrics_retry_at: Option<Instant>,
    /// `Loaded(None)` when no lyrics are available.
    pub lyrics: Loadable<Option<crate::lyrics::Lyrics>>,
    /// Whether the panel follows the current line. Manual scrolling disables
    /// it until Follow is used or the track changes.
    pub lyrics_following: bool,
    /// The lyric line or untimed playback position the view last positioned
    /// itself for, so it moves once per change; `None` until it has positioned
    /// itself at all for this track.
    pub lyrics_line_shown: Option<crate::model::LyricsPosition>,
    pub show_devices: bool,
    pub toasts: Vec<Toast>,
    pub actions: Vec<Action>,
    volume_before_mute: Option<u8>,
    /// Context and track URIs whose pending play buttons show a spinner.
    pending_play_keys: Vec<String>,
    pending_play_at: Option<Instant>,
    /// A play request made while the local engine was still connecting; it
    /// starts the moment the engine reports ready.
    queued_play: Option<PlayRequest>,
    /// The last play sent to another device by its id, until it is answered.
    play_sent: Option<PlaySent>,
    /// Overlapping replies carry no id, so none may redirect a newer play.
    remote_plays_pending: usize,
    /// A play Spotify answered 404 for, waiting for the device list.
    gone_device_check: Option<GoneDeviceCheck>,
    /// A switch Spotify answered 404 for, tried again while the device is
    /// still listed.
    waking_device: Option<WakingDevice>,
    /// A Liked Songs play for Soloist made before any Liked Songs were
    /// loaded, and whether it shuffles first; it starts once they arrive
    /// (see `wait_for_liked_songs`).
    liked_play_wait: Option<(PlayRequest, bool)>,
    /// Last list, or song on its own, sent to local playback: what autoplay
    /// asks Spotify to follow when it ends with nothing after it (see
    /// `autoplay_list`).
    local_list: Option<Vec<String>>,
    /// Activated receiver waiting to appear in Spotify's device list.
    pending_transfer_to: Option<(String, Instant)>,
    /// When to take a confirming look at remote playback after a command.
    remote_recheck_at: Option<Instant>,
    /// When Spotify pushed a change to another device that no poll since
    /// has asked about.
    remote_pushed_at: Option<Instant>,
    pub seek_preview: Option<f32>,
    pub volume_preview: Option<f32>,
    /// The main window's size, position and maximized state: from the
    /// session file, followed in each logic pass while that window is open,
    /// and given to the next one before it is made.
    pub window_geometry: fastframe_shell::window::Geometry,
    /// The mode to return the window to when the app closed in
    /// fullscreen lyrics.
    session_lyrics_fullscreen_from: Option<crate::settings::WindowMode>,
    /// Where the open dialog drew itself, so its own layout can be held
    /// to the window it has to fit inside.
    pub dialog_rect: Option<egui::Rect>,
    /// The main window is on its way, and full screen with it.
    last_eviction: Instant,
    /// A pass ran since the last eviction, so the next one may let go of
    /// something: it is due `EVICT_EVERY` after the last. With nothing
    /// shown since, an idle app is not woken to evict again.
    eviction_owed: bool,
    /// The menu bar's picks a test makes, in place of the shared queue.
    #[cfg(test)]
    menu_picks: Vec<crate::mac_menu::MenuCommand>,
    /// Playback snapshot for the current frame, built once per redraw.
    frame_now: Option<NowPlaying>,
    pub sign_in_url: Option<String>,
    /// The verified personal Web API application, when acceleration is ready.
    pub web_app: Option<String>,
    /// A shared grant from before 0.14.2 is signed in: Spotify can stop
    /// accepting it at any time, so Settings offers the personal app.
    pub shared_grant: bool,
    pending_remote_position: Option<(u32, Instant)>,
    pending_remote_volume: Option<PendingRemoteVolume>,
    settled_remote_volume: Option<SettledRemoteVolume>,
    chosen_repeat: Option<ChosenRepeat>,
    /// When the last volume write to another device went out.
    remote_volume_sent_at: Option<Instant>,
    /// The newest level for a device the Connect link drives, and that
    /// device, waiting for the write on its way: sent now, it could reach
    /// the speaker first and be undone by the older one.
    queued_remote_volume: Option<(u8, Option<String>, bool)>,
    /// When the recent volume writes to a device the Connect link drives
    /// went out: Spotify limits that link, so a long drag stops writing.
    remote_volume_writes: VecDeque<Instant>,
    /// When Spotify last refused a volume write to such a device.
    remote_volume_refused_at: Option<Instant>,
    remote_volume_request: u64,
    /// A volume Spotify pushed for the remote device. A poll already on
    /// its way may still carry the one before, so its response keeps the
    /// pushed one.
    pushed_remote_volume: Option<PushedVolume>,
    /// A local volume set here that the engine has not echoed back yet. It
    /// reports `VolumeChanged` asynchronously while position snapshots land
    /// every second, so a snapshot must not undo the change on its way past.
    pending_local_volume: Option<(u16, Instant)>,
    /// A local seek position set here that the engine has not confirmed yet.
    pending_local_position: Option<(u32, Instant)>,
    optimistic_playing: Option<(bool, Instant)>,
    /// Track shown immediately after a play or skip, until playback reports.
    intent_track: Option<TrackIntent>,
    /// The row the current song was started from, while it still plays.
    played_row: Option<PlayedRow>,
    /// The songs found in the local files folder; `None` until it is read.
    pub local_files: Option<(Vec<std::path::PathBuf>, std::sync::Arc<LocalFiles>)>,
    /// Requested shuffle mode, applied to every context until changed.
    shuffle_wanted: bool,
    /// The repeat mode saved by the last run, which the first local load
    /// starts with: the engine starts at off.
    repeat_wanted: RepeatMode,
    /// Last local shuffle change, used to ignore its echo from the engine.
    shuffle_set_at: Option<Instant>,
    /// When tracks recently came up unavailable, to spot a key-service
    /// cascade and reconnect once instead of skipping through an album.
    unavailable_at: Vec<Instant>,
    last_unavailable_reconnect: Option<Instant>,
    /// The Premium notice has been shown for this sign-in.
    premium_notice_shown: bool,
    /// The "Spotify is being slow" banner is up at the top of the page.
    pub slow_banner: bool,
    /// The banner saying Spotify refused this computer a song's audio key
    /// is up. It takes the slow banner's place while both are due.
    pub audio_key_banner: bool,
    /// The listener closed the audio-key banner, and no song has played
    /// here since: further refusals only toast.
    audio_key_banner_closed: bool,
    /// The shared app's rate-limit count last read from the backend.
    shared_rate_limits_seen: u64,
    /// When Spotify last told the shared app it sent too many requests.
    shared_rate_limited_at: Option<Instant>,
    /// Context shown immediately after play, until Spotify confirms it. An
    /// empty URI means a plain track list, whose lack of a context must also
    /// hide stale state.
    assumed_context: Option<AssumedContext>,
    last_now_playing_uri: Option<String>,
    last_now_playing_sequence: u64,
    /// A requested start whose effect on the manual queue is already applied.
    /// Context loads keep it; explicit skips consume their rows immediately.
    queue_start_pending: Option<Target>,
    pub playlist_busy: bool,
    pub quit_requested: bool,
    /// Wheel step, Linux touchpad scale and glide, and the axis a gesture
    /// holds, for the window on screen.
    scrolling: fastframe_scroll::Scrolling,
    autoscroll: crate::autoscroll::Autoscroll,
    /// How each table is sorted, per page, for as long as the app runs.
    /// The rows picked out in a track table, and the page they belong to.
    /// One table at a time: picking rows on another page replaces it.
    /// The page it belongs to, what that page's list looked like when the
    /// rows were picked, and the rows.
    pub selection: Option<(Page, String, RowSelection)>,
    pub table_sorts: HashMap<Page, TableSort>,
    /// User ids resolved to display names; `None` while unknown, so an id
    /// is asked about only once per run, unless the lookup failed.
    pub user_names: HashMap<String, Option<String>>,
    pub user_names_revision: u64,
    /// Lookups that got no answer: how many times the id was asked, and
    /// when the last one failed. See `retry_user_names_when_due`.
    user_name_failures: HashMap<String, (u32, Instant)>,
    /// How often Spotify says each song was played, by track URI, for the
    /// albums and artists in `play_count_reads`, and each of those artists'
    /// monthly listeners by artist URI.
    pub play_counts: HashMap<String, u64>,
    /// Songs of the albums in `play_count_reads` that Spotify says this
    /// account cannot play, by the album's own track URI.
    album_unplayable: HashSet<String>,
    /// Albums and artists whose play counts were asked for, by URI.
    pub play_count_reads: HashMap<String, PlayCountRead>,
    artist_metadata_reads: HashMap<String, ArtistMetadataRead>,
    /// Upcoming releases read with artist play counts, kept only for this account.
    pub artist_prereleases: HashMap<String, crate::prerelease::UpcomingRelease>,
    /// Artists' own words about themselves, by artist URI, as plain text.
    pub artist_biographies: HashMap<String, String>,
    play_count_generation: u64,
    /// User ids resolved to avatar picture urls, asked for alongside the
    /// names; `None` while unknown or when Spotify gives no picture.
    pub user_images: HashMap<String, Option<String>>,
    /// Context URIs most recently played, newest first: the sidebar's
    /// order. Kept with the session, so it survives a restart.
    pub recent_contexts: Vec<String>,
    /// What was playing when the app last closed, to resume from cold.
    pub resume_context: Option<String>,
    pub resume_track: Option<String>,
    pub resume_position_ms: u32,
    /// The song and position a resume asked its context to start at, until
    /// the player reports what it started.
    resume_load: Option<(String, u32)>,
    /// Manually queued songs restored with the remembered track.
    pub resume_queue: Vec<String>,
    /// Spotifast itself started the remembered song on Soloist, which has no
    /// queue of its own for it: the saved one follows there.
    resume_on_soloist: bool,
    /// Manually queued songs from this session, oldest first.
    pub manual_queue: Vec<String>,
    /// Queue additions shown before Spotify confirms them, with request time.
    pending_queue_adds: Vec<PendingQueueAdd>,
    pending_album_queues: HashMap<u64, PendingAlbumQueue>,
    pending_queue_batches: HashMap<u64, Target>,
    album_queue_serial: u64,
    /// The latest `play-search` command. Its answer plays only while this
    /// still names it: a newer search or anything the user started since
    /// takes precedence over a search that finishes late.
    play_search_serial: u64,
    last_album_queue: Option<(String, Instant)>,
    /// The account's playlist tree from Spotify, folders and all; empty
    /// until the session answers.
    pub rootlist: Vec<crate::player::RootlistEntry>,
    /// Last good tree and the account it belongs to, kept across restarts.
    rootlist_cache: Option<CachedRootlist>,
    /// The account Spotify last confirmed here, kept across restarts.
    last_account: Option<String>,
    /// The account whose cached library shows while a start signs in
    /// again, until Spotify confirms or replaces it.
    preview_account: Option<String>,
    /// The read of the verified account's cached library on its way.
    account_caches_generation: u64,
    /// A session connected and its account's cache is still to be read,
    /// once `Me` says which account it is.
    account_caches_due: bool,
    /// When the tree was last asked for.
    rootlist_read_at: Option<Instant>,
    /// Whether the window had focus last frame.
    window_focused: bool,
    /// Coming back to the window asked for the tree, and it has not been
    /// read since.
    rootlist_wanted: bool,
    /// Playlists the account may add songs to by Spotify's own word, by
    /// URI: the ones shared with it by invitation, which the Web API's
    /// collaborative flag does not show. Empty until the session answers.
    pub editable_by_grant: std::collections::BTreeSet<String>,
    /// A Spotify link handed over from outside, waiting for the account
    /// to be signed in and, for a song, for its album to be known.
    pending_link: Option<String>,
    /// The song a link opened its album for, as the link named it and as
    /// Spotify plays it, until that page's list has picked its row.
    linked_song: Option<(Page, [String; 2])>,
    prerelease_request: Option<u64>,
    prerelease_serial: u64,
    /// The songs behind the links last copied from a track table, so a
    /// paste of those links adds rows with their names straight away.
    copied_songs: Vec<PlayableItem>,
    /// Pasted song links waiting for Spotify to describe the songs this
    /// app has not seen, before they are added to their playlist.
    pending_pastes: Vec<PendingPaste>,
    /// Sidebar folders rolled up, by their rootlist ids.
    pub collapsed_folders: Vec<String>,
    /// A newer release than this build, once GitHub has said so.
    pub update: Option<crate::updates::Release>,
    last_update_check: Option<Instant>,
    pub update_checking: bool,
    pub show_update: bool,
    pub update_download: crate::updates::DownloadState,
    pub update_source: crate::updates::Source,
    /// Whether this copy can install [`App::update`], from the check that
    /// found it, or how it gets it instead.
    pub update_support: Option<crate::updates::Support>,
    pub update_restart_arguments: Vec<String>,
    pub update_receipt: Option<fastframe_update::Receipt>,
    held_update: Option<HeldUpdate>,
    /// The sound on its way out, for the player bar's visualizer.
    pub tap: std::sync::Arc<crate::vis::AudioTap>,
    /// The equalizer as the player's thread reads it.
    pub eq: crate::eq::SharedEq,
    /// What the player's own audio stages are asked to do.
    pub mix: crate::crossfade::SharedMix,
    /// Keep the tap fed with the demo's sound.
    #[cfg(feature = "demo")]
    /// What the demo types in the Settings filter.
    #[cfg(feature = "demo")]
    pub demo_settings_filter: Option<String>,
    /// The spectrum behind the player bar, when that is chosen.
    pub player_bar_analyser: crate::vis::WideAnalyser,
    /// The window's pixels per point when it last drew, so artwork chosen
    /// away from the drawing code fits the display it lands on.
    pub pixels_per_point: f32,
}
