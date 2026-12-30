//! Counts why tasks stopped in the last 30 days, from recorded `needs_you` events.
//! Fixed wordings come from run.rs, runner.rs, verify.rs, work.rs and refusal.rs;
//! an unknown wording is counted as other, never shown back.

pub mod step_ins;
use crate::{queue::Queue, run::Place};
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

/// Unix seconds in 30 days.
const WINDOW: i64 = 30 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    TooManyLines,
    OutsideTask,
    OutOfTime,
    Silent,
    ChecksFailed,
    LoginOrKey,
    Other,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::TooManyLines => "too many lines",
            Self::OutsideTask => "a file outside the task",
            Self::OutOfTime => "out of time",
            Self::Silent => "model went silent",
            Self::ChecksFailed => "checks failed",
            Self::LoginOrKey => "login or key",
            Self::Other => "other",
        }
    }
}

/// Sorts the first line of a stop into a few kinds. Needles are the fixed wordings
/// written by the code that stops a task, checked in their order of specificity.
pub fn sort(reason: &str) -> Kind {
    let first = reason
        .trim_start()
        .lines()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    const MATCHES: &[(&str, Kind)] = &[
        (
            "the checks already fail before any change",
            Kind::ChecksFailed,
        ),
        ("no test names could be read", Kind::ChecksFailed),
        ("the checks fail", Kind::ChecksFailed),
        ("the tidy command failed", Kind::ChecksFailed),
        ("lines, the limit is", Kind::TooManyLines),
        ("is outside the task's paths", Kind::OutsideTask),
        (
            "is an existing test the task does not name",
            Kind::OutsideTask,
        ),
        ("is protected", Kind::OutsideTask),
        ("links to a place outside the project", Kind::OutsideTask),
        ("the agent reached its time limit", Kind::OutOfTime),
        ("the agent stopped answering", Kind::Silent),
        ("does not answer", Kind::Silent),
        ("times in a row", Kind::Silent),
        ("refused the login", Kind::LoginOrKey),
        ("is not in the key store any more", Kind::LoginOrKey),
        ("wrong key; check the key in settings", Kind::LoginOrKey),
    ];
    MATCHES
        .iter()
        .find(|(needle, _)| first.contains(needle))
        .map_or(Kind::Other, |(_, kind)| *kind)
}

/// Counts `needs_you` events of the last 30 days as `(kind, times, example task)`,
/// most common first.
pub fn count(queue: &Queue, now: i64) -> Result<Vec<(Kind, usize, i64)>, String> {
    let mut stops = Vec::new();
    for task in queue.tasks()? {
        for (at, kind, data) in queue.events(task.id)? {
            if kind == "needs_you" {
                stops.push((at, task.id, data));
            }
        }
    }
    Ok(tally(&stops, now - WINDOW))
}

/// Groups stops at or after `from` by kind, most common first; ties keep `Kind` order.
fn tally(stops: &[(i64, i64, String)], from: i64) -> Vec<(Kind, usize, i64)> {
    let mut found: BTreeMap<Kind, (usize, i64)> = BTreeMap::new();
    for (at, id, why) in stops {
        if *at < from {
            continue;
        }
        let entry = found.entry(sort(why)).or_insert((0, *id));
        entry.0 += 1;
    }
    let mut out: Vec<(Kind, usize, i64)> = found
        .into_iter()
        .map(|(kind, (times, example))| (kind, times, example))
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

/// The lines `conyard list --reasons` prints, or one line saying nothing stopped.
pub fn report() -> Result<Vec<String>, String> {
    lines(&Queue::open(&Place::find()?.conyard_home)?, unix_now())
}

fn lines(queue: &Queue, now: i64) -> Result<Vec<String>, String> {
    let counts = count(queue, now)?;
    if counts.is_empty() {
        return Ok(vec!["Nothing stopped in the last 30 days.".into()]);
    }
    Ok(counts
        .into_iter()
        .map(|(kind, times, example)| {
            format!(
                "{:>4}  {:<22}  example task {}",
                times,
                kind.label(),
                example
            )
        })
        .collect())
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_wordings_sort_into_their_kinds() {
        // Fixed wordings from verify.rs, run.rs, runner.rs, work.rs and refusal.rs.
        let cases = [
            (
                "the change has 420 lines, the limit is 400",
                Kind::TooManyLines,
            ),
            (
                "crates/cli/src/main.rs is outside the task's paths",
                Kind::OutsideTask,
            ),
            (".conyard/project.toml is protected", Kind::OutsideTask),
            (
                "the checks already fail before any change, so nothing was started.\n1 test failed",
                Kind::ChecksFailed,
            ),
            ("the checks fail\nfirst run failed", Kind::ChecksFailed),
            ("the agent reached its time limit", Kind::OutOfTime),
            ("the agent stopped answering", Kind::Silent),
            (
                "the agent stopped answering; tried 3 times in a row, so check the connection and retry",
                Kind::Silent,
            ),
            ("local does not answer. Is it running?", Kind::Silent),
            (
                "local runs, but refused the login. Check the key of this provider in your opencode.json",
                Kind::LoginOrKey,
            ),
            (
                "the key local is not in the key store any more. Add it again",
                Kind::LoginOrKey,
            ),
            ("the agent changed nothing", Kind::Other),
        ];
        for (why, kind) in cases {
            assert_eq!(sort(why), kind, "{why}");
        }
        assert_eq!(sort(""), Kind::Other);
    }

    #[test]
    fn an_old_event_an_unknown_text_and_an_empty_queue() {
        let now = 1_000_000;
        let stops = vec![
            (
                now - WINDOW - 1,
                1,
                "the agent reached its time limit".into(),
            ),
            (now - 10, 2, "a wording from a future version".into()),
            (now - 9, 3, "the agent stopped answering".into()),
            (now - 8, 4, "the agent stopped answering".into()),
            (
                now - 7,
                5,
                "the change has 420 lines, the limit is 400".into(),
            ),
        ];
        assert_eq!(
            tally(&stops, now - WINDOW),
            vec![
                (Kind::Silent, 2, 3),
                (Kind::TooManyLines, 1, 5),
                (Kind::Other, 1, 2),
            ],
            "the old event is left out"
        );
        assert!(tally(&[], now - WINDOW).is_empty(), "an empty queue");
    }
}
