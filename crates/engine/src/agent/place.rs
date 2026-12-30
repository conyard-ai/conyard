//! Which files the tools of the agent may open (docs/HARNESS.md, section 3).
//! The model chooses the path, so nothing outside the copy of the project may be reached.
//! The lock around the tools is the second door.

use std::{
    ffi::OsStr,
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
};

/// The place of `path` below `root`. It may name something that does not exist yet.
/// Refused are absolute paths, `..`, control characters and every link on the way, because
/// a link could lead out. A name must be spelled as it is on the disk: many systems open the
/// same file for `Secret.rs` and `secret.rs`, and a rule for one would miss the other.
/// The error is for the model and says what to do instead.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf, String> {
    // Taken as it is: a space at the end can be part of a real name.
    let name = path;
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err("give a path relative to the project, such as src/main.rs".into());
    }
    let mut place = root.to_path_buf();
    let mut missing = false;
    for part in Path::new(name).components() {
        let part = match part {
            Component::CurDir => continue,
            Component::Normal(part) => {
                place.push(part);
                part
            }
            _ => {
                return Err(format!(
                    "{name} leaves the project; use a path relative to it, without `..`"
                ));
            }
        };
        if missing {
            continue;
        }
        match fs::symlink_metadata(&place) {
            Ok(about) if about.is_symlink() => {
                return Err(format!("{name} goes through a link, which is not followed"));
            }
            Ok(_) if !spelled_so(&place, part) => {
                return Err(format!(
                    "{name} is spelled differently on the disk; use the exact name, also upper and lower case"
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => missing = true,
            Err(_) => return Err(format!("{name} cannot be opened")),
        }
    }
    if place == root {
        return Err("that is the project itself; name a file or folder in it".into());
    }
    Ok(place)
}

/// Whether the folder really holds this name, letter by letter.
fn spelled_so(place: &Path, name: &OsStr) -> bool {
    let Some(Ok(entries)) = place.parent().map(fs::read_dir) else {
        return false;
    };
    entries.flatten().any(|e| e.file_name() == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_places_in_the_project_are_opened() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/a b.rs"), "").unwrap();
        fs::write(dir.path().join("secret"), "").unwrap();
        for (path, place) in [
            ("src/a b.rs", "src/a b.rs"),
            ("./src//a b.rs", "src/a b.rs"),
            ("src/end ", "src/end "),
            ("new/folder/x.rs", "new/folder/x.rs"),
            ("..hidden", "..hidden"),
        ] {
            assert_eq!(inside(&root, path).unwrap(), root.join(place), "{path}");
        }
        let outside = dir.path().join("secret").display().to_string();
        for path in [
            "",
            " ",
            ".",
            "./",
            "..",
            "../secret",
            "src/../../secret",
            "src/..",
            "new/../../secret",
            "a\nb",
            "a\0b",
            "/etc/hosts",
            &outside,
            "src/a b.rs/x",
        ] {
            assert!(inside(&root, path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn no_link_is_followed_wherever_it_points() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(dir.path().join("secret"), "").unwrap();
        symlink("../secret", root.join("file")).unwrap();
        symlink("..", root.join("folder")).unwrap();
        symlink("nowhere", root.join("dangling")).unwrap();
        symlink("src", root.join("harmless")).unwrap();
        for path in [
            "file",
            "folder/secret",
            "folder",
            "dangling",
            "dangling/x",
            "harmless/x.rs",
        ] {
            let why = inside(&root, path).unwrap_err();
            assert!(why.contains("link"), "{path}: {why}");
        }
    }

    #[test]
    fn another_spelling_of_a_real_name_is_never_that_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Src")).unwrap();
        // One letter with its accent, and the same as two signs.
        let (one, two) = ("caf\u{e9}.rs", "cafe\u{301}.rs");
        for name in ["Secret.rs", one] {
            fs::write(root.join("Src").join(name), "").unwrap();
            assert!(inside(root, &format!("Src/{name}")).is_ok());
        }
        // Where the system keeps them apart, the other name is simply a new file.
        for path in [
            "src/Secret.rs",
            "Src/secret.rs",
            "Src/SECRET.rs",
            &format!("Src/{two}"),
        ] {
            let same_file = root.join(path).exists();
            assert_eq!(inside(root, path).is_err(), same_file, "{path}");
        }
    }
}
