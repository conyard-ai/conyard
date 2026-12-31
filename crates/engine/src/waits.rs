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
    /// So many results of its project wait for review that no other task starts.
    Full(usize),
    /// A running, checking or review task holds a shared path: its task number
    /// and the first path of this task that overlaps it.
    Held(i64, String),
    /// Nothing holds its files; it waits for a free worker.
    FreeWorker,
}

/// One reason for each queued task in `tasks`, in the order they appear there.
/// `merged` holds the source keys of merged github issues of the same project, and `most`
/// is how many results of a project may wait for review.
pub fn reasons(
    tasks: &[queue::Task],
    merged: &[String],
    most: usize,
    at: i64,
) -> Vec<(i64, Reason)> {
    tasks
        .iter()
        .filter(|t| t.state == State::Queued)
        .map(|t| (t.id, reason(t, tasks, merged, most, at)))
        .collect()
}

fn reason(
    task: &queue::Task,
    tasks: &[queue::Task],
    merged: &[String],
    most: usize,
    at: i64,
) -> Reason {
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
    let results = queue::results(tasks, &task.project);
    if results >= most {
        return Reason::Full(results);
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
        Reason::Full(1) => {
            Some("waits for a merge, 1 result of this project waits for review".into())
        }
        Reason::Full(n) => Some(format!(
            "waits for a merge, {n} results of this project wait for review"
        )),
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

/// Why no waiting task can start, from the tasks and their reasons alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// A queued task is held by results in review; `n` results wait for review.
    Reviews(usize),
    /// Nothing is queued.
    NoTask,
    /// All queued tasks wait for this kind of thing; `n` of them.
    Waits(Kind, usize),
    /// `n` queued tasks could start, but no worker took them.
    Unknown(usize),
}

/// The kind of wait shared by every queued task when none can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Postponed until this Unix second (the earliest of them).
    Until(i64),
    /// Waiting for an unmerged issue.
    After,
    /// Waiting for files another task changes.
    Held,
}

/// Say why nothing in the queue can start, from the id and state of every task
/// and the `reasons` of its queued tasks, in the order: reviews, no task, known
/// waits, unknown.
pub fn idle(tasks: &[(i64, State)], reasons: &[(i64, Reason)]) -> Idle {
    let review = tasks
        .iter()
        .filter(|(_, state)| *state == State::Review)
        .count();
    if reasons.iter().any(|(_, reason)| {
        matches!(reason, Reason::Full(_))
            || matches!(reason, Reason::Held(holder, _) if tasks.iter().any(|(id, state)| *id == *holder && *state == State::Review))
    }) {
        return Idle::Reviews(review);
    }
    if reasons.is_empty() {
        return Idle::NoTask;
    }

    let mut until = (0usize, i64::MAX);
    let mut after = 0usize;
    let mut held = 0usize;
    let mut free = 0usize;
    for (_, reason) in reasons {
        match reason {
            Reason::Until(at) => {
                until.0 += 1;
                until.1 = until.1.min(*at);
            }
            Reason::After(_) => after += 1,
            // Such a task was told above already, as results that wait for review.
            Reason::Full(_) => {}
            Reason::Held(_, _) => held += 1,
            Reason::FreeWorker => free += 1,
        }
    }
    if free == 0 {
        let mut best = (0usize, Kind::After);
        for (n, kind) in [
            (until.0, Kind::Until(until.1)),
            (after, Kind::After),
            (held, Kind::Held),
        ] {
            if n > best.0 {
                best = (n, kind);
            }
        }
        return Idle::Waits(best.1, best.0);
    }
    Idle::Unknown(free)
}

/// One plain line why no waiting task can start, singular when there is one.
pub fn idle_words(idle: &Idle) -> String {
    match idle {
        Idle::Reviews(1) => "1 result waits for your review".into(),
        Idle::Reviews(n) => format!("{n} results wait for your review"),
        Idle::NoTask => "No task is ready to start".into(),
        Idle::Waits(Kind::Until(_), 1) => "1 task waits for a limit".into(),
        Idle::Waits(Kind::Until(_), n) => format!("{n} tasks wait for a limit"),
        Idle::Waits(Kind::After, 1) => "1 task waits for an earlier issue".into(),
        Idle::Waits(Kind::After, n) => format!("{n} tasks wait for an earlier issue"),
        Idle::Waits(Kind::Held, 1) => "1 task waits for files that another task changes".into(),
        Idle::Waits(Kind::Held, n) => format!("{n} tasks wait for files that another task changes"),
        Idle::Unknown(1) => "1 task could start, but no worker took it".into(),
        Idle::Unknown(n) => format!("{n} tasks could start, but no worker took it"),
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

    /// With the usual limit, for the tests about something else.
    fn reasons(tasks: &[queue::Task], merged: &[String], at: i64) -> Vec<(i64, Reason)> {
        super::reasons(tasks, merged, 5, at)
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

    fn idle_of(tasks: &[queue::Task]) -> Idle {
        let r = reasons(tasks, &[], 100);
        let states = tasks.iter().map(|t| (t.id, t.state)).collect::<Vec<_>>();
        idle(&states, &r)
    }

    #[test]
    fn a_review_holding_a_queued_task_waits_for_your_review() {
        let tasks = [
            queued(1, &["a.rs"]),
            task(2, "/p", State::Review, &["a.rs"]),
            task(3, "/p", State::Review, &["other.rs"]),
        ];
        assert_eq!(idle_of(&tasks), Idle::Reviews(2));
        assert_eq!(
            idle_words(&idle_of(&tasks)),
            "2 results wait for your review"
        );
        assert_eq!(
            idle_words(&Idle::Reviews(1)),
            "1 result waits for your review"
        );
    }

    #[test]
    fn a_full_project_holds_only_its_own_tasks_and_says_so() {
        let result = |id| task(id, "/p", State::Review, &["other.rs"]);
        // A postponed task keeps its own time. The other project has room.
        let mut tasks = vec![
            queued(1, &["a.rs"]),
            until(queued(2, &["b.rs"]), 100),
            task(3, "/q", State::Queued, &["a.rs"]),
            result(4),
        ];
        let free = super::reasons(&tasks, &[], 2, 50);
        assert_eq!(free[0], (1, Reason::FreeWorker));
        tasks.push(result(5));
        let full = super::reasons(&tasks, &[], 2, 50);
        assert_eq!(
            full,
            [
                (1, Reason::Full(2)),
                (2, Reason::Until(100)),
                (3, Reason::FreeWorker)
            ]
        );
        assert_eq!(
            words(&full[0].1).as_deref(),
            Some("waits for a merge, 2 results of this project wait for review")
        );
        let states: Vec<_> = tasks.iter().map(|t| (t.id, t.state)).collect();
        assert_eq!(idle(&states, &full[..1]), Idle::Reviews(2));
    }

    #[test]
    fn no_task_is_ready_to_start() {
        let tasks = [
            task(1, "/p", State::Review, &["a.rs"]),
            task(2, "/p", State::Merged, &["b.rs"]),
        ];
        assert_eq!(idle_of(&tasks), Idle::NoTask);
        assert_eq!(idle_words(&Idle::NoTask), "No task is ready to start");
    }

    #[test]
    fn until_tasks_wait_for_a_limit() {
        let tasks = [
            until(queued(1, &["a.rs"]), 120),
            until(queued(2, &["b.rs"]), 105),
        ];
        assert_eq!(idle_of(&tasks), Idle::Waits(Kind::Until(105), 2));
        assert_eq!(idle_words(&idle_of(&tasks)), "2 tasks wait for a limit");
        assert_eq!(
            idle_words(&Idle::Waits(Kind::Until(105), 1)),
            "1 task waits for a limit"
        );
    }

    #[test]
    fn after_tasks_wait_for_an_earlier_issue() {
        let tasks = [
            after(queued(1, &["a.rs"]), &[10]),
            after(queued(2, &["b.rs"]), &[11]),
        ];
        assert_eq!(idle_of(&tasks), Idle::Waits(Kind::After, 2));
        assert_eq!(
            idle_words(&idle_of(&tasks)),
            "2 tasks wait for an earlier issue"
        );
        assert_eq!(
            idle_words(&Idle::Waits(Kind::After, 1)),
            "1 task waits for an earlier issue"
        );
    }

    #[test]
    fn held_tasks_wait_for_files_another_task_changes() {
        let tasks = [
            queued(1, &["a.rs"]),
            queued(2, &["b.rs"]),
            task(3, "/p", State::Running, &["a.rs"]),
            task(4, "/p", State::Checking, &["b.rs"]),
        ];
        assert_eq!(idle_of(&tasks), Idle::Waits(Kind::Held, 2));
        assert_eq!(
            idle_words(&idle_of(&tasks)),
            "2 tasks wait for files that another task changes"
        );
        assert_eq!(
            idle_words(&Idle::Waits(Kind::Held, 1)),
            "1 task waits for files that another task changes"
        );
    }

    #[test]
    fn a_tie_picks_the_first_kind_in_order() {
        let all = [
            until(queued(1, &["a.rs"]), 120),
            after(queued(2, &["b.rs"]), &[10]),
            queued(3, &["c.rs"]),
            task(4, "/p", State::Running, &["c.rs"]),
        ];
        assert_eq!(idle_of(&all), Idle::Waits(Kind::Until(120), 1));

        let after_and_held = [
            after(queued(1, &["a.rs"]), &[10]),
            after(queued(2, &["b.rs"]), &[11]),
            queued(3, &["c.rs"]),
            queued(4, &["d.rs"]),
            task(5, "/p", State::Running, &["c.rs"]),
            task(6, "/p", State::Checking, &["d.rs"]),
        ];
        assert_eq!(idle_of(&after_and_held), Idle::Waits(Kind::After, 2));
    }

    #[test]
    fn free_workers_are_unknown() {
        let tasks = [
            queued(1, &["a.rs"]),
            queued(2, &["b.rs"]),
            until(queued(3, &["c.rs"]), 120),
        ];
        assert_eq!(idle_of(&tasks), Idle::Unknown(2));
        assert_eq!(
            idle_words(&idle_of(&tasks)),
            "2 tasks could start, but no worker took it"
        );
        assert_eq!(
            idle_words(&Idle::Unknown(1)),
            "1 task could start, but no worker took it"
        );
    }
}
