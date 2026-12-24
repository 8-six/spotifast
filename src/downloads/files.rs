//! The download folder on disk.
//!
//! A file is Spotify's audio exactly as it arrived, still encrypted. Finished
//! files are kept under `audio/` in librespot's own two-level layout and hard
//! linked into the audio cache, so librespot plays them from disk as it plays
//! anything it cached. The cache never evicts or clears a name that exists
//! here ([`crate::storage`]).
//!
//! Every function blocks on the disk; none may run on the UI thread.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Left free on the disk after any download.
pub const SPACE_RESERVE: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Files {
    root: PathBuf,
    cache: PathBuf,
}

/// An audio file id as the two names librespot stores it under.
fn split(id: &str) -> io::Result<(&str, &str)> {
    if id.len() == 40 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(id.split_at(2))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not an audio file id",
        ))
    }
}

fn size_of(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()
        .filter(fs::Metadata::is_file)
        .map(|metadata| metadata.len())
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// Without a stable file index, equal size and time of change stand for the
/// same file: a hard link shares both.
#[cfg(not(unix))]
fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.len() == b.len() && a.modified().ok() == b.modified().ok(),
        _ => false,
    }
}

/// Gives `from` a second name, or a copy of its own where the two folders are
/// on different disks. `to` appears whole or not at all.
fn link_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    let parent = to
        .parent()
        .ok_or_else(|| io::Error::other("no parent folder"))?;
    fs::create_dir_all(parent)?;
    let staged = to.with_extension("new");
    remove_if_there(&staged)?;
    if fs::hard_link(from, &staged).is_err() {
        fs::copy(from, &staged)?;
    }
    fs::rename(&staged, to).inspect_err(|_| {
        let _ = fs::remove_file(&staged);
    })
}

impl Files {
    pub fn new(root: PathBuf, cache: PathBuf) -> Self {
        Self { root, cache }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The audio cache the player reads.
    pub fn cache_dir(&self) -> PathBuf {
        self.cache.clone()
    }

    /// Where the finished files are.
    pub fn audio_dir(&self) -> PathBuf {
        self.root.join("audio")
    }

    fn path(&self, id: &str) -> io::Result<PathBuf> {
        let (bucket, name) = split(id)?;
        Ok(self.audio_dir().join(bucket).join(name))
    }

    fn cache_path(&self, id: &str) -> io::Result<PathBuf> {
        let (bucket, name) = split(id)?;
        Ok(self.cache.join(bucket).join(name))
    }

    fn part_path(&self, id: &str) -> io::Result<PathBuf> {
        split(id)?;
        Ok(self.root.join("partial").join(format!("{id}.part")))
    }

    /// Whether the finished file is there at the size Spotify gave.
    pub fn has(&self, id: &str, size: u64) -> bool {
        self.path(id)
            .is_ok_and(|path| size_of(&path) == Some(size) && size > 0)
    }

    /// Bytes of an unfinished file already on disk.
    pub fn received(&self, id: &str) -> u64 {
        self.part_path(id)
            .ok()
            .and_then(|path| size_of(&path))
            .unwrap_or(0)
    }

    /// Adds `bytes` at the end of the unfinished file, on the disk before
    /// returning, so a crash resumes after them and not after a hole.
    pub fn append(&self, id: &str, bytes: &[u8]) -> io::Result<u64> {
        let path = self.part_path(id)?;
        fs::create_dir_all(path.parent().unwrap_or(&self.root))?;
        let mut file = File::options().append(true).create(true).open(&path)?;
        let before = file.metadata()?.len();
        let written = file.write_all(bytes).and_then(|()| file.sync_data());
        if let Err(error) = written {
            // A full disk can leave half a chunk behind.
            let _ = file.set_len(before);
            return Err(error);
        }
        Ok(before + bytes.len() as u64)
    }

    pub fn discard_part(&self, id: &str) -> io::Result<()> {
        remove_if_there(&self.part_path(id)?)
    }

    /// Makes a complete unfinished file the download. A file of the wrong
    /// size is discarded, to be fetched again.
    pub fn finish(&self, id: &str, size: u64) -> io::Result<()> {
        let part = self.part_path(id)?;
        if size_of(&part) != Some(size) {
            self.discard_part(id)?;
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the downloaded file has the wrong size",
            ));
        }
        let path = self.path(id)?;
        fs::create_dir_all(path.parent().unwrap_or(&self.root))?;
        fs::rename(part, path)?;
        self.publish(id)
    }

    /// Takes a song the cache already holds, whole, without fetching it.
    pub fn adopt_cached(&self, id: &str, size: u64) -> io::Result<bool> {
        let cached = self.cache_path(id)?;
        if size == 0 || size_of(&cached) != Some(size) {
            return Ok(false);
        }
        link_or_copy(&cached, &self.path(id)?)?;
        self.discard_part(id)?;
        Ok(true)
    }

    /// Puts the download where the player looks for it. A whole file the
    /// player wrote there itself means it could not read this one and fetched
    /// it again, so that copy is taken instead.
    pub fn publish(&self, id: &str) -> io::Result<()> {
        let path = self.path(id)?;
        let cached = self.cache_path(id)?;
        let Some(size) = size_of(&path) else {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        };
        match size_of(&cached) {
            Some(found) if found == size && same_file(&path, &cached) => Ok(()),
            Some(found) if found == size => link_or_copy(&cached, &path),
            _ => link_or_copy(&path, &cached),
        }
    }

    /// Deletes everything kept of one file.
    pub fn remove(&self, id: &str) -> io::Result<()> {
        remove_if_there(&self.cache_path(id)?)?;
        remove_if_there(&self.path(id)?)?;
        self.discard_part(id)
    }

    /// Removes files no download names: what a crash between removing an item
    /// and removing its file leaves behind.
    pub fn sweep(&self, keep: impl Fn(&str) -> bool) {
        let mut ids = Vec::new();
        for bucket in fs::read_dir(self.audio_dir())
            .into_iter()
            .flatten()
            .flatten()
        {
            for file in fs::read_dir(bucket.path()).into_iter().flatten().flatten() {
                ids.push(format!(
                    "{}{}",
                    bucket.file_name().to_string_lossy(),
                    file.file_name().to_string_lossy()
                ));
            }
        }
        for part in fs::read_dir(self.root.join("partial"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Some(id) = part.file_name().to_string_lossy().strip_suffix(".part") {
                ids.push(id.to_owned());
            }
        }
        for id in ids {
            if !keep(&id)
                && let Err(error) = self.remove(&id)
            {
                log::warn!("could not remove an unused download {id}: {error}");
            }
        }
    }

    /// Bytes free for a new download on the disk that holds them.
    pub fn free_space(&self) -> io::Result<u64> {
        fs::create_dir_all(&self.root)?;
        free_space(&self.root)
    }
}

#[cfg(unix)]
fn free_space(path: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` ends in a nul and `stats` has room for the answer.
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `statvfs` succeeded, so it filled `stats`.
    let stats = unsafe { stats.assume_init() };
    #[allow(clippy::unnecessary_cast)] // The fields are 32-bit on some targets.
    Ok((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(windows)]
fn free_space(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0_u64;
    // SAFETY: `path` ends in a nul and `free` outlives the call.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(free)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct TestDir(pub PathBuf);

    impl TestDir {
        pub(crate) fn new(name: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("spotifast-{name}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const ID: &str = "00112233445566778899aabbccddeeff00112233";

    fn files(dir: &TestDir) -> Files {
        Files::new(dir.0.join("downloads"), dir.0.join("cache"))
    }

    #[test]
    fn a_download_is_published_to_the_cache_and_survives_its_removal_there() {
        let dir = TestDir::new("publish");
        let files = files(&dir);
        files.append(ID, &[1; 4]).unwrap();
        assert_eq!(files.received(ID), 4);
        files.append(ID, &[2; 4]).unwrap();
        files.finish(ID, 8).unwrap();
        assert!(files.has(ID, 8));
        assert_eq!(files.received(ID), 0);
        let cached = files.cache_path(ID).unwrap();
        assert_eq!(fs::read(&cached).unwrap(), [1, 1, 1, 1, 2, 2, 2, 2]);
        fs::remove_file(&cached).unwrap();
        assert!(files.has(ID, 8));
        files.publish(ID).unwrap();
        assert!(cached.exists());
        files.remove(ID).unwrap();
        assert!(!cached.exists() && !files.has(ID, 8));
    }

    #[test]
    fn a_cached_song_is_taken_only_when_whole() {
        let dir = TestDir::new("adopt");
        let files = files(&dir);
        let cached = files.cache_path(ID).unwrap();
        fs::create_dir_all(cached.parent().unwrap()).unwrap();
        fs::write(&cached, [3; 5]).unwrap();
        assert!(!files.adopt_cached(ID, 9).unwrap(), "cut short");
        assert!(files.adopt_cached(ID, 5).unwrap());
        assert!(files.has(ID, 5));
    }

    #[test]
    fn a_wrong_size_is_discarded() {
        let dir = TestDir::new("size");
        let files = files(&dir);
        files.append(ID, &[1; 4]).unwrap();
        assert!(files.finish(ID, 8).is_err());
        assert_eq!(files.received(ID), 0);
    }

    #[test]
    fn the_copy_the_player_fetched_again_replaces_a_bad_download() {
        let dir = TestDir::new("repair");
        let files = files(&dir);
        files.append(ID, &[1; 4]).unwrap();
        files.finish(ID, 4).unwrap();
        let cached = files.cache_path(ID).unwrap();
        // librespot removes what it cannot decode and writes a new file.
        fs::remove_file(&cached).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&cached, [9; 4]).unwrap();
        files.publish(ID).unwrap();
        assert_eq!(fs::read(files.path(ID).unwrap()).unwrap(), [9; 4]);
    }

    #[test]
    fn a_cut_short_cache_file_is_written_over() {
        let dir = TestDir::new("short");
        let files = files(&dir);
        files.append(ID, &[1; 4]).unwrap();
        files.finish(ID, 4).unwrap();
        let cached = files.cache_path(ID).unwrap();
        fs::remove_file(&cached).unwrap();
        fs::write(&cached, [1; 2]).unwrap();
        files.publish(ID).unwrap();
        assert_eq!(fs::read(cached).unwrap(), [1; 4]);
    }

    #[test]
    fn sweeping_removes_only_what_nothing_names_and_bad_ids_are_refused() {
        let dir = TestDir::new("sweep");
        let files = files(&dir);
        let other = "ff112233445566778899aabbccddeeff00112233";
        files.append(ID, &[1; 4]).unwrap();
        files.finish(ID, 4).unwrap();
        files.append(other, &[1; 4]).unwrap();
        files.sweep(|id| id == ID);
        assert!(files.has(ID, 4));
        assert_eq!(files.received(other), 0);
        assert!(files.append("../../etc/passwd", &[1]).is_err());
        assert!(files.free_space().unwrap() > 0);
    }
}
