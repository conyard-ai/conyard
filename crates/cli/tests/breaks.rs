//! `conyard break` on a proven task whose check notices one break and misses another.

use conyard_engine::{
    intake::Contract,
    queue::{Ending, New, Owner, Queue, State},
};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

mod needs_lock {
    use super::*;

    const CONFIG: &str = "checks = ['sh check.sh']\ntest_format = 'cargo'\ntimeout_s = 60\n";
    const CHECK: &str = r#"#!/bin/sh
if grep -q 'let first = a <= b;' src/lib.rs; then
  echo 'running 1 test'
  echo 'test keeps_bound ... ok'
  echo 'test result: ok. 1 passed; 0 failed; 0 ignored'
else
  echo 'running 1 test'
  echo 'test keeps_bound ... FAILED'
  echo 'test result: FAILED. 0 passed; 1 failed; 0 ignored'
  exit 1
fi
"#;
    const BASE: &str = "pub fn bounds(a: i32, b: i32) -> bool {\n    a <= b\n}\n";
    const PATCHED: &str = "pub fn bounds(a: i32, b: i32) -> bool {\n    let first = a <= b;\n    let second = b >= a;\n    a <= b\n}\n";

    struct Setup {
        dir: tempfile::TempDir,
    }

    impl Setup {
        fn new() -> Self {
            let s = Setup {
                dir: tempfile::tempdir().unwrap(),
            };
            s.write("project/.conyard/project.toml", CONFIG);
            s.write("project/check.sh", CHECK);
            s.write("project/src/lib.rs", BASE);
            fs::set_permissions(
                s.dir.path().join("project/check.sh"),
                fs::Permissions::from_mode(0o755),
            )
            .unwrap();
            let git = |args: &[&str]| s.git(args);
            git(&["init", "-q", "-b", "main"]);
            git(&["add", "-A"]);
            git(&["commit", "-q", "-m", "base"]);
            let base = s.git_out(&["rev-parse", "HEAD"]);

            s.write("project/src/lib.rs", PATCHED);
            let patch = s.dir.path().join("changes.patch");
            fs::write(&patch, s.git_out(&["diff"])).unwrap();
            git(&["checkout", "--", "src/lib.rs"]);

            let out = s.conyard(&["enable", "--yes"]);
            assert!(out.status.success(), "{:?}", out);

            let mut queue = Queue::open(&s.home()).unwrap();
            let contract =
                Contract::parse("goal='g'\ndone_when='d'\nkind='code'\npaths=['src/lib.rs']\n")
                    .unwrap();
            let id = queue
                .add(&New {
                    project: &s.dir.path().join("project"),
                    source: "test",
                    source_key: "b",
                    contract: &contract,
                    worker: None,
                    priority: 0,
                })
                .unwrap()
                .0;
            let owner = Owner {
                pid: 1,
                started: "x".into(),
            };
            let claim = queue
                .claim(Some(id), &owner, |_| Ok(("w".into(), base.clone())))
                .unwrap()
                .unwrap();
            queue.step(&claim, State::Checking).unwrap();
            queue
                .finish(
                    &claim,
                    &Ending {
                        state: State::Review,
                        reason: None,
                        session: None,
                        patch: Some(&patch.display().to_string()),
                        tokens_in: 0,
                        tokens_out: 0,
                    },
                )
                .unwrap();
            s
        }

        fn home(&self) -> std::path::PathBuf {
            self.dir.path().join("home")
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn git(&self, args: &[&str]) {
            assert!(self.git_out(args).is_empty());
        }

        fn git_out(&self, args: &[&str]) -> String {
            let out = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .current_dir(self.dir.path().join("project"))
                .output()
                .unwrap();
            assert!(out.status.success(), "{:?}", out);
            String::from_utf8_lossy(&out.stdout).into_owned()
        }

        fn conyard(&self, args: &[&str]) -> std::process::Output {
            Command::new(env!("CARGO_BIN_EXE_conyard"))
                .args(args)
                .current_dir(self.dir.path().join("project"))
                .env("CONYARD_HOME", self.home())
                .output()
                .unwrap()
        }
    }

    #[test]
    fn one_break_is_noticed_and_one_is_not() {
        let s = Setup::new();
        let out = s.conyard(&["break", "1"]);
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{text}");
        assert!(text.contains("noticed src/lib.rs:2"), "{text}");
        assert!(text.contains("-     let first = a <= b;"), "{text}");
        assert!(text.contains("+     let first = a < b;"), "{text}");
        assert!(text.contains("NOT NOTICED src/lib.rs:3"), "{text}");
        assert!(
            text.contains("2 breaks: 1 noticed, 1 not noticed, 0 not counted."),
            "{text}"
        );
        assert_eq!(
            fs::read_to_string(s.dir.path().join("project/src/lib.rs")).unwrap(),
            BASE
        );
        let work = s.home().join("work");
        if work.exists() {
            for entry in fs::read_dir(work).unwrap().flatten() {
                if entry.path().is_dir() {
                    assert_eq!(
                        fs::read_dir(entry.path()).unwrap().count(),
                        0,
                        "a working folder was left behind"
                    );
                }
            }
        }
        let queue = Queue::open_read_only(&s.home()).unwrap();
        assert_eq!(queue.task(1).unwrap().state, State::Review);
    }
}
