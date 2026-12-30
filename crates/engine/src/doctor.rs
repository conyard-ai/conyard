//! `conyard doctor`: proves the tools, the locks and the approved workers work.

use crate::{
    lock, process,
    runner::{LOGIN_REFUSED, LocalProvider, NOT_SET_UP, Reply},
    settings::{self, Cli, Settings, Worker},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const PROMPT: &str = "Reply with the single word OK.";
const FREE_REFUSED: &str = "the free model refused the test call: the call allows no tools, or its limit is used up; a real task will show which";

enum Outcome {
    Pass(String),
    Skip(String),
    Fail(String),
}
use Outcome::{Fail, Pass, Skip};

/// Returns true when nothing failed.
pub fn run(offline: bool, only: Option<&str>) -> Result<bool, String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
    let conyard_home = settings::conyard_home(&home);
    let settings = Settings::load(&conyard_home)?;
    // Refuse before anything runs.
    let workers: Vec<&Worker> = match only {
        Some(name) => vec![settings.approved(name)?],
        None if offline => vec![],
        None => settings.workers.iter().collect(),
    };
    let scratch = Scratch::new(&conyard_home)?;
    if settings.workers.is_empty() {
        println!("No model is approved yet. Choose with: conyard setup\n");
    }
    let mut ok = true;
    let mut report = |name: &str, outcome: Outcome| {
        let (mark, text) = match outcome {
            Pass(t) => ("ok  ", t),
            Skip(t) => ("skip", t),
            Fail(t) => {
                ok = false;
                ("FAIL", t)
            }
        };
        println!("{mark}  {name:<12} {text}");
    };

    for tool in ["git", "gh", "claude", "opencode"] {
        report(tool, version(tool, &scratch.0));
    }
    for kind in [lock::Kind::Agent, lock::Kind::Check] {
        let dir = scratch.dir(kind.name())?;
        let outcome = match lock::self_test(kind, &home, &dir) {
            Ok(()) => Pass("blocks what it should".into()),
            Err(wrong) => Fail(wrong.join("; ")),
        };
        report(kind.name(), outcome);
    }
    let dirs: Vec<PathBuf> = (0..workers.len())
        .map(|i| scratch.dir(&format!("worker-{i}")))
        .collect::<Result<_, _>>()?;
    thread::scope(|s| {
        let calls: Vec<_> = workers
            .iter()
            .zip(&dirs)
            .map(|(w, dir)| (w, s.spawn(|| live(w, &settings, &home, dir))))
            .collect();
        for (worker, call) in calls {
            let outcome = call.join().unwrap_or_else(|_| Fail("test crashed".into()));
            report(&worker.name, outcome);
        }
    });
    Ok(ok)
}

/// A private folder that is removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(conyard_home: &Path) -> Result<Self, String> {
        let path = conyard_home.join(format!("doctor-{}", std::process::id()));
        let scratch = Scratch(path);
        fs::create_dir_all(&scratch.0)
            .and_then(|()| fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o700)))
            .map_err(|e| format!("cannot create {}: {e}", scratch.0.display()))?;
        Ok(scratch)
    }

    fn dir(&self, name: &str) -> Result<PathBuf, String> {
        let path = self.0.join(name);
        fs::create_dir(&path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        Ok(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn version(tool: &str, dir: &Path) -> Outcome {
    match process::run(tool, &["--version"], dir, Duration::from_secs(20)) {
        Ok(out) if out.code == Some(0) => Pass(first_line(&out.stdout)),
        Ok(out) => Fail(format!("--version failed: {}", first_line(&out.stderr))),
        Err(e) => Fail(format!("cannot start: {e}")),
    }
}

fn live(worker: &Worker, settings: &Settings, home: &Path, dir: &Path) -> Outcome {
    let start = Instant::now();
    let answer = match worker.cli {
        Cli::Claude => call_claude(worker, settings, home, dir),
        Cli::Opencode => call_opencode(worker, home, dir),
    };
    match answer {
        Ok(Some(text)) if text.to_lowercase().contains("ok") => Pass(format!(
            "{} answered in {} s",
            worker.model,
            start.elapsed().as_secs()
        )),
        Ok(Some(text)) => Fail(format!(
            "{} gave an unexpected answer: {}",
            worker.model,
            first_line(&text)
        )),
        Ok(None) => Skip(format!("{} is not running", worker.model)),
        Err(e) if e == FREE_REFUSED => Skip(FREE_REFUSED.into()),
        Err(e) => Fail(format!("{} refused or failed: {e}", worker.model)),
    }
}

fn call_claude(
    w: &Worker,
    settings: &Settings,
    home: &Path,
    dir: &Path,
) -> Result<Option<String>, String> {
    // The sign-in of the worker is tested, not the one that the user works with.
    let config = w.sign_in_folder(&settings::conyard_home(home));
    let env = [("CLAUDE_CONFIG_DIR", config.as_os_str())];
    let args = [
        "-p",
        "--output-format",
        "json",
        "--model",
        &w.model,
        "--system-prompt",
        "Answer briefly.",
        "--tools",
        "",
        "--strict-mcp-config",
        "--setting-sources",
        "project",
        "--settings",
        r#"{"disableAllHooks":true}"#,
        "--no-session-persistence",
        "--max-budget-usd",
        "0.10",
        PROMPT,
    ];
    let out = finished(process::run_env(
        "claude",
        &args,
        dir,
        &env,
        Duration::from_secs(90),
    ))?;
    claude_answer(&out.stdout, &w.model, |m| settings.is_approved_model(m))
        .map(Some)
        .map_err(|e| with_stderr(e, &out.stderr))
}

fn call_opencode(w: &Worker, home: &Path, dir: &Path) -> Result<Option<String>, String> {
    let deny = json!([{"action": "*", "resource": "*", "effect": "deny"}]);
    // The user's own config names other default models. Set ours so none of them is used.
    let mut config = json!({"model": w.model, "small_model": w.model, "permissions": deny});
    if w.local {
        let provider = LocalProvider::read(home, &w.model).map_err(|_| NOT_SET_UP)?;
        match provider.ask(dir) {
            Reply::Ready => {}
            Reply::Refused => return Err(format!("it {LOGIN_REFUSED}")),
            // It may be stopped on purpose, and Conyard never starts it.
            Reply::Silent => return Ok(None),
            Reply::NotSetUp => return Err(NOT_SET_UP.into()),
        }
        config["providers"] = provider.config();
    }
    fs::write(dir.join("opencode.json"), config.to_string()).map_err(|e| e.to_string())?;
    // A fixed title avoids an extra model call that would invent one.
    let args = [
        "run",
        "--standalone",
        "--format",
        "json",
        "--title",
        "conyard doctor",
        "-m",
        &w.model,
        PROMPT,
    ];
    let limit = Duration::from_secs(if w.local { 240 } else { 90 });
    let out = finished(process::run("opencode", &args, dir, limit))?;
    opencode_answer(&out.stdout)
        .map(Some)
        .map_err(|e| with_stderr(e, &out.stderr))
}

fn claude_answer(
    stdout: &str,
    model: &str,
    approved: impl Fn(&str) -> bool,
) -> Result<String, String> {
    let v: Value = serde_json::from_str(stdout).map_err(|_| "no readable answer".to_string())?;
    let text = v["result"].as_str().unwrap_or("no answer").to_string();
    if v["is_error"] != json!(false) {
        return Err(first_line(&text));
    }
    let used = v["modelUsage"].as_object().ok_or("no model was reported")?;
    // Reported names may carry a date or a context-size suffix.
    let base = |name: &str| {
        let name = name.split('[').next().unwrap_or(name);
        match name.rsplit_once('-') {
            Some((head, d)) if d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()) => head.into(),
            _ => name.to_string(),
        }
    };
    if let Some(other) = used.keys().find(|m| !approved(&base(m))) {
        return Err(format!("unapproved model {other} was used"));
    }
    if !used.keys().any(|m| base(m) == model) {
        return Err("another model answered in its place".into());
    }
    Ok(text)
}

fn opencode_answer(stdout: &str) -> Result<String, String> {
    let mut text = String::new();
    for event in stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        match event["type"].as_str() {
            Some("text") => text.push_str(event["part"]["text"].as_str().unwrap_or("")),
            Some("error") if free_usage_limit(&event["error"]) => {
                return Err(FREE_REFUSED.into());
            }
            Some("error") => return Err(first_line(&event["error"].to_string())),
            _ => {}
        }
    }
    if text.trim().is_empty() {
        return Err("no answer".into());
    }
    Ok(text)
}

/// Whether this error is the refusal of a free model: its own type says so, or the type in
/// the answer of the provider that it carries. Words elsewhere in it do not count.
fn free_usage_limit(error: &Value) -> bool {
    let named = |e: &Value| {
        [&e["type"], &e["name"]]
            .iter()
            .any(|v| v.as_str() == Some("FreeUsageLimitError"))
    };
    let body = error["response"]["body"].as_str().unwrap_or("");
    named(error) || serde_json::from_str::<Value>(body).is_ok_and(|b| named(&b["error"]))
}

fn finished(result: std::io::Result<process::Output>) -> Result<process::Output, String> {
    match result {
        Ok(out) if out.timed_out => Err("no answer within the time limit".into()),
        Ok(out) => Ok(out),
        Err(e) => Err(format!("cannot start: {e}")),
    }
}

fn with_stderr(error: String, stderr: &str) -> String {
    match first_line(stderr) {
        line if line.is_empty() => error,
        line => format!("{error} ({line})"),
    }
}

fn first_line(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or("");
    line.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPUS: &str = "claude-opus-5-6";
    fn answer(json: &str) -> Result<String, String> {
        claude_answer(json, OPUS, |m| m == OPUS || m == "claude-haiku-5-5")
    }

    #[test]
    fn claude_answer_needs_the_right_model() {
        let ok = r#"{"is_error":false,"result":"OK","modelUsage":{"claude-opus-5-6[1m]":{},"claude-haiku-5-5-20261001":{}}}"#;
        assert_eq!(answer(ok), Ok("OK".into()));
        let swapped = r#"{"is_error":false,"result":"OK","modelUsage":{"claude-haiku-5-5":{}}}"#;
        assert!(answer(swapped).is_err());
        let unapproved = r#"{"is_error":false,"result":"OK","modelUsage":{"claude-opus-5-6":{},"claude-fable-5-2":{}}}"#;
        assert!(answer(unapproved).unwrap_err().contains("unapproved"));
        assert!(answer(r#"{"is_error":true,"result":"limit reached"}"#).is_err());
        assert!(answer("").is_err());
    }

    #[test]
    fn only_the_named_refusal_of_a_free_model_is_told_apart() {
        let answer =
            |error: Value| opencode_answer(&json!({"type": "error", "error": error}).to_string());
        let limit = json!({"type": "error", "error": {"type": "FreeUsageLimitError"}}).to_string();
        for error in [
            json!({"type": "FreeUsageLimitError", "message": "used up"}),
            json!({"message": "used up", "response": {"body": limit}}),
        ] {
            assert_eq!(answer(error), Err(FREE_REFUSED.into()));
        }
        for error in [
            json!({"name": "APIError", "message": limit}),
            json!({"name": "OverloadedError", "data": {"name": "FreeUsageLimitError"}}),
            json!({"message": "busy", "response": {"body": "FreeUsageLimitError"}}),
        ] {
            assert_ne!(answer(error), Err(FREE_REFUSED.into()));
        }
        let text = json!({"type": "text", "part": {"text": "ok, free usage limit reached"}});
        assert!(opencode_answer(&text.to_string()).is_ok());
    }

    #[test]
    fn opencode_error_is_named() {
        let refused = r#"{"type":"error","error":{"message":"not available in your region"}}"#;
        assert!(opencode_answer(refused).unwrap_err().contains("region"));
        assert!(opencode_answer("").is_err());
        let ok = r#"{"type":"text","part":{"text":"OK"}}"#;
        assert_eq!(opencode_answer(ok), Ok("OK".into()));
    }

    #[test]
    fn a_local_worker_that_is_not_set_up_reports_why() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("scratch");
        fs::create_dir_all(&dir).unwrap();
        let worker: Worker =
            toml::from_str("name='mine'\ncli='opencode'\nmodel='mine/m'\nlocal=true\n").unwrap();
        let settings = Settings::default();
        let report = || match live(&worker, &settings, home.path(), &dir) {
            Fail(why) => why,
            _ => panic!("a worker that is not set up must fail"),
        };
        let config = home.path().join("opencode.json");

        assert!(report().contains(NOT_SET_UP));
        fs::write(&config, "not json").unwrap();
        assert!(report().contains(NOT_SET_UP));
        fs::write(&config, r#"{"providers":{"other":{}}}"#).unwrap();
        assert!(report().contains(NOT_SET_UP));
        fs::write(
            &config,
            r#"{"providers":{"mine":{"settings":{"apiKey":"made-up-key"}}}}"#,
        )
        .unwrap();
        let why = report();
        assert!(why.contains(NOT_SET_UP), "{why}");
        assert!(!why.contains("made-up-key"), "{why}");
        fs::write(
            &config,
            r#"{"providers":{"mine":{"settings":{"baseURL":"http://127.0.0.1:9"}}}}"#,
        )
        .unwrap();
        assert!(matches!(
            live(&worker, &settings, home.path(), &dir),
            Skip(_)
        ));
    }
}
