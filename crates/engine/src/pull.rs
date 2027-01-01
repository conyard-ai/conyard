//! A look only suggests. It says which issues of one label Conyard would take,
//! and why it would not take the others. The owner approves before any start,
//! so nothing here writes a task or changes its state.
//! `look` reads no file, no clock and no network. `show` reads the queue and GitHub
//! and only prints.

use crate::{
    queue::{Queue, Task},
    settings,
    sources::{Found, GitHub},
};
use std::path::{Path, PathBuf};

/// The label of the issues Conyard would take, when no other is named.
pub const LABEL: &str = "conyard";

/// One issue of a look: what it is, and why Conyard would not take it.
#[derive(Debug, Clone)]
pub struct Look {
    pub found: Found,
    /// `None` when the issue would be taken, otherwise the plain reason.
    pub skip: Option<String>,
}

/// The issues that carry exactly this label, in the order they came.
///
/// `known` holds the keys of tasks added before. Labels count the same in
/// upper and lower case, as on GitHub. An empty label takes nothing.
pub fn look(found: Vec<Found>, label: &str, known: &[String]) -> Vec<Look> {
    if label.is_empty() {
        return Vec::new();
    }
    let label = label.to_lowercase();
    found
        .into_iter()
        .filter(|f| f.labels.iter().any(|l| l.to_lowercase() == label))
        .map(|f| {
            let skip = skip_of(&f, known);
            Look { skip, found: f }
        })
        .collect()
}

fn skip_of(found: &Found, known: &[String]) -> Option<String> {
    if !found.mine {
        return Some("it was opened by someone else".into());
    }
    if known.contains(&found.key) {
        return Some("it was added before, so it is never added by itself again".into());
    }
    match &found.ready {
        Ok(_) => None,
        Err(why) => Some(why.clone()),
    }
}

/// One line of plain text for one issue: what it is, and whether it would be taken.
fn line(look: &Look) -> String {
    let title = title_of(&look.found.title);
    match &look.skip {
        None => format!("#{} would be taken: {title}", look.found.key),
        Some(why) => format!("#{} is skipped, {why}: {title}", look.found.key),
    }
}

/// The title as one short line of plain characters.
fn title_of(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// The lines for people: one per issue, then the last one that counts them.
pub fn lines(looks: &[Look], label: &str) -> Vec<String> {
    if looks.is_empty() {
        return vec![format!("No open issue has the label {label}.")];
    }
    let taken = looks.iter().filter(|l| l.skip.is_none()).count();
    let mut out: Vec<String> = looks.iter().map(line).collect();
    out.push(format!(
        "{taken} of {} issue{} with the label {label} would be taken. This only looks; nothing was added.",
        looks.len(),
        if looks.len() == 1 { "" } else { "s" }
    ));
    out
}

/// The issue numbers of this project that Conyard knows already, whatever their state.
fn known_keys(queue: &Queue, dir: &Path) -> Result<Vec<String>, String> {
    let here = dir
        .canonicalize()
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut keys = Vec::new();
    for task in queue.tasks()? {
        if !is_this_project(&task, &here, dir) {
            continue;
        }
        let (source, key) = queue.source(task.id)?;
        if source == "github" {
            keys.push(key);
        }
    }
    Ok(keys)
}

fn is_this_project(task: &Task, here: &Path, dir: &Path) -> bool {
    Path::new(&task.project) == here || Path::new(&task.project) == dir
}

/// `conyard pull`: prints which issues of one label Conyard would take, and why not the
/// others. It adds, starts and changes nothing.
pub fn show(dir: &Path, label: &str) -> Result<(), String> {
    // CONYARD_HOME stands alone, so the home folder of the user does not matter.
    let user = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let home = settings::conyard_home(&user);
    // Without a database nothing is known yet, so every issue counts as new.
    let known = match Queue::open_read_only(&home) {
        Ok(queue) => known_keys(&queue, dir)?,
        Err(_) => Vec::new(),
    };
    let found = GitHub::new(dir).labelled(label)?;
    for line in lines(&look(found, label, &known), label) {
        println!("{line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intake::Contract;

    const BASE: &str = "kind='code'\ngoal='x'\ndone_when='y'\npaths=['a']\n";

    fn ready() -> Result<Contract, String> {
        Contract::parse(BASE)
    }

    fn issue(key: &str, labels: &[&str], mine: bool, ready: Result<Contract, String>) -> Found {
        Found {
            source: "github".into(),
            key: key.into(),
            title: format!("Issue {key}"),
            url: format!("https://example.test/issues/{key}"),
            labels: labels.iter().map(|s| s.to_string()).collect(),
            priority: 2,
            author: if mine { "me".into() } else { "other".into() },
            mine,
            ready,
        }
    }

    /// One ready issue of my own, with the label.
    fn mine() -> Vec<Found> {
        vec![issue("7", &["conyard"], true, ready())]
    }

    /// A ready issue of the label is taken, and the order stays as it came.
    #[test]
    fn taken_issues_keep_their_order() {
        let found = vec![
            issue("7", &["conyard", "bug"], true, ready()),
            issue("9", &["bug"], true, ready()),
            issue("8", &["Conyard"], true, ready()),
        ];
        let looks = look(found, "conyard", &[]);
        let keys: Vec<&str> = looks.iter().map(|l| l.found.key.as_str()).collect();
        assert_eq!(keys, ["7", "8"]);
        assert!(looks.iter().all(|l| l.skip.is_none()));
    }

    #[test]
    fn an_issue_without_the_label_is_left_out() {
        let found = vec![issue("7", &["bug", "P1"], true, ready())];
        assert!(look(found, "conyard", &[]).is_empty());
    }

    #[test]
    fn another_label_is_not_enough() {
        let found = vec![issue("7", &["conyard-ish"], true, ready())];
        assert!(look(found, "conyard", &[]).is_empty());
    }

    /// GitHub counts labels the same in upper and lower case.
    #[test]
    fn a_label_in_capitals_counts() {
        assert!(
            look(mine(), "CONYARD", &[])
                .iter()
                .all(|l| l.skip.is_none())
        );
        assert_eq!(look(mine(), "CoNyArD", &[]).len(), 1);
        let found = vec![issue("7", &["Öffnen"], true, ready())];
        assert_eq!(look(found, "öffnen", &[]).len(), 1);
    }

    #[test]
    fn an_issue_of_someone_else_is_skipped() {
        let found = vec![issue("7", &["conyard"], false, ready())];
        let looks = look(found, "conyard", &[]);
        assert_eq!(looks.len(), 1);
        assert_eq!(
            looks[0].skip.as_deref(),
            Some("it was opened by someone else")
        );
    }

    /// A task added before stays left out, whatever became of it.
    #[test]
    fn an_issue_of_a_known_task_is_skipped() {
        let looks = look(mine(), "conyard", &["7".to_string()]);
        assert_eq!(
            looks[0].skip.as_deref(),
            Some("it was added before, so it is never added by itself again")
        );
        // Another key does not block it.
        assert!(
            look(mine(), "conyard", &["8".to_string()])
                .iter()
                .all(|l| l.skip.is_none())
        );
    }

    #[test]
    fn an_issue_without_a_task_block_is_skipped_with_its_reason() {
        let found = vec![issue("7", &["conyard"], true, Err("no task block".into()))];
        let looks = look(found, "conyard", &[]);
        assert_eq!(looks[0].skip.as_deref(), Some("no task block"));
    }

    /// The first reason that fits wins.
    #[test]
    fn someone_else_and_known_before_take_the_first_reason() {
        let found = vec![issue("7", &["conyard"], false, ready())];
        let looks = look(found, "conyard", &["7".to_string()]);
        assert_eq!(
            looks[0].skip.as_deref(),
            Some("it was opened by someone else")
        );
    }

    #[test]
    fn an_empty_label_takes_nothing() {
        assert!(look(mine(), "", &[]).is_empty());
        assert!(look(mine(), "", &["7".to_string()]).is_empty());
    }

    /// One line for each issue, and the last line counts how many would be taken.
    #[test]
    fn each_issue_gets_one_line_and_the_last_counts_them() {
        let looks = look(
            vec![
                issue("12", &["conyard"], true, ready()),
                issue("13", &["conyard"], false, ready()),
            ],
            "conyard",
            &[],
        );
        assert_eq!(
            lines(&looks, "conyard"),
            [
                "#12 would be taken: Issue 12",
                "#13 is skipped, it was opened by someone else: Issue 13",
                "1 of 2 issues with the label conyard would be taken. This only looks; nothing was added.",
            ]
        );
    }

    /// One issue is one issue, and nothing leaves the last line.
    #[test]
    fn one_issue_and_no_issue_each_say_their_own_word() {
        let one = look(mine(), "conyard", &[]);
        assert_eq!(
            lines(&one, "conyard").last().unwrap(),
            "1 of 1 issue with the label conyard would be taken. This only looks; nothing was added."
        );
        assert_eq!(
            lines(&[], "conyard"),
            ["No open issue has the label conyard."]
        );
    }

    /// A long title is cut to 80 letters and loses its control characters.
    #[test]
    fn a_long_title_with_control_characters_is_short_and_plain() {
        let mut found = issue("12", &["conyard"], true, ready());
        found.title = format!("a\u{7}{}", "b".repeat(90) + "tail");
        let looks = look(vec![found], "conyard", &[]);
        assert_eq!(
            lines(&looks, "conyard")[0],
            format!("#12 would be taken: a{}", "b".repeat(79))
        );
    }
}
