//! A look only suggests. It says which issues of one label Conyard would take,
//! and why it would not take the others. The owner approves before any start,
//! so nothing here writes a task or changes its state.
//! It reads no file, no clock and no network.

use crate::sources::Found;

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
}
