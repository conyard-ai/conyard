//! `conyard doctor`: proves the tools, the locks and the approved workers work.

use crate::{
    direct::{self, Message, Role},
    lock, login, process, run,
    runner::{self, LOGIN_REFUSED, LocalProvider, NOT_SET_UP, Reply},
    settings::{self, Cli, Settings, Worker},
};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const PROMPT: &str = "Reply with the single word OK.";
const FREE_REFUSED: &str = "the free model refused the test call: the call allows no tools, or its limit is used up; a real task will show which";
/// The thinking counts as part of the answer, so a review needs this much room.
pub const ROOM_TO_THINK: u32 = 16_000;

/// A warning when a direct worker thinks, but reviews give its answer too little room.
pub fn thinking_hint(worker: &Worker, answer_tokens: u32) -> Option<String> {
    let thinks = worker
        .thinking
        .as_deref()
        .is_some_and(|thinking| thinking != "none");
    (worker.direct && thinks && answer_tokens < ROOM_TO_THINK).then(|| {
        format!(
            "{} thinks, and its reviews may end before their answer: answer_tokens in [reviews] is {answer_tokens}, better at least {ROOM_TO_THINK}",
            worker.name
        )
    })
}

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
        report(tool, version(tool, &scratch.0, needed(tool, &workers)));
    }
    for kind in [lock::Kind::Agent, lock::Kind::Check] {
        let dir = scratch.dir(kind.name())?;
        let outcome = match lock::self_test(kind, &home, &dir) {
            Ok(()) => Pass("blocks what it should".into()),
            Err(wrong) => Fail(wrong.join("; ")),
        };
        report(kind.name(), outcome);
    }
    if offline {
        return Ok(ok);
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
    for worker in &workers {
        if let Some(hint) = thinking_hint(worker, settings.reviews.answer_tokens) {
            println!("{hint}");
        }
    }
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

    /// One private folder below `dir`, removed when the call ends.
    fn private(dir: &Path) -> Result<Self, String> {
        let path = dir.join("private");
        fs::create_dir_all(&path)
            .and_then(|()| fs::set_permissions(&path, fs::Permissions::from_mode(0o700)))
            .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        Ok(Scratch(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Whether Conyard asks this worker itself, in the chat interface of its provider, instead
/// of starting another agent program. A worker on the user's own machine is always asked
/// through its program.
fn asks_itself(worker: &Worker) -> bool {
    !worker.local && (worker.direct || worker.own_agent)
}

/// Whether the PATH program is used by the selected workers.
fn needed(tool: &str, workers: &[&Worker]) -> bool {
    if tool == "git" || tool == "gh" {
        return true;
    }
    let cli = match tool {
        "claude" => Cli::Claude,
        "opencode" => Cli::Opencode,
        _ => return false,
    };
    workers
        .iter()
        .any(|w| w.cli == cli && !asks_itself(w) && w.program.is_none())
}

fn version(tool: &str, dir: &Path, needed: bool) -> Outcome {
    match asked_version(tool, dir) {
        // Missing or broken: that hinders nobody here.
        Fail(_) if !needed => Skip("no worker that is looked at uses it".into()),
        outcome => outcome,
    }
}

fn asked_version(tool: &str, dir: &Path) -> Outcome {
    match process::run(tool, &["--version"], dir, Duration::from_secs(20)) {
        Ok(out) if out.code == Some(0) => Pass(first_line(&out.stdout)),
        Ok(out) => Fail(format!("--version failed: {}", first_line(&out.stderr))),
        Err(e) => Fail(format!("cannot start: {e}")),
    }
}

fn live(worker: &Worker, settings: &Settings, home: &Path, dir: &Path) -> Outcome {
    let start = Instant::now();
    let answer = if asks_itself(worker) {
        call_direct(worker, settings, home)
    } else {
        match worker.cli {
            Cli::Claude => call_claude(worker, settings, home, dir),
            Cli::Opencode => call_opencode(worker, home, dir),
        }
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

/// Asks the worker as Conyard's own agent does: one message in the chat interface of its
/// provider. The failure holds no key.
fn call_direct(w: &Worker, settings: &Settings, home: &Path) -> Result<Option<String>, String> {
    let place = run::Place {
        home: home.to_path_buf(),
        conyard_home: settings::conyard_home(home),
        // An endpoint looks at the providers alone.
        settings: Settings {
            providers: settings.providers.clone(),
            ..Default::default()
        },
    };
    let endpoint = direct::Endpoint::of(&place, w)?;
    let messages = [Message {
        role: Role::User,
        text: PROMPT.into(),
    }];
    // As long as a hosted worker has today.
    let limit = Duration::from_secs(90);
    let room = w.answer_tokens().max(ROOM_TO_THINK);
    endpoint
        .ask(&messages, room, limit)
        .map(|answer| Some(answer.text))
        .map_err(|failure| failure.why)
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
    let private = Scratch::private(dir)?;
    let env = runner::private_env(&private.0)?;
    let program = w
        .program
        .clone()
        .unwrap_or_else(|| PathBuf::from("opencode"));
    let limit = Duration::from_secs(if w.local { 240 } else { 90 });
    let (config, secrets) = if w.local {
        let provider = LocalProvider::read(home, &w.model).map_err(|_| NOT_SET_UP)?;
        let secrets = provider.secrets();
        match provider.ask(dir) {
            Reply::Ready => {}
            Reply::Refused => return Err(secrets.hide(&format!("it {LOGIN_REFUSED}"))),
            // It may be stopped on purpose, and Conyard never starts it.
            Reply::Silent => return Ok(None),
            Reply::NotSetUp => return Err(secrets.hide(NOT_SET_UP)),
        }
        let mut config = base_config(w);
        config["providers"] = provider.config();
        (config.to_string(), secrets)
    } else {
        let provider = w.model.split('/').next().unwrap_or(&w.model);
        let place = run::Place {
            home: home.to_path_buf(),
            conyard_home: settings::conyard_home(home),
            settings: Settings::default(),
        };
        // The same login an attempt gets: Conyard's own key when it has one, else OpenCode's.
        let secrets = match run::own_key(&place, provider) {
            Ok(Some(key)) => login::lend_key(&program, provider, &key, &env, &private.0)?,
            Ok(None) => login::lend(&program, &w.model, &env, &private.0, limit * 2)?,
            Err(why) => return Err(why),
        };
        (base_config(w).to_string(), secrets)
    };
    let hide = |why: &str| secrets.hide(why);
    let config_dir = env
        .iter()
        .find(|(name, _)| *name == "XDG_CONFIG_HOME")
        .map(|(_, path)| path.join("opencode"))
        .unwrap_or_else(|| private.0.join("config/opencode"));
    fs::create_dir_all(&config_dir)
        .and_then(|()| fs::write(config_dir.join("opencode.json"), config))
        .map_err(|e| hide(&format!("cannot write the test config: {e}")))?;
    let env: Vec<(&str, &OsStr)> = env.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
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
    let out = finished(process::run_env(
        &program.display().to_string(),
        &args,
        dir,
        &env,
        limit,
    ))?;
    let stdout = secrets.hide(&out.stdout);
    let stderr = secrets.hide(&out.stderr);
    opencode_answer(&stdout)
        .map(Some)
        .map_err(|e| hide(&with_stderr(e, &stderr)))
}

fn base_config(w: &Worker) -> Value {
    let deny = json!([{"action": "*", "resource": "*", "effect": "deny"}]);
    // The user's own config names other default models. Set ours so none of them is used.
    json!({"model": w.model, "small_model": w.model, "permissions": deny})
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
        Ok(out) if out.too_much => Err("it wrote too much".into()),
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

    fn direct_worker(thinking: &str) -> Worker {
        toml::from_str(&format!(
            "name='mine'\ncli='opencode'\nmodel='mine/m'\ndirect=true\nthinking='{thinking}'\n"
        ))
        .unwrap()
    }

    #[test]
    fn thinking_hint_warns_when_reviews_have_little_room() {
        let hint = thinking_hint(&direct_worker("low"), 4_000).unwrap();
        assert_eq!(
            hint,
            "mine thinks, and its reviews may end before their answer: answer_tokens in [reviews] is 4000, better at least 16000"
        );
    }

    #[test]
    fn thinking_hint_ignores_workers_without_direct_or_thinking() {
        let mut plain = direct_worker("low");
        plain.direct = false;
        assert_eq!(thinking_hint(&plain, 4_000), None);
        assert_eq!(thinking_hint(&direct_worker("none"), 4_000), None);
    }

    #[test]
    fn thinking_hint_is_silent_with_enough_room() {
        assert_eq!(thinking_hint(&direct_worker("high"), ROOM_TO_THINK), None);
        assert_eq!(thinking_hint(&direct_worker("high"), 20_000), None);
    }

    fn cli_worker(cli: Cli, direct: bool, program: Option<&str>) -> Worker {
        let mut worker = direct_worker("none");
        worker.cli = cli;
        worker.direct = direct;
        worker.program = program.map(PathBuf::from);
        worker
    }

    #[test]
    fn git_and_gh_are_always_needed() {
        assert!(needed("git", &[]));
        assert!(needed("gh", &[]));
    }

    #[test]
    fn a_cli_is_needed_only_by_its_non_direct_workers() {
        let own = cli_worker(Cli::Opencode, false, None);
        assert!(needed("opencode", &[&own]));
        assert!(!needed("claude", &[&own]));
        assert!(needed("claude", &[&cli_worker(Cli::Claude, false, None)]));
        assert!(!needed("opencode", &[&direct_worker("none")]));
    }

    #[test]
    fn a_worker_with_its_own_program_does_not_need_the_path_cli() {
        let own = cli_worker(Cli::Opencode, false, Some("/usr/local/bin/opencode"));
        assert!(!needed("opencode", &[&own]));
        assert!(!needed("claude", &[&own]));
    }

    fn flagged_worker(local: bool, direct: bool, own_agent: bool) -> Worker {
        toml::from_str(&format!(
            "name='w'\ncli='opencode'\nmodel='w/m'\nlocal={local}\ndirect={direct}\nown_agent={own_agent}\n"
        ))
        .unwrap()
    }

    #[test]
    fn conyard_asks_a_hosted_worker_itself_only_with_direct_or_own_agent() {
        assert!(asks_itself(&flagged_worker(false, true, false)));
        assert!(asks_itself(&flagged_worker(false, false, true)));
        assert!(!asks_itself(&flagged_worker(false, false, false)));
        // The user's own machine is always asked through its program.
        assert!(!asks_itself(&flagged_worker(true, true, false)));
        assert!(!asks_itself(&flagged_worker(true, false, true)));
    }

    #[test]
    fn a_hosted_worker_of_our_own_agent_needs_no_path_cli() {
        assert!(!needed("opencode", &[&flagged_worker(false, false, true)]));
    }

    #[test]
    fn a_local_worker_of_our_own_agent_still_needs_the_program() {
        assert!(needed("opencode", &[&flagged_worker(true, false, true)]));
    }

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

    fn fake_program(dir: &Path, body: &str) -> PathBuf {
        let program = dir.join("opencode");
        fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    fn worker_with(program: &Path, model: &str) -> Worker {
        toml::from_str(&format!(
            "name='test'\ncli='opencode'\nmodel='{model}'\nprogram='{}'\n",
            program.display()
        ))
        .unwrap()
    }

    #[test]
    fn a_test_call_gets_private_folders_and_hides_what_was_lent() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("work");
        fs::create_dir_all(&dir).unwrap();
        let secret = "made-up-lent-key-123";
        let program = fake_program(
            home.path(),
            &format!(
                "case \"$1 $2\" in\n\
                 'auth export') echo '[{{\"integrationID\":\"test\",\"active\":true,\"value\":{{\"type\":\"key\",\"key\":\"{secret}\"}}}}]';;\n\
                 'auth import') cat > \"$XDG_STATE_HOME/imported.txt\";;\n\
                 'run --standalone')\n\
                   printf '%s\\n' \"$XDG_CONFIG_HOME\" \"$XDG_STATE_HOME\" \"$XDG_CACHE_HOME\" \"$XDG_DATA_HOME\" \"$TMPDIR\" > \"$(pwd)/env.txt\"\n\
                   cp \"$XDG_CONFIG_HOME/opencode/opencode.json\" \"$(pwd)/config.txt\"\n\
                   cp \"$XDG_STATE_HOME/imported.txt\" \"$(pwd)/imported.txt\"\n\
                   echo '{{\"type\":\"error\",\"error\":{{\"message\":\"failed with {secret}\"}}}}'\n\
                   echo 'also {secret}' >&2;;\n\
                 *) exit 1;;\n\
                 esac"
            ),
        );
        let own_config = home.path().join(".config/opencode/opencode.json");
        fs::create_dir_all(own_config.parent().unwrap()).unwrap();
        fs::write(&own_config, "the user's own config").unwrap();
        let worker = worker_with(&program, "test/m");

        let why = call_opencode(&worker, home.path(), &dir).unwrap_err();
        let private = dir.join("private");
        assert!(!why.contains(secret), "{why}");
        assert!(
            !private.exists(),
            "private folders must be gone after the call"
        );
        let read = |name: &str| {
            fs::read_to_string(dir.join(name))
                .unwrap_or_else(|e| panic!("{name} is missing (why: {why}): {e}"))
        };
        let env: Vec<String> = read("env.txt").lines().map(String::from).collect();
        assert_eq!(
            env,
            ["config", "state", "cache", "data", "tmp"]
                .map(|n| private.join(n).display().to_string())
        );
        assert_eq!(read("config.txt"), base_config(&worker).to_string());
        assert!(read("imported.txt").contains(secret));
    }

    #[test]
    fn a_login_that_cannot_be_lent_ends_with_that_reason() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("work");
        fs::create_dir_all(&dir).unwrap();
        let secret = "made-up-oauth-access";
        let program = fake_program(
            home.path(),
            &format!(
                "if [ \"$1 $2\" = 'auth export' ]; then\n\
                   echo '[{{\"integrationID\":\"test\",\"active\":true,\"value\":{{\"type\":\"oauth\",\"access\":\"{secret}\",\"refresh\":\"made-up-renewal\",\"expires\":1}}}}]'\n\
                 else echo 'unexpected call {secret}' >&2; exit 1; fi"
            ),
        );
        let worker = worker_with(&program, "test/m");

        let why = call_opencode(&worker, home.path(), &dir).unwrap_err();
        assert!(why.contains("runs out too soon"), "{why}");
        assert!(!why.contains(secret), "{why}");
        assert!(!dir.join("private").exists());
    }

    #[test]
    fn a_login_the_cli_refuses_ends_with_that_reason() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("work");
        fs::create_dir_all(&dir).unwrap();
        let secret = "made-up-lent-key-123";
        let program = fake_program(
            home.path(),
            &format!(
                "case \"$1 $2\" in\n\
                 'auth export') echo '[{{\"integrationID\":\"test\",\"active\":true,\"value\":{{\"type\":\"key\",\"key\":\"{secret}\"}}}}]';;\n\
                 'auth import') echo \"refused {secret}\" >&2; exit 1;;\n\
                 *) exit 1;;\n\
                 esac"
            ),
        );
        let worker = worker_with(&program, "test/m");

        let why = call_opencode(&worker, home.path(), &dir).unwrap_err();
        assert!(
            why.contains("did not accept the copy of its login"),
            "{why}"
        );
        assert!(!why.contains(secret), "{why}");
        assert!(!dir.join("private").exists());
    }
}
