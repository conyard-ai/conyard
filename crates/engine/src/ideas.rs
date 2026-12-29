//! Ideas the user notes down for later, in an order they choose.
//! Ideas are separate from tasks and never change a task's state.

use crate::queue::Queue;
use rusqlite::params;
use std::time::{SystemTime, UNIX_EPOCH};

/// A text longer than this would drown the board.
const MAX_TEXT: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdeaState {
    Open,
    Planned,
    Done,
}

impl IdeaState {
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Planned => "planned",
            Self::Done => "done",
        }
    }

    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "open" => Ok(Self::Open),
            "planned" => Ok(Self::Planned),
            "done" => Ok(Self::Done),
            _ => Err(format!("the database holds an unknown idea state: {name}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idea {
    pub id: i64,
    pub text: String,
    /// Unix second when the idea was added.
    pub date: i64,
    pub position: i64,
    pub state: IdeaState,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("the idea database failed: {e}")
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn clean(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() {
        Err("an idea cannot be empty".into())
    } else if text.chars().count() > MAX_TEXT {
        Err(format!("an idea cannot be over {MAX_TEXT} characters"))
    } else {
        Ok(text)
    }
}

fn no_idea(id: i64) -> String {
    format!("there is no idea #{id}")
}

impl Queue {
    /// Adds a new idea in the open state, last in the order.
    pub fn add_idea(&self, text: &str) -> Result<i64, String> {
        let text = clean(text)?;
        let position: i64 = self
            .db
            .query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM ideas",
                [],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        self.db
            .execute(
                "INSERT INTO ideas (text, date, position, state) VALUES (?1, ?2, ?3, 'open')",
                params![text, now(), position],
            )
            .map_err(db_err)?;
        Ok(self.db.last_insert_rowid())
    }

    /// Every idea, in the order the user chose.
    pub fn list_ideas(&self) -> Result<Vec<Idea>, String> {
        let mut stmt = self
            .db
            .prepare("SELECT id, text, date, position, state FROM ideas ORDER BY position, id")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(db_err)?;
        let mut ideas = Vec::new();
        for row in rows {
            let (id, text, date, position, state): (i64, String, i64, i64, String) =
                row.map_err(db_err)?;
            ideas.push(Idea {
                id,
                text,
                date,
                position,
                state: IdeaState::parse(&state)?,
            });
        }
        Ok(ideas)
    }

    pub fn change_idea_text(&self, id: i64, text: &str) -> Result<(), String> {
        let text = clean(text)?;
        let n = self
            .db
            .execute(
                "UPDATE ideas SET text = ?1 WHERE id = ?2",
                params![text, id],
            )
            .map_err(db_err)?;
        if n == 0 { Err(no_idea(id)) } else { Ok(()) }
    }

    pub fn change_idea_state(&self, id: i64, to: IdeaState) -> Result<(), String> {
        let n = self
            .db
            .execute(
                "UPDATE ideas SET state = ?1 WHERE id = ?2",
                params![to.name(), id],
            )
            .map_err(db_err)?;
        if n == 0 { Err(no_idea(id)) } else { Ok(()) }
    }

    /// Puts one idea directly before another and keeps the other order intact.
    pub fn move_idea_before(&mut self, id: i64, before: i64) -> Result<(), String> {
        let mut ideas = self.list_ideas()?;
        let from = ideas
            .iter()
            .position(|i| i.id == id)
            .ok_or_else(|| no_idea(id))?;
        let at = ideas
            .iter()
            .position(|i| i.id == before)
            .ok_or_else(|| no_idea(before))?;
        if from == at {
            return Ok(());
        }
        let idea = ideas.remove(from);
        let at = ideas.iter().position(|i| i.id == before).unwrap();
        ideas.insert(at, idea);
        self.order_ideas(&ideas.iter().map(|i| i.id).collect::<Vec<_>>())
    }

    pub fn remove_idea(&mut self, id: i64) -> Result<(), String> {
        let n = self
            .db
            .execute("DELETE FROM ideas WHERE id = ?1", params![id])
            .map_err(db_err)?;
        if n == 0 {
            return Err(no_idea(id));
        }
        let ids: Vec<i64> = self.list_ideas()?.iter().map(|i| i.id).collect();
        self.order_ideas(&ids)
    }

    fn order_ideas(&mut self, ids: &[i64]) -> Result<(), String> {
        let tx = self.db.transaction().map_err(db_err)?;
        for (n, id) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE ideas SET position = ?1 WHERE id = ?2",
                params![n as i64 + 1, id],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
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

    fn texts(q: &Queue) -> Vec<String> {
        q.list_ideas()
            .unwrap()
            .into_iter()
            .map(|i| i.text)
            .collect()
    }

    #[test]
    fn new_ideas_come_last_with_a_date_and_an_open_state() {
        let (_home, q) = open();
        let a = q.add_idea("first").unwrap();
        let b = q.add_idea("second").unwrap();
        assert!(b > a);
        let ideas = q.list_ideas().unwrap();
        assert_eq!(ideas.len(), 2);
        assert_eq!(
            (ideas[0].id, ideas[0].text.as_str(), ideas[0].position),
            (a, "first", 1)
        );
        assert_eq!(ideas[0].state, IdeaState::Open);
        assert!(ideas[0].date > 0);
        assert_eq!((ideas[1].id, ideas[1].position), (b, 2));
    }

    #[test]
    fn the_text_of_an_idea_can_change() {
        let (_home, q) = open();
        let a = q.add_idea("first").unwrap();
        q.add_idea("second").unwrap();
        q.change_idea_text(a, "rewritten").unwrap();
        assert_eq!(texts(&q), ["rewritten", "second"]);
    }

    #[test]
    fn the_state_of_an_idea_can_change() {
        let (_home, q) = open();
        let a = q.add_idea("an idea").unwrap();
        for state in [IdeaState::Planned, IdeaState::Done, IdeaState::Open] {
            q.change_idea_state(a, state).unwrap();
            assert_eq!(q.list_ideas().unwrap()[0].state, state);
        }
    }

    #[test]
    fn moving_an_idea_before_another_changes_only_their_order() {
        let (_home, mut q) = open();
        let a = q.add_idea("a").unwrap();
        let b = q.add_idea("b").unwrap();
        let c = q.add_idea("c").unwrap();
        let d = q.add_idea("d").unwrap();
        q.move_idea_before(d, b).unwrap();
        assert_eq!(texts(&q), ["a", "d", "b", "c"]);
        q.move_idea_before(b, a).unwrap();
        assert_eq!(texts(&q), ["b", "a", "d", "c"]);
        let ideas = q.list_ideas().unwrap();
        assert_eq!(ideas.iter().map(|i| i.id).collect::<Vec<_>>(), [b, a, d, c]);
        assert_eq!(
            ideas.iter().map(|i| i.position).collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
    }

    #[test]
    fn removing_an_idea_keeps_the_rest_in_order() {
        let (_home, mut q) = open();
        let a = q.add_idea("a").unwrap();
        let b = q.add_idea("b").unwrap();
        let c = q.add_idea("c").unwrap();
        q.remove_idea(b).unwrap();
        let ideas = q.list_ideas().unwrap();
        assert_eq!(ideas.iter().map(|i| i.id).collect::<Vec<_>>(), [a, c]);
        assert_eq!(ideas.iter().map(|i| i.position).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn empty_and_too_long_texts_are_refused() {
        let (_home, q) = open();
        let long = "x".repeat(MAX_TEXT);
        let id = q.add_idea(&long).unwrap();
        for bad in ["", "   ", &"x".repeat(MAX_TEXT + 1)] {
            let err = q.add_idea(bad).unwrap_err();
            assert!(
                err.contains("empty") || err.contains("2000"),
                "unclear: {err}"
            );
            assert!(q.change_idea_text(id, bad).is_err());
        }
        assert!(q.add_idea("").unwrap_err().contains("empty"));
        assert!(
            q.add_idea(&"x".repeat(MAX_TEXT + 1))
                .unwrap_err()
                .contains("2000")
        );
        assert_eq!(q.list_ideas().unwrap()[0].text, long);
    }

    #[test]
    fn unknown_idea_numbers_are_refused() {
        let (_home, mut q) = open();
        let a = q.add_idea("a").unwrap();
        let unknown = a + 99;
        for err in [
            q.change_idea_text(unknown, "x").unwrap_err(),
            q.change_idea_state(unknown, IdeaState::Done).unwrap_err(),
            q.move_idea_before(unknown, a).unwrap_err(),
            q.move_idea_before(a, unknown).unwrap_err(),
            q.remove_idea(unknown).unwrap_err(),
        ] {
            assert!(err.contains(&format!("#{unknown}")), "{err}");
        }
        assert_eq!(texts(&q), ["a"]);
    }
}
