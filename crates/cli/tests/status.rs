//! `conyard status` sees every running board, worker and reviewer of this computer.

use std::{
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn conyard(home: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_conyard"))
        .args(args)
        .env("CONYARD_HOME", home)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Locks cannot start inside a lock, so Conyard skips these when it checks itself.
mod needs_lock {
    use super::*;

    #[test]
    fn a_running_worker_is_seen_and_then_gone() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let mut child = Command::new(env!("CARGO_BIN_EXE_conyard"))
            .args(["work", "--watch"])
            .env("CONYARD_HOME", &home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        let status = loop {
            let out = conyard(&home, &["status"]);
            if out.contains("work: running since ") {
                break out;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "no worker:\n{out}"
            );
            thread::sleep(Duration::from_millis(200));
        };
        assert!(status.contains("web: not running"), "{status}");

        // A first Ctrl-C ends the worker cleanly, so it forgets its own file.
        assert!(
            Command::new("/bin/kill")
                .args(["-INT", &child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the worker did not stop"
            );
            thread::sleep(Duration::from_millis(100));
        }
        let out = conyard(&home, &["status"]);
        assert!(out.contains("work: not running"), "{out}");
        assert_eq!(std::fs::read_dir(home.join("services")).unwrap().count(), 0);
    }
}
