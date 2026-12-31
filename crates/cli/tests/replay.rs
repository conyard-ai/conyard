//! Checks the replay report on made-up results, without running any task.

use std::{fs, path::Path, process::Command};

// f: proven on the first try, p: proven, .: not proven, x: could not start
fn row(
    label: &str,
    task: u32,
    time: u32,
    seconds: u32,
    tokens: u32,
    calls: u32,
    outcome: char,
) -> String {
    let (proven, first, broken) = match outcome {
        'f' => (true, true, false),
        'p' => (true, false, false),
        '.' => (false, false, false),
        'x' => (false, false, true),
        _ => unreachable!(),
    };
    let reason = if broken {
        "\"before any change\""
    } else {
        "null"
    };
    format!(
        r#"{{"label":"{label}","worker":"w","task":{task},"time":{time},"version":"1","proven":{proven},"first_try":{first},"reason":{reason},"seconds":{seconds},"tokens_in":{tokens},"tokens_cached":0,"tokens_out":0,"calls":{calls},"broken":{broken}}}"#
    )
}

fn write_results(dir: &Path, lines: &[String]) {
    fs::write(dir.join("results.jsonl"), format!("{}\n", lines.join("\n"))).unwrap();
}

fn report(args: &[&str]) -> String {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/replay.py");
    let out = Command::new("python3")
        .arg(script)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn fields(out: &str, label: &str) -> Vec<String> {
    out.lines()
        .find(|l| l.starts_with(&format!("{label} ")))
        .unwrap_or_else(|| panic!("no line for {label} in:\n{out}"))
        .split_whitespace()
        .skip(1)
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_task_that_ran_more_often_counts_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = Vec::new();
    for time in 1..=3 {
        lines.push(row("A", 1, time, 30, 300, 6, 'f'));
    }
    for task in 2..=5 {
        lines.push(row("A", task, 1, 10, 100, 2, 'f'));
        lines.push(row("B", task, 1, 10, 100, 2, 'f'));
    }
    lines.push(row("B", 1, 1, 30, 300, 6, 'f'));
    write_results(dir.path(), &lines);
    let folder = dir.path().to_str().unwrap();

    let out = report(&["report", "--compare", "A", "B", "--results", folder]);
    let expected = ["14.0", "140.0", "0.0", "0.0", "2.8"];
    assert_eq!(fields(&out, "A")[0..2], ["5", "7"]);
    assert_eq!(fields(&out, "A")[2..4], ["5.0", "5.0"]);
    assert_eq!(&fields(&out, "A")[4..], &expected);
    assert_eq!(fields(&out, "B")[0..2], ["5", "5"]);
    assert_eq!(fields(&out, "B")[2..4], ["5.0", "5.0"]);
    assert_eq!(&fields(&out, "B")[4..], &expected);
    assert!(
        !out.contains("Fewer than") && !out.contains("Only ") && !out.contains("Could not start"),
        "{out}"
    );

    // The plain report stays as it is and also takes --results.
    let plain = report(&["report", "--results", folder]);
    assert!(plain.contains("A/w") && plain.contains("B/w"), "{plain}");
}

#[test]
fn fewer_than_five_common_tasks_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = Vec::new();
    for task in 1..=3 {
        lines.push(row("A", task, 1, 10, 100, 2, 'f'));
        lines.push(row("B", task, 1, 20, 200, 4, '.'));
    }
    write_results(dir.path(), &lines);
    let out = report(&[
        "report",
        "--compare",
        "A",
        "B",
        "--results",
        dir.path().to_str().unwrap(),
    ]);
    assert!(
        out.contains("Fewer than five common tasks: these numbers decide nothing."),
        "{out}"
    );
    assert_eq!(fields(&out, "A")[0..4], ["3", "3", "3.0", "3.0"]);
    assert_eq!(fields(&out, "B")[0..4], ["3", "3", "0.0", "0.0"]);
    assert_eq!(fields(&out, "B")[4], "20.0");
}

#[test]
fn names_exclusive_tasks_and_ones_that_could_not_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = Vec::new();
    for task in 1..=5 {
        lines.push(row("A", task, 1, 10, 100, 2, 'f'));
        lines.push(row("B", task, 1, 10, 100, 2, 'f'));
    }
    lines.push(row("A", 9, 1, 20, 200, 3, 'p'));
    lines.push(row("B", 10, 1, 0, 0, 0, 'x'));
    write_results(dir.path(), &lines);
    let out = report(&[
        "report",
        "--compare",
        "A",
        "B",
        "--results",
        dir.path().to_str().unwrap(),
    ]);
    assert!(out.contains("Only A: 9"), "{out}");
    assert!(!out.contains("Only B:"), "{out}");
    assert!(out.contains("Could not start: B 10"), "{out}");
    assert!(!out.contains("Fewer than"), "{out}");
    assert_eq!(fields(&out, "A")[0..2], ["5", "5"]);
    assert_eq!(fields(&out, "B")[0..2], ["5", "5"]);
}

#[test]
fn a_task_with_one_run_that_could_not_start_is_not_named_as_one_that_never_did() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [
        row("A", 1, 1, 10, 100, 2, 'f'),
        row("B", 1, 1, 10, 100, 2, 'f'),
        row("B", 1, 2, 0, 0, 0, 'x'),
        row("B", 2, 1, 0, 0, 0, 'x'),
    ];
    write_results(dir.path(), &lines);
    let folder = dir.path().to_str().unwrap();
    let out = report(&["report", "--compare", "A", "B", "--results", folder]);
    assert!(out.contains("Could not start: B 2\n"), "{out}");
    assert!(
        out.contains("B: 1 runs of other tasks could not start"),
        "{out}"
    );
}
