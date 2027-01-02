//! What the user decides about each worker: that it is off, when it ends, when it rests,
//! and its budget (PLAN section 6). Nothing here chooses a worker; the pure `may_start` only says
//! whether a worker may start a task now, and `used_in_meter` reads the recorded use.

use crate::{
    meter,
    queue::{self, ON_SINCE_SINCE, Queue},
    usage::Total,
};
use rusqlite::{OptionalExtension, Row, params, types::Value};
use std::path::Path;

/// The oldest day the meter knows: raw agent output is kept for 30 days
/// (PLAN section 4).
const METER_DAYS: i64 = 30;
const DAY: i64 = 86_400;

/// No requests and no tokens recorded, with both token sums known.
pub fn no_use() -> Total {
    Total {
        requests: 0,
        refused: 0,
        tokens_in: Some(0),
        tokens_out: Some(0),
    }
}

/// What one worker used from the first day the meter knows until `now`.
/// Its reviews count too. A worker with neither attempts nor reviews has used nothing.
pub fn used_in_meter(conyard_home: &Path, worker: &str, now: i64) -> Result<Total, String> {
    let entry = meter::by_worker(conyard_home, now.saturating_sub(METER_DAYS * DAY), now)?
        .into_iter()
        .find(|u| u.worker == worker);
    Ok(entry.map(|u| u.usage).unwrap_or_else(no_use))
}

/// The limits of one worker. Each value stands on its own; `None` means no limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Limits {
    /// Why the worker is turned off, or `None` while it is on.
    pub off_why: Option<String>,
    /// Unix seconds after which the worker ends, when set.
    pub ends_at: Option<i64>,
    /// Unix second until which the worker rests after its plan is used up, when set.
    pub rests_until: Option<i64>,
    /// Most requests it may make, when set.
    pub budget_requests: Option<u64>,
    /// Most tokens it may use, when set.
    pub budget_tokens: Option<u64>,
}

/// Whether a worker may start a task now, from its limits, its counted use and
/// the time now. Pure: no database and no clock. The first broken limit wins,
/// in the order off, end, rest, requests, tokens. A rest counts for nothing from
/// its second on and needs no clearing. Unknown tokens allow the start,
/// because unknown is not used up.
pub fn may_start(limits: &Limits, used: &Total, now: i64) -> Result<(), String> {
    if let Some(why) = &limits.off_why {
        if why.trim().is_empty() {
            return Err("it is switched off".into());
        }
        return Err(why.clone());
    }
    if let Some(end) = limits.ends_at
        && now >= end
    {
        return Err(format!("the worker ended on {}", day(end)));
    }
    if let Some(until) = limits.rests_until
        && now < until
    {
        return Err(format!(
            "its plan is used up, it rests until {}",
            stamp(until)
        ));
    }
    if let Some(budget) = limits.budget_requests
        && used.requests >= budget
    {
        return Err(format!("the request budget of {budget} is reached"));
    }
    if let (Some(budget), Some(tokens)) = (
        limits.budget_tokens,
        used.tokens_in
            .zip(used.tokens_out)
            .map(|(a, b)| a.saturating_add(b)),
    ) && tokens >= budget
    {
        return Err(format!("the token budget of {budget} is reached"));
    }
    Ok(())
}

/// The UTC day of a Unix second, as `YYYY-MM-DD` (Howard Hinnant's method).
fn day(at: i64) -> String {
    let z = at.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 3_6524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", y + i64::from(m <= 2), m, d)
}

/// The UTC day and minute of a Unix second, as `YYYY-MM-DD HH:MM UTC`.
pub fn stamp(at: i64) -> String {
    let secs = at.rem_euclid(DAY);
    format!("{} {:02}:{:02} UTC", day(at), secs / 3600, secs % 3600 / 60)
}

fn text(e: rusqlite::Error) -> String {
    format!("the task database failed: {e}")
}

fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("a worker name cannot be empty".into());
    }
    Ok(())
}

fn check_budget(budget: u64) -> Result<(), String> {
    if budget < 1 {
        return Err("a budget must be at least one".into());
    }
    Ok(())
}

fn num(budget: u64) -> i64 {
    i64::try_from(budget).unwrap_or(i64::MAX)
}

fn row(r: &Row<'_>) -> rusqlite::Result<Limits> {
    let num = |i: usize| {
        r.get::<_, Option<i64>>(i)
            .map(|v| v.map(|n| u64::try_from(n).unwrap_or(0)))
    };
    Ok(Limits {
        off_why: r.get(0)?,
        ends_at: r.get(1)?,
        budget_requests: num(2)?,
        budget_tokens: num(3)?,
        rests_until: r.get(4)?,
    })
}

impl Queue {
    /// The limits of one worker; an unknown worker has none.
    pub fn limits(&self, worker: &str) -> Result<Limits, String> {
        check_name(worker)?;
        self.db
            .query_row(
                "SELECT off_why, ends_at, budget_requests, budget_tokens, rests_until
                 FROM worker_limits WHERE name = ?1",
                params![worker],
                row,
            )
            .optional()
            .map_err(text)
            .map(|found| found.unwrap_or_default())
    }

    /// The limits of every worker that has any, sorted by name.
    pub fn all_limits(&self) -> Result<Vec<(String, Limits)>, String> {
        let mut q = self
            .db
            .prepare(
                "SELECT off_why, ends_at, budget_requests, budget_tokens, rests_until, name
                 FROM worker_limits ORDER BY name",
            )
            .map_err(text)?;
        let rows = q
            .query_map([], |r| Ok((r.get(5)?, row(r)?)))
            .map_err(text)?;
        rows.collect::<Result<_, _>>().map_err(text)
    }

    /// Turns a worker off with the reason to show the user.
    pub fn set_off(&self, worker: &str, why: &str) -> Result<(), String> {
        self.set(worker, "off_why", Value::Text(why.into()))
    }

    /// Turns a worker back on and marks when its failures start anew.
    /// A worker that is not off, or has no row, is left alone.
    pub fn clear_off(&self, worker: &str) -> Result<(), String> {
        check_name(worker)?;
        self.db
            .execute(
                "UPDATE worker_limits SET off_why = NULL, on_since = ?1
                 WHERE name = ?2 AND off_why IS NOT NULL",
                params![queue::now(), worker],
            )
            .map_err(text)?;
        Ok(())
    }

    /// Sets the time after which the worker ends.
    pub fn set_ends_at(&self, worker: &str, at: i64) -> Result<(), String> {
        self.set(worker, "ends_at", Value::from(at))
    }

    /// Removes the end date.
    pub fn clear_ends_at(&self, worker: &str) -> Result<(), String> {
        self.set(worker, "ends_at", Value::Null)
    }

    /// Lets the worker rest until this time after its plan is used up. A rest that already
    /// stands is never made shorter: several tasks of one worker may be refused, and a later
    /// refusal may know less about the plan. One statement, so no two of them can cross.
    pub fn set_rest(&self, worker: &str, until: i64) -> Result<(), String> {
        check_name(worker)?;
        self.db
            .execute(
                "INSERT INTO worker_limits (name, rests_until) VALUES (?1, ?2)
                 ON CONFLICT(name) DO UPDATE SET rests_until =
                 MAX(COALESCE(rests_until, excluded.rests_until), excluded.rests_until)",
                params![worker, until],
            )
            .map_err(text)?;
        Ok(())
    }

    /// Removes the rest.
    pub fn clear_rest(&self, worker: &str) -> Result<(), String> {
        self.set(worker, "rests_until", Value::Null)
    }

    /// Sets how many requests the worker may make.
    pub fn set_budget_requests(&self, worker: &str, budget: u64) -> Result<(), String> {
        check_budget(budget)?;
        self.set(worker, "budget_requests", Value::from(num(budget)))
    }

    /// Removes the request budget.
    pub fn clear_budget_requests(&self, worker: &str) -> Result<(), String> {
        self.set(worker, "budget_requests", Value::Null)
    }

    /// Sets how many tokens the worker may use.
    pub fn set_budget_tokens(&self, worker: &str, budget: u64) -> Result<(), String> {
        check_budget(budget)?;
        self.set(worker, "budget_tokens", Value::from(num(budget)))
    }

    /// Removes the token budget.
    pub fn clear_budget_tokens(&self, worker: &str) -> Result<(), String> {
        self.set(worker, "budget_tokens", Value::Null)
    }

    /// How many different tasks of `worker` failed in a row from the later of `since` and
    /// the time it was switched back on. A `needs_you` or a failed repair (`review` with
    /// `data`) on an ended attempt is a failure; a proven result (`review` with empty
    /// `data`) starts the count again.
    pub fn failed_in_a_row(&self, worker: &str, since: i64) -> Result<u64, String> {
        check_name(worker)?;
        // The board only reads. Right after an update it may see a database that no other
        // program has changed yet, and must not fail because the column is not there yet.
        let from = if queue::version(&self.db)? >= ON_SINCE_SINCE {
            "MAX(?2, COALESCE((SELECT on_since FROM worker_limits WHERE name = ?1), ?2))"
        } else {
            "?2"
        };
        let sql = format!(
            "SELECT COUNT(DISTINCT e.task_id)
             FROM events e JOIN attempts a ON a.id = e.attempt_id
             WHERE a.worker = ?1 AND a.state = 'ended' AND e.at >= {from}
               AND e.id > COALESCE((SELECT MAX(p.id) FROM events p
                   JOIN attempts pa ON pa.id = p.attempt_id
                   WHERE pa.worker = ?1 AND pa.state = 'ended'
                     AND p.kind = 'review' AND p.data = ''), 0)
               AND (e.kind = 'needs_you'
                    OR (e.kind = 'review' AND e.data <> ''))"
        );
        let count: i64 = self
            .db
            .query_row(&sql, params![worker, since], |r| r.get(0))
            .map_err(text)?;
        Ok(count as u64)
    }

    /// Changes one column of one worker's limits; clearing never creates a row.
    fn set(&self, worker: &str, column: &'static str, value: Value) -> Result<(), String> {
        check_name(worker)?;
        if matches!(value, Value::Null) {
            let sql = format!("UPDATE worker_limits SET {column} = NULL WHERE name = ?1");
            self.db.execute(&sql, params![worker]).map_err(text)?;
        } else {
            let sql = format!(
                "INSERT INTO worker_limits (name, {column}) VALUES (?1, ?2)
                 ON CONFLICT(name) DO UPDATE SET {column} = excluded.{column}"
            );
            self.db
                .execute(&sql, params![worker, value])
                .map_err(text)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> (tempfile::TempDir, Queue) {
        let home = tempfile::tempdir().unwrap();
        let q = Queue::open(home.path()).unwrap();
        (home, q)
    }

    fn set_all(q: &Queue) {
        q.set_off("a", "cooling down").unwrap();
        q.set_ends_at("a", 1700).unwrap();
        q.set_budget_requests("a", 10).unwrap();
        q.set_budget_tokens("a", 500).unwrap();
    }

    fn expect_all(got: &Limits, why: &str, ends: i64, requests: u64, tokens: u64) {
        assert_eq!(got.off_why.as_deref(), Some(why));
        assert_eq!(got.ends_at, Some(ends));
        assert_eq!(got.budget_requests, Some(requests));
        assert_eq!(got.budget_tokens, Some(tokens));
    }

    #[test]
    fn limits_are_set_read_and_changed_one_at_a_time() {
        let (_home, q) = open();
        set_all(&q);
        expect_all(&q.limits("a").unwrap(), "cooling down", 1700, 10, 500);
        q.set_budget_tokens("a", 800).unwrap();
        expect_all(&q.limits("a").unwrap(), "cooling down", 1700, 10, 800);
        q.set_off("a", "paused").unwrap();
        expect_all(&q.limits("a").unwrap(), "paused", 1700, 10, 800);
    }

    #[test]
    fn clearing_one_value_leaves_the_others() {
        let (_home, q) = open();
        set_all(&q);
        q.clear_off("a").unwrap();
        let got = q.limits("a").unwrap();
        assert_eq!(got.off_why, None);
        assert_eq!(
            (got.ends_at, got.budget_requests, got.budget_tokens),
            (Some(1700), Some(10), Some(500))
        );
        q.clear_ends_at("a").unwrap();
        q.clear_budget_requests("a").unwrap();
        let got = q.limits("a").unwrap();
        assert_eq!(
            (got.ends_at, got.budget_requests, got.budget_tokens),
            (None, None, Some(500))
        );
        q.clear_budget_tokens("a").unwrap();
        assert_eq!(q.limits("a").unwrap(), Limits::default());
    }

    #[test]
    fn all_limits_lists_each_worker_once_in_order() {
        let (_home, q) = open();
        assert!(q.all_limits().unwrap().is_empty());
        q.set_off("zeta", "paused").unwrap();
        q.set_budget_requests("alpha", 3).unwrap();
        let got = q.all_limits().unwrap();
        assert_eq!(
            got.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            ["alpha", "zeta"]
        );
        assert_eq!(got[0].1.budget_requests, Some(3));
        assert_eq!(got[1].1.off_why.as_deref(), Some("paused"));
    }

    #[test]
    fn an_empty_name_or_a_budget_below_one_is_refused() {
        let (_home, q) = open();
        for name in ["", "   "] {
            let why = q.set_off(name, "paused").unwrap_err();
            assert!(why.contains("empty"), "{why}");
            assert!(q.set_budget_requests(name, 5).is_err());
            assert!(q.set_budget_tokens(name, 5).is_err());
            assert!(q.limits(name).is_err());
        }
        let why = q.set_budget_requests("a", 0).unwrap_err();
        assert!(why.contains("at least one"), "{why}");
        let why = q.set_budget_tokens("a", 0).unwrap_err();
        assert!(why.contains("at least one"), "{why}");
        assert!(q.all_limits().unwrap().is_empty());
        assert_eq!(q.limits("a").unwrap(), Limits::default());
    }

    #[test]
    fn an_unknown_worker_has_no_limits() {
        let (_home, q) = open();
        assert_eq!(q.limits("nobody").unwrap(), Limits::default());
        q.clear_off("nobody").unwrap();
        q.clear_ends_at("nobody").unwrap();
        q.clear_budget_requests("nobody").unwrap();
        q.clear_budget_tokens("nobody").unwrap();
        assert!(q.all_limits().unwrap().is_empty());
    }

    fn used(requests: u64, tokens_in: Option<u64>, tokens_out: Option<u64>) -> Total {
        Total {
            requests,
            refused: 0,
            tokens_in,
            tokens_out,
        }
    }

    #[test]
    fn no_limits_allows_the_start() {
        assert!(may_start(&Limits::default(), &used(0, None, None), 1_000).is_ok());
    }

    #[test]
    fn an_off_worker_gives_its_reason_or_a_plain_one() {
        let off = Limits {
            off_why: Some("cooling down".into()),
            ..Limits::default()
        };
        assert_eq!(
            may_start(&off, &used(0, None, None), 1_000).unwrap_err(),
            "cooling down"
        );
        let blank = Limits {
            off_why: Some(String::new()),
            ..Limits::default()
        };
        assert_eq!(
            may_start(&blank, &used(0, None, None), 1_000).unwrap_err(),
            "it is switched off"
        );
    }

    #[test]
    fn after_the_end_the_reason_names_the_day() {
        let limits = Limits {
            ends_at: Some(1_704_067_200),
            ..Limits::default()
        };
        assert!(may_start(&limits, &used(0, None, None), 1_704_067_199).is_ok());
        assert_eq!(
            may_start(&limits, &used(0, None, None), 1_704_067_200).unwrap_err(),
            "the worker ended on 2024-01-01"
        );
    }

    #[test]
    fn a_reached_budget_names_it_requests_before_tokens() {
        let limits = Limits {
            budget_requests: Some(10),
            budget_tokens: Some(500),
            ..Limits::default()
        };
        assert_eq!(
            may_start(&limits, &used(10, Some(0), Some(0)), 1_000).unwrap_err(),
            "the request budget of 10 is reached"
        );
        assert!(may_start(&limits, &used(9, Some(0), Some(0)), 1_000).is_ok());
        assert_eq!(
            may_start(&limits, &used(9, Some(300), Some(200)), 1_000).unwrap_err(),
            "the token budget of 500 is reached"
        );
        assert!(may_start(&limits, &used(9, Some(299), Some(200)), 1_000).is_ok());
    }

    #[test]
    fn unknown_tokens_allow_the_start() {
        let limits = Limits {
            budget_tokens: Some(500),
            ..Limits::default()
        };
        assert!(may_start(&limits, &used(0, None, Some(10)), 1_000).is_ok());
        assert!(may_start(&limits, &used(0, Some(10), None), 1_000).is_ok());
        assert!(may_start(&limits, &used(0, None, None), 1_000).is_ok());
    }

    #[test]
    fn the_order_is_off_end_requests_tokens() {
        let all = Limits {
            off_why: Some("paused".into()),
            ends_at: Some(1_000),
            rests_until: None,
            budget_requests: Some(1),
            budget_tokens: Some(1),
        };
        let heavy = used(1, Some(1), Some(1));
        assert_eq!(
            may_start(&all, &heavy, 1_000).unwrap_err(),
            "paused",
            "off wins over everything"
        );
        let mut limits = all.clone();
        limits.off_why = None;
        assert_eq!(
            may_start(&limits, &heavy, 1_000).unwrap_err(),
            "the worker ended on 1970-01-01",
            "end wins over budgets"
        );
        limits.ends_at = None;
        assert_eq!(
            may_start(&limits, &heavy, 1_000).unwrap_err(),
            "the request budget of 1 is reached",
            "requests before tokens"
        );
        limits.budget_requests = None;
        assert_eq!(
            may_start(&limits, &heavy, 1_000).unwrap_err(),
            "the token budget of 1 is reached"
        );
    }

    #[test]
    fn rest_is_set_read_changed_and_cleared_one_at_a_time() {
        let (_home, q) = open();
        q.set_off("a", "paused").unwrap();
        q.set_ends_at("a", 1700).unwrap();
        q.set_budget_requests("a", 10).unwrap();
        q.set_budget_tokens("a", 500).unwrap();
        q.set_rest("a", 1800).unwrap();
        assert_eq!(q.limits("a").unwrap().rests_until, Some(1800));
        assert_eq!(q.all_limits().unwrap()[0].1.rests_until, Some(1800));
        q.set_rest("a", 1900).unwrap();
        // A later refusal with a shorter time leaves the longer rest.
        q.set_rest("a", 1850).unwrap();
        let got = q.limits("a").unwrap();
        assert_eq!(got.rests_until, Some(1900));
        assert_eq!(
            (
                got.off_why.as_deref(),
                got.ends_at,
                got.budget_requests,
                got.budget_tokens
            ),
            (Some("paused"), Some(1700), Some(10), Some(500))
        );
        q.clear_rest("a").unwrap();
        let got = q.limits("a").unwrap();
        assert_eq!(got.rests_until, None);
        assert_eq!(
            (
                got.off_why.as_deref(),
                got.ends_at,
                got.budget_requests,
                got.budget_tokens
            ),
            (Some("paused"), Some(1700), Some(10), Some(500))
        );
        q.clear_rest("nobody").unwrap();
        assert_eq!(q.limits("nobody").unwrap(), Limits::default());
        assert!(q.all_limits().unwrap().len() == 1);
        for name in ["", "   "] {
            assert!(q.set_rest(name, 100).is_err());
            assert!(q.clear_rest(name).is_err());
        }
    }

    #[test]
    fn a_rest_stops_work_until_its_second_and_then_counts_for_nothing() {
        // 2026-01-31 14:05 UTC.
        let until = 1_769_868_300;
        let limits = Limits {
            rests_until: Some(until),
            ..Limits::default()
        };
        assert_eq!(
            may_start(&limits, &used(0, None, None), until - 1).unwrap_err(),
            "its plan is used up, it rests until 2026-01-31 14:05 UTC"
        );
        assert!(may_start(&limits, &used(0, None, None), until).is_ok());
        assert!(may_start(&limits, &used(0, None, None), until + 1).is_ok());
    }

    #[test]
    fn off_and_end_win_over_a_rest_and_a_rest_wins_over_budgets() {
        let all = Limits {
            off_why: Some("paused".into()),
            ends_at: Some(1_000),
            rests_until: Some(2_000),
            budget_requests: Some(1),
            budget_tokens: Some(1),
        };
        let heavy = used(1, Some(1), Some(1));
        assert_eq!(may_start(&all, &heavy, 500).unwrap_err(), "paused");
        let mut limits = all.clone();
        limits.off_why = None;
        assert_eq!(
            may_start(&limits, &heavy, 1_000).unwrap_err(),
            "the worker ended on 1970-01-01"
        );
        limits.ends_at = None;
        assert_eq!(
            may_start(&limits, &heavy, 1_000).unwrap_err(),
            "its plan is used up, it rests until 1970-01-01 00:33 UTC"
        );
        limits.rests_until = None;
        assert_eq!(
            may_start(&limits, &heavy, 1_000).unwrap_err(),
            "the request budget of 1 is reached"
        );
    }

    #[test]
    fn used_counts_from_the_first_day_the_meter_knows() {
        use crate::intake::Contract;
        use std::{
            fs,
            path::Path,
            time::{SystemTime, UNIX_EPOCH},
        };
        let home = tempfile::tempdir().unwrap();
        let conyard_home = home.path().join(".conyard");
        let mut q = Queue::open(&conyard_home).unwrap();
        let contract =
            Contract::parse("goal='g'\ndone_when='d'\nkind='code'\npaths=['a']").unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        for (key, at) in [("recent", now - 29 * DAY), ("older", now - 31 * DAY)] {
            let id = q
                .add(&crate::queue::New {
                    project: Path::new("/p"),
                    source: "test",
                    source_key: key,
                    contract: &contract,
                    worker: None,
                    priority: 0,
                })
                .unwrap()
                .0;
            q.db.execute(
                "INSERT INTO attempts (task_id, n, worker, base_sha, state, lease_token,
                         lease_until, owner_pid, owner_started, started_at, ended_at)
                     VALUES (?1, 1, 'a', 'sha', 'ended', 't', ?2, 1, 'x', ?3, ?3)",
                rusqlite::params![id, at + 60, at],
            )
            .unwrap();
            let dir = conyard_home.join("runs").join(id.to_string()).join("1");
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("events.jsonl"),
                format!(
                    r#"{{"type":"step_finish","timestamp":{},"part":{{"tokens":{{"input":10,"output":5,"reasoning":0,"cache":{{"read":0,"write":0}}}}}}}}"#,
                    at * 1_000
                ),
            )
            .unwrap();
        }
        assert_eq!(
            used_in_meter(&conyard_home, "a", now).unwrap(),
            used(1, Some(10), Some(5))
        );
        assert_eq!(
            used_in_meter(&conyard_home, "nobody", now).unwrap(),
            used(0, Some(0), Some(0))
        );
    }

    // Writes one ended (or otherwise) attempt and one event for a task, using SQL.
    fn log(q: &Queue, task: &str, worker: &str, state: &str, at: i64, kind: &str, data: &str) {
        q.db.execute(
            "INSERT OR IGNORE INTO projects (id, path) VALUES (1, '/p')",
            [],
        )
        .unwrap();
        q.db.execute(
            "INSERT OR IGNORE INTO tasks (project_id, source, source_key,
                     contract_json, worker, state, priority, created_at)
                 VALUES (1, 'test', ?1, '{}', ?2, 'queued', 0, ?3)",
            rusqlite::params![task, worker, at],
        )
        .unwrap();
        q.db.execute(
            "INSERT INTO attempts (task_id, n, worker, base_sha, state, lease_token,
                     lease_until, owner_pid, owner_started, started_at)
                 SELECT id, (SELECT COUNT(*) FROM attempts WHERE task_id = tasks.id) + 1,
                        ?2, 'sha', ?3, 't', 0, 1, 'x', ?4
                 FROM tasks WHERE source_key = ?1",
            rusqlite::params![task, worker, state, at],
        )
        .unwrap();
        q.db.execute(
            "INSERT INTO events (task_id, attempt_id, at, kind, data)
                 SELECT t.id, (SELECT MAX(id) FROM attempts WHERE task_id = t.id),
                        ?2, ?3, ?4 FROM tasks t WHERE t.source_key = ?1",
            rusqlite::params![task, at, kind, data],
        )
        .unwrap();
    }

    #[test]
    fn three_failed_tasks_in_a_row_give_three() {
        let (_home, q) = open();
        for task in ["a", "b", "c"] {
            log(&q, task, "w", "ended", 100, "needs_you", "checks failed");
        }
        assert_eq!(q.failed_in_a_row("w", 100).unwrap(), 3);
        assert_eq!(q.failed_in_a_row("nobody", 100).unwrap(), 0);
        for name in ["", "   "] {
            assert!(q.failed_in_a_row(name, 100).is_err());
        }
    }

    #[test]
    fn a_proven_result_starts_the_count_again() {
        let (_home, q) = open();
        log(&q, "a", "w", "ended", 100, "needs_you", "bad");
        log(&q, "b", "w", "ended", 110, "review", "");
        log(&q, "c", "w", "ended", 120, "needs_you", "bad");
        log(&q, "d", "w", "ended", 130, "needs_you", "bad");
        assert_eq!(q.failed_in_a_row("w", 100).unwrap(), 2);
        assert_eq!(q.failed_in_a_row("w", 115).unwrap(), 2);
    }

    #[test]
    fn a_failed_repair_counts() {
        let (_home, q) = open();
        log(&q, "a", "w", "ended", 100, "review", "checks still fail");
        assert_eq!(q.failed_in_a_row("w", 100).unwrap(), 1);
    }

    #[test]
    fn the_same_task_failing_twice_counts_once() {
        let (_home, q) = open();
        log(&q, "a", "w", "ended", 100, "needs_you", "bad");
        log(&q, "b", "w", "ended", 110, "needs_you", "bad");
        log(&q, "a", "w", "ended", 120, "review", "still bad");
        assert_eq!(q.failed_in_a_row("w", 100).unwrap(), 2);
    }

    #[test]
    fn pauses_interruptions_other_workers_and_old_failures_do_not_count() {
        let (_home, q) = open();
        log(&q, "old", "w", "ended", 90, "needs_you", "bad");
        log(&q, "paused", "w", "ended", 100, "queued", "");
        log(&q, "postponed", "w", "ended", 101, "postponed", "wait");
        log(&q, "limited", "w", "ended", 102, "limited", "resting");
        log(&q, "cut", "w", "interrupted", 103, "needs_you", "bad");
        log(&q, "else", "other", "ended", 104, "needs_you", "bad");
        q.db.execute(
            "INSERT INTO events (task_id, attempt_id, at, kind, data)
                 VALUES (1, NULL, 105, 'needs_you', 'bad')",
            [],
        )
        .unwrap();
        log(&q, "a", "w", "ended", 110, "needs_you", "bad");
        log(&q, "b", "w", "ended", 120, "needs_you", "bad");
        assert_eq!(q.failed_in_a_row("w", 100).unwrap(), 2);
    }

    #[test]
    fn switching_on_again_starts_the_failure_count_anew() {
        let (_home, q) = open();
        let t = queue::now();
        log(&q, "a", "w", "ended", t - 30, "needs_you", "bad");
        log(&q, "b", "w", "ended", t - 20, "needs_you", "bad");
        q.set_off("w", "paused").unwrap();
        q.clear_off("w").unwrap();
        assert_eq!(q.limits("w").unwrap().off_why, None);
        let on_since: i64 =
            q.db.query_row(
                "SELECT on_since FROM worker_limits WHERE name = 'w'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!((t..=queue::now()).contains(&on_since));
        assert_eq!(q.failed_in_a_row("w", t - 30).unwrap(), 0);
        log(&q, "c", "w", "ended", t + 10, "needs_you", "bad");
        assert_eq!(q.failed_in_a_row("w", t - 30).unwrap(), 1);
        assert_eq!(q.failed_in_a_row("w", t + 10).unwrap(), 1);
        assert_eq!(q.failed_in_a_row("w", t + 11).unwrap(), 0);
    }

    #[test]
    fn switching_on_a_worker_that_was_not_off_keeps_the_count() {
        let (_home, q) = open();
        let t = queue::now();
        log(&q, "a", "w", "ended", t - 20, "needs_you", "bad");
        log(&q, "b", "w", "ended", t - 10, "needs_you", "bad");
        q.set_budget_requests("w", 10).unwrap();
        q.clear_off("w").unwrap();
        let on_since: Option<i64> =
            q.db.query_row(
                "SELECT on_since FROM worker_limits WHERE name = 'w'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(on_since, None, "clearing off made a switch time");
        assert_eq!(q.limits("w").unwrap().budget_requests, Some(10));
        assert_eq!(q.failed_in_a_row("w", t - 20).unwrap(), 2);
        log(&q, "c", "w", "ended", t + 10, "needs_you", "bad");
        assert_eq!(q.failed_in_a_row("w", t - 20).unwrap(), 3);
        q.clear_off("nobody").unwrap();
        assert_eq!(q.all_limits().unwrap().len(), 1, "clearing made a row");
    }

    #[test]
    fn an_older_database_read_only_gives_the_count_without_an_error() {
        let home = tempfile::tempdir().unwrap();
        let mut db = rusqlite::Connection::open(home.path().join("conyard.db")).unwrap();
        queue::migrate(
            &mut db,
            &queue::MIGRATIONS[..ON_SINCE_SINCE as usize - 1],
            home.path(),
        )
        .unwrap();
        db.execute_batch(
            "INSERT INTO projects (id, path) VALUES (1, '/p');
             INSERT INTO tasks (project_id, source, source_key, contract_json, state, priority, created_at)
             VALUES (1, 'test', 'a', '{}', 'queued', 0, 100);
             INSERT INTO attempts (task_id, n, worker, base_sha, state, lease_token,
                     lease_until, owner_pid, owner_started, started_at)
             VALUES (1, 1, 'w', 'sha', 'ended', 't', 0, 1, 'x', 100);
             INSERT INTO events (task_id, attempt_id, at, kind, data)
             VALUES (1, 1, 100, 'needs_you', 'bad');",
        )
        .unwrap();
        drop(db);
        let q = Queue::open_read_only(home.path()).unwrap();
        assert_eq!(q.failed_in_a_row("w", 100).unwrap(), 1);
    }
}
