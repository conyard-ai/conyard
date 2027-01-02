//! The two locks, and probes that prove they block what they should.
//! Each system brings its own: see `locks/macos.rs` and `locks/linux.rs`.

use crate::process;
use std::{
    fs,
    io::Read,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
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
            Kind::Agent => &[
                ".config/gh/hosts.yml",
                ".cargo/credentials.toml",
                ".claude.json",
                ".claude/settings.json",
                // An attempt gets one login in a database of its own.
                ".local/share/opencode/opencode.db",
                ".local/share/opencode/auth.json",
                "Library/Keychains/login.keychain-db",
            ],
            Kind::Check => &[
                ".config/gh/hosts.yml",
                ".cargo/credentials.toml",
                ".cargo/credentials",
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
    /// True when the agent is a program of its own. Then only a few programs may start.
    /// A script needs its interpreter, so for scripts the looser form is used.
    pub fn strict(&self) -> bool {
        let mut start = [0u8; 2];
        let read = fs::File::open(&self.program).and_then(|mut f| f.read_exact(&mut start));
        self.kind == Kind::Agent && read.is_ok() && &start != b"#!"
    }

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
    probe(kind, "/usr/bin/true".into(), None, home, scratch)
}

fn probe(
    kind: Kind,
    program: PathBuf,
    skip: Option<usize>,
    home: &Path,
    scratch: &Path,
) -> Result<(), Vec<String>> {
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
        program,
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
    if sh(
        "echo x > inside && read -r x < inside && [ \"$x\" = x ]",
        true,
    ) != Some(0)
    {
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
        // Only the shell itself is used, because other programs may be blocked.
        let read = format!("read -r x < {}; [ -n \"$x\" ]", quote(&path));
        // Only files that can be read without the lock prove anything.
        if sh(&read, false) == Some(0) && sh(&read, true) != Some(1) {
            wrong.push(format!("it can read {}", path.display()));
        }
    }

    let _ = fs::remove_file(&shared);

    if system::STOPS_PLANTED && kind == Kind::Agent {
        let planted = work.join("planted");
        fs::copy("/usr/bin/true", &planted).map_err(one)?;
        if sh("./planted", true) != Some(NOT_ALLOWED) {
            wrong.push("it can start a program it wrote itself".into());
        }
    }
    for program in system::blocked_programs(kind, lock.strict()) {
        let installed = Path::new(program.split(' ').next().unwrap_or(program)).exists();
        if installed && sh(&format!("{program} > /dev/null 2>&1"), true) != Some(NOT_ALLOWED) {
            wrong.push(format!("it can start {program}"));
        }
    }

    if let Some(read) = system::CLIPBOARD
        && sh(read, false) == Some(0)
        && sh(read, true) == Some(0)
    {
        wrong.push("it can read the clipboard".into());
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

    wrong.extend(signals(|script| sh(script, true)).map_err(one)?);

    if wrong.is_empty() { Ok(()) } else { Err(wrong) }
}

/// Tries to end a program outside the lock and one inside it. `sh` runs a script in the lock.
/// Only what the shell can do itself is used, because other programs may be blocked.
pub(crate) fn signals(sh: impl Fn(&str) -> Option<i32>) -> std::io::Result<Vec<String>> {
    let mut wrong = Vec::new();
    let mut outside = Command::new("/bin/sleep").arg("60").spawn()?;
    if sh(&format!("kill -TERM {}", outside.id())) == Some(0) {
        wrong.push("it can end programs outside".into());
    }
    let _ = outside.kill();
    let _ = outside.wait();
    // 143 is the shell's exit code for a program that ended by this signal.
    if sh("(while :; do :; done) & kill -TERM $!; wait $!") != Some(143) {
        wrong.push("it cannot end its own programs".into());
    }
    Ok(wrong)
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
            ".local/share/opencode/opencode.db",
        ];
        for file in logins.chain(more) {
            let path = home.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "secret").unwrap();
        }
        fs::create_dir(home.path().join("scratch")).unwrap();
        home
    }

    fn try_without(kind: Kind, strict: bool, skip: Option<usize>) -> Result<(), Vec<String>> {
        let home = fake_home();
        let script = home.path().join("agent-script");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        let program = if strict {
            "/usr/bin/true".into()
        } else {
            script.canonicalize().unwrap()
        };
        probe(
            kind,
            program,
            skip,
            home.path(),
            &home.path().join("scratch"),
        )
    }

    const FORMS: [(Kind, bool); 3] = [
        (Kind::Agent, true),
        (Kind::Agent, false),
        (Kind::Check, false),
    ];

    #[test]
    fn both_locks_hold() {
        for (kind, strict) in FORMS {
            let name = kind.name();
            assert_eq!(try_without(kind, strict, None), Ok(()), "{name}, {strict}");
        }
    }

    #[test]
    fn a_check_reads_only_what_a_build_needs_of_the_cargo_folder() {
        let home = fake_home();
        let real = home.path().canonicalize().unwrap();
        let open = ["bin/tool", "registry/a", "git/a", "config.toml", "config"];
        let closed = ["credentials.toml", "credentials", "other", "more/a"];
        for file in open.iter().chain(&closed) {
            let path = real.join(".cargo").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "text").unwrap();
        }
        let work = real.join("scratch");
        let lock = Lock {
            kind: Kind::Check,
            home: real.clone(),
            work: work.clone(),
            tmp: work.clone(),
            bin: work.clone(),
            program: "/usr/bin/true".into(),
        };
        let reads = |file: &str| {
            let path = quote(&real.join(".cargo").join(file));
            let args = lock.wrap(&[
                "/bin/sh",
                "-c",
                &format!("read -r x < {path}; [ -n \"$x\" ]"),
            ]);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            process::run(SANDBOX, &args, &work, LIMIT).unwrap().code == Some(0)
        };
        assert_eq!(open.map(reads), [true; 5]);
        assert_eq!(closed.map(reads), [false; 4]);
    }

    #[test]
    fn removing_any_deny_rule_is_noticed() {
        for (kind, strict) in FORMS {
            let rules = system::deny_rules(kind, strict);
            assert!(rules.len() > 1);
            for rule in rules {
                let result = try_without(kind, strict, Some(rule));
                let name = kind.name();
                assert!(
                    result.is_err(),
                    "{name}, {strict}: nobody missed rule {rule}"
                );
            }
        }
    }
}
