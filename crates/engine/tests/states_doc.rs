//! Keeps the table of states in docs/GUIDE.md in step with `queue::State`.

use std::{collections::BTreeMap, path::Path};

use conyard_engine::queue::State;

/// Every state as `State::name` writes it. The match has no catch-all arm,
/// so a new state does not compile until somebody adds its name here.
fn state_names() -> Vec<&'static str> {
    let states = [
        State::Proposed,
        State::Queued,
        State::Running,
        State::Checking,
        State::Review,
        State::Merged,
        State::Rejected,
        State::NeedsYou,
        State::Cancelled,
    ];
    states
        .iter()
        .map(|state| {
            let name = match state {
                State::Proposed => "proposed",
                State::Queued => "queued",
                State::Running => "running",
                State::Checking => "checking",
                State::Review => "review",
                State::Merged => "merged",
                State::Rejected => "rejected",
                State::NeedsYou => "needs_you",
                State::Cancelled => "cancelled",
            };
            assert_eq!(state.name(), name, "State::name and the test differ");
            name
        })
        .collect()
}

/// The backticked names in the first column of the table in `## The states of a task`.
fn rows(page: &str) -> Vec<String> {
    let after = page
        .split_once("## The states of a task\n")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("no `## The states of a task` section"));
    let section = after.split("\n## ").next().unwrap_or(after);
    section
        .lines()
        .filter(|l| l.starts_with('|'))
        .filter_map(|l| l.split('|').nth(1))
        .map(str::trim)
        .filter_map(|cell| cell.strip_prefix('`').and_then(|c| c.strip_suffix('`')))
        .map(str::to_owned)
        .collect()
}

/// Checks that every state has exactly one row and no row names a state that does not exist.
fn compare(page: &str) -> Result<(), String> {
    let known = state_names();
    let mut counts = BTreeMap::new();
    for row in rows(page) {
        *counts.entry(row).or_default() += 1;
    }
    let wrong: Vec<_> = known
        .iter()
        .filter_map(|s| {
            let n = counts.remove(*s).unwrap_or(0);
            (n != 1).then_some((*s, n))
        })
        .collect();
    let unknown: Vec<_> = counts.into_keys().collect();
    if wrong.is_empty() && unknown.is_empty() {
        return Ok(());
    }
    Err(format!(
        "docs/GUIDE.md does not match `State`: missing or repeated rows {wrong:?}, unknown rows {unknown:?}"
    ))
}

#[test]
fn the_guide_has_one_row_for_every_state_and_no_other_row() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/GUIDE.md");
    let page =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path:?}: {e}"));
    compare(&page).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_missing_and_an_unknown_state_are_both_named() {
    let mut text = String::from(
        "## The states of a task\n\n| State | Meaning | What comes next |\n|---|---|---|\n",
    );
    for name in state_names().into_iter().filter(|s| *s != "queued") {
        text.push_str(&format!("| `{name}` | ... | ... |\n"));
    }
    text.push_str("| `made_up` | ... | ... |\n\n## 1. Idea\n");
    let message = compare(&text).unwrap_err();
    assert!(message.contains("queued"), "{message}");
    assert!(message.contains("made_up"), "{message}");
}
