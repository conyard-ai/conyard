//! The tools `edit` and `write`: exact changes, only where the task allows them (docs/HARNESS.md, section 3).

use crate::{
    agent::place::{inside, text},
    project::globs,
};
use globset::GlobSet;
use std::{fs, path::Path};

/// Entries that no task may change, whatever the task or project says.
pub const ALWAYS_PROTECTED: [&str; 3] = [".conyard", ".conyard/**", "opencode.json"];

/// Where a tool may change files, built from the task and the project.
pub struct Rules {
    /// Paths the task allows.
    pub allowed: GlobSet,
    /// Paths nobody may change, including the agent's own settings.
    pub protected: GlobSet,
    /// Test paths of the project.
    pub tests: GlobSet,
    /// The task's paths as text: an existing test is allowed only if named exactly here.
    pub exact: Vec<String>,
}

impl Rules {
    /// `allowed` is `contract.paths`, `protected` is `config.protected`, `tests` is `config.tests`.
    /// `ALWAYS_PROTECTED` holds whatever the task or project says.
    pub fn new(allowed: &[String], protected: &[String], tests: &[String]) -> Result<Self, String> {
        let mut always = protected.to_vec();
        always.extend(ALWAYS_PROTECTED.iter().map(|p| (*p).into()));
        Ok(Self {
            allowed: globs(allowed)?,
            protected: globs(&always)?,
            tests: globs(tests)?,
            exact: allowed.to_vec(),
        })
    }
}

/// The same rules as `Verifier::forbidden`, for one path. The message is for the model.
pub fn may_change(rules: &Rules, path: &str, exists: bool) -> Result<(), String> {
    if rules.protected.is_match(path) {
        return Err(format!(
            "{path} is protected; choose a path in the task instead"
        ));
    }
    let is_test = rules.tests.is_match(path);
    if is_test && exists && !rules.exact.iter().any(|p| p == path) {
        return Err(format!(
            "{path} is an existing test the task does not name; name it in the task or add a new test"
        ));
    }
    if !(rules.allowed.is_match(path) || (is_test && !exists)) {
        return Err(format!(
            "{path} is outside the paths of the task; change only the files it names"
        ));
    }
    Ok(())
}

/// The relative path of `place` below `root`, for matching and for messages.
fn relative(root: &Path, place: &Path) -> Result<String, String> {
    let rel = place
        .strip_prefix(root)
        .map_err(|_| "give a path inside the project".to_string())?;
    rel.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "give a path of plain text".into())
}

/// How often `part` stands in `text`, also where one hit covers another.
fn count(text: &str, part: &str) -> usize {
    text.char_indices()
        .filter(|(at, _)| text[*at..].starts_with(part))
        .count()
}

/// Replaces `old` by `new` when `old` stands exactly once in the file.
pub fn edit(root: &Path, rules: &Rules, path: &str, old: &str, new: &str) -> Result<(), String> {
    let place = inside(root, path)?;
    let rel = relative(root, &place)?;
    may_change(rules, &rel, place.symlink_metadata().is_ok())?;
    if old.is_empty() {
        return Err("`old` is empty; give the exact text to replace once".into());
    }
    let (place, text) = text(root, path)?;
    // The model writes plain line ends, also for a file that has only the ones of Windows.
    // In a file with both kinds nothing is adapted, so there the text must fit exactly.
    let windows =
        text.contains("\r\n") && text.matches('\n').count() == text.matches("\r\n").count();
    let adapt = |part: &str| match windows {
        true => part.replace("\r\n", "\n").replace('\n', "\r\n"),
        false => part.to_string(),
    };
    let (old, new) = (&adapt(old), &adapt(new));
    let found = count(&text, old);
    if found != 1 {
        return Err(format!(
            "`old` was found {found} times in {rel}, not once; add context so it matches one place"
        ));
    }
    fs::write(&place, text.replacen(old, new, 1))
        .map_err(|e| format!("cannot write {rel}: {e}"))?;
    Ok(())
}

/// Makes a new file, with its folders, and refuses an existing one.
pub fn write(root: &Path, rules: &Rules, path: &str, text: &str) -> Result<(), String> {
    let place = inside(root, path)?;
    let rel = relative(root, &place)?;
    let exists = place.symlink_metadata().is_ok();
    may_change(rules, &rel, exists)?;
    if exists {
        return Err(format!("{rel} already exists; use edit to change it"));
    }
    if let Some(parent) = place.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot make the folders for {rel}: {e}"))?;
    }
    fs::write(&place, text).map_err(|e| format!("cannot write {rel}: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules::new(
            &[
                "src/**".into(),
                "tests/old.rs".into(),
                ".conyard/**".into(),
                "opencode.json".into(),
            ],
            &[".github/**".into()],
            &["tests/**".into(), "crates/*/tests/**".into()],
        )
        .unwrap()
    }

    #[test]
    fn may_change_follows_the_verifier_rules() {
        let rules = rules();
        assert!(may_change(&rules, "src/a.rs", true).is_ok());
        assert!(may_change(&rules, "src/new/a.rs", false).is_ok());
        assert!(may_change(&rules, "tests/old.rs", true).is_ok());
        assert!(may_change(&rules, "crates/engine/tests/new.rs", false).is_ok());
        for (path, exists, why) in [
            (".github/workflows/ci.yml", false, "protected"),
            (".conyard/project.toml", false, "protected"),
            ("opencode.json", false, "protected"),
            ("tests/other.rs", true, "existing test"),
            ("crates/engine/src/lib.rs", false, "outside"),
            ("README.md", false, "outside"),
        ] {
            let err = may_change(&rules, path, exists).unwrap_err();
            assert!(err.contains(why), "{path}: {err}");
        }
    }

    #[test]
    fn edit_replaces_an_exact_single_match() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a.rs"), "let x = 1;\n").unwrap();
        edit(root, &rules(), "src/a.rs", "let x = 1;", "let x = 2;").unwrap();
        assert_eq!(
            fs::read_to_string(root.join("src/a.rs")).unwrap(),
            "let x = 2;\n"
        );
    }

    #[test]
    fn edit_says_how_often_old_was_found_and_leaves_the_file_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("tests")).unwrap();
        let original = "x\nx\n";
        for (path, old, why) in [
            ("src/a.rs", "y", "0 times"),
            ("src/a.rs", "x", "2 times"),
            ("src/a.rs", "", "empty"),
            (".github/workflows/ci.yml", "x", "protected"),
            ("README.md", "x", "outside"),
            ("tests/other.rs", "x", "existing test"),
            ("../outside.rs", "x", "leaves the project"),
        ] {
            let file = if path.starts_with("../") {
                dir.path().join("outside.rs")
            } else {
                root.join(path)
            };
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&file, original).unwrap();
            let err = edit(root, &rules(), path, old, "z").unwrap_err();
            assert!(err.contains(why), "{path}: {err}");
            assert_eq!(fs::read_to_string(&file).unwrap(), original, "{path}");
        }
    }

    #[test]
    fn write_makes_folders_for_a_new_file_and_refuses_an_existing_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, &rules(), "src/deep/new.rs", "fn main() {}\n").unwrap();
        assert_eq!(
            fs::read_to_string(root.join("src/deep/new.rs")).unwrap(),
            "fn main() {}\n"
        );
        let err = write(root, &rules(), "src/deep/new.rs", "other").unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(
            fs::read_to_string(root.join("src/deep/new.rs")).unwrap(),
            "fn main() {}\n"
        );
    }

    #[test]
    fn write_refuses_forbidden_paths_without_making_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("tests")).unwrap();
        fs::write(root.join("tests/other.rs"), "old").unwrap();
        for (path, why) in [
            (".conyard/local/log", "protected"),
            ("opencode.json", "protected"),
            ("tests/other.rs", "existing test"),
            ("README.md", "outside"),
            ("../outside.rs", "leaves the project"),
        ] {
            let err = write(root, &rules(), path, "new").unwrap_err();
            assert!(err.contains(why), "{path}: {err}");
        }
        assert_eq!(
            fs::read_to_string(root.join("tests/other.rs")).unwrap(),
            "old"
        );
        assert!(!root.join(".conyard").exists());
        assert!(!dir.path().join("outside.rs").exists());
    }

    #[test]
    fn hits_that_overlap_are_not_one_place() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "aaa").unwrap();
        let rules = Rules::new(&["a.txt".into()], &[], &[]).unwrap();
        let why = edit(dir.path(), &rules, "a.txt", "aa", "b").unwrap_err();
        assert!(why.contains("found 2 times"), "{why}");
        assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "aaa");
    }

    #[test]
    fn a_file_with_windows_line_ends_keeps_them() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "one\r\ntwo\r\nthree\r\n").unwrap();
        let rules = Rules::new(&["a.txt".into()], &[], &[]).unwrap();
        edit(dir.path(), &rules, "a.txt", "one\ntwo", "1\n2\nnew").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text, "1\r\n2\r\nnew\r\nthree\r\n");
        // Each side by itself, whatever kind the model used for the other.
        edit(dir.path(), &rules, "a.txt", "1\r\n", "one\nx\n").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text, "one\r\nx\r\n2\r\nnew\r\nthree\r\n");
        // A file with both kinds is left as it is around the change.
        fs::write(&file, "a\r\nb\nc\r\n").unwrap();
        edit(dir.path(), &rules, "a.txt", "b\n", "B\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "a\r\nB\nc\r\n");
    }
}
