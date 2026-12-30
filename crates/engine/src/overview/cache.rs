//! Remembers values made from files while their length and modification time stay the same.

use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
    time::SystemTime,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

struct Entry<T> {
    stamp: Stamp,
    value: Option<T>,
}

/// One cache per kind of value. The lock is only held to check or store an entry,
/// never while a file is read or `make` runs.
pub(super) struct FileCache<T> {
    entries: Mutex<HashMap<PathBuf, Entry<T>>>,
}

pub(super) static RESULTS: LazyLock<FileCache<Value>> = LazyLock::new(FileCache::new);
pub(super) static PASSED_CHECKS: LazyLock<FileCache<usize>> = LazyLock::new(FileCache::new);
pub(super) static STEP_LINES: LazyLock<FileCache<Vec<String>>> = LazyLock::new(FileCache::new);

impl<T: Clone> FileCache<T> {
    pub(super) fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Value made from `path` by `make`, or `None` if the file is missing or cannot be parsed.
    /// `make` runs only when the file is new, or its length or time of last change differs.
    /// A missing file drops its entry. A poisoned lock is recovered, not fatal.
    pub(super) fn get(&self, path: &Path, make: impl FnOnce(&Path) -> Option<T>) -> Option<T> {
        let Ok(meta) = fs::metadata(path) else {
            self.lock().remove(path);
            return None;
        };
        if !meta.is_file() {
            self.lock().remove(path);
            return None;
        }
        let stamp = Stamp {
            len: meta.len(),
            modified: meta.modified().ok(),
        };
        match self.lock().get(path) {
            Some(entry) if entry.stamp == stamp => return entry.value.clone(),
            _ => {}
        }
        // The lock is released before the file is read or `make` runs.
        let value = make(path);
        let mut entries = self.lock();
        // Do not store a value for a stamp the file has already moved past.
        if fs::metadata(path).ok().map(|m| Stamp {
            len: m.len(),
            modified: m.modified().ok(),
        }) == Some(stamp)
        {
            entries.insert(
                path.to_path_buf(),
                Entry {
                    stamp,
                    value: value.clone(),
                },
            );
        }
        value
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, Entry<T>>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    static TEST_CACHE: LazyLock<FileCache<String>> = LazyLock::new(FileCache::new);
    static POISONED: LazyLock<FileCache<String>> = LazyLock::new(FileCache::new);

    fn set_time(path: &Path, secs: u64) {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn reads_the_same_file_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "one").unwrap();
        // A cache of its own: other tests may hold the lock of the shared one.
        let cache = FileCache::new();
        let calls = AtomicUsize::new(0);
        let get = || {
            cache.get(&path, |p| {
                assert!(cache.entries.try_lock().is_ok());
                calls.fetch_add(1, Ordering::Relaxed);
                fs::read_to_string(p).ok()
            })
        };
        assert_eq!(get().as_deref(), Some("one"));
        assert_eq!(get().as_deref(), Some("one"));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn reads_a_longer_file_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "one").unwrap();
        set_time(&path, 1000);
        let calls = AtomicUsize::new(0);
        let get = || {
            TEST_CACHE.get(&path, |p| {
                calls.fetch_add(1, Ordering::Relaxed);
                fs::read_to_string(p).ok()
            })
        };
        assert_eq!(get().as_deref(), Some("one"));
        fs::write(&path, "one longer").unwrap();
        set_time(&path, 1000);
        assert_eq!(get().as_deref(), Some("one longer"));
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn reads_a_file_of_the_same_length_with_another_time_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "one").unwrap();
        set_time(&path, 1000);
        let calls = AtomicUsize::new(0);
        let get = || {
            TEST_CACHE.get(&path, |p| {
                calls.fetch_add(1, Ordering::Relaxed);
                fs::read_to_string(p).ok()
            })
        };
        assert_eq!(get().as_deref(), Some("one"));
        fs::write(&path, "two").unwrap();
        set_time(&path, 2000);
        assert_eq!(get().as_deref(), Some("two"));
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_removed_file_gives_none_and_drops_its_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "one").unwrap();
        set_time(&path, 1000);
        let calls = AtomicUsize::new(0);
        let get = || {
            TEST_CACHE.get(&path, |p| {
                calls.fetch_add(1, Ordering::Relaxed);
                fs::read_to_string(p).ok()
            })
        };
        assert_eq!(get().as_deref(), Some("one"));
        fs::remove_file(&path).unwrap();
        assert_eq!(get(), None);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        fs::write(&path, "one").unwrap();
        set_time(&path, 1000);
        assert_eq!(get().as_deref(), Some("one"));
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_poisoned_lock_does_not_stop_the_board() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "one").unwrap();
        let _ = std::panic::catch_unwind(|| {
            let _guard = POISONED.entries.lock().unwrap();
            panic!("poison");
        });
        let calls = AtomicUsize::new(0);
        let value = POISONED.get(&path, |p| {
            calls.fetch_add(1, Ordering::Relaxed);
            fs::read_to_string(p).ok()
        });
        assert_eq!(value.as_deref(), Some("one"));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }
}
