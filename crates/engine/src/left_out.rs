//! Warns which files still hold names the contract names but does not allow to change: a warning only.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub path: String,
    pub names: Vec<String>,
}

const LIMIT: usize = 5;

/// The files that hold a name of the contract text, with the names each of them still holds.
pub fn left_out(
    text: &str,
    files: &[(String, String)],
    allowed: &dyn Fn(&str) -> bool,
) -> Vec<LeftOut> {
    let names = named(text);
    let mut out: Vec<LeftOut> = files
        .iter()
        .filter_map(|(path, content)| {
            let held: Vec<String> = names
                .iter()
                .filter(|n| holds(content, n))
                .map(|n| n.to_string())
                .collect();
            (!held.is_empty() && !allowed(path)).then_some(LeftOut {
                path: path.clone(),
                names: held,
            })
        })
        .collect();
    // Test files first, then the file with more names, then the path in the order of the alphabet.
    out.sort_by(|a, b| {
        test(&b.path)
            .cmp(&test(&a.path))
            .then(b.names.len().cmp(&a.names.len()))
            .then(a.path.cmp(&b.path))
    });
    out.truncate(LIMIT);
    out
}

/// The names between the backticks, in the order they stand, and without any one twice.
fn named(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for chunk in text.split('`').skip(1).step_by(2) {
        if let Some(word) = identifier(chunk.trim())
            && !names.iter().any(|name| name == word)
        {
            names.push(word.to_string());
        }
    }
    names
}

/// The last part of a path or of a call, when it is one plain identifier long enough to be a name.
fn identifier(chunk: &str) -> Option<&str> {
    let tail = chunk.rsplit_once("::").map_or(chunk, |(_, last)| last);
    let word = tail.strip_suffix("()").unwrap_or(tail);
    (word.len() >= 5
        && word.chars().all(|c| c.is_alphanumeric() || c == '_')
        && (word.contains('_') || word.chars().any(|c| c.is_uppercase())))
    .then_some(word)
}

/// Whether the content holds the name as a whole word, so `run_queue` is not found in `run_queue2`.
fn holds(content: &str, name: &str) -> bool {
    let plain = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut at = 0;
    while let Some(rel) = content[at..].find(name) {
        let start = at + rel;
        let end = start + name.len();
        if !plain(content[..start].chars().next_back()) && !plain(content[end..].chars().next()) {
            return true;
        }
        at = end;
    }
    false
}

/// A test file: a path in a `tests` folder, or a file name with `test` in it.
fn test(path: &str) -> bool {
    path.split('/').any(|part| part == "tests")
        || path.rsplit('/').next().unwrap_or_default().contains("test")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_from_paths_calls_commands_and_short_words() {
        let text =
            "`queue::push_task()`, `Type::name`, `conyard-check`, `cargo test`, `queue`, `LeftOut`";
        assert_eq!(
            named(text),
            vec!["push_task".to_string(), "LeftOut".to_string()]
        );
    }

    #[test]
    fn a_name_counts_only_as_a_whole_word() {
        let files = vec![
            ("src/a.rs".to_string(), "let run_queue = 1;".to_string()),
            ("src/b.rs".to_string(), "let run_queue2 = 1;".to_string()),
        ];
        let out = left_out("`run_queue`", &files, &|_: &str| false);
        assert_eq!(
            out,
            vec![LeftOut {
                path: "src/a.rs".into(),
                names: vec!["run_queue".into()]
            }]
        );
    }

    #[test]
    fn test_files_come_first_and_at_most_five_files_are_given() {
        let mut files: Vec<(String, String)> =
            vec![("src/a.rs".into(), "run_queue push_task".into())];
        files.extend((0..6).map(|n| (format!("src/b{n}.rs"), "run_queue".into())));
        files.push(("tests/z.rs".into(), "run_queue".into()));
        let out = left_out("`run_queue` `push_task`", &files, &|_: &str| false);
        let paths: Vec<&str> = out.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "tests/z.rs",
                "src/a.rs",
                "src/b0.rs",
                "src/b1.rs",
                "src/b2.rs"
            ]
        );
    }

    #[test]
    fn an_allowed_file_is_not_listed() {
        let files = vec![("src/a.rs".to_string(), "run_queue".to_string())];
        assert!(left_out("`run_queue`", &files, &|p: &str| p == "src/a.rs").is_empty());
    }
}
