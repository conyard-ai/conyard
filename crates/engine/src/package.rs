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

/// The task package: `strategy.md` first, then `map.md` if it fits, then fitting
/// files from `knowledge/` and `playbooks/`.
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
    parts.extend(fitting_files(folder, contract));
    Ok(parts)
}

/// Joins parts into one text of at most `max_bytes` bytes, each under a heading with its name.
/// Text is cut only between paragraphs. A final line reports how many parts were cut or left
/// out, unless that line does not fit.
pub fn join(parts: &[Part], max_bytes: usize) -> String {
    let mut reserve = 0;
    loop {
        let (mut text, cut) = build(parts, max_bytes.saturating_sub(reserve));
        if cut == 0 {
            return text;
        }
        let line = note(cut);
        if text.len() + line.len() <= max_bytes {
            text.push_str(&line);
            return text;
        }
        // Leave room for the note and try again; its digit count may grow with `cut`.
        if line.len() == reserve || line.len() > max_bytes {
            return text;
        }
        reserve = line.len();
    }
}

fn note(cut: usize) -> String {
    format!(
        "[{} {} cut or left out]\n",
        cut,
        if cut == 1 { "part" } else { "parts" }
    )
}

/// Appends whole headings and paragraphs while they fit in `budget`.
/// Returns the text and the number of parts cut or left out.
fn build(parts: &[Part], budget: usize) -> (String, usize) {
    let mut out = String::new();
    let mut cut = 0;
    for part in parts {
        let heading = format!("## {}\n\n", part.name);
        let paras = paragraphs(&part.text);
        let mut size = heading.len();
        let mut added = 0;
        for para in &paras {
            let next = size + para.len() + 2;
            if out.len() + next > budget {
                break;
            }
            size = next;
            added += 1;
        }
        // A heading without any paragraph is no use, so leave the whole part out.
        if added == 0 {
            cut += 1;
            continue;
        }
        out.push_str(&heading);
        for para in &paras[..added] {
            out.push_str(para);
            out.push_str("\n\n");
        }
        if added < paras.len() {
            cut += 1;
        }
    }
    (out, cut)
}

/// Splits text into paragraphs at blank lines, keeping lines of one paragraph together.
fn paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else {
            if !current.is_empty() {
                current.push('\n');
            }
            current.push_str(line);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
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

/// A path or folder counts only when surrounded by non-word characters, so `src` does not match `source`.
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

/// Fitting files from `knowledge/` and `playbooks/`: those naming a full path of the
/// task first, then those naming a folder, by name when equal.
fn fitting_files(folder: &Path, contract: &Contract) -> Vec<Part> {
    let paths: Vec<&str> = contract
        .paths
        .iter()
        .map(String::as_str)
        .filter(|p| !p.contains(['*', '?', '[', ']']))
        .collect();
    let folders = folders(contract);
    let (mut exact, mut loose) = (Vec::new(), Vec::new());
    for dir in ["knowledge", "playbooks"] {
        collect_notes(
            &folder.join(dir),
            dir,
            &paths,
            &folders,
            &mut exact,
            &mut loose,
        );
    }
    exact.sort_by(|a, b| a.name.cmp(&b.name));
    loose.sort_by(|a, b| a.name.cmp(&b.name));
    exact.extend(loose);
    exact
}

/// Walks one folder and its subfolders, skipping hidden entries and links.
fn collect_notes(
    dir: &Path,
    prefix: &str,
    paths: &[&str],
    folders: &[String],
    exact: &mut Vec<Part>,
    loose: &mut Vec<Part>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        // `file_type` describes the entry itself, so links to files and folders are skipped.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_notes(
                &entry.path(),
                &format!("{prefix}/{name}"),
                paths,
                folders,
                exact,
                loose,
            );
        } else if kind.is_file() {
            let Some(text) = read_text(dir, &name) else {
                continue;
            };
            let part = Part {
                name: format!("{prefix}/{name}"),
                text,
            };
            if paths.iter().any(|p| names_folder(&part.text, p)) {
                exact.push(part);
            } else if folders.iter().any(|f| names_folder(&part.text, f)) {
                loose.push(part);
            }
        }
    }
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

    #[test]
    fn notes_come_after_the_map_full_path_first_then_folder_then_name() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(".conyard");
        fs::create_dir_all(folder.join("knowledge/sub")).unwrap();
        fs::create_dir_all(folder.join("knowledge/.hidden")).unwrap();
        fs::create_dir_all(folder.join("playbooks")).unwrap();
        fs::create_dir_all(folder.join("local")).unwrap();
        fs::write(folder.join("strategy.md"), "rules").unwrap();
        fs::write(folder.join("map.md"), "layout").unwrap();

        fs::write(
            folder.join("knowledge/sub/b-path.md"),
            "See `crates/engine/src/package.rs`.",
        )
        .unwrap();
        fs::write(
            folder.join("playbooks/z-path.md"),
            "Fix `crates/engine/src/package.rs`.",
        )
        .unwrap();
        fs::write(folder.join("knowledge/a-folder.md"), "The docs folder.").unwrap();
        fs::write(folder.join("playbooks/a-folder.md"), "Work inside engine.").unwrap();
        fs::write(folder.join("knowledge/other.md"), "Only about networking.").unwrap();
        fs::write(
            folder.join("knowledge/.secret.md"),
            "crates/engine/src/package.rs",
        )
        .unwrap();
        fs::write(
            folder.join("knowledge/.hidden/secret.md"),
            "crates/engine/src/package.rs",
        )
        .unwrap();
        fs::write(folder.join("knowledge/bad.md"), [0xff, 0xfe]).unwrap();
        fs::write(
            folder.join("local/notes.md"),
            "crates/engine/src/package.rs",
        )
        .unwrap();

        let c = Contract::parse(
            "goal = \"g\"\ndone_when = \"d\"\npaths = [\"crates/engine/src/package.rs\", \"docs/*\"]\nkind = \"code\"\n",
        )
        .unwrap();
        assert_eq!(
            choose(&folder, &c).unwrap(),
            vec![
                Part {
                    name: "strategy.md".into(),
                    text: "rules".into()
                },
                Part {
                    name: "map.md".into(),
                    text: "layout".into()
                },
                Part {
                    name: "knowledge/sub/b-path.md".into(),
                    text: "See `crates/engine/src/package.rs`.".into()
                },
                Part {
                    name: "playbooks/z-path.md".into(),
                    text: "Fix `crates/engine/src/package.rs`.".into()
                },
                Part {
                    name: "knowledge/a-folder.md".into(),
                    text: "The docs folder.".into()
                },
                Part {
                    name: "playbooks/a-folder.md".into(),
                    text: "Work inside engine.".into()
                },
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_to_folders_and_files_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(".conyard");
        fs::create_dir_all(folder.join("knowledge")).unwrap();
        fs::create_dir_all(folder.join("playbooks")).unwrap();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(
            outside.join("fit.md"),
            "See `crates/engine/src/package.rs`.",
        )
        .unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("knowledge/linked")).unwrap();
        std::os::unix::fs::symlink(outside.join("fit.md"), folder.join("playbooks/linked.md"))
            .unwrap();
        let c = Contract::parse(
            "goal = \"g\"\ndone_when = \"d\"\npaths = [\"crates/engine/src/package.rs\"]\nkind = \"code\"\n",
        )
        .unwrap();
        assert!(choose(&folder, &c).unwrap().is_empty());
    }

    #[test]
    fn join_never_exceeds_limit() {
        let parts: Vec<Part> = (0..8)
            .map(|i| Part {
                name: match i % 4 {
                    0 => "a.md".into(),
                    1 => format!("knowledge/日本語-note-{i}.md"),
                    2 => format!("playbooks/very-long-name-for-part-{i}.md"),
                    _ => format!("map.md: café §{i}"),
                },
                text: match i % 3 {
                    0 => "First paragraph.\nSecond with é and 日本語.\n\nThird paragraph.\n".into(),
                    1 => format!("{}\n\n{}", "x".repeat(120), "y".repeat(200)),
                    _ => "One long paragraph without a blank line.\n".repeat(5),
                },
            })
            .collect();
        for count in 1..=parts.len() {
            for max in 0..=900 {
                let text = join(&parts[..count], max);
                assert!(
                    text.len() <= max,
                    "{count} parts, limit {max}, got {} bytes",
                    text.len()
                );
            }
        }
    }

    #[test]
    fn join_keeps_everything_when_it_fits() {
        let parts = vec![
            Part {
                name: "strategy.md".into(),
                text: "Always check.\n\nKeep it small.\n".into(),
            },
            Part {
                name: "map.md".into(),
                text: "Code lives in `src/`.\n".into(),
            },
        ];
        assert_eq!(
            join(&parts, 1000),
            "## strategy.md\n\nAlways check.\n\nKeep it small.\n\n\
             ## map.md\n\nCode lives in `src/`.\n\n"
        );
    }

    #[test]
    fn join_cuts_only_between_paragraphs_and_counts() {
        let parts = vec![
            Part {
                name: "a.md".into(),
                text: "one\n\n".repeat(20),
            },
            Part {
                name: "b.md".into(),
                text: "two\n\n".repeat(20),
            },
        ];
        let line = "[2 parts cut or left out]\n";
        let text = join(&parts, 100);
        assert!(text.len() <= 100);
        assert!(text.ends_with(line));
        for block in text.strip_suffix(line).unwrap().split("\n\n") {
            assert!(
                block.is_empty() || block == "## a.md" || block == "one",
                "unexpected block: {block:?}"
            );
        }
        assert_eq!(join(&parts, 0), "");
        assert_eq!(join(&parts, 10_000).matches("one").count(), 20);
    }
}
