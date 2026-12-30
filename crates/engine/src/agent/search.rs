//! The tool `search`: where a text stands in the files of the project (docs/HARNESS.md, section 3).

use std::{fs, path::Path};

use super::place::inside;

const MAX_FILE: u64 = 1024 * 1024;
const MAX_HITS: usize = 50;
const MAX_LINE: usize = 200;
const SKIP_DIRS: [&str; 3] = [".git", "target", "node_modules"];

/// Finds `text` as plain text in all text files below `root`, below `folder` in `root`,
/// or in `folder` when it names one plain text file.
/// Every hit is one line: path relative to `root`, line number, and the trimmed line cut at
/// 200 characters. At most 50 hits are returned, plus one line for the rest.
/// Errors are for the model and say what to do instead.
pub fn search(root: &Path, text: &str, folder: Option<&str>) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("search has no text; give a word or phrase to look for".into());
    }
    // Models often name the project itself this way.
    let folder = folder.filter(|f| !matches!(f.trim(), "" | "." | "./" | "/"));
    let (start, prefix, file) = match folder {
        Some(folder) => {
            let place = inside(root, folder)?;
            let about = fs::symlink_metadata(&place).map_err(|_| {
                format!("{folder} does not exist; look for the right name with search")
            })?;
            if about.is_dir() {
                let mut prefix = rel(root, &place);
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                (place, prefix, false)
            } else {
                if !about.is_file() {
                    return Err(format!("{folder} is no ordinary file, so it is not opened"));
                }
                if about.len() > MAX_FILE {
                    return Err(format!(
                        "{folder} is too large to search; give a smaller file"
                    ));
                }
                if read_text(&place).is_none() {
                    return Err(format!("{folder} is no text file; use another file"));
                }
                let name = rel(root, &place);
                (place, name, true)
            }
        }
        None => (root.to_path_buf(), String::new(), false),
    };
    let mut names = Vec::new();
    // Only for a folder that was asked for: the project itself may have any name.
    let skipped = !file
        && !prefix.is_empty()
        && start
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| SKIP_DIRS.contains(&n));
    if !skipped {
        if file {
            names.push(prefix);
        } else {
            walk(&start, &prefix, &mut names);
        }
    }
    names.sort();

    let lower = text.to_lowercase();
    let mut out = Vec::new();
    let (mut rest, mut rest_files, mut other_case) = (0, 0, 0);
    for name in &names {
        // The names come from the walk, which follows no link, so they need no second look.
        let Some(body) = read_text(&root.join(name)) else {
            continue;
        };
        let mut has_rest = false;
        for (at, line) in body.lines().enumerate() {
            if line.contains(text) {
                if out.len() < MAX_HITS {
                    out.push(format!("{name}:{}: {}", at + 1, around(line.trim(), text)));
                } else {
                    rest += 1;
                    has_rest = true;
                }
            } else if out.is_empty() && rest == 0 && line.to_lowercase().contains(&lower) {
                other_case += 1;
            }
        }
        rest_files += usize::from(has_rest);
    }
    if out.is_empty() {
        return Ok(if other_case > 0 {
            format!("no hits for {text:?}; it stands {other_case} times in another case")
        } else {
            format!("no hits for {text:?}; it stands in no other case either")
        });
    }
    if rest > 0 {
        out.push(format!("... and {rest} more hits in {rest_files} files"));
    }
    Ok(out.join("\n"))
}

/// The path of `place` under `root`, as the model names it in a hit.
fn rel(root: &Path, place: &Path) -> String {
    place
        .strip_prefix(root)
        .unwrap_or(place)
        .display()
        .to_string()
}

/// At most `MAX_LINE` characters of a line, with the found text in them.
fn around(line: &str, text: &str) -> String {
    let before = line
        .find(text.trim())
        .map_or(0, |at| line[..at].chars().count());
    // A hit near the front needs nothing left out. Otherwise a little of what is before it.
    let from = if before + text.chars().count() <= MAX_LINE {
        0
    } else {
        before - before.min(40)
    };
    line.chars().skip(from).take(MAX_LINE).collect()
}

/// Collects relative paths of plain files, skipping links and excluded folders.
fn walk(dir: &Path, prefix: &str, names: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        // A line break in a name would look like another hit.
        let name = entry.file_name().to_str().map(str::to_owned);
        let Some(name) = name.filter(|n| !n.chars().any(char::is_control)) else {
            continue;
        };
        if kind.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) {
                walk(&entry.path(), &format!("{prefix}{name}/"), names);
            }
        } else if kind.is_file() {
            names.push(format!("{prefix}{name}"));
        }
    }
}

/// Text of a file up to 1 MiB; links, larger files, invalid UTF-8 and NUL bytes are out.
fn read_text(path: &Path) -> Option<String> {
    let about = fs::symlink_metadata(path).ok()?;
    if !about.is_file() || about.len() > MAX_FILE {
        return None;
    }
    let text = String::from_utf8(fs::read(path).ok()?).ok()?;
    (!text.contains('\0')).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn hits_come_in_path_order_with_line_numbers_and_trimmed_lines() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("a.rs"), "no\n  needle in a  \nneedle\n").unwrap();
        fs::write(root.join("b/a.rs"), "\tneedle in b\n").unwrap();
        assert_eq!(
            search(&root, "needle", None).unwrap(),
            "a.rs:2: needle in a\na.rs:3: needle\nb/a.rs:1: needle in b"
        );
    }

    #[test]
    fn text_is_plain_and_lines_are_cut_at_200_characters() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let long = "n".repeat(210);
        fs::write(root.join("x.txt"), format!("a.b\naxb\n  {long}  \n")).unwrap();
        assert_eq!(search(&root, "a.b", None).unwrap(), "x.txt:1: a.b");
        assert_eq!(
            search(&root, &long, None).unwrap(),
            format!("x.txt:3: {}", "n".repeat(200))
        );
    }

    #[test]
    fn links_large_binary_and_excluded_folders_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        for folder in ["src", ".git", "target", "node_modules", "src/.git"] {
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(root.join(folder).join("f.txt"), "needle\n").unwrap();
        }
        fs::write(
            root.join("big.txt"),
            format!("needle{}", "x".repeat(MAX_FILE as usize)),
        )
        .unwrap();
        fs::write(root.join("bin.dat"), b"needle\0\xff\n").unwrap();
        fs::write(dir.path().join("secret"), "needle\n").unwrap();
        symlink(dir.path().join("secret"), root.join("link.txt")).unwrap();
        symlink("src", root.join("harmless")).unwrap();
        assert_eq!(
            search(&root, "needle", None).unwrap(),
            "src/f.txt:1: needle"
        );
        assert_eq!(
            search(&root, "needle", Some("src")).unwrap(),
            "src/f.txt:1: needle"
        );
        assert!(search(&root, "needle", Some("../secret")).is_err());
        assert!(search(&root, "needle", Some("link.txt")).is_err());
    }

    #[test]
    fn one_file_finds_hits_only_in_that_file_in_the_usual_form() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("a.txt"), "needle\n").unwrap();
        fs::write(
            root.join("src/a.txt"),
            "  needle in src  \nother\nNeedle\nNeedle\n",
        )
        .unwrap();
        fs::write(root.join("many.txt"), "needle\n".repeat(62)).unwrap();
        assert_eq!(
            search(&root, "needle", Some("src/a.txt")).unwrap(),
            "src/a.txt:1: needle in src"
        );
        assert_eq!(
            search(&root, "needle", Some("a.txt")).unwrap(),
            "a.txt:1: needle"
        );
        assert_eq!(
            search(&root, "absent", Some("a.txt")).unwrap(),
            "no hits for \"absent\"; it stands in no other case either"
        );
        assert_eq!(
            search(&root, "nEedle", Some("src/a.txt")).unwrap(),
            "no hits for \"nEedle\"; it stands 3 times in another case"
        );
        let got = search(&root, "needle", Some("many.txt")).unwrap();
        let lines: Vec<_> = got.lines().collect();
        assert_eq!(lines.len(), 51, "{got}");
        assert_eq!(lines[0], "many.txt:1: needle");
        assert_eq!(lines[49], "many.txt:50: needle");
        assert_eq!(lines[50], "... and 12 more hits in 1 files");
    }

    #[test]
    fn a_file_that_is_no_text_or_too_large_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("bin.dat"), b"needle\0\xff\n").unwrap();
        fs::write(
            root.join("big.txt"),
            format!("needle{}", "x".repeat(MAX_FILE as usize)),
        )
        .unwrap();
        let why = search(&root, "needle", Some("bin.dat")).unwrap_err();
        assert!(
            why.contains("no text") && why.contains("another file"),
            "{why}"
        );
        let why = search(&root, "needle", Some("big.txt")).unwrap_err();
        assert!(why.contains("too large"), "{why}");
    }

    #[test]
    fn a_file_link_or_a_path_outside_the_project_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(dir.path().join("secret"), "needle\n").unwrap();
        symlink(dir.path().join("secret"), root.join("link.txt")).unwrap();
        let why = search(&root, "needle", Some("link.txt")).unwrap_err();
        assert!(why.contains("link"), "{why}");
        let why = search(&root, "needle", Some("../secret")).unwrap_err();
        assert!(why.contains("leaves the project"), "{why}");
    }

    #[test]
    fn at_most_fifty_hits_then_the_count_of_the_rest_and_their_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "needle\n".repeat(62)).unwrap();
        fs::write(root.join("b.txt"), "needle\nneedle\n").unwrap();
        let got = search(&root, "needle", None).unwrap();
        let lines: Vec<_> = got.lines().collect();
        assert_eq!(lines.len(), 51);
        assert_eq!(lines[0], "a.txt:1: needle");
        assert_eq!(lines[49], "a.txt:50: needle");
        assert_eq!(lines[50], "... and 14 more hits in 2 files");
    }

    #[test]
    fn no_hits_says_how_often_it_stands_in_another_case() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "Needle\nsome NEEDLE here\n").unwrap();
        let got = search(&root, "needle", None).unwrap();
        assert!(got.contains("no hits"), "{got}");
        assert!(got.contains("2 times in another case"), "{got}");
        let why = search(&root, "   ", None).unwrap_err();
        assert!(why.contains("no text") && why.contains("give"), "{why}");
    }

    #[test]
    fn the_project_itself_can_be_named_and_odd_names_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "word\n").unwrap();
        std::fs::write(dir.path().join("b\nfake.rs:1: x"), "word\n").unwrap();
        for folder in [None, Some(""), Some("."), Some("./"), Some("/")] {
            let found = search(dir.path(), "word", folder).unwrap();
            assert_eq!(found, "a.txt:1: word", "{folder:?}");
        }
        assert!(search(dir.path(), "word", Some("..")).is_err());
    }

    #[test]
    fn a_project_may_have_the_name_of_a_skipped_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("target");
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::write(root.join("a.txt"), "word").unwrap();
        std::fs::write(root.join("target/b.txt"), "word").unwrap();
        assert_eq!(search(&root, "word", None).unwrap(), "a.txt:1: word");
        assert!(
            search(&root, "word", Some("target"))
                .unwrap()
                .contains("no hits")
        );
    }

    #[test]
    fn a_hit_far_behind_in_a_line_is_shown() {
        let line = format!("{}needle{}", "ä".repeat(900), "b".repeat(900));
        let shown = around(&line, "needle");
        assert!(shown.contains("needle") && shown.chars().count() == MAX_LINE);
        assert!(around("needle at the front", "needle").starts_with("needle"));
    }
}
