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
}
