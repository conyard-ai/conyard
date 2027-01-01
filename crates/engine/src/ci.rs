//! Reads GitHub's answer about the checks of a pull request.
//! A cancelled check is no proof in either direction: it was stopped before it
//! could say whether the change works, so it is neither a pass nor a failure.
//! An empty list is Nothing, not Passed: the checks may only not have started yet.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What the checks of a pull request say, as far as we can tell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ci {
    Passed,
    Failed(Vec<FailedCheck>),
    Running,
    Nothing,
    Unknown,
}

/// One check that failed, with a safe link to its details when there is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedCheck {
    pub name: String,
    pub link: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Failed,
    Passed,
    Running,
    Unknown,
}

/// Reads the value of `statusCheckRollup` from `gh pr view --json statusCheckRollup`.
pub fn read(rollup: &Value) -> Ci {
    let Some(entries) = rollup.as_array() else {
        return Ci::Unknown;
    };
    if entries.is_empty() {
        return Ci::Nothing;
    }
    let mut failed = Vec::new();
    let mut running = false;
    let mut unknown = false;
    for entry in entries {
        match verdict(entry) {
            Verdict::Failed => {
                if failed.len() < 5 {
                    failed.push(FailedCheck {
                        name: clean_name(entry),
                        link: clean_link(entry),
                    });
                }
            }
            Verdict::Running => running = true,
            Verdict::Unknown => unknown = true,
            Verdict::Passed => {}
        }
    }
    if !failed.is_empty() {
        Ci::Failed(failed)
    } else if running {
        Ci::Running
    } else if unknown {
        Ci::Unknown
    } else {
        Ci::Passed
    }
}

fn field<'a>(entry: &'a Value, name: &str) -> Option<&'a str> {
    entry.get(name).and_then(Value::as_str)
}

fn verdict(entry: &Value) -> Verdict {
    let conclusion = field(entry, "conclusion");
    let state = field(entry, "state");
    // First, because a check that runs again may still carry its old conclusion.
    if entry
        .get("status")
        .is_some_and(|s| s.as_str() != Some("COMPLETED"))
        || matches!(state, Some("PENDING" | "EXPECTED"))
    {
        Verdict::Running
    } else if matches!(
        conclusion,
        Some("FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED")
    ) || matches!(state, Some("FAILURE" | "ERROR"))
    {
        Verdict::Failed
    } else if matches!(conclusion, Some("SUCCESS" | "NEUTRAL" | "SKIPPED"))
        || state == Some("SUCCESS")
    {
        Verdict::Passed
    } else {
        Verdict::Unknown
    }
}

fn clean_name(entry: &Value) -> String {
    field(entry, "name")
        .or_else(|| field(entry, "context"))
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect()
}

fn clean_link(entry: &Value) -> Option<String> {
    let link = field(entry, "detailsUrl").or_else(|| field(entry, "targetUrl"))?;
    // A browser drops line breaks inside an address, which could change where it leads.
    let plain = !link.chars().any(|c| c.is_control() || c.is_whitespace());
    (link.starts_with("https://") && plain && link.chars().count() <= 500).then(|| link.to_string())
}

/// What the log of a failed check says: which tests failed and how the output ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub failing: Vec<String>,
    pub output: String,
}

/// How many failing test names are named, and how much of the output is kept.
const MAX_NAMES: usize = 20;
const MAX_OUTPUT: usize = 8000;
/// The mark of a step that stopped, which ends what we can show.
const ERROR_LINE: &str = "##[error]";

/// Reads the log of one check that failed.
pub fn failure(log: &str) -> Failure {
    let text = clean_log(log);
    let failing = crate::check::parse_tests(&text)
        .into_iter()
        .filter(|(_, status)| *status == crate::check::Status::Fail)
        .map(|(name, _)| name)
        .take(MAX_NAMES)
        .collect();
    Failure {
        failing,
        output: tail(up_to_error(&text)),
    }
}

/// A log line is `job`, a tab, `step`, a tab, a time, a space, then the text.
/// Only a line with exactly this start loses that start; every other line stays whole.
fn clean_log(log: &str) -> String {
    log.lines()
        .map(|line| clean(strip_head(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_head(line: &str) -> &str {
    let Some(job) = line.split_once('\t') else {
        return line;
    };
    let Some((step, rest)) = job.1.split_once('\t') else {
        return line;
    };
    // GitHub puts a byte order mark before the first time of a log.
    let rest = rest.strip_prefix('\u{feff}').unwrap_or(rest);
    let Some((time, text)) = rest.split_once(' ') else {
        return line;
    };
    if job.0.is_empty() || step.is_empty() || !is_time(time) {
        return line;
    }
    text
}

/// A time such as `2027-01-01T13:36:02.4900287Z`.
fn is_time(text: &str) -> bool {
    let mut digits = 0;
    let mut dashes = 0;
    let mut seen_t = false;
    for c in text.chars() {
        match c {
            '0'..='9' => digits += 1,
            '-' => {
                if seen_t {
                    return false;
                }
                dashes += 1;
            }
            'T' => {
                if seen_t {
                    return false;
                }
                seen_t = true;
            }
            '.' | ':' | 'Z' => {}
            _ => return false,
        }
    }
    seen_t && text.ends_with('Z') && dashes == 2 && digits >= 14
}

/// Colour codes go away, and every control character but the tab.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            while matches!(chars.peek(), Some(c) if c.is_ascii_digit() || *c == ';') {
                chars.next();
            }
            // One letter ends the code.
            if matches!(chars.peek(), Some(c) if c.is_ascii_alphabetic()) {
                chars.next();
            }
            continue;
        }
        if c.is_control() && c != '\t' {
            continue;
        }
        out.push(c);
    }
    out
}

/// Everything up to and with the first line that starts with the error mark.
fn up_to_error(text: &str) -> &str {
    let mut start = 0;
    for line in text.split('\n') {
        if line.starts_with(ERROR_LINE) {
            return &text[..start + line.len()];
        }
        start += line.len() + 1;
    }
    text
}

/// The last 8,000 letters, cut where a letter starts.
fn tail(text: &str) -> String {
    let count = text.chars().count();
    if count <= MAX_OUTPUT {
        return text.to_string();
    }
    let cut = text
        .char_indices()
        .nth(count - MAX_OUTPUT)
        .map_or(0, |(i, _)| i);
    text[cut..].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(status: &str, conclusion: &str) -> Value {
        json!({"name": "build", "status": status, "conclusion": conclusion,
               "detailsUrl": "https://example.com/build"})
    }

    fn context(state: &str) -> Value {
        json!({"context": "lint", "state": state, "targetUrl": "https://example.com/lint"})
    }

    fn one(entry: Value, expected: Ci) {
        assert_eq!(read(&json!([entry])), expected);
    }

    fn check(name: &str, link: Option<&str>) -> FailedCheck {
        FailedCheck {
            name: name.into(),
            link: link.map(str::to_string),
        }
    }

    #[test]
    fn check_run_conclusions() {
        for word in ["FAILURE", "TIMED_OUT", "STARTUP_FAILURE", "ACTION_REQUIRED"] {
            one(
                run("COMPLETED", word),
                Ci::Failed(vec![check("build", Some("https://example.com/build"))]),
            );
        }
        for word in ["SUCCESS", "NEUTRAL", "SKIPPED"] {
            one(run("COMPLETED", word), Ci::Passed);
        }
        for word in ["CANCELLED", "STALE", "", "WHATEVER"] {
            one(run("COMPLETED", word), Ci::Unknown);
        }
    }

    #[test]
    fn check_run_statuses() {
        for word in ["QUEUED", "IN_PROGRESS", "WAITING", "PENDING", "REQUESTED"] {
            one(run(word, ""), Ci::Running);
        }
        one(run("COMPLETED", ""), Ci::Unknown);
    }

    #[test]
    fn status_context_states() {
        for word in ["FAILURE", "ERROR"] {
            one(
                context(word),
                Ci::Failed(vec![check("lint", Some("https://example.com/lint"))]),
            );
        }
        for word in ["PENDING", "EXPECTED"] {
            one(context(word), Ci::Running);
        }
        one(context("SUCCESS"), Ci::Passed);
        for word in ["CANCELLED", "STALE", "", "WHATEVER"] {
            one(context(word), Ci::Unknown);
        }
    }

    #[test]
    fn whole_answer_follows_the_order_of_precedence() {
        let passed = run("COMPLETED", "SUCCESS");
        let running = run("IN_PROGRESS", "");
        let unknown = run("COMPLETED", "CANCELLED");
        let failed = run("COMPLETED", "FAILURE");
        assert_eq!(
            read(&json!([passed, unknown, running, failed])),
            Ci::Failed(vec![check("build", Some("https://example.com/build"))])
        );
        assert_eq!(read(&json!([passed, unknown, running])), Ci::Running);
        assert_eq!(read(&json!([passed, unknown])), Ci::Unknown);
        assert_eq!(
            read(&json!([passed, run("COMPLETED", "SKIPPED")])),
            Ci::Passed
        );
        assert_eq!(read(&json!([])), Ci::Nothing);
        for not_a_list in [json!({}), json!(null), json!("build"), json!(7)] {
            assert_eq!(read(&not_a_list), Ci::Unknown, "{not_a_list}");
        }
    }

    #[test]
    fn unsafe_and_long_links_are_left_out() {
        for (url, want) in [
            ("javascript:alert(1)", None),
            ("http://example.com/build", None),
            (
                "https://example.com/build",
                Some("https://example.com/build"),
            ),
        ] {
            let entry = json!({"name": "build", "status": "COMPLETED",
                               "conclusion": "FAILURE", "detailsUrl": url});
            assert_eq!(
                read(&json!([entry])),
                Ci::Failed(vec![check("build", want)])
            );
        }
        let url = format!(
            "https://example.com/{}",
            "a".repeat(500 - "https://example.com/".len())
        );
        assert_eq!(url.chars().count(), 500);
        let ok = json!({"context": "lint", "state": "ERROR", "targetUrl": url});
        assert_eq!(
            read(&json!([ok])),
            Ci::Failed(vec![check("lint", Some(&url))])
        );
        let too_long = json!({"context": "lint", "state": "ERROR", "targetUrl": format!("{url}a")});
        assert_eq!(
            read(&json!([too_long])),
            Ci::Failed(vec![check("lint", None)])
        );
    }

    #[test]
    fn names_lose_control_characters_and_stop_at_100() {
        let long = format!("{}\0\n\t{}", "a".repeat(60), "b".repeat(60));
        let want: String = format!("{}{}", "a".repeat(60), "b".repeat(40));
        let entry = json!({"name": long, "status": "COMPLETED", "conclusion": "FAILURE"});
        assert_eq!(read(&json!([entry])), Ci::Failed(vec![check(&want, None)]));
        let context_long = json!({"context": "l\0i\n\tnt", "state": "FAILURE"});
        assert_eq!(
            read(&json!([context_long])),
            Ci::Failed(vec![check("lint", None)])
        );
    }

    #[test]
    fn at_most_five_failed_checks_in_the_order_they_came() {
        let entries: Vec<Value> = (1..=6)
            .map(|i| {
                json!({"name": format!("check {i}"), "status": "COMPLETED", "conclusion": "FAILURE"})
            })
            .collect();
        let want: Vec<FailedCheck> = (1..=5)
            .map(|i| check(&format!("check {i}"), None))
            .collect();
        assert_eq!(read(&json!(entries)), Ci::Failed(want));
    }

    #[test]
    fn ci_and_failed_check_round_trip() {
        let ci = Ci::Failed(vec![check("build", Some("https://example.com/build"))]);
        let json = serde_json::to_string(&ci).unwrap();
        assert_eq!(serde_json::from_str::<Ci>(&json).unwrap(), ci);
    }

    #[test]
    fn a_check_that_runs_again_has_no_old_result() {
        for old in ["SUCCESS", "FAILURE"] {
            for status in ["QUEUED", "IN_PROGRESS"] {
                let again = serde_json::json!([{"name": "a", "status": status, "conclusion": old}]);
                assert_eq!(read(&again), Ci::Running, "{status} {old}");
            }
        }
    }

    #[test]
    fn a_link_with_a_line_break_is_left_out() {
        let link = "https://github.com\n.example.com/";
        let failed = serde_json::json!([{"name": "a", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": link}]);
        let Ci::Failed(checks) = read(&failed) else {
            panic!("it failed")
        };
        assert_eq!(checks[0].link, None);
    }

    #[test]
    fn a_cargo_log_names_the_one_test_that_failed() {
        let log = concat!(
            "Job\tTest\t2027-01-01T13:36:02.4900287Z running 2 tests\n",
            "Job\tTest\t2027-01-01T13:36:02.4900287Z test keeps_bound ... FAILED\n",
            "Job\tTest\t2027-01-01T13:36:02.4900287Z test stays_open ... ok\n",
            "Job\tTest\t2027-01-01T13:36:02.4900287Z ##[error]Task failed\n",
            "Job\tTest\t2027-01-01T13:36:02.4900287Z words after the mark are dropped\n",
        );
        let got = failure(log);
        assert_eq!(got.failing, vec!["keeps_bound".to_string()]);
        assert_eq!(
            got.output,
            "running 2 tests\ntest keeps_bound ... FAILED\ntest stays_open ... ok\n##[error]Task failed"
        );
    }

    #[test]
    fn a_mark_before_the_first_time_goes_away_and_names_keep_their_file() {
        let log = concat!(
            "Job\tTest\t\u{feff}2027-01-01T13:36:02.4900287Z      Running tests/a.rs (target/a)\n",
            "Job\tTest\t2027-01-01T13:36:02.4900287Z test bad ... FAILED\n",
        );
        let got = failure(log);
        // The same names as in Conyard's own checks, so that both can be compared.
        assert_eq!(got.failing, vec!["tests/a.rs: bad".to_string()]);
        assert_eq!(
            got.output,
            "     Running tests/a.rs (target/a)\ntest bad ... FAILED"
        );
    }

    #[test]
    fn a_build_that_did_not_compile_names_nothing() {
        let log = concat!(
            "Job\tBuild\t2027-01-01T13:36:02.4900287Z error[E0308]: mismatched types\n",
            "Job\tBuild\t2027-01-01T13:36:02.4900287Z   expected `i32`, found `&str`\n",
        );
        let got = failure(log);
        assert!(got.failing.is_empty());
        assert!(got.output.contains("error[E0308]: mismatched types"));
        assert!(got.output.contains("expected `i32`, found `&str`"));
    }

    #[test]
    fn a_line_without_the_start_stays_whole() {
        let log = concat!(
            "plain words\n",
            "Job\tBuild\t2027-01-01T13:36:02.4900287Z seen\n",
            "Job\tBuild\twords without a time\n",
        );
        assert_eq!(
            failure(log).output,
            "plain words\nseen\nJob\tBuild\twords without a time"
        );
    }

    #[test]
    fn colour_codes_and_control_characters_go_away() {
        let log = concat!(
            "Job\tTest\t2027-01-01T13:36:02.4900287Z \u{1b}[31mtest bad ... FAILED\u{1b}[0m\n",
            "Job\tTest\t2027-01-01T13:36:02.4900287Z \u{1b}[1;32mok\u{7} tab\tkept",
        );
        let got = failure(log);
        assert_eq!(got.failing, vec!["bad".to_string()]);
        assert_eq!(got.output, "test bad ... FAILED\nok tab\tkept");
    }

    #[test]
    fn at_most_twenty_failing_names_sorted() {
        let log: String = (1..=25)
            .map(|i| format!("Job\tTest\t2027-01-01T13:36:02.4900287Z test t{i} ... FAILED\n"))
            .collect();
        let got = failure(&log);
        assert_eq!(got.failing.len(), MAX_NAMES);
        assert!(got.failing.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_long_log_keeps_its_end_and_whole_letters() {
        let log = format!("{}éé", "a".repeat(MAX_OUTPUT - 1));
        let got = failure(&log);
        assert_eq!(got.output.chars().count(), MAX_OUTPUT);
        assert!(got.output.ends_with("éé"));
    }

    #[test]
    fn an_empty_log_gives_nothing() {
        let got = failure("");
        assert!(got.failing.is_empty());
        assert_eq!(got.output, "");
    }
}
