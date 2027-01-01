//! The task panel: header, contract, attempts, checks, diff and log (docs/UI.md).
//! Pure view models from `story::Story`; templates do the escaping.

use crate::view::{build, checks, code_review, diff, parts};
use askama::Template;
use conyard_engine::{
    grades::{self, Grade},
    queue::State,
    story::{Explanation, Kind, Story, explain},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filter {
    pub key: &'static str,
    pub name: &'static str,
}

pub const FILTERS: [Filter; 4] = [
    Filter {
        key: "all",
        name: "All",
    },
    Filter {
        key: "step",
        name: "Steps",
    },
    Filter {
        key: "check",
        name: "Checks",
    },
    Filter {
        key: "decision",
        name: "Decisions",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Time {
    /// Recorded unix second, for the `data-unix` attribute.
    pub unix: i64,
    /// Clock time of day, UTC, from a recorded unix second.
    pub clock: String,
    /// Time since the task's first recorded start.
    pub since: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptView {
    pub number: i64,
    pub worker: String,
    pub started: Time,
    pub ended: Option<Time>,
    pub tokens: String,
    pub reason: Option<String>,
    pub flags: Vec<String>,
    pub logs_removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub at: i64,
    pub clock: String,
    pub since: String,
    pub attempt: Option<i64>,
    pub kind_key: &'static str,
    pub kind_label: &'static str,
    pub text: String,
}

/// One row of the report card: area, grade as a word, and its evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportRow {
    pub area: &'static str,
    pub grade: &'static str,
    /// An existing tag tone of the page; the grade is always a word too.
    pub tone: &'static str,
    pub evidence: String,
}

/// The report card of the newest attempt that has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The worst grade and the number of areas not checked, on one line.
    pub line: String,
    pub rows: Vec<ReportRow>,
}

#[derive(Debug, Clone)]
pub struct Panel {
    pub id: i64,
    pub goal: String,
    pub priority: i64,
    pub project: String,
    pub issue: Option<u64>,
    pub state: &'static str,
    pub label: &'static str,
    pub tone: &'static str,
    pub reason: Option<String>,
    /// Plain explanation shown first when the task is waiting for the user.
    pub explanation: Option<Explanation>,
    /// First line of the recorded reason, shown in small text under the explanation.
    pub reason_line: Option<String>,
    /// Which buttons to offer. The queue decides again when one is pressed.
    pub can_retry: bool,
    pub can_cancel: bool,
    pub running: bool,
    /// The contract is folded away only while the task is stopped.
    pub contract_open: bool,
    pub done_when: String,
    pub paths: Vec<String>,
    pub not: Vec<String>,
    pub worker: Option<String>,
    pub local: Option<bool>,
    pub pull_request_url: Option<String>,
    pub started: Option<Time>,
    pub ended: Option<Time>,
    pub note: Option<String>,
    pub attempts: Vec<AttemptView>,
    /// Nothing when no attempt has a card; then the section is left out.
    pub report: Option<Report>,
    pub code_review: Option<code_review::Section>,
    pub checks: Vec<checks::CheckView>,
    pub diff: diff::Diff,
    pub entries: Vec<LogEntry>,
    pub filters: [Filter; 4],
}

pub(crate) fn base(story: &Story) -> i64 {
    story
        .attempts
        .first()
        .map(|a| a.started)
        .or_else(|| story.entries.first().map(|e| e.at))
        .unwrap_or(0)
}

fn clock(at: i64) -> String {
    let secs = at.rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02} UTC",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

fn since(at: i64, base: i64) -> String {
    let d = at.saturating_sub(base).max(0);
    format!("+{}m {:02}s", d / 60, d % 60)
}

pub(crate) fn time(at: i64, base: i64) -> Time {
    Time {
        unix: at,
        clock: clock(at),
        since: since(at, base),
    }
}

fn kind_parts(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Decision => ("decision", "Decision"),
        Kind::Step => ("step", "Step"),
        Kind::Check => ("check", "Check"),
        Kind::Link => ("link", "Link"),
    }
}

/// The only outside address a page may link to. Nothing is loaded from it.
fn github(url: &Option<String>) -> Option<String> {
    let url = url.as_deref()?;
    url.starts_with("https://github.com/").then(|| url.into())
}

/// `explain` puts `ID` only inside the commands it suggests; fill in this task's number.
fn stopped_explanation(story: &Story) -> Option<Explanation> {
    (story.state == State::NeedsYou).then(|| {
        let e = explain(story.reason.as_deref().unwrap_or(""));
        let id = story.id.to_string();
        Explanation {
            what: e.what.replace("ID", &id),
            cause: e.cause.replace("ID", &id),
            next: e.next.replace("ID", &id),
        }
    })
}

fn tone(grade: Grade) -> &'static str {
    match grade {
        Grade::Proven => "ok",
        Grade::Weak => "flag",
        Grade::Failed => "bad",
        Grade::NotChecked => "muted",
    }
}

/// The card of the newest attempt that has one; a task without one shows nothing.
fn report(story: &Story) -> Option<Report> {
    let (attempt, entries) = story
        .attempts
        .iter()
        .rev()
        .find_map(|a| Some((a.number, a.card.as_ref()?)))?;
    let (worst, not_checked) = grades::summary(entries);
    let areas = if not_checked == 1 {
        "1 area not checked".to_string()
    } else {
        format!("{not_checked} areas not checked")
    };
    let mut line = format!(
        "Worst grade: {} · {areas}",
        worst.map_or("none", Grade::name)
    );
    // A later attempt without a card must not seem to have these grades.
    if story.attempts.last().is_some_and(|a| a.number != attempt) {
        line += &format!(" · from attempt {attempt}, not from the newest one");
    }
    let rows = entries
        .iter()
        .map(|e| ReportRow {
            area: e.area.name(),
            grade: e.grade.name(),
            tone: tone(e.grade),
            evidence: e.evidence.clone(),
        })
        .collect();
    Some(Report { line, rows })
}

fn model(story: &Story) -> Panel {
    let base = base(story);
    let state = story.state;
    let attempts = story
        .attempts
        .iter()
        .map(|a| AttemptView {
            number: a.number,
            worker: a.worker.clone(),
            started: time(a.started, base),
            ended: a.ended.map(|at| time(at, base)),
            tokens: format!("{} tokens in · {} tokens out", a.tokens_in, a.tokens_out),
            reason: a.result_reason.clone(),
            flags: a.flags.clone(),
            logs_removed: a.logs_removed,
        })
        .collect();
    let entries = story
        .entries
        .iter()
        .map(|e| {
            let (kind_key, kind_label) = kind_parts(e.kind);
            LogEntry {
                at: e.at,
                clock: clock(e.at),
                since: since(e.at, base),
                attempt: e.attempt,
                kind_key,
                kind_label,
                text: e.text.clone(),
            }
        })
        .collect();
    Panel {
        id: story.id,
        goal: story.goal.clone(),
        priority: story.priority,
        project: story.project.clone(),
        issue: story.issue,
        state: state.name(),
        label: parts::state_label(state),
        tone: parts::state_tone(state),
        reason: story.reason.clone(),
        explanation: stopped_explanation(story),
        reason_line: story
            .reason
            .as_deref()
            .map(|r| r.trim().lines().next().unwrap_or("").to_string()),
        can_retry: state == State::NeedsYou,
        can_cancel: matches!(
            state,
            State::Queued | State::Running | State::Checking | State::NeedsYou
        ),
        running: matches!(state, State::Running | State::Checking),
        contract_open: state != State::NeedsYou,
        done_when: story.done_when.clone(),
        paths: story.paths.clone(),
        not: story.not.clone(),
        worker: story.worker.clone(),
        local: story.local,
        pull_request_url: github(&story.pull_request),
        started: story.attempts.first().map(|a| time(a.started, base)),
        ended: story
            .attempts
            .iter()
            .rev()
            .find_map(|a| a.ended)
            .map(|at| time(at, base)),
        note: story.note.clone(),
        attempts,
        report: report(story),
        code_review: code_review::section(story),
        checks: checks::from_story(story),
        diff: diff::from_patch(story.patch.as_deref().unwrap_or("")),
        entries,
        filters: FILTERS,
    }
}

#[derive(Template)]
#[template(path = "panel.html")]
struct Page<'a> {
    panel: &'a Panel,
    build: &'static str,
}

#[derive(Template)]
#[template(path = "parts/panel_live.html")]
struct Live<'a> {
    panel: &'a Panel,
    build: &'static str,
}

#[derive(Template)]
#[template(path = "not_found.html")]
struct NotFound;

#[derive(Template)]
#[template(path = "refused.html")]
struct Refused<'a> {
    id: i64,
    why: &'a str,
}

/// Says in the words of the queue why a button did nothing.
pub fn refused(id: i64, why: &str) -> Result<String, String> {
    Refused { id, why }
        .render()
        .map_err(|e| format!("cannot render the answer: {e}"))
}

/// The whole panel page, for a normal browser load.
pub fn page(story: &Story) -> Result<String, String> {
    let panel = model(story);
    Page {
        panel: &panel,
        build: build::panel_build(),
    }
    .render()
    .map_err(|e| format!("cannot render the task panel: {e}"))
}

/// Only the contents of `#live-story`, for a live update.
pub fn live(story: &Story) -> Result<String, String> {
    let panel = model(story);
    Live {
        panel: &panel,
        build: build::panel_build(),
    }
    .render()
    .map_err(|e| format!("cannot render the live task panel: {e}"))
}

/// A plain 404 page for an unknown or badly written task id.
pub fn not_found() -> Result<String, String> {
    NotFound
        .render()
        .map_err(|e| format!("cannot render the not found page: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use conyard_engine::story::{Attempt, Check, Entry, Step};

    fn story() -> Story {
        Story {
            id: 311,
            goal: "Fix <script>alert(1)</script> tax".into(),
            done_when: "totals match".into(),
            paths: vec!["src/tax.rs".into()],
            not: vec![".conyard/**".into()],
            state: conyard_engine::queue::State::Running,
            reason: None,
            priority: 0,
            project: "demo-shop".into(),
            issue: Some(113),
            worker: Some("local-w".into()),
            local: Some(true),
            pull_request: Some("https://github.com/o/r/pull/404".into()),
            patch: Some("--- a/src/tax.rs\n+++ b/src/tax.rs\n@@ -1 +1 @@\n-x\n+y\n".into()),
            attempts: vec![Attempt {
                number: 1,
                worker: "local-w".into(),
                started: 36_000,
                ended: Some(36_134),
                tokens_in: 120,
                tokens_out: 30,
                result_reason: Some("checks failed".into()),
                flags: vec!["deleted lines".into()],
                checks: vec![Check {
                    command: "cargo test --lib".into(),
                    passed: true,
                    ended: "exit code 0".into(),
                    output: "test ok".into(),
                }],
                steps: vec![Step {
                    at: 36_100,
                    text: "edit src/tax.rs".into(),
                }],
                card: None,
                logs_removed: false,
            }],
            entries: vec![
                Entry {
                    at: 36_000,
                    attempt: Some(1),
                    kind: Kind::Decision,
                    text: "Running".into(),
                },
                Entry {
                    at: 36_100,
                    attempt: Some(1),
                    kind: Kind::Step,
                    text: "edit src/tax.rs".into(),
                },
                Entry {
                    at: 36_134,
                    attempt: Some(1),
                    kind: Kind::Check,
                    text: "cargo test --lib — passed [exit code 0]".into(),
                },
                Entry {
                    at: 36_200,
                    attempt: None,
                    kind: Kind::Link,
                    text: "Pull request: https://github.com/o/r/pull/404".into(),
                },
            ],
            note: None,
            code_review: Default::default(),
        }
    }

    #[test]
    fn clock_and_since_times_are_stable() {
        assert_eq!(clock(36_000), "10:00:00 UTC");
        assert_eq!(since(36_134, 36_000), "+2m 14s");
        let t = time(36_134, 36_000);
        assert_eq!(
            (t.clock.as_str(), t.since.as_str()),
            ("10:02:14 UTC", "+2m 14s")
        );
        assert_eq!(since(i64::MIN, 100), "+0m 00s");
    }

    #[test]
    fn the_full_page_has_contract_checks_diff_log_and_escapes_text() {
        let html = page(&story()).unwrap();
        assert!(html.contains("Conyard — task #311"));
        assert!(html.contains("data-events=\"/tasks/311/events\""));
        assert!(html.contains("<details"));
        assert!(html.contains("cargo test --lib"));
        assert!(html.contains("+y"));
        assert!(html.contains("data-kind=\"step\""));
        assert!(html.contains("data-kind=\"check\""));
        assert!(html.contains("data-kind=\"decision\""));
        assert!(html.contains("data-kind=\"link\""));
        assert!(html.contains("10:00:00 UTC"));
        assert!(html.contains("+2m 14s"));
        assert!(html.contains("Fix &#60;script&#62;alert(1)&#60;/script&#62; tax"));
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("/assets/panel.css") && html.contains("/assets/panel.js"));
        assert!(!html.contains("<style") && !html.contains("style=") && !html.contains("<script>"));
        assert!(html.contains("Back to board") && html.contains("href=\"/\""));
    }

    #[test]
    fn live_is_only_the_story_body_and_matches_the_page() {
        let s = story();
        let all = page(&s).unwrap();
        let part = live(&s).unwrap();
        assert!(!part.contains("<html") && !part.contains("<header"));
        assert!(!part.contains("id=\"live-story\""));
        assert!(all.contains(&part));
    }
}
