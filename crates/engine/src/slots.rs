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
    /// Waits for a free place and holds it until the file is dropped.
    pub fn take(&self) -> Result<File, String> {
        let failed = |e: std::io::Error| format!("cannot wait for a place to run the checks: {e}");
        fs::create_dir_all(&self.dir).map_err(failed)?;
        let mut told = false;
        loop {
            for n in 1..=self.places.max(1) {
                let place = File::create(self.dir.join(format!("check-{n}"))).map_err(failed)?;
                match place.try_lock() {
                    Ok(()) => return Ok(place),
                    Err(fs::TryLockError::WouldBlock) => {}
                    Err(fs::TryLockError::Error(e)) => return Err(failed(e)),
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
        assert_eq!(two.waited.load(Ordering::Relaxed), 0);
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
        assert!(slots(0, &always).take().is_ok());
    }
}
