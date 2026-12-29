//! Which provider keys exist, without the keys themselves (PLAN section 4).
//! Only the name, provider, last four characters and dates are kept here.

use rusqlite::{Connection, OptionalExtension, params};
use std::time::{SystemTime, UNIX_EPOCH};

/// What the database remembers about one provider key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub name: String,
    pub provider: String,
    pub last4: String,
    pub created_at: i64,
    pub replaced_at: Option<i64>,
}

fn text(e: rusqlite::Error) -> String {
    format!("the task database failed: {e}")
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// Refuses anything longer than four characters without repeating the value.
fn check_last4(last4: &str) -> Result<(), String> {
    if last4.chars().count() > 4 {
        return Err("the last part of a key must be at most four characters".into());
    }
    Ok(())
}

const SELECT: &str = "SELECT name, provider, last4, created_at, replaced_at FROM provider_keys";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Known> {
    Ok(Known {
        name: r.get(0)?,
        provider: r.get(1)?,
        last4: r.get(2)?,
        created_at: r.get(3)?,
        replaced_at: r.get(4)?,
    })
}

/// Records one provider key by name; never accepts the key itself.
pub fn add(db: &Connection, name: &str, provider: &str, last4: &str) -> Result<Known, String> {
    check_last4(last4)?;
    if find(db, name)?.is_some() {
        return Err(format!("a key named {name} is already known"));
    }
    let known = Known {
        name: name.into(),
        provider: provider.into(),
        last4: last4.into(),
        created_at: now(),
        replaced_at: None,
    };
    db.execute(
        "INSERT INTO provider_keys (name, provider, last4, created_at, replaced_at)
         VALUES (?1, ?2, ?3, ?4, NULL)",
        params![known.name, known.provider, known.last4, known.created_at],
    )
    .map_err(text)?;
    Ok(known)
}

/// Lists the known keys by name.
pub fn list(db: &Connection) -> Result<Vec<Known>, String> {
    let mut q = db
        .prepare(&format!("{SELECT} ORDER BY name"))
        .map_err(text)?;
    q.query_map([], row)
        .map_err(text)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(text)
}

/// Looks up one known key by name.
pub fn find(db: &Connection, name: &str) -> Result<Option<Known>, String> {
    db.query_row(&format!("{SELECT} WHERE name = ?1"), params![name], row)
        .optional()
        .map_err(text)
}

/// The one key of this provider. Several are an error, because a guess could spend the wrong one.
pub fn of_provider(db: &Connection, provider: &str) -> Result<Option<Known>, String> {
    let mut found = list(db)?;
    found.retain(|k| k.provider == provider);
    if found.len() > 1 {
        let names: Vec<&str> = found.iter().map(|k| k.name.as_str()).collect();
        return Err(format!(
            "{provider} has several keys: {}. Keep only one of them for now",
            names.join(", ")
        ));
    }
    Ok(found.pop())
}

/// Marks a known key as replaced, keeping only the new last four characters.
pub fn replace(db: &Connection, name: &str, last4: &str) -> Result<Known, String> {
    check_last4(last4)?;
    let replaced_at = now();
    let count = db
        .execute(
            "UPDATE provider_keys SET last4 = ?1, replaced_at = ?2 WHERE name = ?3",
            params![last4, replaced_at, name],
        )
        .map_err(text)?;
    if count == 0 {
        return Err(format!("no key named {name} is known"));
    }
    find(db, name)?.ok_or_else(|| format!("no key named {name} is known"))
}

/// Forgets one known key by name.
pub fn remove(db: &Connection, name: &str) -> Result<(), String> {
    let count = db
        .execute("DELETE FROM provider_keys WHERE name = ?1", params![name])
        .map_err(text)?;
    if count == 0 {
        return Err(format!("no key named {name} is known"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE provider_keys (
                 name TEXT NOT NULL UNIQUE,
                 provider TEXT NOT NULL,
                 last4 TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 replaced_at INTEGER
             );",
        )
        .unwrap();
        db
    }

    #[test]
    fn add_list_replace_and_remove() {
        let db = db();
        let first = add(&db, "zeta", "acme", "ab12").unwrap();
        assert_eq!(
            (first.provider.as_str(), first.last4.as_str()),
            ("acme", "ab12")
        );
        assert!(first.created_at > 0 && first.replaced_at.is_none());
        let second = add(&db, "alpha", "other", "xy!?").unwrap();
        let names: Vec<_> = list(&db).unwrap().iter().map(|k| k.name.clone()).collect();
        assert_eq!(names, ["alpha", "zeta"]);
        let replaced = replace(&db, "zeta", "cd34").unwrap();
        assert_eq!(replaced.last4, "cd34");
        assert_eq!(replaced.created_at, first.created_at);
        assert!(
            replaced
                .replaced_at
                .is_some_and(|at| at >= first.created_at)
        );
        assert_eq!(find(&db, "zeta").unwrap(), Some(replaced));
        remove(&db, "zeta").unwrap();
        assert_eq!(find(&db, "zeta").unwrap(), None);
        assert_eq!(find(&db, "alpha").unwrap(), Some(second));
    }

    #[test]
    fn a_name_is_used_once() {
        let db = db();
        add(&db, "work", "acme", "ab12").unwrap();
        let why = add(&db, "work", "other", "cd34").unwrap_err();
        assert!(why.contains("already known"), "{why}");
        assert_eq!(find(&db, "work").unwrap().unwrap().provider, "acme");
    }

    #[test]
    fn a_provider_gets_only_its_own_key_and_never_a_guess() {
        let db = db();
        assert_eq!(of_provider(&db, "acme").unwrap(), None);
        add(&db, "one", "acme", "ab12").unwrap();
        add(&db, "two", "other", "cd34").unwrap();
        assert_eq!(of_provider(&db, "acme").unwrap().unwrap().name, "one");
        assert_eq!(of_provider(&db, "acm").unwrap(), None);
        add(&db, "three", "acme", "ef56").unwrap();
        let why = of_provider(&db, "acme").unwrap_err();
        assert!(why.contains("one, three") && !why.contains("two"), "{why}");
    }

    #[test]
    fn a_missing_name_is_refused() {
        let db = db();
        assert!(find(&db, "gone").unwrap().is_none());
        assert!(
            replace(&db, "gone", "ab12")
                .unwrap_err()
                .contains("no key named")
        );
        assert!(remove(&db, "gone").unwrap_err().contains("no key named"));
    }

    #[test]
    fn a_value_longer_than_four_characters_is_refused_without_repeating_it() {
        let db = db();
        let long = "1234567890";
        let why = add(&db, "work", "acme", long).unwrap_err();
        assert!(why.contains("at most four"), "{why}");
        assert!(!why.contains(long), "{why}");
        assert!(find(&db, "work").unwrap().is_none());
        add(&db, "work", "acme", "ab12").unwrap();
        let why = replace(&db, "work", long).unwrap_err();
        assert!(why.contains("at most four"), "{why}");
        assert!(!why.contains(long), "{why}");
        assert_eq!(find(&db, "work").unwrap().unwrap().last4, "ab12");
    }
}
