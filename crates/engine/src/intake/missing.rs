//! Finds files a task contract probably forgot, from the names in its text.
//!
//! A name is an identifier of at least four characters in `goal` or `done_when`,
//! and in none of the allowed paths: a word with `_`, capitals only, or CamelCase.
//! A capitals-only word also has to be defined in one of the read files, directly
//! after `const `, `static `, `enum `, `struct `, `type ` or `trait `, and may
//! occur in at most eight files outside the allowed paths.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    io::{Read, Write},
    path::Path,
    process::Stdio,
    thread,
};

/// Read from git, never from the working folder, with protective limits.
const MAX_FILES: usize = 5000;
const MAX_FILE_BYTES: usize = 256 * 1024;
const MAX_READ_BYTES: u64 = 32 * 1024 * 1024;

/// The text files of `main_ref` as (path, content), read from git and not from the folder.
/// At most 5000 files of at most 256 KiB each; binary files are left out.
pub fn project_files(root: &Path, main_ref: &str) -> Result<Vec<(String, String)>, String> {
    let tree = crate::workspace::git(root, &["ls-tree", "-r", "-l", "-z", main_ref])?;
    let mut wanted: Vec<(String, String)> = Vec::new();
    for entry in tree.split('\0').filter(|e| !e.is_empty()) {
        let (head, path) = entry
            .split_once('\t')
            .ok_or_else(|| "cannot read the file list from git".to_string())?;
        let mut parts = head.split_whitespace();
        let Some(mode) = parts.next() else { continue };
        if !mode.starts_with("100") || parts.next() != Some("blob") {
            continue;
        }
        let Some(oid) = parts.next() else { continue };
        let fits = parts
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .is_some_and(|n| n <= MAX_FILE_BYTES);
        if fits {
            wanted.push((oid.to_owned(), path.to_owned()));
        }
        if wanted.len() == MAX_FILES {
            break;
        }
    }
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let input = wanted
        .iter()
        .map(|(oid, _)| oid.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let raw = cat_file_batch(root, &input)?;
    let mut files = Vec::new();
    let mut rest = raw.as_slice();
    for (oid, path) in wanted {
        let Some(end) = rest.iter().position(|&b| b == b'\n') else {
            break;
        };
        let header =
            std::str::from_utf8(&rest[..end]).map_err(|_| "cannot read git objects".to_string())?;
        let mut parts = header.split(' ');
        if parts.next() != Some(oid.as_str()) || parts.next() != Some("blob") {
            return Err("cannot read git objects".into());
        }
        let size: usize = parts
            .next()
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| "cannot read git objects".to_string())?;
        rest = &rest[end + 1..];
        if rest.len() < size + 1 {
            break;
        }
        let content = &rest[..size];
        rest = &rest[size + 1..];
        if content.contains(&0) {
            continue;
        }
        if let Ok(text) = std::str::from_utf8(content) {
            files.push((path, text.to_owned()));
        }
    }
    Ok(files)
}

/// `git cat-file --batch` with the same hardened settings as `workspace::git`.
fn cat_file_batch(root: &Path, input: &str) -> Result<Vec<u8>, String> {
    let args = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.attributesFile=/dev/null",
        "-c",
        "core.excludesFile=/dev/null",
        "-c",
        "core.autocrlf=false",
        "-c",
        "core.quotePath=false",
        "cat-file",
        "--batch",
    ];
    let null = OsStr::new("/dev/null");
    let env = [
        ("GIT_CONFIG_GLOBAL", null),
        ("GIT_CONFIG_SYSTEM", null),
        ("GIT_TERMINAL_PROMPT", OsStr::new("0")),
    ];
    let mut child = crate::process::command("git", &args, root, &env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start git: {e}"))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_owned();
    let writer = thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let mut raw = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("stdout is piped")
        .take(MAX_READ_BYTES)
        .read_to_end(&mut raw)
        .map_err(|e| format!("cannot read git: {e}"))?;
    if (read as u64) == MAX_READ_BYTES {
        let _ = child.kill();
    }
    let _ = writer.join();
    let done = child
        .wait()
        .map_err(|e| format!("cannot wait for git: {e}"))?;
    if !done.success() && (read as u64) < MAX_READ_BYTES {
        return Err("git cat-file failed".into());
    }
    Ok(raw)
}

/// Returns at most five files (path, first matching name) not covered by `paths`.
pub fn find<P, I, F, T>(goal: &str, done_when: &str, paths: &[P], files: I) -> Vec<(String, String)>
where
    P: AsRef<str>,
    I: IntoIterator<Item = (F, T)>,
    F: AsRef<str>,
    T: AsRef<str>,
{
    let paths: Vec<String> = paths.iter().map(|p| p.as_ref().to_owned()).collect();
    let mut names: Vec<String> = Vec::new();
    for text in [goal, done_when] {
        for word in words(text) {
            let known = names.iter().any(|n| n == word);
            let in_path = paths.iter().any(|p| p.contains(word));
            if !known && !in_path {
                names.push(word.to_owned());
            }
        }
    }
    let allowed = match crate::project::globs(&paths) {
        Ok(set) => set,
        Err(_) => return Vec::new(),
    };
    let mut defined: HashSet<String> = HashSet::new();
    let mut found: HashMap<String, usize> = HashMap::new();
    let mut rows: Vec<(String, Vec<usize>)> = Vec::new();
    for (path, text) in files {
        let text = text.as_ref();
        defined.extend(defined_capitals(text).into_iter().map(str::to_owned));
        let path = path.as_ref();
        // Only files outside the contract count, also for how common a name is.
        if allowed.is_match(path) {
            continue;
        }
        let hits: Vec<usize> = names
            .iter()
            .enumerate()
            .filter(|(_, name)| contains_word(text, name))
            .map(|(i, _)| i)
            .collect();
        for &i in &hits {
            *found.entry(names[i].clone()).or_default() += 1;
        }
        if !hits.is_empty() {
            rows.push((path.to_owned(), hits));
        }
    }
    rows.retain_mut(|(_, hits)| {
        hits.retain(|i| {
            let name = &names[*i];
            let defined_name = !is_capitals(name) || defined.contains(name);
            let limit = if is_capitals(name) { 8 } else { 10 };
            defined_name && found[name] <= limit
        });
        !hits.is_empty()
    });
    rows.sort_by(|(pa, ha), (pb, hb)| {
        in_tests(pb)
            .cmp(&in_tests(pa))
            .then(hb.len().cmp(&ha.len()))
            .then(pa.cmp(pb))
    });
    rows.into_iter()
        .take(5)
        .map(|(path, hits)| (path, names[hits[0]].clone()))
        .collect()
}

/// Existing test files that the task's `paths` does not name, so they stay protected.
/// In the order of the alphabet, and empty when a pattern is broken.
pub fn still_protected(paths: &[String], tests: &[String], files: &[String]) -> Vec<String> {
    let named = match crate::project::globs(paths) {
        Ok(set) => set,
        Err(_) => return Vec::new(),
    };
    let allowed = match crate::project::globs(tests) {
        Ok(set) => set,
        Err(_) => return Vec::new(),
    };
    let mut found: Vec<String> = files
        .iter()
        .filter(|f| allowed.is_match(f) && !named.is_match(f))
        .cloned()
        .collect();
    found.sort();
    found
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| is_name(w))
}

fn is_name(w: &str) -> bool {
    if w.len() < 4 || !w.bytes().any(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    if w.contains('_') {
        return true;
    }
    let b = w.as_bytes();
    let up = b.iter().filter(|c| c.is_ascii_uppercase()).count();
    let low = b.iter().filter(|c| c.is_ascii_lowercase()).count();
    if low == 0 {
        return is_capitals(w);
    }
    up > 0
        && (b
            .windows(2)
            .any(|p| p[0].is_ascii_lowercase() && p[1].is_ascii_uppercase())
            || b.windows(3).any(|p| {
                p[0].is_ascii_uppercase() && p[1].is_ascii_uppercase() && p[2].is_ascii_lowercase()
            }))
}

fn is_capitals(w: &str) -> bool {
    w.len() >= 4 && w.bytes().all(|b| b.is_ascii_uppercase())
}

/// Capitals-only words defined after a value or type keyword in file text.
fn defined_capitals(text: &str) -> Vec<&str> {
    const KEYWORDS: [&str; 6] = ["const ", "static ", "enum ", "struct ", "type ", "trait "];
    let mut found = Vec::new();
    for keyword in KEYWORDS {
        for (i, _) in text.match_indices(keyword) {
            if text[..i].chars().next_back().is_some_and(is_word) {
                continue;
            }
            let word = text[i + keyword.len()..]
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .next()
                .unwrap_or("");
            if is_capitals(word) {
                found.push(word);
            }
        }
    }
    found
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn contains_word(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + name.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

fn in_tests(path: &str) -> bool {
    path.rsplit_once('/')
        .is_some_and(|(dir, _)| dir.split('/').any(|part| part == "tests"))
}

/// A capital name from the contract and the files outside `paths` that build it.
#[derive(Debug, PartialEq, Eq)]
pub struct Built {
    pub name: String,
    pub files: Vec<String>,
    pub more: usize,
}

/// Files outside `paths` that build a struct named in `goal` or `done_when`.
pub fn builders(
    goal: &str,
    done_when: &str,
    paths: &[String],
    files: &[(String, String)],
) -> Vec<Built> {
    let Ok(allowed) = crate::project::globs(paths) else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    for text in [goal, done_when] {
        for word in words(text) {
            if word.starts_with(|c: char| c.is_ascii_uppercase())
                && !names.iter().any(|n| n == word)
                && files
                    .iter()
                    .any(|(_, text)| contains_word(text, &format!("struct {word}")))
            {
                names.push(word.to_owned());
            }
        }
    }
    let mut out: Vec<Built> = names
        .iter()
        .map(|name| Built {
            name: name.clone(),
            files: Vec::new(),
            more: 0,
        })
        .collect();
    for (path, text) in files {
        if allowed.is_match(path) {
            continue;
        }
        for built in &mut out {
            if text.lines().any(|line| builds(line, &built.name)) {
                built.files.push(path.clone());
            }
        }
    }
    for built in &mut out {
        built.files.sort_by_key(|p| std::cmp::Reverse(in_tests(p)));
        built.more = built.files.len().saturating_sub(12);
        built.files.truncate(12);
    }
    out.retain(|b| !b.files.is_empty());
    out
}

/// Whether one line builds `name`, or takes it apart, which a new field breaks as well. Each
/// place where the name stands before a brace is looked at on its own.
fn builds(line: &str, name: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with("* ") {
        return false;
    }
    line.match_indices(name).any(|(at, _)| {
        let before = &line[..at];
        let mut after = &line[at + name.len()..];
        // `Name::<u8> { .. }` builds it too.
        if let Some((_, rest)) = after.strip_prefix("::<").and_then(|t| t.split_once('>')) {
            after = rest;
        }
        let after = after.trim_start_matches([' ', '\t']);
        // An odd number of quotes before a place: it stands in a text.
        let in_text = |at: usize| before[..at].matches('"').count() % 2 == 1;
        let in_comment = ["//", "/*"]
            .iter()
            .any(|sign| before.match_indices(sign).any(|(at, _)| !in_text(at)));
        let is_code = !in_comment && !in_text(before.len());
        let ends = before.trim_end();
        // Its definition, the block of an `impl`, and the type that a function returns.
        let defines = ends.ends_with("->")
            || ends
                .rsplit(|c: char| !is_word(c))
                .next()
                .is_some_and(|word| matches!(word, "struct" | "for" | "impl"))
            || (trimmed.starts_with("impl") && !before.contains('{'));
        after.starts_with('{')
            && is_code
            && !before.chars().next_back().is_some_and(is_word)
            && !defines
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(
        goal: &str,
        done: &str,
        paths: &[&str],
        files: &[(&str, &str)],
    ) -> Vec<(String, String)> {
        find(goal, done, paths, files.iter().copied())
    }

    fn want(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(p, n)| (p.to_string(), n.to_string()))
            .collect()
    }

    #[test]
    fn finds_each_kind_of_name_and_ignores_short_or_plain_words() {
        let got = checked(
            "Fix foo_bar with TaskKind and taskKind, check ABCD. Ignore a_b, XY and plain.",
            "Done when it works.",
            &["allowed/none.rs"],
            &[
                ("a.rs", "let foo_bar = 1;"),
                ("b.rs", "TaskKind"),
                ("c.rs", "taskKind"),
                ("d.rs", "const ABCD"),
                ("e.rs", "a_b XY plain"),
            ],
        );
        assert_eq!(
            got,
            want(&[
                ("a.rs", "foo_bar"),
                ("b.rs", "TaskKind"),
                ("c.rs", "taskKind"),
                ("d.rs", "ABCD"),
            ])
        );
    }

    #[test]
    fn finds_names_in_done_when_too() {
        let got = checked(
            "Do it.",
            "Check TaskKind now.",
            &["a"],
            &[("x.rs", "TaskKind")],
        );
        assert_eq!(got, want(&[("x.rs", "TaskKind")]));
    }

    #[test]
    fn drops_names_that_appear_in_an_allowed_path() {
        let got = checked(
            "Touch foo_bar and TaskKind.",
            "",
            &["src/foo_bar.rs"],
            &[
                ("src/foo_bar.rs", "foo_bar TaskKind"),
                ("docs/notes.md", "foo_bar and TaskKind"),
            ],
        );
        assert_eq!(got, want(&[("docs/notes.md", "TaskKind")]));
    }

    #[test]
    fn allowed_paths_with_star_and_starstar_cover_files() {
        let got = checked(
            "Use foo_bar.",
            "",
            &["src/*.rs", "docs/**"],
            &[
                ("src/top.rs", "foo_bar"),
                ("src/deep/leaf.rs", "foo_bar"),
                ("docs/x/y.md", "foo_bar"),
            ],
        );
        assert_eq!(got, want(&[("src/deep/leaf.rs", "foo_bar")]));
    }

    #[test]
    fn only_whole_words_in_file_text_match() {
        let got = checked(
            "Use foo_bar.",
            "",
            &["allowed"],
            &[
                ("a.rs", "my_foo_bar"),
                ("b.rs", "foo_bar2"),
                ("c.rs", "foo_bars"),
                ("d.rs", "(foo_bar)"),
            ],
        );
        assert_eq!(got, want(&[("d.rs", "foo_bar")]));
    }

    #[test]
    fn tests_folder_then_more_names_then_path_and_at_most_five() {
        let got = checked(
            "Use foo_bar TaskKind ABCD.",
            "",
            &["allowed"],
            &[
                ("tests/t.rs", "TaskKind"),
                ("src/many.rs", "foo_bar TaskKind const ABCD"),
                ("src/two.rs", "foo_bar TaskKind"),
                ("src/z.rs", "foo_bar"),
                ("src/a.rs", "foo_bar"),
                ("src/b.rs", "foo_bar"),
                ("src/c.rs", "foo_bar"),
                ("a/tests_helper/d.rs", "foo_bar"),
            ],
        );
        assert_eq!(
            got,
            want(&[
                ("tests/t.rs", "TaskKind"),
                ("src/many.rs", "foo_bar"),
                ("src/two.rs", "foo_bar"),
                ("a/tests_helper/d.rs", "foo_bar"),
                ("src/a.rs", "foo_bar"),
            ])
        );
    }

    #[test]
    fn a_name_in_more_than_ten_files_is_left_out() {
        let mut files: Vec<(String, String)> = (0..11)
            .map(|i| (format!("src/f{i}.rs"), "foo_bar".to_string()))
            .collect();
        files.push(("src/ok.rs".into(), "TaskKind".into()));
        let iter = files.iter().map(|(p, t)| (p.as_str(), t.as_str()));
        let got = find("Use foo_bar TaskKind.", "", &["allowed"], iter);
        assert_eq!(got, want(&[("src/ok.rs", "TaskKind")]));

        let ten: Vec<(String, String)> = (0..10)
            .map(|i| (format!("src/f{i}.rs"), "foo_bar".to_string()))
            .collect();
        let iter = ten.iter().map(|(p, t)| (p.as_str(), t.as_str()));
        let got = find("Use foo_bar.", "", &["allowed"], iter);
        assert_eq!(got.len(), 5);
        assert!(got.iter().all(|(_, name)| name == "foo_bar"));
    }

    #[test]
    fn files_of_the_contract_do_not_make_a_name_common() {
        let mut files: Vec<(String, String)> = (0..20)
            .map(|i| (format!("src/f{i}.rs"), "foo_bar".to_string()))
            .collect();
        files.push(("tests/forgotten.rs".into(), "foo_bar".into()));
        let iter = files.iter().map(|(p, t)| (p.as_str(), t.as_str()));
        let got = find("Use foo_bar.", "", &["src/**"], iter);
        assert_eq!(got, want(&[("tests/forgotten.rs", "foo_bar")]));
    }

    #[test]
    fn capitals_without_a_definition_give_no_hint() {
        let got = checked(
            "Check HTML and BEGIN.",
            "",
            &["allowed"],
            &[("src/a.rs", "HTML BEGIN"), ("tests/a.rs", "HTML BEGIN")],
        );
        assert!(got.is_empty());
    }

    #[test]
    fn a_defined_capital_word_gives_a_hint() {
        let got = checked(
            "Check LOOK and HTML.",
            "",
            &["allowed"],
            &[
                ("src/def.rs", "const LOOK: usize = 1;"),
                ("tests/use.rs", "LOOK and HTML"),
            ],
        );
        assert_eq!(
            got,
            want(&[("tests/use.rs", "LOOK"), ("src/def.rs", "LOOK")])
        );
    }

    #[test]
    fn all_definition_keywords_count() {
        let parts = [
            ["const FIRST", "static SECOND", "enum THIRD"],
            ["struct FOURTH", "type FIFTH", "trait SIXTH"],
        ];
        let goal = "Use FIRST SECOND THIRD FOURTH FIFTH SIXTH.";
        for group in parts {
            let files: Vec<(String, String)> = group
                .iter()
                .enumerate()
                .map(|(i, def)| (format!("src/f{i}.rs"), (*def).to_string()))
                .collect();
            let iter = files.iter().map(|(p, t)| (p.as_str(), t.as_str()));
            let got = find(goal, "", &["allowed"], iter);
            assert_eq!(got.len(), group.len());
            for def in group {
                let name = def.split_once(' ').unwrap().1;
                assert!(got.iter().any(|(_, n)| n == name));
            }
        }
    }

    #[test]
    fn a_capital_name_in_more_than_eight_files_gives_no_hint() {
        let files = |n: usize| -> Vec<(String, String)> {
            (0..n)
                .map(|i| {
                    (
                        format!("src/f{i}.rs"),
                        if i == 0 { "const LOOK" } else { "LOOK" }.to_string(),
                    )
                })
                .collect()
        };
        let nine = files(9);
        let iter = nine.iter().map(|(p, t)| (p.as_str(), t.as_str()));
        assert!(find("Use LOOK.", "", &["allowed"], iter).is_empty());

        let eight = files(8);
        let iter = eight.iter().map(|(p, t)| (p.as_str(), t.as_str()));
        assert_eq!(find("Use LOOK.", "", &["allowed"], iter).len(), 5);
    }

    fn built(goal: &str, done: &str, paths: &[&str], files: &[(&str, &str)]) -> Vec<Built> {
        let paths: Vec<String> = paths.iter().map(|s| s.to_string()).collect();
        let files: Vec<(String, String)> = files
            .iter()
            .map(|(p, t)| (p.to_string(), t.to_string()))
            .collect();
        builders(goal, done, &paths, &files)
    }

    fn want_built(name: &str, files: &[&str], more: usize) -> Built {
        Built {
            name: name.to_string(),
            files: files.iter().map(|s| s.to_string()).collect(),
            more,
        }
    }

    #[test]
    fn builders_find_only_struct_constructions() {
        let got = built(
            "Use WidgetKind and NoneName.",
            "Check GadgetKind.",
            &["allowed/"],
            &[
                ("allowed/def.rs", "pub struct WidgetKind { pub x: u8 }"),
                ("src/a.rs", "let w = WidgetKind { x: 1 };"),
                (
                    "src/b.rs",
                    "impl WidgetKind { fn new() -> Self { Self { x: 0 } } }",
                ),
                ("src/c.rs", "fn f() -> WidgetKind { unimplemented!() }"),
                ("src/d.rs", "// WidgetKind { x: 1 }"),
                ("allowed/skip.rs", "WidgetKind { x: 2 }"),
                ("src/e.rs", "GadgetKind { }"),
                ("src/f.rs", "WidgetKind{x: 1}"),
                ("src/g.rs", "fn new() -> Self { WidgetKind { x: 0 } }"),
                ("src/h.rs", "fn f() -> WidgetKind { WidgetKind { x: 1 } }"),
                ("src/i.rs", "fn f(a: impl Fn()) { WidgetKind { x: 1 }; }"),
                ("src/j.rs", "impl<T> WidgetKind { }"),
                ("src/k.rs", "let x = 1; // WidgetKind { x: 1 }"),
                ("src/n.rs", "f(\"https://a.test\", WidgetKind { x: 1 });"),
                ("src/m.rs", "let s = \"WidgetKind { x: 1 }\";"),
                ("src/l.rs", "let w = WidgetKind::<u8> { x: 1 };"),
            ],
        );
        assert_eq!(
            got,
            vec![want_built(
                "WidgetKind",
                &[
                    "src/a.rs", "src/f.rs", "src/g.rs", "src/h.rs", "src/i.rs", "src/n.rs",
                    "src/l.rs"
                ],
                0
            )]
        );
    }

    #[test]
    fn builders_keep_common_names_and_put_tests_first() {
        let mut files: Vec<(String, String)> = (0..12)
            .map(|i| (format!("src/f{i}.rs"), "WidgetKind { x: 1 }".into()))
            .collect();
        files.push(("tests/t1.rs".into(), "WidgetKind { x: 2 }".into()));
        files.push(("tests/t2.rs".into(), "WidgetKind { x: 3 }".into()));
        files.push(("src/def.rs".into(), "struct WidgetKind;".into()));
        let got = builders("Use WidgetKind.", "", &[], &files);
        assert_eq!(
            got,
            vec![want_built(
                "WidgetKind",
                &[
                    "tests/t1.rs",
                    "tests/t2.rs",
                    "src/f0.rs",
                    "src/f1.rs",
                    "src/f2.rs",
                    "src/f3.rs",
                    "src/f4.rs",
                    "src/f5.rs",
                    "src/f6.rs",
                    "src/f7.rs",
                    "src/f8.rs",
                    "src/f9.rs",
                ],
                2,
            )]
        );
    }

    #[test]
    fn builders_use_names_in_order_and_skip_impl_and_glob_paths() {
        let got = built(
            "Make AlphaKind.",
            "Then BetaKind and AlphaKind.",
            &["src/allowed/**", "src/defs.rs"],
            &[
                ("src/defs.rs", "struct AlphaKind; struct BetaKind;"),
                ("src/a.rs", "AlphaKind   { x: 1 }"),
                ("src/allowed/b.rs", "BetaKind { x: 1 }"),
                ("src/c.rs", "impl Trait for BetaKind { }"),
                ("src/d.rs", "BetaKind { x: 2 }"),
            ],
        );
        assert_eq!(
            got,
            vec![
                want_built("AlphaKind", &["src/a.rs"], 0),
                want_built("BetaKind", &["src/d.rs"], 0),
            ]
        );
    }

    #[test]
    fn still_protected_keeps_test_files_the_paths_do_not_name() {
        let files = vec![
            "crates/x/tests/d.rs".to_string(),
            "crates/x/tests/a.rs".to_string(),
            "crates/x/tests/b.rs".to_string(),
            "crates/x/tests/c.rs".to_string(),
        ];
        let tests = vec!["crates/x/tests/**".to_string()];
        let paths = vec!["crates/x/tests/a.rs".to_string()];
        assert_eq!(
            still_protected(&paths, &tests, &files),
            [
                "crates/x/tests/b.rs",
                "crates/x/tests/c.rs",
                "crates/x/tests/d.rs"
            ]
        );
    }

    #[test]
    fn still_protected_leaves_out_files_no_test_pattern_covers() {
        let files = vec!["crates/x/src/lib.rs".to_string()];
        let tests = vec!["crates/x/tests/**".to_string()];
        assert!(still_protected(&[], &tests, &files).is_empty());
        assert!(still_protected(&["[".to_string()], &tests, &files).is_empty());
    }
}
