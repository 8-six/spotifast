//! Answering Web API requests, with the playback session's fallbacks.

use super::*;

/// Newest episodes read from each saved podcast for Home's podcast shelf.
pub(super) const HOME_EPISODES_PER_SHOW: u32 = 5;

pub const PLAYLIST_PAGE_SIZE: u32 = 50;

/// Rows a session page holds while a sorted table loads the whole list:
/// two round trips per page, so a long list takes a handful of them
/// instead of dozens.
pub const PLAYLIST_BULK_PAGE_SIZE: u32 = 500;

/// Classify a request by the coverage and playlist permissions its source must provide.
pub(super) fn operation_for(api: &ApiGateway, request: &ApiRequest) -> Operation {
    match request {
        ApiRequest::Me => Operation::CanonicalAccount,
        ApiRequest::Devices
        | ApiRequest::PlaybackState { .. }
        | ApiRequest::Queue { .. }
        | ApiRequest::Remote { .. }
        | ApiRequest::Transfer { .. }
        | ApiRequest::ShufflePlay { .. }
        | ApiRequest::AddToQueue { .. }
        | ApiRequest::AddManyToQueue { .. } => Operation::Playback,
        ApiRequest::RecentlyPlayed { .. }
        | ApiRequest::TopTracks { .. }
        | ApiRequest::TopArtists { .. }
        | ApiRequest::SavedTracks { .. }
        | ApiRequest::SavedAlbums { .. }
        | ApiRequest::FollowedArtists { .. }
        | ApiRequest::SavedShows { .. }
        | ApiRequest::SavedEpisodes { .. }
        | ApiRequest::SetSaved { .. } => Operation::UserData,
        // Development Mode cannot answer membership for playlists it omits.
        ApiRequest::Contains { uris } => {
            if uris.iter().any(|uri| uri.starts_with("spotify:playlist:")) {
                Operation::UnsupportedDevelopmentMode
            } else {
                Operation::UserData
            }
        }
        ApiRequest::MyPlaylists { .. } => Operation::PlaylistLibrary,
        ApiRequest::CreatePlaylist { .. } => Operation::PlaylistCreation,
        ApiRequest::MadeForYou { .. } | ApiRequest::SearchPlaylists { .. } => {
            Operation::PlaylistSearch
        }
        ApiRequest::NewReleases { .. } => Operation::UserData,
        ApiRequest::NewReleaseTracks { .. } => Operation::Catalog,
        ApiRequest::HiddenSongs { .. } | ApiRequest::SetHiddenInPlaylist { .. } => {
            Operation::UserData
        }
        ApiRequest::SearchCatalogue { .. } => Operation::CatalogSearch,
        ApiRequest::Search { .. } => Operation::PlaylistSearch,
        ApiRequest::PlaySearch { kind, .. } | ApiRequest::SearchMore { kind, .. }
            if kind == "playlist" =>
        {
            Operation::PlaylistSearch
        }
        ApiRequest::PlaySearch { .. } | ApiRequest::SearchMore { .. } => Operation::CatalogSearch,
        ApiRequest::PlaylistCover {
            from_library: true, ..
        } => Operation::PlaylistLibrary,
        ApiRequest::Playlist { id, .. } | ApiRequest::PlaylistCover { id, .. } => {
            Operation::PlaylistMetadata(api.playlist_access(id))
        }
        ApiRequest::PlaylistItems { id, .. }
        | ApiRequest::PlaylistSample { id, .. }
        | ApiRequest::PlaylistHolds { id, .. }
        | ApiRequest::CheckPlaylistDuplicates {
            playlist_id: id, ..
        } => Operation::PlaylistItems(api.playlist_access(id)),
        ApiRequest::UploadPlaylistCover { id, .. }
        | ApiRequest::UpdatePlaylist { id, .. }
        | ApiRequest::FollowPlaylist { id, .. } => {
            Operation::PlaylistMutation(api.playlist_access(id))
        }
        ApiRequest::AddToPlaylist { playlist_id, .. }
        | ApiRequest::RemoveFromPlaylist { playlist_id, .. }
        | ApiRequest::ReorderPlaylist { playlist_id, .. } => {
            Operation::PlaylistMutation(api.playlist_access(playlist_id))
        }
        ApiRequest::ArtistTopTracks { .. } => Operation::ArtistTopTracks,
        ApiRequest::RelatedArtists { .. } => Operation::RelatedArtists,
        ApiRequest::ArtistPlaylists { .. } => Operation::PlaylistSearch,
        ApiRequest::Recommendations { .. } => Operation::UnsupportedDevelopmentMode,
        ApiRequest::Artist { .. }
        | ApiRequest::ArtistAlbums { .. }
        | ApiRequest::Album { .. }
        | ApiRequest::AlbumTracks { .. }
        | ApiRequest::AlbumQueueTracks { .. }
        | ApiRequest::Show { .. }
        | ApiRequest::ShowEpisodes { .. }
        | ApiRequest::HomeEpisodes { .. }
        | ApiRequest::Track { .. }
        | ApiRequest::Tracks { .. }
        | ApiRequest::Episode { .. } => Operation::Catalog,
    }
}

/// Records returned playlist ownership for later metadata and item routing.
pub(super) fn observe_playlists(api: &ApiGateway, response: &ApiResponse) {
    match response {
        ApiResponse::MadeForYou {
            result, top_mixes, ..
        } => {
            for playlists in [result, top_mixes].into_iter().flatten() {
                api.observe_playlists(playlists);
            }
        }
        ApiResponse::MyPlaylists {
            result: Ok(page), ..
        } => api.observe_playlists(&page.items),
        ApiResponse::ArtistPlaylists {
            result: Ok(playlists),
            ..
        } => api.observe_playlists(playlists),
        ApiResponse::Playlist {
            result: Ok(playlist),
            ..
        }
        | ApiResponse::PlaylistCreated(Ok(playlist)) => api.observe_playlist(playlist),
        ApiResponse::Search {
            result: Ok(results),
            ..
        }
        | ApiResponse::SearchMore {
            result: Ok(results),
            ..
        } => {
            if let Some(playlists) = &results.playlists {
                api.observe_playlists(&playlists.items);
            }
        }
        ApiResponse::SearchPlaylists {
            result: Ok(page), ..
        } => api.observe_playlists(&page.items),
        ApiResponse::PlaylistUpdated {
            id,
            result: Err(error),
        }
        | ApiResponse::PlaylistItemsChanged {
            id,
            result: Err(error),
            ..
        }
        | ApiResponse::PlaylistItems {
            id,
            result: Err(error),
            ..
        }
        | ApiResponse::PlaylistSample {
            id,
            result: Err(error),
            ..
        }
        | ApiResponse::PlaylistDuplicatesChecked {
            playlist_id: id,
            result: Err(error),
            ..
        }
        | ApiResponse::PlaylistFollowChanged {
            id,
            result: Err(error),
            ..
        } if error.status() == Some(403) => {
            api.invalidate_playlist_access(&PlaylistId::new(id.clone()));
        }
        _ => {}
    }
}

pub(super) const SHARED_MADE_FOR_YOU_TERMS: [&str; 4] =
    ["Discover Weekly", "Release Radar", "Daily Mix", "daylist"];

pub(super) const UNSUPPORTED_DJ_URI: &str = "spotify:playlist:37i9dQZF1EYkqdzj48dyYq";

/// The playback session of the signed-in account, for what only it can do.
pub(super) fn playback_session<'a>(
    api: &ApiGateway,
    engine: Option<&'a Engine>,
) -> ApiResult<&'a librespot_core::session::Session> {
    engine
        .filter(|engine| same_account(&engine.session().username(), api.account().as_ref()))
        .map(Engine::session)
        .ok_or_else(|| ApiError::Status {
            status: 503,
            message: "Hiding songs needs playback on this computer.".into(),
        })
}

pub(super) async fn shared_made_for_you(api: &ApiGateway) -> ApiResult<Vec<Playlist>> {
    let client = api.client_for(Operation::PlaylistSearch).await?;
    let _background_permit = client.background_permit().await;
    let mut playlists = Vec::new();
    let mut seen = HashSet::new();
    for term in SHARED_MADE_FOR_YOU_TERMS {
        let results = client.search(term, &["playlist"]).await?;
        let mut matching: Vec<_> = results
            .playlists
            .into_iter()
            .flat_map(|page| page.items)
            .filter(|playlist| shared_made_for_you_match(playlist, term))
            .filter(|playlist| seen.insert(playlist.name.to_ascii_lowercase()))
            .take(6)
            .collect();
        playlists.append(&mut matching);
    }
    log::debug!("Spotify route operation=MadeForYou source=shared-fallback");
    Ok(playlists)
}

/// Accepts only Spotify-owned fallback matches with supported playlist URIs.
pub(super) fn shared_made_for_you_match(playlist: &Playlist, term: &str) -> bool {
    let name = playlist.name.trim();
    let matches_name = name.eq_ignore_ascii_case(term)
        || (term == "Daily Mix"
            && name.strip_prefix("Daily Mix ").is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit())
            }));
    matches_name
        && playlist.uri != UNSUPPORTED_DJ_URI
        && playlist.owner.id.as_deref() == Some("spotify")
}

/// Searches through the shared app only when the playback-session read fails.
pub(super) async fn with_shared_made_for_you_fallback<F, Fut>(
    session_result: ApiResult<Vec<Playlist>>,
    fallback: F,
) -> (ApiResult<Vec<Playlist>>, bool, Vec<ApiSource>)
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ApiResult<Vec<Playlist>>>,
{
    match session_result {
        Ok(playlists) => (Ok(playlists), true, Vec::new()),
        Err(error) => {
            let mut expired = Vec::new();
            if let ApiError::SignInExpired { api_source } = &error {
                expired.push(*api_source);
            }
            log::warn!("Made for you session read failed; trying shared search fallback: {error}");
            let result = fallback().await;
            if let Err(ApiError::SignInExpired { api_source }) = &result
                && !expired.contains(api_source)
            {
                expired.push(*api_source);
            }
            (result, false, expired)
        }
    }
}

/// Tries the session Home route before the shared fallback and routes other API work.
pub(super) async fn handle(
    api: &ApiGateway,
    made_for_you: &crate::made_for_you::MadeForYou,
    new_releases: &crate::new_releases::NewReleases,
    connect: &crate::sonos::Controller,
    engine: Option<&Engine>,
    background_session: &tokio::sync::Semaphore,
    request: ApiRequest,
) -> (ApiResponse, Vec<ApiSource>) {
    if let ApiRequest::MadeForYou { generation, force } = request {
        let shelves = match engine
            .filter(|engine| same_account(&engine.session().username(), api.account().as_ref()))
        {
            Some(engine) => {
                let _background_permit = background_session.acquire().await.ok();
                let playback_account = engine.session().username();
                made_for_you
                    .load(engine.session(), force, || {
                        api.home_context_token(&playback_account)
                    })
                    .await
            }
            None => Err(ApiError::Status {
                status: 503,
                message: "The playback session is unavailable for Made for you.".into(),
            }),
        };
        let (session_result, top_mixes, home) = match shelves {
            Ok(shelves) => {
                if let Err(error) = &shelves.top_mixes {
                    log::warn!("Your top mixes session read failed: {error}");
                }
                (Ok(shelves.made_for_you), shelves.top_mixes, shelves.home)
            }
            Err(error) => (Err(error.clone()), Err(error.clone()), Err(error)),
        };
        let (result, personalized, expired) =
            with_shared_made_for_you_fallback(session_result, || async {
                shared_made_for_you(api).await
            })
            .await;
        return (
            ApiResponse::MadeForYou {
                generation,
                personalized,
                result,
                top_mixes,
                home,
            },
            expired,
        );
    }
    let session_engine =
        engine.filter(|engine| same_account(&engine.session().username(), api.account().as_ref()));
    if let ApiRequest::NewReleases { generation } = request {
        let mut expired = Vec::new();
        let result =
            match read_new_releases(api, new_releases, session_engine, background_session).await {
                Err(ApiError::SignInExpired { api_source }) => {
                    expired.push(api_source);
                    Err(ApiError::SignInExpired { api_source })
                }
                result => result,
            };
        return (ApiResponse::NewReleases { generation, result }, expired);
    }
    if let ApiRequest::NewReleaseTracks { albums, generation } = request {
        let mut expired = Vec::new();
        let result =
            match read_new_release_tracks(api, session_engine, background_session, &albums).await {
                Err(ApiError::SignInExpired { api_source }) => {
                    expired.push(api_source);
                    Err(ApiError::SignInExpired { api_source })
                }
                result => result,
            };
        return (
            ApiResponse::NewReleaseTracks { generation, result },
            expired,
        );
    }
    if let ApiRequest::HiddenSongs { generation } = request {
        let result = match playback_session(api, engine) {
            Ok(session) => {
                let _permit = background_session.acquire().await.ok();
                session_reads::hidden_songs(session)
                    .await
                    .map_err(|error| ApiError::Network(format!("{error:#}")))
            }
            Err(error) => Err(error),
        };
        return (ApiResponse::HiddenSongs { generation, result }, Vec::new());
    }
    if let ApiRequest::PlaylistHolds { id, uri } = request {
        let result = match playback_session(api, engine) {
            Ok(session) => {
                let _permit = background_session.acquire().await.ok();
                let wanted = std::slice::from_ref(&uri);
                let read = session_reads::playlist_duplicates(session, &id, wanted);
                match tokio::time::timeout(SESSION_READ_TIMEOUT, read).await {
                    Ok(Ok(found)) => Ok(!found.is_empty()),
                    Ok(Err(error)) => Err(ApiError::Network(format!("{error:#}"))),
                    Err(_) => Err(ApiError::Network("The read timed out.".into())),
                }
            }
            Err(error) => Err(error),
        };
        return (ApiResponse::PlaylistHolds { id, uri, result }, Vec::new());
    }
    if let ApiRequest::SetHiddenInPlaylist {
        playlist_uri,
        track_uri,
        hidden,
    } = request
    {
        let result = match playback_session(api, engine) {
            Ok(session) => session_reads::set_hidden(
                session,
                &playlist_uri,
                &track_uri,
                hidden,
                jiff::Timestamp::now().as_second(),
            )
            .await
            .map_err(|error| ApiError::Network(format!("{error:#}"))),
            Err(error) => Err(error),
        };
        return (
            ApiResponse::HiddenInPlaylistSet {
                playlist_uri,
                track_uri,
                hidden,
                result,
            },
            Vec::new(),
        );
    }
    // A duplicate check reads the whole list before the add it guards can
    // start. The session reads the list's URIs a thousand rows at a time;
    // the Web API pages fifty rows with every field, dozens of requests in a
    // row for a long list. The Web API still answers when the session cannot.
    if let ApiRequest::CheckPlaylistDuplicates {
        playlist_id,
        playlist_name,
        items,
        position,
    } = &request
        && let Some(engine) = session_engine
    {
        let uris: Vec<String> = items.iter().map(|item| item.uri().to_string()).collect();
        let read = session_reads::playlist_duplicates(engine.session(), playlist_id, &uris);
        match tokio::time::timeout(SESSION_READ_TIMEOUT, read).await {
            Ok(Ok(duplicates)) => {
                log::debug!("Spotify route operation=duplicate check source=session");
                return (
                    ApiResponse::PlaylistDuplicatesChecked {
                        result: Ok(duplicates),
                        playlist_id: playlist_id.clone(),
                        playlist_name: playlist_name.clone(),
                        items: items.clone(),
                        position: *position,
                    },
                    Vec::new(),
                );
            }
            Ok(Err(error)) => {
                log::debug!("session duplicate check failed; asking the Web API: {error:#}");
            }
            Err(_) => log::debug!("session duplicate check timed out; asking the Web API"),
        }
    }
    // A session that let a bulk page time out lately is not asked for bulk
    // pages on either session route; the Web API answers them.
    let mut session_stalled = stalled_bulk_page(
        &request,
        session_engine.is_some_and(|engine| engine.bulk_reads_paused()),
    );
    // A sorted or filtered table waits on every row. The session reads ten times as
    // many to a page as the Web API, without an app's rate limit; the usual
    // route still answers a page the session cannot.
    if let ApiRequest::PlaylistItems {
        id,
        offset,
        generation,
        bulk: true,
    } = &request
        && let Some(engine) = session_engine
        && !session_stalled
    {
        let read = session_reads::items(engine.session(), id, *offset, PLAYLIST_BULK_PAGE_SIZE);
        match tokio::time::timeout(SESSION_READ_TIMEOUT, read).await {
            Ok(Ok(page)) => {
                log::debug!("Spotify route operation=whole playlist source=session");
                let response = ApiResponse::PlaylistItems {
                    id: id.clone(),
                    offset: *offset,
                    generation: *generation,
                    result: Ok(page),
                };
                observe_playlists(api, &response);
                return (response, Vec::new());
            }
            Ok(Err(_)) => log::debug!("session bulk page failed; using the usual route"),
            Err(_) => {
                log::debug!("session bulk page timed out; using the Web API");
                engine.pause_bulk_reads();
                session_stalled = true;
            }
        }
    }
    let operation = operation_for(api, &request);
    // A session whose long-lived connection has dropped still answers over
    // its HTTP client, so the engine's presence is the only liveness test;
    // a read the session truly cannot make falls back to the Web API below.
    if !session_stalled
        && (api.session_serves(operation) || library_over_session(api, operation).await)
        && let Some(engine) = engine
            .filter(|engine| same_account(&engine.session().username(), api.account().as_ref()))
    {
        let response = {
            let _background_permit = if request.background() {
                background_session.acquire().await.ok()
            } else {
                None
            };
            let web = api.prerelease_http_client();
            over_session(engine, web.as_deref(), &request).await
        };
        if let Some(response) = response {
            log::debug!("Spotify route operation={operation:?} source=session");
            observe_playlists(api, &response);
            return (response, Vec::new());
        }
    }
    if let Some(engine) =
        engine.filter(|engine| same_account(&engine.session().username(), api.account().as_ref()))
        && let Some(response) = over_connect(engine, connect, &request).await
    {
        log::debug!("Spotify route operation={operation:?} source=connect");
        return (response, Vec::new());
    }
    let selected = api.client_for(operation).await;
    let _background_permit = if request.background() {
        match &selected {
            Ok(client) => client.background_permit().await,
            Err(_) => None,
        }
    } else {
        None
    };
    let expired = std::cell::Cell::new(None);
    macro_rules! routed {
        ($method:ident($($argument:expr),* $(,)?)) => {{
            let result = match &selected {
                Ok(client) => client.$method($($argument),*).await,
                Err(error) => Err(error.clone()),
            };
            if let Err(ApiError::SignInExpired { api_source }) = &result {
                expired.set(Some(*api_source));
            }
            result
        }};
    }

    // Spotify does not always flag a restricted device beforehand (a Sonos
    // another app is steering, say), and then refuses its player commands.
    let retry = command_device(&request).map(|_| request.clone());
    let response = match request {
        ApiRequest::Me => ApiResponse::Me(routed!(me())),
        ApiRequest::Devices => ApiResponse::Devices(routed!(devices())),
        ApiRequest::PlaybackState { seq } => ApiResponse::PlaybackState {
            seq,
            result: routed!(playback_state()),
        },
        ApiRequest::Queue { seq } => ApiResponse::Queue {
            seq,
            result: routed!(queue()),
        },
        ApiRequest::RecentlyPlayed {
            who,
            generation,
            before,
            limit,
        } => ApiResponse::RecentlyPlayed {
            who,
            generation,
            limit,
            result: routed!(recently_played(limit, None, before.as_deref())),
        },
        ApiRequest::TopTracks {
            period,
            offset,
            full,
            generation,
        } => ApiResponse::TopTracks {
            result: routed!(top_tracks(
                period.as_spotify(),
                if full { 50 } else { 20 },
                offset
            )),
            period,
            offset,
            full,
            generation,
        },
        ApiRequest::TopArtists { generation } => ApiResponse::TopArtists {
            generation,
            result: routed!(top_artists("medium_term", 20)).map(|page| page.items),
        },
        ApiRequest::Recommendations {
            seed_tracks,
            seed_artists,
            generation,
        } => ApiResponse::Recommendations {
            generation,
            result: routed!(recommendations(&seed_tracks, &seed_artists, 20)),
        },
        ApiRequest::MadeForYou { .. }
        | ApiRequest::NewReleases { .. }
        | ApiRequest::NewReleaseTracks { .. }
        | ApiRequest::HiddenSongs { .. }
        | ApiRequest::PlaylistHolds { .. }
        | ApiRequest::SetHiddenInPlaylist { .. } => unreachable!("handled before Web API routing"),
        ApiRequest::MyPlaylists { offset, generation } => ApiResponse::MyPlaylists {
            offset,
            generation,
            result: routed!(my_playlists(offset, 50)),
        },
        ApiRequest::Playlist { id, generation } => ApiResponse::Playlist {
            result: routed!(playlist(&id)),
            id,
            generation,
        },
        ApiRequest::PlaylistCover { id, from_library } => ApiResponse::PlaylistCover {
            // Startup's library list can already have a mosaic while the
            // individual playlist still has none. Read only the first page
            // for a newly created playlist, without replacing the library.
            result: if from_library {
                routed!(my_playlists(0, 50)).map(|page| {
                    page.items
                        .into_iter()
                        .find(|p| p.id == id)
                        .map(|p| p.images)
                        .unwrap_or_default()
                })
            } else {
                routed!(playlist_images(&id))
            },
            id,
        },
        ApiRequest::PlaylistItems {
            id,
            offset,
            generation,
            ..
        } => ApiResponse::PlaylistItems {
            result: routed!(playlist_items(&id, offset, PLAYLIST_PAGE_SIZE)),
            id,
            offset,
            generation,
        },
        ApiRequest::PlaylistSample {
            id,
            offset,
            generation,
        } => ApiResponse::PlaylistSample {
            result: routed!(playlist_items(&id, offset, PLAYLIST_PAGE_SIZE)),
            id,
            generation,
        },
        ApiRequest::CreatePlaylist {
            name,
            public,
            description,
        } => ApiResponse::PlaylistCreated(routed!(create_playlist(&name, public, &description))),
        ApiRequest::UploadPlaylistCover {
            id,
            request,
            previous_urls,
            cover,
        } => ApiResponse::PlaylistCoverUploaded {
            request,
            previous_urls,
            result: routed!(upload_playlist_cover(&id, &cover.encoded)),
            id,
            cover,
        },
        ApiRequest::UpdatePlaylist {
            id,
            name,
            description,
            public,
            collaborative,
        } => ApiResponse::PlaylistUpdated {
            result: routed!(update_playlist(
                &id,
                name.as_deref(),
                description.as_deref(),
                public,
                collaborative
            )),
            id,
        },
        ApiRequest::CheckPlaylistDuplicates {
            playlist_id,
            playlist_name,
            items,
            position,
        } => {
            let uris: Vec<String> = items.iter().map(|item| item.uri().to_string()).collect();
            ApiResponse::PlaylistDuplicatesChecked {
                result: routed!(playlist_duplicates(&playlist_id, &uris)),
                playlist_id,
                playlist_name,
                items,
                position,
            }
        }
        ApiRequest::AddToPlaylist {
            playlist_id,
            playlist_name,
            uris,
            position,
        } => ApiResponse::PlaylistItemsChanged {
            result: routed!(add_playlist_items(&playlist_id, &uris, position)),
            id: playlist_id,
            message: format!("Added to {playlist_name}"),
            added: true,
        },
        ApiRequest::RemoveFromPlaylist {
            playlist_id,
            uris,
            snapshot_id,
        } => ApiResponse::PlaylistItemsChanged {
            result: routed!(remove_playlist_items(
                &playlist_id,
                &uris,
                snapshot_id.as_deref()
            )),
            id: playlist_id,
            message: "Removed from playlist".to_string(),
            added: false,
        },
        ApiRequest::ReorderPlaylist {
            playlist_id,
            range_start,
            insert_before,
            snapshot_id,
        } => ApiResponse::PlaylistItemsChanged {
            result: routed!(reorder_playlist(
                &playlist_id,
                range_start,
                insert_before,
                snapshot_id.as_deref()
            )),
            id: playlist_id,
            message: String::new(),
            added: false,
        },
        ApiRequest::FollowPlaylist { id, follow } => ApiResponse::PlaylistFollowChanged {
            result: if follow {
                routed!(follow_playlist(&id))
            } else {
                routed!(unfollow_playlist(&id))
            },
            id,
            followed: follow,
        },
        ApiRequest::SavedTracks { offset, generation } => ApiResponse::SavedTracks {
            offset,
            generation,
            account_id: api.account().map(|account| account.as_str().to_string()),
            result: routed!(saved_tracks(offset, 50)),
        },
        ApiRequest::SavedAlbums { offset } => ApiResponse::SavedAlbums {
            offset,
            result: routed!(saved_albums(offset, 50)),
        },
        ApiRequest::FollowedArtists { after } => ApiResponse::FollowedArtists {
            result: routed!(followed_artists(after.as_deref(), 50)),
            after,
        },
        ApiRequest::SavedShows { offset } => ApiResponse::SavedShows {
            offset,
            result: routed!(saved_shows(offset, 50)),
        },
        ApiRequest::SavedEpisodes { offset } => ApiResponse::SavedEpisodes {
            offset,
            result: routed!(saved_episodes(offset, 50)),
        },
        ApiRequest::SetSaved { uris, saved } => ApiResponse::SavedChanged {
            result: if saved {
                routed!(save(&uris))
            } else {
                routed!(unsave(&uris))
            },
            uris,
            saved,
        },
        ApiRequest::Contains { uris } => ApiResponse::Contains {
            result: routed!(contains(&uris)),
            uris,
        },
        ApiRequest::Search { query, serial } => ApiResponse::Search {
            result: routed!(search(
                &query,
                &["track", "artist", "album", "playlist", "show", "episode"]
            )),
            query,
            serial,
        },
        ApiRequest::SearchCatalogue { query, serial } => ApiResponse::Search {
            result: routed!(search(
                &query,
                &["track", "artist", "album", "show", "episode"]
            )),
            query,
            serial,
        },
        ApiRequest::PlaySearch {
            kind,
            query,
            serial,
        } => ApiResponse::PlaySearch {
            result: routed!(search(&query, &[kind.as_str()])).map(|results| {
                // Spotify ranks each kind by relevance; the first is the match.
                match kind.as_str() {
                    "album" => results
                        .albums
                        .and_then(|p| p.items.into_iter().next())
                        .map(|a| a.uri),
                    "artist" => results
                        .artists
                        .and_then(|p| p.items.into_iter().next())
                        .map(|a| a.uri),
                    "playlist" => results
                        .playlists
                        .and_then(|p| p.items.into_iter().next())
                        .map(|p| p.uri),
                    _ => results
                        .tracks
                        .and_then(|p| p.items.into_iter().next())
                        .map(|t| t.uri),
                }
            }),
            query,
            serial,
        },
        ApiRequest::SearchMore {
            query,
            kind,
            offset,
            serial,
        } => ApiResponse::SearchMore {
            result: routed!(search_page(&query, &[kind.as_str()], offset)),
            query,
            kind,
            offset,
            serial,
        },
        ApiRequest::SearchPlaylists { query, serial } => ApiResponse::SearchPlaylists {
            result: routed!(search(&query, &["playlist"]))
                .map(|results| results.playlists.unwrap_or_default()),
            query,
            serial,
        },
        ApiRequest::Artist { id } => ApiResponse::Artist {
            result: routed!(artist(&id)),
            id,
        },
        ApiRequest::ArtistTopTracks { id, generation } => ApiResponse::ArtistTopTracks {
            generation,
            result: routed!(artist_top_tracks(&id)),
            id,
        },
        ApiRequest::ArtistAlbums { id, groups, offset } => ApiResponse::ArtistAlbums {
            result: routed!(artist_albums(&id, &groups, offset, 50)),
            id,
            groups,
            offset,
        },
        ApiRequest::RelatedArtists { id } => ApiResponse::RelatedArtists {
            result: routed!(related_artists(&id)),
            id,
        },
        ApiRequest::ArtistPlaylists { id, name } => ApiResponse::ArtistPlaylists {
            result: routed!(artist_playlists(&name)),
            id,
        },
        ApiRequest::Album { id } => ApiResponse::Album {
            result: routed!(album(&id)),
            id,
        },
        ApiRequest::AlbumTracks {
            id,
            offset,
            generation,
        } => ApiResponse::AlbumTracks {
            generation,
            result: routed!(album_tracks(&id, offset, 50)),
            id,
            offset,
        },
        ApiRequest::AlbumQueueTracks {
            id,
            offset,
            request,
        } => ApiResponse::AlbumQueueTracks {
            result: routed!(album_tracks(&id, offset, 50)),
            offset,
            request,
        },
        ApiRequest::Show { id } => ApiResponse::Show {
            result: routed!(show(&id)),
            id,
        },
        ApiRequest::ShowEpisodes { id, offset } => ApiResponse::ShowEpisodes {
            result: routed!(show_episodes(&id, offset, 50)),
            id,
            offset,
        },
        ApiRequest::HomeEpisodes {
            shows: asked,
            generation,
        } => {
            let mut answers = Vec::new();
            let mut failure = selected.as_ref().err().cloned();
            let mut reads = tokio::task::JoinSet::new();
            if let Ok(client) = &selected {
                for (index, show) in asked.into_iter().enumerate() {
                    let client = Arc::clone(client);
                    reads.spawn(async move {
                        let result = client
                            .show_episodes(&show.id, 0, HOME_EPISODES_PER_SHOW)
                            .await;
                        (index, show, result)
                    });
                }
            }
            while let Some(joined) = reads.join_next().await {
                // A read that panicked has already reported it; the others
                // still answer for their own shows.
                let Ok((index, show, result)) = joined else {
                    continue;
                };
                match result {
                    Ok(page) => answers.push((index, show, page.items)),
                    // A show that is gone answers on its own; a rate limit,
                    // an exhausted quota or a lost sign-in would answer the
                    // same for every show still to come, so stop the rest.
                    Err(error) => {
                        if let ApiError::SignInExpired { api_source } = &error {
                            expired.set(Some(*api_source));
                        }
                        let stop = !matches!(error, ApiError::Status { .. } | ApiError::Decode(_));
                        failure.get_or_insert(error);
                        if stop {
                            reads.abort_all();
                            break;
                        }
                    }
                }
            }
            answers.sort_by_key(|(index, ..)| *index);
            let shows: Vec<_> = answers
                .into_iter()
                .map(|(_, show, items)| (show, items))
                .collect();
            ApiResponse::HomeEpisodes {
                generation,
                result: match failure {
                    Some(error) if shows.is_empty() => Err(error),
                    _ => Ok(shows),
                },
            }
        }
        ApiRequest::Track { id } => ApiResponse::Track {
            result: routed!(track(&id)),
            id,
        },
        ApiRequest::Tracks { ids } => {
            let answers = match &selected {
                Ok(client) => client.tracks(&ids).await,
                Err(error) => ids.into_iter().map(|id| (id, Err(error.clone()))).collect(),
            };
            for (_, result) in &answers {
                if let Err(ApiError::SignInExpired { api_source }) = result {
                    expired.set(Some(*api_source));
                }
            }
            ApiResponse::Tracks(answers)
        }
        ApiRequest::Episode { id } => ApiResponse::Episode {
            result: routed!(episode(&id)),
            id,
        },
        ApiRequest::Remote {
            action,
            device_id,
            play,
            position_ms,
            percent,
            flag,
            repeat,
        } => {
            let device = device_id.as_deref();
            let result = match action {
                RemoteAction::Play => routed!(play(device, play.as_ref())),
                RemoteAction::Pause => routed!(pause(device)),
                RemoteAction::Next => routed!(next(device)),
                RemoteAction::Previous => routed!(previous(device)),
                RemoteAction::Seek => routed!(seek(position_ms, device)),
                RemoteAction::Volume { .. } => routed!(set_volume(percent, device)),
                RemoteAction::Shuffle => routed!(set_shuffle(flag, device)),
                RemoteAction::Repeat => routed!(set_repeat(&repeat, device)),
            };
            ApiResponse::Remote { action, result }
        }
        ApiRequest::ShufflePlay { device_id, play } => ApiResponse::Remote {
            action: RemoteAction::Play,
            result: routed!(shuffle_play(device_id.as_deref(), &play)),
        },
        ApiRequest::Transfer { device_id, play } => ApiResponse::Transferred {
            result: routed!(transfer(&device_id, play)),
            device_id,
        },
        ApiRequest::AddToQueue {
            uri,
            device_id,
            label,
        } => ApiResponse::QueueAdded {
            result: routed!(add_to_queue(&uri, device_id.as_deref())),
            label,
        },
        ApiRequest::AddManyToQueue {
            request,
            uris,
            device_id,
        } => {
            let (added, result) = match &selected {
                Ok(client) => client.add_many_to_queue(&uris, device_id.as_deref()).await,
                Err(error) => (0, Err(error.clone())),
            };
            if let Err(ApiError::SignInExpired { api_source }) = &result {
                expired.set(Some(*api_source));
            }
            ApiResponse::QueueBatchAdded {
                request,
                added,
                result,
            }
        }
    };
    if let Some(request) = retry
        && refused_as_restricted(&response)
        && let Some(engine) = engine
            .filter(|engine| same_account(&engine.session().username(), api.account().as_ref()))
    {
        // A command naming no device went to the one playing, which the Web
        // API reports without an id when it is a Sonos.
        let device = command_device(&request)
            .flatten()
            .map(str::to_owned)
            .or_else(|| engine.active_device());
        if let Some(device) = &device {
            connect.mark_restricted(device);
        }
        if let Some(response) = over_connect(engine, connect, &request).await {
            log::debug!("Spotify route operation={operation:?} source=connect after refusal");
            return (response, Vec::new());
        }
    }
    observe_playlists(api, &response);
    (response, expired.get().into_iter().collect())
}
