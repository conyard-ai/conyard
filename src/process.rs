//! Runs a program in its own process group, with a clean environment and a time limit.

use std::{
    io::{self, Read},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub struct Output {
    /// None when the program was ended by a signal or the time limit.
    pub code: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Only these variables reach a child, so no key or token leaks into it.
const PASSED_ON: [&str; 5] = ["HOME", "PATH", "USER", "TMPDIR", "LANG"];

pub fn run(program: &str, args: &[&str], dir: &Path, limit: Duration) -> io::Result<Output> {
    let mut command = Command::new(program);
    command.args(args).current_dir(dir).env_clear();
    for name in PASSED_ON {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = collect(child.stdout.take().expect("stdout is piped"));
    let stderr = collect(child.stderr.take().expect("stderr is piped"));

    let start = Instant::now();
    let mut timed_out = false;
    // Wait without reaping, so the group id cannot be reused before the kill.
    while !stdout.is_finished() || !stderr.is_finished() {
        if start.elapsed() > limit {
            timed_out = true;
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    if timed_out {
        kill_group(child.id());
    }
    // A program may close its output and keep running, so the limit applies here too.
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > limit && !timed_out {
            timed_out = true;
            kill_group(child.id());
        }
        thread::sleep(Duration::from_millis(20));
    };
    Ok(Output {
        code: if timed_out { None } else { status.code() },
        timed_out,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

fn collect(mut from: impl Read + Send + 'static) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = from.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

fn kill_group(pid: u32) {
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_limit_ends_the_whole_group() {
        let start = Instant::now();
        let out = run(
            "/bin/sh",
            &["-c", "sleep 30 & sleep 30"],
            Path::new("/"),
            Duration::from_millis(300),
        )
        .unwrap();
        assert!(out.timed_out);
        // The background sleep holds the output open, so returning proves it is gone.
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn environment_is_clean() {
        let out = run("/usr/bin/env", &[], Path::new("/"), Duration::from_secs(10)).unwrap();
        assert_eq!(out.code, Some(0));
        assert!(!out.stdout.contains("CARGO"), "{}", out.stdout);
    }
}
