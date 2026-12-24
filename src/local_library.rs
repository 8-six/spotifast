//! The local files as a library: every song in the chosen folders, by album
//! and by artist.
//!
//! The songs are the ones librespot's own scan finds, so each has the
//! `spotify:local:` URI the player plays it by. Reading the folders waits
//! for the disk, so [`scan`] runs off the UI thread.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{Metadata, MetadataOptions, StandardTagKey, Tag};
use symphonia::core::probe::Hint;

/// One song in the folders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub uri: String,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// The album's own artist, or the song's where the tags name none.
    pub album_artist: String,
    pub disc: u32,
    pub number: u32,
    pub year: Option<u32>,
    pub duration_ms: u32,
}

/// An album or an artist: its songs, as positions in [`Index::songs`].
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    /// An album's artist; empty for an artist.
    pub artist: String,
    pub year: Option<u32>,
    pub songs: Vec<usize>,
}

/// Everything the folders hold, sorted for showing.
#[derive(Debug, Default)]
pub struct Index {
    /// By artist, then album, disc and track.
    pub songs: Vec<Song>,
    pub albums: Vec<Group>,
    pub artists: Vec<Group>,
}

/// Shown for a song whose tags name no artist or album.
pub const UNKNOWN: &str = "";

/// Reads the folders. Blocks for as long as the disk takes; a file already
/// read by the player or an earlier scan is not read again by librespot.
pub fn scan(folders: &[PathBuf]) -> Index {
    let found = librespot_playback::local_file::create_local_file_lookup(folders);
    let songs = found
        .iter()
        .filter_map(|(uri, path)| song(uri, path))
        .collect();
    index(songs)
}

/// The song at `path`, named as the URI the player plays it by names it.
fn song(uri: &librespot_core::SpotifyUri, path: &Path) -> Option<Song> {
    let librespot_core::SpotifyUri::Local {
        artist,
        album_title,
        track_title,
        duration,
    } = uri
    else {
        return None;
    };
    let artist = decoded(artist);
    let tags = tags(path);
    let album_artist = tags.album_artist.unwrap_or_else(|| artist.clone());
    Some(Song {
        uri: uri.to_uri(),
        path: path.to_path_buf(),
        title: decoded(track_title),
        album: decoded(album_title),
        artist,
        album_artist,
        disc: tags.disc.unwrap_or(1),
        number: tags.number.unwrap_or(0),
        year: tags.year,
        duration_ms: u32::try_from(duration.as_millis().min(u128::from(u32::MAX)))
            .unwrap_or(u32::MAX),
    })
}

/// A part of a `spotify:local:` URI as text.
fn decoded(part: &str) -> String {
    let spaced = part.replace('+', " ");
    percent_encoding::percent_decode_str(&spaced)
        .decode_utf8_lossy()
        .trim_matches(|c: char| c.is_whitespace() || c == '\0')
        .to_string()
}

#[derive(Default)]
struct Extra {
    album_artist: Option<String>,
    disc: Option<u32>,
    number: Option<u32>,
    year: Option<u32>,
}

/// The tags the URI does not carry.
fn tags(path: &Path) -> Extra {
    let mut extra = Extra::default();
    let Ok(file) = File::open(path) else {
        return extra;
    };
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let Ok(mut probed) = symphonia::default::get_probe().format(
        &hint,
        source,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    ) else {
        return extra;
    };
    let mut read = |metadata: Metadata<'_>| {
        let mut metadata = metadata;
        if let Some(revision) = metadata.skip_to_latest() {
            for tag in revision.tags() {
                take(&mut extra, tag);
            }
        }
    };
    if let Some(metadata) = probed.metadata.get() {
        read(metadata);
    }
    read(probed.format.metadata());
    extra
}

fn take(extra: &mut Extra, tag: &Tag) {
    let value = tag.value.to_string();
    let value = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    // "3/12" is the third of twelve.
    let leading = || {
        value
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .and_then(|digits| digits.parse::<u32>().ok())
    };
    match tag.std_key {
        Some(StandardTagKey::AlbumArtist) if !value.is_empty() => {
            extra.album_artist = Some(value.to_string());
        }
        Some(StandardTagKey::TrackNumber) => extra.number = leading().or(extra.number),
        Some(StandardTagKey::DiscNumber) => extra.disc = leading().or(extra.disc),
        Some(StandardTagKey::Date | StandardTagKey::ReleaseDate | StandardTagKey::OriginalDate) => {
            extra.year = leading().filter(|&year| year > 0).or(extra.year);
        }
        _ => {}
    }
}

fn folded(text: &str) -> String {
    text.to_lowercase()
}

/// Sorts the songs and groups them into albums and artists.
pub fn index(mut songs: Vec<Song>) -> Index {
    songs.sort_by_cached_key(|song| {
        (
            folded(&song.album_artist),
            folded(&song.album),
            song.disc,
            song.number,
            folded(&song.title),
            song.path.clone(),
        )
    });
    let mut albums: BTreeMap<(String, String), Group> = BTreeMap::new();
    let mut artists: BTreeMap<String, Group> = BTreeMap::new();
    for (at, song) in songs.iter().enumerate() {
        let album = albums
            .entry((folded(&song.album_artist), folded(&song.album)))
            .or_insert_with(|| Group {
                name: song.album.clone(),
                artist: song.album_artist.clone(),
                year: song.year,
                songs: Vec::new(),
            });
        album.year = album.year.or(song.year);
        album.songs.push(at);
        artists
            .entry(folded(&song.artist))
            .or_insert_with(|| Group {
                name: song.artist.clone(),
                artist: String::new(),
                year: None,
                songs: Vec::new(),
            })
            .songs
            .push(at);
    }
    Index {
        albums: albums.into_values().collect(),
        artists: artists.into_values().collect(),
        songs,
    }
}

impl Index {
    /// Whether every word of `query` is in the song's title, artist or
    /// album.
    pub fn matches(&self, song: usize, query: &str) -> bool {
        let Some(song) = self.songs.get(song) else {
            return false;
        };
        let text = folded(&format!("{} {} {}", song.title, song.artist, song.album));
        query
            .split_whitespace()
            .all(|word| text.contains(&folded(word)))
    }

    pub fn duration(&self, songs: &[usize]) -> Duration {
        Duration::from_millis(
            songs
                .iter()
                .filter_map(|&at| self.songs.get(at))
                .map(|song| u64::from(song.duration_ms))
                .sum(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(artist: &str, album: &str, number: u32, title: &str) -> Song {
        Song {
            uri: format!("spotify:local:{artist}:{album}:{title}:1"),
            title: title.into(),
            artist: artist.into(),
            album_artist: artist.into(),
            album: album.into(),
            disc: 1,
            number,
            duration_ms: 1000,
            ..Song::default()
        }
    }

    #[test]
    fn songs_are_grouped_by_album_and_artist_in_track_order() {
        let mut guest = song("Ana", "First", 3, "Duet");
        guest.artist = "Bo".into();
        let index = index(vec![
            song("zed", "Z", 1, "Last"),
            song("Ana", "First", 2, "Second"),
            guest,
            song("ana", "first", 1, "Opener"),
        ]);
        let titles: Vec<&str> = index.songs.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Opener", "Second", "Duet", "Last"]);
        // One album whatever the capitals, with its guest's song in it.
        assert_eq!(index.albums.len(), 2);
        assert_eq!(index.albums[0].songs, [0, 1, 2]);
        let artists: Vec<&str> = index.artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(artists, ["ana", "Bo", "zed"]);
        assert!(index.matches(2, "duet bo"));
        assert!(!index.matches(2, "duet zed"));
        assert_eq!(
            index.duration(&index.albums[0].songs),
            Duration::from_secs(3)
        );
    }

    #[test]
    fn a_folder_is_read_with_its_tags() {
        let dir = std::env::temp_dir().join(format!("spotifast-library-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tone.mp3"), include_bytes!("testdata/tone.mp3")).unwrap();
        let found = scan(std::slice::from_ref(&dir));
        assert_eq!(found.songs.len(), 1);
        let song = &found.songs[0];
        assert_eq!(
            (
                song.title.as_str(),
                song.artist.as_str(),
                song.album.as_str()
            ),
            ("Tone", "Tester", "Probe")
        );
        assert!(song.uri.starts_with("spotify:local:Tester:Probe:Tone:"));
        assert_eq!(song.number, 2, "the second of five");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn uri_parts_read_as_text() {
        assert_eq!(decoded("Sigur+R%C3%B3s"), "Sigur Rós");
        assert_eq!(decoded("a%2Bb"), "a+b");
    }
}
