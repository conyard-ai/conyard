//! The lock on Linux: bubblewrap, which builds a view of the computer from namespaces.
//! Everything is read-only, private places are empty, and only named folders come back.

use super::{Kind, Lock};
use std::path::{Path, PathBuf};

pub const PROGRAM: &str = "/usr/bin/bwrap";
pub const HINT: &str = ". Is bubblewrap installed, and may normal users create namespaces?";
/// A folder every user of this computer may write to.
pub const SHARED: &str = "/var/tmp";

/// Places with other people's files, other projects, or sockets of running services.
const PRIVATE: [&str; 7] = [
    "/home", "/root", "/tmp", "/var/tmp", "/run", "/mnt", "/media",
];

/// Commands that do nothing by themselves but must not start.
pub fn blocked_programs(_: Kind) -> &'static [&'static str] {
    &[
        "/usr/bin/ssh -V",
        "/usr/bin/sudo -V",
        "/usr/bin/systemctl --version",
        "/usr/bin/systemd-run --version",
        "/usr/bin/docker --version",
    ]
}

/// How many rules forbid something. The tests remove them one by one.
#[cfg(test)]
pub fn deny_rules(kind: Kind) -> usize {
    match kind {
        Kind::Agent => 4,
        Kind::Check => 4,
    }
}

/// The arguments that run `command` in the lock, without the deny rule `skip`.
pub fn wrap(lock: &Lock, skip: Option<usize>, command: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut add = |parts: &[&str]| args.extend(parts.iter().map(|p| p.to_string()));
    let text = |p: &Path| p.display().to_string();
    let home = |p: &str| lock.home.join(p);

    // A process group of its own kind: when the first program ends, all others do too.
    add(&["--die-with-parent", "--unshare-pid", "--unshare-ipc"]);
    add(&["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]);

    // Rule 0: private places are empty.
    let mut hidden: Vec<PathBuf> = PRIVATE.iter().map(PathBuf::from).collect();
    if !hidden.iter().any(|p| lock.home.starts_with(p)) {
        hidden.push(lock.home.clone());
    }
    // A link such as /var/run cannot be covered itself, only what it points to.
    hidden.retain(|p| {
        p.canonicalize()
            .is_ok_and(|real| real == *p && real.is_dir())
    });
    if skip != Some(0) {
        for place in &hidden {
            add(&["--tmpfs", &text(place)]);
        }
    }

    // Rule 1: some programs cannot start. An empty device in their place is not a program.
    if skip != Some(1) {
        for line in blocked_programs(lock.kind) {
            let program = Path::new(line.split(' ').next().unwrap_or(line));
            if let Ok(real) = program.canonicalize() {
                add(&["--ro-bind", "/dev/null", &text(&real)]);
            }
        }
    }

    let read = |add: &mut dyn FnMut(&[&str]), p: PathBuf| {
        if p.exists() {
            add(&["--ro-bind", &text(&p), &text(&p)]);
        }
    };
    let write = |add: &mut dyn FnMut(&[&str]), p: &Path| {
        if p.exists() {
            add(&["--bind", &text(p), &text(p)]);
        }
    };
    match lock.kind {
        Kind::Agent => {
            // Names on the internet are looked up through this folder on many systems.
            read(&mut add, "/run/systemd/resolve".into());
            read(&mut add, home(".opencode"));
            write(&mut add, &home(".local/share/opencode"));
            // Rule 2: OpenCode's own programs stay as they are.
            if skip != Some(2) {
                read(&mut add, home(".local/share/opencode/bin"));
            }
        }
        Kind::Check => {
            for tools in [".cargo", ".rustup", ".nvm"] {
                read(&mut add, home(tools));
            }
            // Rule 2: but not the login for publishing packages.
            let login = home(".cargo/credentials.toml");
            if skip != Some(2) && login.exists() {
                add(&["--ro-bind", "/dev/null", &text(&login)]);
            }
        }
    }
    read(&mut add, lock.bin.clone());
    read(&mut add, lock.program.clone());
    write(&mut add, &lock.work);
    write(&mut add, &lock.tmp);
    match lock.kind {
        // Rule 3: the agent cannot change its own permissions.
        Kind::Agent if skip != Some(3) => read(&mut add, lock.work.join("opencode.json")),
        // Rule 3: checks have no network.
        Kind::Check if skip != Some(3) => add(&["--unshare-net"]),
        _ => {}
    }
    // The empty places stay empty: nothing can be written there.
    if skip != Some(0) {
        for place in &hidden {
            add(&["--remount-ro", &text(place)]);
        }
    }
    add(&["--chdir", &text(&lock.work), "--"]);
    add(command);
    args
}
