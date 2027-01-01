//! What each worker spent inside one span of time, read from the recorded
//! event lines (PLAN section 6: missing numbers are unknown, never zero).

pub mod window;
use crate::{queue::Queue, usage};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// In the folder of a review: the name of the worker that read.
pub(crate) const READER: &str = "worker";

/// One worker's recorded spending inside one span of time.
#[derive(Debug, Clone, PartialEq)]
pub struct Used {
    pub worker: String,
    /// How many of its attempts touch the span. A review is no attempt.
    pub attempts: usize,
    /// The requests and tokens of its attempts and reviews inside the span.
    pub usage: usage::Total,
    /// Sum of `part.cost` of the counted `step_finish` lines. `None` when no
    /// counted line reported a cost, so unknown never looks like zero.
    pub cost: Option<f64>,
    /// Attempts with no `events.jsonl` file. They add no tokens to the sums,
    /// so those token sums are lower bounds when this is not zero.
    pub unknown_runs: usize,
}

/// Aggregates the recorded usage of every worker inside `from <= time < to`,
/// sorted by worker name. An attempt whose event file is gone counts as an
/// unknown run; the sums stay the sum of what is known.
pub fn by_worker(conyard_home: &Path, from: i64, to: i64) -> Result<Vec<Used>, String> {
    let queue = Queue::open_read_only(conyard_home)?;
    let touched = queue.attempts_touching(from, to)?;
    let mut used: Vec<Used> = Vec::new();
    for attempt in &touched {
        let dir = conyard_home
            .join("runs")
            .join(attempt.task.to_string())
            .join(attempt.n.to_string());
        let (total, cost, unknown_runs) = read(&dir, from, to);
        merge(&mut used, &attempt.worker, 1, total, cost, unknown_runs);
    }
    for (worker, dir) in reviews(conyard_home, from) {
        let (total, cost, unknown_runs) = read(&dir, from, to);
        if total.requests > 0 {
            merge(&mut used, &worker, 0, total, cost, unknown_runs);
        }
    }
    used.sort_by(|a, b| a.worker.cmp(&b.worker));
    Ok(used)
}

/// The folders of reviews that were written to since `from`, with the worker that read.
/// Older versions did not note the worker, so their reviews are not counted.
fn reviews(conyard_home: &Path, from: i64) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(conyard_home.join("runs")) else {
        return Vec::new();
    };
    let recent = |dir: &Path| {
        let changed = fs::metadata(dir.join("events.jsonl")).and_then(|m| m.modified());
        changed
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .is_some_and(|at| at.as_secs() as i64 >= from)
    };
    entries
        .flatten()
        .filter(|e| (e.file_name().to_str()).is_some_and(|name| name.starts_with("review-")))
        .map(|e| e.path())
        .filter(|dir| recent(dir))
        .filter_map(|dir| Some((fs::read_to_string(dir.join(READER)).ok()?, dir)))
        .collect()
}

/// Who began the last reviews, newest first. A review that failed counts too.
pub(crate) fn last_readers(conyard_home: &Path) -> Vec<String> {
    let entries = fs::read_dir(conyard_home.join("runs"));
    let mut all: Vec<_> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| (e.file_name().to_str()).is_some_and(|name| name.starts_with("review-")))
        .filter_map(|e| {
            let file = e.path().join(READER);
            let at = fs::metadata(&file).and_then(|m| m.modified()).ok()?;
            Some((at, fs::read_to_string(file).ok()?))
        })
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, name)| name).collect()
}

/// Reads one attempt's `events.jsonl`. A missing file counts as one unknown
/// run and adds nothing to the known sums. Broken lines are skipped.
fn read(dir: &Path, from: i64, to: i64) -> (usage::Total, Option<f64>, usize) {
    let Ok(text) = fs::read_to_string(dir.join("events.jsonl")) else {
        return (
            usage::Total {
                requests: 0,
                refused: 0,
                tokens_in: Some(0),
                tokens_out: Some(0),
            },
            None,
            1,
        );
    };
    let mut requests: Vec<usage::Request> = Vec::new();
    let mut cost: Option<f64> = None;
    for line in text.lines() {
        // A line without a millisecond timestamp cannot be placed in the span.
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let in_span = event["timestamp"]
            .as_i64()
            .and_then(|ms| ms.checked_div(1_000))
            .is_some_and(|time| from <= time && time < to);
        if !in_span {
            continue;
        }
        if event["type"].as_str() == Some("step_finish") {
            cost = add_cost(cost, event["part"]["cost"].as_f64());
        }
        if let Some(request) = usage::from_opencode(line) {
            requests.push(request);
        }
    }
    (usage::total(&requests, from, to), cost, 0)
}

/// Adds the spending of one attempt or review to the list of workers. A worker that is not
/// there yet is pushed; the list is sorted by name afterwards.
fn merge(
    used: &mut Vec<Used>,
    worker: &str,
    attempts: usize,
    total: usage::Total,
    cost: Option<f64>,
    unknown_runs: usize,
) {
    match used.iter_mut().find(|entry| entry.worker == worker) {
        Some(entry) => {
            entry.attempts += attempts;
            entry.unknown_runs += unknown_runs;
            entry.usage.requests += total.requests;
            entry.usage.refused += total.refused;
            entry.usage.tokens_in = add_token(entry.usage.tokens_in, total.tokens_in);
            entry.usage.tokens_out = add_token(entry.usage.tokens_out, total.tokens_out);
            entry.cost = add_cost(entry.cost, cost);
        }
        None => used.push(Used {
            worker: worker.to_string(),
            attempts,
            usage: total,
            cost,
            unknown_runs,
        }),
    }
}

/// Adds two token sums; unknown stays unknown, never becomes zero.
fn add_token(sum: Option<u64>, more: Option<u64>) -> Option<u64> {
    match (sum, more) {
        (Some(first), Some(second)) => first.checked_add(second),
        _ => None,
    }
}

/// Adds two costs. An unknown cost adds nothing; the sum stays `None` only
/// when no line reported one.
fn add_cost(sum: Option<f64>, more: Option<f64>) -> Option<f64> {
    match (sum, more) {
        (Some(first), Some(second)) => Some(first + second),
        (Some(first), None) => Some(first),
        (None, Some(second)) => Some(second),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        intake::Contract,
        queue::{New, Owner},
    };
    use std::time::SystemTime;

    fn contract(paths: &str) -> Contract {
        Contract::parse(&format!(
            "goal='g'\ndone_when='d'\nkind='code'\npaths=[{paths}]"
        ))
        .unwrap()
    }

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    fn add(q: &mut Queue, key: &str, paths: &str) -> i64 {
        let new = New {
            project: Path::new("/p"),
            source: "test",
            source_key: key,
            contract: &contract(paths),
            worker: None,
            priority: 1,
        };
        q.add(&new).unwrap().0
    }

    /// Claims a task by number; the attempt's worker is the given name.
    fn claim_task(q: &mut Queue, id: i64, worker: &str) {
        let owner = Owner {
            pid: 1,
            started: "x".into(),
        };
        let name = worker.to_string();
        q.claim(Some(id), &owner, move |_| Ok((name.clone(), "sha".into())))
            .unwrap()
            .unwrap();
    }

    /// Writes the event lines of one attempt into the Conyard home.
    fn write(home: &Path, task: i64, n: i64, lines: &[String]) {
        let dir = home.join("runs").join(task.to_string()).join(n.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("events.jsonl"), lines.join("\n")).unwrap();
    }

    /// A `step_finish` line at `at` seconds, with tokens and an optional cost.
    fn step_finish(at: i64, cost: Option<f64>) -> String {
        let cost = match cost {
            Some(cost) => format!(r#""cost":{cost},"#),
            None => String::new(),
        };
        format!(
            r#"{{"type":"step_finish","timestamp":{},"part":{{{}"tokens":{{"input":10,"output":5,"reasoning":0,"cache":{{"read":0,"write":0}}}}}}}}"#,
            at * 1_000,
            cost
        )
    }

    fn step_without_tokens(at: i64) -> String {
        format!(
            r#"{{"type":"step_finish","timestamp":{},"part":{{"cost":1.0}}}}"#,
            at * 1_000
        )
    }

    fn retry(at: i64) -> String {
        format!(r#"{{"type":"retry","timestamp":{}}}"#, at * 1_000)
    }

    #[test]
    fn two_workers_come_sorted_by_name() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let fix_task = add(&mut q, "a", "'a.rs'");
        let review_task = add(&mut q, "b", "'b.rs'");
        let now = now();
        claim_task(&mut q, fix_task, "fix");
        claim_task(&mut q, review_task, "review");
        write(
            home.path(),
            fix_task,
            1,
            &[
                step_finish(now - 10, Some(1.5)),
                step_finish(now + 10, Some(2.5)),
            ],
        );
        // No line of this attempt has a cost, so its cost stays unknown.
        write(
            home.path(),
            review_task,
            1,
            &[step_finish(now - 10, None), step_finish(now + 10, None)],
        );

        let used = by_worker(home.path(), now - 60, now + 60).unwrap();
        let names: Vec<_> = used.iter().map(|u| u.worker.as_str()).collect();
        assert_eq!(names, ["fix", "review"]);
        let fix = &used[0];
        assert_eq!(fix.attempts, 1);
        assert_eq!(fix.usage.requests, 2);
        assert_eq!(fix.usage.tokens_in, Some(20));
        assert_eq!(fix.usage.tokens_out, Some(10));
        assert_eq!(fix.cost, Some(4.0));
        assert_eq!(used[1].cost, None);
    }

    #[test]
    fn a_span_counts_only_the_lines_inside_it() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let task = add(&mut q, "a", "'a.rs'");
        let now = now();
        claim_task(&mut q, task, "fix");
        write(
            home.path(),
            task,
            1,
            &[
                step_finish(now - 100, Some(9.0)),
                "{oops".to_string(),
                step_finish(now - 1, Some(1.0)),
                retry(now),
                step_finish(now + 1, Some(2.0)),
                step_finish(now + 100, Some(3.0)),
            ],
        );

        let used = by_worker(home.path(), now - 10, now + 10).unwrap();
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].usage.requests, 3, "two steps and one retry");
        assert_eq!(used[0].usage.refused, 1);
        assert_eq!(used[0].usage.tokens_in, Some(20));
        assert_eq!(used[0].usage.tokens_out, Some(10));
        assert_eq!(used[0].cost, Some(3.0));
    }

    #[test]
    fn a_missing_file_is_unknown_not_zero() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let task = add(&mut q, "a", "'a.rs'");
        let now = now();
        claim_task(&mut q, task, "fix");
        // No runs folder is written at all.
        let used = by_worker(home.path(), now - 60, now + 60).unwrap();
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].attempts, 1);
        assert_eq!(used[0].unknown_runs, 1);
        assert_eq!(used[0].usage.requests, 0);
        assert_eq!(used[0].usage.tokens_in, Some(0));
        assert_eq!(used[0].usage.tokens_out, Some(0));
        assert_eq!(used[0].cost, None);
    }

    #[test]
    fn one_unknown_run_keeps_the_sum_of_what_is_known() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let known = add(&mut q, "a", "'a.rs'");
        let missing = add(&mut q, "b", "'b.rs'");
        let now = now();
        claim_task(&mut q, known, "fix");
        claim_task(&mut q, missing, "fix");
        write(home.path(), known, 1, &[step_finish(now - 10, Some(1.5))]);
        // The other attempt has no events.jsonl.

        let used = by_worker(home.path(), now - 60, now + 60).unwrap();
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].attempts, 2);
        assert_eq!(used[0].unknown_runs, 1);
        assert_eq!(used[0].usage.requests, 1);
        assert_eq!(used[0].usage.tokens_in, Some(10));
        assert_eq!(used[0].usage.tokens_out, Some(5));
        assert_eq!(used[0].cost, Some(1.5));
    }

    #[test]
    fn two_unknown_runs_keep_the_sum_of_what_is_known() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let first = add(&mut q, "a", "'a.rs'");
        let second = add(&mut q, "b", "'b.rs'");
        let m1 = add(&mut q, "c", "'c.rs'");
        let m2 = add(&mut q, "d", "'d.rs'");
        let now = now();
        for task in [first, second, m1, m2] {
            claim_task(&mut q, task, "fix");
        }
        write(home.path(), first, 1, &[step_finish(now - 10, Some(1.0))]);
        write(home.path(), second, 1, &[step_finish(now - 5, Some(2.0))]);
        // Two attempts have no events.jsonl.

        let used = by_worker(home.path(), now - 60, now + 60).unwrap();
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].attempts, 4);
        assert_eq!(used[0].unknown_runs, 2);
        assert_eq!(used[0].usage.requests, 2);
        assert_eq!(used[0].usage.tokens_in, Some(20));
        assert_eq!(used[0].usage.tokens_out, Some(10));
        assert_eq!(used[0].cost, Some(3.0));
    }

    #[test]
    fn no_unknown_runs_and_a_step_without_tokens_still_reads_unknown() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let task = add(&mut q, "a", "'a.rs'");
        let now = now();
        claim_task(&mut q, task, "fix");
        write(
            home.path(),
            task,
            1,
            &[
                step_finish(now - 10, Some(1.0)),
                step_without_tokens(now - 5),
            ],
        );

        let used = by_worker(home.path(), now - 60, now + 60).unwrap();
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].attempts, 1);
        assert_eq!(used[0].unknown_runs, 0);
        assert_eq!(used[0].usage.requests, 2);
        assert_eq!(used[0].usage.tokens_in, None);
        assert_eq!(used[0].usage.tokens_out, None);
        assert_eq!(used[0].cost, Some(2.0));
    }

    #[test]
    fn no_attempts_gives_no_workers() {
        let home = tempfile::tempdir().unwrap();
        Queue::open(home.path()).unwrap();
        let now = now();
        assert!(
            by_worker(home.path(), now - 60, now + 60)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn the_last_readers_come_newest_first() {
        let home = tempfile::tempdir().unwrap();
        assert!(last_readers(home.path()).is_empty());
        for (run, by, age) in [
            ("review-1-a", "old", 30),
            ("review-2-b", "new", 10),
            ("review-3-c", "middle", 20),
            ("7", "a task", 1),
        ] {
            let dir = home.path().join("runs").join(run);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(READER), by).unwrap();
            let file = fs::File::options().write(true).open(dir.join(READER));
            let at = SystemTime::now() - std::time::Duration::from_secs(age);
            file.unwrap().set_modified(at).unwrap();
        }
        // An older version did not note who read.
        fs::create_dir_all(home.path().join("runs/review-4-d")).unwrap();
        assert_eq!(last_readers(home.path()), ["new", "middle", "old"]);
    }
}
