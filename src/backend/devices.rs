//! Other devices: discovering and waking receivers, casting, resume checks and update checks.

use super::*;

/// A failed Connect probe setup must still reconcile departed provisional rows.
pub(super) fn receiver_snapshot(
    receivers: Vec<crate::zeroconf::Receiver>,
    resolve: impl FnOnce(
        Vec<crate::zeroconf::Receiver>,
    ) -> anyhow::Result<Vec<crate::zeroconf::Receiver>>,
) -> Vec<crate::zeroconf::Receiver> {
    let cast = receivers
        .iter()
        .filter(|receiver| receiver.cast)
        .cloned()
        .collect();
    match resolve(receivers) {
        Ok(receivers) => receivers,
        Err(error) => {
            log::debug!("no receivers found on the network: {error}");
            cast
        }
    }
}

impl Worker {
    // ---- receivers on the local network -----------------------------------

    /// Browses for receivers Spotify's device list does not know about. The
    /// browse blocks, so it runs off the runtime's worker threads.
    pub(super) fn discover_receivers(&mut self) {
        if self
            .receiver_discovery
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        let events = self.events.clone();
        let waker = self.waker.clone();
        let connect = Arc::clone(&self.connect);
        let updates = crate::zeroconf::ReceiverUpdates::default();
        self.receiver_discovery =
            Some(tokio::task::spawn_blocking(
                move || match crate::zeroconf::discover_with_updates(
                    std::time::Duration::from_secs(3),
                    |receivers| {
                        if updates.publish(receivers) {
                            let _ = events.send(Event::ReceiversProgress(updates.clone()));
                            waker.wake();
                        }
                    },
                )
                .map(|receivers| receiver_snapshot(receivers, crate::zeroconf::resolve_receivers))
                {
                    Ok(receivers) => {
                        connect.remember(&receivers);
                        let _ = events.send(Event::Receivers(receivers));
                        waker.wake();
                    }
                    Err(error) => log::debug!("no receivers found on the network: {error}"),
                },
            ));
    }

    /// Sends the stored playback credential to a receiver so it can sign in.
    pub(super) fn activate_receiver(&self, receiver: crate::zeroconf::Receiver) {
        if receiver.cast {
            return self.activate_cast(receiver);
        }
        let events = self.events.clone();
        let waker = self.waker.clone();
        let credentials = self
            .playback_grant
            .as_ref()
            .filter(|credentials| {
                credentials.username.as_deref()
                    == self.api.account().as_ref().map(|account| account.as_str())
            })
            .and_then(|credentials| crate::zeroconf::Credentials::from_playback(credentials).ok());
        let lease = self.credentials.lease(CredentialSlot::Playback);
        tokio::task::spawn_blocking(move || {
            let name = receiver.name.clone();
            let result = (|| -> Result<(), String> {
                if !lease.current() {
                    return Err("Sign-in changed before receiver activation.".into());
                }
                let credentials = credentials.ok_or_else(|| "Enable playback on this computer first, so there is an account to hand over".to_string())?;
                let http = crate::http::plain_blocking_builder()
                    // Receiver endpoints are private LAN addresses. Keep
                    // them off environment and OS proxies even when System
                    // mode is active.
                    .no_proxy()
                    .timeout(std::time::Duration::from_secs(8))
                    .build()
                    .map_err(|error| error.to_string())?;
                let info = crate::zeroconf::get_info(&http, &receiver)
                    .map_err(|error| error.to_string())?;
                if !lease.current() {
                    return Err("Sign-in changed before receiver activation.".into());
                }
                crate::zeroconf::add_user(&http, &receiver, &info, &credentials, "Spotifast")
                    .map_err(|error| error.to_string())
            })();
            let _ = events.send(Event::ReceiverActivated { name, result });
            waker.wake();
        });
    }

    /// The device the playback session's Connect cluster names as playing,
    /// if the session is this account's.
    pub(super) fn cluster_playing(&self) -> Option<String> {
        let account = self.api.account();
        self.engine
            .as_deref()
            .filter(|engine| same_account(&engine.session().username(), account.as_ref()))
            .and_then(Engine::active_device)
    }

    /// Starts Spotify on a Google Cast device and signs it in with a token
    /// that this session obtains for the device's Spotify client.
    pub(super) fn activate_cast(&self, receiver: crate::zeroconf::Receiver) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let session = self
            .engine
            .as_ref()
            .map(|engine| engine.session().clone())
            .filter(|session| same_account(&session.username(), self.api.account().as_ref()));
        let lease = self.credentials.lease(CredentialSlot::Playback);
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let name = receiver.name.clone();
            let result = (|| -> Result<(), String> {
                let session = session.ok_or_else(|| "Enable playback on this computer first, so there is an account to hand over".to_string())?;
                crate::cast::start(receiver.address, receiver.port, &name, |client, device| {
                    let token =
                        runtime.block_on(crate::cast::device_token(&session, client, device))?;
                    if !lease.current() {
                        anyhow::bail!("Sign-in changed before receiver activation.");
                    }
                    Ok(token)
                })
                .map_err(|error| format!("{error:#}"))
            })();
            let _ = events.send(Event::ReceiverActivated { name, result });
            waker.wake();
        });
    }

    pub(super) fn check_for_updates(&self, manual: bool, source: crate::updates::Source) {
        // A proxy still being restored or refused blocks the check, as it
        // blocks every other request.
        let usable = self.http.client().map(|_| ());
        let proxy = self.engine_config.proxy.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::task::spawn_blocking(move || {
            let result = usable.and_then(|()| {
                (|| {
                    let updater = crate::updates::updater(&proxy)?.with_source(source);
                    // Only a release whose signed checksums verify is
                    // announced, whether or not this copy can install it.
                    let Some(release) = updater.check()? else {
                        return Ok(None);
                    };
                    let support = crate::updates::support(&updater, &release).map_err(|error| {
                        anyhow::anyhow!("Couldn't verify version {}: {error:#}", release.version)
                    })?;
                    Ok(Some((release, support)))
                })()
                .map_err(|error: anyhow::Error| format!("{error:#}"))
            });
            let (result, support) = match result {
                Ok(Some((release, support))) => (Ok(Some(release)), Some(support)),
                Ok(None) => (Ok(None), None),
                Err(error) => (Err(error), None),
            };
            let _ = events.send(Event::UpdateChecked { manual, result });
            // After the release, so the window that opens on it knows.
            if let Some(support) = support {
                let _ = events.send(Event::UpdateSupport(support));
            }
            waker.wake();
        });
    }

    /// Verifies playback after reconnect and retries loads rejected while
    /// Spirc is still registering. Runs on the backend timer.
    pub(super) fn verify_resume(&mut self) {
        let Some((spec, attempts)) = self.resume_verify.take() else {
            return;
        };
        let Some(engine) = &self.engine else {
            return;
        };
        if engine.interrupted().is_some() && !engine.carrying() && !engine.reloading() {
            // Playback resumed or another track started. A song the player
            // carried through the reconnect still needs picking up, and a
            // stalled one loading again still needs to start.
            return;
        }
        if attempts >= 3 {
            log::warn!("gave up picking playback up again after {attempts} tries");
            self.stall_pickup = false;
            engine.abandon_reload();
            return;
        }
        log::info!(
            "restoring playback on the new session (try {})",
            attempts + 1
        );
        if let Err(error) = engine.resume(spec.clone()) {
            log::warn!("unable to pick playback up again: {error}");
        }
        self.resume_verify = Some((spec, attempts + 1));
        self.schedule_resume_check(4_000);
    }

    pub(super) fn schedule_resume_check(&self, delay_ms: u64) {
        let commands = self.commands.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            let _ = commands.send(Command::VerifyResume);
        });
    }
}
