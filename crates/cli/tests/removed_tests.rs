//! Checks the script that lists removed Rust tests.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn run(old: &Path, new: &Path) -> Output {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/removed-tests.py");
    Command::new("python3")
        .args([script.as_path(), old, new])
        .output()
        .unwrap()
}

fn pair(dir: &Path) -> (PathBuf, PathBuf) {
    let (old, new) = (dir.join("old"), dir.join("new"));
    fs::create_dir_all(old.join("src")).unwrap();
    fs::create_dir_all(new.join("src")).unwrap();
    (old, new)
}

#[test]
fn a_removed_test_is_listed_with_its_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = pair(dir.path());
    const OLD: &str = "#[test]\nfn gone() {}\n#[test]\n#[ignore]\nfn stays() {}\n";
    fs::write(old.join("src/lib.rs"), OLD).unwrap();
    fs::write(new.join("src/lib.rs"), "#[test]\nfn stays() {}\n").unwrap();
    let out = run(&old, &new);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "gone src/lib.rs"
    );
    assert!(out.stderr.is_empty());
}

#[test]
fn every_way_to_write_a_test_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = pair(dir.path());
    let text = "#[test] fn one_line() {}\n\
        #[test]\n#[cfg_attr(\n    unix,\n    ignore\n)]\n// why\npub(crate) async fn long() {}\n\
        /* /* #[test] */ #[test]\nfn fake() {} */\n// #[test] fn old() {}\n#[test] fn r#type() {}\n\
        const P: &str = \"crates/*/tests\"; // it's\n\
        const Q: &str = r#\"#[test] fn quoted() {}\"#;\n\
        # [test]\n#[doc = \"odd ]\"]\nfn spaced() {}\n\
        mod a { #[test] fn twice() {} }\nmod b { #[test] fn twice() {} }\n";
    fs::write(old.join("src/lib.rs"), text).unwrap();
    fs::write(new.join("src/lib.rs"), "mod a { #[test] fn twice() {} }\n").unwrap();
    let out = run(&old, &new);
    assert_eq!(out.status.code(), Some(1));
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        [
            "long src/lib.rs",
            "one_line src/lib.rs",
            "spaced src/lib.rs",
            "twice src/lib.rs",
            "type src/lib.rs"
        ]
    );
}

#[test]
fn a_moved_test_does_not_count() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = pair(dir.path());
    fs::write(old.join("src/old.rs"), "#[test]\nfn moved() {}\n").unwrap();
    fs::write(new.join("src/new.rs"), "#[test]\nfn moved() {}\n").unwrap();
    let out = run(&old, &new);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    assert!(out.stderr.is_empty());
}

#[test]
fn a_missing_folder_end_with_two() {
    let dir = tempfile::tempdir().unwrap();
    let (old, _new) = pair(dir.path());
    fs::write(old.join("src/lib.rs"), "#[test]\nfn one() {}\n").unwrap();
    let out = run(&old, &dir.path().join("absent"));
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(!out.stderr.is_empty());

    let empty = dir.path().join("empty");
    fs::create_dir(&empty).unwrap();
    let out = run(&old, &empty);
    assert_eq!(out.status.code(), Some(2));
    assert!(!out.stderr.is_empty());
}
