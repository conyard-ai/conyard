//! The usage page, made at most once a minute: it reads the logs of thirty days (#322).

use crate::view;
use conyard_engine::meter;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

/// The page asks for itself again after the same time.
const KEEP: u64 = 60;
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// The newest page with the unix second when it was made.
type Made = Option<(u64, String)>;

#[derive(Clone)]
pub struct Kept {
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    made: Arc<Mutex<Made>>,
}

impl Kept {
    pub fn new(clock: Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        Self {
            clock,
            made: Arc::new(Mutex::new(None)),
        }
    }

    /// Reads files, so never call it on an async thread. Others wait for the same reading.
    pub fn page(&self, home: &Path) -> Result<String, String> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        let now = (self.clock)();
        if let Some((at, html)) = &*made
            && (*at..*at + KEEP).contains(&now)
        {
            return Ok(html.clone());
        }
        let html = read(home, i64::try_from(now).unwrap_or(i64::MAX))?;
        *made = Some((now, html.clone()));
        Ok(html)
    }
}

fn read(home: &Path, now: i64) -> Result<String, String> {
    let used = |from| {
        if home.join("conyard.db").exists() {
            meter::by_worker(home, from, now)
        } else {
            Ok(Vec::new())
        }
    };
    view::usage::page(
        &used(now - HOUR)?,
        &used(now - now.rem_euclid(DAY))?,
        &used(now - 30 * DAY)?,
    )
}
