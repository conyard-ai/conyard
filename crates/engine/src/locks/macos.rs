//! The lock on macOS: `sandbox-exec` with one profile per kind.

use super::{Kind, Lock};

pub const PROGRAM: &str = "/usr/bin/sandbox-exec";
pub const HINT: &str = "";
/// A folder every user of this computer may write to.
pub const SHARED: &str = "/Users/Shared";

/// Programs written by the agent cannot start here, not even in the looser form.
pub const STOPS_PLANTED: bool = true;

/// The rules of one kind. A line marked `;strict` or `;loose` counts only in that form.
fn rules(kind: Kind, strict: bool) -> Vec<&'static str> {
    let text = match kind {
        Kind::Agent => include_str!("agent.sb"),
        Kind::Check => include_str!("check.sb"),
    };
    let (ours, other) = if strict {
        (";strict ", ";loose ")
    } else {
        (";loose ", ";strict ")
    };
    text.lines()
        .filter(|l| !l.starts_with(other))
        .map(|l| l.strip_prefix(ours).unwrap_or(l))
        .collect()
}

/// Commands that do nothing by themselves but must not start.
pub fn blocked_programs(kind: Kind, strict: bool) -> &'static [&'static str] {
    match (kind, strict) {
        (Kind::Agent, true) => &[
            "/usr/bin/osascript -e 1",
            "/usr/bin/open -h",
            "/bin/launchctl help",
            "/usr/bin/ssh -V",
            "/usr/bin/security help",
            "/usr/bin/python3 -V",
            "/usr/bin/perl -v",
            "/usr/bin/curl -V",
        ],
        (Kind::Agent, false) => &[
            "/usr/bin/osascript -e 1",
            "/usr/bin/open -h",
            "/bin/launchctl help",
            "/usr/bin/ssh -V",
            "/usr/bin/security help",
        ],
        (Kind::Check, _) => &[
            "/usr/bin/osascript -e 1",
            "/usr/bin/open -h",
            "/bin/launchctl help",
            "/usr/bin/security help",
        ],
    }
}

/// Ends with 0 only when it reaches the clipboard. It asks for the one of the search field and
/// shows nothing, so the user's own clipboard stays out of it.
pub const CLIPBOARD: Option<&str> = Some("/usr/bin/pbpaste -pboard find > /dev/null 2>&1");

/// The rules that forbid something. The tests remove them one by one.
#[cfg(test)]
pub fn deny_rules(kind: Kind, strict: bool) -> Vec<usize> {
    let rules = rules(kind, strict);
    let count = rules.iter().filter(|l| l.starts_with("(deny")).count();
    // The last one of the check lock is a second barrier: what it names is closed already.
    (0..count - usize::from(kind == Kind::Check)).collect()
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
    let rules: Vec<&str> = rules(lock.kind, lock.strict())
        .into_iter()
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
