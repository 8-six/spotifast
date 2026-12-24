//! Requests that change something or need their own flow: prereleases, playlist removals and dispatch.

use super::*;

/// The songs in `folder` and its subfolders by the `spotify:local:` URIs
/// they play for, found exactly as the player finds them, so the songs a
/// playlist lists that will play are the ones shown as playable, and each
/// one's file can be read for its cover and lyrics.
pub(super) fn local_files(folders: &[std::path::PathBuf]) -> crate::app::LocalFiles {
    librespot_playback::local_file::create_local_file_lookup(folders).into()
}

impl Worker {
    pub(super) fn remove_playlist_rows(
        &self,
        playlist_id: String,
        rows: Vec<session_reads::RemovedRow>,
    ) {
        let answer = |id: String, result: Result<Option<String>, String>| {
            Event::Api(Box::new(ApiResponse::PlaylistItemsChanged {
                id,
                message: "Removed from playlist".to_string(),
                added: false,
                result: result.map_err(|message| ApiError::Status { status: 0, message }),
            }))
        };
        // The Web API would remove every copy of a repeated song and refuses
        // `spotify:local:` URIs, so without the session the change is refused.
        let Some(engine) = self.engine.clone().filter(|_| self.signed_in) else {
            let message = if rows.iter().any(|row| row.uri.starts_with("spotify:local:")) {
                "Removing a local file from a playlist needs local playback. Try again when connected."
            } else {
                "Removing one copy of a repeated song needs local playback. Try again when connected."
            };
            self.emit(answer(playlist_id, Err(message.into())));
            return;
        };
        let events = self.events.clone();
        let waker = self.waker.clone();
        let mut cancelled = self.session.subscribe();
        tokio::spawn(async move {
            let result = tokio::select! {
                biased;
                _ = cancelled.changed() => return,
                result = tokio::time::timeout(
                    RADIO_TIMEOUT,
                    session_reads::remove_playlist_rows(engine.session(), &playlist_id, &rows),
                ) => match result {
                    Ok(result) => result.map_err(|error| format!("{error:#}")),
                    Err(_) => Err("Spotify took too long to answer. Check the playlist and try again.".into()),
                },
            };
            let _ = events.send(answer(playlist_id, result));
            waker.wake();
        });
    }

    pub(super) fn set_prerelease_saved(&self, uri: String, saved: bool, generation: u64) {
        let session_generation = *self.session.borrow();
        let Some(engine) = self.engine.clone().filter(|_| self.signed_in) else {
            self.emit(Event::PrereleaseSaved {
                uri,
                saved,
                generation,
                result: Err("Local playback is unavailable. Try again when connected.".into()),
            });
            return;
        };
        let http = crate::http::build_collection_client(&self.engine_config.proxy);
        let commands = self.commands.clone();
        let mut cancelled = self.session.subscribe();
        tokio::spawn(async move {
            let result = match http {
                Err(error) => Err(error),
                Ok(http) => tokio::select! {
                biased;
                _ = cancelled.changed() => return,
                result = tokio::time::timeout(RADIO_TIMEOUT, session_reads::set_prerelease_saved(engine.session(), &http, &uri, saved)) => match result {
                    Ok(result) => result.map_err(|error| format!("{error:#}")),
                    Err(_) => Err("Spotify took too long to confirm pre-save. Open the link again to check.".into()),
                }
                },
            };
            let _ = commands.send(Command::PrereleaseSaved {
                session_generation,
                uri,
                saved,
                generation,
                result,
            });
        });
    }

    pub(super) fn fail_waiting_prerelease(&mut self, message: &str) {
        if let Some((uri, generation)) = self.prerelease_waiting.take() {
            self.emit(Event::Prerelease {
                uri,
                generation,
                result: Err(message.into()),
            });
        }
    }

    pub(super) fn start_prerelease(&mut self) {
        if self.prerelease_waiting.is_none() {
            return;
        }
        let Some(engine) = self.engine.clone() else {
            if self.restore_pending[CredentialSlot::Playback.index()] || self.engine_busy {
                return;
            }
            let has_credentials =
                self.playback_grant.is_some() || self.pending_playback_grant.is_some();
            if has_credentials {
                self.resume_engine();
            }
            if !self.engine_busy && (!self.waiting_for_network || !has_credentials) {
                self.fail_waiting_prerelease(
                    "Upcoming albums need playback authorization for this account in Settings.",
                );
            }
            return;
        };
        let Some((uri, generation)) = self.prerelease_waiting.take() else {
            return;
        };
        let session_generation = *self.session.borrow();
        let mut cancelled = self.session.subscribe();
        let commands = self.commands.clone();
        let web = self.api.prerelease_http_client();
        tokio::spawn(async move {
            let Some(web) = web else {
                let _ = commands.send(Command::PrereleaseResolved {
                    session_generation,
                    uri,
                    generation,
                    result: Err("Sign in before opening an upcoming album.".into()),
                });
                return;
            };
            let started = Instant::now();
            let result = tokio::select! {
                biased;
                _ = cancelled.changed() => return,
                result = tokio::time::timeout(RADIO_TIMEOUT, session_reads::prerelease(engine.session(), &web, &uri)) => match result {
                    Ok(result) => result.map_err(|error| format!("{error:#}")),
                    Err(_) => Err("Spotify took too long to load this upcoming album. Try the link again.".into()),
                }
            };
            log::info!(
                "Prerelease source=session success={} elapsed_ms={}",
                result.is_ok(),
                started.elapsed().as_millis()
            );
            let _ = commands.send(Command::PrereleaseResolved {
                session_generation,
                uri,
                generation,
                result: result.map(Box::new),
            });
        });
    }

    /// Cancel requests on sign-out and report completion under their original generation.
    pub(super) fn dispatch(&self, request: ApiRequest) -> tokio::task::AbortHandle {
        let soloist = self
            .soloist
            .as_ref()
            .filter(|handle| {
                self.api
                    .account()
                    .as_ref()
                    .is_some_and(|account| account.as_str() == handle.account)
            })
            .map(|handle| {
                // A lone song goes to Soloist natively only with Autoplay on.
                handle.client.set_autoplay(self.engine_config.autoplay);
                handle.client.clone()
            });
        let api = Arc::clone(&self.api);
        let made_for_you = Arc::clone(&self.made_for_you);
        let new_releases = Arc::clone(&self.new_releases);
        let home_account = if matches!(request, ApiRequest::MadeForYou { .. }) {
            api.account()
        } else {
            None
        };
        let connect = Arc::clone(&self.connect);
        let shared_lease = self.credentials.lease(CredentialSlot::Shared);
        let personal_lease = self.credentials.lease(CredentialSlot::Personal);
        let background_session = Arc::clone(&self.background_session);
        let engine = self.engine.clone();
        let commands = self.commands.clone();
        let mut session = self.session.subscribe();
        let generation = *session.borrow_and_update();
        tokio::spawn(async move {
            let (response, expired) = tokio::select! {
                _ = session.changed() => return,
                result = async {
                    if let Some(soloist) = soloist && let Some(response) = soloist.dispatch(&request).await {
                        // Soloist describes only the first songs of its
                        // queue; the session looks up the rest, if it is
                        // signed in to the same account.
                        let session = engine.as_deref().filter(|engine| {
                            same_account(&engine.session().username(), api.account().as_ref())
                        });
                        let response = match (response, session) {
                            (ApiResponse::Queue { seq, result: Ok(mut queue) }, Some(engine)) => {
                                let fill = session_reads::fill_details(engine.session(), &mut queue);
                                if tokio::time::timeout(SESSION_READ_TIMEOUT, fill).await.is_err() {
                                    log::debug!("queue details timed out");
                                }
                                ApiResponse::Queue { seq, result: Ok(queue) }
                            }
                            (response, _) => response,
                        };
                        return (response, Vec::new());
                    }
                    handle(&api, &made_for_you, &new_releases, &connect, engine.as_deref(), &background_session, request).await
                } => result,
            };
            // Apply completion on the command loop. A late response cannot
            // clear or repopulate a session created after sign-out.
            let _ = commands.send(Command::ApiFinished {
                generation,
                home_account,
                response: Box::new(response),
                expired,
                shared_lease,
                personal_lease,
            });
        })
        .abort_handle()
    }
}
