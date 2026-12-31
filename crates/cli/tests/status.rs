//! `conyard status` sees every running board, worker and reviewer of this computer.

mod own_home;

use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn conyard(home: &Path, args: &[&str]) -> String {
    let out = own_home::conyard(home)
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
    use std::process::Command;

    #[test]
    fn a_running_worker_is_seen_and_then_gone() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let mut child = own_home::conyard(&home)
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

    /// Starts a background program and waits until it has its file.
    fn started(home: &Path, args: &[&str]) -> std::process::Child {
        let child = own_home::conyard(home)
            .args(args)
            .env("CONYARD_HOME", home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let name = format!("{}: running since ", args[0]);
        let start = Instant::now();
        while !conyard(home, &["status"]).contains(&name) {
            assert!(start.elapsed() < Duration::from_secs(30), "no {args:?}");
            thread::sleep(Duration::from_millis(200));
        }
        // The file comes before the program listens for signals.
        thread::sleep(Duration::from_secs(1));
        child
    }

    fn send(child: &std::process::Child, signals: &[&str]) {
        for signal in signals {
            let sent = Command::new("/bin/kill")
                .args([signal, child.id().to_string().as_str()])
                .status();
            assert!(sent.unwrap().success(), "{signal}");
        }
    }

    fn code(child: &mut std::process::Child) -> Option<i32> {
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status.code();
            }
            if start.elapsed() > Duration::from_secs(20) {
                let _ = child.kill();
                panic!("the program did not stop");
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn a_program_that_somebody_stopped_leaves_no_note() {
        // Paused, a worker gets both signals at once, as from a quick second Ctrl-C.
        let twice: &[&str] = &["-STOP", "-INT", "-TERM", "-CONT"];
        for (args, signals, wanted) in [
            (&["web", "--port", "0"][..], &["-TERM"][..], 0),
            (&["web", "--port", "0"], &["-HUP"], 0),
            (&["work", "--watch"], twice, 130),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home");
            let mut child = started(&home, args);
            send(&child, signals);
            assert_eq!(code(&mut child), Some(wanted), "{args:?} {signals:?}");
            conyard(&home, &["status"]);
            let left = std::fs::read_dir(home.join("services")).unwrap().count();
            assert_eq!(left, 0, "{args:?} {signals:?}");
        }
    }

    #[test]
    fn a_board_that_was_killed_hard_leaves_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let mut child = started(&home, &["web", "--port", "0"]);
        send(&child, &["-KILL"]);
        assert_eq!(code(&mut child), None);
        conyard(&home, &["status"]);
        assert_eq!(conyard_engine::services::ended(&home).len(), 1);
    }

    #[test]
    fn down_ends_a_running_worker_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let mut child = started(&home, &["work", "--watch"]);
        // This test started the worker, so it must also collect it: until then an ended
        // program still stands in the list of the system.
        let (out, ended) = thread::scope(|s| {
            let down = s.spawn(|| conyard(&home, &["down"]));
            let ended = code(&mut child);
            (down.join().unwrap(), ended)
        });
        assert!(out.contains("work: ended"), "{out}");
        assert!(ended.is_some(), "the worker did not stop");
        assert!(conyard(&home, &["status"]).contains("work: not running"));
        assert_eq!(std::fs::read_dir(home.join("services")).unwrap().count(), 0);
        let again = conyard(&home, &["down"]);
        assert!(again.contains("Nothing is running."), "{again}");
    }

    /// A program that ends by itself, here with an error, is remembered as ended.
    #[test]
    fn a_failed_program_is_remembered_as_ended() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let out = own_home::conyard(&home)
            .args(["work", "--watch", "--only", "nobody"])
            .env("CONYARD_HOME", &home)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let ended = conyard_engine::services::ended(&home);
        assert_eq!(ended.len(), 1, "{out:?} {ended:?}");
        assert_eq!(ended[0].kind, conyard_engine::services::WORK);
    }
}
