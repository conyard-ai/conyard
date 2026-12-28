//! Read-only story of one task: contract, attempts, checks, steps and decisions.
//! Never writes task state or creates files (docs/UI.md layers).

use crate::{
    queue::{self, Queue},
    settings::Settings,
};
use serde_json::Value;
use std::{fs, path::Path};

/// Newest entries kept; older ones are dropped with a note.
const MAX_ENTRIES: usize = 2000;
/// Cap on the patch text read for the diff, so one huge file cannot stall a request.
const MAX_PATCH_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone)]
pub struct Story {
    pub id: i64,
    pub goal: String,
    pub done_when: String,
    pub paths: Vec<String>,
    pub not: Vec<String>,
    pub state: queue::State,
    pub reason: Option<String>,
    pub priority: i64,
    /// Last folder name only, never a full path.
    pub project: String,
    pub issue: Option<u64>,
    pub worker: Option<String>,
    pub local: Option<bool>,
    pub pull_request: Option<String>,
    pub patch: Option<String>,
    pub attempts: Vec<Attempt>,
    /// Decisions, agent steps, checks and links in time order over all attempts.
    pub entries: Vec<Entry>,
    /// Set when entries were cut or a run folder is gone.
    pub note: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Attempt {
    pub number: i64,
    pub worker: String,
    pub started: i64,
    pub ended: Option<i64>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub result_reason: Option<String>,
    pub flags: Vec<String>,
    pub checks: Vec<Check>,
    pub steps: Vec<Step>,
    /// True when the database knows an attempt but its `runs/<task>/<n>` folder is gone.
    pub logs_removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub command: String,
    pub passed: bool,
    pub ended: String,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub at: i64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Decision,
    Step,
    Check,
    Link,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Decision => "Decision",
            Self::Step => "Step",
            Self::Check => "Check",
            Self::Link => "Link",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub at: i64,
    pub attempt: Option<i64>,
    pub kind: Kind,
    pub text: String,
}

/// Whether a task exists, so a route can tell "no task" from "cannot read".
pub fn exists(conyard_home: &Path, id: i64) -> Result<bool, String> {
    let queue = Queue::open_read_only(conyard_home)?;
    Ok(queue.task(id).is_ok())
}

/// Everything the task panel shows for one task, with attempts oldest first.
pub fn read(conyard_home: &Path, id: i64) -> Result<Story, String> {
    let queue = Queue::open_read_only(conyard_home)?;
    let task = queue.task(id)?;
    let timeline = queue.timeline(id)?;
    let rows = queue.attempts(id)?;
    let settings = read_settings(conyard_home);
    let issue = queue.source(id).ok().and_then(|(source, key)| {
        if source == "github" {
            key.parse::<u64>().ok()
        } else {
            None
        }
    });
    let pull_request = queue.publication(id).ok().flatten().and_then(|p| p.url);
    let patch = queue.patch(id)?.and_then(read_patch);

    let mut attempts = Vec::with_capacity(rows.len());
    let mut entries = Vec::new();
    let mut missing_logs = 0usize;
    for (at, attempt, kind, data) in timeline {
        let (kind, text) = event_entry(&kind, &data);
        entries.push(Entry {
            at,
            attempt,
            kind,
            text,
        });
    }
    for row in &rows {
        let dir = conyard_home
            .join("runs")
            .join(id.to_string())
            .join(row.n.to_string());
        let result = fs::read_to_string(dir.join("result.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let log = fs::read_to_string(dir.join("events.jsonl")).unwrap_or_default();
        let check_log = fs::read_to_string(dir.join("check-result.log")).unwrap_or_default();
        let logs_removed = !dir.is_dir();
        if logs_removed {
            missing_logs += 1;
        }
        let steps = parse_steps(&log, row);
        let checks = parse_checks(&check_log);
        for step in &steps {
            entries.push(Entry {
                at: step.at,
                attempt: Some(row.n),
                kind: Kind::Step,
                text: step.text.clone(),
            });
        }
        for c in &checks {
            let word = if c.passed { "passed" } else { "failed" };
            entries.push(Entry {
                at: row.ended_at.unwrap_or(row.started_at),
                attempt: Some(row.n),
                kind: Kind::Check,
                text: shorten(&format!("{} — {word} [{}]", c.command, c.ended), 200),
            });
        }
        attempts.push(Attempt {
            number: row.n,
            worker: row.worker.clone(),
            started: row.started_at,
            ended: row.ended_at,
            tokens_in: row.tokens_in,
            tokens_out: row.tokens_out,
            result_reason: result
                .as_ref()
                .and_then(|r| r["reason"].as_str())
                .map(String::from)
                .or_else(|| row.stop_reason.clone()),
            flags: result
                .as_ref()
                .and_then(|r| r["flags"].as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default(),
            checks,
            steps,
            logs_removed,
        });
    }

    // Stable sort keeps queue decisions before steps of the same second.
    entries.sort_by_key(|e| e.at);
    let mut note = (missing_logs > 0).then(|| {
        let word = if missing_logs == 1 {
            "attempt"
        } else {
            "attempts"
        };
        format!("Logs are gone for {missing_logs} {word}.")
    });
    if entries.len() > MAX_ENTRIES {
        let extra = entries.len() - MAX_ENTRIES;
        entries.drain(..extra);
        let cut = format!("Showing the newest {MAX_ENTRIES} entries; {extra} earlier left out.");
        note = Some(match note {
            Some(prev) => format!("{prev} {cut}"),
            None => cut,
        });
    }

    let local = newest_result(conyard_home, id, &rows)
        .and_then(|r| r["local"].as_bool())
        .or_else(|| settings_local(&settings, task.worker.as_deref()));

    Ok(Story {
        id,
        goal: task.contract.goal,
        done_when: task.contract.done_when,
        paths: task.contract.paths,
        not: task.contract.not,
        state: task.state,
        reason: task.reason,
        priority: task.priority,
        project: folder(&task.project),
        issue,
        worker: task.worker,
        local,
        pull_request,
        patch,
        attempts,
        entries,
        note,
    })
}

fn read_settings(conyard_home: &Path) -> Settings {
    fs::read_to_string(conyard_home.join("settings.toml"))
        .ok()
        .and_then(|text| toml::from_str::<Settings>(&text).ok())
        .unwrap_or(Settings {
            workers: Vec::new(),
        })
}

fn settings_local(settings: &Settings, name: Option<&str>) -> Option<bool> {
    settings
        .workers
        .iter()
        .find(|w| Some(w.name.as_str()) == name || Some(w.model.as_str()) == name)
        .map(|w| w.local)
}

fn newest_result(conyard_home: &Path, id: i64, rows: &[queue::AttemptRow]) -> Option<Value> {
    rows.iter().rev().find_map(|row| {
        fs::read_to_string(
            conyard_home
                .join("runs")
                .join(id.to_string())
                .join(row.n.to_string())
                .join("result.json"),
        )
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    })
}

fn read_patch(path: String) -> Option<String> {
    let bytes = fs::read(&path).ok()?;
    let bytes = &bytes[..bytes.len().min(MAX_PATCH_BYTES)];
    Some(String::from_utf8_lossy(bytes).into_owned())
}

fn folder(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_string())
}

/// Queue events become decisions or links; broken text is made printable.
fn event_entry(kind: &str, data: &str) -> (Kind, String) {
    let (kind, label) = match kind {
        "pull_request" => (Kind::Link, "Pull request"),
        "publishing" => (Kind::Link, "Branch"),
        "added" => (Kind::Decision, "Added"),
        other => (Kind::Decision, other),
    };
    let label: String = label
        .split('_')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let data = plain(data);
    let data = data.lines().next().unwrap_or("").trim();
    let text = if data.is_empty() {
        label
    } else {
        shorten(&format!("{label}: {data}"), 200)
    };
    (kind, text)
}

/// Parses check-result.log: `$ command`, output lines, `[exit code 0]`.
fn parse_checks(log: &str) -> Vec<Check> {
    let mut out = Vec::new();
    let mut current: Option<Check> = None;
    for line in log.lines() {
        if let Some(command) = line.strip_prefix("$ ") {
            if let Some(done) = current.take() {
                out.push(done);
            }
            current = Some(Check {
                command: plain(command.trim()),
                passed: false,
                ended: String::new(),
                output: String::new(),
            });
        } else if let Some(mut c) = current.take() {
            if line.starts_with('[') && line.ends_with(']') && line.len() > 2 {
                c.ended = plain(&line[1..line.len() - 1]);
                c.passed = c.ended == "exit code 0";
                out.push(c);
            } else {
                if !c.output.is_empty() {
                    c.output.push('\n');
                }
                c.output.push_str(&plain(line));
                current = Some(c);
            }
        }
    }
    if let Some(last) = current {
        out.push(last);
    }
    for c in &mut out {
        c.output = last_chars(&c.output, 4000);
    }
    out
}

/// The last `max` characters, cut on a character boundary.
fn last_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let skip = count - max;
    let cut = text.char_indices().nth(skip).map_or(text.len(), |(i, _)| i);
    text[cut..].to_string()
}

/// Parses raw agent steps into plain text with unix timestamps.
fn parse_steps(text: &str, row: &queue::AttemptRow) -> Vec<Step> {
    let mut first: Option<u64> = None;
    let mut steps = Vec::new();
    for raw in text.lines() {
        let Ok(event) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let at = event["timestamp"].as_u64().map_or(row.started_at, |t| {
            // OpenCode reports epoch milliseconds; epoch seconds work too.
            let ms = if (1_000_000_000..100_000_000_000).contains(&t) {
                t.saturating_mul(1000)
            } else {
                t
            };
            let base = *first.get_or_insert(ms);
            row.started_at
                .saturating_add(i64::try_from(ms.saturating_sub(base) / 1000).unwrap_or(i64::MAX))
        });
        let part = &event["part"];
        let (tool, detail) = match event["type"].as_str() {
            Some("text") => ("says", part["text"].as_str().unwrap_or("")),
            Some("tool_use") => {
                let input = &part["state"]["input"];
                let detail = ["command", "pattern", "path", "file_path"]
                    .into_iter()
                    .find_map(|key| input[key].as_str())
                    .unwrap_or("");
                (part["tool"].as_str().unwrap_or("?"), detail)
            }
            _ => continue,
        };
        let detail = plain(detail);
        let detail = detail.lines().next().unwrap_or("");
        let line = shorten(&format!("{} {}", plain(tool), detail), 200);
        if !line.is_empty() {
            steps.push(Step { at, text: line });
        }
    }
    steps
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

fn shorten(text: &str, max: usize) -> String {
    text.chars()
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intake::Contract;
    use serde_json::json;

    fn contract(goal: &str) -> Contract {
        Contract::parse(&format!(
            "goal='{goal}'\ndone_when='checks pass'\nkind='code'\npaths=['src/a.rs']\nnot=['.conyard/**']"
        ))
        .unwrap()
    }

    fn add(q: &mut Queue, key: &str) -> i64 {
        q.add(&queue::New {
            project: Path::new("/projects/demo"),
            source: "github",
            source_key: key,
            contract: &contract("Fix rounding"),
            worker: Some("w"),
            priority: 1,
        })
        .unwrap()
        .0
    }

    fn claim(q: &mut Queue, id: i64) -> queue::Claim {
        let owner = queue::Owner {
            pid: 1,
            started: "x".into(),
        };
        q.claim(Some(id), &owner, |_| Ok(("w".into(), "sha".into())))
            .unwrap()
            .unwrap()
    }

    fn finish(
        q: &mut Queue,
        c: &queue::Claim,
        state: queue::State,
        tokens: u64,
        patch: Option<&str>,
    ) {
        q.step(c, queue::State::Checking).unwrap();
        q.finish(
            c,
            &queue::Ending {
                state,
                reason: Some("done"),
                session: None,
                patch,
                tokens_in: tokens,
                tokens_out: tokens * 2,
            },
        )
        .unwrap();
    }

    #[test]
    fn reads_two_attempts_checks_steps_and_entries_in_time_order() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let id = add(&mut q, "126");
        let path = home.path().join("changes.patch");
        fs::write(
            &path,
            "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-x\n+y\n",
        )
        .unwrap();
        let first = claim(&mut q, id);
        finish(&mut q, &first, queue::State::NeedsYou, 100, None);
        // A second attempt follows after the user sends it back to the queue.
        q.decide(id, queue::State::Queued, None).unwrap();
        let second = claim(&mut q, id);
        finish(
            &mut q,
            &second,
            queue::State::Review,
            200,
            Some(path.to_str().unwrap()),
        );
        q.reserve(id, "branch", "commit").unwrap();
        q.record_pull_request(id, "https://github.com/o/r/pull/404")
            .unwrap();
        drop(q);

        for (n, token_count) in [(1, 100), (2, 200)] {
            let dir = home
                .path()
                .join("runs")
                .join(id.to_string())
                .join(n.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("result.json"),
                json!({
                    "reason": "checks failed",
                    "flags": ["deleted lines"],
                    "local": false,
                    "tokens_in": token_count,
                    "tokens_out": token_count * 2,
                })
                .to_string(),
            )
            .unwrap();
            let lines = [
                json!({
                    "type": "tool_use",
                    "timestamp": 1_798_000_000_000_u64,
                    "part": {"tool": "edit", "state": {"input": {"path": "src/a.rs"}}}
                })
                .to_string(),
                json!({
                    "type": "text",
                    "timestamp": 1_798_000_004_000_u64,
                    "part": {"text": "hello\nsecond line"}
                })
                .to_string(),
                "{broken json".to_string(),
            ];
            fs::write(dir.join("events.jsonl"), lines.join("\n")).unwrap();
            fs::write(
                dir.join("check-result.log"),
                format!(
                    "$ cargo test --lib\n{}\n[exit code {}]\n",
                    "x".repeat(5000),
                    if n == 1 { 1 } else { 0 }
                ),
            )
            .unwrap();
        }

        let s = read(home.path(), id).unwrap();
        assert_eq!(
            (s.goal.as_str(), s.done_when.as_str()),
            ("Fix rounding", "checks pass")
        );
        assert_eq!(s.paths, vec!["src/a.rs"]);
        assert_eq!(s.not, vec![".conyard/**"]);
        assert_eq!(s.project, "demo");
        assert_eq!(s.issue, Some(126));
        assert_eq!(s.state, queue::State::Review);
        assert_eq!(s.priority, 1);
        assert_eq!(s.local, Some(false));
        assert_eq!(
            s.pull_request.as_deref(),
            Some("https://github.com/o/r/pull/404")
        );
        assert!(s.patch.as_deref().unwrap().contains("+y"));
        assert_eq!(s.attempts.len(), 2);
        assert_eq!((s.attempts[0].number, s.attempts[1].number), (1, 2));
        assert_eq!(
            (s.attempts[0].tokens_in, s.attempts[1].tokens_out),
            (100, 400)
        );
        assert_eq!(
            s.attempts[0].result_reason.as_deref(),
            Some("checks failed")
        );
        assert_eq!(s.attempts[0].flags, vec!["deleted lines"]);
        assert!(!s.attempts[0].logs_removed && !s.attempts[1].logs_removed);
        assert_eq!(
            s.attempts[0]
                .steps
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>(),
            vec!["edit src/a.rs", "says hello"]
        );
        assert!(s.attempts[0].steps[0].at < s.attempts[0].steps[1].at);
        assert_eq!(s.attempts[0].checks.len(), 1);
        assert_eq!(s.attempts[0].checks[0].command, "cargo test --lib");
        assert!(!s.attempts[0].checks[0].passed);
        assert_eq!(s.attempts[0].checks[0].ended, "exit code 1");
        assert!(s.attempts[1].checks[0].passed);
        assert_eq!(s.attempts[0].checks[0].output.chars().count(), 4000);

        let times: Vec<i64> = s.entries.iter().map(|e| e.at).collect();
        assert!(
            times.windows(2).all(|w| w[0] <= w[1]),
            "entries are not in time order"
        );
        assert!(
            s.entries
                .iter()
                .any(|e| e.kind == Kind::Step && e.text == "edit src/a.rs")
        );
        assert!(s.entries.iter().any(|e| e.kind == Kind::Check));
        assert!(
            s.entries
                .iter()
                .any(|e| e.kind == Kind::Link && e.text.contains("pull/404"))
        );
        assert!(
            s.entries
                .iter()
                .any(|e| e.kind == Kind::Decision && e.text.contains("Added"))
        );
        assert!(s.note.is_none());
        assert!(exists(home.path(), id).unwrap());
        assert!(!exists(home.path(), id + 99).unwrap());
    }

    #[test]
    fn missing_folder_says_logs_removed_and_broken_lines_are_skipped() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let id = add(&mut q, "127");
        let c = claim(&mut q, id);
        finish(&mut q, &c, queue::State::Review, 10, None);
        drop(q);

        let s = read(home.path(), id).unwrap();
        assert_eq!(s.attempts.len(), 1);
        assert!(s.attempts[0].logs_removed);
        assert!(s.attempts[0].steps.is_empty());
        assert!(s.attempts[0].checks.is_empty());
        assert!(
            s.note
                .as_deref()
                .unwrap()
                .contains("Logs are gone for 1 attempt")
        );

        // Broken lines in an existing folder are tolerated.
        let dir = home.path().join("runs").join(id.to_string()).join("1");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("events.jsonl"), "{oops\n[]\n").unwrap();
        fs::write(
            dir.join("check-result.log"),
            "$ cargo test\n[not a real ending]\n",
        )
        .unwrap();
        let s = read(home.path(), id).unwrap();
        assert!(!s.attempts[0].logs_removed);
        assert!(s.attempts[0].steps.is_empty());
        assert_eq!(s.attempts[0].checks.len(), 1);
        assert!(!s.attempts[0].checks[0].passed);
    }

    #[test]
    fn entries_keep_only_the_newest_two_thousand_with_a_note() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let id = add(&mut q, "128");
        let c = claim(&mut q, id);
        finish(&mut q, &c, queue::State::Review, 1, None);
        drop(q);

        let dir = home.path().join("runs").join(id.to_string()).join("1");
        fs::create_dir_all(&dir).unwrap();
        let mut lines = Vec::new();
        for n in 0..2100 {
            lines.push(
                json!({
                    "type": "text",
                    "timestamp": 1_798_000_000_000_u64 + n * 1000,
                    "part": {"text": format!("says line {n}")}
                })
                .to_string(),
            );
        }
        fs::write(dir.join("events.jsonl"), lines.join("\n")).unwrap();

        let s = read(home.path(), id).unwrap();
        assert_eq!(s.entries.len(), MAX_ENTRIES);
        assert!(s.entries.iter().any(|e| e.text == "says says line 2099"));
        assert!(!s.entries.iter().any(|e| e.text == "says says line 0"));
        assert!(s.note.as_deref().unwrap().contains("2000"));
    }

    #[test]
    fn an_unknown_task_is_not_an_error_but_a_plain_message() {
        let home = tempfile::tempdir().unwrap();
        Queue::open(home.path()).unwrap();
        let err = read(home.path(), 404).unwrap_err();
        assert_eq!(err, "there is no task 404");
    }
}
