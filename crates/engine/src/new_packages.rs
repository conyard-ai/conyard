//! Reads the names of packages a change adds to Cargo.toml.

use std::collections::BTreeSet;
use toml::{Table, Value};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub registry: Vec<String>,
    pub elsewhere: Vec<String>,
}

const KINDS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

fn read(text: &str) -> Result<Table, String> {
    text.parse().map_err(|e| format!("cannot be read: {e}"))
}

/// Every dependency entry in the usual Cargo.toml tables.
fn entries(root: &Table) -> Vec<(&str, &Value)> {
    let mut tables: Vec<&Table> = KINDS
        .iter()
        .filter_map(|k| root.get(*k).and_then(Value::as_table))
        .collect();
    if let Some(target) = root.get("target").and_then(Value::as_table) {
        for t in target.values() {
            tables.extend(
                KINDS
                    .iter()
                    .filter_map(|k| t.get(*k).and_then(Value::as_table)),
            );
        }
    }
    if let Some(deps) = root.get("workspace").and_then(|w| w.get("dependencies")) {
        tables.extend(deps.as_table());
    }
    tables
        .into_iter()
        .flat_map(|t| t.iter().map(|(k, v)| (k.as_str(), v)))
        .collect()
}

/// The real package name, and whether it comes from outside the registry.
/// `workspace = true` alone names nothing here: the workspace table names it.
fn detail(key: &str, spec: &Value) -> Option<(String, bool)> {
    match spec {
        Value::String(_) => Some((key.into(), false)),
        Value::Table(t) => {
            let name = t
                .get("package")
                .and_then(Value::as_str)
                .unwrap_or(key)
                .into();
            if t.contains_key("path") || t.contains_key("git") {
                return Some((name, true));
            }
            if t.get("workspace").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            Some((name, false))
        }
        _ => None,
    }
}

/// Names present in `new` and absent from `old`, sorted and without repeats.
pub fn cargo(old: &str, new: &str) -> Result<Added, String> {
    let (old, new) = (read(old)?, read(new)?);
    let mut seen = BTreeSet::new();
    for (k, v) in entries(&old) {
        if let Some((n, _)) = detail(k, v) {
            seen.insert(n);
        }
    }
    let (mut registry, mut elsewhere) = (BTreeSet::new(), BTreeSet::new());
    for (k, v) in entries(&new) {
        if let Some((n, out)) = detail(k, v)
            && !seen.contains(&n)
        {
            if out {
                elsewhere.insert(n);
            } else {
                registry.insert(n);
            }
        }
    }
    Ok(Added {
        registry: registry.into_iter().collect(),
        elsewhere: elsewhere.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_registry_names_from_every_table_once_and_sorted() {
        let old = "[dependencies]\nz = '1'\na = '1'\n[dev-dependencies]\nd = '1'\n";
        let new = "[dependencies]\na = '2'\nz = '1'\nb = { package = 'real', version = '1' }\nc = '1'\n\
                   [dev-dependencies]\nd = '1'\ndev = '1'\n\
                   [build-dependencies]\nbuild = '1'\n\
                   [target.'cfg(unix)'.dependencies]\ntgt = '1'\n\
                   [workspace.dependencies]\nws = '1'\n";
        assert_eq!(
            cargo(old, new).unwrap().registry,
            ["build", "c", "dev", "real", "tgt", "ws"]
        );
    }

    #[test]
    fn sorts_path_git_and_skips_workspace_inheritance() {
        let new = "[dependencies]\ng = { git = 'https://example.invalid/g' }\n\
                   p = { package = 'renamed', path = '../p' }\n\
                   w = { workspace = true }\nr = '1'\n";
        let got = cargo("", new).unwrap();
        assert_eq!(got.registry, ["r"]);
        assert_eq!(got.elsewhere, ["g", "renamed"]);
    }

    #[test]
    fn a_name_in_two_tables_is_only_once() {
        let new = "[dependencies]\na = '1'\n[dev-dependencies]\na = '1'\n";
        assert_eq!(cargo("", new).unwrap().registry, ["a"]);
    }

    #[test]
    fn invalid_toml_is_an_error() {
        assert!(
            cargo("not toml", "[dependencies]")
                .unwrap_err()
                .contains("cannot be read")
        );
        assert!(
            cargo("", "[dependencies")
                .unwrap_err()
                .contains("cannot be read")
        );
    }
}
