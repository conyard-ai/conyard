//! What each code review did and found, kept so that a person can follow it later.

use super::{Queue, now, text, version};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// The version of the database that brought the table `code_reviews`.
const SINCE: i64 = 15;
/// Letters of one text that are kept, so that no answer of a model fills the database.
const LONGEST: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Did {
    Started,
    /// It asks a model about this part.
    Part {
        n: usize,
        of: usize,
    },
    /// Every part has its answer, and the findings are kept.
    Read,
    Posted,
    Stopped {
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub at: i64,
    pub did: Did,
}

/// One finding in the words of a model. Nobody has proved it, and it is only text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub problem: String,
    pub example: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Findings {
    /// Empty when the model found nothing.
    pub all: Vec<Finding>,
    /// False when a part of the change was left out.
    pub read_all: bool,
}

/// One reading of one commit. When its last step is neither `Posted` nor `Stopped`, it
/// still runs or its program is gone; `Summary::reading` tells which.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub commit: String,
    pub by: String,
    pub steps: Vec<Step>,
    /// None until everything was read.
    pub findings: Option<Findings>,
}

impl Queue {
    /// A worker starts to read this commit. Gives the number of the new entry.
    pub fn begin_review(&mut self, task: i64, commit: &str, by: &str) -> Result<i64, String> {
        let at = now();
        let steps = json(&[Step {
            at,
            did: Did::Started,
        }])?;
        self.db
            .execute(
                "INSERT INTO code_reviews (task_id, commit_sha, reader, changed_at, steps)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![task, commit, by, at, steps],
            )
            .map_err(text)?;
        Ok(self.db.last_insert_rowid())
    }

    /// Adds one step with the time of now. A review that ended gets no more.
    pub fn review_step(&mut self, review: i64, did: Did) -> Result<(), String> {
        self.add_review_step(review, did, None)
    }

    /// Keeps what was found before it is posted, so that it is not lost when that fails.
    pub fn review_read(&mut self, review: i64, mut findings: Findings) -> Result<(), String> {
        for f in &mut findings.all {
            for long in [&mut f.file, &mut f.problem, &mut f.example] {
                *long = cut(long);
            }
        }
        self.add_review_step(review, Did::Read, Some(json(&findings)?))
    }

    fn add_review_step(
        &mut self,
        review: i64,
        did: Did,
        findings: Option<String>,
    ) -> Result<(), String> {
        let at = now();
        let did = match did {
            Did::Stopped { why } => Did::Stopped { why: cut(&why) },
            did => did,
        };
        let tx = self.write()?;
        let old: Option<String> = tx
            .query_row(
                "SELECT steps FROM code_reviews WHERE id = ?1",
                [review],
                |r| r.get(0),
            )
            .optional()
            .map_err(text)?;
        let mut steps: Vec<Step> = read(&old.ok_or("this review is not kept")?)?;
        if let Some(Did::Posted | Did::Stopped { .. }) = steps.last().map(|s| &s.did) {
            return Err("this review has ended".into());
        }
        steps.push(Step { at, did });
        tx.execute(
            "UPDATE code_reviews SET steps = ?1, changed_at = ?2,
                    findings = COALESCE(?3, findings) WHERE id = ?4",
            params![json(&steps)?, at, findings, review],
        )
        .map_err(text)?;
        tx.commit().map_err(text)
    }

    /// Every review of a task, the oldest first. None in a database from before.
    pub fn reviews(&self, task: i64) -> Result<Vec<Kept>, String> {
        if version(&self.db)? < SINCE {
            return Ok(Vec::new());
        }
        let mut found = self
            .db
            .prepare(
                "SELECT commit_sha, reader, steps, findings FROM code_reviews
                 WHERE task_id = ?1 ORDER BY id",
            )
            .map_err(text)?;
        let rows = found
            .query_map([task], |r| {
                let steps: String = r.get(2)?;
                let findings: Option<String> = r.get(3)?;
                Ok((r.get(0)?, r.get(1)?, steps, findings))
            })
            .map_err(text)?;
        rows.map(|row| {
            let (commit, by, steps, findings) = row.map_err(text)?;
            Ok(Kept {
                commit,
                by,
                steps: read(&steps)?,
                findings: findings.map(|f| read(&f)).transpose()?,
            })
        })
        .collect()
    }

    /// Removes the reviews of finished tasks whose last step is older than `before`.
    pub fn forget_old_reviews(&self, before: i64) -> Result<(), String> {
        self.db
            .execute(
                "DELETE FROM code_reviews WHERE changed_at < ?1 AND task_id IN
                 (SELECT id FROM tasks WHERE state IN ('merged', 'rejected', 'cancelled'))",
                [before],
            )
            .map(|_| ())
            .map_err(text)
    }
}

fn cut(long: &str) -> String {
    long.chars().take(LONGEST).collect()
}

fn json<T: Serialize + ?Sized>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| format!("cannot keep a review: {e}"))
}

fn read<T: for<'a> Deserialize<'a>>(kept: &str) -> Result<T, String> {
    serde_json::from_str(kept).map_err(|e| format!("a kept review is not readable: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{
        super::{MIGRATIONS, NAMES, State, migrate},
        *,
    };
    use rusqlite::Connection;
    use std::path::Path;

    /// A database of the version before, with one task in each state; the first is merged.
    fn old_database(home: &Path) -> Connection {
        let mut db = Connection::open(home.join("conyard.db")).unwrap();
        migrate(&mut db, &MIGRATIONS[..14], home).unwrap();
        db.execute("INSERT INTO projects (path) VALUES ('/p')", [])
            .unwrap();
        for (i, (state, name)) in NAMES.iter().enumerate() {
            let id = if *state == State::Merged {
                1
            } else {
                i as i64 + 10
            };
            db.execute(
                "INSERT INTO tasks (id, project_id, source, source_key, contract_json, state,
                                    priority, created_at)
                 VALUES (?1, 1, 'test', ?2, '{}', ?2, 0, 1)",
                params![id, name],
            )
            .unwrap();
        }
        db
    }

    fn finding(problem: &str) -> Finding {
        Finding {
            file: "a.rs".into(),
            line: 7,
            problem: problem.into(),
            example: "with 0 it fails".into(),
        }
    }

    fn did(kept: &Kept) -> Vec<Did> {
        kept.steps.iter().map(|s| s.did.clone()).collect()
    }

    #[test]
    fn an_older_database_keeps_its_tasks_and_can_be_read_before_the_upgrade() {
        let home = tempfile::tempdir().unwrap();
        drop(old_database(home.path()));
        let old = Queue::open_read_only(home.path()).unwrap();
        assert_eq!(old.reviews(1).unwrap(), []);
        drop(old);

        let mut q = Queue::open(home.path()).unwrap();
        let tasks: i64 =
            q.db.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
                .unwrap();
        assert_eq!(tasks, NAMES.len() as i64);
        q.begin_review(1, "c", "reader").unwrap();
        assert_eq!(q.reviews(1).unwrap().len(), 1);
    }

    #[test]
    fn steps_and_findings_stay_when_the_program_ends() {
        let home = tempfile::tempdir().unwrap();
        drop(old_database(home.path()));
        let mut q = Queue::open(home.path()).unwrap();
        let id = q.begin_review(1, "c", "reader").unwrap();
        let part = Did::Part { n: 1, of: 2 };
        q.review_step(id, part.clone()).unwrap();
        drop(q);

        let mut q = Queue::open(home.path()).unwrap();
        let kept = &q.reviews(1).unwrap()[0];
        assert_eq!((kept.commit.as_str(), kept.by.as_str()), ("c", "reader"));
        assert_eq!(did(kept), [Did::Started, part]);
        assert!(kept.steps.iter().all(|s| s.at > 0));
        assert_eq!(kept.findings, None, "not read to the end");

        let found = Findings {
            all: vec![finding("wrong")],
            read_all: true,
        };
        q.review_read(id, found.clone()).unwrap();
        q.review_step(id, Did::Posted).unwrap();
        let kept = &q.reviews(1).unwrap()[0];
        assert_eq!(did(kept)[2..], [Did::Read, Did::Posted]);
        assert_eq!(kept.findings, Some(found));
        assert!(q.review_step(id, Did::Started).is_err(), "it has ended");
        assert_eq!(q.reviews(1).unwrap()[0].steps.len(), 4);
    }

    #[test]
    fn nothing_found_is_not_the_same_as_not_read() {
        let home = tempfile::tempdir().unwrap();
        drop(old_database(home.path()));
        let mut q = Queue::open(home.path()).unwrap();
        let clean = q.begin_review(1, "c", "reader").unwrap();
        let none = Findings {
            all: Vec::new(),
            read_all: false,
        };
        q.review_read(clean, none.clone()).unwrap();
        let broken = q.begin_review(1, "c", "reader").unwrap();
        let why = Did::Stopped {
            why: "x".repeat(LONGEST + 1),
        };
        q.review_step(broken, why).unwrap();
        let kept = q.reviews(1).unwrap();
        assert_eq!(kept[0].findings, Some(none));
        assert_eq!(kept[1].findings, None);
        let short = Did::Stopped {
            why: "x".repeat(LONGEST),
        };
        assert_eq!(did(&kept[1]), [Did::Started, short]);
    }

    #[test]
    fn each_commit_keeps_its_own_review_and_long_texts_are_cut() {
        let home = tempfile::tempdir().unwrap();
        drop(old_database(home.path()));
        let mut q = Queue::open(home.path()).unwrap();
        let newer = q.begin_review(1, "new", "reader").unwrap();
        let older = q.begin_review(1, "old", "reader").unwrap();
        for (id, problem) in [(newer, "in the new one"), (older, &*"é".repeat(5_000))] {
            let found = Findings {
                all: vec![finding(problem)],
                read_all: true,
            };
            q.review_read(id, found).unwrap();
        }
        let kept = q.reviews(1).unwrap();
        let problem = |i: usize| kept[i].findings.as_ref().unwrap().all[0].problem.clone();
        assert_eq!(
            (kept[0].commit.as_str(), &*problem(0)),
            ("new", "in the new one")
        );
        assert_eq!(
            (kept[1].commit.as_str(), problem(1)),
            ("old", "é".repeat(LONGEST))
        );
    }

    #[test]
    fn only_old_reviews_of_finished_tasks_are_removed() {
        let home = tempfile::tempdir().unwrap();
        let db = old_database(home.path());
        let ids: Vec<(i64, String)> = db
            .prepare("SELECT id, state FROM tasks")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        drop(db);
        let mut q = Queue::open(home.path()).unwrap();
        for (id, _) in &ids {
            q.begin_review(*id, "c", "reader").unwrap();
        }
        q.forget_old_reviews(now() - 60).unwrap();
        let left = |q: &Queue| -> Vec<String> {
            let kept = |id: i64| !q.reviews(id).unwrap().is_empty();
            let left = ids.iter().filter(|(id, _)| kept(*id));
            left.map(|(_, state)| state.clone()).collect()
        };
        assert_eq!(left(&q).len(), ids.len(), "all are new");
        q.forget_old_reviews(now() + 60).unwrap();
        let left = left(&q);
        assert_eq!(left.len(), ids.len() - 3, "{left:?}");
        for ended in ["merged", "rejected", "cancelled"] {
            assert!(!left.iter().any(|s| s == ended), "{left:?}");
        }
    }
}
