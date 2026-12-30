//! The tool `read`: a part of one file, with line numbers (docs/HARNESS.md, section 3).

use std::{fs, io::ErrorKind, path::Path};

const MAX_LINES: usize = 200;
const MAX_CHARS: usize = 16_000;
const MAX_LINE: usize = 500;

/// Reads up to `lines` lines from line `from` (counted from 1) of `path` below `root`.
pub fn read(root: &Path, path: &str, from: usize, lines: usize) -> Result<String, String> {
    let place = super::place::inside(root, path)?;
    let about = fs::metadata(&place).map_err(|e| match e.kind() {
        ErrorKind::NotFound => {
            format!("{path} does not exist; check the path and name a file that exists")
        }
        _ => format!("{path} cannot be opened; name a readable file"),
    })?;
    if about.is_dir() {
        return Err(format!("{path} is a folder; name a file inside it"));
    }
    let bytes = fs::read(&place)
        .map_err(|_| format!("{path} cannot be read; name a readable text file"))?;
    let binary = format!("{path} is a binary file; read a text file instead");
    if bytes.contains(&0) {
        return Err(binary);
    }
    let text = String::from_utf8(bytes).map_err(|_| binary)?;
    let all: Vec<&str> = text.lines().collect();
    let total = all.len();
    let start = from.max(1);
    if total == 0 || start > total {
        return Err(format!(
            "{path} has {total} lines; start at a line from 1 to {total}"
        ));
    }
    let last_wanted = total.min(start + lines.clamp(1, MAX_LINES) - 1);
    let mut entries = Vec::new();
    let mut entry_chars = 0;
    for number in start..=last_wanted {
        let entry = format_entry(number, all[number - 1]);
        let entry_len = entry.chars().count();
        let header_len = header(path, start, number, total).chars().count();
        let answer_len = header_len + entries.len() + 1 + entry_chars + entry_len;
        if answer_len > MAX_CHARS {
            if entries.is_empty() {
                return Err(format!(
                    "{path} cannot be shown in one part; use a shorter path"
                ));
            }
            break;
        }
        entries.push(entry);
        entry_chars += entry_len;
    }
    let end = start + entries.len() - 1;
    let mut answer = header(path, start, end, total);
    for entry in entries {
        answer.push('\n');
        answer.push_str(&entry);
    }
    Ok(answer)
}

fn header(path: &str, first: usize, last: usize, total: usize) -> String {
    format!("{path}: lines {first}-{last} of {total}")
}

fn format_entry(number: usize, raw: &str) -> String {
    let len = raw.chars().count();
    if len > MAX_LINE {
        let cut: String = raw.chars().take(MAX_LINE).collect();
        format!("{number}\t{cut} … (cut after {MAX_LINE} of {len} characters)")
    } else {
        format!("{number}\t{raw}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn project() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn shows_numbered_lines_from_a_line_and_handles_no_last_newline() {
        let dir = project();
        let root = dir.path();
        fs::write(root.join("a.txt"), "one\ntwo\nthree\nfour").unwrap();
        let out = read(root, "a.txt", 2, 2).unwrap();
        assert_eq!(out, "a.txt: lines 2-3 of 4\n2\ttwo\n3\tthree");
        let out = read(root, "a.txt", 4, 10).unwrap();
        assert_eq!(out, "a.txt: lines 4-4 of 4\n4\tfour");
    }

    #[test]
    fn shows_at_most_two_hundred_lines() {
        let dir = project();
        let root = dir.path();
        let text: Vec<_> = (1..=250).map(|n| format!("line {n}")).collect();
        fs::write(root.join("big.txt"), text.join("\n")).unwrap();
        let out = read(root, "big.txt", 1, 500).unwrap();
        let rows: Vec<_> = out.lines().collect();
        assert_eq!(rows[0], "big.txt: lines 1-200 of 250");
        assert_eq!(rows.len(), 201);
        assert_eq!(rows[200], "200\tline 200");
    }

    #[test]
    fn stops_at_the_character_budget_with_an_honest_header() {
        let dir = project();
        let root = dir.path();
        let text: Vec<_> = (1..=100).map(|_| "x".repeat(400)).collect();
        fs::write(root.join("wide.txt"), text.join("\n")).unwrap();
        let out = read(root, "wide.txt", 1, 200).unwrap();
        assert!(out.chars().count() <= MAX_CHARS);
        let head = out.lines().next().unwrap();
        assert!(head.starts_with("wide.txt: lines 1-"));
        assert!(head.ends_with("of 100"));
        assert!(!head.contains("1-100"));
    }

    #[test]
    fn cuts_a_long_line_with_a_note() {
        let dir = project();
        let root = dir.path();
        fs::write(root.join("long.txt"), format!("{}\nshort", "x".repeat(600))).unwrap();
        let out = read(root, "long.txt", 1, 2).unwrap();
        let rows: Vec<_> = out.lines().collect();
        assert_eq!(rows[0], "long.txt: lines 1-2 of 2");
        assert!(rows[1].contains("(cut after 500 of 600 characters)"));
        assert!(!rows[1].contains(&"x".repeat(501)));
        assert_eq!(rows[2], "2\tshort");
    }

    #[test]
    fn errors_say_what_to_do() {
        let dir = project();
        let root = dir.path();
        fs::create_dir(root.join("folder")).unwrap();
        fs::write(root.join("bin"), [b'a', 0, b'b']).unwrap();
        fs::write(root.join("odd"), [0xff, 0xfe]).unwrap();
        fs::write(root.join("two.txt"), "a\nb\n").unwrap();
        fs::write(dir.path().join("secret"), "no").unwrap();
        for (path, from, want) in [
            ("folder", 1, "folder"),
            ("missing.txt", 1, "does not exist"),
            ("bin", 1, "binary"),
            ("odd", 1, "binary"),
            ("two.txt", 3, "start at a line from 1 to 2"),
            ("../secret", 1, "leaves the project"),
        ] {
            let err = read(root, path, from, 10).unwrap_err();
            assert!(err.contains(want), "{path}: {err}");
        }
    }
}
