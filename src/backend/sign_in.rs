//! Signing in and out: stored grants, browser authorization and the proxy password they wait on.

use super::*;

pub(super) fn friendly_connect_error(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    let lower = text.to_lowercase();
    if lower.contains("badcredentials") || lower.contains("bad credentials") {
        "Spotify rejected the saved sign-in. Please sign in again.".to_string()
    } else if lower.contains("premium") {
        PREMIUM_NEEDED.to_string()
    } else if lower.contains("dns") || lower.contains("connect") || lower.contains("resolve") {
        format!("Couldn't reach Spotify: {text}")
    } else {
        text
    }
}

/// Spotify refused the playback grant itself, as opposed to the connection
/// failing on the way.
pub(super) fn is_rejected_grant(error: Option<&str>) -> bool {
    error.is_some_and(|msg| {
        let lower = msg.to_lowercase();
        lower.contains("badcredentials")
            || lower.contains("bad credentials")
            || lower.contains("rejected the saved sign-in")
    })
}

pub(super) fn is_terminal_credential_error(error: Option<&str>) -> bool {
    error.is_some_and(|msg| {
        let lower = msg.to_lowercase();
        lower.contains("badcredentials")
            || lower.contains("bad credentials")
            || lower.contains("rejected the saved sign-in")
            || lower.contains("premium")
    })
}

/// Bind a streaming token to an account verified by either Web API grant.
/// A late browser result after sign-out must not start an anonymous session.
pub(super) fn playback_credentials(
    account: Option<AccountId>,
    access_token: String,
) -> Option<Credentials> {
    let account = account.filter(|account| !account.as_str().is_empty())?;
    Some(Credentials {
        username: Some(account.as_str().to_string()),
        auth_type:
            librespot_protocol::authentication::AuthenticationType::AUTHENTICATION_SPOTIFY_TOKEN,
        auth_data: access_token.into_bytes(),
    })
}

pub(super) fn web_slot(source: ApiSource) -> CredentialSlot {
    match source {
        ApiSource::Shared => CredentialSlot::Shared,
        ApiSource::Personal => CredentialSlot::Personal,
    }
}

pub(super) fn playback_account_matches(
    credentials: &Credentials,
    account: Option<AccountId>,
) -> bool {
    credentials
        .username
        .as_deref()
        .filter(|name| !name.is_empty())
        .is_some_and(|name| same_account(name, account.as_ref()))
}

impl Worker {
    /// Build before replacing either transport configuration. A rejected
    /// change leaves the existing connection in place and is reported to the UI.
    pub(super) fn apply_proxy(&mut self, proxy: ProxyConfig) -> Result<bool, String> {
        let client = crate::http::build_client(&proxy)?;
        let restart = self.engine_proxy != proxy.librespot_url();
        self.http.replace(client);
        crate::updates::forget_updater();
        self.engine_config.proxy = proxy;
        Ok(restart)
    }

    /// Applies a proxy, then signs in with `sign_in`'s Client ID when that
    /// is the sign-in screen's button.
    pub(super) fn change_proxy(
        &mut self,
        request: u64,
        proxy: ProxyConfig,
        sign_in: Option<Option<String>>,
    ) {
        let result = self.apply_proxy(proxy.clone());
        if result.as_ref().is_ok_and(|restart| *restart) {
            self.replace_engine();
        }
        let applied = result.is_ok();
        if applied {
            self.proxy_revision = request;
        }
        self.emit(Event::ProxyApplied {
            request,
            config: proxy.clone(),
            result,
        });
        if applied {
            self.persist_proxy_password(&proxy);
            self.finish_proxy_restore();
            if let Some(client_id) = sign_in {
                self.sign_in(client_id);
            }
        }
    }

    pub(super) fn persist_proxy_password(&mut self, proxy: &ProxyConfig) {
        if !matches!(proxy, ProxyConfig::Http(_) | ProxyConfig::Socks(_)) {
            // Off/System retain the saved manual password for later use.
            return;
        }
        let events = self.events.clone();
        let waker = self.waker.clone();
        let pending = if let Some(password) = proxy.password_record() {
            self.credentials.invalidate(CredentialSlot::Proxy);
            let lease = self.credentials.lease(CredentialSlot::Proxy);
            let saving = lease.save(StoredGrant::Proxy(password));
            (lease, saving, true)
        } else {
            if let Err(error) = self.credentials.revoke(CredentialSlot::Proxy) {
                self.emit(Event::ProxyStorageFailed(error));
                return;
            }
            // The durable revocation marker already prevents a failed delete
            // from restoring an old password. The UI can now scrub legacy JSON.
            self.emit(Event::ProxyPasswordStored);
            let lease = self.credentials.lease(CredentialSlot::Proxy);
            let deleting = lease.delete();
            (lease, deleting, false)
        };
        tokio::spawn(async move {
            let (lease, operation, saving) = pending;
            let result = operation.await;
            if !lease.current() {
                return;
            }
            match result {
                Ok(()) if saving => {
                    let _ = events.send(Event::ProxyPasswordStored);
                }
                Ok(()) => {}
                Err(error) if error != crate::credentials::Error::Stale => {
                    let _ = events.send(Event::ProxyStorageFailed(error));
                }
                Err(_) => {}
            }
            waker.wake();
        });
    }

    pub(super) fn on_proxy_restored(
        &mut self,
        lease: CredentialLease,
        result: Result<crate::credentials::Loaded, crate::credentials::Error>,
    ) {
        if !lease.current() {
            return;
        }
        let (password, protected) = match result {
            Ok(loaded) => {
                if let Some(error) = loaded.warning {
                    self.emit(Event::ProxyStorageFailed(error));
                }
                let password = match loaded.grant {
                    Some(StoredGrant::Proxy(password)) => Some(password),
                    _ => None,
                };
                (password, loaded.warning.is_none())
            }
            Err(error) => {
                self.emit(Event::ProxyStorageFailed(error));
                (None, false)
            }
        };
        if self.proxy_revision == 0 {
            let mut config = self.engine_config.proxy.clone();
            if let Some(password) = &password {
                config.restore_password(password);
            }
            if let Err(error) = self.apply_proxy(config.clone()) {
                self.http.block(error.clone());
                config = ProxyConfig::Invalid(error.clone());
                self.engine_config.proxy = config.clone();
                self.emit(Event::Error(format!(
                    "Network configuration failed: {error}"
                )));
            }
            self.emit(Event::ProxyRestored { config, password });
        }
        if protected {
            self.emit(Event::ProxyPasswordStored);
        }
        self.finish_proxy_restore();
    }

    pub(super) fn finish_proxy_restore(&mut self) {
        if !std::mem::take(&mut self.restoring_proxy) {
            return;
        }
        self.restore_spotify_grants();
        for command in self.waiting_for_proxy.drain(..) {
            let _ = self.commands.send(command);
        }
    }

    // ---- Web API sign-in --------------------------------------------------

    pub(super) fn restore_session(&mut self) {
        self.restoring_proxy = true;
        let lease = self.credentials.lease(CredentialSlot::Proxy);
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = lease.load().await;
            let _ = commands.send(Command::ProxyRestored { lease, result });
        });
    }

    pub(super) fn restore_spotify_grants(&mut self) {
        if std::mem::replace(&mut self.spotify_restore_started, true) {
            return;
        }
        self.restore_pending = [true; 3];
        self.api
            .set_state(ApiSource::Shared, SessionState::Authorizing);
        if self.web_client_id.is_some() {
            self.api
                .set_state(ApiSource::Personal, SessionState::Authorizing);
        }
        for slot in CredentialSlot::SPOTIFY {
            let lease = self.credentials.lease(slot);
            let commands = self.commands.clone();
            tokio::spawn(async move {
                let result = lease.load().await;
                let _ = commands.send(Command::CredentialsRestored {
                    slot,
                    lease,
                    result,
                });
            });
        }
    }

    pub(super) fn on_credentials_restored(
        &mut self,
        slot: CredentialSlot,
        lease: CredentialLease,
        result: Result<crate::credentials::Loaded, crate::credentials::Error>,
    ) {
        if matches!(slot, CredentialSlot::Proxy | CredentialSlot::Soloist) {
            return;
        }
        if !lease.current() {
            return;
        }
        self.restore_pending[slot.index()] = false;
        let grant = match result {
            Ok(loaded) => {
                if let Some(error) = loaded.warning {
                    self.emit(Event::Error(error.to_string()));
                }
                loaded.grant
            }
            Err(error) => {
                self.emit(Event::Error(error.to_string()));
                None
            }
        };
        match grant {
            Some(StoredGrant::Playback(grant)) => {
                self.playback_grant = Some(grant);
                self.resume_engine();
            }
            Some(StoredGrant::Web(token)) => {
                let source = if slot == CredentialSlot::Shared {
                    ApiSource::Shared
                } else {
                    ApiSource::Personal
                };
                if source == ApiSource::Shared
                    || self.web_client_id.as_deref() == Some(token.client_id.as_str())
                {
                    if token.has_scopes(crate::auth::WEB_SCOPES) {
                        if !self.signed_in {
                            self.emit(Event::Auth(AuthStatus::Connecting));
                        }
                        self.on_web_signed_in(source, token);
                    } else {
                        // A shared grant cannot be renewed any more, and a
                        // personal app's is renewed by signing in with it, or
                        // in Settings while a shared grant keeps the app
                        // signed in (#634).
                        let message = if source == ApiSource::Shared {
                            "Spotify permissions changed. Sign in with your Client ID."
                        } else {
                            "Spotify permissions changed for your Client ID. Authorize it \
                             again, with Sign in or in Settings, under Account."
                        };
                        self.emit(Event::Error(message.into()));
                    }
                }
            }
            None | Some(StoredGrant::Proxy(_) | StoredGrant::Soloist(_)) => {}
        }
        if slot == CredentialSlot::Playback {
            self.start_prerelease();
        }
        if slot != CredentialSlot::Playback && self.web_tokens[slot.index()].is_none() {
            self.api.clear(if slot == CredentialSlot::Shared {
                ApiSource::Shared
            } else {
                ApiSource::Personal
            });
        }
        if !self.restore_pending.iter().any(|pending| *pending)
            && !self.signed_in
            && self.web_tokens.iter().all(Option::is_none)
        {
            self.emit(Event::Auth(AuthStatus::SignedOut));
        }
    }

    pub(super) fn storage_notice(
        &self,
        lease: CredentialLease,
    ) -> Arc<dyn Fn(crate::credentials::Error) + Send + Sync> {
        let events = self.events.clone();
        let waker = self.waker.clone();
        Arc::new(move |error| {
            if lease.current() && error != crate::credentials::Error::Stale {
                let _ = events.send(Event::Error(error.to_string()));
                waker.wake();
            }
        })
    }

    pub(super) fn on_web_signed_in(&mut self, source: ApiSource, token: crate::auth::StoredToken) {
        let lease = self.credentials.lease(web_slot(source));
        let tokens = WebTokens::new(
            self.http.clone(),
            token.clone(),
            lease.clone(),
            source,
            self.storage_notice(lease.clone()),
        );
        self.web_tokens[web_slot(source).index()] = Some(tokens.clone());
        self.api
            .begin_verification(source, TokenProvider::Web(tokens));
        let client = self.api.verification_client(source);
        let gateway = Arc::clone(&self.api);
        let commands = self.commands.clone();
        let attempt = self.authorization_attempt;
        tokio::spawn(async move {
            let mut wait = Duration::from_secs(2);
            let error = loop {
                if !lease.current() {
                    let _ = commands.send(Command::SignInEnded { source, attempt });
                    return;
                }
                match crate::api::client::unseen(client.me()).await {
                    Ok(user) => {
                        let _ = commands.send(Command::WebVerified {
                            source,
                            token: Box::new(token),
                            user: Box::new(user),
                            lease: lease.clone(),
                            attempt,
                        });
                        return;
                    }
                    Err(error @ ApiError::SignInExpired { .. }) => break error,
                    Err(error) if error.status().is_some_and(|status| status < 500) => break error,
                    Err(error) => {
                        log::warn!("Spotify sign-in verification will retry: {error}");
                        tokio::time::sleep(wait).await;
                        wait = (wait * 2).min(Duration::from_secs(60));
                        if !matches!(gateway.state(source), SessionState::Authorizing) {
                            let _ = commands.send(Command::SignInEnded { source, attempt });
                            return;
                        }
                    }
                }
            };
            if !lease.current() {
                let _ = commands.send(Command::SignInEnded { source, attempt });
                return;
            }
            let _ = commands.send(Command::WebVerificationFailed {
                source,
                lease,
                attempt,
                error,
            });
        });
    }

    pub(super) fn forget_web_grant(&mut self, source: ApiSource) {
        let slot = web_slot(source);
        if let Err(error) = self.credentials.revoke(slot) {
            self.emit(Event::Error(error.to_string()));
        }
        self.delete_stored_grant(slot);
        self.web_tokens[slot.index()] = None;
        self.api.clear(source);
    }

    pub(super) fn on_web_verification_failed(&mut self, source: ApiSource, error: ApiError) {
        if matches!(error, ApiError::SignInExpired { .. }) {
            // A rejected refresh grant cannot restore a session next time.
            // Forget only this grant and ask for a fresh browser approval.
            self.forget_web_grant(source);
        } else {
            self.api.clear(source);
        }
        if source == ApiSource::Shared {
            self.emit(Event::SharedGrant(false));
        }
        let message = match source {
            ApiSource::Shared => format!("Shared Spotify sign-in failed: {error}"),
            ApiSource::Personal => format!("Client ID authorization failed: {error}"),
        };
        let other_ready = match source {
            ApiSource::Shared => self.api.personal_ready(),
            ApiSource::Personal => matches!(
                self.api.state(ApiSource::Shared),
                SessionState::Ready { .. }
            ),
        };
        let problem = match (source, &error) {
            (ApiSource::Shared, ApiError::SignInExpired { .. }) => {
                Some(SignInProblem::SharedRetired)
            }
            // Development Mode lets in only the accounts the app's owner
            // allows, and none while the owner has no Premium.
            (ApiSource::Personal, error) if error.status() == Some(403) => {
                Some(SignInProblem::AccountNotAllowed)
            }
            (ApiSource::Personal, ApiError::SignInExpired { .. }) => Some(SignInProblem::Expired),
            _ => None,
        };
        if !other_ready {
            self.signed_in = false;
            self.emit(Event::Auth(match problem {
                Some(problem) => AuthStatus::Refused(problem),
                None => AuthStatus::Failed(message.clone()),
            }));
            if problem.is_some() {
                return;
            }
        }
        self.emit(Event::Error(message));
    }

    pub(super) fn on_web_verified(
        &mut self,
        source: ApiSource,
        token: crate::auth::StoredToken,
        user: User,
    ) {
        if !matches!(self.api.state(source), SessionState::Authorizing)
            || source == ApiSource::Personal
                && self.web_client_id.as_deref() != Some(token.client_id.as_str())
        {
            return;
        }
        if let Err(error) = self.api.install(source, AccountId::new(user.id.clone())) {
            self.api.clear(source);
            if source == ApiSource::Shared {
                self.signed_in = false;
                self.emit(Event::Auth(AuthStatus::Failed(error.to_string())));
            }
            self.emit(Event::Error(error.to_string()));
            self.finish_authorization(source);
            return;
        }
        if let Some(tokens) = self.web_tokens[web_slot(source).index()].clone() {
            let notice = self.storage_notice(self.credentials.lease(web_slot(source)));
            tokio::spawn(async move {
                if let Err(error) = tokens.remember().await {
                    notice(error);
                }
            });
        }
        match source {
            ApiSource::Shared => {
                self.emit(Event::SharedGrant(true));
                if !self.signed_in {
                    self.signed_in = true;
                    self.emit(Event::Auth(AuthStatus::Connected {
                        username: user.name().to_string(),
                    }));
                }
                self.emit(Event::Api(Box::new(ApiResponse::Me(Ok(user.clone())))));
                let premium = user.product.as_deref().map(|product| product == "premium");
                self.on_account_checked(premium);
            }
            ApiSource::Personal => {
                self.emit(Event::WebApp {
                    client_id: Some(token.client_id),
                });
                if !self.signed_in {
                    self.signed_in = true;
                    self.emit(Event::Auth(AuthStatus::Connected {
                        username: user.name().to_string(),
                    }));
                    self.emit(Event::Api(Box::new(ApiResponse::Me(Ok(user.clone())))));
                    let premium = user.product.as_deref().map(|product| product == "premium");
                    self.on_account_checked(premium);
                }
            }
        }
        self.finish_authorization(source);
    }

    pub(super) fn finish_authorization(&mut self, source: ApiSource) {
        if self.authorizing_source != Some(source) {
            return;
        }
        self.cancel_signin = None;
        self.authorizing_source = None;
        if let Some(pending) = self.pending_authorization.take() {
            self.sign_in_source(pending);
        }
    }

    pub(super) fn finish_playback_authorization(&mut self, attempt: u64) {
        if self.authorization_attempt == attempt {
            self.cancel_signin = None;
            if let Some(pending) = self.pending_authorization.take() {
                self.sign_in_source(pending);
            }
        }
    }

    /// The sign-in screen's button: with the listener's own app, the only
    /// way to sign in. Shared access takes no new sign-ins.
    pub(super) fn sign_in(&mut self, client_id: Option<String>) {
        let client_id = client_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        if !client_id
            .as_deref()
            .is_some_and(crate::auth::looks_like_client_id)
        {
            self.emit(Event::Auth(AuthStatus::Refused(
                SignInProblem::MalformedClientId,
            )));
            return;
        }
        if client_id != self.web_client_id {
            // The same steps as choosing another app in Settings, which also
            // starts its sign-in.
            self.configure_personal_web_app(client_id);
        } else {
            self.sign_in_source(ApiSource::Personal);
        }
    }

    pub(super) fn sign_in_source(&mut self, source: ApiSource) {
        let http = match self.http.client() {
            Ok(http) => http,
            Err(error) => {
                self.emit(Event::Error(error));
                return;
            }
        };
        if self.cancel_signin.is_some() {
            return;
        }
        // Signing in from the sign-in screen, rather than authorizing a
        // personal app in Settings while already signed in.
        let primary = !self.signed_in;
        // A shared grant is only ever restored, never made.
        if source == ApiSource::Shared {
            return;
        }
        let Some(client_id) = self.web_client_id.as_deref() else {
            return;
        };
        let grant = match crate::auth::Grant::personal_web_api(client_id) {
            Ok(grant) => grant,
            Err(error) => {
                self.emit(Event::Error(error.to_string()));
                return;
            }
        };
        let listener = match crate::auth::listen_for_redirect(grant.redirect_port) {
            Ok(listener) => listener,
            Err(error) => {
                if primary {
                    self.emit(Event::Auth(AuthStatus::Failed(error.to_string())));
                } else {
                    self.emit(Event::Error(error.to_string()));
                }
                return;
            }
        };
        self.credentials.invalidate(web_slot(source));
        self.restore_pending[web_slot(source).index()] = false;
        let lease = self.credentials.lease(web_slot(source));
        self.authorization_attempt += 1;
        let attempt = self.authorization_attempt;
        let flow = crate::auth::begin(grant.clone());
        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel_signin = Some(cancel_tx);
        self.authorizing_source = Some(source);
        self.api.set_state(source, SessionState::Authorizing);
        if primary {
            self.emit(Event::Auth(AuthStatus::WaitingForBrowser {
                url: flow.url.clone(),
            }));
        }
        let browser_url = flow.url.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let commands = self.commands.clone();
        tokio::spawn(async move {
            // A Client ID Spotify never issued would stop on Spotify's page
            // in the browser, which never tells the app. Ask first.
            if crate::auth::client_known(&http, &grant.client_id).await == Some(false) {
                if lease.current() {
                    let _ = events.send(if primary {
                        Event::Auth(AuthStatus::Refused(SignInProblem::UnknownClient))
                    } else {
                        Event::Error(
                            "Spotify doesn't know this Client ID. Copy it again from \
                             Spotify's developer dashboard."
                                .into(),
                        )
                    });
                    waker.wake();
                }
                let _ = commands.send(Command::SignInEnded { source, attempt });
                return;
            }
            if lease.current() {
                tokio::task::spawn_blocking(move || {
                    if let Err(error) = crate::opener::open(&browser_url) {
                        log::warn!("unable to open a browser: {error}");
                    }
                });
            }
            let result = async {
                let code = crate::auth::wait_for_code_on_listener(listener, &flow.state, cancel_rx)
                    .await?;
                let response =
                    crate::auth::exchange_code(&http, &grant, &code, &flow.verifier).await?;
                crate::auth::StoredToken::from_response(&grant.client_id, response, None)
            }
            .await;
            match result {
                Ok(token) => {
                    let _ = commands.send(Command::WebSignedIn {
                        source,
                        token: Box::new(token),
                        lease: lease.clone(),
                        attempt,
                    });
                }
                Err(error) => {
                    if lease.current() && primary {
                        let _ = events.send(Event::Auth(AuthStatus::SignedOut));
                    }
                    let message = error.to_string();
                    if lease.current() && !message.contains("cancelled") {
                        let _ = events.send(Event::Error(format!("Sign-in failed: {message}")));
                    }
                    waker.wake();
                    let _ = commands.send(Command::SignInEnded { source, attempt });
                }
            }
        });
    }

    pub(super) fn configure_personal_web_app(&mut self, client_id: Option<String>) {
        let authorization_in_flight = if let Some(cancel) = self.cancel_signin.as_ref() {
            let _ = cancel.send(true);
            self.credentials.invalidate(
                self.authorizing_source
                    .map_or(CredentialSlot::Playback, web_slot),
            );
            true
        } else {
            false
        };
        if let Err(error) = self.credentials.revoke(CredentialSlot::Personal) {
            self.emit(Event::Error(error.to_string()));
        }
        self.delete_stored_grant(CredentialSlot::Personal);
        self.web_tokens[CredentialSlot::Personal.index()] = None;
        self.web_client_id = client_id;
        self.api.clear(ApiSource::Personal);
        self.emit(Event::WebApp { client_id: None });
        if self.web_client_id.is_some() {
            if authorization_in_flight {
                self.pending_authorization = Some(ApiSource::Personal);
            } else {
                self.sign_in_source(ApiSource::Personal);
            }
        } else {
            self.pending_authorization = None;
        }
    }

    pub(super) fn delete_stored_grant(&self, slot: CredentialSlot) {
        let lease = self.credentials.lease(slot);
        let notice = self.storage_notice(lease.clone());
        // Queue deletion before a new browser flow can enqueue a replacement.
        let pending = lease.delete();
        tokio::spawn(async move {
            if let Err(error) = pending.await {
                notice(error);
            }
        });
    }

    /// Cancels in-flight account work and drops cached Home data on sign-out.
    pub(super) fn sign_out(&mut self) {
        self.spotify_restore_started = true;
        self.cancel_search();
        self.signed_in = false;
        self.rootlist_pending = false;
        self.made_for_you = Arc::new(crate::made_for_you::MadeForYou::new(self.http.clone()));
        self.new_releases = Arc::new(crate::new_releases::NewReleases::new(self.http.clone()));
        self.session.send_modify(|generation| *generation += 1);
        // Friends' names belong to the account that read them.
        self.friend_names = Arc::default();
        self.connect = Arc::default();
        self.authorization_attempt += 1;
        if let Err(error) = self.credentials.revoke_spotify() {
            self.emit(Event::Error(error.to_string()));
        }
        self.restore_pending = [false; 3];
        self.web_tokens = [None, None];
        self.playback_grant = None;
        self.pending_playback_grant = None;
        self.engine_busy = false;
        self.premium = None;
        self.resume = None;
        self.resume_verify = None;
        self.waiting_for_network = false;
        self.cancel_engine_retry();
        self.authorize_if_rejected = false;
        self.album_type_lookup.reset_session();
        self.audiobook_lookup.clear();
        self.playlist_header_lookup.clear_engine_work();
        self.radio_waiting.clear();
        self.prerelease_waiting = None;
        self.carry_volume();
        if let Some(engine) = self.engine.take() {
            engine.shutdown();
        }
        self.stop_kept_player();
        if let Some(cancel) = self.cancel_signin.take() {
            let _ = cancel.send(true);
        }
        self.authorizing_source = None;
        self.pending_authorization = None;
        self.api.clear_all();
        self.soloist_session_key = None;
        for slot in CredentialSlot::SPOTIFY
            .into_iter()
            .chain([CredentialSlot::Soloist])
        {
            self.delete_stored_grant(slot);
        }
        self.emit(Event::Playback(LocalPlayback::Unavailable));
        self.emit(Event::Auth(AuthStatus::SignedOut));
    }

    // ---- local playback engine -------------------------------------------

    pub(super) fn on_playback_authorized(&mut self, access_token: String) {
        let Some(credentials) = playback_credentials(self.api.account(), access_token) else {
            self.engine_busy = false;
            self.emit(Event::Playback(LocalPlayback::Failed(
                "Finish signing in to Spotify before enabling playback.".into(),
            )));
            return;
        };
        self.connect_engine(credentials);
    }

    /// Set up playback on this computer. A saved playback grant for this
    /// account is tried first; the browser opens only when there is none or
    /// Spotify rejects it (#818, #824).
    pub(super) fn authorize_playback(&mut self) {
        if self.cancel_signin.is_some() {
            return;
        }
        if self.engine_busy {
            if std::mem::take(&mut self.engine_retry_quiet) {
                // A background retry is already connecting: show it.
                self.authorize_if_rejected = true;
                self.emit(Event::Playback(LocalPlayback::Connecting));
            }
            return;
        }
        if self.premium == Some(false) {
            self.emit(Event::Playback(LocalPlayback::Failed(
                PREMIUM_NEEDED.into(),
            )));
            return;
        }
        let saved = self
            .playback_grant
            .as_ref()
            .is_some_and(|grant| playback_account_matches(grant, self.api.account()));
        if saved && self.signed_in && self.engine.is_none() {
            self.cancel_engine_retry();
            self.pending_playback_grant = None;
            self.authorize_if_rejected = true;
            self.resume_engine();
            if self.engine_busy || self.waiting_for_network {
                return;
            }
            self.authorize_if_rejected = false;
        }
        self.authorize_playback_in_browser();
    }

    /// Start (or re-enter) the playback authorization in the browser. This is
    /// a distinct grant from the Web API sign-in: it uses Spotify's streaming
    /// client identity, the one librespot can play with.
    pub(super) fn authorize_playback_in_browser(&mut self) {
        let http = match self.http.client() {
            Ok(http) => http,
            Err(error) => {
                self.emit(Event::Error(error));
                return;
            }
        };
        if self.engine_busy || self.cancel_signin.is_some() {
            return;
        }
        let grant = crate::auth::Grant::playback();
        // Reserve the callback port before touching the saved grant or
        // opening the browser (#899, as #754 did for the Web API). A busy
        // port must keep the saved grant and show the conflict, not send the
        // approval to whichever app holds the port.
        let listener = match crate::auth::listen_for_redirect(grant.redirect_port) {
            Ok(listener) => listener,
            Err(error) => {
                self.emit(Event::Playback(LocalPlayback::Failed(error.to_string())));
                return;
            }
        };
        self.cancel_engine_retry();
        self.credentials.invalidate(CredentialSlot::Playback);
        self.authorization_attempt += 1;
        let attempt = self.authorization_attempt;
        let lease = self.credentials.lease(CredentialSlot::Playback);
        let flow = crate::auth::begin(grant.clone());
        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel_signin = Some(cancel_tx);
        self.emit(Event::Playback(LocalPlayback::Authorizing));
        let browser_url = flow.url.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(error) = crate::opener::open(&browser_url) {
                log::warn!("unable to open a browser: {error}");
            }
        });

        let events = self.events.clone();
        let waker = self.waker.clone();
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = async {
                let code = crate::auth::wait_for_code_on_listener(listener, &flow.state, cancel_rx)
                    .await?;
                crate::auth::exchange_code(&http, &grant, &code, &flow.verifier).await
            }
            .await;
            match result {
                Ok(token) => {
                    let _ = commands.send(Command::PlaybackAuthorized {
                        access_token: token.access_token,
                        lease: lease.clone(),
                        attempt,
                    });
                }
                Err(error) => {
                    let message = error.to_string();
                    if !lease.current() {
                        let _ = commands.send(Command::PlaybackAuthEnded { attempt });
                        return;
                    }
                    if message.contains("cancelled") {
                        let _ = events.send(Event::Playback(LocalPlayback::Unavailable));
                    } else {
                        let _ = events.send(Event::Playback(LocalPlayback::Failed(message)));
                    }
                    waker.wake();
                    let _ = commands.send(Command::PlaybackAuthEnded { attempt });
                }
            }
        });
    }

    /// Starts the engine only for Premium accounts. librespot 0.8 calls
    /// `exit(1)` for Free accounts, which cannot be caught. If the plan is
    /// unknown, preserve the previous behavior and start the engine.
    pub(super) fn on_account_checked(&mut self, premium: Option<bool>) {
        self.premium = premium;
        if premium == Some(false) {
            self.album_type_lookup.clear_engine_work();
            self.playlist_header_lookup.clear_engine_work();
            self.carry_volume();
            if let Some(engine) = self.engine.take() {
                engine.shutdown();
            }
            self.stop_kept_player();
            self.pending_playback_grant = None;
            let credential_stored = self.playback_grant.is_some();
            if credential_stored {
                self.emit(Event::Playback(LocalPlayback::Failed(
                    PREMIUM_NEEDED.into(),
                )));
            }
            return;
        }
        self.resume_engine();
        // A sign-in restored over a running engine picks up the headers the
        // lapse held back.
        self.start_playlist_header_lookup();
    }
}
