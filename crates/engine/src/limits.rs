//! What the user decides about each worker: that it is off, when it ends, and its budget
//! (PLAN section 6). Nothing here chooses a worker; these are only values to read later.

use crate::queue::Queue;
use rusqlite::{OptionalExtension, Row, params, types::Value};

/// The limits of one worker. Each value stands on its own; `None` means no limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Limits {
    /// Why the worker is turned off, or `None` while it is on.
    pub off_why: Option<String>,
    /// Unix seconds after which the worker ends, when set.
    pub ends_at: Option<i64>,
    /// Most requests it may make, when set.
    pub budget_requests: Option<u64>,
    /// Most tokens it may use, when set.
    pub budget_tokens: Option<u64>,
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
    })
}

impl Queue {
    /// The limits of one worker; an unknown worker has none.
    pub fn limits(&self, worker: &str) -> Result<Limits, String> {
        check_name(worker)?;
        self.db
            .query_row(
                "SELECT off_why, ends_at, budget_requests, budget_tokens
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
                "SELECT off_why, ends_at, budget_requests, budget_tokens, name
                 FROM worker_limits ORDER BY name",
            )
            .map_err(text)?;
        let rows = q
            .query_map([], |r| Ok((r.get(4)?, row(r)?)))
            .map_err(text)?;
        rows.collect::<Result<_, _>>().map_err(text)
    }

    /// Turns a worker off with the reason to show the user.
    pub fn set_off(&self, worker: &str, why: &str) -> Result<(), String> {
        self.set(worker, "off_why", Value::Text(why.into()))
    }

    /// Turns a worker back on.
    pub fn clear_off(&self, worker: &str) -> Result<(), String> {
        self.set(worker, "off_why", Value::Null)
    }

    /// Sets the time after which the worker ends.
    pub fn set_ends_at(&self, worker: &str, at: i64) -> Result<(), String> {
        self.set(worker, "ends_at", Value::from(at))
    }

    /// Removes the end date.
    pub fn clear_ends_at(&self, worker: &str) -> Result<(), String> {
        self.set(worker, "ends_at", Value::Null)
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
}
