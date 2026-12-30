//! Claude Code as a worker (#45). The unmodified program runs with the user's own sign-in,
//! which only the program itself reads. Conyard gives it the task, a lock without any shell
//! (`claude_lock`), the file tools, and the check as a tool (`check_mcp`).

use super::Agent;
use crate::{
    check, check_mcp,
    claude_lock::ClaudeLock,
    claude_log::Translator,
    runner::{Follow, Progress, Stop},
    secrets::Secrets,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicU64},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const FILE_TOOLS: &str = "Read,Edit,Write,Grep,Glob";

pub struct Claude<'a> {
    pub model: String,
    pub lock: ClaudeLock,
    /// Where Conyard answers the checks.
    pub socket: PathBuf,
    /// The number of the conversation, in the form of a UUID.
    pub session: String,
    pub time_limit: Duration,
    pub silence: Duration,
    pub log_dir: PathBuf,
    pub told_to_stop: &'a (dyn Fn() -> bool + Sync),
    /// Milliseconds the checks waited for a place. They are no time of the agent.
    pub waited: Arc<AtomicU64>,
    pub translator: RefCell<Translator>,
}

/// The conversation is needed only while the attempt runs.
impl Drop for Claude<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.lock.talk);
    }
}

impl Agent for Claude<'_> {
    fn start(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String> {
        self.run("--session-id", prompt, progress)
    }

    fn resume(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String> {
        self.run("--resume", prompt, progress)
    }
}

impl Claude<'_> {
    fn run(&self, how: &str, prompt: &str, progress: &mut Progress) -> Result<Stop, String> {
        let command = self.command(how, prompt);
        let command: Vec<&str> = command.iter().map(String::as_str).collect();
        let env = self.env();
        let follow = Follow {
            args: self.lock.wrap(&command)?,
            dir: &self.lock.work,
            env: &env,
            time_limit: self.time_limit,
            silence: self.silence,
            log_dir: &self.log_dir,
            // The program keeps its sign-in to itself, so there is nothing here to hide.
            secrets: &Secrets::default(),
            told_to_stop: self.told_to_stop,
            waited: &self.waited,
        };
        let stop = follow.run(&mut |line| self.events(&line), progress)?;
        Ok(match stop {
            Stop::Crash(why) if why.contains("Not logged in") => Stop::Crash(format!(
                "nobody is signed in for this worker. Run: CLAUDE_CONFIG_DIR={} claude auth login",
                self.lock.config.display()
            )),
            other => other,
        })
    }

    /// Everything that is not named here is denied without a question. `--restricted` keeps the
    /// file tools inside the project, and no settings, hooks or servers of anybody else count.
    fn command(&self, how: &str, prompt: &str) -> Vec<String> {
        let server = json!({"mcpServers": {check_mcp::SERVER: {
            "command": self.lock.bin.join(check::NAME),
            "args": [check_mcp::ARGUMENT],
            "env": {check::socket_env(&self.socket).0: self.socket},
        }}});
        let allowed = format!("{FILE_TOOLS},{}", check_tool());
        [
            &self.lock.program.display().to_string(),
            "-p",
            "--model",
            &self.model,
            "--output-format",
            "stream-json",
            "--verbose",
            "--restricted",
            "--tools",
            FILE_TOOLS,
            "--mcp-config",
            &server.to_string(),
            "--strict-mcp-config",
            "--allowedTools",
            &allowed,
            "--settings",
            r#"{"disableAllHooks":true}"#,
            "--permission-mode",
            "dontAsk",
            how,
            &self.session,
            // From here on nothing is an option, whatever the text begins with.
            "--",
            prompt,
        ]
        .map(String::from)
        .to_vec()
    }

    /// No variable with a key is among them: it would change to requests that are paid for.
    fn env(&self) -> Vec<(&'static str, PathBuf)> {
        let most = self.time_limit.as_millis().to_string();
        vec![
            ("TMPDIR", self.lock.tmp.clone()),
            ("CLAUDE_CODE_TMPDIR", self.lock.tmp.clone()),
            ("CLAUDE_CONFIG_DIR", self.lock.config.clone()),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1".into()),
            // A check may take as long as the attempt.
            ("MCP_TOOL_TIMEOUT", most.into()),
        ]
    }

    /// The event lines of one line of the program, with the time, with paths as they are in the
    /// project, and with the check under the name that the board and the history know.
    fn events(&self, line: &str) -> Vec<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let at = now.map_or(0, |d| d.as_millis() as u64);
        let folder = format!("{}/", self.lock.work.display());
        let plain = |mut event: Value| {
            event["timestamp"] = json!(at);
            if event["part"]["tool"] == json!(check_tool()) {
                event["part"]["tool"] = json!("shell");
                event["part"]["state"]["input"] = json!({"command": check::NAME});
            }
            event.to_string().replace(&folder, "")
        };
        let events = self.translator.borrow_mut().read(line);
        events.into_iter().map(plain).collect()
    }
}

/// The name of the check as the program calls it.
fn check_tool() -> String {
    format!("mcp__{}__{}", check_mcp::SERVER, check_mcp::TOOL)
}

/// The name of the folder in which the program keeps the conversations about `work`.
pub fn folder_of(work: &Path) -> String {
    let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '-' };
    work.display().to_string().chars().map(plain).collect()
}

/// 32 random hexadecimal signs in the form that the program wants for a conversation.
pub fn session(random: &str) -> String {
    let r = |from, to| random.get(from..to).unwrap_or("");
    format!(
        "{}-{}-4{}-8{}-{}",
        r(0, 8),
        r(8, 12),
        r(13, 16),
        r(17, 20),
        r(20, 32)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEVER: &(dyn Fn() -> bool + Sync) = &|| false;

    fn claude() -> Claude<'static> {
        Claude {
            model: "made-up".into(),
            lock: ClaudeLock {
                home: "/home".into(),
                work: "/work/files".into(),
                tmp: "/work/private".into(),
                bin: "/work/bin".into(),
                program: "/apps/claude".into(),
                config: "/conyard/claude".into(),
                talk: "/conyard/claude/projects/-work-files".into(),
            },
            socket: "/work/private/s".into(),
            session: session("0123456789abcdef0123456789abcdef"),
            time_limit: Duration::from_secs(60),
            silence: Duration::from_secs(60),
            log_dir: "/logs".into(),
            told_to_stop: NEVER,
            waited: Arc::default(),
            translator: RefCell::default(),
        }
    }

    #[test]
    fn the_program_gets_only_file_tools_the_check_and_no_settings_of_the_user() {
        let command = claude().command("--session-id", "--model other");
        let after = |name: &str| {
            let at = command.iter().position(|a| a == name).expect(name);
            command[at + 1].as_str()
        };
        assert_eq!(after("--tools"), "Read,Edit,Write,Grep,Glob");
        assert_eq!(
            after("--allowedTools"),
            "Read,Edit,Write,Grep,Glob,mcp__conyard__check"
        );
        assert_eq!(after("--permission-mode"), "dontAsk");
        assert!(after("--settings").contains("disableAllHooks"));
        for needed in ["--restricted", "--strict-mcp-config", "-p"] {
            assert!(command.iter().any(|a| a == needed), "{needed}");
        }
        assert!(!command.iter().any(|a| a.contains("Bash")), "{command:?}");
        let server: Value = serde_json::from_str(after("--mcp-config")).unwrap();
        let server = &server["mcpServers"]["conyard"];
        assert_eq!(server["command"], "/work/bin/conyard-check");
        assert_eq!(server["env"]["CONYARD_SOCKET"], "/work/private/s");
        // A task cannot smuggle in an option.
        assert_eq!(command[command.len() - 2..], ["--", "--model other"]);
        assert_eq!(after("--model"), "made-up");
        assert_eq!(
            after("--session-id"),
            "01234567-89ab-4def-8123-456789abcdef"
        );
    }

    #[test]
    fn a_conversation_has_a_folder_of_its_own_and_is_gone_afterwards() {
        let name = folder_of(Path::new("/Users/me/.conyard/work/7/1/files"));
        assert_eq!(name, "-Users-me--conyard-work-7-1-files");
        let dir = tempfile::tempdir().unwrap();
        let (mine, other) = (dir.path().join("mine"), dir.path().join("other"));
        for folder in [&mine, &other] {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(folder.join("talk"), "x").unwrap();
        }
        let mut claude = claude();
        claude.lock.talk = mine.clone();
        drop(claude);
        assert!(!mine.exists() && other.exists());
    }

    #[test]
    fn no_key_reaches_the_program() {
        let env = claude().env();
        let names: Vec<&str> = env.iter().map(|(name, _)| *name).collect();
        assert!(names.contains(&"CLAUDE_CONFIG_DIR"));
        assert!(
            !names
                .iter()
                .any(|n| n.contains("KEY") || n.contains("TOKEN")),
            "{names:?}"
        );
    }

    #[test]
    fn events_have_a_time_plain_paths_and_the_known_name_of_the_check() {
        let claude = claude();
        let said = |id: &str, name: &str, input: Value| {
            let block = json!({"type": "tool_use", "id": id, "name": name, "input": input});
            json!({"type": "assistant", "session_id": "n", "message": {"content": [block]}})
        };
        let done = |id: &str, text: &str| {
            let block = json!({"type": "tool_result", "tool_use_id": id, "content": text});
            json!({"type": "user", "session_id": "n", "message": {"content": [block]}})
        };
        let mut progress = Progress::default();
        let mut all = Vec::new();
        for line in [
            said("a", "Read", json!({"file_path": "/work/files/src/a.rs"})),
            done("a", "in /work/files/src/a.rs"),
            said("b", "mcp__conyard__check", json!({})),
            done("b", "All checks pass."),
        ] {
            for event in claude.events(&line.to_string()) {
                assert_eq!(progress.read(&event), None);
                all.push(serde_json::from_str::<Value>(&event).unwrap());
            }
        }
        assert_eq!(all.len(), 2);
        assert_eq!(all[0]["part"]["state"]["input"]["path"], "src/a.rs");
        assert_eq!(all[0]["part"]["state"]["output"], "in src/a.rs");
        assert_eq!(all[1]["part"]["tool"], "shell");
        assert_eq!(all[1]["part"]["state"]["input"]["command"], "conyard-check");
        assert!(all.iter().all(|e| e["timestamp"].as_u64() > Some(0)));
        assert_eq!((progress.steps, progress.unknown_events), (2, 0));
        assert_eq!(progress.session.as_deref(), Some("n"));
    }
}
