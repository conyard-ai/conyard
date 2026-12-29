//! The archive: every finished task, newest first, grouped by day (docs/UI.md).
//! Pure view model from an Overview; templates do the escaping.

use crate::view::{card, parts};
use conyard_engine::{overview, queue};
use std::cmp::Reverse;

pub const EMPTY: &str = "Nothing is finished yet.";
const DAY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub number: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub goal: String,
    pub area: Option<String>,
    pub worker: Option<String>,
    pub took: Option<String>,
    pub badge: parts::Badge<'static>,
    pub pull_request: Option<PullRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    /// Start of this UTC day, for `<time data-unix>`.
    pub unix: i64,
    /// Plain date shown when JavaScript is off.
    pub label: String,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    pub days: Vec<Day>,
    pub empty: &'static str,
}

/// All merged, rejected and cancelled cards, newest first, grouped by day.
pub fn archive(data: &overview::Overview) -> Archive {
    let mut finished: Vec<&overview::Card> = data
        .cards
        .iter()
        .filter(|c| {
            matches!(
                c.state,
                queue::State::Merged | queue::State::Rejected | queue::State::Cancelled
            )
        })
        .collect();
    finished.sort_by_key(|c| Reverse((c.changed_at, c.id)));
    let mut days: Vec<Day> = Vec::new();
    for c in finished {
        let unix = c.changed_at.div_euclid(DAY) * DAY;
        let day = match days.last_mut() {
            Some(day) if day.unix == unix => day,
            _ => {
                days.push(Day {
                    unix,
                    label: day_label(unix),
                    rows: Vec::new(),
                });
                days.last_mut().unwrap()
            }
        };
        day.rows.push(row(c));
    }
    Archive { days, empty: EMPTY }
}

fn row(c: &overview::Card) -> Row {
    let (area, _) = card::sort_labels(&c.labels);
    Row {
        id: c.id,
        goal: c.goal.clone(),
        area,
        worker: c.worker.clone(),
        took: c.took.map(card::format_time),
        badge: parts::state_badge(c.state),
        pull_request: pull_request(&c.pull_request),
    }
}

/// Only `https://github.com/` pull request links, with their number in the text.
fn pull_request(url: &Option<String>) -> Option<PullRequest> {
    let url = url.as_deref()?;
    let number = url
        .split('/')
        .rev()
        .find(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))?;
    url.starts_with("https://github.com/").then(|| PullRequest {
        number: number.to_string(),
        url: url.to_string(),
    })
}

/// Plain UTC date of a unix day start, without a date library.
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
