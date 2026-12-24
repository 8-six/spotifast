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
use std::sync::mpsc;
use std::time::Duration;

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

/// What a set of rankings was made for: the period, the day and the plays.
type Key = (Period, i64, u64);

/// A handle on a recorded play, to add the rest of its listening time. It
/// names the song, so it holds across [`Stats::absorb`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayId {
    at: i64,
    uri: String,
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
#[derive(Debug, Default, PartialEq)]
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
    /// Shared with the thread that writes them, so a save copies nothing.
    songs: Arc<Vec<Song>>,
    /// Oldest first.
    plays: Arc<Vec<Play>>,
    index: HashMap<String, u32>,
    revision: u64,
    /// The last rankings made, and the request still out.
    cached: Option<(Key, Arc<Summary>)>,
    pending: Option<(Key, mpsc::Receiver<Summary>)>,
    dirty: bool,
    /// The file could not be read: it is not written over this session.
    frozen: bool,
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
                return Self::frozen();
            }
        };
        let file = match serde_json::from_str::<File>(&text) {
            Ok(file) => file,
            Err(error) => {
                log::warn!("the listening statistics file is unreadable: {error}");
                return match set_aside(path) {
                    Ok(kept) => {
                        log::warn!("it is kept as {}; starting over", kept.display());
                        Self::default()
                    }
                    Err(error) => {
                        log::warn!("could not keep it aside, so it is left alone: {error}");
                        Self::frozen()
                    }
                };
            }
        };
        let mut stats = Self {
            index: file
                .songs
                .iter()
                .enumerate()
                .map(|(at, song)| (song.uri.clone(), at as u32))
                .collect(),
            ..Self::default()
        };
        let mut plays = file.plays;
        let songs = file.songs.len() as u32;
        plays.retain(|play| play.1 < songs);
        plays.sort_by_key(|play| play.0);
        stats.songs = Arc::new(file.songs);
        stats.plays = Arc::new(plays);
        stats
    }

    /// Statistics that are never written, because the file holding the
    /// earlier ones could not be read.
    fn frozen() -> Self {
        Self {
            frozen: true,
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.plays.is_empty()
    }

    /// Changes whenever what is recorded does.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn needs_save(&self) -> bool {
        !self.frozen && (self.dirty || self.failed.load(Ordering::SeqCst))
    }

    /// Hands the statistics to `disk` if they changed since the last save.
    /// Nothing is copied or encoded on the calling thread.
    pub fn save(&mut self, disk: &Disk, path: &Path) {
        if self.frozen {
            return;
        }
        let failed = self.failed.swap(false, Ordering::SeqCst);
        if !std::mem::take(&mut self.dirty) && !failed {
            return;
        }
        disk.send(Job::Save {
            path: path.to_path_buf(),
            songs: self.songs.clone(),
            plays: self.plays.clone(),
            failed: self.failed.clone(),
        });
    }

    /// Adds the plays recorded in `other` while these were being read.
    pub fn absorb(&mut self, other: Stats) {
        for &Play(at, song, listened_ms) in other.plays.iter() {
            if let Some(song) = other.songs.get(song as usize) {
                self.add(song.clone(), at, listened_ms);
            }
        }
    }

    /// Writes down a play of a song. Episodes and anything else are left
    /// out, and give no handle.
    pub fn record(&mut self, track: &Track, at: i64, listened_ms: u32) -> Option<PlayId> {
        if !matches!(crate::util::uri_kind(&track.uri), Some("track" | "local")) {
            return None;
        }
        self.add(Song::of(track), at, listened_ms);
        Some(PlayId {
            at,
            uri: track.uri.clone(),
        })
    }

    fn add(&mut self, song: Song, at: i64, listened_ms: u32) {
        let listened_ms = capped(listened_ms, song.duration_ms);
        let index = match self.index.get(&song.uri) {
            Some(&index) => {
                if self.songs[index as usize] != song {
                    Arc::make_mut(&mut self.songs)[index as usize] = song;
                }
                index
            }
            None => {
                let index = self.songs.len() as u32;
                self.index.insert(song.uri.clone(), index);
                Arc::make_mut(&mut self.songs).push(song);
                index
            }
        };
        let after = self.plays.partition_point(|play| play.0 <= at);
        Arc::make_mut(&mut self.plays).insert(after, Play(at, index, listened_ms));
        self.changed();
        if self.plays.len() > KEPT {
            self.trim(KEPT - TRIMMED);
        }
    }

    /// Drops the oldest plays down to `kept`, and the songs none of the
    /// rest are of, so neither list grows without bound.
    fn trim(&mut self, kept: usize) {
        let plays = Arc::make_mut(&mut self.plays);
        let all = Arc::make_mut(&mut self.songs);
        plays.drain(..plays.len().saturating_sub(kept));
        let mut renumbered = vec![None; all.len()];
        let mut songs = Vec::new();
        for play in plays {
            let old = play.1 as usize;
            let new = *renumbered[old].get_or_insert_with(|| {
                songs.push(std::mem::take(&mut all[old]));
                songs.len() as u32 - 1
            });
            play.1 = new;
        }
        *all = songs;
        self.index = self
            .songs
            .iter()
            .enumerate()
            .map(|(at, song)| (song.uri.clone(), at as u32))
            .collect();
    }

    /// Sets how long a recorded play was heard, once it is over.
    pub fn finish(&mut self, id: &PlayId, listened_ms: u32) {
        let Some(&song) = self.index.get(&id.uri) else {
            return;
        };
        let duration = self
            .songs
            .get(song as usize)
            .map_or(0, |song| song.duration_ms);
        let listened_ms = capped(listened_ms, duration);
        let Some(at) = self
            .plays
            .iter()
            .rposition(|play| play.0 == id.at && play.1 == song)
        else {
            return;
        };
        if self.plays[at].2 != listened_ms {
            Arc::make_mut(&mut self.plays)[at].2 = listened_ms;
            self.changed();
        }
    }

    /// Deletes everything, and writes that even when nothing was in hand,
    /// as while the file is still being read.
    pub fn clear(&mut self) {
        self.plays = Arc::default();
        self.songs = Arc::default();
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

    /// The rankings of `period` as far as they are made: those of the last
    /// request until the new ones arrive from `disk`'s thread, as building
    /// them from years of plays takes many frames. The flag says whether
    /// newer ones are on their way.
    pub fn ranking(
        &mut self,
        disk: &Disk,
        period: Period,
        now: i64,
    ) -> (Option<Arc<Summary>>, bool) {
        if let Some((key, coming)) = &self.pending {
            match coming.try_recv() {
                Ok(summary) => {
                    self.cached = Some((*key, Arc::new(summary)));
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let key = (period, now.div_euclid(DAY), self.revision);
        let held = self.cached.as_ref().is_some_and(|(held, _)| *held == key);
        if !held && self.pending.as_ref().is_none_or(|(asked, _)| *asked != key) {
            let (answer, coming) = mpsc::channel();
            disk.send(Job::Rank {
                songs: self.songs.clone(),
                plays: self.plays.clone(),
                since: period.since(now),
                answer,
            });
            self.pending = Some((key, coming));
        }
        (
            self.cached.as_ref().map(|(_, summary)| summary.clone()),
            self.pending.is_some(),
        )
    }

    /// The rankings built at once, for tests.
    #[cfg(test)]
    pub fn summary(&mut self, period: Period, now: i64) -> Arc<Summary> {
        Arc::new(summarize(&self.songs, &self.plays, period.since(now)))
    }
}

/// The rankings of the plays since `since`, by plays and then by time heard.
fn summarize(songs: &[Song], plays: &[Play], since: i64) -> Summary {
    let first = plays.partition_point(|play| play.0 < since);
    let mut per_song: HashMap<u32, (u32, u64)> = HashMap::new();
    let mut summary = Summary::default();
    for &Play(_, song, ms) in &plays[first..] {
        let held = per_song.entry(song).or_default();
        held.0 += 1;
        held.1 += u64::from(ms);
        summary.plays += 1;
        summary.listened_ms += u64::from(ms);
    }
    let mut artists: HashMap<String, Ranked<ArtistEntry>> = HashMap::new();
    let mut albums: HashMap<String, Ranked<AlbumEntry>> = HashMap::new();
    let mut ranked: Vec<Ranked<&Song>> = Vec::new();
    for (&index, &(plays, listened_ms)) in &per_song {
        let Some(song) = songs.get(index as usize) else {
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
        ranked.push(Ranked {
            item: song,
            plays,
            listened_ms,
        });
    }
    rank(&mut ranked, |song| &song.name);
    summary.songs = ranked
        .into_iter()
        .map(|row| Ranked {
            item: row.item.clone(),
            plays: row.plays,
            listened_ms: row.listened_ms,
        })
        .collect();
    summary.artists = artists.into_values().collect();
    summary.albums = albums.into_values().collect();
    rank(&mut summary.artists, |artist| &artist.name);
    rank(&mut summary.albums, |album| &album.name);
    summary
}

enum Job {
    Save {
        path: std::path::PathBuf,
        songs: Arc<Vec<Song>>,
        plays: Arc<Vec<Play>>,
        failed: Arc<AtomicBool>,
    },
    Load {
        path: std::path::PathBuf,
        history: Vec<PlayHistory>,
        answer: mpsc::Sender<Stats>,
    },
    Rank {
        songs: Arc<Vec<Song>>,
        plays: Arc<Vec<Play>>,
        since: i64,
        answer: mpsc::Sender<Summary>,
    },
    Flush(mpsc::Sender<()>),
}

/// The thread that reads and writes statistics, one job at a time in the
/// order asked, so a load always sees the saves before it. A full file takes
/// tens of milliseconds to parse or encode, far more than a frame has.
pub struct Disk(mpsc::Sender<Job>);

impl Default for Disk {
    fn default() -> Self {
        let (send, receive) = mpsc::channel();
        if let Err(error) = std::thread::Builder::new()
            .name("statistics".into())
            .spawn(move || {
                while let Ok(job) = receive.recv() {
                    match job {
                        Job::Save {
                            path,
                            songs,
                            plays,
                            failed,
                        } => {
                            if let Err(error) = write(&path, &songs, &plays) {
                                log::warn!("could not write the listening statistics: {error}");
                                failed.store(true, Ordering::SeqCst);
                            }
                        }
                        Job::Load {
                            path,
                            history,
                            answer,
                        } => {
                            let _ = answer.send(Stats::load(&path, &history));
                        }
                        Job::Rank {
                            songs,
                            plays,
                            since,
                            answer,
                        } => {
                            let _ = answer.send(summarize(&songs, &plays, since));
                        }
                        Job::Flush(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })
        {
            log::warn!("could not start the statistics thread: {error}");
        }
        Self(send)
    }
}

impl Disk {
    fn send(&self, job: Job) {
        // The thread only ends with this sender.
        let _ = self.0.send(job);
    }

    /// Reads an account's statistics; they arrive on the channel returned.
    pub fn load(&self, path: &Path, history: &[PlayHistory]) -> mpsc::Receiver<Stats> {
        let (answer, receive) = mpsc::channel();
        self.send(Job::Load {
            path: path.to_path_buf(),
            history: history.to_vec(),
            answer,
        });
        receive
    }

    /// Waits until everything asked for so far is on disk.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (done, finished) = mpsc::channel();
        self.send(Job::Flush(done));
        finished.recv_timeout(timeout).is_ok()
    }
}

/// Replaces the file, readable by its owner only.
fn write(path: &Path, songs: &[Song], plays: &[Play]) -> std::io::Result<()> {
    #[derive(Serialize)]
    struct Borrowed<'a> {
        songs: &'a [Song],
        plays: &'a [Play],
    }
    let text = serde_json::to_string(&Borrowed { songs, plays })?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    fastframe_file::write_private(path, text)
}

/// Renames an unreadable file next to itself, under a name no earlier one
/// took.
fn set_aside(path: &Path) -> std::io::Result<std::path::PathBuf> {
    let mut number = 1;
    let target = loop {
        let target = match number {
            1 => path.with_extension("json.unreadable"),
            _ => path.with_extension(format!("json.unreadable.{number}")),
        };
        if !target.try_exists()? {
            break target;
        }
        number += 1;
    };
    std::fs::rename(path, &target)?;
    Ok(target)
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
fn rank<T>(rows: &mut Vec<Ranked<T>>, name: impl Fn(&T) -> &str) {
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
        stats.finish(&id, 180_000);
        assert_eq!(stats.summary(Period::Week, NOW).listened_ms, 180_000);
        // Never more than the song lasts, as after a repeat.
        stats.finish(&id, 900_000);
        assert_eq!(stats.summary(Period::Week, NOW).listened_ms, 200_000);
    }

    #[test]
    fn rankings_come_from_the_thread_and_the_old_ones_stay_meanwhile() {
        let disk = Disk::default();
        let mut stats = Stats::default();
        stats.record(&track("a", "one", "x"), NOW, 1);
        let wait = |stats: &mut Stats| loop {
            let (found, pending) = stats.ranking(&disk, Period::AllTime, NOW);
            if !pending {
                return found.unwrap();
            }
            assert!(disk.flush(Duration::from_secs(10)));
        };
        assert_eq!(stats.ranking(&disk, Period::AllTime, NOW).0, None);
        assert_eq!(wait(&mut stats).plays, 1);
        stats.record(&track("b", "one", "x"), NOW, 1);
        let (meanwhile, pending) = stats.ranking(&disk, Period::AllTime, NOW);
        assert_eq!((meanwhile.unwrap().plays, pending), (1, true));
        assert_eq!(wait(&mut stats).plays, 2);
    }

    #[test]
    fn plays_made_while_reading_join_the_file_and_still_take_their_time() {
        let mut read = Stats::default();
        read.record(&track("old", "one", "x"), NOW - DAY, 200_000);
        let mut meanwhile = Stats::default();
        let id = meanwhile
            .record(&track("new", "two", "y"), NOW, 30_000)
            .unwrap();
        read.absorb(meanwhile);
        read.finish(&id, 100_000);
        let summary = read.summary(Period::AllTime, NOW);
        assert_eq!((summary.plays, summary.listened_ms), (2, 300_000));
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

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "spotifast-stats-{name}-{:016x}",
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn play_and_save(stats: &mut Stats, path: &Path) {
        stats.record(&track("new", "one", "x"), NOW, 1);
        let disk = Disk::default();
        stats.save(&disk, path);
        assert!(disk.flush(Duration::from_secs(10)));
    }

    #[test]
    fn an_unreadable_file_is_kept_aside_and_never_over_an_earlier_one() {
        let dir = scratch("aside");
        let path = dir.join("stats.json");
        for damaged in ["first damage", "second damage"] {
            std::fs::write(&path, damaged).unwrap();
            play_and_save(&mut Stats::load(&path, &[]), &path);
        }
        let kept: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|file| *file != path)
            .map(|file| std::fs::read_to_string(file).unwrap())
            .collect();
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert!(kept.contains(&"first damage".to_string()), "{kept:?}");
        assert!(kept.contains(&"second damage".to_string()), "{kept:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_written_over() {
        let dir = scratch("frozen");
        // A folder where the file should be: reading it fails, and not
        // because it is missing.
        let path = dir.join("stats.json");
        std::fs::create_dir(&path).unwrap();
        let mut stats = Stats::load(&path, &[]);
        stats.record(&track("a", "one", "x"), NOW, 1);
        assert!(!stats.needs_save(), "nothing is to be written this session");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Run with `cargo test --release --lib -- --ignored --nocapture
    /// stats_at_full_size`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn stats_at_full_size() {
        let dir = scratch("size");
        let path = dir.join("stats.json");
        let mut stats = Stats::default();
        for i in 0..KEPT {
            let name = format!("track{:018}", i % 20_000);
            let mut song = track(&name, "4tZwfgrHOc3mvqYlEYSvVi", "2noRn2Aes5aoNVsU6iWThc");
            song.duration_ms = 215_000;
            stats.record(&song, NOW + i as i64 * 60, 200_000);
        }
        let disk = Disk::default();
        let started = std::time::Instant::now();
        stats.save(&disk, &path);
        println!("save (on the calling thread): {:?}", started.elapsed());
        assert!(disk.flush(Duration::from_secs(30)));
        println!("file: {} bytes", std::fs::metadata(&path).unwrap().len());
        let started = std::time::Instant::now();
        let coming = disk.load(&path, &[]);
        println!("load (on the calling thread): {:?}", started.elapsed());
        let mut loaded = coming.recv_timeout(Duration::from_secs(30)).unwrap();
        println!("load (on the statistics thread): {:?}", started.elapsed());
        let started = std::time::Instant::now();
        loaded.summary(Period::AllTime, NOW + KEPT as i64 * 60);
        println!("rankings (all time): {:?}", started.elapsed());
        assert!(!loaded.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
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
        let disk = Disk::default();
        stats.save(&disk, &path);
        assert!(disk.flush(Duration::from_secs(10)));

        // The file now stands on its own: the history is not added again.
        let mut read = Stats::load(&path, &history);
        assert_eq!(read.summary(Period::AllTime, NOW).plays, 2);
        read.clear();
        read.save(&disk, &path);
        assert!(disk.flush(Duration::from_secs(10)));
        assert!(Stats::load(&path, &history).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
