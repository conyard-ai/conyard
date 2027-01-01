//! Names what is wrong with the preparation of a task, before it starts.
//!
//! Pure: it reads no file and answers from the contract and the lists it gets.

use crate::intake::Contract;
use crate::project::globs;

/// At most this many files with code a task may change.
const MAX_CODE: usize = 3;

/// The word that says a path does not exist yet.
const NEW: &str = "new";

/// One plain sentence for each problem: the count of files with code, the proofs
/// that work only outside the lock, and the paths that do not exist.
/// Empty when all is well.
pub fn stops(
    contract: &Contract,
    tests: &[String],
    outside: &[String],
    files: &[String],
) -> Result<Vec<String>, String> {
    let tests = globs(tests)?;
    let text = format!("{} {}", contract.goal, contract.done_when);
    let mut problems: Vec<String> = Vec::new();
    let code = contract
        .paths
        .iter()
        .filter(|p| !tests.is_match(p) && !p.ends_with(".md"))
        .count();
    if code > MAX_CODE {
        problems.push(format!(
            "The task may change {code} files with code. Split it, at most {MAX_CODE} are wanted."
        ));
    }
    for word in outside {
        if stands(&text, word) {
            problems.push(format!(
                "The worker cannot run its proof: {word} works only outside the lock."
            ));
        }
    }
    let mut said = sentences(&contract.goal);
    said.extend(sentences(&contract.done_when));
    for p in &contract.paths {
        if plain(p) && !holds(p, files) && !named(&said, p) {
            problems.push(format!(
                "{p} does not exist. Correct it, or say that it is new."
            ));
        }
    }
    Ok(problems)
}

/// Whether the path has none of the signs that make it a pattern.
fn plain(path: &str) -> bool {
    !path.chars().any(|c| matches!(c, '*' | '?' | '[' | '{'))
}

/// Whether the path stands in `files`, or is a folder of one of them.
fn holds(path: &str, files: &[String]) -> bool {
    let path = path.trim_end_matches('/');
    let folder = format!("{path}/");
    files.iter().any(|f| f == path || f.starts_with(&folder))
}

/// Whether a sentence names the path or its file name and calls it new.
fn named(sentences: &[&str], path: &str) -> bool {
    let path = path.trim_end_matches('/');
    let name = path.rsplit('/').next().unwrap_or(path);
    sentences
        .iter()
        .any(|s| (stands(s, path) || stands(s, name)) && stands(&s.to_lowercase(), NEW))
}

/// Whether the word stands in the text as a whole word.
fn stands(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    let want: Vec<char> = word.chars().collect();
    (0..(chars.len() + 1).saturating_sub(want.len())).any(|at| {
        chars[at..at + want.len()] == want
            && (at == 0 || !edge(chars[at - 1]))
            && (at + want.len() == chars.len() || !edge(chars[at + want.len()]))
    })
}

fn edge(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A sentence ends at a `.`, `?` or `!` that a space or the end follows, so the dot
/// in a file name ends nothing.
fn sentences(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out: Vec<&str> = Vec::new();
    let mut start = 0;
    for (i, c) in bytes.iter().enumerate() {
        if matches!(c, b'.' | b'?' | b'!') && (i + 1 == bytes.len() || bytes[i + 1] == b' ') {
            out.push(&text[start..=i]);
            start = i + 1;
        }
    }
    if start < bytes.len() {
        out.push(&text[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    fn contract(paths: &[&str], goal: &str, done: &str) -> Contract {
        let paths: Vec<String> = paths.iter().map(|p| format!("{p:?}")).collect();
        Contract::parse(&format!(
            "goal={goal:?}\ndone_when={done:?}\nkind='code'\npaths=[{}]",
            paths.join(", ")
        ))
        .unwrap()
    }

    #[test]
    fn counts_only_files_with_code() {
        let tests = words(&["crates/*/tests/**"]);
        let files = words(&[
            "src/a.rs",
            "src/b.rs",
            "src/c.rs",
            "src/d.rs",
            "docs/x.md",
            "crates/engine/tests/t.rs",
        ]);
        let few = contract(
            &[
                "src/a.rs",
                "src/b.rs",
                "src/c.rs",
                "docs/x.md",
                "crates/engine/tests/t.rs",
            ],
            "g",
            "d",
        );
        assert!(stops(&few, &tests, &[], &files).unwrap().is_empty());
        let many = contract(&["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs"], "g", "d");
        assert_eq!(
            stops(&many, &tests, &[], &files).unwrap(),
            ["The task may change 4 files with code. Split it, at most 3 are wanted."]
        );
    }

    #[test]
    fn only_whole_words_outside_are_problems() {
        let files = words(&["src/a.rs"]);
        let longer = contract(&["src/a.rs"], "run needs_locks in the lock", "prove it");
        assert!(
            stops(&longer, &[], &words(&["needs_lock"]), &files)
                .unwrap()
                .is_empty()
        );
        let whole = contract(&["src/a.rs"], "run needs_lock in the lock", "prove it");
        assert_eq!(
            stops(&whole, &[], &words(&["needs_lock"]), &files).unwrap(),
            ["The worker cannot run its proof: needs_lock works only outside the lock."]
        );
    }

    #[test]
    fn the_last_word_of_the_text_counts() {
        let c = contract(&["src/a.rs"], "g", "its test stands in needs_lock");
        let told = stops(&c, &[], &words(&["needs_lock"]), &words(&["src/a.rs"]));
        assert_eq!(told.unwrap().len(), 1);
    }

    #[test]
    fn missing_paths_need_the_word_new() {
        let files = words(&["src/a.rs", "docs/x.md"]);
        let named = contract(
            &["src/a.rs", "src/late.rs"],
            "Add src/late.rs, it is a new file.",
            "it runs",
        );
        assert!(stops(&named, &[], &[], &files).unwrap().is_empty());
        let lost = contract(&["src/gone.rs"], "Add it.", "it runs");
        assert_eq!(
            stops(&lost, &[], &[], &files).unwrap(),
            ["src/gone.rs does not exist. Correct it, or say that it is new."]
        );
        let other = contract(&["src/gone.rs"], "It is new.", "Add src/gone.rs.");
        assert_eq!(stops(&other, &[], &[], &files).unwrap().len(), 1);
        // A goal without a dot at its end is still a sentence of its own.
        let apart = contract(&["src/gone.rs"], "Change src/gone.rs", "A new test.");
        assert_eq!(stops(&apart, &[], &[], &files).unwrap().len(), 1);
        let last = contract(&["src/late.rs"], "g", "src/late.rs is new");
        assert!(stops(&last, &[], &[], &files).unwrap().is_empty());
        let wide = contract(&["src/*.rs", "docs", "docs/"], "make it", "d");
        assert!(stops(&wide, &[], &[], &files).unwrap().is_empty());
    }

    #[test]
    fn problems_come_in_their_order() {
        let files = words(&["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs"]);
        let c = contract(
            &["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs", "src/e.rs"],
            "run needs_lock. Add src/e.rs.",
            "prove it",
        );
        assert_eq!(
            stops(&c, &[], &words(&["needs_lock"]), &files).unwrap(),
            [
                "The task may change 5 files with code. Split it, at most 3 are wanted.",
                "The worker cannot run its proof: needs_lock works only outside the lock.",
                "src/e.rs does not exist. Correct it, or say that it is new.",
            ]
        );
    }
}
