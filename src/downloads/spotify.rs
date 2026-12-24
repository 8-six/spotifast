//! Spotify as a download source: metadata and song lists through the
//! librespot session, and the files from the same CDN playback streams from.
//!
//! The files arrive encrypted and stay so. No audio key is asked for here.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use http_body_util::BodyExt;
use librespot_core::{
    FileId, SpotifyUri, cdn_url::CdnUrl, error::ErrorKind, http_client::HttpClient,
    session::Session,
};
use librespot_metadata::{
    Album, Metadata, Playlist, Show,
    audio::{AudioFileFormat, AudioItem, UniqueFields},
};

use super::index::LIKED;
use super::source::{Audio, Chunk, FetchError, Members, Source};

/// How long to rest when Spotify limits requests without saying for how long.
const RATE_LIMIT_REST: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Spotify {
    session: Mutex<Option<Session>>,
    /// Where each file is served from, until the address expires.
    addresses: Mutex<HashMap<String, CdnUrl>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The formats librespot's player tries for a quality, in its order. The
/// download has to be the file the player will ask for.
fn formats(bitrate: u16) -> [AudioFileFormat; 7] {
    use AudioFileFormat::{
        MP3_96, MP3_160, MP3_256, MP3_320, OGG_VORBIS_96, OGG_VORBIS_160, OGG_VORBIS_320,
    };
    match bitrate {
        96 => [
            OGG_VORBIS_96,
            MP3_96,
            OGG_VORBIS_160,
            MP3_160,
            MP3_256,
            OGG_VORBIS_320,
            MP3_320,
        ],
        160 => [
            OGG_VORBIS_160,
            MP3_160,
            OGG_VORBIS_96,
            MP3_96,
            MP3_256,
            OGG_VORBIS_320,
            MP3_320,
        ],
        _ => [
            OGG_VORBIS_320,
            MP3_320,
            MP3_256,
            OGG_VORBIS_160,
            MP3_160,
            OGG_VORBIS_96,
            MP3_96,
        ],
    }
}

fn file_id(hex: &str) -> Option<FileId> {
    if hex.len() != 40 || !hex.is_ascii() {
        return None;
    }
    let mut id = [0; 20];
    for (index, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(FileId::from_raw(&id))
}

/// The size of the whole file, from a `Content-Range` header.
fn whole_size(content_range: &str) -> Option<u64> {
    content_range.rsplit_once('/')?.1.trim().parse().ok()
}

impl Spotify {
    /// Returns whether there was a session before.
    pub fn set_session(&self, session: Option<Session>) -> bool {
        std::mem::replace(&mut *lock(&self.session), session).is_some()
    }

    fn session(&self) -> Result<Session, FetchError> {
        lock(&self.session)
            .clone()
            .filter(|session| !session.is_invalid())
            .ok_or(FetchError::Offline)
    }

    fn classify(&self, error: librespot_core::Error) -> FetchError {
        if self.session().is_err() {
            return FetchError::Offline;
        }
        match error.kind {
            ErrorKind::NotFound | ErrorKind::PermissionDenied | ErrorKind::FailedPrecondition => {
                FetchError::Unavailable
            }
            ErrorKind::ResourceExhausted => FetchError::RateLimited(RATE_LIMIT_REST),
            _ => FetchError::Failed(error.to_string()),
        }
    }

    /// Liked Songs, newest first, from the account's collection set.
    async fn liked(&self, session: &Session) -> Result<Members, FetchError> {
        let mut songs = Vec::new();
        let mut token = String::new();
        // Spotify pages the set; a page that repeats its token would loop.
        for _ in 0..400 {
            let page = session
                .spclient()
                .get_collection_page("collection", &token, 500)
                .await
                .map_err(|error| self.classify(error))?;
            songs.extend(
                page.items
                    .iter()
                    .filter(|item| !item.is_removed && item.uri.starts_with("spotify:track:"))
                    .map(|item| (item.added_at, item.uri.clone())),
            );
            if page.next_page_token.is_empty() || page.next_page_token == token {
                songs.sort_by_key(|(added_at, _)| std::cmp::Reverse(*added_at));
                return Ok(Members {
                    uris: songs.into_iter().map(|(_, uri)| uri).collect(),
                    complete: true,
                });
            }
            token = page.next_page_token;
        }
        Err(FetchError::Failed("Spotify kept paging Liked Songs".into()))
    }

    async fn item(&self, session: &Session, uri: SpotifyUri) -> Result<AudioItem, FetchError> {
        let item = AudioItem::get_file(session, uri)
            .await
            .map_err(|error| self.classify(error))?;
        if item.availability.is_err() {
            return Err(FetchError::Unavailable);
        }
        if !item.files.is_empty() {
            return Ok(item);
        }
        // A relinked song plays as one of its alternatives, as librespot does.
        for alternative in item
            .alternatives
            .iter()
            .flat_map(|alternatives| alternatives.0.iter())
        {
            if let Ok(found) = AudioItem::get_file(session, alternative.clone()).await
                && found.availability.is_ok()
                && !found.files.is_empty()
            {
                return Ok(found);
            }
        }
        Err(FetchError::Unavailable)
    }

    async fn address(&self, session: &Session, file: &str) -> Result<String, FetchError> {
        let cached = lock(&self.addresses)
            .get(file)
            .and_then(|address| address.try_get_urls().ok()?.first().map(|u| u.to_string()));
        if let Some(address) = cached {
            return Ok(address);
        }
        let id = file_id(file).ok_or(FetchError::Unavailable)?;
        let resolved = CdnUrl::new(id)
            .resolve_audio(session)
            .await
            .map_err(|error| {
                log::warn!("downloads: storage-resolve failed for file {file}: {error}");
                self.classify(error)
            })?;
        let address = resolved
            .try_get_urls()
            .map_err(|error| self.classify(error))?
            .first()
            .map(|url| url.to_string())
            .ok_or(FetchError::Unavailable)?;
        lock(&self.addresses).insert(file.to_owned(), resolved);
        Ok(address)
    }

    async fn request(
        &self,
        session: &Session,
        address: &str,
        offset: u64,
        length: u64,
    ) -> Result<Chunk, FetchError> {
        let mut response = session
            .spclient()
            .stream_from_cdn(address, offset as usize, length as usize)
            .map_err(|error| self.classify(error))?;
        let response = futures_util::StreamExt::next(&mut response)
            .await
            .ok_or_else(|| FetchError::Failed("no answer".into()))?
            .map_err(|error| FetchError::Failed(error.to_string()))?;
        let status = response.status().as_u16();
        if status == 429 {
            return Err(FetchError::RateLimited(
                HttpClient::get_retry_after(response.headers()).unwrap_or(RATE_LIMIT_REST),
            ));
        }
        if status != 206 {
            return Err(FetchError::Failed(format!("Spotify answered {status}")));
        }
        let size = response
            .headers()
            .get("content-range")
            .and_then(|value| value.to_str().ok())
            .and_then(whole_size)
            .ok_or_else(|| FetchError::Failed("no file size in the answer".into()))?;
        let bytes = response
            .into_body()
            .collect()
            .await
            .map_err(|error| FetchError::Failed(error.to_string()))?
            .to_bytes()
            .to_vec();
        Ok(Chunk { bytes, size })
    }
}

impl Source for Spotify {
    fn ready(&self) -> bool {
        self.session().is_ok()
    }

    async fn resolve(&self, uri: &str, bitrate: u16) -> Result<Audio, FetchError> {
        let session = self.session()?;
        let parsed = SpotifyUri::from_uri(uri).map_err(|_| FetchError::Unavailable)?;
        let item = self.item(&session, parsed).await.inspect_err(|error| {
            log::warn!("downloads: no metadata for {uri}: {error:?}");
        })?;
        let file = formats(bitrate)
            .iter()
            .find_map(|format| item.files.get(format))
            .ok_or(FetchError::Unavailable)?
            .to_base16();
        let subtitle = match &item.unique_fields {
            UniqueFields::Track { artists, .. } => artists
                .iter()
                .map(|artist| artist.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            UniqueFields::Episode { show_name, .. } => show_name.clone(),
            UniqueFields::Local { .. } => return Err(FetchError::Unavailable),
        };
        // The smallest cover that still fills a list row on a dense screen.
        let image = item
            .covers
            .iter()
            .filter(|cover| cover.width >= 200)
            .min_by_key(|cover| cover.width)
            .or_else(|| item.covers.iter().max_by_key(|cover| cover.width))
            .map(|cover| cover.url.clone());
        Ok(Audio {
            file,
            title: item.name,
            subtitle,
            image,
            duration_ms: item.duration_ms,
        })
    }

    async fn members(&self, uri: &str) -> Result<Members, FetchError> {
        let session = self.session()?;
        if uri == LIKED {
            return self.liked(&session).await;
        }
        let parsed = SpotifyUri::from_uri(uri).map_err(|_| FetchError::Unavailable)?;
        let classify = |error| self.classify(error);
        let (uris, complete) = match &parsed {
            SpotifyUri::Playlist { .. } => {
                let list = Playlist::get(&session, &parsed).await.map_err(classify)?;
                let uris: Vec<String> = list.tracks().map(SpotifyUri::to_uri).collect();
                let complete = !list.contents.is_truncated && uris.len() as i32 == list.length;
                (uris, complete)
            }
            SpotifyUri::Album { .. } => {
                let album = Album::get(&session, &parsed).await.map_err(classify)?;
                let uris: Vec<String> = album.tracks().map(SpotifyUri::to_uri).collect();
                let complete = !uris.is_empty();
                (uris, complete)
            }
            SpotifyUri::Show { .. } => {
                let show = Show::get(&session, &parsed).await.map_err(classify)?;
                let uris: Vec<String> = show.episodes.iter().map(SpotifyUri::to_uri).collect();
                let complete = !uris.is_empty();
                (uris, complete)
            }
            _ => return Err(FetchError::Unavailable),
        };
        Ok(Members { uris, complete })
    }

    async fn fetch(&self, file: &str, offset: u64, length: u64) -> Result<Chunk, FetchError> {
        let session = self.session()?;
        let address = self.address(&session, file).await?;
        let answer = tokio::time::timeout(
            REQUEST_TIMEOUT,
            self.request(&session, &address, offset, length),
        )
        .await
        .unwrap_or_else(|_| Err(FetchError::Failed("timed out".into())));
        if let Err(error) = &answer {
            // The address carries a token, so it stays out of the log.
            log::warn!("downloads: CDN range {offset}+{length} of file {file} failed: {error:?}");
        }
        if matches!(answer, Err(FetchError::Failed(_))) {
            // The address may have expired: ask for another next time.
            lock(&self.addresses).remove(file);
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_ranges_parse() {
        let hex = "00112233445566778899aabbccddeeff00112233";
        assert_eq!(file_id(hex).map(|id| id.to_base16()).as_deref(), Some(hex));
        assert_eq!(file_id("zz"), None);
        assert_eq!(whole_size("bytes 0-0/1234"), Some(1234));
        assert_eq!(whole_size("bytes 0-0/*"), None);
    }
}
