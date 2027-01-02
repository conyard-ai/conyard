//! Read-only story of one task: contract, attempts, checks, steps and decisions.
//! Never writes task state or creates files (docs/UI.md layers).

use crate::{
    grades, overview, process,
    queue::{self, Queue, reviews::Kept},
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
    pub code_review: CodeReview,
}

/// What is known about the code review of the pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeReview {
    /// Whether the newest commit was read. None without a pull request.
    pub answer: Option<queue::CodeReview>,
    /// Who reads right now, and since when.
    pub reading: Option<(String, i64)>,
    /// What each reading did and found, the newest first.
    pub kept: Vec<Kept>,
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
    /// The report card of a verified result; nothing when it was not verified.
    pub card: Option<Vec<grades::Entry>>,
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

/// Why a task stopped, in plain words: what happened, why, and what to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    pub what: String,
    pub cause: String,
    pub next: String,
}

/// Fixed wording from run.rs, runner.rs, verify.rs, work.rs and limits.rs, in the
/// order they are matched. Reason strings may carry logs or agent words after the
/// fixed part. Anything else gets a general explanation, and no reason text is shown back.
const REASONS: &[(&str, &str, &str, &str)] = &[
    (
        "the checks already fail before any change",
        "The checks failed before the task started.",
        "The project's checks do not pass on the untouched code.",
        "Fix the checks, approve them with `conyard enable`, then run `conyard retry ID`.",
    ),
    (
        "no test names could be read",
        "Conyard could not read any test names.",
        "The check output has no test names to compare with later runs.",
        "Add -v to the unittest or pytest check, then run `conyard retry ID`.",
    ),
    (
        "this project is new or its",
        "The project's checks are not approved.",
        "The project is new, or its settings changed since they were approved.",
        "Review and approve the checks with `conyard enable`.",
    ),
    (
        "stopped, because it wrote more than",
        "A check wrote too much output.",
        "Its output went past the limit Conyard can read.",
        "Make the check quieter, then run `conyard retry ID`.",
    ),
    (
        "the tidy command failed",
        "The tidy step failed.",
        "The command that prepares the files before the checks did not pass.",
        "Fix what tidy reported, then run `conyard retry ID`.",
    ),
    (
        "the checks pass even with a planted test",
        "The checks could not be trusted.",
        "They passed even with a test that had to fail.",
        "Fix the checks, approve them with `conyard enable`, then run `conyard retry ID`.",
    ),
    (
        "the test runner stopped before its own summary",
        "The test runner did not finish its summary.",
        "Passing lines appeared, but the runner's own summary was missing.",
        "Fix the checks, approve them with `conyard enable`, then run `conyard retry ID`.",
    ),
    (
        "a bug fix needs a new test",
        "The fix has no new test.",
        "A bug fix must add a test that fails without the change.",
        "Add a new test in a test file, then run `conyard retry ID`.",
    ),
    (
        "no new test ran and passed",
        "No new test passed.",
        "The task needs a test that runs and passes on the result.",
        "Add a new test in a test file, then run `conyard retry ID`.",
    ),
    (
        "the new test must be in a test file of its own",
        "The new test is not in a test file of its own.",
        "A bug fix needs its new test in a test file Conyard can run on the old code.",
        "Put the test into a new test file of its own, then run `conyard retry ID`.",
    ),
    (
        "the new test did not run on the old code",
        "The new test could not run on the old code.",
        "Nobody saw it fail there, so it does not show the bug.",
        "Write a test that uses only what was there before the fix, then run `conyard retry ID`.",
    ),
    (
        "the new test also passes on the old code",
        "The new test does not show the bug.",
        "It passed on the old code, so it does not prove the fix.",
        "Write a test that fails without the fix, then run `conyard retry ID`.",
    ),
    (
        "the new tests still pass when the behaviour is broken",
        "The new tests do not catch the broken behaviour.",
        "They still passed after the behaviour named in the contract was broken.",
        "Make the tests fail when that behaviour breaks, then run `conyard retry ID`.",
    ),
    // Repeated tries come before the underlying stop, which may be silence.
    (
        "times in a row",
        "The task failed several times in a row.",
        "The worker kept failing or staying silent on repeated tries.",
        "Check the connection, then run `conyard retry ID`.",
    ),
    (
        "the agent repeated the same step",
        "The agent got stuck repeating itself.",
        "It sent the same step again and again without getting anywhere.",
        "Split the task: run `conyard cancel ID`, then add smaller tasks.",
    ),
    (
        "the agent used too many tokens",
        "The agent used too many tokens.",
        "The worker hit its token limit for this task.",
        "Split the task: run `conyard cancel ID`, then add smaller tasks.",
    ),
    (
        "the agent reached its time limit",
        "The agent ran out of time.",
        "The task took longer than the worker's time limit.",
        "Split it: run `conyard cancel ID`, then add smaller tasks.",
    ),
    (
        "the agent stopped answering",
        "The agent stopped answering.",
        "The worker sent no output for too long.",
        "Check the connection, then run `conyard retry ID`.",
    ),
    (
        "lines, the limit is",
        "The change was too large.",
        "It changed more lines than the project's diff limit allows.",
        "Split it: run `conyard cancel ID`, then add smaller tasks.",
    ),
    (
        "is outside the task's paths",
        "The agent changed a file outside the task's paths.",
        "The task only permits changes to the paths in its contract.",
        "If the file is needed, run `conyard cancel ID` and add the task with this path.",
    ),
    (
        "is an existing test the task does not name",
        "The agent changed an existing test the task does not name.",
        "Existing tests may only be changed when the contract names them.",
        "If the test must change, run `conyard cancel ID` and add the task with this path.",
    ),
    (
        "is protected",
        "The agent changed a protected file.",
        "Protected files cannot be changed by a task.",
        "Keep the change out of protected files, then run `conyard retry ID`.",
    ),
    (
        "is a binary file",
        "The agent changed a binary file.",
        "Binary files cannot be checked as plain changes.",
        "Keep binary files out of the change, then run `conyard retry ID`.",
    ),
    (
        "is a nested repository",
        "The agent added a nested repository.",
        "A task cannot add a nested repository to the project.",
        "Remove the nested repository, then run `conyard retry ID`.",
    ),
    // More specific path rules before the general check verdict.
    (
        "links to a place outside the project",
        "The change links outside the project.",
        "A task may only point to files inside the project.",
        "Remove that link, then run `conyard retry ID`.",
    ),
    (
        "the checks fail",
        "The checks failed on the result.",
        "The changed code did not pass the project's checks.",
        "Fix what failed, then run `conyard retry ID`.",
    ),
    (
        "existing tests changed",
        "Existing tests changed or went missing.",
        "Tests that passed before the task must still exist and pass.",
        "Restore the existing tests, then run `conyard retry ID`.",
    ),
    (
        "files of the project changed while the checks ran",
        "Project files changed while the checks ran.",
        "Code under test may not change the project during a check.",
        "Keep the checks from writing project files, then run `conyard retry ID`.",
    ),
    (
        "the change contains the login",
        "The change contained the agent's login.",
        "Conyard refuses to keep a change that gives away the lent login.",
        "Start again without the login, then run `conyard retry ID`.",
    ),
    (
        "does not answer",
        "The chosen worker does not answer.",
        "The local model server is off or unreachable.",
        "Start the local model, then check it with `conyard doctor`.",
    ),
    (
        "refused the login",
        "The worker refused the login.",
        "Its provider key is missing or not accepted by the local model.",
        "Check the provider key, then test the worker with `conyard doctor`.",
    ),
    // Specific key and config stops before general worker and agent errors.
    (
        "is not in the key store any more",
        "A provider key is missing.",
        "The key for this worker is no longer in the local key store.",
        "Store the key again with `conyard key add`, then run `conyard retry ID`.",
    ),
    (
        "opencode.json",
        "The local model's config is missing or broken.",
        "Conyard needs a valid config with the provider's address.",
        "Write the provider's address into that file, then test the worker with `conyard doctor`.",
    ),
    (
        "no approved model can work now",
        "No approved worker can start.",
        "None of the approved models is ready for tasks.",
        "Choose a working model with `conyard setup`.",
    ),
    (
        "cannot run tasks yet",
        "The chosen worker cannot run tasks.",
        "It is a read-only worker, or it is still on trial and cannot take this task.",
        "Name another worker in the task, or choose one with `conyard setup`, then run `conyard retry ID`.",
    ),
    (
        "it is switched off",
        "The worker is switched off.",
        "Its switch in the local settings is off.",
        "Turn it on with `conyard worker NAME --on`, then run `conyard retry ID`.",
    ),
    (
        "the worker ended on",
        "The worker's end date passed.",
        "The date set for this worker is in the past.",
        "Set a new date with `conyard worker NAME --until YYYY-MM-DD`, then run `conyard retry ID`.",
    ),
    (
        "its plan is used up, it rests",
        "The provider's plan is used up.",
        "The worker waits: its plan is used up, it rests until the provider works again, at most seven days from now.",
        "Wait for the rest to end, or check it with `conyard worker NAME`.",
    ),
    (
        "budget of",
        "The worker used up its budget.",
        "It reached its request or token limit for the last 30 days.",
        "Clear the budget with `conyard worker NAME --clear`, then run `conyard retry ID`.",
    ),
    (
        "is not installed",
        "The agent program is not installed.",
        "The program this worker needs is missing on the local machine.",
        "Install the program, then check it with `conyard doctor`.",
    ),
    (
        "cannot start the agent:",
        "Conyard could not start the agent.",
        "The agent program failed to launch.",
        "Check it with `conyard doctor`, then run `conyard retry ID`.",
    ),
    (
        "the agent failed:",
        "The agent program ended with an error.",
        "The program running the model stopped before finishing the task.",
        "Check it with `conyard doctor`, then run `conyard retry ID`.",
    ),
    (
        "the agent changed nothing",
        "The agent changed nothing.",
        "The attempt produced no usable change to the project's files.",
        "Try the task again with `conyard retry ID`.",
    ),
];

/// Explains a recorded stop reason in plain words, with the next command where there is one.
pub fn explain(reason: &str) -> Explanation {
    // Only the first line is ours. Below it may stand logs or words of the agent.
    let reason = reason.trim_start().lines().next().unwrap_or("");
    let (what, cause, next) = REASONS
        .iter()
        .find(|(needle, ..)| reason.contains(needle))
        .map(|(_, what, cause, next)| (*what, *cause, *next))
        .unwrap_or((
            "The task stopped for another reason.",
            "Conyard could not prove the result, so it needs a closer look.",
            "Read the run log, fix what is wrong, then run `conyard retry ID`.",
        ));
    Explanation {
        what: what.into(),
        cause: cause.into(),
        next: next.into(),
    }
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
        let card = result
            .as_ref()
            .and_then(|r| grades::card(&task.contract, r));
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
            card,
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

    let summary = queue.summaries()?.into_iter().find(|s| s.id == id);
    let mut code_review = CodeReview {
        answer: summary.as_ref().and_then(|s| s.code_review),
        reading: summary.and_then(|s| overview::reading(s.reading.as_ref(), process::started)),
        kept: queue.reviews(id)?,
    };
    code_review.kept.reverse();
    if let Some(card) = attempts.last_mut().and_then(|a| a.card.as_mut()) {
        grades::tell_review(card, code_review.answer);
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
        code_review,
    })
}

fn read_settings(conyard_home: &Path) -> Settings {
    fs::read_to_string(conyard_home.join("settings.toml"))
        .ok()
        .and_then(|text| toml::from_str::<Settings>(&text).ok())
        .unwrap_or_default()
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
        "anyway" => (Kind::Decision, "Added without full preparation"),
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
pub(crate) fn plain(text: &str) -> String {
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
    fn a_task_added_anyway_shows_the_reason_as_a_decision() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let id = add(&mut q, "128");
        q.added_anyway(id, "src/gone.rs is on another branch")
            .unwrap();
        drop(q);

        let s = read(home.path(), id).unwrap();
        assert!(
            s.entries.iter().any(|e| {
                e.kind == Kind::Decision
                    && e.text == "Added without full preparation: src/gone.rs is on another branch"
            }),
            "{:?}",
            s.entries
        );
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
    fn a_verified_result_carries_a_report_card_and_an_unverified_one_none() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let id = add(&mut q, "129");
        let first = claim(&mut q, id);
        finish(&mut q, &first, queue::State::NeedsYou, 1, None);
        // A second attempt follows after the user sends it back to the queue.
        q.decide(id, queue::State::Queued, None).unwrap();
        let second = claim(&mut q, id);
        finish(&mut q, &second, queue::State::Review, 2, None);
        drop(q);

        for (n, verified) in [(1, false), (2, true)] {
            let dir = home
                .path()
                .join("runs")
                .join(id.to_string())
                .join(n.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("result.json"),
                json!({ "verified": verified, "flags": [] }).to_string(),
            )
            .unwrap();
        }

        let s = read(home.path(), id).unwrap();
        assert!(s.attempts[0].card.is_none());
        let card = s.attempts[1].card.as_ref().unwrap();
        let got: Vec<(&str, &str)> = card
            .iter()
            .map(|e| (e.area.name(), e.grade.name()))
            .collect();
        assert_eq!(
            got,
            [
                ("goal", "weak"),
                ("existing behaviour", "proven"),
                ("scope", "proven"),
                ("code quality", "not checked"),
                ("secrets", "weak"),
                ("security", "not checked"),
                ("independent review", "not checked"),
            ]
        );
        assert_eq!(grades::summary(card), (Some(grades::Grade::Weak), 3));
    }

    #[test]
    fn a_story_holds_each_code_review_the_newest_first() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let id = add(&mut q, "1025");
        assert_eq!(
            read(home.path(), id).unwrap().code_review,
            CodeReview::default()
        );

        let claimed = claim(&mut q, id);
        finish(&mut q, &claimed, queue::State::Review, 1, None);
        q.reserve(id, "branch", "c").unwrap();
        q.record_pull_request(id, "https://github.com/o/r/pull/7")
            .unwrap();
        q.begin_review(id, "old", "first").unwrap();
        q.begin_review(id, "c", "second").unwrap();
        let review = read(home.path(), id).unwrap().code_review;
        let commits: Vec<&str> = review.kept.iter().map(|k| k.commit.as_str()).collect();
        assert_eq!(commits, ["c", "old"]);
        assert_eq!(review.answer, Some(queue::CodeReview::Waiting));
        assert_eq!(review.reading, None);
    }

    /// Asks the system for its processes, which a lock does not allow.
    mod needs_lock {
        use super::*;

        #[test]
        fn a_reader_counts_only_while_its_program_runs() {
            let home = tempfile::tempdir().unwrap();
            let mut q = Queue::open(home.path()).unwrap();
            let id = add(&mut q, "1025");
            let claimed = claim(&mut q, id);
            finish(&mut q, &claimed, queue::State::Review, 1, None);
            q.reserve(id, "branch", "c").unwrap();
            q.record_pull_request(id, "https://github.com/o/r/pull/7")
                .unwrap();
            let pid = std::process::id();
            let mut reading = queue::Reading {
                by: "second".into(),
                since: 1000,
                pid,
                started: process::started(pid).unwrap(),
            };
            q.start_reading(id, "c", &reading).unwrap();
            let reader = || read(home.path(), id).unwrap().code_review.reading;
            assert_eq!(reader(), Some(("second".into(), 1000)));

            reading.started = "another start".into();
            q.start_reading(id, "c", &reading).unwrap();
            assert_eq!(reader(), None);
        }
    }

    #[test]
    fn the_code_review_is_said_in_the_newest_card_only() {
        let home = tempfile::tempdir().unwrap();
        let mut q = Queue::open(home.path()).unwrap();
        let id = add(&mut q, "131");
        let first = claim(&mut q, id);
        finish(&mut q, &first, queue::State::NeedsYou, 1, None);
        q.decide(id, queue::State::Queued, None).unwrap();
        let second = claim(&mut q, id);
        finish(&mut q, &second, queue::State::Review, 2, None);
        q.reserve(id, "branch", "c").unwrap();
        q.record_pull_request(id, "https://github.com/o/r/pull/7")
            .unwrap();
        q.record_code_review(id, "c", Some(2)).unwrap();
        drop(q);

        for n in [1, 2] {
            let dir = home
                .path()
                .join("runs")
                .join(id.to_string())
                .join(n.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("result.json"),
                json!({ "verified": true, "flags": [] }).to_string(),
            )
            .unwrap();
        }

        let s = read(home.path(), id).unwrap();
        let old = &s.attempts[0].card.as_ref().unwrap()[6];
        assert_eq!(
            old.evidence,
            "No independent review of the change was recorded."
        );
        let review = &s.attempts[1].card.as_ref().unwrap()[6];
        assert_eq!(review.area, grades::Area::IndependentReview);
        assert_eq!(review.grade, grades::Grade::NotChecked);
        assert_eq!(
            review.evidence,
            "A model read the newest commit and had 2 findings. Nobody proved them yet."
        );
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

    #[test]
    fn explain_covers_every_fixed_reason_in_short_full_sentences() {
        // Real wording from run.rs, runner.rs, verify.rs and work.rs.
        let cases: &[(&str, &str, Option<&str>)] = &[
            (
                "the checks already fail before any change, so nothing was started.\n1 test failed",
                "The checks failed before the task started.",
                Some("conyard enable"),
            ),
            (
                "no test names could be read. unittest and pytest need -v in the check",
                "Conyard could not read any test names.",
                Some("conyard retry ID"),
            ),
            (
                "this project is new or its project.toml changed. Run `conyard enable` to see and approve its checks",
                "The project's checks are not approved.",
                Some("conyard enable"),
            ),
            (
                "the check stopped, because it wrote more than 16 MB",
                "A check wrote too much output.",
                Some("conyard retry ID"),
            ),
            (
                "the tidy command failed: gofmt returned 2",
                "The tidy step failed.",
                Some("conyard retry ID"),
            ),
            (
                "the checks pass even with a planted test that must fail, so their output is forged",
                "The checks could not be trusted.",
                Some("conyard enable"),
            ),
            (
                "the test runner stopped before its own summary",
                "The test runner did not finish its summary.",
                Some("conyard enable"),
            ),
            (
                "a bug fix needs a new test, and none ran",
                "The fix has no new test.",
                Some("conyard retry ID"),
            ),
            (
                "no new test ran and passed",
                "No new test passed.",
                Some("conyard retry ID"),
            ),
            (
                "the new test must be in a test file of its own",
                "The new test is not in a test file of its own.",
                Some("conyard retry ID"),
            ),
            (
                "the new test also passes on the old code, so it does not show the bug",
                "The new test does not show the bug.",
                Some("conyard retry ID"),
            ),
            (
                "the new test did not run on the old code, so it does not show the bug",
                "The new test could not run on the old code.",
                Some("conyard retry ID"),
            ),
            (
                "the new tests still pass when the behaviour is broken",
                "The new tests do not catch the broken behaviour.",
                Some("conyard retry ID"),
            ),
            (
                "the agent reached its time limit",
                "The agent ran out of time.",
                Some("conyard cancel ID"),
            ),
            (
                "the agent stopped answering",
                "The agent stopped answering.",
                Some("conyard retry ID"),
            ),
            (
                "the agent stopped answering; tried 3 times in a row, so check the connection and retry",
                "The task failed several times in a row.",
                Some("conyard retry ID"),
            ),
            (
                "the agent repeated the same step 3 times: bash",
                "The agent got stuck repeating itself.",
                Some("conyard cancel ID"),
            ),
            (
                "the agent used too many tokens in this task",
                "The agent used too many tokens.",
                Some("conyard cancel ID"),
            ),
            (
                "the change has 500 lines, the limit is 400",
                "The change was too large.",
                Some("conyard cancel ID"),
            ),
            (
                "src/other.rs is outside the task's paths",
                "The agent changed a file outside the task's paths.",
                Some("conyard cancel ID"),
            ),
            (
                "tests/old.rs is an existing test the task does not name",
                "The agent changed an existing test the task does not name.",
                Some("conyard cancel ID"),
            ),
            (
                ".conyard/project.toml is protected",
                "The agent changed a protected file.",
                Some("conyard retry ID"),
            ),
            (
                "a/b.png is a binary file",
                "The agent changed a binary file.",
                Some("conyard retry ID"),
            ),
            (
                "a/b is a nested repository",
                "The agent added a nested repository.",
                Some("conyard retry ID"),
            ),
            (
                "crates/x.rs links to a place outside the project",
                "The change links outside the project.",
                Some("conyard retry ID"),
            ),
            (
                "the checks fail",
                "The checks failed on the result.",
                Some("conyard retry ID"),
            ),
            (
                "existing tests changed: x",
                "Existing tests changed or went missing.",
                Some("conyard retry ID"),
            ),
            (
                "files of the project changed while the checks ran: a/b.png",
                "Project files changed while the checks ran.",
                Some("conyard retry ID"),
            ),
            (
                "the change contains the login of the agent. Take it out everywhere",
                "The change contained the agent's login.",
                Some("conyard retry ID"),
            ),
            (
                "local does not answer. Is it running?",
                "The chosen worker does not answer.",
                Some("conyard doctor"),
            ),
            (
                "local runs, but refused the login. Check the key of this provider in your opencode.json",
                "The worker refused the login.",
                Some("conyard doctor"),
            ),
            (
                "the key anon is not in the key store any more. Add it again",
                "A provider key is missing.",
                Some("conyard key add"),
            ),
            (
                "local runs, but cannot read your opencode.json",
                "The local model's config is missing or broken.",
                Some("conyard doctor"),
            ),
            (
                "no approved model can work now. Choose one with `conyard setup`",
                "No approved worker can start.",
                Some("conyard setup"),
            ),
            (
                "direct cannot run tasks yet",
                "The chosen worker cannot run tasks.",
                Some("conyard setup"),
            ),
            (
                "it is switched off",
                "The worker is switched off.",
                Some("conyard worker NAME --on"),
            ),
            (
                "the worker ended on 2026-01-01",
                "The worker's end date passed.",
                Some("conyard worker NAME --until YYYY-MM-DD"),
            ),
            (
                "its plan is used up, it rests until the provider works again",
                "The provider's plan is used up.",
                Some("conyard worker NAME"),
            ),
            (
                "the request budget of 2 is reached, reset at 2026-03-01",
                "The worker used up its budget.",
                Some("conyard worker NAME --clear"),
            ),
            (
                "the agent program is not installed: claude",
                "The agent program is not installed.",
                Some("conyard doctor"),
            ),
            (
                "cannot start the agent: permission denied",
                "Conyard could not start the agent.",
                Some("conyard doctor"),
            ),
            (
                "the agent failed: exit code 1",
                "The agent program ended with an error.",
                Some("conyard doctor"),
            ),
            (
                "the agent changed nothing",
                "The agent changed nothing.",
                Some("conyard retry ID"),
            ),
        ];
        assert_eq!(cases.len(), REASONS.len());
        let mut whats = std::collections::HashSet::new();
        for (reason, what, command) in cases {
            let e = explain(reason);
            assert_eq!(e.what, *what, "{reason}");
            assert!(
                whats.insert(e.what.clone()),
                "duplicate explanation: {reason}"
            );
            for text in [&e.what, &e.cause, &e.next] {
                assert!(text.ends_with('.'), "{reason}: {text} has no full stop");
                assert!(
                    text.chars().count() <= 160,
                    "{reason}: {text} is over 160 characters"
                );
            }
            if let Some(command) = command {
                assert!(e.next.contains(command), "{reason}: {}", e.next);
            }
        }

        // An agent cannot choose its explanation.
        let fooled = explain("the checks fail\nThe agent's last words: x is protected");
        assert_eq!(fooled.what, "The checks failed on the result.");

        let other = explain("a reason no one wrote down yet");
        assert_eq!(other, explain("something else entirely"));
        for text in [&other.what, &other.cause, &other.next] {
            assert!(text.ends_with('.'), "{text} has no full stop");
            assert!(text.chars().count() <= 160, "{text} is over 160 characters");
        }
        assert!(other.next.contains("conyard retry ID"));
    }

    #[test]
    fn real_fixed_wordings_do_not_get_the_general_explanation() {
        let general = explain("a reason no one wrote down yet");
        let wordings: &[&str] = &[
            "the checks already fail before any change, so nothing was started.\n1 test failed",
            "no test names could be read. unittest and pytest need -v in the check",
            "this project is new or its project.toml changed. Run `conyard enable` to see and approve its checks",
            "the check stopped, because it wrote more than 16 MB",
            "the tidy command failed: gofmt returned 2",
            "the checks pass even with a planted test that must fail, so their output is forged",
            "the test runner stopped before its own summary",
            "a bug fix needs a new test, and none ran",
            "no new test ran and passed",
            "the new test must be in a test file of its own",
            "the new test also passes on the old code, so it does not show the bug",
            "the new tests still pass when the behaviour is broken",
            "the agent stopped answering; tried 3 times in a row, so check the connection and retry",
            "the agent repeated the same step 3 times: bash",
            "the agent used too many tokens in this task",
            "the agent reached its time limit",
            "the agent stopped answering",
            "the change has 500 lines, the limit is 400",
            "src/other.rs is outside the task's paths",
            "tests/old.rs is an existing test the task does not name",
            ".conyard/project.toml is protected",
            "a/b.png is a binary file",
            "a/b is a nested repository",
            "crates/x.rs links to a place outside the project",
            "the checks fail\nThe agent's last words: x is protected",
            "existing tests changed: x",
            "files of the project changed while the checks ran: a/b.png",
            "the change contains the login of the agent. Take it out everywhere",
            "local does not answer. Is it running?",
            "local runs, but refused the login. Check the key of this provider in your opencode.json",
            "the key anon is not in the key store any more. Add it again",
            "local runs, but cannot read your opencode.json",
            "no approved model can work now. Choose one with `conyard setup`",
            "direct cannot run tasks yet",
            "it is switched off",
            "the worker ended on 2026-01-01",
            "its plan is used up, it rests until the provider works again",
            "the request budget of 2 is reached, reset at 2026-03-01",
            "the agent program is not installed: claude",
            "cannot start the agent: permission denied",
            "the agent failed: exit code 1",
            "the agent changed nothing",
        ];
        for reason in wordings {
            let e = explain(reason);
            assert_ne!(e.what, general.what, "{reason}");
            assert!(e.next.contains("conyard "), "{reason}: {}", e.next);
        }
    }

    #[test]
    fn each_new_wording_gets_its_own_explanation() {
        let general = explain("a reason no one wrote down yet");
        let cases: &[(&str, &str, &str)] = &[
            (
                "the new test also passes on the old code, so it does not show the bug",
                "The new test does not show the bug.",
                "conyard retry ID",
            ),
            (
                "the new test must be in a test file of its own",
                "The new test is not in a test file of its own.",
                "conyard retry ID",
            ),
            (
                "the new tests still pass when the behaviour is broken",
                "The new tests do not catch the broken behaviour.",
                "conyard retry ID",
            ),
            (
                "a/b.png is a binary file",
                "The agent changed a binary file.",
                "conyard retry ID",
            ),
            (
                "a/b is a nested repository",
                "The agent added a nested repository.",
                "conyard retry ID",
            ),
            (
                "existing tests changed: x",
                "Existing tests changed or went missing.",
                "conyard retry ID",
            ),
            (
                "files of the project changed while the checks ran: a/b.png",
                "Project files changed while the checks ran.",
                "conyard retry ID",
            ),
            (
                "the test runner stopped before its own summary",
                "The test runner did not finish its summary.",
                "conyard enable",
            ),
            (
                "direct cannot run tasks yet",
                "The chosen worker cannot run tasks.",
                "conyard setup",
            ),
        ];
        let mut whats = std::collections::HashSet::new();
        for (reason, what, command) in cases {
            let e = explain(reason);
            assert_ne!(e, general, "{reason}");
            assert_eq!(e.what, *what, "{reason}");
            assert!(whats.insert(e.what.clone()), "{reason}");
            assert!(e.next.contains(command), "{reason}: {}", e.next);
        }
    }

    #[test]
    fn opencode_config_advice_repairs_the_file() {
        let e = explain("local runs, but cannot read your opencode.json");
        assert_eq!(
            e.next,
            "Write the provider's address into that file, then test the worker with `conyard doctor`."
        );
    }

    #[test]
    fn explanations_that_exist_today_stay_the_same() {
        let today: &[(&str, Explanation)] = &[
            (
                "the checks already fail before any change, so nothing was started.\n1 test failed",
                Explanation {
                    what: "The checks failed before the task started.".into(),
                    cause: "The project's checks do not pass on the untouched code.".into(),
                    next: "Fix the checks, approve them with `conyard enable`, then run `conyard retry ID`.".into(),
                },
            ),
            (
                "the agent stopped answering; tried 3 times in a row, so check the connection and retry",
                Explanation {
                    what: "The task failed several times in a row.".into(),
                    cause: "The worker kept failing or staying silent on repeated tries.".into(),
                    next: "Check the connection, then run `conyard retry ID`.".into(),
                },
            ),
            (
                "the checks fail\nThe agent's last words: x is protected",
                Explanation {
                    what: "The checks failed on the result.".into(),
                    cause: "The changed code did not pass the project's checks.".into(),
                    next: "Fix what failed, then run `conyard retry ID`.".into(),
                },
            ),
            (
                "local runs, but refused the login. Check the key of this provider in your opencode.json",
                Explanation {
                    what: "The worker refused the login.".into(),
                    cause: "Its provider key is missing or not accepted by the local model.".into(),
                    next: "Check the provider key, then test the worker with `conyard doctor`.".into(),
                },
            ),
        ];
        for (reason, expected) in today {
            assert_eq!(&explain(reason), expected, "{reason}");
        }
    }

    #[test]
    fn every_fixed_rejection_in_verify_has_an_explanation_of_its_own() {
        let source = include_str!("verify.rs");
        let code = source.split("mod tests").next().unwrap();
        let bytes = code.as_bytes();

        // Blank out comments and literals in a copy, so only code keeps its punctuation.
        let mut masked = bytes.to_vec();
        let mut literals: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
                while i < bytes.len() && bytes[i] != b'\n' {
                    masked[i] = b' ';
                    i += 1;
                }
            } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                let mut depth = 1;
                masked[i] = b' ';
                masked[i + 1] = b' ';
                i += 2;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        masked[i] = b' ';
                        masked[i + 1] = b' ';
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        masked[i] = b' ';
                        masked[i + 1] = b' ';
                        i += 2;
                    } else {
                        masked[i] = b' ';
                        i += 1;
                    }
                }
            } else if bytes[i] == b'\'' {
                let close = if bytes.get(i + 1) == Some(&b'\\') {
                    i + 3
                } else {
                    i + 2
                };
                if bytes.get(close) == Some(&b'\'') {
                    for byte in &mut masked[i..=close] {
                        *byte = b' ';
                    }
                    i = close + 1;
                } else {
                    i += 1;
                }
            } else if bytes[i] == b'"' {
                let start = i + 1;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        masked[i] = b' ';
                        masked[i + 1] = b' ';
                        i += 2;
                    } else {
                        if bytes[i] != b'\n' {
                            masked[i] = b' ';
                        }
                        i += 1;
                    }
                }
                literals.push((start, i));
                if i < bytes.len() {
                    masked[i] = b' ';
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
        let masked = String::from_utf8(masked).unwrap();

        let matching = |open: usize| -> Option<usize> {
            let mut depth = 0i32;
            for (at, byte) in masked.bytes().enumerate().skip(open) {
                match byte {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(at);
                        }
                    }
                    _ => {}
                }
            }
            None
        };

        // Spans of `no(...)` and `Ok(Some(...))` calls, where rejections are built.
        let mut calls = Vec::new();
        for (needle, open_offset) in [("no(", 2), ("Ok(Some(", 7)] {
            let mut from = 0;
            while let Some(found) = masked[from..].find(needle) {
                let at = from + found;
                let before = masked[..at].bytes().next_back();
                if !before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && let Some(close) = matching(at + open_offset)
                {
                    calls.push((at + open_offset, close));
                }
                from = at + needle.len();
            }
        }

        // Texts that look like rejections to the collector but are only report-only flags.
        let not_stops: &[&str] = &[
            // A flag on a task that passed, not a reason for a stop.
            "the new tests also pass without the change",
            // A flag about flaky new tests, not a reason for a stop.
            "a new test gives different results on the same code",
            // A flag when the task names no `break`, not a reason for a stop.
            "test strength not proven: the task names no `break`",
            // A flag when there are no test names to compare, not a reason for a stop.
            "test names cannot be read here, so they were not compared",
            // A reviewer hint about a marker that skips tests, not a reason for a stop.
            "it adds a marker that skips tests",
            // A reviewer hint about an exit call in the change, not a reason for a stop.
            "it adds code that ends the program",
            // A reviewer hint about a fixed return value, not a reason for a stop.
            "it may return a fixed value for one special case",
        ];

        let general = explain("a reason no one wrote down yet");
        let mut seen = std::collections::HashSet::new();
        let mut missing = Vec::new();
        for (start, end) in literals {
            let in_call = calls
                .iter()
                .any(|&(open, close)| start > open && end < close);
            let before_into = masked[end + 1..].trim_start().starts_with(".into()");
            if !in_call && !before_into {
                continue;
            }
            let literal = &code[start..end];
            let fixed = if let Some(rest) = literal.strip_prefix('{') {
                rest.split_once('}')
                    .map_or(literal, |(_, after)| after)
                    .trim()
            } else {
                literal.split('{').next().unwrap_or(literal).trim()
            };
            if fixed.chars().filter(|c| c.is_alphabetic()).count() < 8 || not_stops.contains(&fixed)
            {
                continue;
            }
            seen.insert(fixed);
            // The whole text as a person sees it, with a number where Conyard puts a value.
            let mut shown = String::new();
            let mut rest = literal;
            while let Some((before, after)) = rest.split_once('{') {
                shown += before;
                shown += "7";
                rest = after.split_once('}').map_or("", |(_, end)| end);
            }
            shown += rest;
            if explain(&shown) == general {
                missing.push(fixed);
            }
        }
        assert!(seen.contains("is protected"), "a short reason counts too");
        assert!(
            seen.len() >= 10,
            "only {} fixed stop reasons were found in verify.rs",
            seen.len()
        );
        assert!(
            missing.is_empty(),
            "verify.rs has fixed stop reasons without an explanation: {missing:?}"
        );
    }
}
