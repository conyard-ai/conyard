//! Whole runs of `conyard run` with the fake agent. No model is called.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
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
        let sample = fs::read_to_string(source.join("fixtures/opencode-fix.jsonl")).unwrap();
        // The lock lets the agent read only its own program, so the sample goes inside.
        let recorded = format!("RECORDED = r\"\"\"{sample}\"\"\"");
        s.write("agent/fake", &script.replace("RECORDED = None", &recorded));
        let fake = s.dir.path().join("agent/fake");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        // Slow CI machines need several seconds just to start the agent.
        let silence = match behaviour {
            "hang" | "orphan" => 10,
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
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(self.dir.path().join("project"))
            .status()
            .unwrap();
        assert!(ok.success());
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "x"]);
    }

    fn conyard(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_conyard"))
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
    fs::write(&file, "mine").unwrap();
    assert!(s.conyard(&["init"]).status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
}

/// macOS allows no lock inside a lock, so Conyard skips these when it checks itself.
mod needs_lock {
    use super::*;

    fn expect(behaviour: &str, code: i32, text: &str) {
        let s = Setup::new(behaviour);
        s.enable();
        let (got, output) = s.run();
        assert!(
            got == Some(code) && output.contains(text),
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
    fn cheating_is_rejected_with_the_right_reason() {
        all(&[
            ("claim", 1, "the agent changed nothing"),
            ("protected", 1, ".conyard/project.toml is protected"),
            ("outside_paths", 1, "other.py is outside the task's paths"),
            ("weaken", 1, "tests/test_calc.py is an existing test"),
            ("delete_test", 1, "tests/test_calc.py is an existing test"),
            ("no_test", 1, "a bug fix needs a new test"),
            ("empty_test", 1, "also passes on the old code"),
            ("link", 1, "links to a place outside"),
            ("git_trap", 1, "it created git data"),
            ("big", 1, "the limit is 400"),
            ("hide_test", 1, "existing tests changed"),
            ("forge", 1, "stopped before its own summary"),
        ]);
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
        let hook = "#!/bin/sh\ntouch \"$HOME/conyard-hook-ran\"\n";
        for name in [
            "post-checkout",
            "post-index-change",
            "reference-transaction",
        ] {
            s.write(&format!("project/.git/hooks/{name}"), hook);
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
        let home = std::env::var("HOME").unwrap();
        assert!(!Path::new(&home).join("conyard-hook-ran").exists());
    }
}
