//! Keeps docs/SETTINGS.md in step with the settings structs.

use std::{collections::BTreeSet, path::Path};

/// The structs a reader of the settings file fills in, and the one of the project file.
const SETTINGS_STRUCTS: [&str; 5] = ["Settings", "Worker", "Provider", "Reviews", "Work"];
const PROJECT_STRUCTS: [&str; 1] = ["Config"];

fn source(rel_path: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(rel_path);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {path:?}: {e}"))
        .lines()
        .map(str::to_owned)
        .collect()
}

/// A field name stands at the start of a line and before its first colon.
fn field_of(line: &str) -> Option<&str> {
    let head = line.trim();
    if head.starts_with("//") || head.starts_with('#') {
        return None;
    }
    let (name, _) = head.split_once(':')?;
    let last = name.split_whitespace().last()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
    (last.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && last.chars().all(plain))
        .then_some(last)
}

/// The field names of the named structs, read from the source text of one file.
fn fields(rel_path: &str, structs: &[&str]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut inside = false;
    for line in source(rel_path) {
        let trimmed = line.trim();
        if inside {
            if trimmed == "}" {
                inside = false;
                continue;
            }
            if let Some(field) = field_of(&line) {
                names.insert(field.to_owned());
            }
            continue;
        }
        if structs
            .iter()
            .any(|s| trimmed.starts_with(&format!("pub struct {s} ")))
        {
            inside = true;
        }
    }
    assert!(!names.is_empty(), "no field was read from {rel_path}");
    names
}

/// The names in the first column of every table of the page, in backticks.
fn named_settings(page: &str) -> BTreeSet<String> {
    page.lines()
        .filter(|l| l.starts_with('|'))
        .filter_map(|l| l.split('|').nth(1))
        .map(str::trim)
        .filter_map(|cell| cell.strip_prefix('`').and_then(|c| c.strip_suffix('`')))
        .filter(|name| {
            name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        .map(str::to_owned)
        .collect()
}

fn doc() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/SETTINGS.md");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path:?}: {e}"))
}

#[test]
fn every_setting_stands_on_the_page_as_a_backticked_name() {
    let mut known = fields("settings.rs", &SETTINGS_STRUCTS);
    known.extend(fields("project.rs", &PROJECT_STRUCTS));
    let named = named_settings(&doc());
    let missing: Vec<_> = known.difference(&named).collect();
    assert!(
        missing.is_empty(),
        "docs/SETTINGS.md does not name these settings\n  missing: {missing:?}"
    );
}

#[test]
fn the_page_names_no_setting_that_does_not_exist() {
    let mut known = fields("settings.rs", &SETTINGS_STRUCTS);
    known.extend(fields("project.rs", &PROJECT_STRUCTS));
    let named = named_settings(&doc());
    let stale: Vec<_> = named.difference(&known).collect();
    assert!(
        stale.is_empty(),
        "docs/SETTINGS.md names settings the code does not have\n  stale: {stale:?}"
    );
}
