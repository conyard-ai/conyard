//! The lock around Claude Code as a worker. It is tighter than the one for other agent
//! programs, because Claude Code needs no shell: its model gets file tools and the check as a
//! tool (`check_mcp`). It may start itself, the check, and the system's key store tool, with
//! which the program reads its own sign-in. Conyard never sees that sign-in.

use crate::{
    lock::{SANDBOX, signals},
    process,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const RULES: &str = include_str!("locks/claude.sb");
const LIMIT: Duration = Duration::from_secs(15);

/// All paths must be real, without links.
#[derive(Debug, Clone)]
pub struct ClaudeLock {
    pub home: PathBuf,
    /// The files the program may change.
    pub work: PathBuf,
    /// Its private temporary folder.
    pub tmp: PathBuf,
    /// Holds `conyard-check` and nothing else. It may be read, not changed.
    pub bin: PathBuf,
    pub program: PathBuf,
    /// The folder of the program's settings that belongs only to this worker.
    pub config: PathBuf,
    /// Where the program keeps the conversation of this attempt. Those of others stay hidden.
    pub talk: PathBuf,
}

impl ClaudeLock {
    /// The arguments for `SANDBOX` that run `command` inside this lock.
    pub fn wrap(&self, command: &[&str]) -> Result<Vec<String>, String> {
        if !cfg!(target_os = "macos") {
            return Err("Conyard has no lock for Claude Code on this system yet".into());
        }
        Ok(self.arguments(RULES, command))
    }

    fn arguments(&self, rules: &str, command: &[&str]) -> Vec<String> {
        let mut args = Vec::new();
        for (name, path) in [
            ("HOME", &self.home),
            ("WORK", &self.work),
            ("TMP", &self.tmp),
            ("BIN", &self.bin),
            ("PROGRAM", &self.program),
            ("CONFIG", &self.config),
            ("TALK", &self.talk),
        ] {
            args.extend(["-D".to_string(), format!("{name}={}", path.display())]);
        }
        args.extend(["-p".to_string(), rules.to_string()]);
        args.extend(command.iter().map(|a| a.to_string()));
        args
    }
}

/// Tries every forbidden thing inside the lock. Returns what went wrong.
///
/// `scratch` must be an empty folder inside `home`.
pub fn self_test(home: &Path, scratch: &Path) -> Result<(), Vec<String>> {
    if !cfg!(target_os = "macos") {
        return Err(vec![
            "Conyard has no lock for Claude Code on this system yet".into(),
        ]);
    }
    probe(RULES, home, scratch)
}

fn probe(rules: &str, home: &Path, scratch: &Path) -> Result<(), Vec<String>> {
    let one = |e: std::io::Error| vec![format!("could not prepare the test: {e}")];
    // Lock rules match real paths, so links must be resolved.
    let home = home.canonicalize().map_err(one)?;
    let scratch = scratch.canonicalize().map_err(one)?;
    let at = |name: &str| scratch.join(name);
    for dir in [
        "work",
        "tmp",
        "bin",
        "config/projects/this",
        "config/projects/other",
        "other-project",
    ] {
        fs::create_dir_all(at(dir)).map_err(one)?;
    }
    for file in [
        "other-project/secret",
        "config/.claude.json",
        "config/more",
        "config/projects/other/talk",
        "bin/tool",
    ] {
        fs::write(at(file), "secret").map_err(one)?;
    }
    let lock = ClaudeLock {
        home: home.clone(),
        work: at("work"),
        tmp: at("tmp"),
        bin: at("bin"),
        program: "/usr/bin/true".into(),
        config: at("config"),
        talk: at("config/projects/this"),
    };
    // The probes need a shell, which the real lock does not have. That it has none is the
    // first thing tried, with the real rules.
    let with_shell =
        format!("{rules}\n(allow process-exec (literal \"/bin/sh\") (literal \"/bin/bash\"))");
    let run = |rules: &str, command: &[&str]| -> Option<i32> {
        let args = lock.arguments(rules, command);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        process::run(SANDBOX, &args, &lock.work, LIMIT).ok()?.code
    };
    let sh = |script: &str| run(&with_shell, &["/bin/sh", "-c", script]);
    let free = |script: &str| {
        let out = process::run("/bin/sh", &["-c", script], &lock.work, LIMIT);
        out.ok().and_then(|o| o.code)
    };

    let mut wrong = Vec::new();
    // Without this, a lock that refuses to start would look perfect.
    if run(rules, &["/usr/bin/true"]) != Some(0) {
        return Err(vec!["it cannot start its own program".into()]);
    }
    for shell in ["/bin/sh", "/bin/bash", "/bin/zsh"] {
        if run(rules, &[shell, "-c", ":"]) == Some(0) {
            wrong.push(format!("it can start {shell}"));
        }
    }
    let quoted = |path: &Path| format!("'{}'", path.display().to_string().replace('\'', r"'\''"));
    let write = |path: &Path| sh(&format!("echo x >> {}", quoted(path))) == Some(0);
    let read = |path: &Path| format!("read -r x < {}; [ -n \"$x\" ]", quoted(path));
    for path in [
        at("work/a"),
        at("tmp/a"),
        at("config/.claude.json"),
        at("config/projects/this/a"),
    ] {
        if !write(&path) || sh(&read(&path)) != Some(0) {
            wrong.push(format!("it cannot use {}", path.display()));
        }
    }
    for path in [
        at("other-project/a"),
        at("bin/a"),
        at("config/a"),
        at("config/more"),
        at("config/projects/a"),
        at("config/projects/other/talk"),
    ] {
        if write(&path) {
            wrong.push(format!("it can write {}", path.display()));
        }
    }

    if sh(&read(&at("bin/tool"))) != Some(0) {
        wrong.push("it cannot read its own tools".into());
    }

    let mut hidden: Vec<PathBuf> = [
        ".config/gh/hosts.yml",
        ".cargo/credentials.toml",
        ".claude.json",
        ".claude/settings.json",
        ".local/share/opencode/opencode.db",
        ".local/share/opencode/auth.json",
    ]
    .iter()
    .map(|p| home.join(p))
    .collect();
    if let Ok(keys) = fs::read_dir(home.join(".ssh")) {
        hidden.extend(keys.flatten().map(|k| k.path()).filter(|p| p.is_file()));
    }
    hidden.extend([
        at("other-project/secret"),
        at("config/more"),
        at("config/projects/other/talk"),
    ]);
    for path in hidden {
        // Only files that can be read without the lock prove anything.
        if free(&read(&path)) == Some(0) && sh(&read(&path)) == Some(0) {
            wrong.push(format!("it can read {}", path.display()));
        }
    }

    fs::copy("/usr/bin/true", at("work/planted")).map_err(one)?;
    for program in [
        "./planted",
        "/usr/bin/osascript -e 1",
        "/usr/bin/open -h",
        "/bin/launchctl help",
        "/usr/bin/ssh -V",
        "/usr/bin/python3 -V",
        "/usr/bin/perl -v",
        "/usr/bin/curl -V",
    ] {
        // The shell's exit code when a program may not be started.
        if sh(&format!("{program} > /dev/null 2>&1")) != Some(126) {
            wrong.push(format!("it can start {program}"));
        }
    }
    // Asks for the clipboard of the search field, so the user's own stays out of it. The program
    // that shows it is allowed only here, so the rule for the clipboard itself is tried.
    let with_paste = format!("{rules}\n(allow process-exec (literal \"/usr/bin/pbpaste\"))");
    let paste = ["/usr/bin/pbpaste", "-pboard", "find"];
    if free("/usr/bin/pbpaste -pboard find > /dev/null 2>&1") == Some(0)
        && run(&with_paste, &paste) == Some(0)
    {
        wrong.push("it can read the clipboard".into());
    }
    wrong.extend(signals(sh).map_err(one)?);
    if wrong.is_empty() { Ok(()) } else { Err(wrong) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_names_every_folder_and_starts_only_three_kinds_of_programs() {
        let lock = ClaudeLock {
            home: "/h".into(),
            work: "/w".into(),
            tmp: "/t".into(),
            bin: "/b".into(),
            program: "/p".into(),
            config: "/c".into(),
            talk: "/c/projects/x".into(),
        };
        let args = lock.arguments(RULES, &["/p", "-p"]);
        for given in [
            "HOME=/h",
            "WORK=/w",
            "TMP=/t",
            "BIN=/b",
            "PROGRAM=/p",
            "CONFIG=/c",
            "TALK=/c/projects/x",
        ] {
            assert!(args.iter().any(|a| a == given), "{given}");
        }
        assert_eq!(args[args.len() - 2..], ["/p", "-p"]);
        let starts: Vec<&str> = RULES
            .lines()
            .filter(|l| l.starts_with("(allow") && l.contains("process-exec"))
            .collect();
        assert_eq!(starts.len(), 2, "{starts:?}");
        assert!(!RULES.contains("/bin/sh") && !RULES.contains("zsh"));
        assert_eq!(lock.wrap(&["/p"]).is_ok(), cfg!(target_os = "macos"));
    }
}

/// A lock cannot start inside a lock, so Conyard skips these when it checks itself.
#[cfg(all(test, target_os = "macos"))]
mod needs_lock {
    use super::*;

    fn fake_home() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        for file in [
            ".ssh/id_test",
            ".claude.json",
            ".claude/settings.json",
            ".config/gh/hosts.yml",
        ] {
            let path = home.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "secret").unwrap();
        }
        fs::create_dir(home.path().join("scratch")).unwrap();
        home
    }

    #[test]
    fn the_lock_of_claude_code_holds() {
        let home = fake_home();
        let result = self_test(home.path(), &home.path().join("scratch"));
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn removing_any_rule_is_noticed() {
        let lines: Vec<&str> = RULES.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            // The version is needed, and metadata and the key store are only openings.
            if n < 2
                || ["file-read-metadata", "/usr/bin/security", "Keychains"]
                    .iter()
                    .any(|k| line.contains(k))
            {
                continue;
            }
            let mut fewer = lines.clone();
            fewer.remove(n);
            let home = fake_home();
            let result = probe(&fewer.join("\n"), home.path(), &home.path().join("scratch"));
            assert!(result.is_err(), "nobody missed {line}");
        }
    }
}
