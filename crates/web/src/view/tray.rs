//! The issues tray: open outside issues the user may turn into tasks (docs/UI.md step 6).
//! Pure view model from `sources::Found`, approved worker names and existing task keys.

use conyard_engine::sources;

pub const ANY_WORKER: &str = "any worker";
pub const NO_OPEN_ISSUES: &str = "No open issues";

const SOMEONE_ELSE: &str = "Opened by someone else.";
const ALREADY_A_TASK: &str = "Already a task.";
const NO_CONTRACT: &str = "No valid contract.";

/// One open issue in the tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub number: String,
    pub title: String,
    /// `P0` to `P3`, or `P<n>` for any other recorded priority.
    pub priority: String,
    pub labels: Vec<String>,
    /// Only `https://` links; untrusted addresses are dropped.
    pub url: Option<String>,
    /// Present when the issue can be added as a task.
    pub add: Option<Add>,
    /// One short sentence why it cannot, when `add` is `None`.
    pub why: Option<String>,
}

/// The add request a click makes to the queue, with the worker choices in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Add {
    pub source: String,
    pub key: String,
    /// `any worker` first, then the approved workers.
    pub workers: Vec<String>,
}

/// The whole tray, ordered by priority then by key as a number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tray {
    pub issues: Vec<Issue>,
    /// The line to show when no open issues came back.
    pub empty: Option<&'static str>,
}

/// Turns found issues into their view model. Reads nothing and changes nothing.
pub fn tray(found: &[sources::Found], approved: &[String], tasks: &[String]) -> Tray {
    let mut found: Vec<&sources::Found> = found.iter().collect();
    found.sort_by_key(|f| (f.priority, f.key.parse::<u64>().unwrap_or(u64::MAX)));
    let workers = choices(approved);
    let issues: Vec<Issue> = found
        .into_iter()
        .map(|f| {
            let (add, why) = if !f.mine {
                (None, Some(SOMEONE_ELSE.to_string()))
            } else if tasks.iter().any(|k| k == &f.key) {
                (None, Some(ALREADY_A_TASK.to_string()))
            } else if f.ready.is_err() {
                (None, Some(NO_CONTRACT.to_string()))
            } else {
                (
                    Some(Add {
                        source: f.source.clone(),
                        key: f.key.clone(),
                        workers: workers.clone(),
                    }),
                    None,
                )
            };
            Issue {
                number: f.key.clone(),
                title: f.title.clone(),
                priority: format!("P{}", f.priority),
                labels: f.labels.clone(),
                url: f.url.starts_with("https://").then(|| f.url.clone()),
                add,
                why,
            }
        })
        .collect();
    Tray {
        empty: issues.is_empty().then_some(NO_OPEN_ISSUES),
        issues,
    }
}

/// `any worker` first, then each approved worker once, in the given order.
fn choices(approved: &[String]) -> Vec<String> {
    let mut workers = vec![ANY_WORKER.to_string()];
    for name in approved {
        if !name.is_empty() && !workers.iter().any(|w| w == name) {
            workers.push(name.clone());
        }
    }
    workers
}

#[cfg(test)]
mod tests {
    use super::*;
    use conyard_engine::intake::Contract;

    fn contract() -> Contract {
        Contract::parse("goal='Fix it'\ndone_when='a test passes'\npaths=['a.rs']\nkind='code'")
            .unwrap()
    }

    fn found(key: &str, priority: i64, mine: bool, ready: bool) -> sources::Found {
        sources::Found {
            source: "github".into(),
            key: key.into(),
            title: format!("Issue {key}"),
            url: format!("https://github.com/o/r/issues/{key}"),
            labels: vec![format!("P{priority}"), "bug".into()],
            priority,
            author: if mine { "me".into() } else { "other".into() },
            mine,
            ready: if ready {
                Ok(contract())
            } else {
                Err("the task is not valid".into())
            },
        }
    }

    #[test]
    fn each_kind_of_issue_gets_an_add_request_or_one_short_reason() {
        let approved = vec![
            "local-w".to_string(),
            "local-w".to_string(),
            "fast-hosted".to_string(),
        ];
        let tasks = vec!["12".to_string()];
        let cases = [
            ("addable", "7", found("7", 1, true, true), true, None),
            (
                "someone else",
                "8",
                found("8", 1, false, true),
                false,
                Some(SOMEONE_ELSE),
            ),
            (
                "already a task",
                "12",
                found("12", 1, true, true),
                false,
                Some(ALREADY_A_TASK),
            ),
            (
                "no contract",
                "13",
                found("13", 1, true, false),
                false,
                Some(NO_CONTRACT),
            ),
        ];
        for (name, key, f, addable, why) in cases {
            let view = tray(&[f], &approved, &tasks);
            assert_eq!(view.empty, None, "{name}");
            let issue = &view.issues[0];
            assert_eq!(
                (issue.add.is_some(), issue.why.as_deref()),
                (addable, why),
                "{name}"
            );
            assert_eq!(issue.number, key);
            assert_eq!(issue.title, format!("Issue {key}"));
            assert_eq!(issue.priority, "P1");
            assert_eq!(issue.labels, ["P1", "bug"]);
            assert_eq!(
                issue.url.as_deref(),
                Some(format!("https://github.com/o/r/issues/{key}").as_str())
            );
            if addable {
                let add = issue.add.as_ref().unwrap();
                assert_eq!((add.source.as_str(), add.key.as_str()), ("github", key));
                assert_eq!(
                    add.workers,
                    [ANY_WORKER, "local-w", "fast-hosted"].map(str::to_string)
                );
            }
        }
    }

    #[test]
    fn issues_are_sorted_by_priority_then_by_key_as_a_number() {
        let found = [
            found("20", 2, true, true),
            found("3", 2, true, true),
            found("11", 0, true, true),
            found("4", 0, true, true),
            found("2", 3, false, true),
        ];
        let view = tray(&found, &[], &[]);
        let order: Vec<(&str, &str, Option<&str>)> = view
            .issues
            .iter()
            .map(|i| (i.number.as_str(), i.priority.as_str(), i.why.as_deref()))
            .collect();
        assert_eq!(
            order,
            [
                ("4", "P0", None),
                ("11", "P0", None),
                ("3", "P2", None),
                ("20", "P2", None),
                ("2", "P3", Some(SOMEONE_ELSE)),
            ]
        );
    }

    #[test]
    fn only_https_links_are_clickable() {
        let cases = [
            (
                "https://github.com/o/r/issues/1",
                Some("https://github.com/o/r/issues/1"),
            ),
            ("http://github.com/o/r/issues/1", None),
            ("javascript:alert(1)", None),
            ("", None),
        ];
        for (url, expected) in cases {
            let mut f = found("1", 2, true, true);
            f.url = url.into();
            let view = tray(&[f], &[], &[]);
            assert_eq!(view.issues[0].url.as_deref(), expected, "{url}");
        }
    }

    #[test]
    fn an_empty_list_says_there_are_no_open_issues() {
        let view = tray(&[], &[], &[]);
        assert!(view.issues.is_empty());
        assert_eq!(view.empty, Some(NO_OPEN_ISSUES));
    }
}
