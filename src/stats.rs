//! Listening statistics, kept on this computer only.
//!
//! The play history ([`crate::history`]) holds the last few hundred plays
//! for the Recently played list. Statistics need years of them, so they are
//! kept apart, each song's details once and each play as three numbers.
//! Nothing here is ever sent anywhere.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::api::models::{ArtistRef, PlayHistory, Track};

/// The most plays kept: over ten years at forty songs a day.
const KEPT: usize = 150_000;
/// How many plays go at once when the list is full, so it is not rewritten
/// for every play after that.
const TRIMMED: usize = 1_000;

const DAY: i64 = 24 * 60 * 60;

/// What a play counts towards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    /// The last 7 days.
    Week,
    /// The last 4 weeks, as Spotify words its short range.
    #[default]
    Month,
    HalfYear,
    Year,
    AllTime,
}

impl Period {
    pub const ALL: [Period; 5] = [
        Period::Week,
        Period::Month,
        Period::HalfYear,
        Period::Year,
        Period::AllTime,
    ];

    /// The oldest time, in seconds since 1970, that still counts at `now`.
    fn since(self, now: i64) -> i64 {
        let days = match self {
            Period::Week => 7,
            Period::Month => 28,
            Period::HalfYear => 182,
            Period::Year => 365,
            Period::AllTime => return i64::MIN,
        };
        now.saturating_sub(days * DAY)
    }
}

/// A song as it was when it played.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Song {
    pub uri: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub duration_ms: u32,
    #[serde(default)]
    pub artists: Vec<ArtistRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

impl Song {
    fn of(track: &Track) -> Self {
        let album = track.album.as_ref();
        Self {
            uri: track.uri.clone(),
            name: track.name.clone(),
            id: track.id.clone(),
            duration_ms: track.duration_ms,
            artists: track.artists.clone(),
            album_id: album
                .map(|album| album.id.clone())
                .filter(|id| !id.is_empty()),
            album: album.map(|album| album.name.clone()).unwrap_or_default(),
            image: album
                .and_then(|album| crate::api::models::pick_image(&album.images, 64))
                .map(str::to_string),
        }
    }
}

/// One listen: when it counted, which song, and for how long.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
struct Play(i64, u32, u32);

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    songs: Vec<Song>,
    #[serde(default)]
    plays: Vec<Play>,
}

/// A handle on a recorded play, to add the rest of its listening time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayId {
    at: i64,
    song: u32,
}

/// One row of a ranking.
#[derive(Clone, Debug, PartialEq)]
pub struct Ranked<T> {
    pub item: T,
    pub plays: u32,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArtistEntry {
    /// Absent for a local file's artist, which has no Spotify page.
    pub id: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AlbumEntry {
    pub id: Option<String>,
    pub name: String,
    pub artists: String,
    pub image: Option<String>,
}

/// The rankings of one period.
#[derive(Debug, Default)]
pub struct Summary {
    pub plays: u32,
    pub listened_ms: u64,
    pub songs: Vec<Ranked<Song>>,
    pub artists: Vec<Ranked<ArtistEntry>>,
    pub albums: Vec<Ranked<AlbumEntry>>,
}

/// How many rows each ranking keeps.
pub const TOP: usize = 50;

#[derive(Default)]
pub struct Stats {
    songs: Vec<Song>,
    /// Oldest first.
    plays: Vec<Play>,
    index: HashMap<String, u32>,
    revision: u64,
    /// The last summary made, by period, day and revision.
    cached: Option<(Period, i64, u64, Arc<Summary>)>,
    dirty: bool,
    failed: Arc<AtomicBool>,
}

impl Stats {
    /// Reads the statistics. Before there is a file, they start from the
    /// play history, so the page is not empty the first time.
    pub fn load(path: &Path, history: &[PlayHistory]) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // Written even when empty, so a later account does not take
                // the history for its own.
                let mut stats = Self {
                    dirty: true,
                    ..Self::default()
                };
                for play in history.iter().rev() {
                    if let Some(at) = play
                        .played_at
                        .as_deref()
                        .and_then(|at| at.parse::<jiff::Timestamp>().ok())
                    {
                        stats.record(&play.track, at.as_second(), play.track.duration_ms);
                    }
                }
                return stats;
            }
            Err(error) => {
                log::warn!("could not read the listening statistics: {error}");
                return Self::default();
            }
        };
        let Ok(file) = serde_json::from_str::<File>(&text) else {
            log::warn!("the listening statistics file is unreadable; starting over");
            return Self::default();
        };
        let mut stats = Self {
            index: file
                .songs
                .iter()
                .enumerate()
                .map(|(at, song)| (song.uri.clone(), at as u32))
                .collect(),
            songs: file.songs,
            plays: file.plays,
            ..Self::default()
        };
        let songs = stats.songs.len() as u32;
        stats.plays.retain(|play| play.1 < songs);
        stats.plays.sort_by_key(|play| play.0);
        stats
    }

    pub fn is_empty(&self) -> bool {
        self.plays.is_empty()
    }

    /// Changes whenever what is recorded does.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn needs_save(&self) -> bool {
        self.dirty || self.failed.load(Ordering::SeqCst)
    }

    /// Hands the statistics to `files` if they changed since the last save.
    pub fn save(&mut self, files: &fastframe_file::Writer, path: &Path) {
        let failed = self.failed.swap(false, Ordering::SeqCst);
        if !std::mem::take(&mut self.dirty) && !failed {
            return;
        }
        #[derive(Serialize)]
        struct Borrowed<'a> {
            songs: &'a [Song],
            plays: &'a [Play],
        }
        match serde_json::to_string(&Borrowed {
            songs: &self.songs,
            plays: &self.plays,
        }) {
            Ok(text) => {
                let failed = self.failed.clone();
                files.write_or(path, text, fastframe_file::Access::Private, move || {
                    failed.store(true, Ordering::SeqCst)
                });
            }
            Err(error) => {
                self.dirty = true;
                log::warn!("could not write the listening statistics: {error}");
            }
        }
    }

    /// Writes down a play of a song. Episodes and anything else are left
    /// out, and give no handle.
    pub fn record(&mut self, track: &Track, at: i64, listened_ms: u32) -> Option<PlayId> {
        if !matches!(crate::util::uri_kind(&track.uri), Some("track" | "local")) {
            return None;
        }
        let song = match self.index.get(&track.uri) {
            Some(&song) => {
                self.songs[song as usize] = Song::of(track);
                song
            }
            None => {
                let song = self.songs.len() as u32;
                self.songs.push(Song::of(track));
                self.index.insert(track.uri.clone(), song);
                song
            }
        };
        let after = self.plays.partition_point(|play| play.0 <= at);
        self.plays.insert(
            after,
            Play(at, song, capped(listened_ms, track.duration_ms)),
        );
        self.changed();
        if self.plays.len() > KEPT {
            self.trim(KEPT - TRIMMED);
        }
        // Trimming renumbers the songs.
        let song = *self.index.get(&track.uri)?;
        Some(PlayId { at, song })
    }

    /// Drops the oldest plays down to `kept`, and the songs none of the
    /// rest are of, so neither list grows without bound.
    fn trim(&mut self, kept: usize) {
        self.plays.drain(..self.plays.len().saturating_sub(kept));
        let mut renumbered = vec![None; self.songs.len()];
        let mut songs = Vec::new();
        for play in &mut self.plays {
            let old = play.1 as usize;
            let new = *renumbered[old].get_or_insert_with(|| {
                songs.push(std::mem::take(&mut self.songs[old]));
                songs.len() as u32 - 1
            });
            play.1 = new;
        }
        self.songs = songs;
        self.index = self
            .songs
            .iter()
            .enumerate()
            .map(|(at, song)| (song.uri.clone(), at as u32))
            .collect();
    }

    /// Sets how long a recorded play was heard, once it is over.
    pub fn finish(&mut self, id: PlayId, listened_ms: u32) {
        let duration = self
            .songs
            .get(id.song as usize)
            .map_or(0, |song| song.duration_ms);
        let listened_ms = capped(listened_ms, duration);
        if let Some(play) = self
            .plays
            .iter_mut()
            .rev()
            .find(|play| play.0 == id.at && play.1 == id.song)
            && play.2 != listened_ms
        {
            play.2 = listened_ms;
            self.changed();
        }
    }

    pub fn clear(&mut self) {
        if self.plays.is_empty() && self.songs.is_empty() {
            return;
        }
        self.plays.clear();
        self.songs.clear();
        self.index.clear();
        self.changed();
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    /// When each song last played, by URI.
    pub fn last_played(&self) -> HashMap<&str, i64> {
        self.plays
            .iter()
            .filter_map(|play| Some((self.songs.get(play.1 as usize)?.uri.as_str(), play.0)))
            .collect()
    }

    /// The rankings of `period`, ranked by plays and then by time heard.
    /// Kept until a play is recorded or the day turns.
    pub fn summary(&mut self, period: Period, now: i64) -> Arc<Summary> {
        let day = now.div_euclid(DAY);
        if let Some((held, held_day, revision, summary)) = &self.cached
            && (*held, *held_day, *revision) == (period, day, self.revision)
        {
            return summary.clone();
        }
        let summary = Arc::new(self.summarize(period.since(now)));
        self.cached = Some((period, day, self.revision, summary.clone()));
        summary
    }

    fn summarize(&self, since: i64) -> Summary {
        let first = self.plays.partition_point(|play| play.0 < since);
        let mut per_song: HashMap<u32, (u32, u64)> = HashMap::new();
        let mut summary = Summary::default();
        for &Play(_, song, ms) in &self.plays[first..] {
            let held = per_song.entry(song).or_default();
            held.0 += 1;
            held.1 += u64::from(ms);
            summary.plays += 1;
            summary.listened_ms += u64::from(ms);
        }
        let mut artists: HashMap<String, Ranked<ArtistEntry>> = HashMap::new();
        let mut albums: HashMap<String, Ranked<AlbumEntry>> = HashMap::new();
        for (&index, &(plays, listened_ms)) in &per_song {
            let Some(song) = self.songs.get(index as usize) else {
                continue;
            };
            for artist in &song.artists {
                let key = artist.id.clone().unwrap_or_else(|| artist.name.clone());
                if key.is_empty() {
                    continue;
                }
                let row = artists.entry(key).or_insert_with(|| Ranked {
                    item: ArtistEntry {
                        id: artist.id.clone(),
                        name: artist.name.clone(),
                    },
                    plays: 0,
                    listened_ms: 0,
                });
                row.plays += plays;
                row.listened_ms += listened_ms;
            }
            if !song.album.is_empty() {
                // A local file has no album ID: two records of one name stay
                // apart by their first artist.
                let key = song.album_id.clone().unwrap_or_else(|| {
                    let first = song.artists.first().map_or("", |a| a.name.as_str());
                    format!("{first}\0{}", song.album)
                });
                let row = albums.entry(key).or_insert_with(|| Ranked {
                    item: AlbumEntry {
                        id: song.album_id.clone(),
                        name: song.album.clone(),
                        artists: song
                            .artists
                            .first()
                            .map(|artist| artist.name.clone())
                            .unwrap_or_default(),
                        image: song.image.clone(),
                    },
                    plays: 0,
                    listened_ms: 0,
                });
                row.plays += plays;
                row.listened_ms += listened_ms;
            }
            summary.songs.push(Ranked {
                item: song.clone(),
                plays,
                listened_ms,
            });
        }
        summary.artists = artists.into_values().collect();
        summary.albums = albums.into_values().collect();
        rank(&mut summary.songs, |song| &song.name);
        rank(&mut summary.artists, |artist| &artist.name);
        rank(&mut summary.albums, |album| &album.name);
        summary
    }
}

fn capped(listened_ms: u32, duration_ms: u32) -> u32 {
    if duration_ms == 0 {
        listened_ms
    } else {
        listened_ms.min(duration_ms)
    }
}

/// Most played first, then longest heard, then by name, so equal rows keep
/// one order from frame to frame.
fn rank<T>(rows: &mut Vec<Ranked<T>>, name: impl Fn(&T) -> &String) {
    rows.sort_by(|a, b| {
        (b.plays, b.listened_ms)
            .cmp(&(a.plays, a.listened_ms))
            .then_with(|| name(&a.item).cmp(name(&b.item)))
    });
    rows.truncate(TOP);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::Album;
    use std::time::Duration;

    fn track(name: &str, artist: &str, album: &str) -> Track {
        Track {
            id: Some(name.to_string()),
            name: name.to_string(),
            uri: format!("spotify:track:{name}"),
            duration_ms: 200_000,
            artists: vec![ArtistRef {
                id: Some(artist.to_string()),
                name: artist.to_string(),
                ..ArtistRef::default()
            }],
            album: Some(Album {
                id: album.to_string(),
                name: album.to_string(),
                ..Album::default()
            }),
            ..Track::default()
        }
    }

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn rankings_count_songs_artists_and_albums_of_the_period() {
        let mut stats = Stats::default();
        stats.record(&track("a", "one", "x"), NOW - DAY, 200_000);
        stats.record(&track("a", "one", "x"), NOW - 2 * DAY, 100_000);
        stats.record(&track("b", "one", "y"), NOW - DAY, 200_000);
        stats.record(&track("c", "two", "z"), NOW - 40 * DAY, 200_000);

        let week = stats.summary(Period::Week, NOW);
        assert_eq!((week.plays, week.listened_ms), (3, 500_000));
        assert_eq!(week.songs[0].item.name, "a");
        assert_eq!(week.songs[0].plays, 2);
        assert_eq!(week.artists.len(), 1);
        assert_eq!(week.artists[0].plays, 3);
        assert_eq!(week.albums[0].item.name, "x");
        assert_eq!(stats.summary(Period::Month, NOW).plays, 3);
        assert_eq!(stats.summary(Period::HalfYear, NOW).plays, 4);
        assert_eq!(stats.summary(Period::AllTime, NOW).artists.len(), 2);
    }

    #[test]
    fn a_play_takes_its_full_listening_time_when_it_ends() {
        let mut stats = Stats::default();
        let id = stats.record(&track("a", "one", "x"), NOW, 30_000).unwrap();
        assert_eq!(stats.summary(Period::Week, NOW).listened_ms, 30_000);
        stats.finish(id, 180_000);
        assert_eq!(stats.summary(Period::Week, NOW).listened_ms, 180_000);
        // Never more than the song lasts, as after a repeat.
        stats.finish(id, 900_000);
        assert_eq!(stats.summary(Period::Week, NOW).listened_ms, 200_000);
    }

    #[test]
    fn an_episode_is_not_a_play_of_a_song() {
        let mut stats = Stats::default();
        let mut episode = track("e", "show", "");
        episode.uri = "spotify:episode:e".into();
        assert!(stats.record(&episode, NOW, 30_000).is_none());
        assert!(stats.is_empty());
    }

    #[test]
    fn trimming_drops_old_plays_and_the_songs_only_they_had() {
        let mut stats = Stats::default();
        for (at, name) in ["a", "b", "c", "b"].iter().enumerate() {
            stats.record(&track(name, "one", "x"), NOW + at as i64, 1);
        }
        stats.trim(2);
        assert_eq!(stats.songs.len(), 2);
        let summary = stats.summary(Period::AllTime, NOW + 10);
        let mut names: Vec<&str> = summary.songs.iter().map(|r| r.item.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["b", "c"]);
        // The renumbered songs take new plays.
        stats.record(&track("c", "one", "x"), NOW + 9, 1);
        assert_eq!(
            stats.summary(Period::AllTime, NOW + 10).songs[0].item.name,
            "c"
        );
    }

    #[test]
    fn saved_statistics_read_back_and_a_new_file_starts_from_the_history() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-stats-{:016x}", rand::random::<u64>()));
        let path = dir.join("stats.json");
        let history = [PlayHistory {
            track: track("old", "one", "x"),
            played_at: Some("2027-01-01T00:00:00Z".into()),
            context: None,
        }];
        let mut stats = Stats::load(&path, &history);
        assert!(stats.needs_save());
        stats.record(&track("a", "one", "x"), NOW, 200_000);
        let files = fastframe_file::Writer::new();
        stats.save(&files, &path);
        assert!(files.flush(Duration::from_secs(10)));

        // The file now stands on its own: the history is not added again.
        let mut read = Stats::load(&path, &history);
        assert_eq!(read.summary(Period::AllTime, NOW).plays, 2);
        read.clear();
        read.save(&files, &path);
        assert!(files.flush(Duration::from_secs(10)));
        assert!(Stats::load(&path, &history).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
