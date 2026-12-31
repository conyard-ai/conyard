//! Starts, resumes and stops agents (PLAN section 7). What an agent says is only logged:
//! nothing here decides whether its work is good.

use crate::{
    lock::{Lock, SANDBOX},
    process::{self, Family},
    refusal::{self, Refusal},
    secrets::Secrets,
};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

/// Uncached input plus output. A run this large has gone wrong.
const TOKEN_LIMIT: u64 = 1_500_000;
const SAME_STEP: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    Finished,
    Time,
    Silence,
    Loop(String),
    Tokens,
    /// Conyard itself is stopping, or the task was cancelled.
    Told,
    Crash(String),
}

impl Stop {
    pub fn reason(&self) -> String {
        match self {
            Stop::Finished => "finished".into(),
            Stop::Time => "the agent reached its time limit".into(),
            Stop::Silence => "the agent stopped answering".into(),
            Stop::Loop(step) => {
                format!("the agent repeated the same step {SAME_STEP} times: {step}")
            }
            Stop::Tokens => "the agent used too many tokens".into(),
            Stop::Told => "it was stopped".into(),
            Stop::Crash(why) => format!("the agent failed: {why}"),
        }
    }
}

#[derive(Debug, Default)]
pub struct Progress {
    pub session: Option<String>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub steps: u32,
    pub unknown_events: u32,
    pub answer: String,
    /// What the last error line read as in `refusal.rs`, if anything.
    pub refusal: Option<Refusal>,
    /// Unix second when the provider works again after a used-up plan, if known.
    pub resets_at: Option<i64>,
    error: Option<String>,
    /// Recent (tool and input, short fingerprint of result) steps.
    recent: Vec<(String, Option<u64>)>,
}

/// A short fingerprint, so a long result is compared without being kept.
fn fingerprint(text: &str) -> u64 {
    use std::{collections::hash_map::DefaultHasher, hash::Hasher};
    let mut hash = DefaultHasher::new();
    hash.write(text.as_bytes());
    hash.finish()
}

impl Progress {
    /// Forgets what belongs to one turn only.
    pub(crate) fn begin(&mut self) {
        self.recent.clear();
        self.error = None;
        self.refusal = None;
        self.resets_at = None;
    }

    /// Reads one line of `opencode run --format json`. Unknown lines are counted, not fatal.
    pub(crate) fn read(&mut self, line: &str) -> Option<Stop> {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            self.unknown_events += 1;
            return None;
        };
        if self.session.is_none() {
            self.session = event["sessionID"].as_str().map(String::from);
        }
        let part = &event["part"];
        match event["type"].as_str() {
            Some("text") => self.answer = part["text"].as_str().unwrap_or("").to_string(),
            Some("tool_use") => {
                self.steps += 1;
                let state = &part["state"];
                let input = state["input"].to_string();
                let step = format!("{} {input}", part["tool"].as_str().unwrap_or("?"));
                let result = state["output"]
                    .as_str()
                    .or_else(|| state["error"].as_str())
                    .map(fingerprint);
                let current = (step.clone(), result);
                if self.recent.last() != Some(&current) {
                    self.recent.clear();
                }
                self.recent.push(current);
                if self.recent.len() >= SAME_STEP {
                    return Some(Stop::Loop(step.chars().take(200).collect()));
                }
            }
            Some("step_finish") => {
                let tokens = &part["tokens"];
                let count = |v: &Value| v.as_u64().unwrap_or(0);
                self.tokens_in += count(&tokens["input"]);
                self.tokens_out += count(&tokens["output"]) + count(&tokens["reasoning"]);
                if self.tokens_in + self.tokens_out > TOKEN_LIMIT {
                    return Some(Stop::Tokens);
                }
            }
            Some("error") => {
                self.error = Some(event["error"].to_string());
                self.refusal = refusal::read(line);
            }
            // The last one comes from our own agent, when it made room in a long conversation.
            Some("step_start" | "reasoning" | "shortened") => {}
            _ => self.unknown_events += 1,
        }
        None
    }
}

/// OpenCode inside the agent lock.
pub struct OpenCode<'a> {
    pub program: PathBuf,
    pub model: String,
    pub lock: Lock,
    pub time_limit: Duration,
    pub silence: Duration,
    pub env: Vec<(&'static str, PathBuf)>,
    pub log_dir: PathBuf,
    /// What must not leave the attempt: hidden in everything the agent says.
    pub secrets: Secrets,
    pub told_to_stop: &'a (dyn Fn() -> bool + Sync),
    /// Milliseconds the checks waited for a place. They are no time of the agent.
    pub waited: Arc<AtomicU64>,
}

/// Whether the agent used up its time. Waiting for a place to run the checks is not its fault.
pub(crate) fn is_over(passed: Duration, waited: Duration, limit: Duration) -> bool {
    passed.saturating_sub(waited) > limit
}

/// Where the agent's processes are listed while it runs.
pub const FAMILY: &str = "processes";

/// Everything is denied except reading, editing and one fixed command.
/// Later rules win.
pub fn opencode_config(model: &str) -> String {
    let rule = |action: &str, resource: &str, effect: &str| json!({"action": action, "resource": resource, "effect": effect});
    let mut rules = vec![rule("*", "*", "deny")];
    rules.extend(["read", "glob", "grep", "edit"].map(|a| rule(a, "*", "allow")));
    rules.push(rule("edit", "opencode.json", "deny"));
    rules.push(rule("shell", "*", "deny"));
    rules.push(rule("shell", crate::check::NAME, "allow"));
    rules.push(rule("external_directory", "*", "deny"));
    json!({"model": model, "small_model": model, "permissions": rules}).to_string()
}

/// For a reviewer: it can look and change nothing. With `tools` off it answers from what
/// it was given, because every extra step of a small model takes minutes.
pub fn reader_config(model: &str, tools: bool) -> String {
    let rule =
        |action: &str, effect: &str| json!({"action": action, "resource": "*", "effect": effect});
    let mut rules = vec![rule("*", "deny")];
    if tools {
        rules.extend(["read", "glob", "grep"].map(|a| rule(a, "allow")));
        rules.push(rule("external_directory", "deny"));
    }
    json!({"model": model, "small_model": model, "permissions": rules}).to_string()
}

impl OpenCode<'_> {
    pub fn start(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String> {
        self.run(&["--title", "conyard task"], prompt, progress)
    }

    pub fn resume(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String> {
        let session = progress
            .session
            .clone()
            .ok_or("there is no session to resume")?;
        self.run(&["--session", &session], prompt, progress)
    }
}

impl OpenCode<'_> {
    fn run(&self, more: &[&str], prompt: &str, progress: &mut Progress) -> Result<Stop, String> {
        let program = self.program.display().to_string();
        let mut command = vec![program.as_str(), "run", "--standalone", "--format", "json"];
        command.extend(["-m", &self.model]);
        command.extend(more);
        command.push(prompt);
        let follow = Follow {
            args: self.lock.wrap(&command),
            dir: &self.lock.work,
            env: &self.env,
            time_limit: self.time_limit,
            silence: self.silence,
            log_dir: &self.log_dir,
            secrets: &self.secrets,
            told_to_stop: self.told_to_stop,
            waited: &self.waited,
        };
        follow.run(&mut |line| vec![line], progress)
    }
}

/// An agent program in its lock, from its start to its end.
pub(crate) struct Follow<'a> {
    /// What the program of the lock gets.
    pub args: Vec<String>,
    pub dir: &'a Path,
    pub env: &'a [(&'static str, PathBuf)],
    pub time_limit: Duration,
    pub silence: Duration,
    pub log_dir: &'a Path,
    pub secrets: &'a Secrets,
    pub told_to_stop: &'a (dyn Fn() -> bool + Sync),
    pub waited: &'a AtomicU64,
}

impl Follow<'_> {
    /// `events` turns one line of the program into event lines as Conyard keeps them.
    pub(crate) fn run(
        &self,
        events: &mut dyn FnMut(String) -> Vec<String>,
        progress: &mut Progress,
    ) -> Result<Stop, String> {
        progress.begin();
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let env: Vec<(&str, &OsStr)> = self.env.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
        let mut log = self.log("events.jsonl")?;
        let mut child = process::command(SANDBOX, &args, self.dir, &env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start the agent: {e}"))?;
        let mut family = Family::new(child.id());
        let family_file = self.log_dir.join(FAMILY);
        let _ = family.save(&family_file);

        let stderr = child.stderr.take().expect("stderr is piped");
        let (mut errors, secrets) = (self.log("stderr.txt")?, self.secrets.clone());
        thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let _ = writeln!(errors, "{}", secrets.hide(&String::from_utf8_lossy(&line)));
            }
        });
        let (send, lines) = mpsc::channel();
        let stdout = child.stdout.take().expect("stdout is piped");
        thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
                if send
                    .send(String::from_utf8_lossy(&line).into_owned())
                    .is_err()
                {
                    break;
                }
            }
        });

        let (start, mut heard, mut looked) = (Instant::now(), Instant::now(), Instant::now());
        let waited = || Duration::from_millis(self.waited.load(Ordering::Relaxed));
        let (waited_before, mut waited_when_heard) = (waited(), waited());
        let mut exit = None;
        let stop = loop {
            match lines.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => {
                    (heard, waited_when_heard) = (Instant::now(), waited());
                    let mut end = None;
                    for line in events(line) {
                        let line = self.secrets.hide(&line);
                        let _ = writeln!(log, "{line}");
                        end = end.or(progress.read(&line));
                    }
                    if let Some(stop) = end {
                        break stop;
                    }
                }
                Err(RecvTimeoutError::Disconnected) if exit.is_some() => break Stop::Finished,
                Err(RecvTimeoutError::Disconnected) => thread::sleep(Duration::from_millis(50)),
                // The program ended, but something it left behind holds its output open.
                Err(RecvTimeoutError::Timeout) if exit.is_some() => break Stop::Finished,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if looked.elapsed() > Duration::from_secs(1) {
                family.look();
                let _ = family.save(&family_file);
                looked = Instant::now();
            }
            if exit.is_none() {
                exit = child.try_wait().map_err(|e| e.to_string())?;
            }
            if (self.told_to_stop)() {
                break Stop::Told;
            }
            if is_over(start.elapsed(), waited() - waited_before, self.time_limit) {
                break Stop::Time;
            }
            if is_over(heard.elapsed(), waited() - waited_when_heard, self.silence) {
                break Stop::Silence;
            }
        };
        if !family.stop(Some(&mut child)) {
            return Err("a process of the agent could not be stopped".into());
        }
        let _ = std::fs::remove_file(&family_file);
        if stop != Stop::Finished {
            return Ok(stop);
        }
        if let Some(error) = progress.error.take() {
            return Ok(Stop::Crash(error.chars().take(300).collect()));
        }
        match exit.and_then(|e| e.code()) {
            Some(0) => Ok(Stop::Finished),
            Some(code) => Ok(Stop::Crash(format!("exit code {code}"))),
            None => Ok(Stop::Crash("ended by a signal".into())),
        }
    }

    fn log(&self, name: &str) -> Result<File, String> {
        let path = self.log_dir.join(name);
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("cannot open {}: {e}", path.display()))
    }
}

impl crate::agent::Agent for OpenCode<'_> {
    fn start(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String> {
        OpenCode::start(self, prompt, progress)
    }

    fn resume(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String> {
        OpenCode::resume(self, prompt, progress)
    }
}

/// What a local model server says when Conyard asks whether it is there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reply {
    Ready,
    /// It runs, but it does not accept the key, or it wants one and there is none.
    Refused,
    /// Nothing usable answers there, for example because it was stopped on purpose.
    Silent,
    /// The local worker is not set up in `opencode.json`.
    NotSetUp,
}

/// One plain reason for `Reply::NotSetUp`. It names what is missing, never a key.
pub const NOT_SET_UP: &str =
    "opencode.json is missing or broken, has no such provider, or the provider has no address";

/// What to tell the user about `Reply::Refused`. It never holds the key.
pub const LOGIN_REFUSED: &str =
    "runs, but refused the login. Check the key of this provider in your opencode.json";

/// A model on a machine of the user, as set up in their own OpenCode config.
pub struct LocalProvider {
    name: String,
    entry: Value,
}

impl LocalProvider {
    pub fn read(home: &Path, model: &str) -> Result<Self, String> {
        let (name, _) = model
            .split_once('/')
            .ok_or("the model needs the form provider/model")?;
        let path = home.join("opencode.json");
        // One plain reason, naming what is missing and never a key or a home path.
        let text =
            std::fs::read_to_string(&path).map_err(|_| "opencode.json is missing".to_string())?;
        let config: Value = serde_json::from_str(&text)
            .map_err(|_| "opencode.json is not valid JSON".to_string())?;
        match &config["providers"][name] {
            Value::Null => Err(format!("opencode.json has no provider {name}")),
            entry => Ok(LocalProvider {
                name: name.into(),
                entry: entry.clone(),
            }),
        }
    }

    /// The `providers` part of an OpenCode config with only this one.
    pub fn config(&self) -> Value {
        json!({ self.name.as_str(): self.entry })
    }

    /// The name of a setting with little thinking, if the user made one for this model.
    pub fn quick_variant(&self, model: &str) -> Option<String> {
        let (_, name) = model.split_once('/')?;
        let variants = self.entry["models"][name]["variants"].as_array()?;
        let quick = |v: &&Value| v["settings"]["reasoningEffort"].as_str() == Some("low");
        let id = variants.iter().find(quick)?["id"].as_str()?;
        let plain = id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        plain.then(|| id.to_string())
    }

    /// The key of the user's own server, which the attempt gets with this entry.
    pub fn secrets(&self) -> Secrets {
        let settings = &self.entry["settings"];
        let headers = settings["headers"].as_object().into_iter().flatten();
        let all = headers.map(|(_, v)| v).chain([&settings["apiKey"]]);
        Secrets::new(all.filter_map(|v| v.as_str().map(String::from)))
    }

    pub fn address(&self) -> Option<&str> {
        self.entry["settings"]["baseURL"].as_str()
    }

    pub fn key(&self) -> Option<&str> {
        self.entry["settings"]["apiKey"].as_str()
    }

    /// Asks for the list of models, with the user's key when the entry has one.
    pub fn ask(&self, dir: &Path) -> Reply {
        let Some(base) = self.address() else {
            return Reply::NotSetUp;
        };
        let models = format!("{base}/models");
        let mut args = vec!["-s", "-o", "/dev/null", "-w", "%{http_code}"];
        args.extend(["--max-time", "6"]);
        let mut header = String::new();
        if let Some(key) = self.key() {
            // A line break would add a header of its own.
            if key.chars().any(char::is_control) {
                return Reply::Refused;
            }
            // Read from the input, because every program can see the arguments of another.
            header = format!("Authorization: Bearer {key}\n");
            args.extend(["-H", "@-"]);
        }
        args.push(&models);
        let limit = Duration::from_secs(10);
        let out = process::run_input("/usr/bin/curl", &args, dir, &[], &header, limit);
        match out {
            Ok(out) if out.code == Some(0) => match out.stdout.trim() {
                "401" | "403" => Reply::Refused,
                code if code.starts_with('2') => Reply::Ready,
                _ => Reply::Silent,
            },
            _ => Reply::Silent,
        }
    }
}

/// Finds a program the way a shell would.
pub fn find_program(name: &str) -> Result<PathBuf, String> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .and_then(|p| p.canonicalize().ok())
        .ok_or_else(|| format!("{name} is not installed"))
}

pub fn private_env(private: &Path) -> Result<Vec<(&'static str, PathBuf)>, String> {
    let mut env = Vec::new();
    for (name, dir) in [
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_CACHE_HOME", "cache"),
        // OpenCode's own place for logins and sessions. The user's stays out of reach.
        ("XDG_DATA_HOME", "data"),
        ("TMPDIR", "tmp"),
    ] {
        let path = private.join(dir);
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        env.push((name, path));
    }
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_recorded_run() {
        let mut p = Progress::default();
        for line in include_str!("../tests/fixtures/opencode-fix.jsonl").lines() {
            assert_eq!(p.read(line), None);
        }
        assert!(p.session.unwrap().starts_with("ses_"));
        assert!(p.answer.contains("calc.py"));
        assert!(p.tokens_in > 0 && p.tokens_out > 0 && p.steps > 3);
        assert_eq!(p.unknown_events, 0);
    }

    #[test]
    fn a_local_provider_is_read_alone() {
        let home = tempfile::tempdir().unwrap();
        let text =
            r#"{"providers":{"mine":{"settings":{"baseURL":"http://127.0.0.1:9"}},"other":{}}}"#;
        std::fs::write(home.path().join("opencode.json"), text).unwrap();
        let mine = LocalProvider::read(home.path(), "mine/m").unwrap();
        assert!(mine.config()["other"].is_null() && !mine.config()["mine"].is_null());
        assert_eq!(mine.ask(home.path()), Reply::Silent, "nothing listens here");
        assert!(LocalProvider::read(home.path(), "missing/m").is_err());
        assert!(LocalProvider::read(home.path(), "no-slash").is_err());
    }

    #[test]
    fn a_local_worker_that_is_not_set_up_says_what_is_missing_and_never_a_key() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("opencode.json");
        let secret = "made-up-key-for-this-test";
        let ask = || {
            LocalProvider::read(home.path(), "mine/m")
                .map_or(Reply::NotSetUp, |p| p.ask(home.path()))
        };
        assert_eq!(ask(), Reply::NotSetUp, "no opencode.json");
        assert_eq!(
            LocalProvider::read(home.path(), "no-slash").err().unwrap(),
            "the model needs the form provider/model"
        );

        // No address, broken JSON, and no such provider: never silence, never a key.
        std::fs::write(
            &config,
            format!(r#"{{"providers":{{"mine":{{"settings":{{"apiKey":"{secret}"}}}}}}}}"#),
        )
        .unwrap();
        assert_eq!(ask(), Reply::NotSetUp);
        std::fs::write(&config, format!("bad {secret} json")).unwrap();
        assert_eq!(ask(), Reply::NotSetUp);
        std::fs::write(
            &config,
            format!(r#"{{"providers":{{"other":{{"settings":{{"apiKey":"{secret}"}}}}}}}}"#),
        )
        .unwrap();
        assert_eq!(ask(), Reply::NotSetUp);
        for word in ["opencode.json", "provider", "address"] {
            assert!(
                NOT_SET_UP.contains(word),
                "{word} is missing in {NOT_SET_UP}"
            );
        }
        assert!(!NOT_SET_UP.contains(secret));

        std::fs::write(
            &config,
            format!(
                r#"{{"providers":{{"mine":{{"settings":{{"baseURL":"http://127.0.0.1:9","apiKey":"{secret}"}}}}}}}}"#
            ),
        )
        .unwrap();
        assert_eq!(ask(), Reply::Silent, "a server that is off is still silent");
    }

    #[test]
    fn the_key_of_an_own_server_is_a_secret_and_its_address_is_not() {
        let provider = LocalProvider {
            name: "mine".into(),
            entry: json!({"settings": {"baseURL": "http://127.0.0.1:9", "apiKey": "made-up-key",
                "headers": {"X-Login": "made-up-header"}}}),
        };
        let secrets = provider.secrets();
        assert!(secrets.found_in("made-up-key") && secrets.found_in("made-up-header"));
        assert!(!secrets.found_in("http://127.0.0.1:9"));
    }

    #[test]
    fn a_setting_with_little_thinking_is_found() {
        let provider = LocalProvider {
            name: "mine".into(),
            entry: json!({"models": {"m": {"variants": [
                {"id": "plan", "settings": {"reasoningEffort": "high"}},
                {"id": "code", "settings": {"reasoningEffort": "low"}}]},
                "odd": {"variants": [{"id": "a b", "settings": {"reasoningEffort": "low"}}]}, "n": {}}}),
        };
        assert_eq!(provider.quick_variant("mine/m").as_deref(), Some("code"));
        assert_eq!(provider.quick_variant("mine/n"), None);
        assert_eq!(provider.quick_variant("mine/odd"), None);
    }

    #[test]
    fn odd_lines_are_tolerated() {
        let mut p = Progress::default();
        assert_eq!(p.read("not json"), None);
        assert_eq!(p.read(r#"{"type":"brand_new"}"#), None);
        assert_eq!(p.unknown_events, 2);
    }

    #[test]
    fn an_error_line_is_sorted_by_refusal_rs() {
        let cases = [
            (
                r#"{"type":"error","error":{"status":503}}"#,
                Some(Refusal::ProviderDown),
            ),
            (
                r#"{"type":"error","error":{"status":429}}"#,
                Some(Refusal::TooFast),
            ),
            (
                r#"{"type":"error","error":{"status":401}}"#,
                Some(Refusal::WrongKey),
            ),
            (
                r#"{"type":"error","error":{"message":"Quota exceeded"}}"#,
                Some(Refusal::UsedUp),
            ),
            (
                r#"{"type":"error","error":{"status":418}}"#,
                Some(Refusal::Unknown),
            ),
        ];
        for (line, expected) in cases {
            let mut p = Progress::default();
            assert_eq!(p.read(line), None);
            assert_eq!(p.refusal, expected, "{line}");
        }
    }

    #[test]
    fn waiting_for_a_place_is_no_time_of_the_agent() {
        let s = Duration::from_secs;
        assert!(!is_over(s(10), s(0), s(10)));
        assert!(is_over(s(11), s(0), s(10)));
        assert!(!is_over(s(70), s(60), s(10)));
        assert!(is_over(s(71), s(60), s(10)));
        assert!(!is_over(s(1), s(2), s(10)));
    }

    fn tool_use(tool: &str, command: &str) -> String {
        json!({
            "type": "tool_use",
            "part": {"tool": tool, "state": {"input": {"command": command}}}
        })
        .to_string()
    }

    #[test]
    fn three_identical_steps_stop_as_a_loop() {
        let mut p = Progress::default();
        let line = tool_use("bash", "conyard-check");
        assert_eq!(p.read(&line), None);
        assert_eq!(p.read(&line), None);
        assert_eq!(
            p.read(&line),
            Some(Stop::Loop("bash {\"command\":\"conyard-check\"}".into()))
        );
    }

    #[test]
    fn a_different_step_resets_the_loop_count() {
        let mut p = Progress::default();
        let a = tool_use("bash", "conyard-check");
        let b = tool_use("bash", "other");
        assert_eq!(p.read(&a), None);
        assert_eq!(p.read(&a), None);
        assert_eq!(p.read(&b), None);
        assert_eq!(p.read(&a), None);
        assert_eq!(p.read(&a), None);
        assert_eq!(
            p.read(&a),
            Some(Stop::Loop("bash {\"command\":\"conyard-check\"}".into()))
        );
    }

    fn tool_result(tool: &str, command: &str, field: &str, result: &str) -> String {
        json!({
            "type": "tool_use",
            "part": {"tool": tool, "state": {
                "input": {"command": command},
                field: result
            }}
        })
        .to_string()
    }

    #[test]
    fn three_equal_steps_with_the_same_result_stop_as_a_loop() {
        for field in ["output", "error"] {
            let mut p = Progress::default();
            let line = tool_result("bash", "conyard-check", field, "same result");
            assert_eq!(p.read(&line), None);
            assert_eq!(p.read(&line), None);
            assert_eq!(
                p.read(&line),
                Some(Stop::Loop("bash {\"command\":\"conyard-check\"}".into()))
            );
            assert!(!format!("{:?}", p.recent).contains("same result"));
        }
    }

    #[test]
    fn a_different_result_in_between_resets_the_loop_count() {
        let mut p = Progress::default();
        let a = tool_result("bash", "conyard-check", "output", "first result");
        let b = tool_result("bash", "conyard-check", "output", "other result");
        assert_eq!(p.read(&a), None);
        assert_eq!(p.read(&a), None);
        assert_eq!(p.read(&b), None);
        assert_eq!(p.read(&a), None);
        assert_eq!(p.read(&a), None);
        assert_eq!(
            p.read(&a),
            Some(Stop::Loop("bash {\"command\":\"conyard-check\"}".into()))
        );
    }

    #[test]
    fn a_missing_result_counts_as_before() {
        let mut p = Progress::default();
        let bare = tool_use("bash", "conyard-check");
        assert_eq!(p.read(&bare), None);
        assert_eq!(p.read(&bare), None);
        assert_eq!(
            p.read(&bare),
            Some(Stop::Loop("bash {\"command\":\"conyard-check\"}".into()))
        );

        let mut p = Progress::default();
        let result = tool_result("bash", "conyard-check", "output", "a result");
        assert_eq!(p.read(&result), None);
        assert_eq!(p.read(&bare), None);
        assert_eq!(p.read(&bare), None);
        assert_eq!(p.read(&result), None);
        assert_eq!(p.read(&bare), None);
        assert_eq!(p.read(&bare), None);
    }

    #[test]
    fn passing_the_token_limit_stops() {
        let mut p = Progress::default();
        let at_limit = json!({
            "type": "step_finish",
            "part": {"tokens": {"input": TOKEN_LIMIT, "output": 0, "reasoning": 0}}
        })
        .to_string();
        assert_eq!(p.read(&at_limit), None);
        let over = json!({
            "type": "step_finish",
            "part": {"tokens": {"input": 0, "output": 1, "reasoning": 0}}
        })
        .to_string();
        assert_eq!(p.read(&over), Some(Stop::Tokens));
    }

    #[test]
    fn config_allows_no_shell_except_conyard_check() {
        let config: Value = serde_json::from_str(&opencode_config("provider/model")).unwrap();
        let rules = config["permissions"].as_array().unwrap();
        assert_eq!(
            rules[0],
            json!({"action": "*", "resource": "*", "effect": "deny"})
        );
        let allowed: Vec<&Value> = rules
            .iter()
            .filter(|r| r["action"] == "shell" && r["effect"] == "allow")
            .collect();
        assert_eq!(allowed.len(), 1);
        assert_eq!(allowed[0]["resource"], json!(crate::check::NAME));
    }

    /// These need a network, which the check lock does not give.
    mod needs_lock {
        use super::*;
        use std::{io::Write, net::TcpListener};

        /// A model server that answers one question. It wants this key, if there is one.
        fn server(wants: Option<&'static str>) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut login = None;
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let line = line.unwrap();
                    if let Some(key) = line.strip_prefix("Authorization: Bearer ") {
                        login = Some(key.to_string());
                    }
                    if line.is_empty() {
                        break;
                    }
                }
                let status = if login.as_deref() == wants {
                    "200 OK"
                } else {
                    "401 No"
                };
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n");
            });
            format!("http://{address}/v1")
        }

        fn reply(wants: Option<&'static str>, key: Option<&str>) -> Reply {
            let mut settings = json!({"baseURL": server(wants)});
            if let Some(key) = key {
                settings["apiKey"] = json!(key);
            }
            let provider = LocalProvider {
                name: "mine".into(),
                entry: json!({"settings": settings}),
            };
            provider.ask(Path::new("/"))
        }

        #[test]
        fn a_local_server_gets_the_key_of_the_user() {
            let odd = r#"a "b" \c @d"#;
            assert_eq!(reply(Some("right"), Some("right")), Reply::Ready);
            assert_eq!(reply(Some(odd), Some(odd)), Reply::Ready);
            assert_eq!(reply(None, None), Reply::Ready, "no key, as before");
        }

        #[test]
        fn a_refused_login_is_not_a_missing_server() {
            assert_eq!(reply(Some("right"), Some("wrong")), Reply::Refused);
            assert_eq!(reply(Some("right"), None), Reply::Refused);
            assert_eq!(reply(Some("a"), Some("a\nX-Other: b")), Reply::Refused);
        }
    }
}
