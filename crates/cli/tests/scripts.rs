//! Checks the helper scripts.

use std::{path::Path, process::Command};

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
