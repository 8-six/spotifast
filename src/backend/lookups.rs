//! Lookups over the playback session: rootlist, album types, audiobooks, headers, radio, names, counts, lyrics and search.

use super::*;

pub(super) const PREMIUM_NEEDED: &str = "Local playback needs Spotify Premium.";

pub(super) const ALBUM_TYPE_TIMEOUT: Duration = Duration::from_secs(30);

// Releases waiting for an EP check, beside the batch being read: four
// batches. More than that arrive only faster than the session answers, and
// keep their Single label.
pub(super) const MAX_PENDING_ALBUM_TYPES: usize = 200;

/// Albums one metadata read types at once.
pub(super) const ALBUM_TYPE_BATCH: usize = 50;

// Saved shows asked about in one extended-metadata request.
pub(super) const AUDIOBOOK_BATCH: usize = 50;

/// How long resolving a radio station and its songs may take.
pub(super) const RADIO_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AlbumTypeRequest {
    pub(super) uris: Vec<String>,
    pub(super) session_generation: u64,
    pub(super) engine_generation: u64,
}

/// Each asked album's type from one batched answer: an album the answer
/// leaves out is unavailable, and a failed batch fails every album in it.
pub(super) fn album_type_results(
    uris: Vec<String>,
    result: Result<HashMap<String, bool>, String>,
) -> Vec<(String, Result<bool, String>)> {
    uris.into_iter()
        .map(|uri| {
            let answer = match &result {
                Ok(types) => types
                    .get(&uri)
                    .copied()
                    .ok_or_else(|| "album metadata unavailable".to_string()),
                Err(error) => Err(error.clone()),
            };
            (uri, answer)
        })
        .collect()
}

/// Albums waiting for the streaming session to say whether they are EPs.
/// One batched metadata read answers up to `ALBUM_TYPE_BATCH` of them at a
/// time; a batch still running when its engine is replaced goes back to the
/// front of the queue for the new one.
#[derive(Default)]
pub(super) struct AlbumTypeLookup {
    pub(super) session_generation: u64,
    pub(super) engine_generation: u64,
    pub(super) pending: VecDeque<String>,
    pub(super) seen: HashSet<String>,
    pub(super) active: Option<AlbumTypeRequest>,
}

impl AlbumTypeLookup {
    pub(super) fn enqueue(&mut self, signed_in: bool, premium: Option<bool>, uris: Vec<String>) {
        if !signed_in || premium == Some(false) {
            return;
        }
        for uri in uris {
            if self.pending.len() >= MAX_PENDING_ALBUM_TYPES {
                break;
            }
            if self.seen.insert(uri.clone()) {
                self.pending.push_back(uri);
            }
        }
    }

    pub(super) fn next(&mut self) -> Option<AlbumTypeRequest> {
        if self.active.is_some() {
            return None;
        }
        if self.pending.is_empty() {
            return None;
        }
        let count = self.pending.len().min(ALBUM_TYPE_BATCH);
        let request = AlbumTypeRequest {
            uris: self.pending.drain(..count).collect(),
            session_generation: self.session_generation,
            engine_generation: self.engine_generation,
        };
        self.active = Some(request.clone());
        Some(request)
    }

    pub(super) fn finish(&mut self, request: &AlbumTypeRequest) -> bool {
        if self.active.as_ref() != Some(request) {
            return false;
        }
        self.active = None;
        true
    }

    pub(super) fn retire_engine(&mut self) {
        self.engine_generation = self.engine_generation.wrapping_add(1);
        self.active = None;
    }

    pub(super) fn requeue_active_for_new_engine(&mut self) {
        self.engine_generation = self.engine_generation.wrapping_add(1);
        if let Some(request) = self.active.take() {
            for uri in request.uris.into_iter().rev() {
                self.pending.push_front(uri);
            }
        }
    }

    pub(super) fn clear_engine_work(&mut self) {
        self.retire_engine();
        self.pending.clear();
        self.seen.clear();
    }

    pub(super) fn reset_session(&mut self) {
        self.session_generation = self.session_generation.wrapping_add(1);
        self.clear_engine_work();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PlaylistHeaderRequest {
    pub(super) id: String,
    pub(super) session_generation: u64,
    pub(super) engine_generation: u64,
}

/// Library playlists waiting for the streaming session to read their
/// headers, read one at a time. A read still running when its engine is
/// replaced goes back to the front of the queue for the new engine, and its
/// answer from the retired one is ignored.
#[derive(Default)]
pub(super) struct PlaylistHeaderLookup {
    pub(super) engine_generation: u64,
    pub(super) pending: VecDeque<String>,
    pub(super) active: Option<PlaylistHeaderRequest>,
}

impl PlaylistHeaderLookup {
    pub(super) fn enqueue(&mut self, ids: Vec<String>) {
        for id in ids {
            let active = self.active.as_ref().is_some_and(|request| request.id == id);
            if !active && !self.pending.contains(&id) {
                self.pending.push_back(id);
            }
        }
    }

    pub(super) fn next(&mut self, session_generation: u64) -> Option<PlaylistHeaderRequest> {
        if self.active.is_some() {
            return None;
        }
        let request = PlaylistHeaderRequest {
            id: self.pending.pop_front()?,
            session_generation,
            engine_generation: self.engine_generation,
        };
        self.active = Some(request.clone());
        Some(request)
    }

    pub(super) fn finish(&mut self, request: &PlaylistHeaderRequest) -> bool {
        if self.active.as_ref() != Some(request) {
            return false;
        }
        self.active = None;
        true
    }

    pub(super) fn requeue(&mut self, id: String) {
        if !self.pending.contains(&id) {
            self.pending.push_front(id);
        }
    }

    pub(super) fn requeue_active_for_new_engine(&mut self) {
        self.engine_generation = self.engine_generation.wrapping_add(1);
        if let Some(request) = self.active.take() {
            self.requeue(request.id);
        }
    }

    pub(super) fn clear_engine_work(&mut self) {
        self.engine_generation = self.engine_generation.wrapping_add(1);
        self.active = None;
        self.pending.clear();
    }
}

impl Worker {
    /// Keeps downloads on the session the player uses. Every change to it
    /// is followed by a command, such as the engine saying it connected.
    pub(super) fn share_session(&mut self) {
        let session = self.engine.as_ref().map(|engine| engine.session().clone());
        let had = self.downloads.source.set_session(session);
        if had != self.engine.is_some() {
            self.downloads.queue.wake();
        }
    }

    pub(super) fn fetch_rootlist(&mut self) {
        if !self.signed_in {
            return;
        }
        self.rootlist_pending = true;
        self.start_rootlist();
    }

    pub(super) fn start_rootlist(&mut self) {
        let fetch = self.engine.clone().map(|engine| async move {
            engine
                .rootlist()
                .await
                .map_err(|error| format!("{error:#}"))
        });
        self.start_pending_rootlist(fetch);
    }

    // Keep the read injectable so startup ordering can be tested without
    // authenticating a real playback engine or using an account's folders.
    pub(super) fn start_pending_rootlist(
        &mut self,
        fetch: Option<
            impl std::future::Future<Output = Result<crate::player::Rootlist, String>> + Send + 'static,
        >,
    ) {
        if !self.signed_in || !self.rootlist_pending {
            return;
        }
        let Some(fetch) = fetch else {
            return;
        };
        self.rootlist_pending = false;
        let commands = self.commands.clone();
        let mut session = self.session.subscribe();
        let generation = *session.borrow_and_update();
        tokio::spawn(async move {
            let result = tokio::select! {
                _ = session.changed() => return,
                result = fetch => result,
            };
            let _ = commands.send(Command::RootlistFinished { generation, result });
        });
    }

    pub(super) fn on_rootlist_finished(
        &self,
        generation: u64,
        result: Result<crate::player::Rootlist, String>,
    ) {
        if self.signed_in && generation == *self.session.borrow() {
            self.emit(Event::Rootlist { result });
        }
    }

    pub(super) fn fetch_album_types(&mut self, uris: Vec<String>) {
        self.album_type_lookup
            .enqueue(self.signed_in, self.premium, uris);
        self.start_album_type_lookup();
    }

    /// Asks the streaming session about the waiting shows. Without a
    /// session they wait; a failed answer leaves them shown.
    pub(super) fn start_audiobook_lookup(&mut self) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        if self.audiobook_lookup.is_empty() {
            return;
        }
        let uris: Vec<String> = std::mem::take(&mut self.audiobook_lookup)
            .into_iter()
            .collect();
        let session_generation = *self.session.borrow();
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let mut audiobooks = Vec::new();
            for chunk in uris.chunks(AUDIOBOOK_BATCH) {
                match session_reads::audiobook_shows(engine.session(), chunk).await {
                    Ok(found) => audiobooks.extend(found),
                    Err(error) => log::debug!("audiobook lookup failed: {error:#}"),
                }
            }
            let _ = commands.send(Command::AudiobookShowsResolved {
                session_generation,
                audiobooks,
            });
        });
    }

    /// Reads the next waiting playlist header over the streaming session,
    /// never the Web API, which already listed it blank. One read runs at a
    /// time, so a long list stays gentle on Spotify, and each header is sent
    /// as it arrives so the rows fill in turn. Without a session they wait; a
    /// header that cannot be read leaves its row as listed.
    pub(super) fn start_playlist_header_lookup(&mut self) {
        if !self.signed_in {
            return;
        }
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let Some(request) = self.playlist_header_lookup.next(*self.session.borrow()) else {
            return;
        };
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let read = session_reads::playlist(engine.session(), &request.id);
            let header = match tokio::time::timeout(SESSION_READ_TIMEOUT, read).await {
                Ok(Ok(header)) => Some(header),
                Ok(Err(error)) => {
                    log::debug!("playlist header lookup failed: {error:?}");
                    None
                }
                Err(_) => {
                    log::debug!("playlist header lookup timed out");
                    None
                }
            };
            let _ = commands.send(Command::PlaylistHeaderResolved {
                id: request.id,
                session_generation: request.session_generation,
                engine_generation: request.engine_generation,
                header,
            });
        });
    }

    pub(super) fn on_playlist_header_resolved(
        &mut self,
        request: PlaylistHeaderRequest,
        header: Option<crate::api::models::Playlist>,
    ) {
        if !self.playlist_header_lookup.finish(&request) {
            return;
        }
        // A read that finishes while the sign-in has lapsed is not shown. It
        // goes back to the front of the queue and is read again, with the
        // rest, once the sign-in comes back. Signing out clears the queue
        // instead, so its answer never arrives here.
        if !self.signed_in {
            self.playlist_header_lookup.requeue(request.id);
            return;
        }
        if let Some(header) = header {
            self.emit(Event::PlaylistHeader(Box::new(header)));
        }
        self.start_playlist_header_lookup();
    }

    /// Resolves the waiting radios once the streaming session is ready; the
    /// Web API has no stations.
    pub(super) fn read_credits(&self, uri: String) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let Some(engine) = self.engine.clone() else {
            let result = Err("Playback on this computer is off.".to_string());
            self.emit(Event::Credits { uri, result });
            return;
        };
        tokio::spawn(async move {
            let asked = crate::credits::read(engine.session(), &uri);
            let result = match tokio::time::timeout(RADIO_TIMEOUT, asked).await {
                Ok(Ok(credits)) => Ok(credits),
                Ok(Err(error)) => {
                    log::warn!("credits for a song failed: {error:#}");
                    Err("Couldn't load the credits.".to_string())
                }
                Err(_) => Err("Spotify took too long to answer. Try again.".into()),
            };
            let _ = events.send(Event::Credits { uri, result });
            waker.wake();
        });
    }

    pub(super) fn start_radio(&mut self) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let session_generation = *self.session.borrow();
        for (seed, generation) in std::mem::take(&mut self.radio_waiting) {
            let engine = Arc::clone(&engine);
            let commands = self.commands.clone();
            tokio::spawn(async move {
                let result = match crate::util::station_uri(&seed) {
                    Some(station) => {
                        match tokio::time::timeout(
                            RADIO_TIMEOUT,
                            session_reads::station(engine.session(), &station),
                        )
                        .await
                        {
                            Ok(Ok(tracks)) => Ok(tracks),
                            Ok(Err(error)) => {
                                log::warn!("radio {station} failed: {error:#}");
                                Err("Couldn't load this radio. Try again.".to_string())
                            }
                            Err(_) => Err("Spotify took too long to answer. Try again.".into()),
                        }
                    }
                    None => Err("There is no radio for this item.".into()),
                };
                let _ = commands.send(Command::RadioResolved {
                    session_generation,
                    seed,
                    generation,
                    result,
                });
            });
        }
    }

    pub(super) fn start_album_type_lookup(&mut self) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let Some(request) = self.album_type_lookup.next() else {
            return;
        };
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let read = session_reads::album_types(engine.session(), &request.uris);
            let result = match tokio::time::timeout(ALBUM_TYPE_TIMEOUT, read).await {
                Ok(Ok(types)) => Ok(types),
                Ok(Err(session_reads::Failure::Retry(error))) => Err(format!("{error:#}")),
                Ok(Err(session_reads::Failure::Definitive(error))) => Err(error.to_string()),
                Err(_) => Err("album metadata timed out".into()),
            };
            let _ = commands.send(Command::AlbumTypeResolved {
                uris: request.uris,
                session_generation: request.session_generation,
                engine_generation: request.engine_generation,
                result,
            });
        });
    }

    pub(super) fn on_album_type_resolved(
        &mut self,
        request: AlbumTypeRequest,
        result: Result<HashMap<String, bool>, String>,
    ) {
        if !self.signed_in || !self.album_type_lookup.finish(&request) {
            return;
        }
        for (uri, result) in album_type_results(request.uris, result) {
            self.emit(Event::AlbumType { uri, result });
        }
        self.start_album_type_lookup();
    }

    pub(super) fn fetch_lyrics(&self, request: LyricsRequest) {
        let http = self.http.client();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let cache_dir = self.dirs.lyrics_cache_dir();
        let engine = self.engine.clone();
        tokio::spawn(async move {
            // A local file's own words go first, then Spotify's: they
            // follow the recording exactly. Everything else, a signed-out
            // session included, falls back to LRCLIB.
            let own = match request.local_file {
                Some(file) => tokio::task::spawn_blocking(move || crate::local_tags::lyrics(&file))
                    .await
                    .ok()
                    .flatten(),
                None => None,
            };
            let exact = match own {
                Some(found) => Some(found),
                None => spotify_lyrics(engine, &request.uri, &cache_dir).await,
            };
            let result = match exact {
                Some(found) => Ok(Some(found)),
                None => match http {
                    Ok(http) => crate::lyrics::fetch(&http, &cache_dir, &request.query)
                        .await
                        .map_err(|error| format!("{error:#}")),
                    Err(error) => Err(error),
                },
            };
            let _ = events.send(Event::Lyrics {
                uri: request.uri,
                result,
            });
            waker.wake();
        });
    }

    /// Ask Spotify who is behind each user id. Only the streaming session
    /// can ask; without one the interface shows the bare ids.
    pub(super) fn fetch_user_names(&self, ids: Vec<String>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            for id in ids {
                let event = match session_reads::user_profile(engine.session(), &id).await {
                    Some(profile) => Event::UserName {
                        id,
                        name: profile.name,
                        image: profile.image_url,
                    },
                    None => Event::UserNameFailed { id },
                };
                let _ = events.send(event);
                waker.wake();
            }
        });
    }

    /// Ask Spotify how often each song of an album or each of an artist's
    /// popular songs was played. It needs the playback session and a
    /// verified Web API grant, as upcoming album pages do; without them the
    /// lists simply show no counts.
    pub(super) fn fetch_play_counts(&self, uri: String, generation: u64) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let send = move |uri, result| {
            let _ = events.send(Event::PlayCounts {
                uri,
                generation,
                result,
            });
            waker.wake();
        };
        let Some(engine) = self.engine.clone() else {
            return send(uri, Err("Play counts need playback enabled.".into()));
        };
        let Some(web) = self.api.prerelease_http_client() else {
            return send(uri, Err("Play counts need a signed-in account.".into()));
        };
        let mut cancelled = self.session.subscribe();
        tokio::spawn(async move {
            let read = tokio::time::timeout(
                Duration::from_secs(15),
                session_reads::page_metadata(engine.session(), &web, &uri),
            );
            let result = tokio::select! {
                biased;
                // A later visit asks again.
                _ = cancelled.changed() => Err("The playback session ended.".to_string()),
                result = read => result
                    .map_err(|_| "Spotify took too long to answer.".to_string())
                    .and_then(|result| result.map_err(|error| format!("{error:#}"))),
            };
            if let Err(error) = &result {
                log::debug!("Play counts unavailable: {error}");
            }
            send(uri, result);
        });
    }

    /// Ask the streaming session what friends are listening to. Without one
    /// there is nobody to ask, which the panel says.
    /// A read still running when the session ends is dropped, so nothing
    /// from the last account reaches the next.
    pub(super) fn fetch_friend_activity(&self, generation: u64) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let send = move |result| {
            let _ = events.send(Event::FriendActivity { generation, result });
            waker.wake();
        };
        let Some(engine) = self.engine.clone() else {
            send(Err("Listening activity needs playback enabled.".into()));
            return;
        };
        let names = self.friend_names.clone();
        let mut cancelled = self.session.subscribe();
        tokio::spawn(async move {
            let read = tokio::time::timeout(
                Duration::from_secs(15),
                session_reads::friend_activity(engine.session(), &names),
            );
            let result = tokio::select! {
                biased;
                _ = cancelled.changed() => return,
                result = read => result,
            }
            .map_err(|_| "Spotify took too long to answer.".to_string())
            .and_then(|result| result.map_err(|error| error.to_string()));
            send(result);
        });
    }

    // ---- api ----------------------------------------------------------------

    pub(super) fn cancel_search(&mut self) {
        for task in self.search_tasks.drain(..) {
            task.abort();
        }
    }

    pub(super) fn search(&mut self, query: String, serial: u64) {
        self.cancel_search();
        if query.is_empty() {
            return;
        }
        // Splitting moves playlists to shared access; without it, one request
        // to the personal app asks for everything.
        let split = self.api.personal_ready() && self.api.has_shared();
        self.emit(Event::Api(Box::new(ApiResponse::SearchStarted {
            query: query.clone(),
            serial,
            split,
        })));
        if split {
            self.search_tasks
                .push(self.dispatch(ApiRequest::SearchPlaylists {
                    query: query.clone(),
                    serial,
                }));
        }
        let request = if split {
            ApiRequest::SearchCatalogue { query, serial }
        } else {
            ApiRequest::Search { query, serial }
        };
        self.search_tasks.push(self.dispatch(request));
    }

    pub(super) fn accent(&self, url: String) {
        let art = self.art.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::spawn(async move {
            // A read that could not finish is a failure to retry, not a
            // cover without a colour; bytes that do not decode are dropped
            // first, so the retry downloads the cover again.
            let palette = art.palette(&url).await;
            let _ = events.send(Event::Accent { url, palette });
            waker.wake();
        });
    }
}
