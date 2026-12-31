//! Keeps docs/FEATURES.md in step with `conyard --help`.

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

/// Names of the `COMMANDS.md#conyard-NAME` links on a page.
fn commands_linked(page: &str) -> BTreeSet<String> {
    const MARK: &str = "COMMANDS.md#conyard-";
    page.match_indices(MARK)
        .filter_map(|(at, _)| {
            let rest = &page[at + MARK.len()..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

/// Lists every command without a link and every link without a command.
fn compare(page: &str, commands: &BTreeSet<String>) -> Result<(), String> {
    let linked = commands_linked(page);
    let missing: Vec<_> = commands.difference(&linked).collect();
    let outdated: Vec<_> = linked.difference(commands).collect();
    if missing.is_empty() && outdated.is_empty() {
        return Ok(());
    }
    Err(format!(
        "docs/FEATURES.md is out of step with `conyard --help`\n\
         missing links: {missing:?}\noutdated links: {outdated:?}"
    ))
}

#[test]
fn every_command_is_linked_from_the_features_page_and_no_link_is_stale() {
    let doc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/FEATURES.md");
    let page = std::fs::read_to_string(&doc).unwrap();
    if let Err(problem) = compare(&page, &commands_from_help(&help())) {
        panic!("{problem}");
    }
}

#[test]
fn the_comparison_names_a_missing_and_an_outdated_command() {
    let commands = BTreeSet::from(["one".to_owned(), "two".to_owned()]);
    let page = "[conyard one](COMMANDS.md#conyard-one), [conyard gone](COMMANDS.md#conyard-gone)";
    let problem = compare(page, &commands).unwrap_err();
    assert!(problem.contains("two"), "{problem}");
    assert!(problem.contains("gone"), "{problem}");
}
