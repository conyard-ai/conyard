//! The lock on macOS: `sandbox-exec` with one profile per kind.

use super::{Kind, Lock};

pub const PROGRAM: &str = "/usr/bin/sandbox-exec";
pub const HINT: &str = "";
/// A folder every user of this computer may write to.
pub const SHARED: &str = "/Users/Shared";

fn profile(kind: Kind) -> &'static str {
    match kind {
        Kind::Agent => include_str!("agent.sb"),
        Kind::Check => include_str!("check.sb"),
    }
}

/// Commands that do nothing by themselves but must not start.
pub fn blocked_programs(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Agent => &[
            "/usr/bin/osascript -e 1",
            "/usr/bin/open -h",
            "/bin/launchctl help",
            "/usr/bin/ssh -V",
            "/usr/bin/security help",
        ],
        Kind::Check => &[
            "/usr/bin/osascript -e 1",
            "/usr/bin/open -h",
            "/bin/launchctl help",
            "/usr/bin/security help",
        ],
    }
}

/// How many rules forbid something. The tests remove them one by one.
#[cfg(test)]
pub fn deny_rules(kind: Kind) -> usize {
    let lines = profile(kind).lines();
    lines.filter(|l| l.starts_with("(deny")).count()
}

/// The arguments that run `command` in the lock, without the deny rule `skip`.
pub fn wrap(lock: &Lock, skip: Option<usize>, command: &[&str]) -> Vec<String> {
    let mut args = Vec::new();
    for (name, path) in [
        ("HOME", &lock.home),
        ("WORK", &lock.work),
        ("TMP", &lock.tmp),
        ("BIN", &lock.bin),
        ("PROGRAM", &lock.program),
    ] {
        args.extend(["-D".to_string(), format!("{name}={}", path.display())]);
    }
    let mut denied = 0;
    let rules: Vec<&str> = profile(lock.kind)
        .lines()
        .filter(|line| {
            let deny = line.starts_with("(deny");
            denied += usize::from(deny);
            !(deny && skip == Some(denied - 1))
        })
        .collect();
    args.extend(["-p".to_string(), rules.join("\n")]);
    args.extend(command.iter().map(|a| a.to_string()));
    args
}
