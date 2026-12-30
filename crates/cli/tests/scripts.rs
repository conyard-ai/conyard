//! Checks the helper scripts.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

#[test]
fn check_script_rejects_unknown_arguments() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/check.sh");
    let out = Command::new("bash")
        .arg(&script)
        .arg("--wrong")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("Usage: scripts/check.sh"),
        "expected a usage line, got: {text}"
    );
}

fn script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts")
        .join(name)
}

/// Runs the check of the board's scripts with only the programs in `path`.
fn check_js(path: &Path, ci: bool, files: &[&str]) -> Output {
    let mut command = Command::new("/bin/bash");
    command
        .arg(script("check-js.sh"))
        .args(files)
        .env("PATH", path)
        .env_remove("CI");
    if ci {
        command.env("CI", "true");
    }
    command.output().unwrap()
}

#[test]
fn a_script_with_a_syntax_error_fails_the_check() {
    let dir = tempfile::tempdir().unwrap();
    // Stands in for node, so the test needs no installation: it refuses files named `bad`.
    let node = dir.path().join("node");
    fs::write(
        &node,
        "#!/bin/bash\n[ \"$1\" = --check ] && [[ \"$2\" != *bad* ]]\n",
    )
    .unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        check_js(dir.path(), true, &["one.js", "two.js"])
            .status
            .success()
    );
    // The one after it is good, so the last answer alone does not decide.
    let out = check_js(dir.path(), true, &["one.js", "bad.js", "two.js"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Syntax error in bad.js"));
    // Without names it finds the scripts of the board by itself, from every folder.
    fs::write(&node, "#!/bin/bash\necho \"parsed $2\"\n").unwrap();
    let scripts = script("");
    for (name, from) in [
        (script("check-js.sh"), dir.path()),
        (PathBuf::from("check-js.sh"), scripts.as_path()),
        (PathBuf::from("./check-js.sh"), scripts.as_path()),
    ] {
        let out = Command::new("/bin/bash")
            .arg(&name)
            .current_dir(from)
            .env("PATH", dir.path())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{name:?}: {out:?}");
        assert!(
            text.contains("parsed crates/web/assets/board.js"),
            "{name:?}: {text}"
        );
    }
}

#[test]
fn a_missing_node_is_an_error_only_on_github() {
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(check_js(empty.path(), true, &[]).status.code(), Some(1));
    let out = check_js(empty.path(), false, &[]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Not checked"));
}

#[test]
fn the_shared_check_parses_the_scripts() {
    let text = fs::read_to_string(script("check.sh")).unwrap();
    assert!(text.lines().any(|line| line == "scripts/check-js.sh"));
}
