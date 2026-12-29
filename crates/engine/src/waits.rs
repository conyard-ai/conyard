//! Why each queued task is waiting, from the tasks and merged issues alone.
//! Pure: no database, no clock, no state changes. For the board and the terminal.

use crate::queue::{self, State};
use std::path::Path;

/// The one reason a queued task waits, in the order the rules are checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// Postponed until this Unix second.
    Until(i64),
    /// An issue in `after` with this number is not merged yet.
    After(i64),
    /// A running, checking or review task holds a shared path: its task number
    /// and the first path of this task that overlaps it.
    Held(i64, String),
    /// Nothing holds its files; it waits for a free worker.
    FreeWorker,
}

/// One reason for each queued task in `tasks`, in the order they appear there.
/// `merged` holds the source keys of merged github issues of the same project.
pub fn reasons(tasks: &[queue::Task], merged: &[String], at: i64) -> Vec<(i64, Reason)> {
    tasks
        .iter()
        .filter(|t| t.state == State::Queued)
        .map(|t| (t.id, reason(t, tasks, merged, at)))
        .collect()
}

fn reason(task: &queue::Task, tasks: &[queue::Task], merged: &[String], at: i64) -> Reason {
    if let Some(until) = task.not_before.filter(|&until| until > at) {
        return Reason::Until(until);
    }
    if let Some(&number) = task
        .contract
        .after
        .iter()
        .find(|n| !merged.iter().any(|k| k == &n.to_string()))
    {
        return Reason::After(number);
    }
    if let Some(held) = tasks
        .iter()
        .filter(|other| {
            other.project == task.project
                && matches!(
                    other.state,
                    State::Running | State::Checking | State::Review
                )
        })
        .find_map(|other| {
            shared(&other.contract.paths, &task.contract.paths)
                .map(|file| Reason::Held(other.id, file.to_owned()))
        })
    {
        return held;
    }
    Reason::FreeWorker
}

/// The first path of `b` that overlaps `a` under the queue's own rule.
fn shared<'a>(a: &[String], b: &'a [String]) -> Option<&'a str> {
    b.iter()
        .find(|y| {
            a.iter()
                .any(|x| queue::overlap(std::slice::from_ref(x), std::slice::from_ref(y)))
        })
        .map(String::as_str)
}

/// The one quiet line a queued card shows for its wait, used by the board and
/// the terminal. Only the file name of a held path is shown. A postponed task
/// has its own line with the reason and time, so `Until` has no words here.
pub fn words(reason: &Reason) -> Option<String> {
    match reason {
        Reason::Until(_) => None,
        Reason::After(number) => Some(format!("waits for issue #{number}")),
        Reason::Held(id, path) => {
            let name = Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            Some(format!("waits for #{id} ({name})"))
        }
        Reason::FreeWorker => Some("waits for a free worker".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intake::{Contract, TaskKind};

    fn task(id: i64, project: &str, state: State, paths: &[&str]) -> queue::Task {
        queue::Task {
            id,
            project: project.into(),
            contract: Contract {
                goal: "g".into(),
                done_when: "d".into(),
                paths: paths.iter().map(|p| (*p).into()).collect(),
                not: vec![],
                kind: TaskKind::Code,
                bug: false,
                hard: false,
                can_wait: false,
                break_with: None,
                after: vec![],
            },
            worker: None,
            state,
            reason: None,
            not_before: None,
            priority: 0,
            labels: vec![],
        }
    }

    fn queued(id: i64, paths: &[&str]) -> queue::Task {
        task(id, "/p", State::Queued, paths)
    }

    fn until(mut t: queue::Task, at: i64) -> queue::Task {
        t.not_before = Some(at);
        t
    }

    fn after(mut t: queue::Task, issues: &[i64]) -> queue::Task {
        t.contract.after = issues.to_vec();
        t
    }

    #[test]
    fn a_postponed_task_waits_for_its_time() {
        let tasks = [
            until(queued(1, &["a.rs"]), 120),
            until(queued(2, &["b.rs"]), 100),
        ];
        assert_eq!(
            reasons(&tasks, &[], 100),
            vec![(1, Reason::Until(120)), (2, Reason::FreeWorker)]
        );
    }

    #[test]
    fn an_unmerged_after_issue_holds_the_task() {
        let tasks = [
            after(queued(1, &["a.rs"]), &[10, 11]),
            after(queued(2, &["b.rs"]), &[10]),
        ];
        assert_eq!(
            reasons(&tasks, &["10".into()], 100),
            vec![(1, Reason::After(11)), (2, Reason::FreeWorker)]
        );
    }

    #[test]
    fn a_task_holding_the_same_file_holds_the_queued_one() {
        let tasks = [
            queued(1, &["docs/x.md", "src/a.rs"]),
            task(2, "/p", State::Running, &["src/a.rs"]),
            task(3, "/p", State::Checking, &["docs/"]),
            task(4, "/p", State::Review, &["other.rs"]),
            queued(5, &["other.rs"]),
            queued(6, &["docs/y.md"]),
        ];
        assert_eq!(
            reasons(&tasks, &[], 100),
            vec![
                (1, Reason::Held(2, "src/a.rs".into())),
                (5, Reason::Held(4, "other.rs".into())),
                (6, Reason::Held(3, "docs/y.md".into())),
            ]
        );
    }

    #[test]
    fn nothing_holding_a_task_means_it_waits_for_a_free_worker() {
        let tasks = [
            queued(1, &["src/a.rs"]),
            task(2, "/p", State::Merged, &["src/a.rs"]),
        ];
        assert_eq!(reasons(&tasks, &[], 100), vec![(1, Reason::FreeWorker)]);
    }

    #[test]
    fn the_first_reason_wins() {
        let tasks = [
            after(until(queued(1, &["a.rs"]), 120), &[10]),
            after(queued(2, &["a.rs"]), &[10]),
            queued(3, &["a.rs"]),
            task(9, "/p", State::Running, &["a.rs"]),
            after(until(queued(4, &["b.rs"]), 80), &[10]),
        ];
        assert_eq!(
            reasons(&tasks, &[], 100),
            vec![
                (1, Reason::Until(120)),
                (2, Reason::After(10)),
                (3, Reason::Held(9, "a.rs".into())),
                (4, Reason::After(10)),
            ]
        );
    }

    #[test]
    fn a_star_pattern_overlaps_like_the_queue() {
        let tasks = [
            queued(1, &["src/lib.rs"]),
            task(2, "/p", State::Running, &["src/*.rs"]),
            queued(3, &["docs/readme.md"]),
        ];
        assert_eq!(
            reasons(&tasks, &[], 100),
            vec![
                (1, Reason::Held(2, "src/lib.rs".into())),
                (3, Reason::FreeWorker),
            ]
        );
    }

    #[test]
    fn a_task_of_another_project_does_not_hold_files() {
        let tasks = [
            queued(1, &["src/a.rs"]),
            task(2, "/other", State::Running, &["src/a.rs"]),
            task(3, "/p", State::Proposed, &["src/a.rs"]),
        ];
        assert_eq!(reasons(&tasks, &[], 100), vec![(1, Reason::FreeWorker)]);
    }

    #[test]
    fn every_wait_has_one_line_and_held_paths_keep_only_the_file_name() {
        assert_eq!(
            words(&Reason::Held(70, "crates/web/assets/board.css".into())).as_deref(),
            Some("waits for #70 (board.css)")
        );
        assert_eq!(
            words(&Reason::After(166)).as_deref(),
            Some("waits for issue #166")
        );
        assert_eq!(
            words(&Reason::FreeWorker).as_deref(),
            Some("waits for a free worker")
        );
        assert_eq!(words(&Reason::Until(120)), None);
    }
}
