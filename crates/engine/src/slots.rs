//! A few places for heavy work on this computer, shared by every Conyard program on it.
//! A place is a locked file, so the system frees it when its program ends, however it ends.

use std::{
    fs::{self, File},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const LOOK_AGAIN: Duration = Duration::from_millis(200);

pub struct Slots<'a> {
    /// Where the lock files are.
    pub dir: PathBuf,
    pub places: usize,
    pub told_to_stop: &'a (dyn Fn() -> bool + Sync),
    /// Milliseconds spent waiting so far, so that they do not count as time of the agent.
    pub waited: Arc<AtomicU64>,
}

impl Slots<'_> {
    /// Waits for a free place and holds it until the file is dropped. Only the one whose turn
    /// it is looks for a place. So a task with several checks in a row cannot take its own
    /// place back before somebody who waits already.
    pub fn take(&self) -> Result<File, String> {
        fs::create_dir_all(&self.dir).map_err(failed)?;
        let mut told = false;
        let mut turn = None;
        loop {
            if turn.is_none() {
                turn = self.lock("next")?;
            }
            if turn.is_some() {
                for n in 1..=self.places.max(1) {
                    if let Some(place) = self.lock(&format!("check-{n}"))? {
                        return Ok(place);
                    }
                }
            }
            if (self.told_to_stop)() {
                return Err("it was stopped".into());
            }
            if !told {
                println!("The checks wait until others on this computer are done.");
                told = true;
            }
            let start = Instant::now();
            thread::sleep(LOOK_AGAIN);
            let ms = start.elapsed().as_millis() as u64;
            self.waited.fetch_add(ms, Ordering::Relaxed);
        }
    }

    fn lock(&self, name: &str) -> Result<Option<File>, String> {
        let file = File::create(self.dir.join(name)).map_err(failed)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(failed(e)),
        }
    }
}

fn failed(e: std::io::Error) -> String {
    format!("cannot wait for a place to run the checks: {e}")
}

#[cfg(test)]
mod needs_lock {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn only_so_many_hold_a_place_and_waiting_is_counted() {
        let home = tempfile::tempdir().unwrap();
        let slots = |places, told_to_stop| Slots {
            dir: home.path().join("slots"),
            places,
            told_to_stop,
            waited: Arc::default(),
        };
        let (never, always) = (|| false, || true);
        let two = slots(2, &never);
        let (first, _second) = (two.take().unwrap(), two.take().unwrap());
        // Not always nothing: a program that another test starts at this moment holds a copy of
        // the open lock file until it has begun, so a place can look taken for an instant.
        let few = LOOK_AGAIN.as_millis() as u64 * 10;
        assert!(two.waited.load(Ordering::Relaxed) < few);
        // Another program has its own `Slots` and meets the same files.
        assert!(slots(2, &always).take().is_err(), "a third got a place");
        let got = AtomicBool::new(false);
        thread::scope(|s| {
            s.spawn(|| {
                let _third = two.take().unwrap();
                got.store(true, Ordering::Relaxed);
            });
            thread::sleep(LOOK_AGAIN * 2);
            assert!(!got.load(Ordering::Relaxed));
            drop(first);
        });
        assert!(got.load(Ordering::Relaxed));
        assert!(two.waited.load(Ordering::Relaxed) >= LOOK_AGAIN.as_millis() as u64);
        // None at all would stop everything for good, so it means one.
        assert!(slots(0, &never).take().is_ok());
    }

    #[test]
    fn who_waits_already_comes_before_who_just_had_the_place() {
        let home = tempfile::tempdir().unwrap();
        let never = || false;
        let slots = || Slots {
            dir: home.path().join("slots"),
            places: 1,
            told_to_stop: &never,
            waited: Arc::default(),
        };
        let first = slots().take().unwrap();
        let order = std::sync::Mutex::new(Vec::new());
        thread::scope(|s| {
            s.spawn(|| {
                let _place = slots().take().unwrap();
                order.lock().unwrap().push("waiting");
            });
            thread::sleep(LOOK_AGAIN * 2);
            drop(first);
            let _again = slots().take().unwrap();
            order.lock().unwrap().push("again");
        });
        assert_eq!(*order.lock().unwrap(), ["waiting", "again"]);
    }
}
