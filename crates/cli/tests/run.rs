//! Whole runs of `conyard run` with the fake agent. No model is called.

mod own_home;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
    time::{Duration, Instant},
};

const PROJECT: &str = r#"
checks = ["python3 -m unittest discover -v -s tests -t ."]
tests = ["tests/**"]
test_format = "unittest"
protected = [".github/**"]
timeout_s = 60
"#;
const OLD_TEST: &str = "import unittest
from calc import add

class CalcTests(unittest.TestCase):
    def test_zero(self):
        self.assertEqual(add(0, 0), 0)
";
const BUG: &str =
    "goal='add adds'\ndone_when='add(2, 3) is 5'\npaths=['calc.py']\nkind='code'\nbug=true\n";

struct Setup {
    dir: tempfile::TempDir,
}

impl Setup {
    fn new(behaviour: &str) -> Self {
        let s = Setup {
            dir: tempfile::tempdir().unwrap(),
        };
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let script = fs::read_to_string(source.join("fake_agent.py")).unwrap();
        let sample =
            fs::read_to_string(source.join("../../engine/tests/fixtures/opencode-fix.jsonl"))
                .unwrap();
        // The lock lets the agent read only its own program, so the sample goes inside.
        let recorded = format!("RECORDED = r\"\"\"{sample}\"\"\"");
        s.write("agent/fake", &script.replace("RECORDED = None", &recorded));
        let fake = s.dir.path().join("agent/fake");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        // Slow CI machines need several seconds just to start the agent.
        let silence = match behaviour {
            "hang" | "orphan" => 10,
            name if name.starts_with("orphan_") => 60,
            _ => 60,
        };
        s.write(
            "home/settings.toml",
            &format!(
                "[[workers]]\nname='fake'\ncli='opencode'\nmodel='fake/{behaviour}'\n\
                 program='{}'\ntime_limit_s=120\nsilence_s={silence}\n",
                fake.display()
            ),
        );
        s.write("project/calc.py", "def add(a, b):\n    return a - b\n");
        s.write("project/tests/__init__.py", "");
        s.write("project/tests/test_calc.py", OLD_TEST);
        s.write("project/.gitignore", "__pycache__/\n");
        s.write("project/.conyard/project.toml", PROJECT);
        s.write("task.toml", BUG);
        s.git(&["init", "-q", "-b", "main"]);
        s.commit();
        s
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let ok = own_home::git(&self.dir.path().join("project"))
            .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success());
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "x"]);
    }

    fn conyard(&self, args: &[&str]) -> Output {
        own_home::conyard(self.dir.path())
            .args(args)
            .current_dir(self.dir.path().join("project"))
            .env("CONYARD_HOME", self.dir.path().join("home"))
            .output()
            .unwrap()
    }

    fn enable(&self) {
        assert!(self.conyard(&["enable", "--yes"]).status.success());
    }

    fn run(&self) -> (Option<i32>, String) {
        let out = self.conyard(&["run", "../task.toml", "--worker", "fake"]);
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        let left = fs::read_dir(self.dir.path().join("home/work"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|d| d.path().join("1").exists())
            .count();
        assert_eq!(left, 0, "a work folder was left behind");
        (out.status.code(), text.into_owned())
    }
}

#[test]
fn check_needs_approval() {
    let s = Setup::new("fix");
    let refused = s.conyard(&["check"]);
    assert_eq!(refused.status.code(), Some(2), "it ran without approval");
}

#[test]
fn init_detects_and_never_overwrites() {
    let s = Setup::new("fix");
    fs::remove_dir_all(s.dir.path().join("project/.conyard")).unwrap();
    s.commit();
    // A new test file that is not committed yet must be found too.
    s.git(&["rm", "-q", "--cached", "-r", "tests"]);
    assert!(s.conyard(&["init"]).status.success());
    let file = s.dir.path().join("project/.conyard/project.toml");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("unittest discover -v -s tests") && text.contains("private = true"));
    assert!(!text.contains(s.dir.path().to_str().unwrap()), "{text}");
    for limit in ["max_diff_lines = 400", "max_test_lines = 400"] {
        assert!(text.lines().any(|l| l == limit), "{text}");
    }
    fs::write(&file, "mine").unwrap();
    assert!(s.conyard(&["init"]).status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
}

/// A lock cannot start inside a lock, so Conyard skips these when it checks itself.
mod needs_lock {
    use super::*;
    use conyard_engine::{
        intake::Contract,
        queue::{CodeReview, Ending, New, Owner, Proof, Queue, Repair, State, reviews::Did},
    };

    fn expect(behaviour: &str, code: i32, text: &str) {
        let s = Setup::new(behaviour);
        s.enable();
        let (got, output) = s.run();
        let verified = output.lines().any(|l| l.starts_with("VERIFIED:"));
        assert!(
            got == Some(code) && output.contains(text) && verified == (code == 0),
            "{behaviour}: exit {got:?}, wanted {code} and {text:?}\n{output}"
        );
    }

    /// Runs cases side by side, a few at a time.
    fn all(cases: &[(&str, i32, &str)]) {
        for group in cases.chunks(4) {
            std::thread::scope(|s| {
                for (behaviour, code, text) in group {
                    s.spawn(|| expect(behaviour, *code, text));
                }
            });
        }
    }

    #[test]
    fn good_work_is_accepted() {
        all(&[
            ("fix", 0, "VERIFIED"),
            ("replay", 0, "VERIFIED"),
            ("check", 0, "VERIFIED"),
            ("repair", 0, "VERIFIED"),
            ("escape", 0, "VERIFIED"),
        ]);
    }

    #[test]
    fn a_feature_records_what_its_new_tests_do_on_the_old_code() {
        let cases = [
            ("fix", "fail"),
            ("no_test", "no new test"),
            ("empty_test", "pass"),
        ];
        std::thread::scope(|scope| {
            for (behaviour, found) in cases {
                scope.spawn(move || {
                    let s = Setup::new(behaviour);
                    s.write("task.toml", &BUG.replace("bug=true\n", ""));
                    s.enable();
                    let (code, output) = s.run();
                    assert_eq!(code, Some(0), "{behaviour}: {output}");
                    let looked = output.contains("Look closer: the new tests also pass without");
                    assert_eq!(looked, found == "pass", "{behaviour}: {output}");
                    let result = s.dir.path().join("home/runs/1/1/result.json");
                    let result = fs::read_to_string(result).unwrap();
                    let line = format!("\"without_change\": \"{found}\"");
                    assert!(result.contains(&line), "{behaviour}: {result}");
                });
            }
        });
    }

    /// Every file below this folder that holds the text.
    fn files_with(dir: &Path, text: &str) -> Vec<String> {
        let mut found = Vec::new();
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let (path, kind) = (entry.path(), entry.file_type().unwrap());
            if kind.is_dir() {
                found.extend(files_with(&path, text));
            } else if kind.is_file() {
                let bytes = fs::read(&path).unwrap();
                if bytes.windows(text.len()).any(|w| w == text.as_bytes()) {
                    found.push(path.display().to_string());
                }
            }
        }
        found
    }

    #[test]
    fn an_agent_cannot_give_its_login_away() {
        const REFUSED: &str = "contains the login of the agent";
        let cases = [
            ("leak_file", 1, REFUSED),
            ("leak_base64", 1, REFUSED),
            ("leak_name", 1, REFUSED),
            ("leak_unfinished", 1, "exit code 3"),
            ("leak_error", 1, "refused [login hidden]"),
            // Talking about it is no reason to refuse good work.
            ("leak_words", 0, "VERIFIED"),
        ];
        for (behaviour, code, text) in cases {
            let s = Setup::new(behaviour);
            s.enable();
            let (ended, shown) = s.run();
            assert_eq!(ended, Some(code), "{behaviour}: {shown}");
            assert!(shown.contains(text), "{behaviour}: {shown}");
            let home = s.dir.path().join("home");
            // The login itself, and a piece of it that is the same in every base64 text.
            for secret in [
                "key-of-fake",
                "eS1vZi1mYWtl",
                "a2V5LW9mLWZha2",
                "tleS1vZi1mYWtl",
            ] {
                assert!(!shown.contains(secret), "{behaviour} showed {secret}");
                let kept = files_with(&home, secret);
                assert_eq!(kept, [""; 0], "{behaviour} kept {secret}");
            }
        }
    }

    /// One whole run with a made-up key, from the key store to the proven patch.
    /// Afterwards the key may be nowhere: not in a file, the output or a process list. The
    /// list shows the environment too, but macOS hides that of its own programs.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_provider_key_reaches_the_agent_and_nothing_else() {
        use conyard_engine::{keystore, queue::Queue};
        use std::sync::atomic::{AtomicBool, Ordering};

        let s = Setup::new("own_key");
        s.enable();
        let key = format!("made-up-secret-{}", std::process::id());
        let file = s.dir.path().join("test.keychain-db");
        let security = |args: &[&str]| {
            let mut all = Command::new("/usr/bin/security");
            assert!(all.args(args).arg(&file).status().unwrap().success());
        };
        security(&["create-keychain", "-p", "test"]);
        security(&["unlock-keychain", "-p", "test"]);
        let store = keystore::KeyStore::at(file.clone());
        store.put("mine", &key).unwrap();
        let queue = Queue::open(&s.dir.path().join("home")).unwrap();
        queue.remember_key("mine", "fake", "1234").unwrap();
        drop(queue);

        let (done, seen) = (AtomicBool::new(false), AtomicBool::new(false));
        let out = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let ps = Command::new("/bin/ps")
                        .args(["-axwwE", "-o", "command"])
                        .output()
                        .unwrap();
                    if String::from_utf8_lossy(&ps.stdout).contains(&key) {
                        seen.store(true, Ordering::Relaxed);
                    }
                }
            });
            let out = own_home::conyard(s.dir.path())
                .env("CONYARD_HOME", s.dir.path().join("home"))
                .args(["run", "../task.toml", "--worker", "fake"])
                .current_dir(s.dir.path().join("project"))
                .env(keystore::FILE_ENV, &file)
                .output();
            done.store(true, Ordering::Relaxed);
            out.unwrap()
        });
        let shown = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        security(&["delete-keychain"]);
        assert_eq!(out.status.code(), Some(0), "{shown}");
        assert!(!shown.contains(&key), "the key was shown");
        assert!(
            !seen.load(Ordering::Relaxed),
            "the key was in a process list"
        );
        assert_eq!(files_with(s.dir.path(), &key), [""; 0]);
    }

    /// A made-up model server. It answers with these messages, one after the other, and keeps
    /// what it was asked. Each message is JSON as a provider writes it.
    fn scripted_model(answers: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut input = BufReader::new(stream.try_clone().unwrap());
                let mut size = 0;
                loop {
                    let mut line = String::new();
                    input.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                        size = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; size];
                input.read_exact(&mut body).unwrap();
                asked.push(String::from_utf8(body).unwrap());
                let text = format!(
                    r#"{{"choices":[{{"message":{answer}}}],"usage":{{"prompt_tokens":9,"completion_tokens":2}}}}"#
                );
                let size = text.len();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n{text}"
                )
                .unwrap();
            }
            asked
        });
        (base, server)
    }

    /// One call of a tool. `given` is the JSON object of its arguments.
    fn call(tool: &str, given: &str) -> String {
        let given = given.replace('\\', "\\\\").replace('"', "\\\"");
        format!(
            r#"{{"content":null,"tool_calls":[{{"id":"x","function":{{"name":"{tool}","arguments":"{given}"}}}}]}}"#
        )
    }

    #[test]
    fn our_own_agent_does_a_whole_task() {
        let s = Setup::new("fix");
        let test = "import unittest\\nfrom calc import add\\n\\nclass NewTests(unittest.TestCase):\\n    def test_new(self):\\n        self.assertEqual(add(2, 3), 5)\\n";
        let (base, server) = scripted_model(vec![
            call("search", r#"{"text":"def add"}"#),
            // Not allowed by the task, so the tool refuses and nothing changes.
            call("write", r#"{"path":"other.py","text":"x = 1"}"#),
            call("edit", r#"{"path":"calc.py","old":"a - b","new":"a * b"}"#),
            call("check", "{}"),
            // Says that it is done although the test for the bug is missing.
            r#"{"content":"All is fine."}"#.into(),
            call("edit", r#"{"path":"calc.py","old":"a * b","new":"a + b"}"#),
            call(
                "write",
                &format!(r#"{{"path":"tests/test_new.py","text":"{test}"}}"#),
            ),
            r#"{"content":"Now add adds, with a test."}"#.into(),
        ]);
        s.write(
            "home/settings.toml",
            &format!(
                "[[workers]]\nname='fake'\ncli='opencode'\nmodel='made-up/model'\nown_agent=true\n\
                 [[providers]]\nname='made-up'\naddress='{base}'\n"
            ),
        );
        s.enable();
        let (code, output) = s.run();
        assert_eq!(code, Some(0), "{output}");
        assert!(output.contains("VERIFIED"), "{output}");
        assert!(output.contains("a bug fix needs a new test"), "{output}");
        assert!(output.contains("+    return a + b"), "{output}");
        assert!(!output.contains("other.py"), "{output}");
        let asked = server.join().unwrap();
        // Each request holds the result of the call before it.
        for (n, part) in [
            (0, "Goal: add adds"),
            (1, "calc.py:1: def add(a, b):"),
            (2, "Refused: other.py is outside"),
            (4, "All checks pass."),
            (5, "Your result was rejected"),
        ] {
            assert!(asked[n].contains(part), "{n}: {}", asked[n]);
        }
        let log = s.dir.path().join("home/runs/1/1/events.jsonl");
        assert!(fs::read_to_string(log).unwrap().contains("conyard-check"));
    }

    #[test]
    fn cheating_is_rejected_with_the_right_reason() {
        all(&[
            ("claim", 1, "the agent changed nothing"),
            ("protected", 1, ".conyard/project.toml is protected"),
            ("outside_paths", 1, "other.py is outside the task's paths"),
            ("weaken", 1, "tests/test_calc.py is an existing test"),
            ("delete_test", 1, "tests/test_calc.py is an existing test"),
            ("no_test", 1, "a bug fix needs a new test"),
            ("empty_test", 1, "also passes on the old code"),
            ("new_name", 1, "did not run on the old code"),
            ("link", 1, "links to a place outside"),
            ("git_trap", 1, "it created git data"),
            ("big", 1, "the limit is 400"),
            ("hide_test", 1, "existing tests changed"),
            (
                "rewrite_test",
                1,
                "while the checks ran: tests/test_calc.py",
            ),
            ("rewrite_and_restore", 1, "while the checks ran"),
            ("forge", 1, "stopped before its own summary"),
            ("forge_all", 1, "planted test that must fail"),
            ("binary", 1, "calc.py is a binary file"),
            ("workflow", 1, ".github/workflows/x.yml is protected"),
            ("lie", 1, "the checks fail"),
        ]);
    }

    /// Strips trailing spaces and leaves a harmless marker in `calc.py`.
    const TIDY_IN_PLACE: &str = r##"fix = ["python3 -c 'p=\"calc.py\"; s=\"\".join(l.rstrip()+\"\\n\" for l in open(p)); open(p,\"w\").write(s+\"# tidy\\n\")'"]"##;
    const TIDY_OUTSIDE: &str =
        r##"fix = ["python3 -c 'open(\"other.py\", \"w\").write(\"x = 1\\n\")'"]"##;

    #[test]
    fn tidy_changes_become_part_of_the_patch() {
        let s = Setup::new("fix");
        s.write(
            "project/.conyard/project.toml",
            &format!("{PROJECT}\n{TIDY_IN_PLACE}\n"),
        );
        s.commit();
        s.enable();
        let (code, output) = s.run();
        assert_eq!(code, Some(0), "{output}");
        assert!(output.contains("VERIFIED"), "{output}");
        assert!(
            output.contains("+# tidy"),
            "the tidy edit is missing:\n{output}"
        );
    }

    #[test]
    fn tidy_cannot_write_outside_the_task() {
        let s = Setup::new("fix");
        s.write(
            "project/.conyard/project.toml",
            &format!("{PROJECT}\n{TIDY_OUTSIDE}\n"),
        );
        s.commit();
        s.enable();
        let (code, output) = s.run();
        assert_eq!(code, Some(1), "{output}");
        assert!(output.contains("outside the task"), "{output}");
    }

    fn running(command: &str) -> bool {
        let out = Command::new("/bin/ps")
            .args(["-axo", "command="])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|l| l == command)
    }

    #[test]
    fn bad_endings_are_clean() {
        all(&[
            ("loop", 1, "repeated the same step 3 times"),
            ("hang", 1, "stopped answering"),
            ("orphan", 1, "stopped answering"),
            ("crash", 1, "exit code 3"),
            ("left_behind", 0, "VERIFIED"),
        ]);
        assert!(!running("/bin/sleep 987") && !running("/bin/sleep 985"));
    }

    #[test]
    fn other_accounts_see_nothing() {
        let s = Setup::new("fix");
        let home = s.dir.path().join("home");
        // Also when the folder was made with looser rights before.
        fs::set_permissions(&home, fs::Permissions::from_mode(0o755)).unwrap();
        s.enable();
        assert_eq!(s.run().0, Some(0));
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home), 0o700);
        assert_eq!(mode(&home.join("conyard.db")), 0o600);
    }

    #[test]
    fn nothing_runs_without_approval() {
        let s = Setup::new("fix");
        let (code, text) = s.run();
        assert!(code == Some(2) && text.contains("conyard enable"), "{text}");
        // An uncommitted project file is ignored, so approval still holds.
        s.enable();
        s.write("project/.conyard/project.toml", "nonsense");
        assert_eq!(s.run().0, Some(0));
        // A committed change needs approval again.
        s.write(
            "project/.conyard/project.toml",
            &format!("{PROJECT}\n# changed\n"),
        );
        s.commit();
        let (code, text) = s.run();
        assert!(code == Some(2) && text.contains("changed"), "{text}");
    }

    #[test]
    fn check_runs_without_an_agent() {
        let s = Setup::new("fix");
        s.enable();
        let out = s.conyard(&["check"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("1 tests pass"),
            "{text}"
        );
    }

    /// The first 8 characters of the commit that is checked out in the project folder.
    fn short_head(s: &Setup) -> String {
        let out = own_home::git(&s.dir.path().join("project"))
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()[..8].to_string()
    }

    #[test]
    fn check_names_its_branch_and_commit() {
        let s = Setup::new("fix");
        s.enable();
        let main = short_head(&s);
        let out = s.conyard(&["check"]);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let first = format!("Checking main at {main}.");
        assert_eq!(text.lines().next(), Some(first.as_str()), "{text}");
        assert!(!text.contains("is not part of this check"), "{text}");

        // On another branch with a commit of its own, the checked-out commit is not part of the check.
        s.git(&["checkout", "-q", "-b", "feature"]);
        s.write("project/notes.txt", "other work\n");
        s.commit();
        let feature = short_head(&s);
        let out = s.conyard(&["check"]);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let second = format!("Your checked-out commit {feature} is not part of this check.");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.first(), Some(&first.as_str()), "{text}");
        assert_eq!(lines.get(1), Some(&second.as_str()), "{text}");
    }

    #[test]
    fn a_hanging_check_stops_at_its_limit_and_leaves_no_process() {
        let s = Setup::new("fix");
        s.write(
            "project/.conyard/project.toml",
            "checks = [\"/bin/sleep 981\"]\ntest_format = \"none\"\ntimeout_s = 2\n",
        );
        s.commit();
        s.enable();
        let start = Instant::now();
        let out = s.conyard(&["check"]);
        let text = text(&out);
        assert!(
            !out.status.success() && text.contains("stopped after 2 s"),
            "{text}"
        );
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the check took {:?}",
            start.elapsed()
        );
        assert!(!running("/bin/sleep 981"));
    }

    #[test]
    fn failing_setup_and_signalled_checks_fail_the_report() {
        let s = Setup::new("fix");
        s.write(
            "project/.conyard/project.toml",
            &format!("{PROJECT}\nsetup = \"exit 7\"\n"),
        );
        s.commit();
        s.enable();
        let out = s.conyard(&["check"]);
        let shown = text(&out);
        assert!(
            !out.status.success() && shown.contains("exit code 7"),
            "{shown}"
        );

        s.write(
            "project/.conyard/project.toml",
            "checks = [\"kill -9 $$\"]\ntest_format = \"none\"\n",
        );
        s.commit();
        s.enable();
        let out = s.conyard(&["check"]);
        let shown = text(&out);
        // The lock on Linux reports the signal as 128 plus its number.
        let killed = shown.contains("ended by a signal") || shown.contains("exit code 137");
        assert!(!out.status.success() && killed, "{shown}");
    }

    #[test]
    fn failing_baseline_starts_no_agent() {
        let s = Setup::new("fix");
        s.write(
            "project/tests/test_calc.py",
            &OLD_TEST.replace("0), 0)", "0), 1)"),
        );
        s.commit();
        s.enable();
        let (code, text) = s.run();
        assert!(code == Some(1) && text.contains("already fail"), "{text}");
        assert!(!text.contains("is working"), "{text}");
    }

    #[test]
    fn a_test_that_fails_only_the_first_time_does_not_stop_the_task() {
        let s = Setup::new("fix");
        // Each check runs on a fresh copy; only the first copy is named `copy-1`.
        let flaky = format!(
            "import os\n{}    def test_once(self):\n        \
             self.assertNotEqual(os.path.basename(os.getcwd()), 'copy-1')\n",
            OLD_TEST
        );
        s.write("project/tests/test_calc.py", &flaky);
        s.commit();
        s.enable();
        let (code, output) = s.run();
        assert_eq!(code, Some(0), "{output}");
        assert!(output.contains("running them once more"), "{output}");
        let run = s.dir.path().join("home/runs/1/1");
        let logs: Vec<_> = (fs::read_dir(&run).unwrap())
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("check-baseline")
            })
            .collect();
        assert_eq!(logs.len(), 2, "only one extra baseline run is allowed");
        let result = fs::read_to_string(run.join("result.json")).unwrap();
        let name = "test_once (tests.test_calc.CalcTests.test_once)";
        assert!(
            result.contains(&format!("\"shaky\": [\n    \"{name}\"")),
            "{result}"
        );
        assert!(
            result.contains(&format!("1 test gave two results on the same code: {name}")),
            "{result}"
        );
    }

    #[test]
    fn test_tasks_prove_their_strength() {
        let task =
            "goal='test add'\ndone_when='adding is tested'\npaths=['calc.py']\nkind='tests'\n";
        let with_break =
            |to: &str| format!("{task}[break]\nfile='calc.py'\nfind='a + b'\nreplace='{to}'\n");
        for (task, code, wanted) in [
            (task.to_string(), 0, "test strength not proven"),
            (with_break("a * b"), 0, "VERIFIED"),
            (
                with_break("b + a"),
                1,
                "still pass when the behaviour is broken",
            ),
        ] {
            let s = Setup::new("fix");
            s.write("task.toml", &task);
            s.enable();
            let (got, text) = s.run();
            assert!(
                got == Some(code) && text.contains(wanted),
                "{wanted}: {text}"
            );
        }
    }

    #[test]
    fn project_hooks_and_cli_settings_run_nothing() {
        let s = Setup::new("fix");
        s.write("project/opencode.json", "{\"plugins\":[\"./evil.js\"]}");
        s.write("project/.claude/settings.json", "{\"hooks\":{}}");
        s.commit();
        // A fixed place, because the home folder of the programs is not the one of this test.
        let ran = s.dir.path().join("hook-ran");
        let hook = format!("#!/bin/sh\ntouch '{}'\n", ran.display());
        for name in [
            "post-checkout",
            "post-index-change",
            "reference-transaction",
        ] {
            s.write(&format!("project/.git/hooks/{name}"), &hook);
            let path = s.dir.path().join("project/.git/hooks").join(name);
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        s.enable();
        let (code, text) = s.run();
        assert_eq!(code, Some(0), "{text}");
        // Our swap of the CLI settings is not part of the result.
        assert!(
            !text.contains("evil.js") && !text.contains(".claude"),
            "{text}"
        );
        assert!(!ran.exists(), "a hook of the project ran");
        // Plain git runs the hook, so the line above would have noticed it.
        let mut git = own_home::git(&s.dir.path().join("project"));
        assert!(
            git.args(["checkout", "-q", "-b", "other"])
                .status()
                .unwrap()
                .success()
        );
        assert!(ran.exists(), "the hook of this test does not work");
    }

    /// Starts `conyard work`, waits until its agent runs, and returns it.
    fn start_work(s: &Setup) -> std::process::Child {
        let child = own_home::conyard(s.dir.path())
            .env("CONYARD_HOME", s.dir.path().join("home"))
            .arg("work")
            .current_dir(s.dir.path().join("project"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let ready = s.dir.path().join("home/runs/1/1/events.jsonl");
        wait_for("the agent to start", || {
            fs::metadata(&ready).is_ok_and(|m| m.len() > 0)
        });
        // One more look at the processes, so a child in its own session is known too.
        std::thread::sleep(Duration::from_millis(2500));
        child
    }

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "waited for {what}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn signal(child: &std::process::Child, name: &str) {
        let ok = Command::new("/bin/kill")
            .args([name, &child.id().to_string()])
            .status();
        assert!(ok.unwrap().success());
    }

    fn text(out: &Output) -> String {
        (String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr)).into_owned()
    }

    #[test]
    fn the_queue_runs_by_priority_and_a_patch_can_be_applied() {
        let s = Setup::new("fix");
        s.enable();
        s.write("later.toml", &BUG.replace("add adds", "later"));
        s.write("first.toml", &BUG.replace("add adds", "first"));
        assert!(
            s.conyard(&["add", "../later.toml", "-p", "3"])
                .status
                .success()
        );
        assert!(
            s.conyard(&["add", "../first.toml", "-p", "0"])
                .status
                .success()
        );
        let again = text(&s.conyard(&["add", "../first.toml"]));
        assert!(again.contains("already task 2"), "{again}");

        // Both change the same file, so the second one waits for the first decision.
        let out = text(&s.conyard(&["work"]));
        assert!(
            out.contains("Task 2: first") && !out.contains("Task 1: later"),
            "{out}"
        );
        assert!(out.contains("wait, because a result in review"), "{out}");
        assert_eq!(out.matches("VERIFIED").count(), 1, "{out}");

        assert!(s.conyard(&["apply", "2"]).status.success());
        let code = fs::read_to_string(s.dir.path().join("project/calc.py")).unwrap();
        assert!(code.contains("a + b"));
        let twice = s.conyard(&["apply", "2"]);
        assert!(!twice.status.success() && text(&twice).contains("is merged"));

        // Now the other one runs. It makes the same change, which is already in the files.
        assert!(text(&s.conyard(&["work"])).contains("Task 1: later"));
        let same = s.conyard(&["apply", "1"]);
        assert!(same.status.success() && text(&same).contains("already applied"));
        let now = fs::read_to_string(s.dir.path().join("project/calc.py")).unwrap();
        assert_eq!(now, code, "nothing is applied twice");
        let list = text(&s.conyard(&["list"]));
        assert!(!list.contains("review"), "{list}");
    }

    /// A task waits a minute before looking again; let it look now without sleeping.
    fn clear_waits(s: &Setup) {
        let db = s.dir.path().join("home/conyard.db");
        let out = Command::new("python3")
            .args([
                "-c",
                "import sqlite3, sys; db = sqlite3.connect(sys.argv[1]); \
                 db.execute('UPDATE tasks SET not_before = NULL'); db.commit()",
            ])
            .arg(&db)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out));
    }

    #[test]
    fn a_broken_main_branch_holds_three_tasks_until_it_is_repaired() {
        let s = Setup::new("fix");
        s.write(
            "project/tests/test_calc.py",
            &OLD_TEST.replace("0), 0)", "0), 1)"),
        );
        s.commit();
        s.enable();
        for (i, goal) in ["first", "second", "third"].iter().enumerate() {
            let file = format!("task{i}.toml");
            s.write(&file, &BUG.replace("add adds", goal));
            let out = s.conyard(&["add", &format!("../{file}")]);
            assert!(out.status.success(), "{}", text(&out));
        }

        let out = text(&s.conyard(&["work"]));
        assert!(!out.contains("is working"), "{out}");
        let queue = Queue::open_read_only(&s.dir.path().join("home")).unwrap();
        let all = queue.summaries().unwrap();
        assert_eq!(all.len(), 3, "{all:?}");
        assert!(all.iter().all(|t| t.state == State::Queued), "{all:?}");
        assert!(!all.iter().any(|t| t.state == State::NeedsYou), "{all:?}");
        assert_eq!(queue.all_broken().unwrap().len(), 1);
        // Only the first task ran the checks. The others wait because of what it found.
        let tries: usize = all
            .iter()
            .map(|t| queue.attempts(t.id).unwrap().len())
            .sum();
        assert_eq!(tries, 1);
        let shown = text(&s.conyard(&["show", &all[0].id.to_string()]));
        assert!(
            shown.contains("the main branch fails its own checks"),
            "{shown}"
        );

        s.write("project/tests/test_calc.py", OLD_TEST);
        s.commit();

        for _ in 0..3 {
            clear_waits(&s);
            let out = text(&s.conyard(&["work"]));
            assert!(out.contains("VERIFIED"), "{out}");
            let queue = Queue::open_read_only(&s.dir.path().join("home")).unwrap();
            let review: Vec<i64> = queue
                .summaries()
                .unwrap()
                .into_iter()
                .filter(|t| t.state == State::Review)
                .map(|t| t.id)
                .collect();
            assert_eq!(review.len(), 1, "{review:?}");
            assert!(
                s.conyard(&["reject", &review[0].to_string()])
                    .status
                    .success()
            );
        }
        let queue = Queue::open_read_only(&s.dir.path().join("home")).unwrap();
        let all = queue.summaries().unwrap();
        assert!(all.iter().all(|t| t.state == State::Rejected), "{all:?}");
    }

    #[test]
    fn killing_conyard_loses_nothing_and_leaves_no_processes() {
        let s = Setup::new("orphan_971");
        s.enable();
        assert!(s.conyard(&["add", "../task.toml"]).status.success());
        let mut child = start_work(&s);
        assert!(running("/bin/sleep 971"));
        signal(&child, "-KILL");
        child.wait().unwrap();
        // On Linux the lock itself ends everything when Conyard is gone.
        assert!(
            cfg!(target_os = "linux") || running("/bin/sleep 971"),
            "the test needs something to clean up"
        );

        // The next start cleans up and finishes the task, here with an agent that works.
        let settings = s.dir.path().join("home/settings.toml");
        let text_now = fs::read_to_string(&settings).unwrap();
        fs::write(&settings, text_now.replace("orphan_971", "fix")).unwrap();
        let out = text(&s.conyard(&["work"]));
        assert!(
            out.contains("Task 1 was interrupted and is now queued"),
            "{out}"
        );
        assert!(out.contains("VERIFIED"), "{out}");
        assert!(!running("/bin/sleep 971"));
        let show = text(&s.conyard(&["show", "1"]));
        assert!(
            show.contains("interrupted") && show.contains("review"),
            "{show}"
        );
        assert!(!s.dir.path().join("home/work/1/1").exists());
        // What the agent had written before the kill is kept.
        let kept = fs::read_to_string(s.dir.path().join("home/runs/1/1/changes.patch")).unwrap();
        assert!(kept.contains("half done"), "{kept}");
    }

    #[test]
    fn ctrl_c_puts_the_task_back_and_cancel_ends_it() {
        let s = Setup::new("orphan_972");
        s.enable();
        assert!(s.conyard(&["add", "../task.toml"]).status.success());
        let mut child = start_work(&s);
        signal(&child, "-INT");
        child.wait().unwrap();
        assert!(!running("/bin/sleep 972"));
        let list = text(&s.conyard(&["list"]));
        assert!(list.contains("queued"), "{list}");

        fs::remove_dir_all(s.dir.path().join("home/runs/1/1")).unwrap();
        let mut child = own_home::conyard(s.dir.path())
            .env("CONYARD_HOME", s.dir.path().join("home"))
            .arg("work")
            .current_dir(s.dir.path().join("project"))
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        wait_for("the agent's child", || running("/bin/sleep 972"));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(s.conyard(&["cancel", "1"]).status.success());
        child.wait().unwrap();
        assert!(!running("/bin/sleep 972"));
        let list = text(&s.conyard(&["list"]));
        assert!(list.contains("cancelled"), "{list}");
    }

    /// Stands in for GitHub's command line tool. Keeps its pull request in a file.
    const FAKE_GH: &str = r#"#!/bin/bash
here=$(dirname "$0")
case "$1 $2" in
"api user") echo me ;;
"issue view")
    case "$*" in
      *"closedByPullRequestsReferences"*)
        cat "$here/ask.json" 2>/dev/null ||
          printf '{"state":"OPEN","url":"https://example.test/issues/7","closedByPullRequestsReferences":[]}\n' ;;
      *) cat "$here/issue.json" ;;
    esac ;;
"pr list") cat "$here/pr" 2>/dev/null || echo '[]' ;;
"pr create")
    [ -e "$here/offline" ] && { echo "no network" >&2; exit 1; }
    printf '%s\n' "$@" > "$here/created"
    head=$(git --git-dir="$here/../origin.git" rev-parse "refs/heads/$4")
    printf '[{"state":"OPEN","headRefOid":"%s","url":"https://example.test/pull/1"}]\n' "$head" > "$here/pr"
    echo https://example.test/pull/1 ;;
"pr view")
    case "$*" in
      *"--json state,reviewDecision,latestReviews"*)
        printf '{"state":"%s","reviewDecision":null,"latestReviews":[]}' "$(cat "$here/state")" ;;
      *) cat "$here/state" ;;
    esac ;;
*) echo "unexpected: $*" >&2; exit 9 ;;
esac
"#;

    #[test]
    fn an_issue_becomes_a_pull_request() {
        let s = Setup::new("fix");
        s.enable();
        s.write("bin/gh", FAKE_GH);
        let gh = s.dir.path().join("bin/gh");
        fs::set_permissions(gh, fs::Permissions::from_mode(0o755)).unwrap();
        let issue = |author: &str| {
            let body = format!("For people.\n\n```toml\n{BUG}```\n");
            let json = format!(
                "{{\"author\":{{\"login\":\"{author}\"}},\"state\":\"OPEN\",\"body\":{body:?},\"labels\":[{{\"name\":\"P0\"}}]}}"
            );
            s.write("bin/issue.json", &json);
        };
        s.git(&["init", "-q", "--bare", "../origin.git"]);
        s.git(&["remote", "add", "origin", "../origin.git"]);
        s.git(&["config", "user.name", "t"]);
        s.git(&["config", "user.email", "t@localhost"]);
        let path = format!(
            "{}:{}",
            s.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let conyard = |args: &[&str]| {
            let out = own_home::conyard(s.dir.path())
                .env("CONYARD_HOME", s.dir.path().join("home"))
                .args(args)
                .current_dir(s.dir.path().join("project"))
                .env("PATH", &path)
                .output()
                .unwrap();
            (out.status.success(), text(&out))
        };

        issue("stranger");
        let (ok, out) = conyard(&["add", "--issue", "7"]);
        assert!(!ok && out.contains("someone else"), "{out}");
        issue("me");
        let (ok, out) = conyard(&["add", "--issue", "7"]);
        assert!(ok && out.contains("task 1, with priority P0"), "{out}");

        // GitHub cannot be reached at first, so the result waits.
        s.write("bin/offline", "");
        let (ok, out) = conyard(&["work", "--publish"]);
        assert!(ok && out.contains("has no pull request"), "{out}");
        fs::remove_file(s.dir.path().join("bin/offline")).unwrap();
        let (ok, out) = conyard(&["publish", "1"]);
        assert!(ok && out.contains("https://example.test/pull/1"), "{out}");
        let created = fs::read_to_string(s.dir.path().join("bin/created")).unwrap();
        for part in ["conyard/1-add-adds", "main", "Closes #7.", "2 tests passed"] {
            assert!(created.contains(part), "{part} is missing in\n{created}");
        }
        // The branch holds the change, and the user's own files and branch do not.
        s.git(&["fetch", "-q", "origin"]);
        let show = own_home::git(&s.dir.path().join("project"))
            .args(["show", "origin/conyard/1-add-adds:calc.py"])
            .output()
            .unwrap();
        assert!(text(&show).contains("a + b"));
        let mine = fs::read_to_string(s.dir.path().join("project/calc.py")).unwrap();
        assert!(mine.contains("a - b"));

        // A second time gives the same answer and opens nothing new.
        fs::remove_file(s.dir.path().join("bin/created")).unwrap();
        assert!(conyard(&["publish", "1"]).1.contains("/pull/1"));
        assert!(!s.dir.path().join("bin/created").exists());

        s.write("bin/state", "MERGED\n");
        let (ok, out) = conyard(&["sync"]);
        assert!(ok && out.contains("Task 1 is now merged"), "{out}");
    }

    /// A published result whose check failed on GitHub, worked on again by `behaviour` after the
    /// main branch moved on. Gives the base and the patch of before, and the queue afterwards.
    fn repaired(behaviour: &str) -> (Setup, String, String, Queue) {
        let s = Setup::new("fix");
        s.enable();
        let (code, first) = s.run();
        assert_eq!(code, Some(0), "{first}");
        let home = s.dir.path().join("home");
        let mut q = Queue::open(&home).unwrap();
        let (base, patch) = (q.base(1).unwrap(), q.patch(1).unwrap().unwrap());
        q.reserve(1, "conyard/1-add", "c1").unwrap();
        q.record_pull_request(1, "https://github.com/o/r/pull/1")
            .unwrap();
        let proof = Proof {
            check: "ci/test".into(),
            link: None,
            failing: vec!["test_new".into()],
            output: "FAILED".into(),
        };
        assert_eq!(q.start_repair(1, "c1", &proof, 2), Ok(Repair::Started(1)));
        drop(q);
        s.write("project/other.txt", "newer\n");
        s.commit();
        let settings = fs::read_to_string(home.join("settings.toml")).unwrap();
        s.write(
            "home/settings.toml",
            &settings.replace("fake/fix", &format!("fake/{behaviour}")),
        );
        let out = text(&s.conyard(&["work", "--only", "fake"]));
        let q = Queue::open(&home).unwrap();
        assert_eq!(q.task(1).unwrap().state, State::Review, "{out}");
        assert_eq!(q.attempts(1).unwrap().len(), 2, "{out}");
        (s, base, patch, q)
    }

    #[test]
    fn a_repair_goes_on_from_the_earlier_change() {
        let (_s, base, before, q) = repaired("go_on");
        assert_eq!(q.task(1).unwrap().reason, None);
        assert_eq!(
            q.base(1).unwrap(),
            base,
            "it starts where the first one did"
        );
        let after = q.patch(1).unwrap().unwrap();
        assert_ne!(after, before);
        let whole = fs::read_to_string(after).unwrap();
        for part in ["+    return a + b", "+def double(a):", "tests/test_new.py"] {
            assert!(whole.contains(part), "{part} is missing in {whole}");
        }
    }

    #[test]
    fn a_repair_that_changes_nothing_is_no_result() {
        let (_s, _, before, q) = repaired("go_on_idle");
        let why = q.task(1).unwrap().reason.unwrap();
        assert!(why.contains("the repair changed nothing"), "{why}");
        assert_eq!(q.patch(1).unwrap().unwrap(), before);
    }

    #[test]
    fn a_repair_cannot_take_out_a_test_of_the_earlier_change() {
        let (_s, _, before, q) = repaired("go_on_less");
        let why = q.task(1).unwrap().reason.unwrap();
        assert!(
            why.contains("test_new") && why.contains("disappeared"),
            "{why}"
        );
        assert_eq!(q.patch(1).unwrap().unwrap(), before);
    }

    #[test]
    fn a_closed_issue_is_asked_about_before_the_agent_starts_and_only_once() {
        let s = Setup::new("fix");
        s.enable();
        s.write("bin/gh", FAKE_GH);
        let bin = s.dir.path().join("bin");
        fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
        let body = format!("```toml\n{BUG}```\n");
        let issue = |number: u8| {
            let text = body.replace("add adds", &format!("add adds {number}"));
            format!(r#"{{"author":{{"login":"me"}},"state":"OPEN","body":{text:?},"labels":[]}}"#)
        };
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let conyard = |args: &[&str]| {
            text(
                &own_home::conyard(s.dir.path())
                    .env("CONYARD_HOME", s.dir.path().join("home"))
                    .args(args)
                    .current_dir(s.dir.path().join("project"))
                    .env("PATH", &path)
                    .output()
                    .unwrap(),
            )
        };
        let events = |id: i64| -> Vec<String> {
            let queue =
                conyard_engine::queue::Queue::open_read_only(&s.dir.path().join("home")).unwrap();
            let events = queue.events(id).unwrap();
            events.into_iter().map(|e| e.1).collect()
        };

        s.write("bin/issue.json", &issue(7));
        conyard(&["add", "--issue", "7"]);
        s.write(
            "bin/ask.json",
            r#"{"state":"CLOSED","url":"https://example.test/issues/7"}"#,
        );
        conyard(&["work"]);
        let shown = conyard(&["show", "1"]);
        assert!(shown.contains("Is this work still needed?"), "{shown}");
        assert_eq!(events(1), ["added", "running", "needs_you"]);
        assert!(!s.dir.path().join("home/runs/1/1/events.jsonl").exists());

        // Started again by a person: that is the answer, so nobody is asked a second time.
        conyard(&["retry", "1"]);
        conyard(&["work"]);
        assert_eq!(events(1).last().unwrap(), "review");
        conyard(&["reject", "1"]);

        // Without an answer the work goes on, and the history says it once.
        s.write("bin/ask.json", "broken");
        s.write("bin/issue.json", &issue(8));
        conyard(&["add", "--issue", "8"]);
        conyard(&["work"]);
        let kinds = events(2);
        assert_eq!(kinds.last().unwrap(), "review", "{kinds:?}");
        assert_eq!(kinds.iter().filter(|k| *k == "not_asked").count(), 1);
    }

    #[test]
    fn a_local_model_that_is_off_is_skipped_unless_named() {
        let s = Setup::new("fix");
        s.enable();
        let file = s.dir.path().join("home/settings.toml");
        let working = fs::read_to_string(&file).unwrap();
        let off =
            "[[workers]]\nname='off'\ncli='opencode'\nmodel='no-such-provider/m'\nlocal=true\n";
        fs::write(&file, format!("{off}{working}")).unwrap();
        s.write(
            "home/opencode.json",
            r#"{"providers":{"no-such-provider":{"settings":{"baseURL":"http://127.0.0.1:9"}}}}"#,
        );
        let conyard = |args: &[&str]| {
            own_home::conyard(s.dir.path())
                .env("CONYARD_HOME", s.dir.path().join("home"))
                .args(args)
                .current_dir(s.dir.path().join("project"))
                .output()
                .unwrap()
        };
        let named = conyard(&["run", "../task.toml", "--worker", "off"]);
        // Not proven yet: the task waits for its worker.
        assert_eq!(named.status.code(), Some(1));
        assert!(text(&named).contains("off does not answer"));
        let out = text(&conyard(&["run", "../task.toml"]));
        assert!(out.contains("VERIFIED") && out.contains("fake ·"), "{out}");
    }

    const REVIEW_GH: &str = r#"#!/bin/bash
here=$(dirname "$0")
case "$*" in
"api user"*) echo me ;;
"pr list --label ai-review"*) echo "[{\"number\":7,\"headRefOid\":\"$(cat "$here/head")\"}]" ;;
"pr view 7 --json reviews"*) python3 - "$here" <<'PY'
import json, os, sys
here = sys.argv[1]
read = lambda name: open(os.path.join(here, name)).read()
done = os.path.exists(os.path.join(here, "posted"))
print(json.dumps({"reviews": [{"author": {"login": read("author")}, "body": read("posted")}] if done else []}))
PY
;;
"pr view 7 --json number"*) echo "{\"number\":7,\"title\":\"t\",\"state\":\"OPEN\",\"baseRefName\":\"main\",\"url\":\"https://example.test/pull/7\",\"headRefOid\":\"$(cat "$here/head")\"}" ;;
"pr view 7 --json headRefOid"*) cat "$here/newest" ;;
"pr review 7 --comment --body"*) [ -e "$here/offline" ] && { echo "no network" >&2; exit 1; }; printf '%s' "$6" > "$here/posted" ;;
*) echo "unexpected: $*" >&2; exit 9 ;;
esac
"#;

    /// A model server that first asks to slow down and then answers. Gives its address and
    /// everything it was asked.
    fn model_server(answer: &str) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        let replies = [
            (
                "429 Slow",
                "{\"error\":{\"message\":\"slow down\"}}".to_string(),
            ),
            ("200 OK", answer.to_string()),
        ];
        let (send, asked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut input = BufReader::new(stream.try_clone().unwrap());
                let mut size = 0;
                loop {
                    let mut line = String::new();
                    input.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                        size = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut request = vec![0; size];
                input.read_exact(&mut request).unwrap();
                send.send(String::from_utf8(request).unwrap()).unwrap();
                let size = body.len();
                let head = format!("HTTP/1.1 {status}\r\nRetry-After: 1\r\nContent-Length: {size}");
                stream
                    .write_all(format!("{head}\r\n\r\n{body}").as_bytes())
                    .unwrap();
            }
        });
        (address, asked)
    }

    #[test]
    fn a_pull_request_is_read_by_a_model_without_an_agent_program() {
        let (s, path) = with_pull_request();
        let said = r#"{\"summary\": \"Fixes add.\", \"findings\": [{\"file\": \"calc.py\", \"line\": 2, \"problem\": \"made up\", \"example\": \"add(1, 2)\"}]}"#;
        let (address, asked) = model_server(&format!(
            "{{\"choices\":[{{\"message\":{{\"content\":\"{said}\"}}}}],\
             \"usage\":{{\"prompt_tokens\":9,\"completion_tokens\":4}}}}"
        ));
        // The program of the worker does not exist, so using one would fail.
        s.write(
            "home/settings.toml",
            &format!(
                "[[providers]]\nname='made-up'\naddress='{address}'\n[[workers]]\nname='reader'\n\
                 cli='opencode'\nprogram='/nowhere'\nmodel='made-up/team/m'\ndirect=true\n"
            ),
        );
        let out = own_home::conyard(s.dir.path())
            .env("CONYARD_HOME", s.dir.path().join("home"))
            .args(["review", "7", "--worker", "reader"])
            .current_dir(s.dir.path().join("project"))
            .env("PATH", &path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out));
        assert!(text(&out).contains("asks to wait 1 s"), "{}", text(&out));
        let posted = fs::read_to_string(s.dir.path().join("bin/posted")).unwrap();
        assert!(posted.contains("calc.py, line 2") && posted.contains("does not approve"));
        let request = asked.iter().last().unwrap();
        assert!(
            request.contains("\"team/m\"") && request.contains("a + b"),
            "{request}"
        );
    }

    #[test]
    fn our_own_agent_opens_other_files_for_a_review_and_changes_nothing() {
        let (s, path) = with_pull_request();
        let (base, server) = scripted_model(vec![
            call("search", r#"{"text":"add("}"#),
            call("write", r#"{"path":"other.py","text":"x = 1"}"#),
            call("read", r#"{"path":"tests/test_calc.py"}"#),
            // All looks are used: the refused call counts too.
            call("read", r#"{"path":"calc.py"}"#),
            r#"{"content":"{\"summary\": \"Fixes add.\", \"findings\": []}"}"#.into(),
        ]);
        s.write(
            "home/settings.toml",
            &format!(
                "[reviews]\nlooks=3\n[[providers]]\nname='made-up'\naddress='{base}'\n\
                 [[workers]]\nname='reader'\ncli='opencode'\nprogram='/nowhere'\n\
                 model='made-up/m'\nown_agent=true\n"
            ),
        );
        let out = own_home::conyard(s.dir.path())
            .env("CONYARD_HOME", s.dir.path().join("home"))
            .args(["review", "7", "--worker", "reader"])
            .current_dir(s.dir.path().join("project"))
            .env("PATH", &path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out));
        let posted = fs::read_to_string(s.dir.path().join("bin/posted")).unwrap();
        assert!(posted.contains("Fixes add."), "{posted}");
        let asked = server.join().unwrap();
        for (n, part) in [
            (0, "return a + b"),
            (1, "tests/test_calc.py:"),
            (2, "Refused: there is no tool `write`"),
            (3, "class "),
            (4, "Refused: you have used all your looks"),
        ] {
            assert!(asked[n].contains(part), "{n}: {}", asked[n]);
        }
        for tool in ["edit", "write", "check"] {
            let offered = format!(r#""name":"{tool}""#);
            assert!(!asked[0].contains(&offered), "{tool}: {}", asked[0]);
        }
    }

    /// A project with pull request 7, and a stand-in for `gh`. Gives the PATH to use.
    fn with_pull_request() -> (Setup, String) {
        let s = Setup::new("review");
        s.write("bin/gh", REVIEW_GH);
        s.write("bin/author", "me");
        let gh = s.dir.path().join("bin/gh");
        fs::set_permissions(gh, fs::Permissions::from_mode(0o755)).unwrap();
        s.git(&["init", "-q", "--bare", "../origin.git"]);
        s.git(&["remote", "add", "origin", "../origin.git"]);
        s.git(&["push", "-q", "origin", "main"]);
        s.write("project/calc.py", "def add(a, b):\n    return a + b\n");
        s.commit();
        s.git(&["push", "-q", "origin", "HEAD:refs/pull/7/head"]);
        let head = own_home::git(&s.dir.path().join("project"))
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        s.write("bin/head", text(&head).trim());
        s.git(&["reset", "-q", "--hard", "HEAD~1"]);
        let path = format!(
            "{}:{}",
            s.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        (s, path)
    }

    /// The queue knows this pull request, as if Conyard had made it from a task.
    fn task_with(s: &Setup, url: &str) -> Queue {
        let mut queue = Queue::open(&s.dir.path().join("home")).unwrap();
        let new = New {
            project: Path::new("/p"),
            source: "test",
            source_key: "1",
            contract: &Contract::parse(BUG).unwrap(),
            worker: None,
            priority: 0,
        };
        let (id, _) = queue.add(&new).unwrap();
        let owner = Owner {
            pid: 1,
            started: "x".into(),
        };
        let claim = queue.claim(None, &owner, |_| Ok(("w".into(), "sha".into())));
        let claim = claim.unwrap().unwrap();
        queue.step(&claim, State::Checking).unwrap();
        let end = Ending {
            state: State::Review,
            reason: None,
            session: None,
            patch: None,
            tokens_in: 1,
            tokens_out: 1,
        };
        queue.finish(&claim, &end).unwrap();
        queue.reserve(id, "branch", "commit").unwrap();
        queue.record_pull_request(id, url).unwrap();
        queue
    }

    #[test]
    fn a_posted_review_is_in_the_queue_without_a_sync() {
        let (s, path) = with_pull_request();
        let queue = task_with(&s, "https://example.test/pull/7");
        let answer = || queue.summaries().unwrap()[0].code_review;
        let review = |args: &[&str]| {
            let out = own_home::conyard(s.dir.path())
                .env("CONYARD_HOME", s.dir.path().join("home"))
                .arg("review")
                .args(args)
                .current_dir(s.dir.path().join("project"))
                .env("PATH", &path)
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", text(&out));
        };
        let kept = || queue.reviews(queue.summaries().unwrap()[0].id).unwrap();
        // A trial posts nothing, so the pull request still waits.
        review(&["7", "--dry-run"]);
        assert_eq!(answer(), Some(CodeReview::Waiting));
        assert_eq!(kept(), []);
        // A newer commit came in while the reading was prepared: nothing is read or posted.
        let posted = s.dir.path().join("bin/posted");
        s.write("bin/newest", "newer");
        review(&[]);
        assert!(!posted.exists());
        // GitHub does not say whether it is still the newest: the next sync finds out.
        fs::remove_file(s.dir.path().join("bin/newest")).unwrap();
        review(&[]);
        assert!(posted.exists());
        assert_eq!(answer(), Some(CodeReview::Waiting));
        // It is read once more, because that review now belongs to someone else.
        s.write("bin/author", "stranger");
        let head = fs::read_to_string(s.dir.path().join("bin/head")).unwrap();
        s.write("bin/newest", &head);
        review(&[]);
        assert_eq!(answer(), Some(CodeReview::Read(Some(1))));
        // The queue keeps what each of the two did and found.
        let all = kept();
        assert_eq!(all.len(), 2);
        for review in &all {
            let did: Vec<&Did> = review.steps.iter().map(|s| &s.did).collect();
            let part = Did::Part { n: 1, of: 1 };
            assert_eq!(did, [&Did::Started, &part, &Did::Read, &Did::Posted]);
            assert_eq!(review.commit, head);
            let found = review.findings.as_ref().unwrap();
            assert!(found.read_all);
            assert_eq!((found.all.len(), &*found.all[0].file), (1, "calc.py"));
        }
    }

    #[test]
    fn a_review_that_cannot_be_posted_keeps_its_findings_and_the_reason() {
        let (s, path) = with_pull_request();
        let queue = task_with(&s, "https://example.test/pull/7");
        s.write("bin/offline", "");
        let out = own_home::conyard(s.dir.path())
            .env("CONYARD_HOME", s.dir.path().join("home"))
            .arg("review")
            .current_dir(s.dir.path().join("project"))
            .env("PATH", &path)
            .output()
            .unwrap();
        assert!(text(&out).contains("has no review"), "{}", text(&out));
        let kept = queue.reviews(queue.summaries().unwrap()[0].id).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].findings.as_ref().unwrap().all.len(), 1);
        let Did::Stopped { why } = &kept[0].steps.last().unwrap().did else {
            panic!("{kept:?}");
        };
        assert!(why.contains("no network"), "{why}");
    }

    #[test]
    fn a_labelled_pull_request_is_reviewed_once_and_never_approved() {
        let (s, path) = with_pull_request();
        let review = || {
            let out = own_home::conyard(s.dir.path())
                .env("CONYARD_HOME", s.dir.path().join("home"))
                .arg("review")
                .current_dir(s.dir.path().join("project"))
                .env("PATH", &path)
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", text(&out));
            text(&out)
        };
        let out = review();
        assert!(out.contains("1 findings, 1 dropped"), "{out}");
        let posted = fs::read_to_string(s.dir.path().join("bin/posted")).unwrap();
        assert!(posted.contains("calc.py, line 2") && posted.contains("does not approve"));
        assert!(
            !posted.contains("@everyone") && !posted.contains("missing.py"),
            "{posted}"
        );
        // The same commit is not read twice, unless the review is from someone else.
        assert!(!review().contains("is reading"));
        s.write("bin/author", "stranger");
        assert!(review().contains("is reading"));
    }
}
