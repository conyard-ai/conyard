//! Checks the link checker.

use std::{fs, path::Path, process::Command};

fn run(args: &[&str]) -> (i32, String) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/check-links.py");
    let out = Command::new("python3")
        .arg(script)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

fn write(folder: &Path, name: &str, text: &str) {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn a_missing_file_and_a_missing_heading_are_named_and_a_code_block_is_not() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "HERE.md", "# Here\n\n## One\n");
    write(
        dir.path(),
        "README.md",
        "# Read me\n\n[Gone](GONE.md) and [Wrong](HERE.md#no-such-heading).\n\n```markdown\n[Gone](GONE.md)\n```\n",
    );
    let (code, out) = run(&[dir.path().to_str().unwrap()]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("README.md:3 GONE.md"), "{out}");
    assert!(out.contains("README.md:3 HERE.md#no-such-heading"), "{out}");
    assert!(!out.contains("README.md:5"), "{out}");
}

#[test]
fn equal_headings_and_code_marks_leave_no_mistake() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "A.md",
        "# Two names\n\n## The same\n\n## The same\n\n[`The same`](A.md#the-same) and [`The same`](A.md#the-same-1)\n",
    );
    write(
        dir.path(),
        "docs/C.md",
        "See [the same](../A.md#the-same-1) and mail [me](mailto:a@b.c).\n",
    );
    let (code, out) = run(&[dir.path().to_str().unwrap()]);
    assert!(out.is_empty(), "{out}");
    assert_eq!(code, 0);
}

#[test]
fn the_real_project_has_no_broken_link() {
    assert_eq!(run(&[]), (0, String::new()));
}
