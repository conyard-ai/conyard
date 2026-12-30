//! Runs a program in its own process group, with a clean environment and a time limit.

use std::{
    collections::HashSet,
    ffi::OsStr,
    io::{self, Read, Write},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

pub struct Output {
    /// None when the program was ended by a signal, the time limit or `MAX_OUTPUT`.
    pub code: Option<i32>,
    pub timed_out: bool,
    /// It wrote more than `MAX_OUTPUT` and was ended. Only the beginning is kept.
    pub too_much: bool,
    /// The signal that ended the program, if one did.
    pub signal: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Only these variables reach a child, so no key or token leaks into it.
const PASSED_ON: [&str; 5] = ["HOME", "PATH", "USER", "TMPDIR", "LANG"];

/// How much one output of a program may hold. It is kept in memory, so without a limit a
/// loop that prints could bring down the whole computer before any time limit.
pub const MAX_OUTPUT: usize = 64 * 1024 * 1024;

/// How long the output may stay open after the time limit. A program that nothing links
/// to the one that was started can hold it open for as long as it runs.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// How much is still read after the time limit. What was written before it waits in a
/// pipe, which holds far less, so only a program that writes without end is cut off.
const LAST_BYTES: usize = 1024 * 1024;

/// The program with its full path. By name only, Rust has to use `fork`, and on macOS a
/// child of a program with several threads is sometimes killed before it even starts.
fn full_path(program: &str, env: &[(&str, &OsStr)]) -> PathBuf {
    if program.contains('/') {
        return program.into();
    }
    let own = env.iter().rev().find(|(name, _)| *name == "PATH");
    let path = own
        .map(|(_, value)| value.to_os_string())
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|p| p.is_absolute() && p.is_file())
        // Not found: a full path that does not exist gives the usual clear error.
        .unwrap_or_else(|| Path::new("/").join(program))
}

/// A command in its own process group that sees only the listed variables.
pub fn command(program: &str, args: &[&str], dir: &Path, env: &[(&str, &OsStr)]) -> Command {
    let mut command = Command::new(full_path(program, env));
    command.args(args).current_dir(dir).env_clear();
    for name in PASSED_ON {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.envs(env.iter().copied()).process_group(0);
    command
}

pub fn run(program: &str, args: &[&str], dir: &Path, limit: Duration) -> io::Result<Output> {
    run_env(program, args, dir, &[], limit)
}

pub fn run_env(
    program: &str,
    args: &[&str],
    dir: &Path,
    env: &[(&str, &OsStr)],
    limit: Duration,
) -> io::Result<Output> {
    run_input(program, args, dir, env, "", limit)
}

/// Gives the program some input, for example a secret that must not be in its arguments.
pub fn run_input(
    program: &str,
    args: &[&str],
    dir: &Path,
    env: &[(&str, &OsStr)],
    input: &str,
    limit: Duration,
) -> io::Result<Output> {
    run_until(program, args, dir, env, input, limit, &|| false)
}

/// The same, but `stop` may end the program and all it started before the limit.
/// It then counts as out of time; whoever told it to stop knows the difference.
pub fn run_until(
    program: &str,
    args: &[&str],
    dir: &Path,
    env: &[(&str, &OsStr)],
    input: &str,
    limit: Duration,
    stop: &dyn Fn() -> bool,
) -> io::Result<Output> {
    let mut child = command(program, args, dir, env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_string();
    // On its own thread, because a program may not read until it has written.
    thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let stdout = collect(child.stdout.take().expect("stdout is piped"));
    let stderr = collect(child.stderr.take().expect("stderr is piped"));

    let start = Instant::now();
    let over = || start.elapsed() > limit || stop();
    let too_much = || stdout.is_full() || stderr.is_full();
    let mut timed_out = false;
    // Wait without reaping, so the group id cannot be reused before the kill.
    while (!stdout.is_finished() || !stderr.is_finished()) && !too_much() {
        if over() {
            timed_out = true;
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let too_much = too_much();
    if timed_out || too_much {
        stdout.end_soon();
        stderr.end_soon();
        kill_all(child.id());
    }
    // A program may close its output and keep running, so the limit applies here too.
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if !timed_out && !too_much && over() {
            timed_out = true;
            kill_all(child.id());
        }
        thread::sleep(Duration::from_millis(20));
    };
    let last = Instant::now() + LAST_WORDS;
    Ok(Output {
        code: if timed_out || too_much {
            None
        } else {
            status.code()
        },
        timed_out,
        too_much,
        signal: status.signal(),
        stdout: stdout.take(last),
        stderr: stderr.take(last),
    })
}

/// What a program has written so far, read on its own thread.
struct Collected {
    text: Arc<Mutex<Text>>,
    thread: thread::JoinHandle<()>,
}

struct Text {
    bytes: Vec<u8>,
    /// How many more bytes are kept. With one more the thread ends and closes the pipe.
    left: usize,
    /// The program reached `MAX_OUTPUT` by itself, not after its end was decided.
    full: bool,
    ending: bool,
}

impl Collected {
    fn text(&self) -> MutexGuard<'_, Text> {
        self.text.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    fn is_full(&self) -> bool {
        self.text().full
    }

    fn end_soon(&self) {
        let mut text = self.text();
        text.left = text.left.min(LAST_BYTES);
        text.ending = true;
    }

    /// Waits for the end of the output, but not longer than `last`, and takes what is there.
    fn take(self, last: Instant) -> String {
        while !self.is_finished() && Instant::now() < last {
            thread::sleep(Duration::from_millis(10));
        }
        let mut text = self.text();
        text.left = 0;
        let bytes = std::mem::take(&mut text.bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

fn collect(mut from: impl Read + Send + 'static) -> Collected {
    let text = Arc::new(Mutex::new(Text {
        bytes: Vec::new(),
        left: MAX_OUTPUT,
        full: false,
        ending: false,
    }));
    let to = text.clone();
    let thread = thread::spawn(move || {
        let mut part = [0; 16 * 1024];
        loop {
            let n = match from.read(&mut part) {
                Ok(0) => return,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            let mut to = to.lock().unwrap_or_else(PoisonError::into_inner);
            // Only a byte more than allowed is too much: the exact amount may be all there is.
            let more = n > to.left;
            let n = n.min(to.left);
            to.bytes.extend_from_slice(&part[..n]);
            to.left -= n;
            if more {
                to.full = !to.ending;
                return;
            }
        }
    });
    Collected { text, thread }
}

/// Kills the group of a program and everything it started that left the group.
/// The program must not be collected yet, so that its id still belongs to it.
fn kill_all(pid: u32) {
    let group = format!("-{pid}");
    // Paused first: a paused program starts nothing new, and as long as a parent is there,
    // its children can be found.
    signal("-STOP", std::slice::from_ref(&group));
    let start = Instant::now();
    let mut family = Family::new(pid);
    let mut paused = HashSet::new();
    // A program may be in the middle of starting another one when it is told to pause, so
    // two looks in a row must find nobody new and everybody paused. One that is still being
    // created after that, on a very busy computer, cannot be found (#515).
    let mut quiet = 0;
    while quiet < 2 && start.elapsed() < LAST_WORDS {
        let new: Vec<String> = (family.look().into_iter())
            .filter(|pid| paused.insert(*pid))
            .map(|pid| pid.to_string())
            .collect();
        if new.is_empty() {
            quiet = if family.paused { quiet + 1 } else { 0 };
            thread::sleep(Duration::from_millis(50));
        } else {
            quiet = 0;
            signal("-STOP", &new);
        }
    }
    let mut all: Vec<String> = paused.iter().map(u32::to_string).collect();
    all.push(group);
    signal("-KILL", &all);
}

fn signal(name: &str, targets: &[String]) {
    let _ = Command::new("/bin/kill")
        .args([name, "--"])
        .args(targets)
        .stderr(Stdio::null())
        .status();
}

/// When a process started, or None when it is gone.
pub fn started(pid: u32) -> Option<String> {
    let out = Command::new("/bin/ps")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let words: Vec<&str> = text.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Remembers every process an agent started, also those that left its group.
/// The start time is kept because process ids are reused.
pub struct Family {
    root: u32,
    seen: HashSet<(u32, String)>,
    /// Whether every living member was paused in the newest look.
    paused: bool,
}

impl Family {
    pub fn new(root: u32) -> Self {
        let mut family = Family {
            root,
            seen: HashSet::new(),
            paused: false,
        };
        family.look();
        family
    }

    /// Adds new members and returns the ids of those still alive.
    pub fn look(&mut self) -> Vec<u32> {
        let Ok(out) = Command::new("/bin/ps")
            .args(["-axo", "pid=,ppid=,pgid=,stat=,lstart="])
            .output()
        else {
            return vec![];
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let mut moving = HashSet::new();
        let all: Vec<(u32, u32, u32, String)> = text
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let mut number = || words.next()?.parse().ok();
                let (pid, parent, group) = (number()?, number()?, number()?);
                // A zombie has already ended and only waits to be collected.
                let state = words.next()?;
                if !state.starts_with('T') {
                    moving.insert(pid);
                }
                let started = words.collect::<Vec<_>>().join(" ");
                (!state.starts_with('Z')).then_some((pid, parent, group, started))
            })
            .collect();
        let mut alive: HashSet<u32> = HashSet::new();
        loop {
            let before = alive.len();
            for (pid, parent, group, started) in &all {
                if *pid == self.root
                    || *group == self.root
                    || alive.contains(parent)
                    || self.seen.contains(&(*pid, started.clone()))
                {
                    alive.insert(*pid);
                    self.seen.insert((*pid, started.clone()));
                }
            }
            if alive.len() == before {
                self.paused = alive.is_disjoint(&moving);
                return alive.into_iter().collect();
            }
        }
    }

    /// Writes the members to a file, so a restart can still find them.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let lines: Vec<String> = self.seen.iter().map(|(p, s)| format!("{p} {s}")).collect();
        let new = path.with_extension("new");
        std::fs::write(&new, lines.join("\n"))?;
        std::fs::rename(new, path)
    }

    /// The members saved by a Conyard that is gone. Only exact start times match.
    pub fn load(path: &Path) -> io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let seen = text.lines().filter_map(|line| {
            let (pid, started) = line.split_once(' ')?;
            Some((pid.parse().ok()?, started.to_string()))
        });
        Ok(Family {
            // No process has this id, so only the saved members count.
            root: u32::MAX,
            seen: seen.collect(),
            paused: false,
        })
    }

    /// Interrupts, terminates, then kills. Returns false if something survived.
    pub fn stop(&mut self, mut child: Option<&mut Child>) -> bool {
        for (name, wait) in [("-INT", 2000), ("-TERM", 2000), ("-KILL", 5000)] {
            let start = Instant::now();
            loop {
                if let Some(child) = &mut child {
                    let _ = child.try_wait();
                }
                let alive = self.look();
                if alive.is_empty() {
                    return true;
                }
                if start.elapsed() > Duration::from_millis(wait) {
                    break;
                }
                if name == "-KILL" || start.elapsed() < Duration::from_millis(50) {
                    let targets: Vec<String> = alive.iter().map(u32::to_string).collect();
                    signal(name, &targets);
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        false
    }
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
    fn a_stop_ends_the_whole_group_before_the_limit() {
        let limit = Duration::from_secs(60);
        // The second one has closed its output, so only the program itself is waited for.
        for script in [
            "sleep 47 & echo $!; : > ready; wait",
            "echo $$; exec >&- 2>&-; : > ready; sleep 47",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let ready = dir.path().join("ready");
            let stop = || ready.exists();
            let start = Instant::now();
            let args = ["-c", script];
            let out = run_until("/bin/sh", &args, dir.path(), &[], "", limit, &stop).unwrap();
            assert!(out.timed_out && out.code.is_none());
            let pid: u32 = out.stdout.trim().parse().unwrap();
            assert!(start.elapsed() < Duration::from_secs(20));
            // A killed child may still be listed for a moment.
            let gone = (0..50).any(|_| {
                thread::sleep(Duration::from_millis(20));
                started(pid).is_none()
            });
            assert!(gone, "{pid} is still there");
        }
    }

    #[test]
    fn programs_are_started_by_their_full_path() {
        let path = OsStr::new("/nonexistent:/usr/bin:/bin");
        let found = full_path("env", &[("PATH", path)]);
        assert_eq!(found, Path::new("/usr/bin/env"));
        assert_eq!(full_path("/bin/sh", &[]), Path::new("/bin/sh"));
        assert!(full_path("no-such-program", &[]).is_absolute());
        assert!(
            run(
                "no-such-program",
                &[],
                Path::new("/"),
                Duration::from_secs(1)
            )
            .is_err()
        );
    }

    #[test]
    fn environment_is_clean() {
        let out = run("/usr/bin/env", &[], Path::new("/"), Duration::from_secs(10)).unwrap();
        assert_eq!(out.code, Some(0));
        assert!(!out.stdout.contains("CARGO"), "{}", out.stdout);
    }

    /// Starts a program in a group of its own that prints its id and keeps the output open.
    const LEFT: &str = "/usr/bin/perl -e '$|=1; setpgrp(0,0); print \"$$\\n\"; sleep 47'";

    fn gone(pid: u32) -> bool {
        (0..50).any(|_| {
            thread::sleep(Duration::from_millis(20));
            started(pid).is_none()
        })
    }

    #[test]
    fn a_program_in_a_group_of_its_own_ends_with_the_time_limit() {
        let start = Instant::now();
        let script = format!("{LEFT} & wait");
        let limit = Duration::from_secs(2);
        let out = run("/bin/sh", &["-c", &script], Path::new("/"), limit).unwrap();
        assert!(out.timed_out && out.code.is_none());
        assert!(start.elapsed() < Duration::from_secs(15));
        let pid: u32 = out.stdout.trim().parse().unwrap();
        assert!(gone(pid), "{pid} is still there");
    }

    #[test]
    fn a_program_nobody_can_find_any_more_does_not_hold_up_the_end() {
        let start = Instant::now();
        // Its parent ends at once, so nothing links it to the program that was started.
        let script = format!("({LEFT} &); echo said; echo wrong >&2");
        let limit = Duration::from_secs(2);
        let out = run("/bin/sh", &["-c", &script], Path::new("/"), limit).unwrap();
        let took = start.elapsed();
        let pid = out.stdout.lines().find_map(|line| line.parse::<u32>().ok());
        signal("-KILL", &[pid.unwrap().to_string()]);
        assert!(out.timed_out && out.code.is_none());
        assert!(took < Duration::from_secs(15), "{took:?}");
        // What was written until then is kept.
        assert!(out.stdout.contains("said") && out.stderr.contains("wrong"));
    }

    #[test]
    fn a_program_that_starts_new_ones_all_the_time_leaves_none_behind() {
        let dir = tempfile::tempdir().unwrap();
        // The program itself leaves the group first, so pausing the group does not reach it.
        // It ends by itself after a while: if it ever escapes, it must not fill the computer.
        // Each child does the same and notes its id before it waits.
        let script = "$|=1; if (fork) { wait; exit } setpgrp(0,0); for (1..300) { if (!fork) { setpgrp(0,0); open F, '>>', 'ids'; \
                      syswrite F, \"$$\\n\"; close F; sleep 15; exit } select undef,undef,undef,0.01 }";
        let limit = Duration::from_secs(1);
        let out = run("/usr/bin/perl", &["-e", script], dir.path(), limit).unwrap();
        assert!(out.timed_out);
        let ids = std::fs::read_to_string(dir.path().join("ids")).unwrap();
        let ids: Vec<u32> = ids.lines().map(|id| id.parse().unwrap()).collect();
        assert!(ids.len() > 5, "{ids:?}");
        let left: Vec<u32> = ids.into_iter().filter(|id| !gone(*id)).collect();
        let targets: Vec<String> = left.iter().map(u32::to_string).collect();
        signal("-KILL", &targets);
        // The one that was being created at that moment may be missed. If the program itself
        // had been missed, it would still be starting more.
        assert!(left.len() <= 1, "{left:?} are still there");
    }

    #[test]
    fn output_without_end_is_cut_off_after_the_limit() {
        let (stream, mut to) = io::pipe().unwrap();
        let out = collect(stream);
        to.write_all(b"first ").unwrap();
        out.end_soon();
        // Writing fails once the reader has closed its end.
        let part = [b'x'; 64 * 1024];
        let written = (0..1000)
            .take_while(|_| to.write_all(&part).is_ok())
            .count();
        assert!(written < 1000);
        let text = out.take(Instant::now() + Duration::from_secs(10));
        assert!(text.starts_with("first x"));
        assert!((LAST_BYTES..=LAST_BYTES + 6).contains(&text.len()));
    }

    #[test]
    fn a_program_that_writes_without_end_is_stopped_long_before_the_time_limit() {
        let start = Instant::now();
        let limit = Duration::from_secs(120);
        for to in ["", " >&2"] {
            // The program itself goes on after its output is closed.
            let script = format!("trap '' PIPE; echo first{to}; yes{to}; sleep 47");
            let out = run("/bin/sh", &["-c", &script], Path::new("/"), limit).unwrap();
            assert!(out.too_much && !out.timed_out && out.code.is_none());
            let text = if to.is_empty() {
                out.stdout
            } else {
                out.stderr
            };
            assert!(text.starts_with("first\ny\n"));
            assert_eq!(text.len(), MAX_OUTPUT);
        }
        assert!(start.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_large_output_up_to_the_limit_is_complete() {
        let limit = Duration::from_secs(60);
        for (size, code, too_much) in [
            (20_000_000, Some(3), false),
            (MAX_OUTPUT, Some(3), false),
            (MAX_OUTPUT + 1, None, true),
        ] {
            let script = format!("head -c {size} /dev/zero | tr '\\0' x; exit 3");
            let out = run("/bin/sh", &["-c", &script], Path::new("/"), limit).unwrap();
            assert_eq!((out.code, out.too_much), (code, too_much), "{size}");
            assert_eq!(out.stdout.len(), size.min(MAX_OUTPUT));
        }
    }
}
