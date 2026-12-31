//! docs/TROUBLESHOOTING.md and the messages the code prints.
//!
//! One entry per `## ` heading of the page: a heading whose situation has fixed
//! wording in a source file names a part of that wording, and a heading that
//! only describes a situation gets `None`.

use std::{fs, path::Path};

/// The headings of the page in their order, each with a fixed part of the
/// message the code prints, or `None` when the heading describes a situation.
const MESSAGES: &[(&str, Option<&str>)] = &[
    (
        "The checks already fail before any change",
        Some("already fail before any change"),
    ),
    (
        "No test names could be read",
        Some("no test names could be read"),
    ),
    ("A check wrote too much", Some("wrote more than")),
    (
        "The agent reached its time limit",
        Some("the agent reached its time limit"),
    ),
    (
        "The agent stopped answering",
        Some("the agent stopped answering"),
    ),
    (
        "A file is outside the task's paths",
        Some("is outside the task's paths"),
    ),
    (
        "A file is an existing test the task does not name",
        Some("is an existing test the task does not name"),
    ),
    (
        "The change has N lines, the limit is M",
        Some("lines, the limit is"),
    ),
    (
        "No approved model can work now",
        Some("no approved model can work now"),
    ),
    (
        "A worker does not answer and the task tries again later",
        Some("does not answer. Is it running?"),
    ),
    (
        "Conyard was updated. This worker ends, start it again.",
        Some("worker ends, start it again"),
    ),
    (
        "The task database was made by a newer Conyard",
        Some("was made by a newer Conyard"),
    ),
    (
        "Another Conyard is publishing task",
        Some("Another Conyard is publishing task"),
    ),
    (
        "A queued card that says it waits",
        Some("waits for a free worker"),
    ),
    (
        "The checks wait until others on this computer are done.",
        Some("checks wait until others"),
    ),
    (
        "Files of the project changed while the checks ran",
        Some("changed while the checks ran"),
    ),
    (
        "A worker may not start: switched off, ended or over budget",
        Some("it is switched off"),
    ),
    (
        "The provider asked to slow down",
        Some("the provider asked to slow down"),
    ),
    (
        "The provider refused its key or login",
        Some("the provider refused its key or login"),
    ),
    (
        "The provider says there is no money left",
        Some("no money left"),
    ),
    (
        "Its plan is used up, it rests until the provider works again",
        Some("its plan is used up, it rests until the provider works again"),
    ),
    (
        "A path in `paths` is not a valid pattern",
        Some("cannot match a file of the project"),
    ),
    ("A task waits for issue #N", Some("waits for issue #")),
    ("No worker is working:", None),
    (
        "In the history: the computer slept for about N minutes",
        Some("computer slept for about"),
    ),
    (
        "Your checked-out commit ... is not part of this check.",
        Some("is not part of this check."),
    ),
];

/// The `## ` headings of the page, in the order of the page.
fn headings(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("## "))
        .map(str::trim)
        .collect()
}

/// The page of the project's docs folder.
fn page() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/TROUBLESHOOTING.md");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path:?}: {e}"))
}

/// The program text of every `*.rs` file below `crates/*/src`.
fn sources() -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        rust_files(&entry.unwrap().path().join("src"), &mut out);
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for path in entries.map(|entry| entry.unwrap().path()) {
        let name = path.file_stem().unwrap_or_default();
        if name == "tests" {
            continue;
        } else if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(program(&fs::read_to_string(&path).unwrap()));
        }
    }
}

/// A source file without its comments and its tests: both can keep words that the
/// program no longer prints.
fn program(text: &str) -> String {
    let end = ["tests", "needs_lock"]
        .iter()
        .filter_map(|name| text.find(&format!("#[cfg(test)]\nmod {name} {{")))
        .min()
        .unwrap_or(text.len());
    let lines = text[..end].lines();
    let code: Vec<&str> = lines
        .filter(|line| !line.trim_start().starts_with("//"))
        .map(|line| line.split_once(" // ").map_or(line, |(code, _)| code))
        .collect();
    code.join("\n")
}

/// The headings of the page are exactly the headings of the list.
#[test]
fn the_page_and_the_list_have_the_same_headings() {
    let text = page();
    let on_page = headings(&text);
    let listed: Vec<&str> = MESSAGES.iter().map(|(heading, _)| *heading).collect();
    assert_eq!(
        on_page, listed,
        "docs/TROUBLESHOOTING.md and the list of messages differ"
    );
}

/// Every fixed part of a message stands in a `*.rs` file below `crates/*/src`.
#[test]
fn every_fixed_part_stands_in_the_sources() {
    let sources = sources();
    for (heading, message) in MESSAGES {
        let Some(message) = message else { continue };
        assert!(
            sources.iter().any(|text| text.contains(message)),
            "the heading {heading:?} names {message:?}, which no file below crates/*/src prints"
        );
    }
}
