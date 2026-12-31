//! Keeps docs/COMMANDS.md in step with `conyard --help`.

mod own_home;

use std::{collections::BTreeSet, path::Path};

fn help_for(args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let out = own_home::conyard(dir.path())
        .args(args)
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn help() -> String {
    help_for(&[])
}

fn commands_from_help(text: &str) -> BTreeSet<String> {
    let names = names_after(text, "Commands:");
    assert!(!names.is_empty(), "no Commands: section in --help");
    names
}

fn names_after(text: &str, heading: &str) -> BTreeSet<String> {
    text.lines()
        .skip_while(|l| *l != heading)
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .filter(|l| l.starts_with("  ") && !l.starts_with("   "))
        .filter_map(|l| l.split_whitespace().next())
        // `help` comes from clap; it is not a command in crates/cli/src/main.rs.
        .filter(|name| *name != "help")
        .map(str::to_owned)
        .collect()
}

fn option_name(word: &str) -> Option<String> {
    // The name ends before `=value`, a comma or a closing bracket.
    let name = word.strip_prefix("--")?;
    let name = name.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
    let name = name.into_iter().next()?;
    (name.starts_with(|c: char| c.is_ascii_alphabetic()) && name != "help" && name != "version")
        .then(|| format!("--{name}"))
}

fn options_from_help(text: &str) -> BTreeSet<String> {
    text.lines()
        .skip_while(|l| *l != "Options:")
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        // An option starts at most six spaces in, as in `  -p, --priority`. Deeper lines are the
        // rest of a description, which can name other options.
        .filter(|l| !l.starts_with("       "))
        .filter_map(|l| {
            l.split_whitespace()
                .take_while(|word| word.starts_with('-'))
                .find_map(option_name)
        })
        .collect()
}

fn options_from_docs(section: &str) -> BTreeSet<String> {
    let mut quoted = String::new();
    let mut code = false;
    for line in section.lines() {
        if line.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        for (i, part) in line.split('`').enumerate() {
            if code || i % 2 == 1 {
                quoted.push_str(part);
                quoted.push(' ');
            }
        }
    }
    quoted.split_whitespace().filter_map(option_name).collect()
}

fn section_for(text: &str, command: &str) -> String {
    let heading = format!("### conyard {}", command.split_whitespace().next().unwrap());
    text.lines()
        .skip_while(|l| *l != heading)
        .skip(1)
        .take_while(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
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

#[test]
fn every_long_option_is_documented_for_its_command() {
    let doc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/COMMANDS.md");
    let text = std::fs::read_to_string(&doc).unwrap();
    let mut groups = Vec::new();
    for name in commands_from_help(&help()) {
        let mut group = vec![(name.clone(), help_for(&[&name]))];
        let mut i = 0;
        while i < group.len() {
            let parent = group[i].0.clone();
            for sub in names_after(&group[i].1, "Commands:") {
                let child = format!("{parent} {sub}");
                let args: Vec<&str> = child.split_whitespace().collect();
                let out = help_for(&args);
                group.push((child, out));
            }
            i += 1;
        }
        groups.push(group);
    }
    // Only options of conyard count as wrong in a section: that is how we tell
    // them apart from options of other programs, such as git's --no-hardlinks.
    let conyard: BTreeSet<String> = groups
        .iter()
        .flatten()
        .flat_map(|(_, h)| options_from_help(h))
        .collect();
    let mut problems = Vec::new();
    for group in &groups {
        let section = section_for(&text, &group[0].0);
        let from_docs = options_from_docs(&section);
        let allowed: BTreeSet<String> = group
            .iter()
            .flat_map(|(_, h)| options_from_help(h))
            .collect();
        for (command, help) in group {
            for o in options_from_help(help).difference(&from_docs) {
                problems.push(format!("`conyard {command}` is missing `{o}`"));
            }
        }
        // A section covers a command and its subcommands, such as `key add`.
        for o in from_docs
            .difference(&allowed)
            .filter(|o| conyard.contains(*o))
        {
            problems.push(format!("`conyard {}` does not have `{o}`", group[0].0));
        }
    }
    assert!(
        problems.is_empty(),
        "docs/COMMANDS.md is out of step with conyard --help:\n{}",
        problems.join("\n")
    );
}

#[test]
fn a_missing_and_a_wrong_option_are_found() {
    let conyard = BTreeSet::from(["--keep".to_owned(), "--count".to_owned()]);
    let help = "Options:\n      --keep  Not with --other\n                --deep\n  -h, --help  Print help\n  -V, --version  Print version\n";
    let docs = "Use `--count` and `--git-flag`.\n```sh\nconyard demo --count=3 --git-flag\n```\n";
    let from_help = options_from_help(help);
    let from_docs = options_from_docs(docs);
    let missing: Vec<_> = from_help.difference(&from_docs).cloned().collect();
    let wrong: Vec<_> = from_docs
        .difference(&from_help)
        .filter(|o| conyard.contains(*o))
        .cloned()
        .collect();
    assert_eq!(missing, vec!["--keep".to_owned()]);
    assert_eq!(wrong, vec!["--count".to_owned()]);
}
