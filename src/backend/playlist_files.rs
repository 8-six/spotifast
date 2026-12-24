//! The playlist caches on disk. A snapshot's rows are appended to a data file that a manifest names.

use super::*;

/// A playlist's items on disk, valid for exactly one snapshot.
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct CachedPlaylist {
    pub(super) snapshot: String,
    pub(super) items: Vec<PlaylistItem>,
    /// Absent in the original whole-playlist cache format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) total: Option<u32>,
    /// A value means this is a prefix. Absent means the cache is complete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) next_offset: Option<u32>,
}

#[cfg(test)]
pub(super) async fn read_cached_playlist(
    path: std::path::PathBuf,
) -> std::io::Result<CachedPlaylist> {
    tokio::task::spawn_blocking(move || read_cached_playlist_file(&path))
        .await
        .map_err(std::io::Error::other)?
}

pub(super) fn read_cached_playlist_file(path: &std::path::Path) -> std::io::Result<CachedPlaylist> {
    let file = std::fs::File::open(path)?;
    // Parse on the file worker without keeping the entire JSON alongside
    // the deserialized playlist. Snapshot/count validation still follows.
    serde_json::from_reader(std::io::BufReader::new(file)).map_err(std::io::Error::other)
}

pub(super) async fn read_playlist_cache(
    path: std::path::PathBuf,
) -> std::io::Result<(CachedPlaylist, bool)> {
    tokio::task::spawn_blocking(move || {
        // A writer may have created a row file that its manifest does not yet
        // reference. Hold the account lock through both reading and recovery.
        let lock = playlist_cache_lock(&path);
        if let Err(error) = &lock {
            log::warn!("unable to lock playlist cache {}: {error}", path.display());
        }
        let cache = read_incremental_playlist_cache_file(&path)
            .map(|cache| (cache, true))
            // A missing or damaged new cache must not hide an older JSON cache.
            .or_else(|_| read_cached_playlist_file(&path).map(|cache| (cache, false)));
        if lock.is_ok()
            && let Err(error) = cleanup_unreferenced_playlist_rows(&path)
        {
            log::warn!("unable to clean playlist cache {}: {error}", path.display());
        }
        cache.map(|(mut cached, appendable)| {
            for row in &mut cached.items {
                for item in row.item.iter_mut().chain(row.track.iter_mut()) {
                    if let PlayableItem::Track(track) = item {
                        session_reads::normalize_local_track_labels(track);
                    }
                }
            }
            (cached, appendable)
        })
    })
    .await
    .map_err(std::io::Error::other)?
}

#[cfg(test)]
pub(super) async fn write_cached_playlist(
    path: std::path::PathBuf,
    cached: CachedPlaylist,
) -> std::io::Result<()> {
    // Move the checkpoint into the file worker without another model clone.
    // Awaiting it preserves checkpoint order, including after playlist edits.
    tokio::task::spawn_blocking(move || write_cached_playlist_file(&path, &cached))
        .await
        .map_err(std::io::Error::other)?
}

#[cfg(test)]
pub(super) fn write_cached_playlist_file(
    path: &std::path::Path,
    cached: &CachedPlaylist,
) -> std::io::Result<()> {
    use std::io::Write;

    fastframe_file::write_with(path, fastframe_file::Access::Default, |file| {
        // Buffer small serializer writes without retaining the whole JSON file.
        let mut writer = std::io::BufWriter::new(file);
        serde_json::to_writer(&mut writer, cached).map_err(std::io::Error::other)?;
        writer.flush()
    })
}

/// The manifest stays constant-sized as the row file grows. A reader only
/// consumes `bytes`, so an interrupted append cannot become visible.
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct PlaylistCacheManifest {
    pub(super) version: u8,
    pub(super) snapshot: String,
    pub(super) data_file: u64,
    pub(super) bytes: u64,
    pub(super) rows: u32,
    pub(super) total: u32,
    pub(super) next_offset: Option<u32>,
}

pub(super) fn playlist_manifest_path(path: &std::path::Path) -> std::path::PathBuf {
    path.with_extension("manifest.json")
}

pub(super) fn playlist_data_path(path: &std::path::Path, data_file: u64) -> std::path::PathBuf {
    path.with_extension(format!("rows.{data_file:016x}"))
}

pub(super) fn log_cache_removal(path: &std::path::Path, result: std::io::Result<()>) {
    if let Err(error) = result
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("unable to remove {}: {error}", path.display());
    }
}

/// Removes every account's cached playlist pages. Each account's pages are
/// emptied under its lock, so a reader never sees half of them; the
/// unlocked lock file and the directories go after.
pub(super) fn purge_playlist_caches(root: &std::path::Path) {
    if let Ok(accounts) = std::fs::read_dir(root) {
        for account in accounts.flatten() {
            let dir = account.path();
            if !dir.is_dir() {
                continue;
            }
            let lock = match playlist_cache_lock(&dir.join(".purge")) {
                Ok(lock) => lock,
                Err(error) => {
                    log::warn!("unable to lock {}: {error}", dir.display());
                    continue;
                }
            };
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if entry.file_name() == ".playlist-cache.lock" {
                    continue;
                }
                let removed = if path.is_dir() {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
                log_cache_removal(&path, removed);
            }
            drop(lock);
        }
    }
    log_cache_removal(root, std::fs::remove_dir_all(root));
}

pub(super) fn playlist_cache_lock(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "playlist cache has no parent",
        )
    })?;
    std::fs::create_dir_all(parent)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join(".playlist-cache.lock"))?;
    file.lock()?;
    Ok(file)
}

/// Recover row files from interrupted replacements. Run under the account
/// lock so a new, unpublished row file cannot be mistaken for an orphan.
pub(super) fn cleanup_unreferenced_playlist_rows(path: &std::path::Path) -> std::io::Result<()> {
    let current = match read_playlist_manifest(path) {
        Ok(manifest) => Some(manifest.data_file),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "playlist cache has no parent",
        )
    })?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid playlist cache name",
            )
        })?;
    let prefix = format!("{stem}.rows.");
    for entry in std::fs::read_dir(parent)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix(&prefix)) else {
            continue;
        };
        if suffix.len() != 16 || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        let data_file = u64::from_str_radix(suffix, 16).map_err(std::io::Error::other)?;
        if Some(data_file) == current {
            continue;
        }
        if let Err(error) = std::fs::remove_file(entry.path())
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!(
                "unable to remove orphan playlist rows {}: {error}",
                entry.path().display()
            );
        }
    }
    Ok(())
}

pub(super) fn read_playlist_manifest(
    path: &std::path::Path,
) -> std::io::Result<PlaylistCacheManifest> {
    let file = std::fs::File::open(playlist_manifest_path(path))?;
    let manifest: PlaylistCacheManifest =
        serde_json::from_reader(std::io::BufReader::new(file)).map_err(std::io::Error::other)?;
    if manifest.version != 2
        || manifest.rows > manifest.total
        || manifest
            .next_offset
            .is_some_and(|offset| offset > manifest.total)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid playlist cache manifest",
        ));
    }
    Ok(manifest)
}

pub(super) fn read_incremental_playlist_cache_file(
    path: &std::path::Path,
) -> std::io::Result<CachedPlaylist> {
    use std::io::Read;

    let manifest = read_playlist_manifest(path)?;
    let file = std::fs::File::open(playlist_data_path(path, manifest.data_file))?;
    if file.metadata()?.len() < manifest.bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "truncated playlist cache data",
        ));
    }
    // Parsed from memory: serde_json reads a `Reader` byte by byte, several
    // times slower, and a long playlist's rows run to megabytes.
    let mut bytes = Vec::new();
    file.take(manifest.bytes).read_to_end(&mut bytes)?;
    let mut items = Vec::new();
    for block in serde_json::Deserializer::from_slice(&bytes).into_iter::<Vec<PlaylistItem>>() {
        let block = block.map_err(std::io::Error::other)?;
        if items.is_empty() {
            items = block;
        } else {
            items.extend(block);
        }
        if items.len() > manifest.rows as usize {
            break;
        }
    }
    if items.len() != manifest.rows as usize {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "playlist cache row count does not match its manifest",
        ));
    }
    Ok(CachedPlaylist {
        snapshot: manifest.snapshot,
        items,
        total: Some(manifest.total),
        next_offset: manifest.next_offset,
    })
}

/// For the `app::perf` benchmarks: a playlist cache as the app writes it.
#[cfg(all(test, feature = "demo"))]
pub(crate) fn write_playlist_cache_for_perf(
    path: &std::path::Path,
    items: Vec<PlaylistItem>,
) -> std::io::Result<()> {
    let total = items.len() as u32;
    write_incremental_playlist_cache_file(
        path,
        "perf".into(),
        PlaylistCacheRows::Replace(items),
        total,
        None,
    )
}

/// For the `app::perf` benchmarks: the rows read back.
#[cfg(all(test, feature = "demo"))]
pub(crate) fn read_playlist_cache_for_perf(path: &std::path::Path) -> std::io::Result<usize> {
    read_incremental_playlist_cache_file(path).map(|cache| cache.items.len())
}

/// Keep writes in command order without making the command loop wait for disk.
pub(super) async fn store_playlist_caches(
    mut writes: mpsc::Receiver<PlaylistCacheJob>,
    events: std::sync::mpsc::Sender<Event>,
    waker: Waker,
) {
    while let Some(job) = writes.recv().await {
        let write = match job {
            PlaylistCacheJob::Write(write) => write,
            PlaylistCacheJob::Purge(root) => {
                let purged = tokio::task::spawn_blocking(move || purge_playlist_caches(&root));
                if let Err(error) = purged.await {
                    log::warn!("unable to remove the playlist caches: {error}");
                }
                continue;
            }
        };
        let PlaylistCacheWrite {
            path,
            account_id,
            id,
            generation,
            snapshot,
            rows,
            total,
            next_offset,
        } = write;
        let result = write_incremental_playlist_cache(
            path.clone(),
            snapshot.clone(),
            rows,
            total,
            next_offset,
        )
        .await;
        if let Err(error) = &result {
            log::warn!("unable to store playlist cache {}: {error}", path.display());
        }
        let _ = events.send(Event::PlaylistCacheStored {
            account_id,
            id,
            generation,
            snapshot,
            success: result.is_ok(),
        });
        waker.wake();
    }
}

pub(super) async fn write_incremental_playlist_cache(
    path: std::path::PathBuf,
    snapshot: String,
    rows: PlaylistCacheRows,
    total: u32,
    next_offset: Option<u32>,
) -> std::io::Result<()> {
    tokio::task::spawn_blocking(move || {
        write_incremental_playlist_cache_file(&path, snapshot, rows, total, next_offset)
    })
    .await
    .map_err(std::io::Error::other)?
}

pub(super) fn write_incremental_playlist_cache_file(
    path: &std::path::Path,
    snapshot: String,
    rows: PlaylistCacheRows,
    total: u32,
    next_offset: Option<u32>,
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};

    if next_offset.is_some_and(|offset| offset > total) {
        return Err(Error::new(ErrorKind::InvalidInput, "offset exceeds total"));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _lock = playlist_cache_lock(path)?;
    match rows {
        PlaylistCacheRows::Replace(items) => {
            let count = u32::try_from(items.len())
                .map_err(|_| Error::new(ErrorKind::InvalidInput, "too many playlist rows"))?;
            if count > total {
                return Err(Error::new(ErrorKind::InvalidInput, "rows exceed total"));
            }
            let (file, data_file) = create_playlist_data_file(path)?;
            let data_path = playlist_data_path(path, data_file);
            let result = (|| {
                let bytes = write_playlist_block(file, &items)?;
                write_playlist_manifest(
                    path,
                    &PlaylistCacheManifest {
                        version: 2,
                        snapshot,
                        data_file,
                        bytes,
                        rows: count,
                        total,
                        next_offset,
                    },
                )
            })();
            if result.is_err() {
                if let Err(error) = std::fs::remove_file(&data_path) {
                    log::warn!(
                        "unable to remove incomplete playlist rows {}: {error}",
                        data_path.display()
                    );
                }
            } else if let Err(error) = cleanup_unreferenced_playlist_rows(path) {
                log::warn!("unable to clean playlist cache {}: {error}", path.display());
            }
            result
        }
        PlaylistCacheRows::Append {
            previous_rows,
            previous_offset,
            items,
        } => {
            let mut manifest = read_playlist_manifest(path)?;
            if manifest.snapshot != snapshot
                || manifest.total != total
                || manifest.rows as usize != previous_rows
                || manifest.next_offset.unwrap_or(manifest.total) != previous_offset
            {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "playlist cache changed before append",
                ));
            }
            let added = u32::try_from(items.len())
                .map_err(|_| Error::new(ErrorKind::InvalidInput, "too many playlist rows"))?;
            let count = manifest
                .rows
                .checked_add(added)
                .filter(|count| *count <= total)
                .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "rows exceed total"))?;
            let data_path = playlist_data_path(path, manifest.data_file);
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(data_path)?;
            if file.metadata()?.len() < manifest.bytes {
                return Err(Error::new(ErrorKind::UnexpectedEof, "truncated cache data"));
            }
            // Drop bytes from a write whose manifest was never published.
            file.set_len(manifest.bytes)?;
            use std::io::{Seek, SeekFrom};
            file.seek(SeekFrom::Start(manifest.bytes))?;
            let bytes = write_playlist_block(file, &items)?;
            manifest.bytes = bytes;
            manifest.rows = count;
            manifest.next_offset = next_offset;
            write_playlist_manifest(path, &manifest)
        }
    }
}

pub(super) fn create_playlist_data_file(
    path: &std::path::Path,
) -> std::io::Result<(std::fs::File, u64)> {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    for attempt in 0..1024 {
        let data_file = seed.wrapping_add(attempt);
        let candidate = playlist_data_path(path, data_file);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(candidate)
        {
            Ok(file) => return Ok((file, data_file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "playlist cache data names exhausted",
    ))
}

pub(super) fn write_playlist_block(
    file: std::fs::File,
    items: &[PlaylistItem],
) -> std::io::Result<u64> {
    use std::io::Write;

    let mut writer = std::io::BufWriter::new(file);
    serde_json::to_writer(&mut writer, items).map_err(std::io::Error::other)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    let file = writer.into_inner().map_err(|error| error.into_error())?;
    // Publish the manifest only after its referenced bytes are durable.
    file.sync_all()?;
    Ok(file.metadata()?.len())
}

pub(super) fn write_playlist_manifest(
    path: &std::path::Path,
    manifest: &PlaylistCacheManifest,
) -> std::io::Result<()> {
    use std::io::Write;

    // The new manifest reaches the disk before it replaces the old one.
    fastframe_file::write_with(
        &playlist_manifest_path(path),
        fastframe_file::Access::Default,
        |file| {
            let mut writer = std::io::BufWriter::new(file);
            serde_json::to_writer(&mut writer, manifest).map_err(std::io::Error::other)?;
            writer.flush()
        },
    )
}

impl Worker {
    /// Loads cached playlist items. The UI compares the cached snapshot with
    /// the live playlist before using them.
    /// The account whose disk caches to read: the one the app names, or the
    /// verified one.
    pub(super) fn cache_account(&self, named: Option<String>) -> Option<String> {
        named.or_else(|| {
            self.api
                .account()
                .map(|account| account.as_str().to_string())
        })
    }

    pub(super) fn load_playlist_cache(&self, id: String, generation: u64, account: Option<String>) {
        let Some(account_id) = self.cache_account(account) else {
            return;
        };
        let events = self.events.clone();
        let waker = self.waker.clone();
        let path = self.dirs.playlist_cache_file(&account_id, &id);
        tokio::spawn(async move {
            let cache = read_playlist_cache(path)
                .await
                .ok()
                .and_then(|(cached, appendable)| {
                    let total = cached
                        .total
                        .unwrap_or_else(|| cached.items.len().try_into().unwrap_or(u32::MAX));
                    if cached.items.len() > total as usize
                        || cached.next_offset.is_some_and(|offset| offset > total)
                    {
                        return None;
                    }
                    Some(PlaylistCache {
                        snapshot: cached.snapshot,
                        items: cached.items,
                        total,
                        next_offset: cached.next_offset,
                        appendable,
                    })
                });
            let _ = events.send(Event::PlaylistCache {
                account_id,
                id,
                generation,
                cache,
            });
            waker.wake();
        });
    }
}
