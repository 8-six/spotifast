//! The librespot engine's life: connecting, reconnecting, stalls and handing over the player.

use super::*;

// Leave time for access-point retries plus resolver and authentication work.
pub(super) const ENGINE_CONNECT_TIMEOUT: Duration = Duration::from_secs(75);

pub(super) const RECONNECT_WINDOW: Duration = Duration::from_secs(600);

pub(super) const RECONNECT_LIMIT: usize = 6;

/// Stalled playback reconnects its session at most this often in
/// `RECONNECT_WINDOW` (#999), counting only reconnects after which the song
/// did not play again. After that the player is left to give up on the
/// song as librespot does, rather than reconnecting for a network that is
/// only slow.
pub(super) const STALL_RECOVERY_LIMIT: usize = 3;

/// However many of them worked, stalled playback reconnects at most this
/// often in `STALL_TOTAL_WINDOW`: a route that lets the session back but
/// never the audio would otherwise reconnect forever.
pub(super) const STALL_TOTAL_LIMIT: usize = 6;

pub(super) const STALL_TOTAL_WINDOW: Duration = Duration::from_secs(30 * 60);

/// How long a session ended for stalled playback has to notice it ended. A
/// session stuck on a request through the dead connection may not notice
/// at all; then the engine is replaced outright.
pub(super) const STALLED_SESSION_GRACE: Duration = Duration::from_secs(5);

/// Seconds between background attempts to bring the engine back with the
/// saved playback grant after a connection failure that was not a rejected
/// grant (#818). The last delay repeats, so a session lost overnight comes
/// back on its own at the cost of one connection attempt every ten minutes.
pub(super) const ENGINE_RETRY_DELAYS: [u64; 6] = [5, 15, 60, 120, 300, 600];

pub(super) async fn connect_engine_with_deadline<F: std::future::Future>(
    connect: F,
) -> Result<F::Output, tokio::time::error::Elapsed> {
    tokio::time::timeout(ENGINE_CONNECT_TIMEOUT, connect).await
}

/// True when the session has already dropped this many times in the window,
/// so another reconnect would only flap. Callers that still reconnect must
/// push `now` themselves.
pub(super) fn session_drops_exhausted(reconnects: &mut Vec<Instant>, now: Instant) -> bool {
    reconnects.retain(|attempt| now.duration_since(*attempt) < RECONNECT_WINDOW);
    reconnects.len() >= RECONNECT_LIMIT
}

/// Whether stalled playback may reconnect its session now, counting it
/// when it may: in `failed`, from which a recovery that worked is taken
/// back, and in `total`, from which nothing is.
pub(super) fn stall_recovery_allowed(
    failed: &mut Vec<Instant>,
    total: &mut Vec<Instant>,
    now: Instant,
) -> bool {
    failed.retain(|at| now.duration_since(*at) < RECONNECT_WINDOW);
    total.retain(|at| now.duration_since(*at) < STALL_TOTAL_WINDOW);
    if failed.len() >= STALL_RECOVERY_LIMIT || total.len() >= STALL_TOTAL_LIMIT {
        return false;
    }
    failed.push(now);
    total.push(now);
    true
}

/// Record a replacement requested while a connection attempt is still in
/// flight. The finished attempt must be discarded and immediately retried
/// with the newest config instead of installing stale state.
pub(super) fn defer_engine_replace(engine_busy: bool, restart_pending: &mut bool) -> bool {
    if engine_busy {
        *restart_pending = true;
    }
    engine_busy
}

impl Worker {
    pub(super) async fn stop_soloist(&mut self) {
        self.soloist_generation += 1;
        if let Some(soloist) = self.soloist.take() {
            soloist.stop().await;
        }
    }

    pub(super) fn engine_notify(&self) -> crate::player::Notify {
        let events = self.events.clone();
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        let lease = self.credentials.lease(CredentialSlot::Playback);
        let downloads = self.downloads.queue.clone();
        Arc::new(move |event| {
            if !lease.current() {
                return;
            }
            match event {
                EngineEvent::State(state) => {
                    // Downloads wait while a song is loading.
                    downloads.set_player_busy(state.loading);
                    let _ = events.send(Event::Local(Box::new(state)));
                    waker.wake();
                }
                EngineEvent::SessionEnded => {
                    let _ = commands.send(Command::Reconnect);
                }
                EngineEvent::Stalled => {
                    let _ = commands.send(Command::PlaybackStalled);
                }
                EngineEvent::AudioDevice { name, id } => {
                    let _ = events.send(Event::AudioDeviceFound { name, id });
                    waker.wake();
                }
                EngineEvent::RemoteTakeover { from, device } => {
                    let _ = events.send(Event::RemoteTakeover { from, device });
                    waker.wake();
                }
                EngineEvent::LocalHistory(history) => {
                    let _ = events.send(Event::LocalHistory(history));
                }
                EngineEvent::RemoteChanged => {
                    let _ = events.send(Event::RemoteChanged);
                    waker.wake();
                }
                EngineEvent::RemoteVolume { device_id, volume } => {
                    let _ = events.send(Event::RemoteVolume { device_id, volume });
                    waker.wake();
                }
            }
        })
    }

    /// Bring the engine up from a credential stored by a previous playback
    /// authorization, if there is one. Silent when there is nothing to resume.
    pub(super) fn resume_engine(&mut self) {
        if !self.signed_in
            || self.engine.is_some()
            || self.engine_busy
            || self.premium == Some(false)
        {
            return;
        }
        let credentials = self
            .pending_playback_grant
            .clone()
            .or_else(|| self.playback_grant.clone());
        if let Some(credentials) = credentials {
            if !self.network_reachable {
                self.waiting_for_network = true;
                self.emit(Event::Playback(LocalPlayback::WaitingForNetwork));
                return;
            }
            if credentials.username.as_deref()
                != self.api.account().as_ref().map(|account| account.as_str())
            {
                self.pending_playback_grant = None;
                self.emit(Event::Playback(LocalPlayback::Failed(
                    "Stored playback belongs to another Spotify account. Enable playback again."
                        .into(),
                )));
                return;
            }
            self.connect_engine(credentials);
        }
    }

    /// Replace the engine after a user-initiated change (audio settings or
    /// an HTTP proxy). Does not count toward the drop limiter: flipping a
    /// setting is not the session falling over.
    pub(super) fn replace_engine(&mut self) {
        if !self.signed_in {
            return;
        }
        // New audio settings take effect now, even when the replacement
        // waits for a connection in flight.
        self.stop_kept_player();
        if defer_engine_replace(self.engine_busy, &mut self.engine_restart_pending) {
            return;
        }
        self.take_engine_for_resume();
        self.resume_engine();
    }

    /// Starts clearing cached audio on the disk worker and goes back to the
    /// commands: a slow disk must not hold up the player. A new engine opens
    /// a cache of its own, so `connect_engine` waits for the clear to finish.
    pub(super) fn start_audio_cache_clear(&mut self) {
        if self.audio_cache_clearing {
            return;
        }
        // A connecting engine has a cache of its own that this worker cannot
        // yet reach. A carried player can still be using its former session's
        // cache. Wait until there is one owner whose accounting we can update.
        if self.engine_busy
            || self.kept_player.is_some()
            || self.engine.as_ref().is_some_and(|engine| engine.carrying())
        {
            self.emit(Event::AudioCacheCleared(Err(
                crate::storage::ClearAudioError::Reconnecting,
            )));
            return;
        }
        let cache = self.engine.as_ref().and_then(|engine| {
            engine
                .session()
                .cache()
                .filter(|cache| {
                    cache
                        .file_path(librespot_core::file_id::FileId::from_raw(&[0; 20]))
                        .is_some()
                })
                .cloned()
        });
        let root = self.dirs.audio_cache_dir();
        let downloads = self.dirs.downloads_audio_dir();
        let commands = self.commands.clone();
        self.audio_cache_clearing = true;
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                crate::storage::clear_audio(&root, cache.as_deref(), &downloads)
            })
            .await
            .unwrap_or_else(|error| {
                Err(crate::storage::ClearAudioError::Failed(error.to_string()))
            });
            let _ = commands.send(Command::AudioCacheClearFinished(result));
        });
    }

    /// Reconnect the engine after its session dropped on its own. Whatever
    /// was playing comes back at the same spot on the new session, so a
    /// dropped connection is a pause of a few seconds rather than silence.
    /// Six drops in ten minutes stop the loop so a flapping session cannot
    /// sit there reconnecting forever.
    pub(super) fn reconnect_engine(&mut self) {
        if !self.signed_in {
            return;
        }
        if self.engine_busy {
            return;
        }
        if !self.network_reachable {
            self.take_engine_keeping_player();
            self.waiting_for_network = true;
            self.emit(Event::Playback(LocalPlayback::WaitingForNetwork));
            return;
        }
        let now = Instant::now();
        if session_drops_exhausted(&mut self.reconnects, now) {
            self.take_engine_for_resume();
            self.resume = None;
            self.emit(Event::Playback(LocalPlayback::Failed(
                "Local playback keeps dropping. Re-enable it from Settings.".into(),
            )));
            return;
        }
        self.reconnects.push(now);
        log::info!(
            "local playback session ended; reconnecting ({} of {RECONNECT_LIMIT} in ten minutes)",
            self.reconnects.len()
        );
        self.take_engine_keeping_player();
        self.resume_engine();
    }

    /// The player went quiet while it played or loaded: its audio stopped
    /// arriving, typically through a connection the network change, sleep
    /// or VPN left dead while the session still looks alive (#999). The
    /// session is ended as if it had dropped, so the usual reconnect keeps
    /// the queue and the player, and the pickup loads the song again where
    /// it got to. A stall during a reconnect needs nothing here: that
    /// reconnect's pickup loads it again.
    pub(super) fn on_playback_stalled(&mut self) {
        if !self.signed_in || self.engine_busy {
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        if !engine.stalled() {
            return;
        }
        if std::mem::take(&mut self.stall_pickup) && engine.take_recovered() {
            // Sound played after the last recovery: it worked, and does not
            // count against this one.
            self.stall_recoveries.pop();
        }
        if !stall_recovery_allowed(
            &mut self.stall_recoveries,
            &mut self.stall_total,
            Instant::now(),
        ) {
            log::warn!("local playback stalled again; leaving the song to the player");
            return;
        }
        log::info!(
            "local playback stalled; reconnecting the session ({} of {STALL_RECOVERY_LIMIT} in ten minutes)",
            self.stall_recoveries.len()
        );
        engine.end_stalled_session();
        self.stall_pickup = true;
        let attempt = self.engine_attempt;
        let commands = self.commands.clone();
        tokio::spawn(async move {
            tokio::time::sleep(STALLED_SESSION_GRACE).await;
            let _ = commands.send(Command::StalledSessionCheck { attempt });
        });
    }

    /// The session ended for stalled playback is still the engine's: its
    /// Spirc is stuck on a request through the dead connection and never
    /// noticed. The engine is replaced the way a dropped one is, keeping
    /// its player, so the stalled song is still picked up.
    pub(super) fn check_stalled_session(&mut self, attempt: u64) {
        if attempt != self.engine_attempt || !self.signed_in || self.engine_busy {
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        log::warn!("the stalled session did not end; replacing it");
        engine.close_session();
        self.reconnects.push(Instant::now());
        self.take_engine_keeping_player();
        self.resume_engine();
    }

    /// Try the saved grant again after a backoff. Each failure in a row
    /// waits longer, up to the last of `ENGINE_RETRY_DELAYS`.
    pub(super) fn schedule_engine_retry(&mut self) {
        let delay = ENGINE_RETRY_DELAYS[self.engine_retries.min(ENGINE_RETRY_DELAYS.len() - 1)];
        self.engine_retries += 1;
        self.engine_retry_generation += 1;
        let generation = self.engine_retry_generation;
        log::info!("local playback connection failed; trying again in {delay}s");
        let commands = self.commands.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(delay)).await;
            let _ = commands.send(Command::RetryEngine { generation });
        });
    }

    pub(super) fn cancel_engine_retry(&mut self) {
        self.engine_retries = 0;
        self.engine_retry_generation += 1;
    }

    /// A scheduled retry is due. It runs quietly: the error already shown
    /// stays until the engine is back, and network reachability still
    /// decides whether to connect at all.
    pub(super) fn retry_engine(&mut self, generation: u64) {
        if generation != self.engine_retry_generation
            || !self.signed_in
            || self.engine.is_some()
            || self.engine_busy
            || self.cancel_signin.is_some()
            || self.playback_grant.is_none()
        {
            return;
        }
        if self.network_reachable {
            self.engine_retry_quiet = true;
        }
        self.resume_engine();
        if !self.engine_busy {
            self.engine_retry_quiet = false;
        }
    }

    /// Keeps the level being heard for the next engine, and lets what the
    /// engine was heard at go with it, so a level from an engine that is
    /// gone never overrides a setting that arrives after it.
    pub(super) fn carry_volume(&mut self) {
        if let Some(heard) = self.heard.take() {
            self.engine_config.initial_volume = heard.level();
        }
    }

    /// Takes the engine down and keeps what its replacement picks up: the
    /// playback, and the level being heard. A session that drops on its own
    /// comes back at the level it was heard at, not at the level the app
    /// launched with.
    pub(super) fn take_engine_for_resume(&mut self) {
        self.stop_kept_player();
        self.resume_verify = None;
        self.album_type_lookup.requeue_active_for_new_engine();
        self.playlist_header_lookup.requeue_active_for_new_engine();
        self.carry_volume();
        if let Some(engine) = self.engine.take() {
            self.resume = engine.resume_point();
            engine.shutdown();
        }
    }

    /// Takes down an engine whose session dropped, keeping its player: the
    /// song plays on from what it has fetched while the next engine
    /// connects, and that engine takes the player over (#268).
    pub(super) fn take_engine_keeping_player(&mut self) {
        self.resume_verify = None;
        self.album_type_lookup.requeue_active_for_new_engine();
        self.playlist_header_lookup.requeue_active_for_new_engine();
        self.carry_volume();
        if let Some(engine) = self.engine.take() {
            // A replacement that dropped before picking the song up has no
            // playback of its own to give: the first pickup stands.
            if !engine.carrying() || self.resume.is_none() {
                self.resume = engine.resume_point();
            }
            self.kept_player = Some(engine.keep_player());
        }
    }

    /// Stops the song a dropped session left playing, when no engine is
    /// going to pick it up.
    pub(super) fn stop_kept_player(&mut self) {
        if let Some(player) = self.kept_player.take() {
            player.stop();
        }
    }

    /// Spawn an engine connection so a slow or hung librespot handshake can
    /// never block the command loop (this was the cause of the app freezing
    /// on "Connecting to Spotify"). Reusable credentials stay in memory until
    /// this worker receives the connected engine and persists them securely.
    pub(super) fn connect_engine(&mut self, credentials: Credentials) {
        if let Err(error) = self.http.client() {
            self.pending_playback_grant = None;
            self.emit(Event::Playback(LocalPlayback::Failed(error)));
            return;
        }
        if self.engine_busy {
            return;
        }
        if self.premium == Some(false) {
            self.pending_playback_grant = None;
            self.emit(Event::Playback(LocalPlayback::Failed(
                PREMIUM_NEEDED.into(),
            )));
            return;
        }
        self.pending_playback_grant = Some(credentials.clone());
        if self.audio_cache_clearing {
            // The cache a new engine opens counts what is on disk, so it
            // waits for the clear; finishing resumes from the pending grant.
            if !self.engine_retry_quiet {
                self.emit(Event::Playback(LocalPlayback::Connecting));
            }
            return;
        }
        self.cancel_signin = None;
        self.engine_busy = true;
        self.engine_attempt = self.engine_attempt.wrapping_add(1);
        let attempt = self.engine_attempt;
        if !self.engine_retry_quiet {
            self.emit(Event::Playback(LocalPlayback::Connecting));
        }
        let lease = self.credentials.lease(CredentialSlot::Playback);
        let config = self.engine_config.clone();
        let proxy = config.proxy.librespot_url();
        self.engine_proxy = proxy.clone();
        let notify = self.engine_notify();
        let kept = self.kept_player.clone();
        let events = self.events.clone();
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        let session_generation = self.album_type_lookup.session_generation;
        tokio::spawn(async move {
            let cache = match config.open_cache() {
                Ok(cache) => cache,
                Err(error) => {
                    let _ = commands.send(Command::EngineConnected {
                        lease: lease.clone(),
                        session_generation,
                        engine: Box::new(None),
                        error: Some(error.to_string()),
                        attempt,
                    });
                    return;
                }
            };
            let connect_outcome = connect_engine_with_deadline(Engine::connect(
                &config,
                proxy,
                credentials,
                cache,
                notify,
                kept,
            ))
            .await;
            let outcome = match connect_outcome {
                Ok(Ok(engine)) => Command::EngineConnected {
                    lease: lease.clone(),
                    session_generation,
                    engine: Box::new(Some(engine)),
                    error: None,
                    attempt,
                },
                Ok(Err(error)) => {
                    log::error!("engine connect failed: {error:#}");
                    Command::EngineConnected {
                        lease: lease.clone(),
                        session_generation,
                        engine: Box::new(None),
                        error: Some(friendly_connect_error(&error)),
                        attempt,
                    }
                }
                Err(_) => Command::EngineConnected {
                    lease: lease.clone(),
                    session_generation,
                    engine: Box::new(None),
                    error: Some("Connecting to Spotify timed out".into()),
                    attempt,
                },
            };
            let _ = commands.send(outcome);
            let _ = events;
            waker.wake();
        });
    }

    pub(super) fn on_engine_connected(
        &mut self,
        session_generation: u64,
        engine: Option<Engine>,
        error: Option<String>,
        attempt: u64,
    ) {
        if !self.signed_in || session_generation != self.album_type_lookup.session_generation {
            if let Some(engine) = engine {
                engine.shutdown();
            }
            return;
        }
        if attempt != self.engine_attempt {
            if let Some(engine) = engine {
                // A newer attempt carries the same song on.
                if engine.carrying() && self.kept_player.is_some() {
                    engine.close_session();
                } else {
                    engine.shutdown();
                }
            }
            return;
        }
        self.engine_busy = false;
        if std::mem::take(&mut self.engine_restart_pending) {
            if let Some(engine) = engine {
                engine.shutdown();
            }
            // Keep `resume`: it belongs to the engine which was replaced,
            // not to this stale attempt. The newest config is already stored.
            self.resume_engine();
            self.start_prerelease();
            return;
        }
        let quiet = std::mem::take(&mut self.engine_retry_quiet);
        let authorize_if_rejected = std::mem::take(&mut self.authorize_if_rejected);
        match engine {
            Some(engine) => {
                self.waiting_for_network = false;
                self.pending_playback_grant = None;
                self.cancel_engine_retry();
                if let Some(grant) = engine.credentials() {
                    if !playback_account_matches(&grant, self.api.account()) {
                        engine.shutdown();
                        self.fail_waiting_prerelease("Playback was authorized for another Spotify account. Enable playback again with the signed-in account.");
                        self.emit(Event::Playback(LocalPlayback::Failed("Playback was authorized for another Spotify account. Enable playback again with the signed-in account.".into())));
                        return;
                    }
                    self.playback_grant = Some(grant.clone());
                    let lease = self.credentials.lease(CredentialSlot::Playback);
                    let notice = self.storage_notice(lease.clone());
                    let pending = lease.save(StoredGrant::Playback(grant));
                    tokio::spawn(async move {
                        if let Err(error) = pending.await {
                            notice(error);
                        }
                    });
                }
                let device_id = engine.device_id().to_string();
                // The engine plays the kept song on now.
                self.kept_player = None;
                let engine = Arc::new(engine);
                self.heard = Some(engine.heard());
                if let Some(spec) = self.resume.take() {
                    // Delay resume until Spirc finishes registering. An early
                    // load can return 400 and leave playback stopped. Verify
                    // the load and retry if needed.
                    self.resume_verify = Some((spec, 0));
                    self.schedule_resume_check(1_500);
                }
                self.engine = Some(engine);
                self.share_session();
                self.start_rootlist();
                self.reconnects.clear();
                self.emit(Event::Playback(LocalPlayback::Ready { device_id }));
                self.start_album_type_lookup();
                self.start_audiobook_lookup();
                self.start_playlist_header_lookup();
                self.start_radio();
                self.start_prerelease();
            }
            None => {
                if !self.network_reachable {
                    self.waiting_for_network = true;
                    self.emit(Event::Playback(LocalPlayback::WaitingForNetwork));
                } else if self.waiting_for_network
                    && !is_terminal_credential_error(error.as_deref())
                {
                    self.waiting_for_network = false;
                    let now = Instant::now();
                    if session_drops_exhausted(&mut self.reconnects, now) {
                        self.pending_playback_grant = None;
                        self.resume = None;
                        self.stop_kept_player();
                        let message = "Local playback keeps dropping. Re-enable it from Settings.";
                        self.fail_waiting_prerelease(message);
                        self.emit(Event::Playback(LocalPlayback::Failed(message.into())));
                    } else {
                        self.reconnects.push(now);
                        self.resume_engine();
                    }
                } else if authorize_if_rejected && is_rejected_grant(error.as_deref()) {
                    // The user asked for playback and the saved grant no
                    // longer works: ask Spotify for a new one.
                    self.waiting_for_network = false;
                    self.pending_playback_grant = None;
                    self.resume = None;
                    self.stop_kept_player();
                    self.authorize_playback_in_browser();
                } else {
                    self.waiting_for_network = false;
                    self.pending_playback_grant = None;
                    let message = error.unwrap_or_else(|| "Local playback is unavailable".into());
                    self.fail_waiting_prerelease(&message);
                    // A dropped or reset connection is not a rejected grant:
                    // keep trying the saved one in the background (#818).
                    let retrying = self.playback_grant.is_some()
                        && !is_terminal_credential_error(Some(&message));
                    if retrying {
                        self.schedule_engine_retry();
                    }
                    // A song still playing out a dropped session carries on
                    // through the retries, and the engine that connects
                    // picks it up (#268). Anything else is forgotten.
                    if !(retrying && self.kept_player.as_ref().is_some_and(KeptPlayer::has_song)) {
                        self.resume = None;
                        self.stop_kept_player();
                    }
                    if !quiet {
                        self.emit(Event::Playback(LocalPlayback::Failed(message)));
                    }
                }
            }
        }
    }
}
