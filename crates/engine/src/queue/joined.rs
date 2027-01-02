//! Storing a proven change that was joined with newer code, and why it is held back.

use super::{Queue, State, event, state, text};
use rusqlite::{OptionalExtension, Transaction, params};

impl Queue {
    /// Stores a proven change that was joined with `base`. Replaces the base and the patch of
    /// the newest attempt that has a patch, clears the reason, and writes the `rejoined` event.
    /// The task must be in review and have no publication.
    pub fn rejoined(&mut self, id: i64, base: &str, patch: &str) -> Result<(), String> {
        let tx = self.write()?;
        ready(&tx, id)?;
        let attempt: Option<i64> = tx
            .query_row(
                "SELECT id FROM attempts WHERE task_id = ?1 AND patch_path IS NOT NULL
                 ORDER BY n DESC LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(text)?;
        let Some(attempt) = attempt else {
            return Err(format!("task {id} has no attempt with a patch"));
        };
        tx.execute(
            "UPDATE attempts SET base_sha = ?1, patch_path = ?2 WHERE id = ?3",
            params![base, patch, attempt],
        )
        .map_err(text)?;
        tx.execute("UPDATE tasks SET reason = NULL WHERE id = ?1", [id])
            .map_err(text)?;
        event(&tx, id, Some(attempt), "rejoined", base)?;
        tx.commit().map_err(text)
    }

    /// Holds a proven change back because it does not fit `newest`, and records `why`.
    /// The task must be in review and have no publication.
    pub fn held_back(&mut self, id: i64, newest: &str, why: &str) -> Result<(), String> {
        let tx = self.write()?;
        ready(&tx, id)?;
        tx.execute(
            "UPDATE tasks SET reason = ?1 WHERE id = ?2",
            params![why, id],
        )
        .map_err(text)?;
        event(&tx, id, None, "held_back", &format!("{newest}\n{why}"))?;
        tx.commit().map_err(text)
    }

    /// Why this task is held back for exactly `newest`, from the newest event that says how its
    /// proven change stands: `held_back`, `rejoined`, `review` or `added`.
    pub fn held_at(&self, id: i64, newest: &str) -> Result<Option<String>, String> {
        let row: Option<(String, String)> = self
            .db
            .query_row(
                "SELECT kind, data FROM events
                 WHERE task_id = ?1 AND kind IN ('held_back', 'rejoined', 'review', 'added')
                 ORDER BY id DESC LIMIT 1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(text)?;
        Ok(match row {
            Some((kind, data)) if kind == "held_back" => data
                .split_once('\n')
                .filter(|(commit, _)| *commit == newest)
                .map(|(_, why)| why.to_string()),
            _ => None,
        })
    }
}

/// A proven change may only be joined or held back while it is in review and has no pull request.
fn ready(tx: &Transaction, id: i64) -> Result<(), String> {
    if state(tx, id)? != State::Review {
        return Err(format!("task {id} is not in review"));
    }
    let published: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM publications WHERE task_id = ?1)",
            [id],
            |r| r.get(0),
        )
        .map_err(text)?;
    if published {
        return Err(format!("task {id} has a publication"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        super::{NAMES as STATE_NAMES, New, State},
        *,
    };
    use crate::intake::Contract;
    use std::path::Path;

    fn open() -> (tempfile::TempDir, Queue) {
        let home = tempfile::tempdir().unwrap();
        let queue = Queue::open(home.path()).unwrap();
        (home, queue)
    }

    fn add(q: &mut Queue, key: &str) -> i64 {
        let contract =
            Contract::parse("goal='g'\ndone_when='d'\nkind='code'\npaths=['a']").unwrap();
        let new = New {
            project: Path::new("/p"),
            source: "test",
            source_key: key,
            contract: &contract,
            worker: None,
            priority: 0,
        };
        q.add(&new).unwrap().0
    }

    fn to_review(q: &Queue, id: i64) {
        q.db.execute("UPDATE tasks SET state = 'review' WHERE id = ?1", [id])
            .unwrap();
    }

    fn attempt(q: &Queue, task: i64, n: i64, base: &str, patch: Option<&str>) {
        q.db.execute(
            "INSERT INTO attempts (task_id, n, worker, base_sha, state, lease_token,
                     lease_until, owner_pid, owner_started, patch_path, started_at, ended_at)
                 VALUES (?1, ?2, 'w', ?3, 'ended', 't', 0, 1, 'x', ?4, 0, 0)",
            params![task, n, base, patch],
        )
        .unwrap();
    }

    fn event(q: &Queue, task: i64, kind: &str, data: &str) {
        q.db.execute(
            "INSERT INTO events (task_id, at, kind, data) VALUES (?1, 1, ?2, ?3)",
            params![task, kind, data],
        )
        .unwrap();
    }

    #[derive(Debug, PartialEq)]
    struct Snapshot {
        task: (State, Option<String>),
        attempts: Vec<(i64, String, Option<String>)>,
        events: Vec<(i64, String, String)>,
    }

    fn snapshot(q: &Queue, id: i64) -> Snapshot {
        let t = q.task(id).unwrap();
        let mut q_a = q
            .db
            .prepare("SELECT n, base_sha, patch_path FROM attempts WHERE task_id = ?1 ORDER BY n")
            .unwrap();
        let attempts = q_a
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        Snapshot {
            task: (t.state, t.reason),
            attempts,
            events: q.events(id).unwrap(),
        }
    }

    #[test]
    fn rejoined_replaces_the_newest_patch_and_clears_the_reason() {
        let (_home, mut q) = open();
        let id = add(&mut q, "r");
        to_review(&q, id);
        q.db.execute("UPDATE tasks SET reason = 'old' WHERE id = ?1", [id])
            .unwrap();
        attempt(&q, id, 1, "b1", Some("p1"));
        attempt(&q, id, 2, "b2", Some("p2"));
        attempt(&q, id, 3, "b3", None);
        q.held_back(id, "c1", "clash").unwrap();
        assert_eq!(q.task(id).unwrap().reason.as_deref(), Some("clash"));

        q.rejoined(id, "new", "joined.patch").unwrap();
        assert_eq!(q.base(id).unwrap(), "new");
        assert_eq!(q.patch(id).unwrap().as_deref(), Some("joined.patch"));
        assert_eq!(q.task(id).unwrap().state, State::Review);
        assert_eq!(q.task(id).unwrap().reason, None);
        let snap = snapshot(&q, id);
        assert_eq!(snap.attempts[0], (1, "b1".into(), Some("p1".into())));
        assert_eq!(
            snap.attempts[1],
            (2, "new".into(), Some("joined.patch".into()))
        );
        assert_eq!(snap.attempts[2], (3, "b3".into(), None));
        assert_eq!(snap.events.last().unwrap().1, "rejoined");
        assert_eq!(snap.events.last().unwrap().2, "new");
        assert_eq!(q.held_at(id, "c1").unwrap(), None);
    }

    #[test]
    fn held_back_keeps_the_reason_for_that_commit_only() {
        let (_home, mut q) = open();
        let id = add(&mut q, "h");
        to_review(&q, id);
        attempt(&q, id, 1, "b", Some("p"));
        q.held_back(id, "c1", "files x and y clash").unwrap();
        let task = q.task(id).unwrap();
        assert_eq!(task.state, State::Review);
        assert_eq!(task.reason.as_deref(), Some("files x and y clash"));
        let events = q.events(id).unwrap();
        assert_eq!(
            events.last().unwrap(),
            &(
                events.last().unwrap().0,
                "held_back".into(),
                "c1\nfiles x and y clash".into()
            )
        );
        assert_eq!(
            q.held_at(id, "c1").unwrap().as_deref(),
            Some("files x and y clash")
        );
        assert_eq!(q.held_at(id, "c2").unwrap(), None);
    }

    #[test]
    fn a_new_proven_attempt_ends_the_hold() {
        let (_home, mut q) = open();
        let id = add(&mut q, "n");
        to_review(&q, id);
        attempt(&q, id, 1, "b", Some("p"));
        q.held_back(id, "c1", "clash").unwrap();
        assert!(q.held_at(id, "c1").unwrap().is_some());

        attempt(&q, id, 2, "c1", Some("p2"));
        event(&q, id, "review", "");
        assert_eq!(q.held_at(id, "c1").unwrap(), None);
        assert_eq!(q.patch(id).unwrap().as_deref(), Some("p2"));
    }

    #[test]
    fn every_other_state_refuses_without_a_change() {
        let (_home, mut q) = open();
        for (i, (state, name)) in STATE_NAMES.iter().enumerate() {
            if *state == State::Review {
                continue;
            }
            let id = add(&mut q, &format!("s{i}"));
            q.db.execute(
                "UPDATE tasks SET state = ?1 WHERE id = ?2",
                params![name, id],
            )
            .unwrap();
            attempt(&q, id, 1, "b", Some("p"));
            let before = snapshot(&q, id);
            assert!(q.rejoined(id, "new", "p2").is_err(), "{name}");
            assert_eq!(snapshot(&q, id), before, "rejoined {name}");
            assert!(q.held_back(id, "c1", "why").is_err(), "{name}");
            assert_eq!(snapshot(&q, id), before, "held_back {name}");
        }
    }

    #[test]
    fn a_publication_refuses_without_a_change() {
        let (_home, mut q) = open();
        let id = add(&mut q, "p");
        to_review(&q, id);
        attempt(&q, id, 1, "b", Some("p"));
        q.reserve(id, "branch", "commit").unwrap();
        let before = snapshot(&q, id);
        assert!(q.rejoined(id, "new", "p2").is_err());
        assert_eq!(snapshot(&q, id), before);
        assert!(q.held_back(id, "c1", "why").is_err());
        assert_eq!(snapshot(&q, id), before);
    }

    #[test]
    fn rejoined_without_a_patch_changes_nothing() {
        let (_home, mut q) = open();
        let id = add(&mut q, "none");
        to_review(&q, id);
        attempt(&q, id, 1, "b", None);
        let before = snapshot(&q, id);
        assert!(q.rejoined(id, "new", "p2").is_err());
        assert_eq!(snapshot(&q, id), before);
        // A held back task still has its older proven patch, so holding is allowed.
        q.held_back(id, "c1", "why").unwrap();
        assert_eq!(q.held_at(id, "c1").unwrap().as_deref(), Some("why"));
    }
}
