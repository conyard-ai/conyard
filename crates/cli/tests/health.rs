//! `conyard health` in a throwaway home, where no program runs.

use std::{path::Path, process::Command};

fn run(args: &[&str], home: &Path) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_conyard"))
        .args(args)
        .env("CONYARD_HOME", home)
        .env("HOME", home)
        .output()
        .unwrap();
    assert!(
        out.status.success() || out.status.code() == Some(1),
        "{out:?}"
    );
    (
        out.status.code().unwrap(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

fn rank(line: &str) -> Option<u8> {
    if line.starts_with("PROBLEM ") {
        Some(0)
    } else if line.starts_with("unknown ") {
        Some(1)
    } else if line.starts_with("ok ") {
        Some(2)
    } else {
        None
    }
}

#[test]
fn a_throwaway_home_reports_the_problem_and_its_next_step() {
    let home = tempfile::tempdir().unwrap();
    let (code, text) = run(&["health"], home.path());
    assert_eq!(code, 1, "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("PROBLEM "), "{text}");
    assert!(!lines.iter().any(|l| l.starts_with("ok ")), "{text}");
    let web = lines
        .iter()
        .position(|l| *l == "PROBLEM The board (web) is not running")
        .expect("the board (web) problem is missing");
    assert_eq!(lines[web + 1], "  Run: conyard web", "{text}");
    // Problems first, then what could not be checked; next steps under their own line.
    let mut last = 0;
    for line in &lines {
        if let Some(r) = rank(line) {
            assert!(r >= last, "out of order: {text}");
            last = r;
        }
    }
}

#[test]
fn health_all_keeps_fine_points_at_the_end() {
    let home = tempfile::tempdir().unwrap();
    let (code, text) = run(&["health", "--all"], home.path());
    assert_eq!(code, 1, "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("PROBLEM "), "{text}");
    assert!(lines.iter().any(|l| l.starts_with("ok ")), "{text}");
    let mut last = 0;
    for line in &lines {
        if let Some(r) = rank(line) {
            assert!(r >= last, "out of order: {text}");
            last = r;
        }
    }
}
