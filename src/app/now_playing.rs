//! What is shown as playing: the held choice, the eased clock and the preview.

use super::*;

pub(super) const OPTIMISTIC_HOLD: Duration = Duration::from_millis(2500);

/// How long a newly started context remains visible while Spotify catches up.
/// During local takeover, Spotify may briefly alternate between old and new
/// context state.
pub(super) const ASSUMED_CONTEXT_HOLD: Duration = Duration::from_secs(8);

/// How long the interface trusts its own play/pause over a polled state that
/// has not caught up yet. Spotify can take a moment to report a command it
/// has already carried out.
pub(super) const PLAYBACK_HOLD: Duration = Duration::from_secs(6);

/// The most the shown clock of a song on another device runs faster or
/// slower than real time while it eases onto the device's own clock.
pub(super) const CLOCK_EASE_MAX: f64 = 0.25;

/// The least it eases by, so a small gap closes instead of lingering.
pub(super) const CLOCK_EASE_MIN: f64 = 0.05;

/// How long the shown clock takes to close a gap with the device's clock.
pub(super) const CLOCK_EASE_SPAN_MS: f64 = 3_000.0;

/// A gap with the device's clock wider than this is real: the shown clock
/// jumps to it rather than eases.
pub(super) const CLOCK_JUMP_MS: f64 = 2_000.0;

/// A context shown as playing before Spotify confirms it.
pub(super) struct AssumedContext {
    pub(super) uri: String,
    /// Shuffle state included in the play request, if any.
    pub(super) shuffle: Option<bool>,
    pub(super) at: Instant,
}

/// A track the interface shows before playback has reported its new state.
///
/// Local engine events are ordered, so its next track report settles the
/// intent. Remote playback is polled and may lag; one contradictory poll is
/// ignored and a second one settles on what Spotify actually reports.
pub(super) struct TrackIntent {
    pub(super) uri: String,
    pub(super) position_ms: u32,
    pub(super) at: Instant,
    pub(super) confirmation: TrackConfirmation,
    /// The song a slow speaker may still report while a new play starts.
    pub(super) previous_remote: Option<String>,
}

/// The position last shown for a song on another device, which the next
/// frame eases onto the device's reports: see `App::ease_remote_clock`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ShownClock {
    /// Percent of normal speed the song moves at.
    pub(super) speed: u32,
    pub(super) uri: String,
    /// Kept to a fraction of a millisecond; the bar shows it rounded.
    pub(super) position_ms: f64,
    pub(super) at: Instant,
    /// The seek and the song request this clock last saw. A new one moved
    /// playback on purpose, and the clock jumps with it.
    pub(super) seek_at: Option<Instant>,
    pub(super) intent_at: Option<Instant>,
}

/// Where the shown clock stands at `now`, given where the device's latest
/// report puts the song (`target_ms`). The clock keeps running and closes
/// a gap by running up to a quarter faster or slower, in about three
/// seconds, so a late report never makes it freeze, leap ahead or step
/// back. A gap over two seconds is real, and the clock jumps to it.
/// Works in fractions of a millisecond: a frame lasts about 16 ms, and
/// whole milliseconds would round each frame's step away.
pub(super) fn eased_position(clock: &ShownClock, target_ms: u32, now: Instant) -> f64 {
    let elapsed = now.saturating_duration_since(clock.at).as_secs_f64() * 1_000.0;
    let elapsed = elapsed * f64::from(clock.speed) / 100.0;
    let predicted = clock.position_ms + elapsed;
    let gap = f64::from(target_ms) - predicted;
    if gap.abs() > CLOCK_JUMP_MS {
        return f64::from(target_ms);
    }
    let span = gap.abs() / CLOCK_EASE_SPAN_MS;
    let rate = span.clamp(CLOCK_EASE_MIN, CLOCK_EASE_MAX);
    let step = (elapsed * rate).min(gap.abs());
    let shown = predicted + step.copysign(gap);
    shown.clamp(0.0, f64::from(u32::MAX))
}

/// The row a song was started from, so a list holding that song more than
/// once marks only the copy that was chosen.
pub(super) struct PlayedRow {
    /// The playlist, album or collection the row belongs to.
    pub(super) context: String,
    /// Whether the row was in a sorted or filtered view, whose indices are
    /// places among the view's playable songs rather than server positions.
    pub(super) view: bool,
    pub(super) index: u32,
    pub(super) uri: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrackConfirmation {
    Local,
    Remote { after_poll: u64, mismatches: u8 },
}

/// The playing item as the interface sees it, whichever device plays it.
#[derive(Clone, Debug, PartialEq)]
pub struct NowPlaying {
    pub local: bool,
    pub device_name: Option<String>,
    /// Spotify's device type, such as "Smartphone", for the device's icon.
    pub device_kind: Option<String>,
    pub uri: String,
    pub id: Option<String>,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub subtitle: String,
    pub album_name: String,
    pub album_id: Option<String>,
    pub show_id: Option<String>,
    pub art_url: Option<String>,
    pub art_small: Option<String>,
    pub duration_ms: u32,
    pub position_ms: u32,
    pub playing: bool,
    pub loading: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub volume_percent: u8,
    pub can_control: bool,
    /// Whether Spotify lets this app change the device's volume. A phone
    /// playing over Bluetooth, for one, reports that it does not.
    pub can_set_volume: bool,
    pub is_episode: bool,
    /// The remembered song from the last session, shown paused before a
    /// first press. Nothing is playing yet.
    pub resuming: bool,
}

impl App {
    /// Context shown as playing, including pending local play requests.
    pub fn playing_context_uri(&self) -> Option<String> {
        let remote = self
            .remote
            .as_ref()
            .and_then(|remote| remote.state.context.as_ref())
            .map(|context| crate::link::canonical_context_uri(&context.uri));
        if let Some(assumed) = &self.assumed_context {
            let held = assumed.at.elapsed() < ASSUMED_CONTEXT_HOLD;
            // A filtered or sorted context plays as plain tracks and will not
            // report a context URI. Keep the assumed URI unless contradicted
            // by a poll taken since the request: one from before it still
            // tells the story from before, whatever device it describes.
            let contradicted = self.remote.as_ref().is_some_and(|snapshot| {
                snapshot.received_at > assumed.at
                    && snapshot.state.context.as_ref().is_some_and(|context| {
                        crate::link::canonical_context_uri(&context.uri) != assumed.uri
                    })
            });
            if held || self.remote_lags_local() || (!contradicted && self.believed_playing()) {
                return (!assumed.uri.is_empty()).then(|| assumed.uri.clone());
            }
        }
        remote
    }

    /// Whether the last poll names another song than this computer plays. It
    /// describes the past, however late it arrived, and its context with it:
    /// a playlist left for an album must not light up again (#1121).
    pub(super) fn remote_lags_local(&self) -> bool {
        let Some(track) = self.local.track.as_ref().filter(|_| self.local.is_active()) else {
            return false;
        };
        self.remote
            .as_ref()
            .and_then(|snapshot| snapshot.state.item.as_ref())
            .is_some_and(|item| item.uri() != track.uri)
    }

    /// Track shown as current, including a recent unconfirmed play request.
    pub fn current_track_uri(&self) -> Option<String> {
        if let Some(intent) = &self.intent_track
            && self.intent_held(intent)
        {
            return Some(intent.uri.clone());
        }
        self.now_playing().map(|now| now.uri)
    }

    /// Whether a row holding `uri` may show as the current song. A song
    /// started from a row marks that row alone in its own list; other copies
    /// of the song there are ordinary rows. Anywhere else, and once the
    /// remembered row no longer holds the song, every copy shows it, except
    /// in a playlist other than the one playing: the song is not playing
    /// from there (#1106).
    pub fn row_is_played_copy(&self, context: &RowContext, index: usize, uri: &str) -> bool {
        if let RowContext::Context { uri: list_uri, .. }
        | RowContext::View {
            context_uri: list_uri,
            ..
        } = context
            && list_uri.starts_with("spotify:playlist:")
            && self
                .playing_context_uri()
                .is_some_and(|playing| playing != *list_uri)
        {
            return false;
        }
        let Some(played) = self.played_row.as_ref().filter(|played| played.uri == uri) else {
            return true;
        };
        let applies = match context {
            RowContext::Context {
                uri: context_uri, ..
            } => {
                !played.view
                    && played.context == *context_uri
                    && self.context_row_holds(context_uri, played.index, uri) != Some(false)
            }
            RowContext::View {
                uris, context_uri, ..
            } => {
                played.view
                    && played.context == *context_uri
                    && uris
                        .get(played.index as usize)
                        .is_some_and(|held| held == uri)
            }
            RowContext::Uris(_) | RowContext::Queue => false,
        };
        !applies || played.index as usize == index
    }

    /// Whether the loaded playlist or Liked Songs row at `position` holds
    /// `uri`; `None` when that playlist row is not loaded or the context is
    /// neither. Liked Songs rows move as songs are liked and unliked
    /// elsewhere, and a row past the end has moved up: the list holds each
    /// song once, so marking every copy marks the one row.
    pub(super) fn context_row_holds(
        &self,
        context_uri: &str,
        position: u32,
        uri: &str,
    ) -> Option<bool> {
        if context_uri.ends_with(":collection") {
            let row = self.library.liked.at(position);
            return Some(row.is_some_and(|row| row.track.uri == uri));
        }
        let id = context_uri.strip_prefix("spotify:playlist:")?;
        let items = &self.playlist_pages.get(id)?.items;
        let row = items
            .items
            .get(position.checked_sub(items.base_offset)? as usize)?;
        Some(row.playable().is_some_and(|item| item.uri() == uri))
    }

    /// The server position to start a playlist row at, when its song sits in
    /// the loaded rows more than once: by URI, Spotify starts the first copy.
    /// Only a position known to be exact is used. The rows load from the
    /// start, the row holds the song, and every row before it is one both
    /// the Web API and librespot count (no missing or local entries).
    pub(super) fn repeated_row_position(
        &self,
        context_uri: &str,
        uri: &str,
        index: u32,
    ) -> Option<u32> {
        let id = context_uri.strip_prefix("spotify:playlist:")?;
        let items = &self.playlist_pages.get(id)?.items;
        if items.base_offset != 0 {
            return None;
        }
        let rows = &items.items;
        let row = rows.get(index as usize)?;
        let holds = |row: &crate::api::models::PlaylistItem| {
            row.playable().is_some_and(|item| item.uri() == uri)
        };
        let counted = |row: &crate::api::models::PlaylistItem| {
            !row.is_local
                && row.playable().is_some_and(|item| {
                    !item.uri().is_empty()
                        && !matches!(item, PlayableItem::Track(track) if track.is_local)
                })
        };
        let repeated = rows.iter().filter(|row| holds(row)).count() > 1;
        (holds(row) && repeated && rows[..index as usize].iter().all(counted)).then_some(index)
    }

    /// The song at server `position` of a loaded playlist, so a play started
    /// there by position still shows its song at once.
    pub(super) fn playlist_track_at(&self, context_uri: &str, position: u32) -> Option<String> {
        let id = context_uri.strip_prefix("spotify:playlist:")?;
        let items = &self.playlist_pages.get(id)?.items;
        let row = items
            .items
            .get(position.checked_sub(items.base_offset)? as usize)?;
        let item = row.playable()?;
        (!row.is_local
            && !item.uri().is_empty()
            && !matches!(item, PlayableItem::Track(track)
                if track.is_local || track.is_playable == Some(false)))
        .then(|| item.uri().to_string())
    }

    /// Shows a user-requested track until the responsible playback surface
    /// has had a chance to report what really started.
    pub(super) fn expect_track(&mut self, uri: String, position_ms: u32) {
        let confirmation = match self.target() {
            Target::Local => TrackConfirmation::Local,
            Target::Remote(_) => TrackConfirmation::Remote {
                after_poll: self.remote_poll_seq,
                mismatches: 0,
            },
        };
        self.previous_step = None;
        self.intent_track = Some(TrackIntent {
            uri,
            position_ms,
            at: Instant::now(),
            confirmation,
            previous_remote: None,
        });
    }

    /// Whether the song the user asked for is still shown over what a
    /// playback surface reports. It is for a few seconds, while a play
    /// waits for the engine, and for as long as this computer's engine is
    /// loading that very song: a load Spotify keeps waiting, for an audio
    /// key it refused, still ends in that song or in an error, never in the
    /// song before it (#1438).
    pub(super) fn intent_held(&self, intent: &TrackIntent) -> bool {
        intent.at.elapsed() < PLAYBACK_HOLD
            || self.queued_play.is_some()
            || (matches!(intent.confirmation, TrackConfirmation::Local)
                && self.local.loading
                && self.local.loading_uri.as_deref() == Some(intent.uri.as_str()))
    }

    /// The local engine is the playback authority. A real track change wins
    /// even when the queue's optimistic guess named a different track.
    pub(super) fn reconcile_local_track_intent(
        &mut self,
        track_changed: bool,
        reported: Option<&str>,
    ) {
        let settled = self.intent_track.as_ref().is_some_and(|intent| {
            matches!(intent.confirmation, TrackConfirmation::Local)
                && (track_changed || reported == Some(intent.uri.as_str()))
        });
        if settled {
            self.intent_track = None;
        }
    }

    /// A poll issued before the command cannot settle its intent. Spotify's
    /// first later answer may still describe the old track, so a mismatch is
    /// held and checked once more. On a slow speaker, the previous song may
    /// persist for the full hold before it counts as a mismatch.
    pub(super) fn reconcile_remote_track_intent(&mut self, poll: u64, reported: Option<&str>) {
        let mut settled = false;
        let mut recheck = false;
        if let Some(intent) = &mut self.intent_track
            && let TrackConfirmation::Remote {
                after_poll,
                mismatches,
            } = &mut intent.confirmation
            && poll > *after_poll
        {
            // While a speaker switches songs, repeated reports of its old
            // song (or no song at all) are still the same stale answer.
            let stale = intent.at.elapsed() < PLAYBACK_HOLD
                && intent
                    .previous_remote
                    .as_deref()
                    .is_some_and(|old| reported.is_none() || reported == Some(old));
            if reported == Some(intent.uri.as_str()) || (!stale && *mismatches > 0) {
                settled = true;
            } else {
                *after_poll = poll;
                if !stale {
                    *mismatches += 1;
                }
                recheck = true;
            }
        }
        if settled {
            self.intent_track = None;
        } else if recheck {
            self.remote_recheck_at = Some(Instant::now() + REMOTE_RECHECK);
        }
    }

    /// Playback state shown by the UI, including a recent local request.
    pub fn believed_playing(&self) -> bool {
        if let Some((playing, at)) = self.optimistic_playing
            && at.elapsed() < PLAYBACK_HOLD
        {
            return playing;
        }
        self.now_playing().is_some_and(|now| now.playing)
    }

    pub fn playing_context_shuffle(&self) -> bool {
        self.shuffle_wanted
    }

    /// Current item for menus, using cached track details when available.
    pub fn now_playing_item(&self) -> Option<PlayableItem> {
        let now = self.now_playing()?;
        if now.is_episode {
            return None;
        }
        // The cache answers by the Spotify track id, and a local file's id
        // is its URI's duration, so a hit only counts when it is this very
        // song; another file of the same length must not stand in.
        let cached = now
            .id
            .as_deref()
            .and_then(|id| self.track_cache.get(id))
            .filter(|cached| cached.answers_to(&now.uri));
        if let Some(track) = cached {
            return Some(PlayableItem::Track(track.clone()));
        }
        // The album and art go along, so a playlist row added from the
        // player bar shows them before Spotify returns the song.
        let images = [(&now.art_small, 64), (&now.art_url, 640)]
            .into_iter()
            .filter_map(|(url, width)| {
                Some(crate::api::models::Image {
                    url: url.clone()?,
                    width: Some(width),
                    height: Some(width),
                })
            })
            .collect();
        Some(PlayableItem::Track(Track {
            id: now.id.clone(),
            uri: now.uri.clone(),
            name: now.title.clone(),
            artists: now.artists.clone(),
            album: Some(Album {
                uri: now
                    .album_id
                    .as_ref()
                    .map(|id| format!("spotify:album:{id}"))
                    .unwrap_or_default(),
                id: now.album_id.clone().unwrap_or_default(),
                name: now.album_name.clone(),
                images,
                ..Album::default()
            }),
            duration_ms: now.duration_ms,
            ..Track::default()
        }))
    }

    pub fn now_playing(&self) -> Option<NowPlaying> {
        if let Some(now) = &self.frame_now {
            return Some(now.clone());
        }
        self.requested_track_preview()
            .or_else(|| self.now_playing_live())
            .or_else(|| self.resume_preview())
    }

    /// Eases the position shown for a song on another device onto the
    /// device's reports, which arrive late and in steps. This computer's
    /// player reports every move as it happens, so its clock shows as is.
    pub(super) fn ease_remote_clock(&mut self, now: &mut NowPlaying) {
        if now.local || now.resuming {
            self.shown_clock = None;
            return;
        }
        let at = Instant::now();
        let seek_at = self.pending_remote_position.map(|(_, sought)| sought);
        let intent = self.intent_track.as_ref();
        let intent_at = intent.map(|intent| intent.at);
        // A song asked of the device stays at its start until the device
        // has accepted it.
        let accepted = intent.is_none_or(|intent| {
            intent.uri != now.uri
                || self
                    .remote_started_at
                    .is_some_and(|started| started >= intent.at)
        });
        if !now.playing || !accepted {
            // Nothing runs yet. A clock kept from here would count the time
            // spent waiting or paused as played once the song goes on.
            self.shown_clock = None;
            return;
        }
        let mut position_ms = f64::from(now.position_ms);
        if let Some(clock) = &self.shown_clock
            && clock.uri == now.uri
            && (seek_at.is_none() || seek_at == clock.seek_at)
            && (intent_at.is_none() || intent_at == clock.intent_at)
        {
            position_ms = eased_position(clock, now.position_ms, at);
            if now.duration_ms > 0 {
                position_ms = position_ms.min(f64::from(now.duration_ms));
            }
            // Only the bar rounds: the clock keeps the fraction, so short
            // frames neither stall the easing nor fall behind real time.
            now.position_ms = position_ms.round() as u32;
        }
        self.shown_clock = Some(ShownClock {
            speed: self.playback_speed(now),
            uri: now.uri.clone(),
            position_ms,
            at,
            seek_at,
            intent_at,
        });
    }

    /// Keep the player bar on the same requested song as the playlist marker
    /// while the responsible playback surface catches up.
    pub(super) fn requested_track_preview(&self) -> Option<NowPlaying> {
        let intent = self.intent_track.as_ref()?;
        if !self.intent_held(intent) {
            return None;
        }
        let mut now = self.cached_track_preview(&intent.uri, intent.position_ms)?;
        let actual = self.now_playing_live();
        now.local = matches!(intent.confirmation, TrackConfirmation::Local);
        now.playing = match self.optimistic_playing {
            Some((playing, at)) if at.elapsed() < PLAYBACK_HOLD => playing,
            _ => self.queued_play.is_some() || actual.as_ref().is_some_and(|now| now.playing),
        };
        // Another device reports its new song a moment late. Its clock runs
        // from when it accepted the song, so the bar moves meanwhile.
        if now.playing
            && matches!(intent.confirmation, TrackConfirmation::Remote { .. })
            && let Some(started) = self.remote_started_at
            && started >= intent.at
        {
            let elapsed = started.elapsed().as_millis() as u64;
            let position = u64::from(intent.position_ms) + elapsed;
            now.position_ms = if now.duration_ms > 0 {
                position.min(u64::from(now.duration_ms)) as u32
            } else {
                position.min(u64::from(u32::MAX)) as u32
            };
        }
        now.loading = true;
        now.resuming = false;
        if let Some(actual) = actual {
            now.device_name = actual.device_name;
            now.device_kind = actual.device_kind;
            now.repeat = actual.repeat;
            now.volume_percent = actual.volume_percent;
            now.can_control = actual.can_control;
            now.can_set_volume = actual.can_set_volume;
        }
        Some(now)
    }

    /// What a device is actually playing, here or elsewhere.
    pub(super) fn now_playing_live(&self) -> Option<NowPlaying> {
        if self.local.is_active() && self.local_transfer_sequence != Some(self.local.track_sequence)
        {
            let track = self.local.track.as_ref()?;
            // The cache answers by the Spotify track id, the URI's last
            // segment. A local URI's last segment is a duration, so a hit
            // only counts when it is this very song; another file of the
            // same length must not stand in.
            let cached = util::uri_id(&track.uri)
                .and_then(|id| self.track_cache.get(id))
                .filter(|cached| cached.answers_to(&track.uri));
            // Playback already carries artist IDs. Keep those links available
            // while the Web API is loading (or its cached credits have no IDs).
            let artists = if track.artists.iter().any(|artist| artist.id.is_some()) {
                track.artists.clone()
            } else {
                cached
                    .map(|cached| cached.artists.clone())
                    .unwrap_or_else(|| track.artists.clone())
            };
            let playing = match self.optimistic_playing {
                Some((playing, at)) if at.elapsed() < PLAYBACK_HOLD => playing,
                _ => self.local.playback == Playback::Playing,
            };
            return Some(NowPlaying {
                local: true,
                device_name: None,
                device_kind: None,
                uri: track.uri.clone(),
                id: util::uri_id(&track.uri).map(str::to_string),
                title: track.title.clone(),
                subtitle: track.artist_names(),
                artists,
                album_name: track.album.clone(),
                album_id: cached
                    .and_then(|cached| cached.album.as_ref())
                    .map(|album| album.id.clone())
                    .filter(|id| !id.is_empty()),
                show_id: None,
                art_url: track.art_url.clone().or_else(|| self.local_art(&track.uri)),
                art_small: track
                    .art_small_url
                    .clone()
                    .or_else(|| track.art_url.clone())
                    .or_else(|| self.local_art(&track.uri)),
                duration_ms: track.duration_ms,
                position_ms: match self.pending_local_position {
                    Some((position, at)) if at.elapsed() < OPTIMISTIC_HOLD => {
                        if self.local.playback == Playback::Playing {
                            let speed = if track.is_episode {
                                u64::from(self.settings.podcast_speed)
                            } else {
                                100
                            };
                            let elapsed = (at.elapsed().as_millis() as u64 * speed / 100) as u32;
                            let limit = track.duration_ms.max(position);
                            position.saturating_add(elapsed).min(limit)
                        } else {
                            position
                        }
                    }
                    _ => self.local.position_now(),
                },
                playing,
                // `Playback` keeps reading `Playing` through a load so the
                // controls stay visible; the engine's own loading flag is
                // what the spinner follows.
                loading: self.local.loading,
                shuffle: self.shuffle_wanted,
                repeat: self.local.repeat,
                volume_percent: volume_to_percent(self.local.volume),
                can_control: true,
                can_set_volume: true,
                is_episode: track.is_episode,
                resuming: false,
            });
        }
        let remote = self.remote_fresh()?;
        // Ignore a remote snapshot for this device when the local engine has
        // no track. The snapshot may predate a local stop.
        if self.local_device_id.is_some()
            && remote
                .state
                .device
                .as_ref()
                .and_then(|device| device.id.as_deref())
                == self.local_device_id.as_deref()
        {
            return None;
        }
        let item = remote.state.item.as_ref()?;
        let device = remote.state.device.as_ref();
        let playing = match self.optimistic_playing {
            Some((playing, at)) if at.elapsed() < PLAYBACK_HOLD => playing,
            _ => remote.state.is_playing,
        };
        let position = match self.pending_remote_position {
            // A seek, or Previous back to the start, runs from where it
            // was asked while the device answers, as this computer's does.
            Some((position, at)) if at.elapsed() < OPTIMISTIC_HOLD => {
                if playing {
                    let elapsed = at.elapsed().as_millis() as u32;
                    let limit = item.duration_ms().max(position);
                    position.saturating_add(elapsed).min(limit)
                } else {
                    position
                }
            }
            _ => {
                let base = remote.state.progress_ms.unwrap_or(0);
                if remote.state.is_playing {
                    (base as u64 + remote.received_at.elapsed().as_millis() as u64)
                        .min(item.duration_ms() as u64) as u32
                } else {
                    base
                }
            }
        };
        let own_soloist = self.soloist_device_id.is_some()
            && self.soloist_device_id.as_deref() == device.and_then(|d| d.id.as_deref());
        let volume = if self.has_soloist_output_volume() && own_soloist {
            self.backend.soloist_output_volume.percent()
        } else if let Some(percent) = self.soloist_route_volume().filter(|_| own_soloist) {
            percent
        } else {
            match &self.pending_remote_volume {
                Some(pending) if pending.may_be_on(device) => pending.percent,
                _ => self
                    .settled_remote_volume
                    .as_ref()
                    .and_then(|settled| settled.shown_for(device))
                    .or_else(|| device.and_then(|device| device.volume_percent))
                    .unwrap_or(50),
            }
        };
        let (artists, album_name, album_id, show_id, is_episode) = match item {
            PlayableItem::Track(track) => (
                track.artists.clone(),
                track
                    .album
                    .as_ref()
                    .map(|album| album.name.clone())
                    .unwrap_or_default(),
                track.album.as_ref().map(|album| album.id.clone()),
                None,
                false,
            ),
            PlayableItem::Episode(episode) => (
                Vec::new(),
                episode
                    .show
                    .as_ref()
                    .map(|show| show.name.clone())
                    .unwrap_or_default(),
                None,
                episode.show.as_ref().map(|show| show.id.clone()),
                true,
            ),
        };
        Some(NowPlaying {
            local: false,
            device_name: device.map(|device| device.name.clone()),
            device_kind: device.map(|device| device.kind.clone()),
            uri: item.uri().to_string(),
            id: item.id().map(str::to_string),
            title: item.name().to_string(),
            subtitle: item.subtitle(),
            artists,
            album_name,
            album_id,
            show_id,
            art_url: self.item_image(item, 640),
            art_small: self.item_image(item, 64),
            duration_ms: item.duration_ms(),
            position_ms: position,
            playing,
            loading: false,
            shuffle: self.shuffle_wanted,
            repeat: self.remote_repeat(&remote.state.repeat_state),
            volume_percent: volume,
            // A restricted device is driven over the playback session's
            // Connect link instead, see `crate::sonos`.
            can_control: device.is_none_or(|device| !device.is_restricted || self.local_ready),
            can_set_volume: device.is_none_or(|device| {
                (!device.is_restricted || self.local_ready) && device.supports_volume != Some(false)
            }),
            is_episode,
            resuming: false,
        })
    }

    /// Last session's track, shown paused when no device is playing.
    pub(super) fn resume_preview(&self) -> Option<NowPlaying> {
        let uri = self.resume_track.as_deref()?;
        self.cached_track_preview(uri, self.resume_position_ms)
    }

    pub(super) fn cached_track_preview(&self, uri: &str, position_ms: u32) -> Option<NowPlaying> {
        // The cache answers by the Spotify track id, and a local URI's
        // id is its duration, so a hit only counts when it is this very
        // song; another file of the same length must not stand in.
        let track = self
            .track_cache
            .get(util::uri_id(uri)?)
            .filter(|cached| cached.answers_to(uri))?;
        Some(NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: uri.to_string(),
            id: track.id.clone(),
            title: track.name.clone(),
            subtitle: track.artist_names(),
            artists: track.artists.clone(),
            album_name: track
                .album
                .as_ref()
                .map(|album| album.name.clone())
                .unwrap_or_default(),
            album_id: track.album.as_ref().map(|album| album.id.clone()),
            show_id: None,
            art_url: track.image(640).map(str::to_string),
            art_small: track.image(64).map(str::to_string),
            duration_ms: track.duration_ms,
            position_ms: position_ms.min(track.duration_ms),
            playing: false,
            loading: false,
            shuffle: self.shuffle_wanted,
            repeat: self.local_repeat(),
            volume_percent: volume_to_percent(self.local.volume),
            can_control: true,
            can_set_volume: true,
            is_episode: false,
            resuming: true,
        })
    }

    /// The play request for `key` (a context or track URI) is still waiting
    /// for Spotify to react.
    pub fn play_pending(&self, key: &str) -> bool {
        self.pending_fresh() && self.pending_play_keys.iter().any(|k| k == key)
    }

    pub fn any_play_pending(&self) -> bool {
        self.pending_fresh() && !self.pending_play_keys.is_empty()
    }

    /// Puts the demo in the state of a restored song that is playing while
    /// another play waits for the engine, for the player bar's capture.
    #[cfg(feature = "demo")]
    pub(crate) fn demo_hold_play(&mut self) {
        let uri = self
            .now_playing()
            .map(|now| now.uri)
            .unwrap_or_else(|| "spotify:track:pending".into());
        self.queued_play = Some(PlayRequest::tracks(vec![uri.clone()]));
        self.set_play_pending(vec![uri]);
    }

    pub(super) fn pending_fresh(&self) -> bool {
        // A request queued behind a connecting engine stays pending for as
        // long as the engine may take; an ordinary request times out fast.
        // So does a Liked Songs play waiting for its songs.
        self.queued_play.is_some()
            || self.liked_play_wait.is_some()
            || self
                .pending_play_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(8))
    }

    pub(super) fn set_play_pending(&mut self, keys: Vec<String>) {
        self.pending_play_keys = keys;
        self.pending_play_at = Some(Instant::now());
    }

    pub(super) fn clear_play_pending(&mut self) {
        self.pending_play_keys.clear();
        self.pending_play_at = None;
    }

    /// A pause cancels a play still waiting for the engine, along with the
    /// preview that echoed it, so nothing starts when the engine connects.
    pub(super) fn cancel_queued_play(&mut self) {
        if self.queued_play.take().is_some() {
            self.intent_track = None;
            self.assumed_context = None;
            self.queue_start_pending = None;
            self.resume_load = None;
            self.soloist_resume = false;
            self.clear_play_pending();
        }
    }

    pub(super) fn on_now_playing_changed(&mut self) {
        // Queue consumption and saved session state follow confirmed playback,
        // not the song shown optimistically while a command is still pending.
        let Some(now) = self.now_playing_live() else {
            return;
        };
        // A context no longer holding the resumed song, as a playlist does
        // not hold the recommendation that followed it, starts at its first
        // song instead. Replace that with the song itself, before the saved
        // queue or the saved song learn of the detour (#856).
        if now.local
            && let Some((uri, position_ms)) = self.resume_load.take()
            && now.uri != uri
        {
            let mut request = PlayRequest::tracks(vec![uri]);
            request.position_ms = position_ms;
            self.play_request(request, false);
            return;
        }
        let same_uri = self.last_now_playing_uri.as_deref() == Some(now.uri.as_str());
        let new_occurrence =
            now.local && self.last_now_playing_sequence != self.local.track_sequence;
        if same_uri && !new_occurrence {
            return;
        }
        // A new track is a new resume point.
        self.session_dirty = true;
        let queue_already_updated =
            self.queue_start_pending.take().as_ref() == Some(&self.target());
        let repeating = same_uri && new_occurrence && now.repeat == RepeatMode::Track;
        // Restore the saved queue only when the remembered track resumes.
        if !self.resume_queue.is_empty() {
            let queued = std::mem::take(&mut self.resume_queue);
            self.session_dirty = true;
            let soloist = std::mem::take(&mut self.resume_on_soloist) && self.targets_own_soloist();
            let device_id = if soloist {
                self.soloist_device_id.clone()
            } else {
                self.local_device_id.clone()
            };
            if (now.local || soloist) && self.resume_track.as_deref() == Some(now.uri.as_str()) {
                for uri in queued {
                    if soloist && uri.starts_with(LOCAL_URI_PREFIX) {
                        // Soloist cannot play local files.
                        continue;
                    }
                    self.manual_queue.push(uri.clone());
                    // Spotify's queue refuses local files; the engine
                    // queues them itself.
                    if uri.starts_with(LOCAL_URI_PREFIX) {
                        self.backend.player(PlayerCommand::AddToQueue(uri));
                        continue;
                    }
                    self.backend.api(ApiRequest::AddToQueue {
                        uri,
                        device_id: device_id.clone(),
                        label: String::new(),
                    });
                }
            }
        }
        // A context load can start the same song as the manual queue's head
        // without consuming that queued copy. Explicit skips have already
        // consumed their rows; only an unrequested advance consumes one here.
        if !queue_already_updated && !repeating {
            self.consume_manual_queue_head(&now.uri);
        }
        if !queue_already_updated
            && !repeating
            && let Loadable::Loaded(queue) = &mut self.queue
        {
            let accounted = queue
                .currently_playing
                .as_ref()
                .is_some_and(|item| item.uri() == now.uri)
                && !(same_uri && new_occurrence);
            if !accounted
                && queue
                    .queue
                    .first()
                    .is_some_and(|item| item.uri() == now.uri)
            {
                let item = queue.queue.remove(0);
                queue.currently_playing = Some(item);
            }
        }
        self.last_now_playing_uri = Some(now.uri.clone());
        if now.local {
            self.last_now_playing_sequence = self.local.track_sequence;
        }
        self.resume_context = self.playing_context_uri();
        self.resume_track = Some(now.uri.clone());
        self.resume_position_ms = 0;
        if now.local
            && !now.is_episode
            && let Some(id) = &now.id
            // A song cached without its album still needs its details, or
            // the title has no album to open.
            && self
                .track_cache
                .get(id)
                .is_none_or(lacks_album)
            && self.track_requests.insert(id.clone())
        {
            self.backend.api(ApiRequest::Track { id: id.clone() });
        }
        self.request_contains(vec![now.uri.clone()]);
        if let Some(url) = now.art_small.or(now.art_url) {
            self.tint_for(Some(&url));
        }
        if matches!(self.page(), Page::Queue) || self.show_queue_panel {
            self.refresh_queue(true);
        }
        if self.show_lyrics_panel || self.lyrics_fullscreen.is_some() {
            // Fullscreen shows lyrics without the panel flag when the
            // queue column is open; a track change must refresh them.
            self.request_lyrics();
        }
    }

    /// When to poll for a change Spotify pushed: after a pending poll
    /// completes, and at least [`REMOTE_PUSH_SPACING`] after its start. The
    /// response wakes the app, so waiting for it needs no push timer.
    pub(super) fn remote_push_due(&self) -> Option<Instant> {
        if !self.is_connected() || self.offline || self.remote_poll_pending {
            return None;
        }
        let pushed = self.remote_pushed_at?;
        Some(pushed.max(self.remote_polled_at + REMOTE_PUSH_SPACING))
    }
}

#[cfg(test)]
mod tests;
