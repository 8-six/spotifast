//! Reads that go over the playback session when the Web API cannot answer.

use super::*;

/// How long a session read may take before the Web API is asked instead:
/// what the Web API's own requests get. A stalled line otherwise waits on
/// the operating system, which is far longer than a page should spin.
pub(super) const SESSION_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether the playlist library is read from the playback session's
/// rootlist: when the shared app, which lists it with every field, cannot
/// answer now, because it is still verifying sign-in or waiting out a rate
/// limit (#698, #816). A personal app lists only part of it, leaving out
/// Spotify's own playlists, so it is no substitute.
pub(super) async fn library_over_session(api: &ApiGateway, operation: Operation) -> bool {
    operation == Operation::PlaylistLibrary && !api.shared_available().await
}

/// Answers a supported read over the streaming session. `None` when the
/// session could not, leaving the request to the Web API.
pub(super) async fn over_session(
    engine: &Engine,
    web: Option<&ApiClient>,
    request: &ApiRequest,
) -> Option<ApiResponse> {
    let session = engine.session();
    let read = async {
        Some(match session_read(request)? {
            SessionRead::Header { id } => SessionAnswer::Header(Box::new(settle(
                session_reads::playlist(session, id).await,
            )?)),
            SessionRead::Rows { id, offset } => SessionAnswer::Rows(settle(
                session_reads::items(session, id, offset, PLAYLIST_PAGE_SIZE).await,
            )?),
            SessionRead::Sample { id, offset } => SessionAnswer::Rows(settle(
                session_reads::sample(session, id, offset, PLAYLIST_PAGE_SIZE).await,
            )?),
            SessionRead::ArtistTop { id } => SessionAnswer::ArtistTop(settle(
                session_reads::artist_top_tracks(session, id).await,
            )?),
            SessionRead::RelatedArtists { id } => SessionAnswer::RelatedArtists(settle(
                session_reads::related_artists(session, web?, id).await,
            )?),
            SessionRead::Library => {
                SessionAnswer::Library(settle(session_reads::library(session).await)?)
            }
        })
    };
    let Ok(answer) = tokio::time::timeout(SESSION_READ_TIMEOUT, read).await else {
        log::debug!("session read timed out; asking the Web API");
        return None;
    };
    session_response(request, answer?)
}

/// The read a request asks of the session: artist cards or popular tracks,
/// a playlist's header, a page of rows, or a sample of who added them.
/// Anything else is the Web API's even where the session serves the
/// operation; a duplicate check asks the session before routing.
#[derive(Debug, PartialEq)]
pub(super) enum SessionRead<'a> {
    RelatedArtists {
        id: &'a str,
    },
    ArtistTop {
        id: &'a str,
    },
    Header {
        id: &'a str,
    },
    Rows {
        id: &'a str,
        offset: u32,
    },
    Sample {
        id: &'a str,
        offset: u32,
    },
    /// The whole playlist library, whichever page was asked for.
    Library,
}

pub(super) fn session_read(request: &ApiRequest) -> Option<SessionRead<'_>> {
    Some(match request {
        ApiRequest::RelatedArtists { id } => SessionRead::RelatedArtists { id },
        ApiRequest::ArtistTopTracks { id, .. } => SessionRead::ArtistTop { id },
        ApiRequest::Playlist { id, .. } => SessionRead::Header { id },
        ApiRequest::PlaylistItems { id, offset, .. } => SessionRead::Rows {
            id,
            offset: *offset,
        },
        ApiRequest::PlaylistSample { id, offset, .. } => SessionRead::Sample {
            id,
            offset: *offset,
        },
        ApiRequest::MyPlaylists { .. } => SessionRead::Library,
        _ => return None,
    })
}

/// What the session read: artist cards or tracks, a playlist's header,
/// a page of its rows, or the whole playlist library.
pub(super) enum SessionAnswer {
    RelatedArtists(ApiResult<Vec<Artist>>),
    ArtistTop(ApiResult<Vec<Track>>),
    Header(Box<ApiResult<Playlist>>),
    Rows(ApiResult<Page<PlaylistItem>>),
    Library(ApiResult<Vec<Playlist>>),
}

/// The response a session answer becomes, carrying the request's own id,
/// offset, and generation so the app matches it to the page that asked.
pub(super) fn session_response(request: &ApiRequest, answer: SessionAnswer) -> Option<ApiResponse> {
    Some(match (request, answer) {
        (ApiRequest::RelatedArtists { id }, SessionAnswer::RelatedArtists(result)) => {
            ApiResponse::RelatedArtists {
                id: id.clone(),
                result,
            }
        }
        (ApiRequest::ArtistTopTracks { id, generation }, SessionAnswer::ArtistTop(result)) => {
            ApiResponse::ArtistTopTracks {
                id: id.clone(),
                generation: *generation,
                result,
            }
        }
        (ApiRequest::Playlist { id, generation }, SessionAnswer::Header(result)) => {
            ApiResponse::Playlist {
                id: id.clone(),
                generation: *generation,
                result: *result,
            }
        }
        (
            ApiRequest::PlaylistItems {
                id,
                offset,
                generation,
                ..
            },
            SessionAnswer::Rows(result),
        ) => ApiResponse::PlaylistItems {
            id: id.clone(),
            offset: *offset,
            generation: *generation,
            result,
        },
        (ApiRequest::PlaylistSample { id, generation, .. }, SessionAnswer::Rows(result)) => {
            ApiResponse::PlaylistSample {
                id: id.clone(),
                generation: *generation,
                result,
            }
        }
        // The session reads the library whole, so its answer starts the
        // list over at the top, whichever page of a Web API load asked: it
        // holds every row that load had shown, and the rest.
        (ApiRequest::MyPlaylists { generation, .. }, SessionAnswer::Library(result)) => {
            ApiResponse::MyPlaylists {
                offset: 0,
                generation: *generation,
                result: result.map(Page::whole),
            }
        }
        _ => return None,
    })
}

/// A session answer as the Web API would have given it. A final refusal is
/// shown as such; a dropped line leaves the Web API to try.
pub(super) fn settle<T>(result: Result<T, session_reads::Failure>) -> Option<ApiResult<T>> {
    match result {
        Ok(value) => Some(Ok(value)),
        Err(session_reads::Failure::Definitive(error)) => Some(Err(error)),
        Err(session_reads::Failure::Retry(error)) => {
            log::debug!("session read failed: {error}; asking the Web API");
            None
        }
    }
}

/// Spotify's transcription of the track, when the local session can ask for
/// one. Answers are cached like LRCLIB's, "none" included; `None` falls
/// back to LRCLIB.
pub(super) async fn spotify_lyrics(
    engine: Option<Arc<Engine>>,
    uri: &str,
    cache_dir: &std::path::Path,
) -> Option<crate::lyrics::Lyrics> {
    let id = uri.strip_prefix("spotify:track:")?;
    // Answers from before the request named the cover are kept only for what
    // they found: nearly all their "none"s were the request's doing.
    let path = cache_dir.join(format!("spotify-v2-{id}.json"));
    let before = cache_dir.join(format!("spotify-{id}.json"));
    if let Some(cached) = crate::lyrics::cached(&path) {
        return cached;
    }
    if let Some(Some(found)) = crate::lyrics::cached(&before) {
        return Some(found);
    }
    let found_before = || {
        crate::lyrics::previously_found(&path).or_else(|| crate::lyrics::previously_found(&before))
    };
    let Some(engine) = engine else {
        return found_before();
    };
    match engine.lyrics_json(uri).await {
        Ok(json) => {
            let found = json.as_ref().and_then(crate::lyrics::from_spotify);
            crate::lyrics::store(&path, &found);
            found
        }
        Err(error) => {
            log::debug!("spotify lyrics unavailable: {error:#}");
            found_before()
        }
    }
}
