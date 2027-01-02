//! A record of each piece of work: who works, on what, since when, and how it ended.

use super::{Owner, Queue, now, text, version};
use rusqlite::params;

const SINCE: i64 = 19;
const MAX: usize = 200;
const GONE: &str = "its program is gone";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkKind {
    Code,
    Review,
    TrialReview,
    Check,
    LoginCheck,
}

impl WorkKind {
    pub fn name(self) -> &'static str {
        match self {
            WorkKind::Code => "code",
            WorkKind::Review => "review",
            WorkKind::TrialReview => "trial_review",
            WorkKind::Check => "check",
            WorkKind::LoginCheck => "login_check",
        }
    }

    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "code" => Ok(WorkKind::Code),
            "review" => Ok(WorkKind::Review),
            "trial_review" => Ok(WorkKind::TrialReview),
            "check" => Ok(WorkKind::Check),
            "login_check" => Ok(WorkKind::LoginCheck),
            _ => Err(format!("unknown kind of work: {name}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtWork {
    pub id: i64,
    pub who: String,
    pub kind: WorkKind,
    pub subject: String,
    pub started_at: i64,
    pub pid: u32,
    pub pid_started: String,
    pub step: String,
    pub step_at: i64,
    pub ended_at: Option<i64>,
    pub end_reason: Option<String>,
}

impl Queue {
    /// Records that `who` began `kind` of work on `subject` in the program `owner`.
    /// An empty `who` or `subject` is an error.
    pub fn begin_work(
        &mut self,
        who: &str,
        kind: WorkKind,
        subject: &str,
        owner: &Owner,
    ) -> Result<i64, String> {
        let who = clean(who);
        let subject = clean(subject);
        if who.trim().is_empty() {
            return Err("who must not be empty".into());
        }
        if subject.trim().is_empty() {
            return Err("subject must not be empty".into());
        }
        let at = now();
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO at_work (who, kind, subject, started_at, pid, pid_started, step, step_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?4)",
            params![
                who.trim(),
                kind.name(),
                subject.trim(),
                at,
                owner.pid,
                owner.started
            ],
        )
        .map_err(text)?;
        let id = tx.last_insert_rowid();
        tx.commit().map_err(text)?;
        Ok(id)
    }

    /// Records the current step of a piece of work. An unknown or ended record is an error
    /// and changes nothing.
    pub fn work_step(&mut self, id: i64, step: &str) -> Result<(), String> {
        let step = clean(step);
        let at = now();
        let tx = self.write()?;
        let changed = tx
            .execute(
                "UPDATE at_work SET step = ?2, step_at = ?3 WHERE id = ?1 AND ended_at IS NULL",
                params![id, step, at],
            )
            .map_err(text)?;
        if changed == 0 {
            return Err(format!("work {id} is unknown or has ended"));
        }
        tx.commit().map_err(text)
    }

    /// Ends a piece of work with `reason`. Calling it twice keeps the first end.
    /// An unknown or already ended record changes nothing.
    pub fn end_work(&mut self, id: i64, reason: &str) -> Result<(), String> {
        let reason = clean(reason);
        let at = now();
        let tx = self.write()?;
        tx.execute(
            "UPDATE at_work SET ended_at = ?2, end_reason = ?3
             WHERE id = ?1 AND ended_at IS NULL",
            params![id, at, reason],
        )
        .map_err(text)?;
        tx.commit().map_err(text)
    }

    /// The open records, oldest first, only those whose program `alive` confirms by its
    /// number and its start. Empty in a database from before this table.
    pub fn at_work(&self, alive: impl Fn(u32, &str) -> bool) -> Result<Vec<AtWork>, String> {
        Ok(open_work(&self.db)?
            .into_iter()
            .filter(|w| alive(w.pid, &w.pid_started))
            .collect())
    }

    /// Ends every open record whose program `alive` does not confirm, with the reason that
    /// its program is gone. Returns how many were ended.
    pub fn end_lost_work(&mut self, alive: impl Fn(u32, &str) -> bool) -> Result<usize, String> {
        let lost: Vec<i64> = open_work(&self.db)?
            .into_iter()
            .filter(|w| !alive(w.pid, &w.pid_started))
            .map(|w| w.id)
            .collect();
        for id in &lost {
            self.end_work(*id, GONE)?;
        }
        Ok(lost.len())
    }
}

/// Every open record, oldest first. Empty in a database from before this table.
fn open_work(db: &rusqlite::Connection) -> Result<Vec<AtWork>, String> {
    if version(db)? < SINCE {
        return Ok(Vec::new());
    }
    let mut q = db
        .prepare(
            "SELECT id, who, kind, subject, started_at, pid, pid_started, step, step_at FROM at_work WHERE ended_at IS NULL ORDER BY started_at, id",
        )
        .map_err(text)?;
    let mut rows = q.query([]).map_err(text)?;
    let mut found = Vec::new();
    while let Some(r) = rows.next().map_err(text)? {
        let pid: i64 = r.get(5).map_err(text)?;
        let pid_started: String = r.get(6).map_err(text)?;
        let kind: String = r.get(2).map_err(text)?;
        found.push(AtWork {
            id: r.get(0).map_err(text)?,
            who: r.get(1).map_err(text)?,
            kind: WorkKind::parse(&kind)?,
            subject: r.get(3).map_err(text)?,
            started_at: r.get(4).map_err(text)?,
            pid: pid as u32,
            pid_started,
            step: r.get(7).map_err(text)?,
            step_at: r.get(8).map_err(text)?,
            ended_at: None,
            end_reason: None,
        });
    }
    Ok(found)
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(MAX).collect()
}

#[cfg(test)]
mod tests {
    use super::{
        super::{MIGRATIONS, migrate},
        *,
    };
    use rusqlite::Connection;

    fn open() -> (tempfile::TempDir, Queue) {
        let home = tempfile::tempdir().unwrap();
        let queue = Queue::open(home.path()).unwrap();
        (home, queue)
    }

    fn owner(pid: u32, started: &str) -> Owner {
        Owner {
            pid,
            started: started.into(),
        }
    }

    fn row(q: &Queue, id: i64) -> (String, String, Option<i64>, Option<String>) {
        q.db.query_row(
            "SELECT step, who, ended_at, end_reason FROM at_work WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap()
    }

    #[test]
    fn work_kinds_have_stable_names() {
        assert_eq!(WorkKind::Code.name(), "code");
        assert_eq!(WorkKind::Review.name(), "review");
        assert_eq!(WorkKind::TrialReview.name(), "trial_review");
        assert_eq!(WorkKind::Check.name(), "check");
        assert_eq!(WorkKind::LoginCheck.name(), "login_check");
    }

    #[test]
    fn begin_step_end_and_the_order() {
        let (_home, mut q) = open();
        let a = owner(10, "start-a");
        let b = owner(11, "start-b");
        let first = q.begin_work("ada", WorkKind::Code, "task 1", &a).unwrap();
        let second = q.begin_work("ben", WorkKind::Review, "task 2", &b).unwrap();
        assert!(first < second);

        let open = q.at_work(|_, _| true).unwrap();
        assert_eq!(open.len(), 2);
        assert_eq!(open[0].id, first);
        assert_eq!(open[0].who, "ada");
        assert_eq!(open[0].kind, WorkKind::Code);
        assert_eq!(open[0].subject, "task 1");
        assert_eq!(open[0].pid, 10);
        assert_eq!(open[0].pid_started, "start-a");
        assert_eq!(open[0].started_at, open[0].step_at);
        assert_eq!(open[0].step, "");
        assert_eq!(open[0].ended_at, None);
        assert_eq!(open[0].end_reason, None);
        assert_eq!(open[1].id, second);

        q.work_step(first, "reading files").unwrap();
        let open = q.at_work(|_, _| true).unwrap();
        assert_eq!(open[0].step, "reading files");
        assert!(open[0].step_at >= open[0].started_at);
        assert_eq!(open[1].step, "");

        q.end_work(first, "done").unwrap();
        let open = q.at_work(|_, _| true).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, second);
        let ended: Option<i64> =
            q.db.query_row("SELECT ended_at FROM at_work WHERE id = ?1", [first], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(ended.is_some());
    }

    #[test]
    fn two_ends_keep_the_first_and_unknown_steps_fail() {
        let (_home, mut q) = open();
        let id = q
            .begin_work("ada", WorkKind::Code, "task", &owner(10, "s1"))
            .unwrap();
        assert!(q.work_step(999, "nope").is_err());
        q.end_work(999, "nope").unwrap();
        q.end_work(id, "first reason").unwrap();
        assert!(q.work_step(id, "later").is_err());
        q.end_work(id, "second reason").unwrap();
        let (step, _, ended_at, reason) = row(&q, id);
        assert_eq!(step, "");
        assert_eq!(reason.as_deref(), Some("first reason"));
        assert!(ended_at.is_some());
        assert!(q.at_work(|_, _| true).unwrap().is_empty());
    }

    #[test]
    fn a_gone_program_is_not_listed_and_is_ended() {
        let (_home, mut q) = open();
        let live = q
            .begin_work("ada", WorkKind::Code, "live", &owner(10, "s1"))
            .unwrap();
        let gone = q
            .begin_work("ben", WorkKind::Check, "gone", &owner(20, "s2"))
            .unwrap();
        let gone2 = q
            .begin_work("cy", WorkKind::TrialReview, "gone too", &owner(30, "s3"))
            .unwrap();
        let alive = |pid, started: &str| pid == 10 && started == "s1";
        let listed = q.at_work(alive).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, live);

        assert_eq!(q.end_lost_work(alive).unwrap(), 2);
        assert_eq!(q.end_lost_work(alive).unwrap(), 0);
        let listed = q.at_work(|_, _| true).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, live);
        for id in [gone, gone2] {
            let (_, _, ended_at, reason) = row(&q, id);
            assert!(ended_at.is_some());
            assert_eq!(reason.as_deref(), Some("its program is gone"));
        }
    }

    #[test]
    fn the_same_number_with_another_start_counts_as_gone() {
        let (_home, mut q) = open();
        let id = q
            .begin_work("ada", WorkKind::Code, "task", &owner(42, "start-a"))
            .unwrap();
        let alive = |pid, started: &str| pid == 42 && started == "start-b";
        assert!(q.at_work(alive).unwrap().is_empty());
        assert_eq!(q.end_lost_work(alive).unwrap(), 1);
        let (_, _, ended_at, reason) = row(&q, id);
        assert!(ended_at.is_some());
        assert_eq!(reason.as_deref(), Some("its program is gone"));
    }

    #[test]
    fn long_and_multiline_texts_are_cleaned_and_cut() {
        let (_home, mut q) = open();
        let a = owner(10, "s1");
        let long = "x".repeat(300);
        assert!(q.begin_work("", WorkKind::Code, "task", &a).is_err());
        assert!(q.begin_work("  ", WorkKind::Code, "task", &a).is_err());
        assert!(
            q.begin_work("ada", WorkKind::Code, "\n\r\t\x1b", &a)
                .is_err()
        );
        let id = q
            .begin_work(
                &format!("{long}\nwho"),
                WorkKind::LoginCheck,
                &format!("{long}\r\nsubject"),
                &a,
            )
            .unwrap();
        q.work_step(id, &format!("{long}\n\tstep")).unwrap();
        q.end_work(id, &format!("{long}\r\nreason")).unwrap();
        let (step, who, _, reason) = row(&q, id);
        let subject: String =
            q.db.query_row("SELECT subject FROM at_work WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .unwrap();
        let reason = reason.unwrap_or_default();
        for text in [&who, &subject, &step, &reason] {
            assert_eq!(text.chars().count(), MAX);
            assert!(!text.chars().any(char::is_control), "{text:?}");
        }
        assert!(q.at_work(|_, _| true).unwrap().is_empty());
    }

    #[test]
    fn an_older_database_opened_read_only_gives_an_empty_list() {
        let home = tempfile::tempdir().unwrap();
        let mut db = Connection::open(home.path().join("conyard.db")).unwrap();
        migrate(&mut db, &MIGRATIONS[..18], home.path()).unwrap();
        drop(db);
        let q = Queue::open_read_only(home.path()).unwrap();
        assert!(q.at_work(|_, _| true).unwrap().is_empty());
    }
}
