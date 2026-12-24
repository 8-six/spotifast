//! New releases from followed artists.

use super::*;

/// Each followed artist's newest albums and singles the New releases
/// fallback asks for.
pub(super) const NEW_RELEASES_PER_ARTIST: u32 = 10;

/// Search is an approximation, used only when Spotify's personalized Home
/// section cannot be read.
/// Releases from Spotify's own new-releases feed over the playback session,
/// or, when that cannot answer, from the Web API's followed artists.
pub(super) async fn read_new_releases(
    api: &ApiGateway,
    new_releases: &crate::new_releases::NewReleases,
    engine: Option<&Engine>,
    background_session: &tokio::sync::Semaphore,
) -> ApiResult<Vec<Album>> {
    if let Some(engine) = engine {
        let _permit = background_session.acquire().await.ok();
        match new_releases.feed(engine.session()).await {
            Ok(albums) => {
                log::debug!("Spotify route operation=NewReleases source=session");
                return Ok(albums);
            }
            Err(error) => {
                log::warn!("New releases session read failed; asking the Web API: {error}");
            }
        }
    }
    let account = api.account().map(|account| account.as_str().to_owned());
    if let Some(account) = &account
        && let Some(albums) = new_releases.cached_fallback(account).await
    {
        return Ok(albums);
    }
    let albums = followed_artist_releases(api).await?;
    if let Some(account) = &account {
        new_releases.keep_fallback(account, &albums).await;
    }
    log::debug!("Spotify route operation=NewReleases source=web-api");
    Ok(albums)
}

/// The latest albums and singles of the first followed artists, merged.
pub(super) async fn followed_artist_releases(api: &ApiGateway) -> ApiResult<Vec<Album>> {
    let client = api.client_for(Operation::UserData).await?;
    let mut artists = Vec::new();
    let mut after: Option<String> = None;
    while artists.len() < crate::new_releases::FALLBACK_ARTISTS {
        let page = client.followed_artists(after.as_deref(), 50).await?;
        let next = page.cursors.and_then(|cursors| cursors.after);
        let empty = page.items.is_empty();
        artists.extend(page.items);
        match next {
            Some(next) if !empty => after = Some(next),
            _ => break,
        }
    }
    artists.truncate(crate::new_releases::FALLBACK_ARTISTS);
    let catalog = api.client_for(Operation::Catalog).await?;
    let _permit = catalog.background_permit().await;
    let mut reads = tokio::task::JoinSet::new();
    for artist in artists {
        let catalog = Arc::clone(&catalog);
        reads.spawn(async move {
            catalog
                .artist_albums(&artist.id, "album,single", 0, NEW_RELEASES_PER_ARTIST)
                .await
        });
    }
    let mut pages = Vec::new();
    let mut failure = None;
    while let Some(joined) = reads.join_next().await {
        let Ok(result) = joined else {
            continue;
        };
        match result {
            Ok(page) => pages.push(page.items),
            // One artist gone answers alone; a rate limit, quota or lost
            // sign-in would answer the same for every artist left.
            Err(error) => {
                let stop = !matches!(error, ApiError::Status { .. } | ApiError::Decode(_));
                failure.get_or_insert(error);
                if stop {
                    reads.abort_all();
                    break;
                }
            }
        }
    }
    match failure {
        Some(error) if pages.is_empty() => Err(error),
        _ => Ok(crate::new_releases::merge_artist_releases(pages)),
    }
}

/// The songs of the releases on the New releases page, over the playback
/// session when it can answer, otherwise album by album from the Web API.
pub(super) async fn read_new_release_tracks(
    api: &ApiGateway,
    engine: Option<&Engine>,
    background_session: &tokio::sync::Semaphore,
    albums: &[Album],
) -> ApiResult<Vec<Track>> {
    if let Some(engine) = engine {
        let _permit = background_session.acquire().await.ok();
        match session_reads::album_tracks(engine.session(), albums).await {
            Ok(tracks) => return Ok(tracks),
            Err(session_reads::Failure::Definitive(error)) => return Err(error),
            Err(session_reads::Failure::Retry(error)) => {
                log::debug!("new release songs session read failed: {error}; asking the Web API");
            }
        }
    }
    let catalog = api.client_for(Operation::Catalog).await?;
    let _permit = catalog.background_permit().await;
    let mut reads = tokio::task::JoinSet::new();
    for (index, album) in albums.iter().cloned().enumerate() {
        let catalog = Arc::clone(&catalog);
        reads.spawn(async move {
            let result = catalog.album_tracks(&album.id, 0, 50).await;
            (index, album, result)
        });
    }
    let mut answers = Vec::new();
    let mut failure = None;
    while let Some(joined) = reads.join_next().await {
        let Ok((index, album, result)) = joined else {
            continue;
        };
        match result {
            Ok(page) => answers.push((index, album, page.items)),
            Err(error) => {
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
    let tracks: Vec<Track> = answers
        .into_iter()
        .flat_map(|(_, album, tracks)| {
            tracks.into_iter().map(move |mut track| {
                track.album = Some(album.clone());
                track
            })
        })
        .collect();
    match failure {
        Some(error) if tracks.is_empty() => Err(error),
        _ => Ok(tracks),
    }
}
