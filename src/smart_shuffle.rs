//! Spotifast's own smart shuffle.
//!
//! Spotify keeps Smart Shuffle to its own clients. This orders a list on
//! this computer instead: it spreads each artist evenly, keeps one album
//! from following itself, sends recently played songs to the back, and mixes
//! in songs from a station Spotify resolved for the same list. Every song
//! that was mixed in is marked, so it can be told apart and removed.
//!
//! Nothing here talks to the network; the callers bring the songs.

use std::collections::{HashMap, HashSet};

use rand::Rng;
use rand::seq::SliceRandom;

use crate::api::models::Track;
use crate::model::Page;

/// One added song for this many of the list's own.
pub const SONGS_PER_ADDITION: usize = 4;

/// A song played this recently goes to the back of the list.
const RECENT: i64 = 3 * 24 * 60 * 60;

/// Where a mix stands.
#[derive(Clone, Debug)]
pub enum State {
    /// Loading the rest of the list and asking for its station.
    Gathering,
    /// Shared, so drawing the page copies nothing.
    Ready(std::sync::Arc<Vec<Entry>>),
    Failed(String),
}

/// The mix being shown, and played from its page.
#[derive(Clone, Debug)]
pub struct Mix {
    /// The playlist or Liked Songs page it shuffles.
    pub source: Page,
    pub context_uri: String,
    /// The seed of the station the additions come from; none when the list
    /// has no seed or playback here is off.
    pub seed: Option<String>,
    pub state: State,
    /// Why no songs were mixed in, when none were.
    pub without_additions: bool,
    /// Start playing as soon as it is ready.
    pub play_when_ready: bool,
    /// Songs taken out, which also leave this computer's queue.
    pub removed: HashSet<String>,
    pub asked_at: std::time::Instant,
    /// Changes whenever the rows do.
    pub revision: u64,
}

/// One row of a mix.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub track: Track,
    /// Mixed in from the station, not one of the list's own songs.
    pub added: bool,
}

/// What two credits of a song have in common: its main artist, by ID where
/// Spotify gives one.
fn artist_key(track: &Track) -> &str {
    track
        .artists
        .first()
        .map_or("", |artist| artist.id.as_deref().unwrap_or(&artist.name))
}

fn album_key(track: &Track) -> &str {
    track.album.as_ref().map_or("", |album| {
        if album.id.is_empty() {
            &album.name
        } else {
            &album.id
        }
    })
}

/// The same song on another release is still the same song.
fn title_key(track: &Track) -> (String, String) {
    (
        artist_key(track).to_string(),
        track.name.trim().to_lowercase(),
    )
}

/// Orders `tracks` so each artist's songs are spread over the whole list and
/// those played in the last few days come last. `last_played` holds seconds
/// since 1970 by URI.
pub fn spread<R: Rng>(
    tracks: Vec<Track>,
    last_played: &HashMap<&str, i64>,
    now: i64,
    rng: &mut R,
) -> Vec<Track> {
    let recent = |track: &Track| {
        last_played
            .get(track.uri.as_str())
            .is_some_and(|&at| now.saturating_sub(at) < RECENT)
    };
    let mut groups: HashMap<String, Vec<Track>> = HashMap::new();
    let mut order = Vec::new();
    for track in tracks {
        let key = artist_key(&track).to_string();
        let group = groups.entry(key.clone()).or_default();
        if group.is_empty() {
            order.push(key);
        }
        group.push(track);
    }
    let mut placed: Vec<(f64, Track)> = Vec::new();
    // A stable order of groups, so only `rng` decides the result.
    for key in order {
        let mut group = groups.remove(&key).unwrap_or_default();
        group.shuffle(rng);
        group.sort_by_key(|track| recent(track));
        let size = group.len() as f64;
        let offset: f64 = rng.random();
        for (index, track) in group.into_iter().enumerate() {
            let mut at = (index as f64 + offset) / size;
            // Behind every song not heard lately, in the same spread.
            if recent(&track) {
                at += 1.0;
            }
            placed.push((at, track));
        }
    }
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ordered: Vec<Track> = placed.into_iter().map(|(_, track)| track).collect();
    separate(&mut ordered);
    ordered
}

/// Moves a song that follows its own artist or album further down, to the
/// first place that sits between two others. A list one artist fills stays
/// as it is.
fn separate(tracks: &mut [Track]) {
    /// How far ahead a replacement is looked for.
    const REACH: usize = 12;
    let clash = |a: &Track, b: &Track| {
        (!artist_key(a).is_empty() && artist_key(a) == artist_key(b))
            || (!album_key(a).is_empty() && album_key(a) == album_key(b))
    };
    for at in 1..tracks.len() {
        if !clash(&tracks[at - 1], &tracks[at]) {
            continue;
        }
        let end = tracks.len().min(at + 1 + REACH);
        if let Some(other) = (at + 1..end).find(|&other| !clash(&tracks[at - 1], &tracks[other])) {
            tracks[at..=other].rotate_right(1);
        }
    }
}

/// The songs of `station` that can be mixed into `tracks`: none it already
/// holds, under this ID or as the same title by the same artist, and none
/// twice. Songs Spotify marks as unplayable and local files are left out.
fn additions<R: Rng>(
    tracks: &[Track],
    station: Vec<Track>,
    last_played: &HashMap<&str, i64>,
    now: i64,
    rng: &mut R,
) -> Vec<Track> {
    let mut uris: HashSet<String> = tracks.iter().map(|track| track.uri.clone()).collect();
    let mut titles: HashSet<(String, String)> = tracks.iter().map(title_key).collect();
    let mut pool: Vec<Track> = station
        .into_iter()
        .filter(|track| {
            crate::util::uri_kind(&track.uri) == Some("track")
                && track.is_playable != Some(false)
                && uris.insert(track.uri.clone())
                && titles.insert(title_key(track))
                && last_played
                    .get(track.uri.as_str())
                    .is_none_or(|&at| now.saturating_sub(at) >= RECENT)
        })
        .collect();
    pool.shuffle(rng);
    pool.truncate(tracks.len().div_ceil(SONGS_PER_ADDITION));
    pool
}

/// The whole mix: the list's own songs spread out, with the station's songs
/// set evenly between them, never first.
pub fn mix<R: Rng>(
    tracks: Vec<Track>,
    station: Vec<Track>,
    last_played: &HashMap<&str, i64>,
    now: i64,
    rng: &mut R,
) -> Vec<Entry> {
    let added = additions(&tracks, station, last_played, now, rng);
    let own = spread(tracks, last_played, now, rng);
    let every = own.len().checked_div(added.len()).unwrap_or(0).max(1);
    let mut added = added.into_iter();
    let mut entries = Vec::new();
    for (index, track) in own.into_iter().enumerate() {
        entries.push(Entry {
            track,
            added: false,
        });
        if (index + 1) % every == 0
            && let Some(track) = added.next()
        {
            entries.push(Entry { track, added: true });
        }
    }
    entries.extend(added.map(|track| Entry { track, added: true }));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{Album, ArtistRef};
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    fn track(name: &str, artist: &str) -> Track {
        Track {
            name: name.to_string(),
            uri: format!("spotify:track:{name}"),
            artists: vec![ArtistRef {
                id: Some(artist.to_string()),
                name: artist.to_string(),
                ..ArtistRef::default()
            }],
            album: Some(Album {
                id: format!("album-{name}"),
                ..Album::default()
            }),
            ..Track::default()
        }
    }

    const NOW: i64 = 1_800_000_000;

    fn names(tracks: &[Track]) -> Vec<&str> {
        tracks.iter().map(|track| track.name.as_str()).collect()
    }

    #[test]
    fn an_artist_never_follows_itself_when_others_can_come_between() {
        let tracks: Vec<Track> = (0..30)
            .map(|i| track(&i.to_string(), ["a", "b", "c"][i % 3]))
            .collect();
        for seed in 0..50 {
            let mut rng = StdRng::seed_from_u64(seed);
            let ordered = spread(tracks.clone(), &HashMap::new(), NOW, &mut rng);
            assert_eq!(ordered.len(), 30);
            let clashes = ordered
                .windows(2)
                .filter(|pair| artist_key(&pair[0]) == artist_key(&pair[1]))
                .count();
            // The last few can have nobody left to stand between them.
            assert!(clashes <= 1, "seed {seed}: {:?}", names(&ordered));
        }
    }

    #[test]
    fn a_single_artist_list_keeps_every_song() {
        let tracks: Vec<Track> = (0..5).map(|i| track(&i.to_string(), "a")).collect();
        let mut rng = StdRng::seed_from_u64(1);
        let ordered = spread(tracks, &HashMap::new(), NOW, &mut rng);
        let mut got = names(&ordered);
        got.sort_unstable();
        assert_eq!(got, ["0", "1", "2", "3", "4"]);
    }

    #[test]
    fn songs_played_lately_come_last() {
        let tracks: Vec<Track> = (0..20)
            .map(|i| track(&i.to_string(), &format!("artist{i}")))
            .collect();
        let played: Vec<String> = (0..6).map(|i| format!("spotify:track:{i}")).collect();
        let last: HashMap<&str, i64> = played.iter().map(|uri| (uri.as_str(), NOW - 60)).collect();
        for seed in 0..20 {
            let mut rng = StdRng::seed_from_u64(seed);
            let ordered = spread(tracks.clone(), &last, NOW, &mut rng);
            let first_recent = ordered
                .iter()
                .position(|track| last.contains_key(track.uri.as_str()))
                .unwrap();
            assert_eq!(first_recent, 14, "seed {seed}: {:?}", names(&ordered));
        }
        // A play long ago holds nothing back.
        let old: HashMap<&str, i64> = played
            .iter()
            .map(|uri| (uri.as_str(), NOW - 30 * 24 * 3600))
            .collect();
        let mut rng = StdRng::seed_from_u64(3);
        let mut again = StdRng::seed_from_u64(3);
        assert_eq!(
            names(&spread(tracks.clone(), &old, NOW, &mut rng)),
            names(&spread(tracks, &HashMap::new(), NOW, &mut again)),
        );
    }

    #[test]
    fn additions_are_marked_new_to_the_list_and_never_first() {
        let tracks: Vec<Track> = (0..12)
            .map(|i| track(&i.to_string(), &format!("artist{i}")))
            .collect();
        let mut remaster = track("remaster", "artist0");
        remaster.name = " 0 ".into();
        let mut unplayable = track("gone", "x");
        unplayable.is_playable = Some(false);
        let station = vec![
            tracks[0].clone(),
            remaster,
            unplayable,
            track("new1", "n1"),
            track("new1", "n1"),
            track("new2", "n2"),
            track("new3", "n3"),
            track("new4", "n4"),
        ];
        let mut rng = StdRng::seed_from_u64(7);
        let entries = mix(tracks.clone(), station, &HashMap::new(), NOW, &mut rng);
        let added: Vec<&str> = entries
            .iter()
            .filter(|entry| entry.added)
            .map(|entry| entry.track.name.as_str())
            .collect();
        assert_eq!(added.len(), 3, "one for every four: {added:?}");
        assert!(added.iter().all(|name| name.starts_with("new")));
        assert!(!entries[0].added);
        assert_eq!(entries.len(), 15);
        assert!(
            entries
                .windows(2)
                .all(|pair| !(pair[0].added && pair[1].added))
        );
    }

    #[test]
    fn without_a_station_the_mix_is_the_list_spread_out() {
        let tracks: Vec<Track> = (0..6).map(|i| track(&i.to_string(), "a")).collect();
        let mut rng = StdRng::seed_from_u64(1);
        let entries = mix(tracks, Vec::new(), &HashMap::new(), NOW, &mut rng);
        assert_eq!(entries.len(), 6);
        assert!(entries.iter().all(|entry| !entry.added));
    }
}
