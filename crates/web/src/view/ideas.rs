//! The ideas checklist: open in their order, then planned, then done folded away.
//! Pure view model from `&[ideas::Idea]`; templates do the escaping.

use conyard_engine::ideas::{Idea, IdeaState};

pub const EMPTY: &str = "No ideas yet — write the first one.";
/// Same limit the engine enforces when an idea is added.
pub const MAX_TEXT: usize = 2000;
const DAY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub text: String,
    /// Unix second for `<time data-unix>`.
    pub date: i64,
    /// Plain UTC date shown without JavaScript.
    pub label: String,
    /// `open`, `planned` or `done`, for `data-state`.
    pub state: &'static str,
    /// Where the checkbox form posts to toggle the idea.
    pub action: String,
    /// Accessible button name; the button itself shows only a tick.
    pub name: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ideas {
    pub open: Vec<Row>,
    pub planned: Vec<Row>,
    pub done: Vec<Row>,
    pub empty: &'static str,
    pub max_text: usize,
}

/// Three groups in the order open, planned, done; each keeps the input order.
pub fn ideas(list: &[Idea]) -> Ideas {
    let mut view = Ideas {
        open: Vec::new(),
        planned: Vec::new(),
        done: Vec::new(),
        empty: EMPTY,
        max_text: MAX_TEXT,
    };
    for idea in list {
        let row = row(idea);
        match idea.state {
            IdeaState::Open => view.open.push(row),
            IdeaState::Planned => view.planned.push(row),
            IdeaState::Done => view.done.push(row),
        }
    }
    view
}

fn row(idea: &Idea) -> Row {
    let done = idea.state == IdeaState::Done;
    let action = if done {
        format!("/ideas/{}/open", idea.id)
    } else {
        format!("/ideas/{}/done", idea.id)
    };
    let name = if done {
        format!("Reopen idea #{}", idea.id)
    } else {
        format!("Mark idea #{} as done", idea.id)
    };
    Row {
        id: idea.id,
        text: idea.text.clone(),
        date: idea.date,
        label: day_label(idea.date),
        state: idea.state.name(),
        action,
        name,
        done,
    }
}

/// Plain UTC date of a unix second, without a date library (as in `view::archive`).
fn day_label(unix: i64) -> String {
    let z = unix.div_euclid(DAY) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{:02}-{:02}", m, doy - (153 * mp + 2) / 5 + 1)
}
