//! What GitHub's checks said about the newest commit of a pull request.

use super::{Queue, now, text};
use crate::ci::Ci;
use rusqlite::params;
use std::collections::HashSet;

/// What GitHub's checks said about the newest commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiSeen {
    pub said: Ci,
    /// When GitHub said it. None when nothing is known about this commit.
    pub at: Option<i64>,
}

impl CiSeen {
    /// From the kept commit, answer and time. An answer about an older commit says nothing about
    /// the newest one. In a project `with_checks`, none at all means that they start soon.
    pub(super) fn of(
        kept: (Option<String>, Option<String>, Option<i64>),
        newest: Option<&str>,
        with_checks: bool,
    ) -> Self {
        let (commit, json, at) = kept;
        let said = json
            .filter(|_| commit.is_some() && commit.as_deref() == newest)
            .and_then(|json| serde_json::from_str(&json).ok())
            .filter(|said| !(with_checks && *said == Ci::Nothing));
        match said {
            Some(said) => Self { said, at },
            None => Self {
                said: Ci::Unknown,
                at: None,
            },
        }
    }
}

impl Queue {
    /// Keeps what GitHub's checks said about `commit`. Writes no event and changes no state.
    pub fn record_ci(&mut self, id: i64, commit: &str, said: &Ci) -> Result<(), String> {
        let json = serde_json::to_string(said).map_err(|e| format!("cannot store checks: {e}"))?;
        let tx = self.write()?;
        let changed = tx
            .execute(
                "UPDATE publications SET ci_commit = ?1, ci = ?2, ci_at = ?3 WHERE task_id = ?4",
                params![commit, json, now(), id],
            )
            .map_err(text)?;
        if changed == 0 {
            return Err(format!("task {id} has no publication yet"));
        }
        // For the project and not only here: the next commit takes this answer's place before its
        // own checks have started.
        if matches!(said, Ci::Passed | Ci::Failed(_) | Ci::Running) {
            tx.execute(
                "UPDATE projects SET has_checks = 1
                 WHERE id = (SELECT project_id FROM tasks WHERE id = ?1)",
                [id],
            )
            .map_err(text)?;
        }
        tx.commit().map_err(text)
    }

    /// Projects in which a check has ever started.
    pub(super) fn projects_with_checks(&self) -> Result<HashSet<String>, String> {
        let mut q = self
            .db
            .prepare("SELECT path FROM projects WHERE has_checks = 1")
            .map_err(text)?;
        let found = q.query_map([], |r| r.get(0)).map_err(text)?;
        found.collect::<Result<_, _>>().map_err(text)
    }
}

#[cfg(test)]
mod tests {
    use super::{CiSeen, Queue, now};
    use crate::{
        ci::Ci,
        intake::Contract,
        queue::{Ending, New, Owner, State},
    };
    use std::path::Path;

    fn open() -> (tempfile::TempDir, Queue) {
        let home = tempfile::tempdir().unwrap();
        let queue = Queue::open(home.path()).unwrap();
        (home, queue)
    }

    fn add_task(q: &mut Queue, project: &str, key: &str) -> i64 {
        let contract =
            Contract::parse("goal='g'\ndone_when='d'\nkind='code'\npaths=['a']").unwrap();
        let new = New {
            project: Path::new(project),
            source: "test",
            source_key: key,
            contract: &contract,
            worker: None,
            priority: 0,
        };
        q.add(&new).unwrap().0
    }

    fn published_in(q: &mut Queue, project: &str, key: &str) -> i64 {
        let id = add_task(q, project, key);
        let owner = Owner {
            pid: 1,
            started: "x".into(),
        };
        let c = q
            .claim(Some(id), &owner, |_| Ok(("w".into(), "sha".into())))
            .unwrap()
            .unwrap();
        q.step(&c, State::Checking).unwrap();
        q.finish(
            &c,
            &Ending {
                state: State::Review,
                reason: None,
                session: None,
                patch: None,
                tokens_in: 0,
                tokens_out: 0,
            },
        )
        .unwrap();
        q.reserve(id, "b", "c").unwrap();
        q.record_pull_request(id, &format!("https://github.com/o/r/pull/{id}"))
            .unwrap();
        id
    }

    fn seen(q: &Queue, id: i64) -> Option<CiSeen> {
        q.summaries()
            .unwrap()
            .into_iter()
            .find(|s| s.id == id)
            .unwrap()
            .ci
    }

    fn failed(name: &str) -> Ci {
        Ci::Failed(vec![crate::ci::FailedCheck {
            name: name.into(),
            link: Some("https://example.test/build".into()),
        }])
    }

    #[test]
    fn each_answer_comes_back_without_an_event_or_state_change() {
        let (_home, mut q) = open();
        let id = published_in(&mut q, "/p", "ci");
        let events = q.events(id).unwrap().len();
        // Nothing comes first, because afterwards the project is known to have checks.
        for said in [
            Ci::Nothing,
            Ci::Passed,
            failed("build"),
            Ci::Running,
            Ci::Unknown,
        ] {
            q.record_ci(id, "c", &said).unwrap();
            let got = seen(&q, id).unwrap();
            assert_eq!(got.said, said);
            assert!(now() - got.at.unwrap() < 60);
            assert_eq!(q.events(id).unwrap().len(), events);
            assert_eq!(q.task(id).unwrap().state, State::Review);
        }
    }

    #[test]
    fn a_new_commit_makes_the_old_answer_count_no_more() {
        let (_home, mut q) = open();
        let id = published_in(&mut q, "/p", "ci");
        q.record_ci(id, "c", &failed("build")).unwrap();
        assert_eq!(seen(&q, id).unwrap().said, failed("build"));
        q.record_newest_commit(id, "new").unwrap();
        assert_eq!(
            seen(&q, id),
            Some(CiSeen {
                said: Ci::Unknown,
                at: None
            })
        );
        q.record_ci(id, "new", &Ci::Passed).unwrap();
        assert_eq!(seen(&q, id).unwrap().said, Ci::Passed);
    }

    #[test]
    fn nothing_waits_when_the_project_has_had_checks_before() {
        let (_home, mut q) = open();
        let earlier = published_in(&mut q, "/p", "earlier");
        let waiting = published_in(&mut q, "/p", "waiting");
        let other = published_in(&mut q, "/other", "other");
        q.record_ci(waiting, "c", &Ci::Nothing).unwrap();
        q.record_ci(other, "c", &Ci::Nothing).unwrap();
        assert_eq!(seen(&q, waiting).unwrap().said, Ci::Nothing);
        assert_eq!(seen(&q, other).unwrap().said, Ci::Nothing);

        for said in [Ci::Passed, failed("build"), Ci::Running] {
            q.record_ci(earlier, "c", &said).unwrap();
            assert_eq!(
                seen(&q, waiting),
                Some(CiSeen {
                    said: Ci::Unknown,
                    at: None
                })
            );
            assert_eq!(seen(&q, other).unwrap().said, Ci::Nothing);
        }
    }

    #[test]
    fn a_new_commit_of_the_only_pull_request_waits_for_its_checks() {
        for said in [Ci::Passed, failed("build"), Ci::Running] {
            let (_home, mut q) = open();
            let id = published_in(&mut q, "/p", "only");
            q.record_ci(id, "c", &said).unwrap();
            q.record_newest_commit(id, "new").unwrap();
            q.record_ci(id, "new", &Ci::Nothing).unwrap();
            assert_eq!(seen(&q, id).unwrap().said, Ci::Unknown);
        }
    }

    #[test]
    fn a_task_without_a_publication_has_no_checks() {
        let (_home, mut q) = open();
        let id = add_task(&mut q, "/p", "no-pr");
        assert_eq!(seen(&q, id), None);
        let err = q.record_ci(id, "c", &Ci::Passed).unwrap_err();
        assert!(err.contains("has no publication yet"), "{err}");
    }

    #[test]
    fn unreadable_checks_count_as_unknown_without_a_time() {
        let (_home, mut q) = open();
        let id = published_in(&mut q, "/p", "ci");
        q.record_ci(id, "c", &Ci::Passed).unwrap();
        q.db.execute(
            "UPDATE publications SET ci = 'not json' WHERE task_id = ?1",
            [id],
        )
        .unwrap();
        assert_eq!(
            seen(&q, id),
            Some(CiSeen {
                said: Ci::Unknown,
                at: None
            })
        );
    }
}
