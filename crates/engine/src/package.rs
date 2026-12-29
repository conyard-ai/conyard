//! Picks the parts of `.conyard/` that one task needs (#51).

use crate::intake::Contract;
use std::{fs, path::Path};

/// One readable part of the project folder, named as it is inside `.conyard/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub text: String,
}

/// A larger map is left out; splitting it into sections comes in a later task.
const MAX_MAP: usize = 2000;

/// The task package: `strategy.md` first, then `map.md` if it fits.
/// A missing folder gives an empty list.
pub fn choose(folder: &Path, _contract: &Contract) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    if let Some(part) = read(folder, "strategy.md", None) {
        parts.push(part);
    }
    if let Some(part) = read(folder, "map.md", Some(MAX_MAP)) {
        parts.push(part);
    }
    Ok(parts)
}

/// Reads one plain file. Links, non-text, empty and oversized files are skipped.
fn read(folder: &Path, name: &str, max: Option<usize>) -> Option<Part> {
    let path = folder.join(name);
    // `symlink_metadata` describes the link itself, so a link is never followed.
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    if max.is_some_and(|limit| bytes.len() > limit) {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    if text.trim().is_empty() || text.contains('\0') {
        return None;
    }
    Some(Part {
        name: name.to_string(),
        text,
    })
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
}
