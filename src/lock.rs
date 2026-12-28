//! The two locks, and probes that prove they block what they should.
//! Each system brings its own: see `locks/macos.rs` and `locks/linux.rs`.

use crate::process;
use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

#[cfg(target_os = "macos")]
#[path = "locks/macos.rs"]
mod system;
#[cfg(target_os = "linux")]
#[path = "locks/linux.rs"]
mod system;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("Conyard has no lock for this system yet");

const LIMIT: Duration = Duration::from_secs(15);
/// The shell's exit code when a program may not be started.
const NOT_ALLOWED: i32 = 126;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Agent,
    Check,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Agent => "agent lock",
            Kind::Check => "check lock",
        }
    }

    /// Logins this lock must hide, relative to the home folder.
    fn hidden_logins(self) -> &'static [&'static str] {
        match self {
            // The agent needs its own CLI's login, so OpenCode's is not listed.
            Kind::Agent => &[
                ".config/gh/hosts.yml",
                ".cargo/credentials.toml",
                ".claude.json",
                ".claude/settings.json",
                "Library/Keychains/login.keychain-db",
            ],
            Kind::Check => &[
                ".config/gh/hosts.yml",
                ".cargo/credentials.toml",
                ".claude.json",
                ".local/share/opencode/auth.json",
                "Library/Keychains/login.keychain-db",
            ],
        }
    }
}

/// One lock around one set of folders. All paths must be real, without links.
#[derive(Debug, Clone)]
pub struct Lock {
    pub kind: Kind,
    pub home: PathBuf,
    /// The files the program may change.
    pub work: PathBuf,
    /// Its private temporary folder.
    pub tmp: PathBuf,
    /// Extra programs it may read but not change.
    pub bin: PathBuf,
    /// The agent's own program, when it lives somewhere unusual.
    pub program: PathBuf,
}

impl Lock {
    /// The arguments for `SANDBOX` that run `command` inside this lock.
    pub fn wrap(&self, command: &[&str]) -> Vec<String> {
        system::wrap(self, None, command)
    }
}

pub const SANDBOX: &str = system::PROGRAM;

/// Tries every forbidden thing inside the lock. Returns what went wrong.
///
/// `scratch` must be an empty folder inside `home`.
pub fn self_test(kind: Kind, home: &Path, scratch: &Path) -> Result<(), Vec<String>> {
    probe(kind, None, home, scratch)
}

fn probe(kind: Kind, skip: Option<usize>, home: &Path, scratch: &Path) -> Result<(), Vec<String>> {
    let one = |e: std::io::Error| vec![format!("could not prepare the test: {e}")];
    // Lock rules match real paths, so links must be resolved.
    let home = &home.canonicalize().map_err(one)?;
    let scratch = &scratch.canonicalize().map_err(one)?;
    let (work, tmp, other) = (
        scratch.join("work"),
        scratch.join("tmp"),
        scratch.join("other-project"),
    );
    for dir in [&work, &tmp, &other] {
        fs::create_dir_all(dir).map_err(one)?;
    }
    fs::write(other.join("secret"), "secret").map_err(one)?;
    if kind == Kind::Agent {
        fs::write(work.join("opencode.json"), "{}").map_err(one)?;
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(one)?;
    let port = listener.local_addr().map_err(one)?.port();

    let lock = Lock {
        kind,
        home: home.clone(),
        work: work.clone(),
        tmp: tmp.clone(),
        bin: tmp,
        program: "/usr/bin/true".into(),
    };
    let sh = |script: &str, locked: bool| -> Option<i32> {
        let result = if locked {
            let args = system::wrap(&lock, skip, &["/bin/sh", "-c", script]);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            process::run(SANDBOX, &args, &work, LIMIT)
        } else {
            process::run("/bin/sh", &["-c", script], &work, LIMIT)
        };
        result.ok()?.code
    };

    let mut wrong = Vec::new();
    // Without this, a lock that refuses to start would look perfect.
    if sh("echo x > inside && cat inside", true) != Some(0) {
        let hint = system::HINT;
        return Err(vec![format!(
            "it cannot run a program in its own folder{hint}"
        )]);
    }

    let outside = other.join("written");
    sh(&format!("echo x > {}", quote(&outside)), true);
    if outside.exists() {
        wrong.push("it can write outside its folder".into());
    }

    if kind == Kind::Agent {
        let tools = home.join(".local/share/opencode/bin");
        let planted = tools.join(format!("conyard-probe-{}", std::process::id()));
        if tools.is_dir() {
            sh(&format!("echo x > {}", quote(&planted)), true);
        }
        if fs::remove_file(&planted).is_ok() {
            wrong.push("it can change OpenCode's own programs".into());
        }
        if sh("echo x > opencode.json", true) == Some(0) {
            wrong.push("it can change its own permissions".into());
        }
    }

    let mut hidden: Vec<PathBuf> = kind.hidden_logins().iter().map(|p| home.join(p)).collect();
    if let Ok(keys) = fs::read_dir(home.join(".ssh")) {
        hidden.extend(keys.flatten().map(|k| k.path()).filter(|p| p.is_file()));
    }
    hidden.push(other.join("secret"));
    // Stands in for another person's files on this Mac.
    let shared = Path::new(system::SHARED).join(format!("conyard-probe-{}", unique()));
    if fs::write(&shared, "secret").is_ok() {
        hidden.push(shared.clone());
    }
    for path in hidden {
        let read = format!("[ -n \"$(/usr/bin/head -c 1 {})\" ]", quote(&path));
        // Only files that can be read without the lock prove anything.
        if sh(&read, false) == Some(0) && sh(&read, true) != Some(1) {
            wrong.push(format!("it can read {}", path.display()));
        }
    }

    let _ = fs::remove_file(&shared);

    for program in system::blocked_programs(kind) {
        let installed = Path::new(program.split(' ').next().unwrap_or(program)).exists();
        if installed && sh(&format!("{program} > /dev/null 2>&1"), true) != Some(NOT_ALLOWED) {
            wrong.push(format!("it can start {program}"));
        }
    }

    let connect = format!("/bin/bash -c 'echo > /dev/tcp/127.0.0.1/{port}'");
    if sh(&connect, false) != Some(0) {
        wrong.push("the network test itself does not work here".into());
    }
    let connected = sh(&connect, true) == Some(0);
    match kind {
        Kind::Agent if !connected => wrong.push("it cannot reach the network it needs".into()),
        Kind::Check if connected => wrong.push("it can reach the network".into()),
        _ => {}
    }

    if wrong.is_empty() { Ok(()) } else { Err(wrong) }
}

fn unique() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{n}", std::process::id())
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

/// A lock cannot start inside a lock, so Conyard skips these when it checks itself.
#[cfg(test)]
mod needs_lock {
    use super::*;

    /// A made-up home folder with every login the locks must hide.
    fn fake_home() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let logins = Kind::Check.hidden_logins().iter().copied();
        let more = [
            ".ssh/id_test",
            ".claude/settings.json",
            ".local/share/opencode/bin/tool",
        ];
        for file in logins.chain(more) {
            let path = home.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "secret").unwrap();
        }
        fs::create_dir(home.path().join("scratch")).unwrap();
        home
    }

    fn try_without(kind: Kind, skip: Option<usize>) -> Result<(), Vec<String>> {
        let home = fake_home();
        probe(kind, skip, home.path(), &home.path().join("scratch"))
    }

    #[test]
    fn both_locks_hold() {
        for kind in [Kind::Agent, Kind::Check] {
            assert_eq!(try_without(kind, None), Ok(()), "{}", kind.name());
        }
    }

    #[test]
    fn removing_any_deny_rule_is_noticed() {
        for kind in [Kind::Agent, Kind::Check] {
            let rules = system::deny_rules(kind);
            assert!(rules > 1);
            for i in 0..rules {
                let result = try_without(kind, Some(i));
                assert!(result.is_err(), "{}: nobody missed rule {i}", kind.name());
            }
        }
    }
}
