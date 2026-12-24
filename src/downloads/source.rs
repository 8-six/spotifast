//! Where downloads come from, behind a trait so the queue runs against a fake
//! in tests. Nothing here asks Spotify for an audio key, and nothing decrypts.

use std::future::Future;
use std::time::Duration;

/// The audio file that plays a song or episode, and what to call it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Audio {
    /// The file's id in hex.
    pub file: String,
    pub title: String,
    pub subtitle: String,
    pub image: Option<String>,
    pub duration_ms: u32,
}

/// The songs or episodes a collection holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Members {
    pub uris: Vec<String>,
    /// Whether this is the whole list. Songs are only ever dropped from a
    /// download on the word of a whole one.
    pub complete: bool,
}

/// A stretch of a file, with the whole file's size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub bytes: Vec<u8>,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// No session: wait for one, without blaming the item.
    Offline,
    RateLimited(Duration),
    Unavailable,
    /// Worth trying again shortly.
    Failed(String),
}

pub trait Source: Send + Sync + 'static {
    /// Whether anything can be asked now.
    fn ready(&self) -> bool;

    /// The file playback asks for at `bitrate` kbit/s.
    fn resolve(
        &self,
        uri: &str,
        bitrate: u16,
    ) -> impl Future<Output = Result<Audio, FetchError>> + Send;

    fn members(&self, uri: &str) -> impl Future<Output = Result<Members, FetchError>> + Send;

    /// At most `length` bytes of `file` from `offset`.
    fn fetch(
        &self,
        file: &str,
        offset: u64,
        length: u64,
    ) -> impl Future<Output = Result<Chunk, FetchError>> + Send;
}
