//! Picks the parts of `.conyard/` that one task needs (#51).

use crate::intake::Contract;
use std::{fs, path::Path};

/// One readable part of the project folder, named as it is inside `.conyard/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub text: String,
}

/// A larger map is split into sections that name a folder of the task.
const MAX_MAP: usize = 2000;

/// The task package: `strategy.md` first, then `map.md` if it fits.
/// A larger `map.md` contributes only the sections naming a folder of the task.
/// A missing folder gives an empty list.
pub fn choose(folder: &Path, contract: &Contract) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    if let Some(part) = read(folder, "strategy.md") {
        parts.push(part);
    }
    if let Some(text) = read_text(folder, "map.md") {
        if text.len() <= MAX_MAP {
            parts.push(Part {
                name: "map.md".into(),
                text,
            });
        } else {
            let folders = folders(contract);
            for (title, section) in sections(&text) {
                if folders.iter().any(|f| names_folder(section, f)) {
                    parts.push(Part {
                        name: format!("map.md: {title}"),
                        text: section.to_string(),
                    });
                }
            }
        }
    }
    Ok(parts)
}

/// Folder names in the task's paths, skipping globs and file names.
fn folders(contract: &Contract) -> Vec<String> {
    let mut out = Vec::new();
    for path in &contract.paths {
        let segments: Vec<&str> = path.split('/').collect();
        let last = segments.len() - 1;
        for (i, s) in segments.iter().enumerate() {
            if s.is_empty() || s.contains(['*', '?', '[', ']']) {
                continue;
            }
            if i == last && s.contains('.') {
                continue;
            }
            if !out.iter().any(|seen| seen == s) {
                out.push((*s).to_string());
            }
        }
    }
    out
}

/// A section is a Markdown heading and everything up to the next heading.
fn sections(text: &str) -> Vec<(&str, &str)> {
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if let Some(title) = heading(line.trim_end_matches(['\r', '\n'])) {
            starts.push((offset, title));
        }
        offset += line.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(i, &(start, title))| {
            let end = starts.get(i + 1).map_or(text.len(), |&(next, _)| next);
            (title, &text[start..end])
        })
        .collect()
}

/// The title of an ATX Markdown heading, if the line is one.
fn heading(line: &str) -> Option<&str> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    (!title.is_empty()).then_some(title)
}

/// A folder counts only when surrounded by non-word characters, so `src` does not match `source`.
fn names_folder(text: &str, folder: &str) -> bool {
    !folder.is_empty()
        && text.match_indices(folder).any(|(start, _)| {
            let before = text[..start].chars().next_back();
            let after = text[start + folder.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Reads one plain file. Links, non-text and empty files are skipped.
fn read(folder: &Path, name: &str) -> Option<Part> {
    Some(Part {
        name: name.to_string(),
        text: read_text(folder, name)?,
    })
}

fn read_text(folder: &Path, name: &str) -> Option<String> {
    let path = folder.join(name);
    // `symlink_metadata` describes the link itself, so a link is never followed.
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    if text.trim().is_empty() || text.contains('\0') {
        return None;
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contract() -> Contract {
        Contract::parse("goal = \"g\"\ndone_when = \"d\"\npaths = [\"src/*\"]\nkind = \"code\"\n")
            .unwrap()
    }

    #[test]
    fn missing_folder_gives_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            choose(&dir.path().join(".conyard"), &contract()).unwrap(),
            vec![]
        );
    }

    #[test]
    fn strategy_comes_before_small_map() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(".conyard");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("strategy.md"), "rules").unwrap();
        fs::write(folder.join("map.md"), "layout").unwrap();
        assert_eq!(
            choose(&folder, &contract()).unwrap(),
            vec![
                Part {
                    name: "strategy.md".into(),
                    text: "rules".into()
                },
                Part {
                    name: "map.md".into(),
                    text: "layout".into()
                },
            ]
        );
    }

    #[test]
    fn map_at_limit_is_kept_larger_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(".conyard");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("map.md"), "x".repeat(MAX_MAP)).unwrap();
        assert_eq!(choose(&folder, &contract()).unwrap().len(), 1);
        fs::write(folder.join("map.md"), "x".repeat(MAX_MAP + 1)).unwrap();
        assert!(choose(&folder, &contract()).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn links_bad_text_and_empty_files_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(".conyard");
        fs::create_dir(&folder).unwrap();
        let outside = dir.path().join("secret.md");
        fs::write(&outside, "secret").unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("strategy.md")).unwrap();
        fs::write(folder.join("map.md"), [0xff, 0xfe]).unwrap();
        assert!(choose(&folder, &contract()).unwrap().is_empty());

        fs::remove_file(folder.join("strategy.md")).unwrap();
        fs::write(folder.join("strategy.md"), "real rules").unwrap();
        fs::write(folder.join("map.md"), "").unwrap();
        assert_eq!(
            choose(&folder, &contract()).unwrap(),
            vec![Part {
                name: "strategy.md".into(),
                text: "real rules".into()
            }]
        );
    }

    #[test]
    fn large_map_keeps_only_sections_naming_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(".conyard");
        fs::create_dir(&folder).unwrap();
        let map = format!(
            "# Overview\n{}\n\n## src layout\nCode lives in `src/`.\n\n## docs layout\nGuides live in docs.\n\n## other\nNothing here for this task.\n",
            "x".repeat(MAX_MAP + 1)
        );
        fs::write(folder.join("map.md"), map).unwrap();
        let c = Contract::parse(
            "goal = \"g\"\ndone_when = \"d\"\npaths = [\"src/*\", \"docs/*\"]\nkind = \"code\"\n",
        )
        .unwrap();
        assert_eq!(
            choose(&folder, &c).unwrap(),
            vec![
                Part {
                    name: "map.md: src layout".into(),
                    text: "## src layout\nCode lives in `src/`.\n\n".into()
                },
                Part {
                    name: "map.md: docs layout".into(),
                    text: "## docs layout\nGuides live in docs.\n\n".into()
                },
            ]
        );
    }

    #[test]
    fn folders_are_whole_words() {
        assert!(names_folder("code lives in `src/`.", "src"));
        assert!(names_folder("The src folder", "src"));
        assert!(names_folder("src: engine", "src"));
        assert!(!names_folder("see source and src_tools", "src"));
        assert!(!names_folder("resourcing", "src"));

        let c = Contract::parse(
            "goal = \"g\"\ndone_when = \"d\"\npaths = [\"crates/engine/src/package.rs\"]\nkind = \"code\"\n",
        )
        .unwrap();
        assert_eq!(folders(&c), ["crates", "engine", "src"]);
    }
}
