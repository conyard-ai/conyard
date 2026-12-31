//! A closed pipe must end quietly, without a panic report on stderr.

mod own_home;

use std::{
    fs::File,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::Path,
    process::Stdio,
};

/// Runs the built program with a stdout whose reader is already gone.
fn stderr_with_closed_stdout(args: &[&str], home: Option<&Path>) -> String {
    let (reader, writer) = UnixStream::pair().unwrap();
    drop(reader);
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = own_home::conyard(dir.path());
    cmd.args(args)
        .stdout(Stdio::from(File::from(OwnedFd::from(writer))))
        .stderr(Stdio::piped());
    if let Some(home) = home {
        cmd.env("CONYARD_HOME", home);
    }
    let out = cmd.output().unwrap();
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn closed_stdout_ends_without_a_panic_report() {
    let home = tempfile::tempdir().unwrap();
    for (args, use_home) in [(&["--help"][..], false), (&["list"][..], true)] {
        let stderr = stderr_with_closed_stdout(args, use_home.then_some(home.path()));
        let lower = stderr.to_ascii_lowercase();
        assert!(
            !lower.contains("panic")
                && !lower.contains("broken pipe")
                && !lower.contains("rust_backtrace"),
            "{args:?} reported a panic on stderr:\n{stderr}"
        );
    }
}
