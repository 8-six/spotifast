use std::collections::{BTreeMap, VecDeque};

use super::*;
use crate::downloads::files::tests::TestDir;
use crate::downloads::index::Status;
use crate::downloads::source::{Audio, Chunk, Members};

/// Spotify, as far as the queue can tell.
#[derive(Default)]
struct Fake {
    offline: AtomicBool,
    /// File contents by uri.
    songs: Mutex<BTreeMap<String, Vec<u8>>>,
    lists: Mutex<BTreeMap<String, Members>>,
    /// Errors the next fetches answer with.
    failures: Mutex<VecDeque<FetchError>>,
    /// Bytes to answer with before every further fetch fails.
    cut_after: Mutex<Option<u64>>,
    fetched: Mutex<Vec<(String, u64, u64)>>,
}

/// A fixed file id per uri, as librespot names files.
fn file_id(uri: &str) -> String {
    use sha1::{Digest, Sha1};
    Sha1::digest(uri.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Fake {
    fn song(&self, uri: &str, length: usize) {
        lock(&self.songs).insert(uri.into(), vec![uri.len() as u8; length]);
    }

    fn list(&self, uri: &str, members: &[&str], complete: bool) {
        lock(&self.lists).insert(
            uri.into(),
            Members {
                uris: members.iter().map(|uri| (*uri).into()).collect(),
                complete,
            },
        );
    }

    /// Bytes of files asked for, leaving out the one-byte size probes.
    fn bytes_fetched(&self) -> u64 {
        lock(&self.fetched)
            .iter()
            .filter(|(_, _, length)| *length > 1)
            .map(|(_, _, length)| length)
            .sum()
    }
}

impl Source for Fake {
    fn ready(&self) -> bool {
        !self.offline.load(Ordering::Relaxed)
    }

    async fn resolve(&self, uri: &str, bitrate: u16) -> Result<Audio, FetchError> {
        if !lock(&self.songs).contains_key(uri) {
            return Err(FetchError::Unavailable);
        }
        Ok(Audio {
            file: match bitrate {
                320 => file_id(uri),
                other => file_id(&format!("{uri}@{other}")),
            },
            title: uri.into(),
            ..Audio::default()
        })
    }

    async fn members(&self, uri: &str) -> Result<Members, FetchError> {
        lock(&self.lists)
            .get(uri)
            .cloned()
            .ok_or(FetchError::Unavailable)
    }

    async fn fetch(&self, file: &str, offset: u64, length: u64) -> Result<Chunk, FetchError> {
        if length > 1 {
            if let Some(error) = lock(&self.failures).pop_front() {
                return Err(error);
            }
            if let Some(cut) = *lock(&self.cut_after)
                && offset >= cut
            {
                return Err(FetchError::Failed("connection reset".into()));
            }
        }
        let songs = lock(&self.songs);
        let (_, bytes) = songs
            .iter()
            .find(|(uri, _)| file_id(uri) == file || file_id(&format!("{uri}@96")) == file)
            .ok_or(FetchError::Unavailable)?;
        lock(&self.fetched).push((file.into(), offset, length));
        let end = (offset + length).min(bytes.len() as u64);
        Ok(Chunk {
            bytes: bytes[offset as usize..end as usize].to_vec(),
            size: bytes.len() as u64,
        })
    }
}

struct Rig {
    dir: TestDir,
    source: Arc<Fake>,
    downloads: Downloads,
    task: tokio::task::JoinHandle<()>,
}

fn pace() -> Pace {
    Pace {
        files: 2,
        chunk: 4,
        rest: Duration::from_millis(1),
        backoff: Duration::from_millis(1),
        attempts: 3,
        follow: Duration::from_millis(20),
        tick: Duration::from_millis(10),
        verify: Duration::from_millis(30),
    }
}

fn files(dir: &TestDir) -> Files {
    Files::new(dir.0.join("downloads"), dir.0.join("cache"))
}

impl Rig {
    async fn new(name: &str) -> Self {
        Self::resume(TestDir::new(name), Arc::new(Fake::default()), "me").await
    }

    /// A start of the app over what an earlier run left in `dir`.
    async fn resume(dir: TestDir, source: Arc<Fake>, account: &str) -> Self {
        let downloads = Downloads::new(|| {});
        let task = tokio::spawn(downloads.engine(source.clone(), files(&dir), pace()));
        downloads.set_account(Some(account.into()));
        let rig = Self {
            dir,
            source,
            downloads,
            task,
        };
        rig.until(|rig| rig.downloads.ready()).await;
        rig
    }

    async fn until(&self, done: impl Fn(&Self) -> bool) {
        for _ in 0..1_000 {
            if done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!(
            "never happened: {:?}",
            self.downloads.read(|library| library.clone())
        );
    }

    async fn until_done(&self, uri: &str) {
        self.until(|rig| matches!(rig.status(uri), Some(Status::Done { .. })))
            .await;
    }

    fn status(&self, uri: &str) -> Option<Status> {
        self.downloads.read(|library| library.status(uri))
    }

    fn has(&self, uri: &str) -> bool {
        let size = lock(&self.source.songs)[uri].len() as u64;
        files(&self.dir).has(&file_id(uri), size)
    }

    fn cached(&self, uri: &str) -> PathBuf {
        let id = file_id(uri);
        self.dir.0.join("cache").join(&id[..2]).join(&id[2..])
    }

    /// Ends the run, keeping the folder.
    async fn stop(self) -> (TestDir, Arc<Fake>) {
        self.downloads.flush().await;
        self.task.abort();
        let _ = self.task.await;
        (self.dir, self.source)
    }
}

#[tokio::test]
async fn a_song_arrives_as_it_is_and_the_player_finds_it() {
    let rig = Rig::new("song").await;
    rig.source.song("spotify:track:a", 10);
    rig.downloads.add("spotify:track:a", "A", None);
    assert!(matches!(
        rig.status("spotify:track:a"),
        Some(Status::Waiting { .. })
    ));
    rig.until_done("spotify:track:a").await;
    assert!(rig.has("spotify:track:a"));
    assert_eq!(
        std::fs::read(rig.cached("spotify:track:a")).unwrap(),
        lock(&rig.source.songs)["spotify:track:a"]
    );
}

#[tokio::test]
async fn an_interrupted_file_resumes_where_it_stopped_after_a_restart() {
    let rig = Rig::new("resume").await;
    rig.source.song("spotify:track:a", 16);
    *lock(&rig.source.cut_after) = Some(8);
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until(|rig| matches!(rig.status("spotify:track:a"), Some(Status::Problem { .. })))
        .await;
    let (dir, source) = rig.stop().await;
    *lock(&source.cut_after) = None;
    lock(&source.fetched).clear();
    let rig = Rig::resume(dir, source, "me").await;
    rig.downloads.retry("spotify:track:a");
    rig.until_done("spotify:track:a").await;
    assert_eq!(rig.source.bytes_fetched(), 8, "only the second half");
    assert!(rig.has("spotify:track:a"));
}

#[tokio::test]
async fn failures_that_pass_are_retried_and_rate_limits_waited_out() {
    let rig = Rig::new("retry").await;
    rig.source.song("spotify:track:a", 8);
    lock(&rig.source.failures).extend([
        FetchError::Failed("reset".into()),
        FetchError::RateLimited(Duration::from_millis(20)),
        FetchError::Failed("reset".into()),
    ]);
    let started = Instant::now();
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    assert!(started.elapsed() >= Duration::from_millis(20));
}

#[tokio::test]
async fn a_cached_song_becomes_a_download_without_fetching_it() {
    let rig = Rig::new("dedup").await;
    rig.source.song("spotify:track:a", 10);
    let cached = rig.cached("spotify:track:a");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, lock(&rig.source.songs)["spotify:track:a"].clone()).unwrap();
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    assert_eq!(rig.source.bytes_fetched(), 0);
}

#[tokio::test]
async fn a_cache_file_cut_short_is_fetched_again() {
    let rig = Rig::new("short-cache").await;
    rig.source.song("spotify:track:a", 10);
    let cached = rig.cached("spotify:track:a");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, [0; 3]).unwrap();
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    assert_eq!(std::fs::read(cached).unwrap().len(), 10);
}

#[tokio::test]
async fn a_lost_or_damaged_file_is_fetched_again_at_start() {
    let rig = Rig::new("corrupt").await;
    rig.source.song("spotify:track:a", 10);
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    let (dir, source) = rig.stop().await;
    let id = file_id("spotify:track:a");
    let path = dir.0.join("downloads/audio").join(&id[..2]).join(&id[2..]);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, [1; 4]).unwrap();
    lock(&source.fetched).clear();
    let rig = Rig::resume(dir, source, "me").await;
    rig.until(|rig| rig.has("spotify:track:a")).await;
    rig.until_done("spotify:track:a").await;
}

#[tokio::test]
async fn a_list_that_cannot_be_read_starts_over_and_deletes_nothing() {
    let rig = Rig::new("bad-index").await;
    rig.source.song("spotify:track:a", 10);
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    let (dir, source) = rig.stop().await;
    let index = index_path(&files(&dir), "me");
    std::fs::write(&index, b"{\"version\":1,").unwrap();
    let rig = Rig::resume(dir, source, "me").await;
    assert_eq!(rig.status("spotify:track:a"), None);
    assert!(rig.has("spotify:track:a"), "the file is left");
    assert!(index.with_extension("json.unreadable").exists());
}

#[tokio::test]
async fn removing_frees_the_file_and_nothing_else_holding_it_does() {
    let rig = Rig::new("remove").await;
    rig.source.song("spotify:track:a", 10);
    rig.source.song("spotify:track:b", 10);
    rig.source.list(
        "spotify:album:x",
        &["spotify:track:a", "spotify:track:b"],
        true,
    );
    rig.downloads.add("spotify:track:a", "A", None);
    rig.downloads.add("spotify:album:x", "X", None);
    rig.until_done("spotify:album:x").await;
    rig.downloads.remove("spotify:album:x");
    assert_eq!(rig.status("spotify:album:x"), None, "at once");
    rig.until(|rig| !rig.has("spotify:track:b")).await;
    assert!(!rig.cached("spotify:track:b").exists());
    assert!(rig.has("spotify:track:a"));
}

#[tokio::test]
async fn a_downloaded_playlist_follows_its_changes() {
    let rig = Rig::new("follow").await;
    for name in ["a", "b", "c"] {
        rig.source.song(&format!("spotify:track:{name}"), 6);
    }
    let list = "spotify:playlist:p";
    rig.source
        .list(list, &["spotify:track:a", "spotify:track:b"], true);
    rig.downloads.add(list, "P", None);
    rig.until_done(list).await;
    // Part of a list adds, and takes nothing away.
    rig.source.list(list, &["spotify:track:c"], false);
    rig.until(|rig| matches!(rig.status(list), Some(Status::Done { total: 3, .. })))
        .await;
    rig.source
        .list(list, &["spotify:track:b", "spotify:track:c"], true);
    rig.until(|rig| {
        matches!(rig.status(list), Some(Status::Done { total: 2, .. }))
            && !rig.has("spotify:track:a")
    })
    .await;
}

#[tokio::test]
async fn the_limit_and_a_full_disk_are_reported() {
    let rig = Rig::new("limit").await;
    rig.source.song("spotify:track:a", 10);
    rig.source.song("spotify:track:b", 10);
    rig.downloads.set_limit(Some(15));
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    rig.downloads.add("spotify:track:b", "B", None);
    rig.until(|rig| {
        matches!(
            rig.status("spotify:track:b"),
            Some(Status::Problem {
                problem: Problem::Limit,
                ..
            })
        )
    })
    .await;
    rig.downloads.set_limit(None);
    rig.downloads.retry_all();
    rig.until_done("spotify:track:b").await;
}

#[tokio::test]
async fn nothing_is_asked_while_paused_offline_or_the_player_loads() {
    let rig = Rig::new("pause").await;
    rig.source.song("spotify:track:a", 10);
    rig.source.offline.store(true, Ordering::Relaxed);
    rig.downloads.add("spotify:track:a", "A", None);
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(lock(&rig.source.fetched).is_empty());
    rig.downloads.set_player_busy(true);
    rig.source.offline.store(false, Ordering::Relaxed);
    rig.downloads.wake();
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(lock(&rig.source.fetched).is_empty());
    rig.downloads.pause_all();
    rig.downloads.set_player_busy(false);
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(lock(&rig.source.fetched).is_empty());
    let (dir, source) = rig.stop().await;
    let rig = Rig::resume(dir, source, "me").await;
    assert!(
        matches!(rig.status("spotify:track:a"), Some(Status::Paused { .. })),
        "a pause survives a restart"
    );
    rig.downloads.resume_all();
    rig.until_done("spotify:track:a").await;
}

#[tokio::test]
async fn two_accounts_share_files_but_not_lists() {
    let rig = Rig::new("accounts").await;
    rig.source.song("spotify:track:a", 10);
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    rig.downloads.set_account(Some("you".into()));
    rig.until(|rig| rig.status("spotify:track:a").is_none() && rig.downloads.ready())
        .await;
    lock(&rig.source.fetched).clear();
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    assert_eq!(rig.source.bytes_fetched(), 0);
    rig.downloads.remove_all();
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(rig.has("spotify:track:a"), "the first account keeps it");
    rig.downloads.set_account(Some("me".into()));
    rig.until_done("spotify:track:a").await;
    rig.downloads.remove_all();
    rig.until(|rig| !rig.has("spotify:track:a")).await;
}

#[tokio::test]
async fn another_quality_is_offered_and_the_old_file_stays_until_the_new_is_whole() {
    let rig = Rig::new("quality").await;
    rig.source.song("spotify:track:a", 10);
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    let outdated = |rig: &Rig, quality| {
        rig.downloads
            .read(|library| library.count_outdated(None, quality))
    };
    rig.downloads.set_quality(96);
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(outdated(&rig, 96), 1, "offered, not done on its own");
    *lock(&rig.source.cut_after) = Some(4);
    rig.downloads.update(None);
    let new = file_id("spotify:track:a@96");
    rig.until(|rig| files(&rig.dir).received(&new) > 0 || outdated(rig, 96) == 1)
        .await;
    assert!(rig.has("spotify:track:a"), "the old file stays");
    *lock(&rig.source.cut_after) = None;
    rig.downloads.update(None);
    rig.until(|rig| files(&rig.dir).has(&new, 10) && !rig.has("spotify:track:a"))
        .await;
    rig.until_done("spotify:track:a").await;
    assert_eq!(outdated(&rig, 96), 0);
}

#[tokio::test]
async fn removing_says_what_it_frees() {
    let rig = Rig::new("freed").await;
    rig.source.song("spotify:track:a", 10);
    rig.source
        .list("spotify:album:x", &["spotify:track:a"], true);
    rig.downloads.add("spotify:track:a", "A", None);
    rig.downloads.add("spotify:album:x", "X", None);
    rig.until_done("spotify:album:x").await;
    assert_eq!(
        rig.downloads.remove("spotify:track:a"),
        0,
        "the album holds it"
    );
    assert_eq!(rig.downloads.remove("spotify:album:x"), 10);
}

#[tokio::test]
async fn a_file_cut_short_while_running_is_fetched_again() {
    let rig = Rig::new("verify").await;
    rig.source.song("spotify:track:a", 10);
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    let cached = rig.cached("spotify:track:a");
    std::fs::remove_file(&cached).unwrap();
    std::fs::write(&cached, [0; 3]).unwrap();
    rig.until(|rig| std::fs::read(rig.cached("spotify:track:a")).is_ok_and(|b| b.len() == 10))
        .await;
    let id = file_id("spotify:track:a");
    let path = rig
        .dir
        .0
        .join("downloads/audio")
        .join(&id[..2])
        .join(&id[2..]);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&cached).unwrap();
    rig.until(|rig| rig.has("spotify:track:a")).await;
}

#[tokio::test]
async fn downloads_stay_playable_with_the_audio_cache_off() {
    let rig = Rig::new("cache-off").await;
    rig.source.song("spotify:track:a", 10);
    rig.downloads.set_cache_limit(0);
    rig.downloads.add("spotify:track:a", "A", None);
    rig.until_done("spotify:track:a").await;
    // Eviction runs again and again during a session.
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(rig.cached("spotify:track:a").exists());
}

#[tokio::test]
async fn signed_out_nothing_is_asked_for() {
    let rig = Rig::new("signed-out").await;
    rig.downloads.set_account(None);
    rig.until(|rig| !rig.downloads.ready()).await;
    rig.downloads.add("spotify:track:a", "A", None);
    assert_eq!(rig.status("spotify:track:a"), None);
}
