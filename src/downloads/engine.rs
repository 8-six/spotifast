//! The queue: what the interface asks for happens to the index at once, and
//! one task on the runtime makes the disk and Spotify agree with it.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::task::JoinSet;

use super::files::{Files, SPACE_RESERVE};
use super::index::{Item, Library, Problem, State};
use super::source::{FetchError, Source};

const VERSION: u32 = 1;

/// How fast the queue is allowed to work.
#[derive(Clone, Debug)]
pub struct Pace {
    /// Files fetched at the same time.
    pub files: usize,
    /// Bytes asked for in one request.
    pub chunk: u64,
    /// Rest between two requests of one file.
    pub rest: Duration,
    /// First wait after a failure; it doubles each time.
    pub backoff: Duration,
    /// Attempts before an item is reported as failed.
    pub attempts: u32,
    /// How often a downloaded collection is read again.
    pub follow: Duration,
    /// How often the loop looks again with nothing to prompt it.
    pub tick: Duration,
    /// How often finished files are checked to still be whole.
    pub verify: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            files: 2,
            chunk: 512 * 1024,
            rest: Duration::from_millis(100),
            backoff: Duration::from_secs(2),
            attempts: 5,
            follow: Duration::from_secs(10 * 60),
            tick: Duration::from_secs(30),
            verify: Duration::from_secs(5 * 60),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    account: String,
    library: Library,
}

#[derive(Default)]
struct Data {
    /// The account asked for.
    wanted: Option<String>,
    /// The account whose library is loaded.
    account: Option<String>,
    library: Library,
    /// Files other accounts' downloads name.
    others: BTreeSet<String>,
    /// Another account's index could not be read, so no file is safe to
    /// sweep away.
    unreadable: bool,
    /// Where the engine keeps the files.
    files: Option<Files>,
    /// Files something let go of.
    trash: BTreeSet<String>,
    changed: bool,
}

impl Data {
    fn referenced(&self, file: &str) -> bool {
        self.others.contains(file) || self.library.names(file)
    }

    /// Queues the files of dropped items for deletion and returns the bytes
    /// that frees: what another item or account holds stays.
    fn discard(&mut self, items: Vec<(String, Item)>) -> u64 {
        let mut freed = 0;
        for (_, item) in items {
            let (size, part) = if item.state == State::Done {
                (item.size, item.received)
            } else {
                (0, item.received)
            };
            for (file, bytes) in [
                (item.file, size + if item.updating { 0 } else { part }),
                (item.next, part),
            ] {
                if let Some(file) = file
                    && !self.referenced(&file)
                    && self.trash.insert(file)
                {
                    freed += bytes;
                }
            }
        }
        freed
    }
}

struct Shared {
    data: Mutex<Data>,
    wake: Notify,
    /// The player is loading: wait.
    busy: AtomicBool,
    /// The streaming quality in kbit/s.
    quality: AtomicU16,
    /// Bytes downloads may take, or `u64::MAX`.
    limit: AtomicU64,
    /// Bytes the audio cache may take.
    cache_limit: AtomicU64,
    /// Held while the index is written, so writes land in order.
    writing: tokio::sync::Mutex<()>,
    /// Collections to read again now.
    refresh: Mutex<BTreeSet<String>>,
    changed: Box<dyn Fn() + Send + Sync>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The interface's end of the queue. Nothing here touches the disk or the
/// network, so it may be called while drawing.
#[derive(Clone)]
pub struct Downloads {
    shared: Arc<Shared>,
}

impl Downloads {
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                data: Mutex::default(),
                wake: Notify::new(),
                busy: AtomicBool::new(false),
                quality: AtomicU16::new(320),
                limit: AtomicU64::new(u64::MAX),
                cache_limit: AtomicU64::new(u64::MAX),
                writing: tokio::sync::Mutex::default(),
                refresh: Mutex::default(),
                changed: Box::new(changed),
            }),
        }
    }

    /// Whose downloads to show and fetch; `None` when signed out.
    pub fn set_account(&self, account: Option<String>) {
        let mut data = lock(&self.shared.data);
        if data.wanted != account {
            data.wanted = account;
            drop(data);
            self.shared.wake.notify_one();
        }
    }

    /// Whether the account's downloads are loaded, so they can be asked for.
    pub fn ready(&self) -> bool {
        lock(&self.shared.data).account.is_some()
    }

    pub fn read<T>(&self, read: impl FnOnce(&Library) -> T) -> T {
        read(&lock(&self.shared.data).library)
    }

    fn change(&self, change: impl FnOnce(&mut Data)) {
        let mut data = lock(&self.shared.data);
        if data.account.is_none() {
            return;
        }
        change(&mut data);
        data.changed = true;
        drop(data);
        self.shared.wake.notify_one();
    }

    pub fn add(&self, uri: &str, name: &str, image: Option<String>) {
        self.change(|data| {
            data.library.add(uri, name, image);
        });
    }

    /// Returns the bytes this frees on the disk.
    pub fn remove(&self, uri: &str) -> u64 {
        let mut freed = 0;
        self.change(|data| {
            let gone = data.library.remove(uri);
            freed = data.discard(gone);
        });
        freed
    }

    pub fn remove_all(&self) -> u64 {
        let mut freed = 0;
        self.change(|data| {
            let gone = data.library.clear();
            freed = data.discard(gone);
        });
        freed
    }

    /// Fetches again, at the streaming quality, what was downloaded at
    /// another one: `uri`'s songs, or everything.
    pub fn update(&self, uri: Option<&str>) {
        let quality = self.shared.quality.load(Ordering::Relaxed);
        self.change(|data| data.library.update(uri, quality));
    }

    /// The songs the app already knows a downloaded collection to hold.
    pub fn set_members(&self, uri: &str, members: Vec<String>) {
        self.change(|data| {
            let gone = data.library.set_members(uri, members);
            data.discard(gone);
        });
    }

    pub fn pause(&self, uri: &str) {
        self.change(|data| data.library.pause(uri));
    }

    pub fn resume(&self, uri: &str) {
        self.change(|data| data.library.resume(uri));
    }

    pub fn pause_all(&self) {
        self.change(|data| data.library.paused = true);
    }

    pub fn resume_all(&self) {
        self.change(|data| data.library.paused = false);
    }

    pub fn retry(&self, uri: &str) {
        self.change(|data| data.library.retry(uri));
    }

    pub fn retry_all(&self) {
        self.change(|data| data.library.retry_all());
    }

    /// Reads a downloaded collection again soon: the app saw it change.
    pub fn refresh(&self, uri: &str) {
        if self.read(|library| library.group(uri).is_some()) {
            lock(&self.shared.refresh).insert(uri.to_owned());
            self.shared.wake.notify_one();
        }
    }

    /// The streaming quality, which new downloads are fetched at.
    pub fn set_quality(&self, kbps: u16) {
        self.shared.quality.store(kbps, Ordering::Relaxed);
    }

    pub fn set_player_busy(&self, busy: bool) {
        self.shared.busy.store(busy, Ordering::Relaxed);
    }

    /// Bytes downloads may take; `None` for no limit but the disk's.
    pub fn set_limit(&self, limit: Option<u64>) {
        let limit = limit.unwrap_or(u64::MAX);
        if self.shared.limit.swap(limit, Ordering::Relaxed) != limit {
            self.shared.wake.notify_one();
        }
    }

    /// Bytes the audio cache may take, 0 to keep nothing.
    pub fn set_cache_limit(&self, limit: u64) {
        if self.shared.cache_limit.swap(limit, Ordering::Relaxed) != limit {
            self.shared.wake.notify_one();
        }
    }

    /// Shows a library without reading or writing any file.
    #[cfg(any(test, feature = "demo"))]
    pub fn preset(&self, account: &str, library: Library) {
        let mut data = lock(&self.shared.data);
        data.wanted = Some(account.to_owned());
        data.account = Some(account.to_owned());
        data.library = library;
    }

    /// Call when the source becomes able to answer.
    pub fn wake(&self) {
        self.shared.wake.notify_one();
    }

    /// Writes what has not been saved yet, before the app exits.
    pub async fn flush(&self) {
        let root = lock(&self.shared.data).files.clone();
        if let Some(files) = root {
            save(&self.shared, &files).await;
        }
    }

    /// The queue's own task, to spawn once on the runtime, which ends it at
    /// shutdown.
    pub fn engine<S: Source>(
        &self,
        source: Arc<S>,
        files: Files,
        pace: Pace,
    ) -> impl Future<Output = ()> + Send + 'static {
        lock(&self.shared.data).files = Some(files.clone());
        drive(self.shared.clone(), source, files, pace)
    }
}

fn index_path(files: &Files, account: &str) -> PathBuf {
    let name: String = account.bytes().map(|byte| format!("{byte:02x}")).collect();
    files.root().join("index").join(format!("{name}.json"))
}

fn read_index(path: &Path) -> Option<Saved> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (saved.version == VERSION).then_some(saved)
}

fn write_index(files: &Files, account: &str, library: Library) {
    let saved = Saved {
        version: VERSION,
        account: account.to_owned(),
        library,
    };
    let written = serde_json::to_vec(&saved)
        .map_err(std::io::Error::other)
        .and_then(|bytes| fastframe_file::write(&index_path(files, account), bytes));
    if let Err(error) = written {
        log::warn!("could not save the downloads list: {error}");
    }
}

struct Loaded {
    library: Library,
    others: BTreeSet<String>,
    unreadable: bool,
}

/// Reads an account's index and makes it agree with the files on disk.
fn load(files: &Files, account: &str) -> Loaded {
    let own = index_path(files, account);
    let mut others = BTreeSet::new();
    let mut unreadable = false;
    for entry in std::fs::read_dir(files.root().join("index"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        if path == own || path.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        match read_index(&path) {
            Some(saved) => others.extend(
                saved
                    .library
                    .items
                    .into_values()
                    .flat_map(|item| [item.file, item.next])
                    .flatten(),
            ),
            None => unreadable = true,
        }
    }
    let mut library = Library::default();
    if own.exists() {
        match read_index(&own) {
            Some(saved) if saved.account == account => library = saved.library,
            _ => {
                // Keep it for a newer version, or a person, to read.
                log::warn!("the downloads list could not be read; starting a new one");
                let _ = std::fs::rename(&own, own.with_extension("json.unreadable"));
                unreadable = true;
            }
        }
    } else if own.with_extension("json.unreadable").exists() {
        unreadable = true;
    }
    for item in library.items.values_mut() {
        let Some(file) = item.file.clone() else {
            if item.state == State::Done {
                item.state = State::Waiting;
            }
            continue;
        };
        if files.has(&file, item.size) {
            item.state = State::Done;
            if let Err(error) = files.publish(&file) {
                log::warn!("could not give the player a download: {error}");
            }
            item.received = item.next.as_deref().map_or(0, |next| files.received(next));
        } else {
            if item.state == State::Done {
                item.state = State::Waiting;
            }
            item.updating = false;
            item.next = None;
            item.received = files.received(&file);
        }
    }
    if !unreadable {
        files.sweep(|id| others.contains(id) || library.names(id));
    }
    Loaded {
        library,
        others,
        unreadable,
    }
}

/// What a fetch task ended as.
struct Ended {
    uri: String,
    /// The limit on requests Spotify named, if that ended it.
    wait: Option<Duration>,
}

struct Job<S> {
    shared: Arc<Shared>,
    source: Arc<S>,
    files: Files,
    pace: Pace,
    account: String,
    uri: String,
}

enum Stop {
    /// Removed, paused or signed out: nothing to report.
    Quietly,
    Wait(Duration),
    Problem(Problem),
    Again(String),
}

impl From<FetchError> for Stop {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::Offline => Stop::Wait(Duration::from_secs(5)),
            FetchError::RateLimited(wait) => Stop::Wait(wait),
            FetchError::Unavailable => Stop::Problem(Problem::Unavailable),
            FetchError::Failed(why) => Stop::Again(why),
        }
    }
}

fn disk(error: std::io::Error) -> Stop {
    Stop::Problem(if error.kind() == std::io::ErrorKind::StorageFull {
        Problem::NoSpace
    } else {
        Problem::Failed(error.to_string())
    })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, Stop> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| Stop::Problem(Problem::Failed(error.to_string())))?
        .map_err(disk)
}

impl<S: Source> Job<S> {
    /// Changes the item if this job still has a reason to work on it.
    fn item<T>(&self, change: impl FnOnce(&mut Item) -> T) -> Result<T, Stop> {
        let mut data = lock(&self.shared.data);
        if data.account.as_deref() != Some(&self.account)
            || data.wanted.as_deref() != Some(&self.account)
            || !data.library.runnable(&self.uri)
        {
            return Err(Stop::Quietly);
        }
        data.library
            .items
            .get_mut(&self.uri)
            .map(change)
            .ok_or(Stop::Quietly)
    }

    /// Records a change worth saving and showing.
    fn note(&self) {
        lock(&self.shared.data).changed = true;
        // Saved at once: a part whose file the index does not name is swept.
        self.shared.wake.notify_one();
        (self.shared.changed)();
    }

    /// Lets the player have the network while it loads.
    async fn give_way(&self) -> Result<(), Stop> {
        while self.shared.busy.load(Ordering::Relaxed) {
            self.item(|_| ())?;
            tokio::time::sleep(self.pace.rest.max(Duration::from_millis(20))).await;
        }
        Ok(())
    }

    /// `file` is whole and becomes the item's download.
    fn done(&self, file: &str, size: u64, quality: u16) -> Result<(), Stop> {
        let replaced = self.item(|item| {
            let replaced = item.file.replace(file.to_owned()).filter(|old| old != file);
            item.size = size;
            item.quality = quality;
            item.state = State::Done;
            item.updating = false;
            item.next = None;
            item.received = 0;
            replaced
        })?;
        if let Some(old) = replaced {
            lock(&self.shared.data).trash.insert(old);
        }
        self.note();
        Ok(())
    }

    async fn run(&self) -> Result<(), Stop> {
        self.give_way().await?;
        let quality = self.shared.quality.load(Ordering::Relaxed);
        let audio = self.source.resolve(&self.uri, quality).await?;
        let file = audio.file.clone();
        let (known, updating, replaced) = self.item(|item| {
            item.title = audio.title;
            item.subtitle = audio.subtitle;
            item.image = audio.image;
            item.duration_ms = audio.duration_ms;
            // An update keeps the finished file until the new one is whole.
            if item.state == State::Done && item.updating {
                if item.file.as_deref() == Some(file.as_str()) {
                    return (item.size, false, item.next.take());
                }
                let replaced = item.next.replace(file.clone()).filter(|old| *old != file);
                return (0, true, replaced);
            }
            let replaced = item.file.take().filter(|old| *old != file);
            if replaced.is_some() {
                item.size = 0;
            }
            item.file = Some(file.clone());
            item.quality = quality;
            (item.size, false, replaced)
        })?;
        if let Some(old) = replaced {
            lock(&self.shared.data).trash.insert(old);
        }
        self.note();
        let files = self.files.clone();
        let id = file.clone();
        if known > 0 && files.has(&id, known) {
            blocking(move || files.publish(&id)).await?;
            return self.done(&file, known, quality);
        }
        let size = self.source.fetch(&file, 0, 1).await?.size;
        if !updating {
            self.item(|item| item.size = size)?;
        }
        let (files, id) = (self.files.clone(), file.clone());
        let (has, mut received) = blocking(move || {
            // Another account's download, or a whole cached song.
            if files.has(&id, size) {
                files.publish(&id)?;
                return Ok((true, size));
            }
            if files.adopt_cached(&id, size)? {
                return Ok((true, size));
            }
            if files.received(&id) > size {
                files.discard_part(&id)?;
            }
            Ok((false, files.received(&id)))
        })
        .await?;
        if has {
            log::info!(
                "downloads: {} was already on disk as file {file}, nothing fetched",
                self.uri
            );
            return self.done(&file, size, quality);
        }
        log::info!(
            "downloads: fetching {} as file {file} at {quality} kbit/s, {received} of {size} bytes here",
            self.uri
        );
        self.room_for(size, received).await?;
        while received < size {
            self.give_way().await?;
            self.item(|item| item.received = received)?;
            let length = self.pace.chunk.min(size - received);
            let chunk = self.source.fetch(&file, received, length).await?;
            if chunk.size != size || chunk.bytes.is_empty() || chunk.bytes.len() as u64 > length {
                let (files, id) = (self.files.clone(), file.clone());
                blocking(move || files.discard_part(&id)).await?;
                return Err(Stop::Again("Spotify sent a different file".into()));
            }
            // Ask again just before writing: a removal must not be undone by
            // a chunk that was on its way.
            self.item(|_| ())?;
            let (files, id) = (self.files.clone(), file.clone());
            received = blocking(move || files.append(&id, &chunk.bytes)).await?;
            self.item(|item| item.received = received)?;
            (self.shared.changed)();
            tokio::time::sleep(self.pace.rest).await;
        }
        let (files, id) = (self.files.clone(), file.clone());
        match blocking(move || files.finish(&id, size)).await {
            Ok(()) => {
                log::info!(
                    "downloads: {} finished, file {file} linked into the audio cache",
                    self.uri
                );
                self.done(&file, size, quality)
            }
            Err(Stop::Problem(Problem::NoSpace)) => Err(Stop::Problem(Problem::NoSpace)),
            Err(_) => Err(Stop::Again("the file did not arrive whole".into())),
        }
    }

    /// Checks the listener's limit and the disk before fetching.
    async fn room_for(&self, size: u64, received: u64) -> Result<(), Stop> {
        let limit = self.shared.limit.load(Ordering::Relaxed);
        if lock(&self.shared.data).library.bytes().saturating_add(size) > limit {
            return Err(Stop::Problem(Problem::Limit));
        }
        let files = self.files.clone();
        let free = blocking(move || files.free_space()).await?;
        if free < (size - received).saturating_add(SPACE_RESERVE) {
            return Err(Stop::Problem(Problem::NoSpace));
        }
        Ok(())
    }
}

/// Runs one item to its end, retrying what is worth retrying.
async fn fetch<S: Source>(job: Job<S>) -> Ended {
    let mut wait = job.pace.backoff;
    let mut attempts = 0;
    let stopped = loop {
        match job.run().await {
            Err(Stop::Again(why)) => {
                attempts += 1;
                log::warn!(
                    "downloads: {} attempt {attempts} of {} failed: {why}",
                    job.uri,
                    job.pace.attempts
                );
                if attempts >= job.pace.attempts {
                    break Err(Stop::Problem(Problem::Failed(why)));
                }
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
            other => break other,
        }
    };
    let mut limited = None;
    match stopped {
        Err(Stop::Wait(wait)) => {
            log::warn!(
                "downloads: {} waits {} s before Spotify is asked again",
                job.uri,
                wait.as_secs()
            );
            limited = Some(wait);
        }
        Err(Stop::Problem(problem)) => {
            log::warn!("downloads: {} failed: {problem:?}", job.uri);
            let abandoned = job.item(|item| {
                if item.state == State::Done && item.updating {
                    // The finished file is still there and still counts.
                    item.updating = false;
                    item.received = 0;
                    item.update_problem = Some(problem);
                    item.next.take()
                } else {
                    item.state = State::Problem(problem);
                    None
                }
            });
            if let Ok(next) = abandoned {
                lock(&job.shared.data).trash.extend(next);
                job.note();
            }
        }
        _ => {}
    }
    Ended {
        uri: job.uri,
        wait: limited,
    }
}

async fn drive<S: Source>(shared: Arc<Shared>, source: Arc<S>, files: Files, pace: Pace) {
    let mut jobs = JoinSet::new();
    let mut active = BTreeSet::new();
    let mut resting_until: Option<Instant> = None;
    let mut followed: HashMap<String, Instant> = HashMap::new();
    let mut trimmed: Option<(Instant, u64)> = None;
    let mut verified = Instant::now();
    loop {
        // Switch accounts only once nothing is writing for the old one.
        let (wanted, loaded) = {
            let data = lock(&shared.data);
            (data.wanted.clone(), data.account.clone())
        };
        if wanted != loaded && active.is_empty() {
            save(&shared, &files).await;
            let load_files = files.clone();
            let account = wanted.clone();
            let found = tokio::task::spawn_blocking(move || {
                account.map(|account| load(&load_files, &account))
            })
            .await
            .ok()
            .flatten();
            let mut data = lock(&shared.data);
            match found {
                Some(found) => {
                    data.library = found.library;
                    data.others = found.others;
                    data.unreadable = found.unreadable;
                }
                None => {
                    data.library = Library::default();
                    data.others.clear();
                }
            }
            data.account = wanted;
            data.trash.clear();
            followed.clear();
            drop(data);
            (shared.changed)();
        }

        empty_trash(&shared, &files).await;
        if verified.elapsed() >= pace.verify {
            verified = Instant::now();
            verify(&shared, &files).await;
        }

        let resting = resting_until.is_some_and(|until| until > Instant::now());
        if source.ready() && !resting {
            read_collections(&shared, source.as_ref(), &pace, &mut followed).await;
            let next = {
                let data = lock(&shared.data);
                let account = data.account.clone().filter(|_| data.wanted == data.account);
                account.map(|account| {
                    let free = pace.files.saturating_sub(active.len());
                    (account, data.library.next_waiting(&active, free))
                })
            };
            if let Some((account, next)) = next {
                for uri in next {
                    active.insert(uri.clone());
                    jobs.spawn(fetch(Job {
                        shared: shared.clone(),
                        source: source.clone(),
                        files: files.clone(),
                        pace: pace.clone(),
                        account: account.clone(),
                        uri,
                    }));
                }
            }
        }

        save(&shared, &files).await;

        let cache_limit = shared.cache_limit.load(Ordering::Relaxed);
        if trimmed.is_none_or(|(at, limit)| limit != cache_limit || at.elapsed() >= pace.tick) {
            trimmed = Some((Instant::now(), cache_limit));
            trim(&files, cache_limit).await;
        }

        let rest = resting_until
            .map(|until| until.saturating_duration_since(Instant::now()))
            .filter(|rest| !rest.is_zero());
        tokio::select! {
            Some(ended) = jobs.join_next(), if !jobs.is_empty() => {
                match ended {
                    Ok(ended) => {
                        active.remove(&ended.uri);
                        if let Some(wait) = ended.wait {
                            resting_until = Some(Instant::now() + wait);
                        }
                    }
                    Err(error) => {
                        log::warn!("a download task failed: {error}");
                        active.clear();
                        jobs.abort_all();
                    }
                }
            }
            () = shared.wake.notified() => {}
            () = tokio::time::sleep(rest.unwrap_or(pace.tick).min(pace.tick)) => {}
        }
    }
}

/// Checks, while the app runs, that every finished download is still whole
/// and still where the player looks: one that is not is fetched again before
/// it is played.
async fn verify(shared: &Arc<Shared>, files: &Files) {
    let finished: Vec<(String, u64)> = lock(&shared.data)
        .library
        .items
        .values()
        .filter(|item| item.state == State::Done)
        .filter_map(|item| Some((item.file.clone()?, item.size)))
        .collect();
    let files = files.clone();
    let lost = tokio::task::spawn_blocking(move || {
        finished
            .into_iter()
            .filter(|(file, size)| !files.has(file, *size) || files.publish(file).is_err())
            .map(|(file, _)| file)
            .collect::<BTreeSet<_>>()
    })
    .await
    .unwrap_or_default();
    if lost.is_empty() {
        return;
    }
    log::warn!(
        "downloads: {} finished files are missing or cut short and will be fetched again",
        lost.len()
    );
    let mut data = lock(&shared.data);
    for item in data.library.items.values_mut() {
        if item.file.as_ref().is_some_and(|file| lost.contains(file)) {
            item.state = State::Waiting;
            item.updating = false;
        }
    }
    data.changed = true;
}

async fn trim(files: &Files, limit: u64) {
    if limit == u64::MAX {
        return;
    }
    let (cache, downloads) = (files.cache_dir(), files.audio_dir());
    let trimmed = tokio::task::spawn_blocking(move || {
        crate::storage::trim_audio_cache(&cache, &downloads, limit)
    })
    .await;
    if let Ok(Err(error)) = trimmed {
        log::warn!("could not trim the audio cache: {error}");
    }
}

async fn save(shared: &Arc<Shared>, files: &Files) {
    let _writing = shared.writing.lock().await;
    let changed = {
        let mut data = lock(&shared.data);
        std::mem::take(&mut data.changed)
            .then(|| data.account.clone().map(|a| (a, data.library.clone())))
            .flatten()
    };
    if let Some((account, library)) = changed {
        (shared.changed)();
        let files = files.clone();
        let _ = tokio::task::spawn_blocking(move || write_index(&files, &account, library)).await;
    }
}

/// Deletes the files nothing names any more. A job still writing one finds
/// its item gone before its next write.
async fn empty_trash(shared: &Arc<Shared>, files: &Files) {
    let gone: Vec<String> = {
        let mut data = lock(&shared.data);
        if data.trash.is_empty() || data.unreadable {
            return;
        }
        std::mem::take(&mut data.trash)
            .into_iter()
            .filter(|file| !data.referenced(file))
            .collect()
    };
    if gone.is_empty() {
        return;
    }
    let files = files.clone();
    let _ = tokio::task::spawn_blocking(move || {
        for file in gone {
            if let Err(error) = files.remove(&file) {
                log::warn!("could not remove a download: {error}");
            }
        }
    })
    .await;
}

/// Reads the list of one downloaded collection that needs it: a new one, one
/// the app saw change, or one not read for a while.
async fn read_collections<S: Source>(
    shared: &Arc<Shared>,
    source: &S,
    pace: &Pace,
    followed: &mut HashMap<String, Instant>,
) {
    loop {
        let asked = lock(&shared.refresh).clone();
        let next = {
            let data = lock(&shared.data);
            data.library
                .groups
                .iter()
                .filter(|group| !group.kind.is_single() && !group.paused)
                .find(|group| {
                    asked.contains(&group.uri)
                        || (group.problem.is_none()
                            && (!group.resolved
                                || followed
                                    .get(&group.uri)
                                    .is_none_or(|at| at.elapsed() >= pace.follow)))
                })
                .map(|group| group.uri.clone())
        };
        let Some(uri) = next else { return };
        lock(&shared.refresh).remove(&uri);
        followed.insert(uri.clone(), Instant::now());
        match source.members(&uri).await {
            Ok(members) => {
                let mut data = lock(&shared.data);
                let mut uris = members.uris;
                if !members.complete
                    && let Some(group) = data.library.group(&uri)
                {
                    // Part of a list may add songs, never take them away.
                    uris.splice(0..0, group.members.clone());
                }
                let gone = data.library.set_members(&uri, uris);
                data.discard(gone);
                data.changed = true;
            }
            Err(FetchError::Offline | FetchError::RateLimited(_)) => {
                followed.remove(&uri);
                return;
            }
            Err(error) => {
                log::warn!("downloads: could not read the songs of {uri}: {error:?}");
                let mut data = lock(&shared.data);
                if let Some(group) = data.library.groups.iter_mut().find(|g| g.uri == uri) {
                    group.problem = Some(match error {
                        FetchError::Failed(why) => Problem::Failed(why),
                        _ => Problem::Unavailable,
                    });
                    data.changed = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
