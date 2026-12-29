//! What each worker used, per span of time (#59). Pure view models from the
//! meter lists of conyard_engine (docs/UI.md). Unknown numbers read `unknown`,
//! never zero (PLAN section 6).

use askama::Template;
use conyard_engine::meter::Used;

pub const UNKNOWN: &str = "unknown";
pub const NO_COST: &str = "none reported";
pub const REFUSED_WORD: &str = "refused";
pub const NO_USAGE: &str = "Nothing was used yet.";

/// The three spans the usage view covers, in this order.
pub const SPANS: [&str; 3] = ["last hour", "today", "30 days"];

/// One worker row of one span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row<'a> {
    pub worker: &'a str,
    pub requests: String,
    /// Refused count; the word `refused` joins the number when any were
    /// refused, so colour is never the only sign.
    pub refused: String,
    /// True when at least one request was refused; colour marks it too.
    pub any_refused: bool,
    pub tokens_in: String,
    pub tokens_out: String,
    pub cost: String,
}

/// One span of time with its worker rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period<'a> {
    pub label: &'a str,
    pub rows: Vec<Row<'a>>,
}

/// The usage view: the last hour, today and 30 days, each with its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage<'a> {
    pub periods: Vec<Period<'a>>,
    /// The line an empty list reads.
    pub empty: &'static str,
}

/// Pure constructor: the three meter lists become one view model.
pub fn usage<'a>(hour: &'a [Used], today: &'a [Used], days: &'a [Used]) -> Usage<'a> {
    Usage {
        periods: vec![
            Period {
                label: SPANS[0],
                rows: rows(hour),
            },
            Period {
                label: SPANS[1],
                rows: rows(today),
            },
            Period {
                label: SPANS[2],
                rows: rows(days),
            },
        ],
        empty: NO_USAGE,
    }
}

fn rows(list: &[Used]) -> Vec<Row<'_>> {
    list.iter().map(row).collect()
}

#[derive(Template)]
#[template(path = "usage.html")]
struct Page<'a> {
    usage: Usage<'a>,
}

/// The whole page of the board's menu.
pub fn page(hour: &[Used], today: &[Used], days: &[Used]) -> Result<String, String> {
    Page {
        usage: usage(hour, today, days),
    }
    .render()
    .map_err(|e| format!("cannot render the usage page: {e}"))
}

/// One recorded worker becomes one row.
pub fn row(used: &Used) -> Row<'_> {
    Row {
        worker: &used.worker,
        requests: grouped(used.usage.requests),
        refused: refused_text(used.usage.refused),
        any_refused: used.usage.refused > 0,
        tokens_in: tokens(used.usage.tokens_in, used.unknown_runs),
        tokens_out: tokens(used.usage.tokens_out, used.unknown_runs),
        cost: cost_text(used.cost),
    }
}

fn refused_text(refused: u64) -> String {
    if refused > 0 {
        format!("{refused} {REFUSED_WORD}")
    } else {
        refused.to_string()
    }
}

/// `7137815` reads as `7,137,815`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A run without a log makes a known sum only a lower bound.
fn tokens(value: Option<u64>, unknown_runs: usize) -> String {
    let known = number(value);
    if value.is_some() && unknown_runs > 0 {
        format!("at least {known}")
    } else {
        known
    }
}

/// A known number reads as itself; unknown never reads as zero.
fn number(value: Option<u64>) -> String {
    value.map_or_else(|| UNKNOWN.to_string(), grouped)
}

/// Providers with a fixed price report zero, so zero says nothing about the real cost.
fn cost_text(cost: Option<f64>) -> String {
    match cost.filter(|c| c.is_finite() && *c > 0.0) {
        Some(cost) if cost < 0.01 => "under $0.01".into(),
        Some(cost) => format!("${cost:.2}"),
        None => NO_COST.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conyard_engine::usage::Total;

    fn used(worker: &str, usage: Total, cost: Option<f64>) -> Used {
        Used {
            worker: worker.into(),
            attempts: 1,
            usage,
            cost,
            unknown_runs: 0,
        }
    }

    #[test]
    fn a_row_reads_known_numbers_and_dollars() {
        let used = used(
            "fix",
            Total {
                requests: 3,
                refused: 1,
                tokens_in: Some(120),
                tokens_out: Some(40),
            },
            Some(1.5),
        );
        let row = row(&used);
        assert_eq!(
            (
                row.worker,
                row.requests.as_str(),
                row.refused.as_str(),
                row.cost.as_str()
            ),
            ("fix", "3", "1 refused", "$1.50")
        );
        assert!(row.any_refused);
        assert_eq!(
            (row.tokens_in.as_str(), row.tokens_out.as_str()),
            ("120", "40")
        );
    }

    #[test]
    fn long_numbers_are_grouped() {
        let read: Vec<String> = [0, 999, 1_000, 7_137_815].map(grouped).into();
        assert_eq!(read, ["0", "999", "1,000", "7,137,815"]);
    }

    #[test]
    fn a_run_without_a_log_makes_the_tokens_a_lower_bound() {
        assert_eq!(tokens(Some(1_200), 0), "1,200");
        assert_eq!(tokens(Some(1_200), 2), "at least 1,200");
        assert_eq!(tokens(None, 2), UNKNOWN);
    }

    #[test]
    fn unknown_numbers_read_the_word_unknown_never_zero() {
        let used = used(
            "fix",
            Total {
                requests: 0,
                refused: 0,
                tokens_in: None,
                tokens_out: None,
            },
            None,
        );
        let row = row(&used);
        assert_eq!(row.tokens_in, UNKNOWN);
        assert_eq!(row.tokens_out, UNKNOWN);
        assert_eq!(row.cost, NO_COST);
        assert_eq!(cost_text(Some(0.0)), NO_COST);
        assert_eq!(cost_text(Some(0.004)), "under $0.01");
        assert_eq!(row.refused, "0");
        assert!(!row.any_refused);
    }

    #[test]
    fn usage_holds_the_three_spans_in_order() {
        let view = usage(&[], &[], &[]);
        let labels: Vec<&str> = view.periods.iter().map(|p| p.label).collect();
        assert_eq!(labels, SPANS);
        assert!(view.periods.iter().all(|p| p.rows.is_empty()));
        assert_eq!(view.empty, NO_USAGE);
    }
}
