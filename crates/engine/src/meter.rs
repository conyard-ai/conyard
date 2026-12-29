//! What each worker spent inside one span of time, read from the recorded
//! event lines (PLAN section 6: missing numbers are unknown, never zero).

use crate::{queue::Queue, usage};
use serde_json::Value;
use std::{fs, path::Path};

/// One worker's recorded spending inside one span of time.
#[derive(Debug, Clone, PartialEq)]
pub struct Used {
    pub worker: String,
    /// How many of its attempts touch the span.
    pub attempts: usize,
    /// The requests and tokens of those attempts inside the span.
    pub usage: usage::Total,
    /// Sum of `part.cost` of the counted `step_finish` lines. `None` when no
    /// counted line reported a cost, so unknown never looks like zero.
    pub cost: Option<f64>,
}

/// Aggregates the recorded usage of every worker inside `from <= time < to`,
/// sorted by worker name. An attempt whose event file is gone counts with
/// unknown tokens and unknown cost, never zero.
pub fn by_worker(conyard_home: &Path, from: i64, to: i64) -> Result<Vec<Used>, String> {
    let queue = Queue::open_read_only(conyard_home)?;
    let touched = queue.attempts_touching(from, to)?;
    let mut used: Vec<Used> = Vec::new();
    for attempt in &touched {
        let dir = conyard_home
            .join("runs")
            .join(attempt.task.to_string())
            .join(attempt.n.to_string());
        let (total, cost) = read(&dir, from, to);
        merge(&mut used, &attempt.worker, total, cost);
    }
    used.sort_by(|a, b| a.worker.cmp(&b.worker));
    Ok(used)
}

/// Reads one attempt's `events.jsonl`. A missing file yields unknown tokens
/// and unknown cost, never zero. Broken lines are skipped.
fn read(dir: &Path, from: i64, to: i64) -> (usage::Total, Option<f64>) {
    let Ok(text) = fs::read_to_string(dir.join("events.jsonl")) else {
        return (
            usage::Total {
                requests: 0,
                refused: 0,
                tokens_in: None,
                tokens_out: None,
            },
            None,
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
    (usage::total(&requests, from, to), cost)
}

/// Adds one attempt's spending to the list of workers. A worker that is not
/// there yet is pushed; the list is sorted by name afterwards.
fn merge(used: &mut Vec<Used>, worker: &str, total: usage::Total, cost: Option<f64>) {
    match used.iter_mut().find(|entry| entry.worker == worker) {
        Some(entry) => {
            entry.attempts += 1;
            entry.usage.requests += total.requests;
            entry.usage.refused += total.refused;
            entry.usage.tokens_in = add_token(entry.usage.tokens_in, total.tokens_in);
            entry.usage.tokens_out = add_token(entry.usage.tokens_out, total.tokens_out);
            entry.cost = add_cost(entry.cost, cost);
        }
        None => used.push(Used {
            worker: worker.to_string(),
            attempts: 1,
            usage: total,
            cost,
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
    use std::time::{SystemTime, UNIX_EPOCH};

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
        assert_eq!(used[0].usage.requests, 0);
        assert_eq!(used[0].usage.tokens_in, None);
        assert_eq!(used[0].usage.tokens_out, None);
        assert_eq!(used[0].cost, None);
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
}
