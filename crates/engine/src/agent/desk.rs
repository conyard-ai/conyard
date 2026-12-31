//! The desk of the agent: its tools run in a process of their own, inside the lock of the
//! checks (docs/HARNESS.md, section 2). There is no network, no login and nothing to write
//! outside the copy of the project, so a mistake in a tool, or a clever path of the model,
//! reaches nothing else. Both sides talk in lines of JSON: one request, one answer.

use super::{edit, outline, read, search, talk::Tool};
use crate::{
    lock::{Kind, Lock, SANDBOX},
    process,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

/// The name under which the program is the desk and nothing else.
pub const NAME: &str = "conyard-tools";
/// The answer of a tool never needs longer. A desk that is silent for this long is stopped.
const LIMIT: Duration = Duration::from_secs(30);

/// What the desk must know before the first request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Setup {
    pub root: PathBuf,
    /// The paths of the task, and the protected and the test paths of the project.
    pub allowed: Vec<String>,
    pub protected: Vec<String>,
    pub tests: Vec<String>,
}

impl Setup {
    /// A setup in which nothing may be changed. `tests` is empty too: a pattern there would
    /// allow a new test file even with `allowed` empty (edit.rs, `may_change`).
    pub fn reading(root: PathBuf) -> Self {
        Self {
            root,
            allowed: vec![],
            protected: vec![],
            tests: vec![],
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Request {
    tool: String,
    arguments: Value,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    ok: bool,
    text: String,
}

/// The tools of the desk as a model gets to know them.
pub fn tools() -> Vec<Tool> {
    let tool = |name: &str, description: &str, given: &[(&str, &str, &str, bool)]| {
        let mut fields = serde_json::Map::new();
        for (field, kind, about, _) in given {
            fields.insert(
                field.to_string(),
                json!({"type": kind, "description": about}),
            );
        }
        let needed: Vec<&str> = given.iter().filter(|g| g.3).map(|g| g.0).collect();
        Tool {
            name: name.into(),
            description: description.into(),
            schema: json!({"type": "object", "properties": fields, "required": needed}),
        }
    };
    let path = ("path", "string", "Path relative to the project", true);
    vec![
        tool(
            "search",
            "Finds a plain text in all files, with path and line number. Start here.",
            &[
                ("text", "string", "The exact text, not a pattern", true),
                (
                    "folder",
                    "string",
                    "Only below this folder, or in one file",
                    false,
                ),
            ],
        ),
        tool(
            "outline",
            "Lists the functions and types of one source file with their lines.",
            &[path],
        ),
        tool(
            "read",
            "Shows at most 200 lines of one file with line numbers.",
            &[
                path,
                ("from", "integer", "First line, 1 if left out", false),
                ("lines", "integer", "How many, 200 if left out", false),
            ],
        ),
        tool(
            "edit",
            "Replaces a text that stands exactly once in a file. Leave the line numbers out.",
            &[
                path,
                ("old", "string", "The exact text now, with its spaces", true),
                ("new", "string", "The text to put there", true),
            ],
        ),
        tool(
            "write",
            "Makes a new file. For a file that exists use edit.",
            &[path, ("text", "string", "The whole file", true)],
        ),
    ]
}

/// Only the tools that read, out of `tools()`.
pub fn reading_tools() -> Vec<Tool> {
    let reading = ["search", "outline", "read"];
    tools()
        .into_iter()
        .filter(|t| reading.contains(&t.name.as_str()))
        .collect()
}

/// The program under the name `NAME`. It gives the exit code.
pub fn main() -> i32 {
    match serve(std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => 0,
        Err(_) => 2,
    }
}

/// Runs one tool. Both kinds of answers are for the model.
fn run(setup: &Setup, rules: &edit::Rules, tool: &str, given: &Value) -> Result<String, String> {
    let root = &setup.root;
    let text = |name: &str| {
        given[name]
            .as_str()
            .ok_or_else(|| format!("{tool} needs the text `{name}`"))
    };
    let number = |name: &str, usual: usize| {
        match &given[name] {
            Value::Null => Ok(usual),
            // Some models write numbers as text.
            Value::String(n) => n.trim().parse().map_err(|_| ()),
            n => n.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or(()),
        }
        .map_err(|()| format!("`{name}` must be a whole number"))
    };
    match tool {
        "read" => read::read(
            root,
            text("path")?,
            number("from", 1)?,
            number("lines", 200)?,
        ),
        "outline" => outline::outline(root, text("path")?),
        "search" => search::search(root, text("text")?, given["folder"].as_str()),
        "edit" => {
            let path = text("path")?;
            edit::edit(root, rules, path, text("old")?, text("new")?)?;
            Ok(format!("{path} is changed."))
        }
        "write" => {
            let path = text("path")?;
            edit::write(root, rules, path, text("text")?)?;
            Ok(format!("{path} is written."))
        }
        _ => Err(format!("there is no tool {tool}")),
    }
}

/// The side in the lock: reads the setup, then answers one request after the other.
pub fn serve(input: impl BufRead, mut output: impl Write) -> Result<(), String> {
    let mut lines = input.lines();
    let first = lines.next().ok_or("no setup")?.map_err(|e| e.to_string())?;
    let setup: Setup = serde_json::from_str(&first).map_err(|e| e.to_string())?;
    let rules = edit::Rules::new(&setup.allowed, &setup.protected, &setup.tests)?;
    for line in lines {
        let line = line.map_err(|e| e.to_string())?;
        let result = match serde_json::from_str::<Request>(&line) {
            Ok(asked) => run(&setup, &rules, &asked.tool, &asked.arguments),
            Err(_) => Err("the request cannot be read".into()),
        };
        let (ok, text) = match result {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        };
        let answer = serde_json::to_string(&Answer { ok, text }).map_err(|e| e.to_string())?;
        writeln!(output, "{answer}")
            .and_then(|()| output.flush())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Conyard's side of the desk. The process ends with it.
pub struct Desk {
    child: Child,
    input: ChildStdin,
    answers: Receiver<String>,
}

impl Desk {
    /// Starts `program`, which is this Conyard itself, as the desk for `setup.root`.
    /// It makes a folder `desk` of its own in `tmp`, and replaces only that one.
    pub fn open(program: &Path, home: &Path, tmp: &Path, setup: &Setup) -> Result<Self, String> {
        let failed = |e: std::io::Error| format!("cannot start the tools of the agent: {e}");
        let tmp = tmp.join("desk");
        crate::workspace::remove(&tmp)?;
        fs::create_dir_all(&tmp).map_err(failed)?;
        // The lock knows only real paths, and the rules of the tools follow no link.
        let tmp = &tmp.canonicalize().map_err(failed)?;
        let setup = &Setup {
            root: setup.root.canonicalize().map_err(failed)?,
            ..setup.clone()
        };
        let own = tmp.join(NAME);
        fs::copy(program, &own).map_err(failed)?;
        let lock = Lock {
            kind: Kind::Check,
            home: home.into(),
            work: setup.root.clone(),
            tmp: tmp.into(),
            bin: tmp.into(),
            program: own.clone(),
        };
        let args = lock.wrap(&[&own.display().to_string()]);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let env: [(&str, &OsStr); 1] = [("TMPDIR", tmp.as_os_str())];
        let mut child = process::command(SANDBOX, &args, &setup.root, &env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let input = child.stdin.take().expect("stdin is piped");
        let output = child.stdout.take().expect("stdout is piped");
        let (send, answers) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut desk = Self {
            child,
            input,
            answers,
        };
        desk.send(&json!(setup))?;
        Ok(desk)
    }

    fn send(&mut self, line: &Value) -> Result<(), String> {
        writeln!(self.input, "{line}")
            .and_then(|()| self.input.flush())
            .map_err(|_| "the tools of the agent stopped".to_string())
    }

    /// Runs one tool. The inner result is for the model; the outer error means that the desk
    /// itself is gone, and the attempt with it.
    pub fn ask(&mut self, tool: &str, arguments: &Value) -> Result<Result<String, String>, String> {
        self.send(&json!(Request {
            tool: tool.into(),
            arguments: arguments.clone(),
        }))?;
        let line = self.answers.recv_timeout(LIMIT).map_err(|_| {
            // A late answer would be taken for that of the next request.
            let _ = self.child.kill();
            format!("the tool {tool} did not answer")
        })?;
        let answer: Answer = serde_json::from_str(&line)
            .map_err(|_| "the tools of the agent answered something unreadable")?;
        Ok(if answer.ok {
            Ok(answer.text)
        } else {
            Err(answer.text)
        })
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk(root: &Path, asked: &[(&str, Value)]) -> Vec<(bool, String)> {
        talk_setup(
            Setup {
                root: root.into(),
                allowed: vec!["a.rs".into(), "new.rs".into()],
                protected: vec!["Cargo.toml".into()],
                tests: vec![],
            },
            asked,
        )
    }

    fn talk_setup(setup: Setup, asked: &[(&str, Value)]) -> Vec<(bool, String)> {
        let mut input = format!("{}\n", json!(setup));
        for (tool, arguments) in asked {
            input += &format!("{}\n", json!({"tool": tool, "arguments": arguments}));
        }
        let mut output = Vec::new();
        serve(input.as_bytes(), &mut output).unwrap();
        String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Answer>(l).unwrap())
            .map(|a| (a.ok, a.text))
            .collect()
    }

    #[test]
    fn every_tool_answers_on_one_line_and_mistakes_are_told() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.rs"), "fn one() {}\nfn two() {}\n").unwrap();
        fs::write(root.join("Cargo.toml"), "x").unwrap();
        let answers = talk(
            root,
            &[
                ("read", json!({"path": "a.rs", "from": "2"})),
                ("outline", json!({"path": "a.rs"})),
                ("search", json!({"text": "two"})),
                (
                    "edit",
                    json!({"path": "a.rs", "old": "two", "new": "three"}),
                ),
                ("write", json!({"path": "new.rs", "text": "a\nb"})),
                (
                    "edit",
                    json!({"path": "Cargo.toml", "old": "x", "new": "y"}),
                ),
                ("read", json!({})),
                ("read", json!({"path": "a.rs", "from": -1})),
                ("read", json!({"path": 7})),
                ("shell", json!({"command": "ls"})),
            ],
        );
        let ok: Vec<bool> = answers.iter().map(|a| a.0).collect();
        assert_eq!(
            ok,
            [
                true, true, true, true, true, false, false, false, false, false
            ]
        );
        for (at, part) in [
            (0, "2\tfn two"),
            (1, "fn one()"),
            (2, "a.rs:2"),
            (5, "protected"),
            (6, "`path`"),
            (7, "whole number"),
            (9, "no tool shell"),
        ] {
            assert!(answers[at].1.contains(part), "{at}: {:?}", answers[at]);
        }
        let text = fs::read_to_string(root.join("a.rs")).unwrap();
        assert_eq!(text, "fn one() {}\nfn three() {}\n");
        assert_eq!(fs::read_to_string(root.join("new.rs")).unwrap(), "a\nb");
    }

    #[test]
    fn a_broken_request_is_answered_and_a_broken_setup_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let setup = json!({"root": dir.path(), "allowed": ["a"], "protected": [], "tests": []});
        let mut output = Vec::new();
        serve(format!("{setup}\nno json\n").as_bytes(), &mut output).unwrap();
        assert!(
            String::from_utf8(output)
                .unwrap()
                .contains("cannot be read")
        );
        assert!(serve("{}\n".as_bytes(), Vec::new()).is_err());
        assert!(serve("".as_bytes(), Vec::new()).is_err());
    }

    #[test]
    fn every_tool_that_is_offered_exists() {
        let dir = tempfile::tempdir().unwrap();
        let asked: Vec<_> = tools().into_iter().map(|t| (t.name, t.schema)).collect();
        assert_eq!(asked.len(), 5);
        for (name, schema) in &asked {
            assert_eq!(schema["type"], "object");
            let text = &talk(dir.path(), &[(name, json!({}))])[0].1;
            assert!(text.contains("needs the text"), "{name}: {text}");
        }
    }

    #[test]
    fn reading_tools_only_read() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.rs"), "fn one() {}\n").unwrap();
        assert_eq!(
            reading_tools()
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            ["search", "outline", "read"]
        );
        let answers = talk_setup(
            Setup::reading(dir.path().into()),
            &[
                ("search", json!({"text": "one"})),
                ("outline", json!({"path": "a.rs"})),
                ("read", json!({"path": "a.rs"})),
            ],
        );
        assert_eq!(answers.iter().map(|a| a.0).collect::<Vec<_>>(), [true; 3]);
        assert!(answers[0].1.contains("a.rs:1"));
        assert!(answers[1].1.contains("fn one()"));
        assert!(answers[2].1.contains("fn one()"));
    }

    #[test]
    fn reading_refuses_an_edit_of_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.rs"), "one\n").unwrap();
        let answers = talk_setup(
            Setup::reading(dir.path().into()),
            &[("edit", json!({"path": "a.rs", "old": "one", "new": "two"}))],
        );
        assert!(!answers[0].0);
        assert!(answers[0].1.contains("outside the paths of the task"));
        assert_eq!(
            fs::read_to_string(dir.path().join("a.rs")).unwrap(),
            "one\n"
        );
    }

    #[test]
    fn reading_refuses_a_new_file_in_tests() {
        let dir = tempfile::tempdir().unwrap();
        let answers = talk_setup(
            Setup::reading(dir.path().into()),
            &[
                ("write", json!({"path": "tests/new.rs", "text": "x"})),
                (
                    "write",
                    json!({"path": "crates/engine/tests/new.rs", "text": "x"}),
                ),
            ],
        );
        assert_eq!(answers.iter().map(|a| a.0).collect::<Vec<_>>(), [false; 2]);
        assert!(!dir.path().join("tests/new.rs").exists());
        assert!(!dir.path().join("crates/engine/tests/new.rs").exists());
    }
}
