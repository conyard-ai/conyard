//! One line per step or event (#120).
//! Pure view models from recorded rows to plain text (docs/UI.md layers).

use crate::view::parts;

/// Every event kind `queue.rs` writes, plus the note when GitHub cannot be asked.
pub const KNOWN_KINDS: [&str; 17] = [
    "added",
    "proposed",
    "queued",
    "running",
    "checking",
    "review",
    "merged",
    "rejected",
    "needs_you",
    "cancelled",
    "publishing",
    "pull_request",
    "reviewed",
    "updated",
    "postponed",
    "limited",
    "not_asked",
];

/// Plain text word for a kind; unknown kinds keep their own word instead of panicking.
pub fn kind_label(kind: &str) -> &str {
    match kind {
        "added" => "Added",
        "not_asked" => "Not asked",
        "publishing" => "Publishing",
        "pull_request" => "Pull request",
        "reviewed" => "Reviewed",
        "postponed" => "Postponed",
        "limited" => "Worker may not start",
        "updated" => "Updated",
        _ => parts::ALL_STATES
            .iter()
            .find(|s| s.name() == kind)
            .map(|s| parts::state_label(*s))
            .unwrap_or(kind),
    }
}

/// Keeps printable text (including newlines) and drops control characters and ANSI sequences.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for end in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&end) {
                        break;
                    }
                }
            }
            continue;
        }
        if !c.is_control() || c == '\n' {
            out.push(c);
        }
    }
    out
}

/// One plain-text row of the live step view or task history, in recorded order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub at: u64,
    pub kind: String,
    pub label: String,
    pub text: String,
}

impl Step {
    /// One queue event. `base` is the first event's timestamp, so `at` is elapsed seconds.
    pub fn event(at: i64, base: i64, kind: &str, data: &str) -> Self {
        let kind = plain(kind);
        Self {
            at: at.saturating_sub(base).max(0) as u64,
            label: kind_label(&kind).to_owned(),
            kind,
            text: plain(data),
        }
    }

    /// One line from an agent's raw `events.jsonl` steps.
    pub fn line(text: &str) -> Self {
        Self {
            at: 0,
            kind: "step".to_owned(),
            label: "Step".to_owned(),
            text: plain(text),
        }
    }
}

/// Turns one task's events into ordered rows, with elapsed seconds from the first event.
pub fn from_events(events: &[(i64, String, String)]) -> Vec<Step> {
    let base = events.first().map_or(0, |e| e.0);
    events
        .iter()
        .map(|(at, kind, data)| Step::event(*at, base, kind, data))
        .collect()
}

/// Turns an attempt's step lines into ordered rows.
pub fn from_lines(lines: &[String]) -> Vec<Step> {
    lines.iter().map(|l| Step::line(l)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_kinds_cover_queue_events_and_states() {
        let mut expected: Vec<&str> = vec![
            "added",
            "limited",
            "postponed",
            "publishing",
            "pull_request",
            "reviewed",
            "updated",
            "not_asked",
        ];
        expected.extend(parts::ALL_STATES.iter().map(|s| s.name()));
        expected.sort_unstable();
        let mut actual = KNOWN_KINDS.to_vec();
        actual.sort_unstable();
        assert_eq!(actual, expected);

        for kind in KNOWN_KINDS {
            let label = kind_label(kind);
            assert!(!label.is_empty() && !label.contains('_'), "{kind}");
        }
        assert_eq!(kind_label("brand_new_event"), "brand_new_event");
    }

    #[test]
    fn events_keep_order_and_strip_control_characters() {
        let events = vec![
            (100, "added".into(), "issue #1".into()),
            (
                107,
                "running".into(),
                "\u{1b}[31mred\u{1b}[0m\r\nline two\0".into(),
            ),
        ];
        let rows = from_events(&events);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].at, rows[0].label.as_str(), rows[0].text.as_str()),
            (0, "Added", "issue #1")
        );
        assert_eq!(
            (rows[1].at, rows[1].label.as_str(), rows[1].text.as_str()),
            (7, "Running", "red\nline two")
        );
    }

    #[test]
    fn odd_timestamps_and_lines_never_panic() {
        let events = vec![
            (i64::MIN, "".into(), "".into()),
            (i64::MAX, "unknown\0kind".into(), "🦀".repeat(3)),
        ];
        let rows = from_events(&events);
        assert_eq!(rows[0].at, 0);
        assert_eq!(rows[1].at, i64::MAX as u64);
        assert!(!rows[1].text.contains('\0'));

        let lines = vec!["  3 s  read  crates/web/src/view/steps.rs".to_owned()];
        let steps = from_lines(&lines);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].label, "Step");
        assert!(steps[0].text.contains("steps.rs"));
    }
}
