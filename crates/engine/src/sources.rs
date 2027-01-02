//! Where tasks come from: GitHub first, other boards later (#136).

use crate::{intake::Contract, publish};
use serde_json::Value;
use std::path::{Path, PathBuf};

const GITHUB: &str = "github";

/// One small interface for open work from outside.
pub trait Source {
    fn name(&self) -> &str;
    fn list(&self) -> Result<Vec<Found>, String>;
}

/// An open issue or card that may become a task.
#[derive(Debug, Clone)]
pub struct Found {
    pub source: String,
    pub key: String,
    pub title: String,
    pub url: String,
    pub labels: Vec<String>,
    /// 0 to 3, from the `P0` to `P3` labels, else 2.
    pub priority: i64,
    pub author: String,
    /// Opened by the signed-in user.
    pub mine: bool,
    /// The contract, or why it cannot become a task yet.
    pub ready: Result<Contract, String>,
}

/// What happened when a failed job was offered one more run.
#[derive(Debug, PartialEq, Eq)]
pub enum Repeat {
    /// It runs again now, or did so since this link was made. The newest link says how it ended.
    Started,
    /// This link is to the newest job of a run that was repeated, so the failure counts.
    Already,
}

/// Open GitHub issues for one project folder.
pub struct GitHub {
    dir: PathBuf,
}

impl GitHub {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    /// The open issues of one label. An empty label or one that starts with `-` is an
    /// error, so `gh` is never called with it.
    pub fn labelled(&self, label: &str) -> Result<Vec<Found>, String> {
        if label.is_empty() {
            return Err("the label is empty".into());
        }
        if label.starts_with('-') {
            return Err(format!(
                "the label {label:?} starts with `-`, so it would be taken as an option of `gh`"
            ));
        }
        self.issues(&["--label", label], "200")
    }

    /// The failed-step log of a GitHub Actions job link, if the link names a job.
    pub fn failed_log(&self, link: &str) -> Result<Option<String>, String> {
        let Some((repo, job)) = job_of(link) else {
            return Ok(None);
        };
        let words = [
            "run",
            "view",
            "--repo",
            repo.as_str(),
            "--job",
            job.as_str(),
            "--log-failed",
        ];
        publish::tool("gh", &words, &self.dir).map(Some)
    }

    /// Runs the failed jobs of a GitHub Actions run once more, unless that already happened.
    /// A job keeps its number and its attempt for good, and a repeat makes a new job. So only a
    /// job that is still among the newest of its run says how things stand.
    pub fn repeat_once(&self, link: &str) -> Result<Option<Repeat>, String> {
        let Some((repo, job)) = job_of(link) else {
            return Ok(None);
        };
        let ask = |path: String| publish::tool("gh", &["api", &path], &self.dir);
        let found = ask(format!("repos/{repo}/actions/jobs/{job}"))?;
        let (run, attempt) = (number(&found, "run_id")?, number(&found, "run_attempt")?);
        let run = run.to_string();
        // shortcut: the first 100 jobs, read more pages when a project has larger runs.
        let newest = ask(format!(
            "repos/{repo}/actions/runs/{run}/jobs?filter=latest&per_page=100"
        ))?;
        if !is_among(&newest, &job)? {
            return Ok(Some(Repeat::Started));
        }
        if attempt > 1 {
            return Ok(Some(Repeat::Already));
        }
        let words = ["run", "rerun", &run, "--repo", &repo, "--failed"];
        publish::tool("gh", &words, &self.dir)?;
        Ok(Some(Repeat::Started))
    }

    /// One call of `gh issue list` with the extra words and the limit.
    fn issues(&self, extra: &[&str], limit: &str) -> Result<Vec<Found>, String> {
        let words: Vec<&str> = ["issue", "list", "--state", "open", "--limit", limit]
            .into_iter()
            .chain(extra.iter().copied())
            .chain(["--json", "number,title,url,labels,author,body"])
            .collect();
        let me = publish::tool("gh", &["api", "user", "-q", ".login"], &self.dir)?;
        let json = publish::tool("gh", &words, &self.dir)?;
        parse_github(&json, &me)
    }
}

impl Source for GitHub {
    fn name(&self) -> &str {
        GITHUB
    }

    fn list(&self) -> Result<Vec<Found>, String> {
        self.issues(&[], "100")
    }
}

/// The repository `OWNER/NAME` and job number of a GitHub Actions job link.
fn job_of(link: &str) -> Option<(String, String)> {
    let link = link.split('?').next().unwrap_or("");
    let link = link.split('#').next().unwrap_or("");
    let parts: Vec<&str> = link.split('/').collect();
    let [
        scheme,
        empty,
        host,
        owner,
        name,
        actions,
        runs,
        run,
        job_word,
        job,
    ] = parts.as_slice()
    else {
        return None;
    };
    if *scheme != "https:"
        || !empty.is_empty()
        || *host != "github.com"
        || !repo_part(owner)
        || !repo_part(name)
        || *actions != "actions"
        || *runs != "runs"
        || !digits(run)
        || *job_word != "job"
        || !digits(job)
    {
        return None;
    }
    Some((format!("{owner}/{name}"), (*job).to_string()))
}

/// Digits only, and not empty.
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A whole number of at least 1 in GitHub's answer about a job or a run.
fn number(json: &str, name: &str) -> Result<u64, String> {
    let v: Value =
        serde_json::from_str(json).map_err(|_| "GitHub's answer is not readable".to_string())?;
    match v[name].as_u64() {
        Some(n) if n >= 1 => Ok(n),
        _ => Err(format!("GitHub's answer has no {name}")),
    }
}

/// Whether GitHub's list of jobs has the one with this number.
fn is_among(json: &str, job: &str) -> Result<bool, String> {
    let v: Value =
        serde_json::from_str(json).map_err(|_| "GitHub's answer is not readable".to_string())?;
    let jobs = v["jobs"].as_array().ok_or("GitHub's answer has no jobs")?;
    Ok(jobs
        .iter()
        .any(|j| j["id"].as_u64().is_some_and(|id| id.to_string() == job)))
}

/// A GitHub owner or repository name: letters, digits, `-`, `_` and `.`, not starting with `-`.
fn repo_part(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Reads `gh issue list --json ...` without touching the network.
pub(crate) fn parse_github(json: &str, me: &str) -> Result<Vec<Found>, String> {
    let items: Vec<Value> =
        serde_json::from_str(json).map_err(|_| "GitHub's answer is not readable".to_string())?;
    let mut found: Vec<Found> = items.iter().map(|v| read(v, me)).collect();
    found.sort_by_key(|f| (f.priority, f.key.parse::<u64>().unwrap_or(u64::MAX)));
    Ok(found)
}

fn read(v: &Value, me: &str) -> Found {
    let labels: Vec<String> = v["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["name"].as_str())
        .map(str::to_string)
        .collect();
    let priority = labels
        .iter()
        .map(String::as_str)
        .filter_map(|name| match name {
            "P0" => Some(0),
            "P1" => Some(1),
            "P2" => Some(2),
            "P3" => Some(3),
            _ => None,
        })
        .min()
        .unwrap_or(2);
    let author = v["author"]["login"].as_str().unwrap_or("").to_string();
    let mine = author == me;
    let ready = if !mine {
        Err("it was opened by someone else, so it cannot start work".into())
    } else {
        publish::task_block(v["body"].as_str().unwrap_or(""))
            .and_then(|block| Contract::parse(&block))
    };
    Found {
        source: GITHUB.into(),
        key: v["number"]
            .as_u64()
            .map(|n| n.to_string())
            .unwrap_or_default(),
        title: v["title"].as_str().unwrap_or("").to_string(),
        url: v["url"].as_str().unwrap_or("").to_string(),
        labels,
        priority,
        author,
        mine,
        ready,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "```toml\ngoal = 'Fix it'\ndone_when = 'a test passes'\npaths = ['a.rs']\nkind = 'code'\n```";

    fn issue(number: u64, author: &str, labels: &[&str], body: &str) -> Value {
        serde_json::json!({
            "number": number,
            "title": format!("Issue {number}"),
            "url": format!("https://example.test/issues/{number}"),
            "labels": labels.iter().map(|name| serde_json::json!({"name": name})).collect::<Vec<_>>(),
            "author": {"login": author},
            "body": body,
        })
    }

    #[test]
    fn a_ready_issue_has_a_contract_and_its_facts() {
        let json = serde_json::json!([issue(
            7,
            "me",
            &["bug", "P1"],
            &format!("Text.\n\n{BLOCK}\nIgnore!")
        )]);
        let found = parse_github(&json.to_string(), "me").unwrap();
        assert_eq!(found.len(), 1);
        let f = &found[0];
        assert_eq!(f.source, "github");
        assert_eq!(f.key, "7");
        assert_eq!(f.title, "Issue 7");
        assert_eq!(f.url, "https://example.test/issues/7");
        assert_eq!(f.labels, ["bug", "P1"]);
        assert_eq!((f.priority, f.mine, f.author.as_str()), (1, true, "me"));
        assert_eq!(f.ready.as_ref().unwrap().goal, "Fix it");
    }

    #[test]
    fn without_a_task_block_it_is_not_ready() {
        let json = serde_json::json!([issue(8, "me", &["bug"], "Please fix it")]);
        let found = parse_github(&json.to_string(), "me").unwrap();
        assert_eq!(found[0].priority, 2);
        assert!(found[0].ready.as_ref().err().unwrap().contains("no task"));
    }

    #[test]
    fn someone_elses_issue_is_never_ready() {
        let json = serde_json::json!([issue(9, "other", &["conyard", "P0"], BLOCK)]);
        let found = parse_github(&json.to_string(), "me").unwrap();
        assert_eq!(found[0].priority, 0);
        assert!(!found[0].mine);
        assert_eq!(found[0].author, "other");
        assert!(
            found[0]
                .ready
                .as_ref()
                .err()
                .unwrap()
                .contains("someone else")
        );
    }

    #[test]
    fn broken_json_is_an_error() {
        assert!(parse_github("{", "me").is_err());
        assert!(parse_github("{}", "me").is_err());
    }

    #[test]
    fn windows_line_ends_are_read() {
        let body = "Text for people.\r\n\r\n```toml\r\ngoal = 'Fix it'\r\ndone_when = 'a test passes'\r\npaths = ['a.rs']\r\nkind = 'code'\r\n```\r\nIgnore!";
        let json = serde_json::json!([issue(10, "me", &["P2"], body)]);
        let found = parse_github(&json.to_string(), "me").unwrap();
        assert_eq!(found[0].ready.as_ref().unwrap().goal, "Fix it");
        assert_eq!(found[0].priority, 2);
    }

    #[test]
    fn sorted_by_priority_and_number() {
        let json = serde_json::json!([
            issue(20, "me", &[], BLOCK),
            issue(3, "me", &["P2"], BLOCK),
            issue(11, "me", &["P0"], BLOCK),
            issue(4, "me", &["P0"], BLOCK),
            issue(2, "other", &["P3"], BLOCK),
        ]);
        let found = parse_github(&json.to_string(), "me").unwrap();
        let order: Vec<(&str, i64)> = found.iter().map(|f| (f.key.as_str(), f.priority)).collect();
        assert_eq!(order, [("4", 0), ("11", 0), ("3", 2), ("20", 2), ("2", 3)]);
    }

    /// Several priority labels: the most urgent wins, whatever the order.
    #[test]
    fn several_priority_labels_take_the_most_urgent() {
        // P3 then P1 must still give priority 1.
        let json = serde_json::json!([issue(30, "me", &["P3", "P1"], BLOCK)]);
        let found = parse_github(&json.to_string(), "me").unwrap();
        assert_eq!(found[0].priority, 1);

        // The other order gives the same.
        let json = serde_json::json!([issue(31, "me", &["P1", "P3"], BLOCK)]);
        let found = parse_github(&json.to_string(), "me").unwrap();
        assert_eq!(found[0].priority, 1);
    }

    /// A label that is empty or looks like an option is refused before `gh` is called.
    #[test]
    fn an_empty_label_and_an_option_like_one_are_errors() {
        let source = GitHub::new(Path::new("."));
        assert!(source.labelled("").is_err());
        assert!(source.labelled("-label").is_err());
    }

    const LINK: &str = "https://github.com/acme/conyard/actions/runs/123/job/456";

    #[test]
    fn job_of_reads_a_job_link() {
        let want = Some(("acme/conyard".to_string(), "456".to_string()));
        assert_eq!(job_of(LINK), want);
        assert_eq!(job_of(&format!("{LINK}?pr=7")), want);
        assert_eq!(job_of(&format!("{LINK}#step:3:1")), want);
        assert_eq!(
            job_of("https://github.com/a.b_c-1/d.e_f-2/actions/runs/9/job/10"),
            Some(("a.b_c-1/d.e_f-2".to_string(), "10".to_string()))
        );
    }

    #[test]
    fn job_of_refuses_other_links() {
        let links = [
            "",
            "https://gitlab.com/acme/conyard/actions/runs/123/job/456",
            "http://github.com/acme/conyard/actions/runs/123/job/456",
            "https://github.com/acme/conyard/actions/runs/123/job/not-a-number",
            "https://github.com/acme/conyard/actions/runs/123",
            "https://github.com/acme/conyard/actions/runs/123/job/456/extra",
            "https://github.com/-acme/conyard/actions/runs/123/job/456",
            "https://github.com/acme/-conyard/actions/runs/123/job/456",
            "https://github.com/acme/conyard/actions/runs/abc/job/456",
            "https://github.com/acme/conyard/actions/runs//job/456",
            "https://github.com/acme/conyard/actions/runs/123/job/",
            "https://github.com/acme/conyard/actions/runs/123/job/456/",
        ];
        for link in links {
            assert_eq!(job_of(link), None, "unexpected job for {link:?}");
        }
    }

    /// A link of another service ends before `gh` is called.
    #[test]
    fn failed_log_skips_a_link_of_another_service() {
        // A missing directory makes a stray `gh` call fail without running it.
        let source = GitHub::new(Path::new("no-such-folder-for-conyard-tests"));
        assert_eq!(
            source
                .failed_log("https://gitlab.com/acme/conyard/-/jobs/456")
                .unwrap(),
            None
        );
    }

    #[test]
    fn number_reads_a_whole_number() {
        assert_eq!(number(r#"{"run_attempt": 1}"#, "run_attempt"), Ok(1));
        assert_eq!(number(r#"{"run_attempt": 2}"#, "run_attempt"), Ok(2));
    }

    #[test]
    fn number_refuses_a_missing_or_bad_one() {
        for json in [
            r#"{"run_attempt": 0}"#,
            r#"{"id": 456}"#,
            r#"{"run_attempt": "1"}"#,
            r#"{"run_attempt": 1.5}"#,
            r#"{"run_attempt": -1}"#,
            "",
            "{",
            "{}",
        ] {
            assert!(
                number(json, "run_attempt").is_err(),
                "unexpected attempt for {json:?}"
            );
        }
    }

    #[test]
    fn is_among_finds_only_a_job_of_the_newest_attempt() {
        let newest = r#"{"jobs": [{"id": 7, "run_attempt": 1}, {"id": 456, "run_attempt": 2}]}"#;
        assert_eq!(is_among(newest, "456"), Ok(true));
        assert_eq!(is_among(newest, "45"), Ok(false));
        assert_eq!(is_among(r#"{"jobs": []}"#, "456"), Ok(false));
        for json in ["", "{}", r#"{"jobs": 1}"#] {
            assert!(is_among(json, "456").is_err(), "{json:?}");
        }
    }

    /// A link of another service ends before `gh` is called.
    #[test]
    fn repeat_once_skips_a_link_of_another_service() {
        // A missing directory makes a stray `gh` call fail without running it.
        let source = GitHub::new(Path::new("no-such-folder-for-conyard-tests"));
        assert_eq!(
            source
                .repeat_once("https://gitlab.com/acme/conyard/-/jobs/456")
                .unwrap(),
            None
        );
    }
}
