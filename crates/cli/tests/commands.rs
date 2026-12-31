//! Keeps docs/COMMANDS.md in step with `conyard --help`.

mod own_home;

use std::{collections::BTreeSet, path::Path};

fn help() -> String {
    let dir = tempfile::tempdir().unwrap();
    let out = own_home::conyard(dir.path())
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn commands_from_help(text: &str) -> BTreeSet<String> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| *l == "Commands:")
        .expect("no Commands: section in --help")
        + 1;
    lines[start..]
        .iter()
        .take_while(|l| !l.trim().is_empty())
        .filter(|l| l.starts_with("  ") && !l.starts_with("   "))
        .filter_map(|l| l.split_whitespace().next().map(str::to_owned))
        // `help` comes from clap; it is not a command in crates/cli/src/main.rs.
        .filter(|name| name != "help")
        .collect()
}

fn commands_from_docs(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("### conyard "))
        .map(|l| l.split_whitespace().next().unwrap().to_owned())
        .collect()
}

#[test]
fn every_command_has_one_heading_and_no_heading_is_stale() {
    let doc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/COMMANDS.md");
    let text = std::fs::read_to_string(&doc).unwrap();
    let from_help = commands_from_help(&help());
    let from_docs = commands_from_docs(&text);
    let missing: Vec<_> = from_help.difference(&from_docs).collect();
    let stale: Vec<_> = from_docs.difference(&from_help).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "docs/COMMANDS.md is out of step with `conyard --help`\n\
         missing headings: {missing:?}\nstale headings: {stale:?}"
    );
}

#[test]
fn the_board_refuses_a_pipe_and_names_the_list() {
    let home = tempfile::tempdir().unwrap();
    let out = own_home::conyard(home.path())
        .arg("board")
        .env("CONYARD_HOME", home.path())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("needs a terminal"), "{text}");
    assert!(text.contains("conyard list"), "{text}");
}
