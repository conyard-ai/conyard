//! Turns requests into task contracts (PLAN section 3).

pub mod missing;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskKind {
    Code,
    Tests,
    Docs,
    Research,
}

/// A deliberate mistake that new tests must catch.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Break {
    pub file: String,
    pub find: String,
    pub replace: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub done_when: String,
    /// Files it may change, as globs. An existing test must be named exactly.
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub not: Vec<String>,
    pub kind: TaskKind,
    /// A bug fix needs a new test that fails on the old code.
    #[serde(default)]
    pub bug: bool,
    #[serde(default)]
    pub hard: bool,
    #[serde(default)]
    pub can_wait: bool,
    #[serde(rename = "break")]
    pub break_with: Option<Break>,
    /// Issue numbers that must be done before this task. Empty by default, left out when saved empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<i64>,
}

impl Contract {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut c: Contract =
            toml::from_str(text).map_err(|e| format!("the task is not valid: {e}"))?;
        for (name, value) in [("goal", &c.goal), ("done_when", &c.done_when)] {
            if value.trim().is_empty() {
                return Err(format!("the task has no `{name}`, so it cannot start"));
            }
        }
        if c.kind == TaskKind::Research {
            return Err("research tasks change no files and are not supported yet".into());
        }
        if c.paths.is_empty() {
            return Err("the task has no `paths`, so nothing may be changed".into());
        }
        // Trim the spaces around each entry and drop repeats, keeping the first.
        let mut cleaned: Vec<String> = Vec::new();
        for p in &c.paths {
            let entry = p.trim();
            if !cleaned.iter().any(|seen| seen == entry) {
                cleaned.push(entry.to_owned());
            }
        }
        c.paths = cleaned;
        for p in &c.paths {
            check_path(p)?;
        }
        for &n in &c.after {
            if n < 1 {
                return Err(format!(
                    "the task has `after` number {n}, but issue numbers start at 1"
                ));
            }
        }
        // Drop repeats, keeping the first.
        let mut cleaned: Vec<i64> = Vec::new();
        for n in &c.after {
            if !cleaned.contains(n) {
                cleaned.push(*n);
            }
        }
        c.after = cleaned;
        Ok(c)
    }

    /// One short sentence suggesting splitting when the task looks too large, else None.
    pub fn size_hint(&self) -> Option<String> {
        if self.paths.len() > 3 {
            return Some("The task touches more than three files; consider splitting it.".into());
        }
        if count_sentences(&self.done_when) > 5 {
            return Some(
                "The `done_when` has more than five sentences; consider splitting it.".into(),
            );
        }
        None
    }
}

/// A sentence ends with `.`, `?` or `!` before a space or the end, so `a.rs` ends none.
fn count_sentences(text: &str) -> usize {
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            matches!(c, '.' | '?' | '!') && (i + 1 == chars.len() || chars[i + 1] == ' ')
        })
        .count()
}

/// Paths are relative to the project root, so these can never match a file of it.
fn check_path(p: &str) -> Result<(), String> {
    let reason = if p.trim().is_empty() {
        "it is empty"
    } else if p.starts_with('/') {
        "it is absolute"
    } else if p.split('/').any(|part| part == "..") {
        "it has a `..` part"
    } else if crate::project::globs(&[p.to_owned()]).is_err() {
        "it is not a valid pattern"
    } else {
        return Ok(());
    };
    Err(format!(
        "the path {p:?} in `paths` cannot match a file of the project: {reason}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_parts_are_named() {
        let parse = |s: &str| Contract::parse(s).unwrap_err();
        assert!(parse("kind='code'\npaths=['a']\ndone_when='x'").contains("`goal`"));
        assert!(parse("kind='code'\npaths=['a']\ngoal='x'\ndone_when=' '").contains("`done_when`"));
        assert!(parse("kind='code'\ngoal='x'\ndone_when='y'").contains("`paths`"));
        assert!(parse("kind='code'\ngoal='x'\nsurprise=1").contains("surprise"));
    }

    #[test]
    fn impossible_paths_are_refused_and_named() {
        let parse = |s: &str| Contract::parse(s).unwrap_err();
        for p in ["/etc/hosts", "../other/file.rs", "src/../../x", ""] {
            let err = parse(&format!(
                "kind='code'\ngoal='x'\ndone_when='y'\npaths=[{p:?}]\n"
            ));
            assert!(err.contains(p), "{p:?} is not named in {err:?}");
            assert!(err.contains("`paths`"), "path list is not named in {err:?}");
        }
        assert!(
            parse("kind='code'\ngoal='x'\ndone_when='y'\npaths=['']\n").contains("empty"),
            "the empty path needs a reason"
        );
    }

    #[test]
    fn relative_paths_with_globs_are_accepted() {
        for p in ["src/*.rs", "docs/", "src/a..b.rs"] {
            let text = format!("kind='code'\ngoal='x'\ndone_when='y'\npaths=[{p:?}]\n");
            let c = Contract::parse(&text).unwrap_or_else(|e| panic!("{p:?} was refused: {e}"));
            assert_eq!(c.paths, [p]);
        }
    }

    #[test]
    fn broken_patterns_are_refused_and_good_ones_accepted() {
        let parse = |s: &str| Contract::parse(s).unwrap_err();
        let err = parse("kind='code'\ngoal='x'\ndone_when='y'\npaths=['src/[a.rs']\n");
        assert!(
            err.contains("src/[a.rs"),
            "the entry is not named in {err:?}"
        );
        assert!(err.contains("`paths`"), "`paths` is not named in {err:?}");
        for p in ["src/*.rs", "docs/", "src/[ab].rs"] {
            let text = format!("kind='code'\ngoal='x'\ndone_when='y'\npaths=[{p:?}]\n");
            let c = Contract::parse(&text).unwrap_or_else(|e| panic!("{p:?} was refused: {e}"));
            assert_eq!(c.paths, [p]);
        }
    }

    #[test]
    fn paths_are_trimmed_and_duplicates_dropped() {
        let text =
            "kind='code'\ngoal='x'\ndone_when='y'\npaths=[' src/a.rs ', 'src/a.rs', 'docs/']\n";
        let c = Contract::parse(text).unwrap_or_else(|e| panic!("valid paths refused: {e}"));
        assert_eq!(c.paths, ["src/a.rs", "docs/"]);
    }

    #[test]
    fn a_path_of_only_spaces_is_still_refused() {
        let err =
            Contract::parse("kind='code'\ngoal='x'\ndone_when='y'\npaths=['   ']\n").unwrap_err();
        assert!(
            err.contains("empty"),
            "the space-only path needs a reason: {err:?}"
        );
    }

    const BASE: &str = "kind='code'\ngoal='x'\ndone_when='y'\npaths=['a']\n";

    #[test]
    fn after_is_empty_without_the_field() {
        let c = Contract::parse(BASE).unwrap();
        assert!(c.after.is_empty());
    }

    #[test]
    fn after_keeps_a_list_of_numbers() {
        let text = format!("{BASE}after=[3, 1]\n");
        let c = Contract::parse(&text).unwrap();
        assert_eq!(c.after, vec![3, 1]);
    }

    #[test]
    fn after_refuses_numbers_below_one_and_names_them() {
        let err = Contract::parse(&format!("{BASE}after=[0]\n")).unwrap_err();
        assert!(err.contains("0"), "the number 0 is not named in {err:?}");
        assert!(err.contains("`after`"), "`after` is not named in {err:?}");
    }

    #[test]
    fn after_drops_repeats_keeping_the_first() {
        let text = format!("{BASE}after=[5, 2, 5, 2]\n");
        let c = Contract::parse(&text).unwrap();
        assert_eq!(c.after, vec![5, 2]);
    }

    #[test]
    fn size_hint_suggests_splitting_when_large() {
        // paths, done_when, is a hint expected
        let cases: &[(&[&str], &str, bool)] = &[
            // both limits exactly: three paths, five sentences
            (&["a", "b", "c"], "One. Two. Three. Four. Five.", false),
            // one path above the limit
            (&["a", "b", "c", "d"], "One sentence.", true),
            // one sentence above the limit
            (&["a", "b", "c"], "One. Two. Three. Four. Five. Six.", true),
            // a file name inside a sentence: the dot in `a.rs` ends no sentence
            (&["a.rs"], "Fix src/a.rs. One. Two. Three. Four.", false),
        ];
        for (paths, done_when, hint) in cases {
            let list = paths
                .iter()
                .map(|p| format!("{p:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            let text = format!("kind='code'\ngoal='x'\ndone_when={done_when:?}\npaths=[{list}]\n");
            let c = Contract::parse(&text).unwrap_or_else(|e| panic!("{text:?} refused: {e}"));
            assert_eq!(
                c.size_hint().is_some(),
                *hint,
                "paths {paths:?} with done_when {done_when:?}"
            );
        }
    }

    #[test]
    fn after_round_trips_through_saving() {
        let text = format!("{BASE}after=[4, 7]\n");
        let c = Contract::parse(&text).unwrap();
        let saved = toml::to_string(&c).unwrap();
        let back = Contract::parse(&saved).unwrap();
        assert_eq!(back.after, vec![4, 7]);
        // An empty list is left out of the saved text.
        let empty = Contract::parse(BASE).unwrap();
        assert!(!toml::to_string(&empty).unwrap().contains("after"));
    }
}
