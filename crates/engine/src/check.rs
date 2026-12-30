//! Runs a project's checks in the offline lock, and answers `conyard-check`.

use crate::{
    check_mcp,
    lock::{self, Lock},
    process,
    project::{Config, TestFormat},
    slots::Slots,
    workspace::remove,
};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    Pass,
    Fail,
    Skip,
    /// The name was printed but its result could not be read.
    Unknown,
}

pub type Tests = BTreeMap<String, Status>;

#[derive(Debug, Clone)]
pub struct Report {
    pub passed: bool,
    pub tests: Tests,
    pub output: String,
    pub ms: u128,
    /// Why the printed results cannot be believed.
    pub doubt: Option<String>,
    pub steps: Vec<Step>,
    /// Files of the project that something touched while the checks ran.
    pub touched: Vec<String>,
}

/// One command of the checks.
#[derive(Debug, Clone)]
pub struct Step {
    pub command: String,
    pub passed: bool,
    pub ended: String,
    pub output: String,
}

/// What may be told in public about a run: the approved commands, how each one ended and how many
/// tests passed. Never a line of their output, because code under test can print anything.
pub fn facts(report: &Report) -> Vec<String> {
    let mut facts: Vec<String> = (report.steps.iter())
        .map(|s| format!("$ {} [{}]", s.command, s.ended))
        .collect();
    let passed = report.tests.values().filter(|s| **s == Status::Pass);
    match passed.count() {
        0 => {}
        1 => facts.push("1 test passed".into()),
        n => facts.push(format!("{n} tests passed")),
    }
    facts
}

impl Report {
    /// What an agent needs to repair its work: first which checks failed, then their output.
    /// The end of the full log is not enough, because later checks may pass and hide it.
    pub fn brief(&self, max: usize) -> String {
        let failed: Vec<&Step> = self.steps.iter().filter(|s| !s.passed).collect();
        let mut text = if failed.is_empty() {
            "All checks passed.\n".to_string()
        } else {
            format!("{} of {} checks FAILED.\n", failed.len(), self.steps.len())
        };
        for step in &self.steps {
            let word = if step.passed { "passed" } else { "FAILED" };
            text += &format!("- {word}: {} [{}]\n", step.command, step.ended);
        }
        let room = max.saturating_sub(text.len()) / failed.len().max(1);
        // When all is well, the last check shows that new tests really ran.
        let shown = if failed.is_empty() {
            self.steps.iter().next_back().into_iter().collect()
        } else {
            failed
        };
        for step in shown {
            text += &format!(
                "\n$ {}\n{}\n",
                step.command,
                tail(step.output.trim_end(), room)
            );
        }
        text
    }
}

/// The offline lock that checks and tidy commands share. `tmp` is emptied first.
fn check_lock(home: &Path, files: &Path, tmp: &Path) -> Result<Lock, String> {
    remove(tmp)?;
    fs::create_dir(tmp).map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
    Ok(Lock {
        kind: lock::Kind::Check,
        home: home.into(),
        work: files.into(),
        tmp: tmp.into(),
        bin: tmp.into(),
        program: "/usr/bin/true".into(),
    })
}

/// Runs one command in `lock` with the same clean environment and time limit as the checks.
fn command(command: &str, lock: &Lock, timeout_s: u64) -> Result<Step, String> {
    // One stream keeps names, results and errors in order.
    let script = format!("exec 2>&1\n{command}");
    let args = lock.wrap(&["/bin/sh", "-c", &script]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = process::run_env(
        lock::SANDBOX,
        &args,
        &lock.work,
        &[
            ("TMPDIR", lock.tmp.as_os_str()),
            ("CI", OsStr::new("1")),
            // The lock hides the user's git settings, and git stops when it cannot read them.
            ("GIT_CONFIG_GLOBAL", OsStr::new("/dev/null")),
        ],
        Duration::from_secs(timeout_s),
    )
    .map_err(|e| format!("cannot start a check: {e}"))?;
    let ended = match out.code {
        Some(code) => format!("exit code {code}"),
        None if out.too_much => format!(
            "stopped, because it wrote more than {} MB",
            process::MAX_OUTPUT >> 20
        ),
        None if out.timed_out => format!("stopped after {timeout_s} s"),
        None => "ended by a signal".into(),
    };
    Ok(Step {
        command: command.to_string(),
        passed: out.code == Some(0),
        ended,
        output: out.stdout,
    })
}

/// Runs tidy commands in the offline check lock. `Ok(Some(text))` describes the failed one.
pub fn tidy(
    config: &Config,
    home: &Path,
    files: &Path,
    tmp: &Path,
) -> Result<Option<String>, String> {
    if config.fix.is_empty() {
        return Ok(None);
    }
    let lock = check_lock(home, files, tmp)?;
    for name in &config.fix {
        let step = command(name, &lock, config.timeout_s)?;
        if !step.passed {
            return Ok(Some(format!(
                "$ {}\n{}\n[{}]\n",
                step.command,
                tail(step.output.trim_end(), 2000),
                step.ended
            )));
        }
    }
    Ok(None)
}

/// Runs every check on `files`. `tmp` is emptied first. Waiting for a place comes before the
/// time limit of each check starts.
pub fn run(
    config: &Config,
    home: &Path,
    files: &Path,
    tmp: &Path,
    slots: &Slots,
) -> Result<Report, String> {
    let _place = slots.take()?;
    let lock = check_lock(home, files, tmp)?;
    let start = Instant::now();
    let before = stamps(files);
    let mut report = Report {
        passed: true,
        tests: Tests::new(),
        output: String::new(),
        ms: 0,
        doubt: None,
        steps: Vec::new(),
        touched: Vec::new(),
    };
    for name in config.setup.iter().chain(&config.checks) {
        let mut step = command(name, &lock, config.timeout_s)?;
        report.passed &= step.passed;
        report.output += &format!(
            "$ {}\n{}\n[{}]\n",
            step.command,
            step.output.trim_end(),
            step.ended
        );
        if config.test_format != TestFormat::None {
            for (name, status) in parse_tests(&step.output) {
                add(&mut report.tests, name, status);
            }
            if step.passed
                && let Some(doubt) = doubt(&step.output)
            {
                report.passed = false;
                step.passed = false;
                step.output += &format!("\n[{doubt}]\n");
                report.output += &format!("[{doubt}]\n");
                report.doubt = Some(doubt);
            }
        }
        report.steps.push(step);
    }
    report.ms = start.elapsed().as_millis();
    report.touched = touched(&before, &stamps(files));
    Ok(report)
}

type Stamps = BTreeMap<PathBuf, (u64, i64, i64)>;

/// The number of each file and when the system last saw it change. A program can set the time
/// of a file back, but not this one, so writing the old content again shows too. What cannot
/// be read, or is gone meanwhile, is left out: when it was there before, that shows as well.
fn stamps(files: &Path) -> Stamps {
    fn walk(dir: &Path, root: &Path, found: &mut Stamps) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            // About a link itself, never what it points to.
            let Ok(about) = fs::symlink_metadata(&path) else {
                continue;
            };
            if about.is_dir() {
                walk(&path, root, found);
            } else {
                let name = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                found.insert(name, (about.ino(), about.ctime(), about.ctime_nsec()));
            }
        }
    }
    let mut found = Stamps::new();
    walk(files, files, &mut found);
    found
}

/// The files of `before` that are not exactly the same any more.
fn touched(before: &Stamps, after: &Stamps) -> Vec<String> {
    (before.iter())
        .filter(|(path, stamp)| after.get(*path) != Some(stamp))
        .map(|(path, _)| path.display().to_string())
        .collect()
}

/// The same name twice keeps the worse result.
fn add(tests: &mut Tests, name: String, status: Status) {
    let slot = tests.entry(name).or_insert(status);
    if status != Status::Pass && *slot != Status::Fail {
        *slot = status;
    }
}

/// Reads test names and results as printed by unittest -v, pytest -v and cargo test.
fn read_results(output: &str) -> Vec<(String, Status)> {
    let mut tests = Vec::new();
    let mut suite = String::new();
    // A unittest name on its own line, followed by its description.
    let mut described: Option<String> = None;
    // A name whose result comes later, because the test printed something first.
    let mut waiting: Option<String> = None;
    for line in output.lines() {
        let text = line.trim();
        if let Some(rest) = text.strip_prefix("Running ")
            && let Some((name, _)) = rest.rsplit_once(" (")
        {
            suite = format!("{name}: ");
            continue;
        }
        if let Some(name) = text.strip_prefix("Doc-tests ") {
            suite = format!("doc {name}: ");
            continue;
        }
        if let Some((name, status)) = pytest_line(text) {
            tests.push((name, status));
            continue;
        }
        if let Some((head, tail)) = text
            .split_once(" ... ")
            .or(text.strip_suffix(" ...").map(|head| (head, "")))
        {
            let name = if let Some(name) = head.strip_prefix("test ") {
                Some(format!("{suite}{}", without_line_number(name)))
            } else if is_unittest_name(head) {
                Some(head.to_string())
            } else {
                described.take()
            };
            if let Some(name) = name {
                if let Some(old) = waiting.take() {
                    tests.push((old, Status::Unknown));
                }
                match status_at_start(tail).or_else(|| status_at_end(tail)) {
                    Some(status) => tests.push((name, status)),
                    None => waiting = Some(name),
                }
                described = None;
                continue;
            }
        }
        if waiting.is_some()
            && let Some(status) = status_at_start(text).or_else(|| status_at_end(text))
        {
            tests.push((waiting.take().expect("checked above"), status));
            continue;
        }
        described = is_unittest_name(text)
            .then(|| text.to_string())
            .or(described);
    }
    if let Some(name) = waiting {
        tests.push((name, Status::Unknown));
    }
    tests
}

pub fn parse_tests(output: &str) -> Tests {
    let mut tests = Tests::new();
    for (name, status) in read_results(output) {
        add(&mut tests, name, status);
    }
    tests
}

/// How many tests the runner itself says it ran. None when it printed no summary.
fn summary(output: &str) -> Option<usize> {
    let mut total = None;
    for line in output.lines() {
        let line = line.trim();
        let count = if let Some(rest) = line.strip_prefix("Ran ") {
            // unittest: Ran 3 tests in 0.001s
            rest.contains(" in ").then(|| first_number(rest)).flatten()
        } else if let Some(rest) = line.strip_prefix("test result: ") {
            // cargo: test result: ok. 3 passed; 0 failed; ...
            rest.split_once(". ").and_then(|(_, r)| first_number(r))
        } else if line.starts_with("==") && line.contains(" in ") {
            // pytest: ===== 1 failed, 3 passed in 0.01s =====
            line.trim_matches(['=', ' '])
                .split(", ")
                .find(|part| part.contains(" passed"))
                .and_then(first_number)
        } else {
            None
        };
        if let Some(count) = count {
            total = Some(total.unwrap_or(0) + count);
        }
    }
    total
}

fn first_number(text: &str) -> Option<usize> {
    text.split_whitespace().next()?.parse().ok()
}

/// Code under test can print result lines of its own and quit before any test runs.
/// A runner that really finished also prints a summary that fits.
fn doubt(output: &str) -> Option<String> {
    let results = read_results(output);
    let passed = results.iter().filter(|r| r.1 == Status::Pass).count();
    if passed == 0 {
        return None;
    }
    match summary(output) {
        None => Some("the test runner stopped before its own summary".into()),
        Some(ran) if passed > ran => Some(format!(
            "{passed} tests are shown as passed, but the test runner counted only {ran}"
        )),
        Some(_) => None,
    }
}

/// `test_name (module.Class.test_name)`
fn is_unittest_name(text: &str) -> bool {
    let Some((name, rest)) = text.split_once(" (") else {
        return false;
    };
    !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && rest.contains('.')
        && rest.ends_with(')')
}

/// Doc tests carry a line number, which moves when the file is edited.
fn without_line_number(name: &str) -> &str {
    name.split_once(" (line ").map_or(name, |(head, _)| head)
}

fn pytest_line(text: &str) -> Option<(String, Status)> {
    let (name, rest) = text.split_once(' ')?;
    let status = match rest.split_whitespace().next()? {
        // A strict XPASS is printed as FAILED.
        "PASSED" | "XPASS" => Status::Pass,
        "FAILED" | "ERROR" => Status::Fail,
        "SKIPPED" | "XFAIL" => Status::Skip,
        _ => return None,
    };
    name.contains("::").then(|| (name.to_string(), status))
}

const WORDS: [(&str, Status); 8] = [
    ("ok", Status::Pass),
    ("FAILED", Status::Fail),
    ("FAIL", Status::Fail),
    ("ERROR", Status::Fail),
    ("unexpected success", Status::Fail),
    ("skipped", Status::Skip),
    ("ignored", Status::Skip),
    ("expected failure", Status::Skip),
];

fn status_at_start(text: &str) -> Option<Status> {
    WORDS.iter().find_map(|(word, status)| {
        let rest = text.strip_prefix(word)?;
        let ends = rest.is_empty()
            || (*status == Status::Skip && rest.starts_with([' ', ',']))
            || rest.starts_with(" <"); // cargo's time report
        ends.then_some(*status)
    })
}

fn status_at_end(text: &str) -> Option<Status> {
    let found = WORDS.iter().find(|(word, _)| text.ends_with(word));
    found.map(|(_, status)| *status)
}

/// What the baseline proved must still hold.
pub fn compare(before: &Tests, after: &Tests) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, old) in before {
        let problem = match (old, after.get(name)) {
            (_, None) => "disappeared",
            (_, Some(Status::Fail)) => "now fails",
            (Status::Pass, Some(Status::Skip)) => "is now skipped",
            (Status::Pass, Some(Status::Unknown)) => "no longer shows a result",
            _ => continue,
        };
        problems.push(format!("{name} {problem}"));
    }
    problems
}

pub const NAME: &str = "conyard-check";
const SOCKET: &str = "CONYARD_SOCKET";

/// Answers the agent's checks while `work` runs.
pub fn serve<T>(
    socket: &Path,
    answer: impl Fn() -> Result<Report, String> + Send,
    work: impl FnOnce() -> T,
) -> Result<T, String> {
    remove(socket)?;
    let listener =
        UnixListener::bind(socket).map_err(|e| format!("cannot open the socket: {e}"))?;
    // Its folder is closed to other accounts already; this is the second door.
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let done = &AtomicBool::new(false);
    Ok(thread::scope(|s| {
        s.spawn(move || {
            while !done.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let (code, text) = match answer() {
                            Ok(r) => (i32::from(!r.passed), r.brief(8000)),
                            Err(e) => (2, format!("The checks could not run: {e}")),
                        };
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.write_all(format!("{code}\n{text}\n").as_bytes());
                    }
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            }
        });
        let result = work();
        done.store(true, Ordering::Relaxed);
        result
    }))
}

/// The agent's side: the one command it may run. With `check_mcp::ARGUMENT` it is a small
/// server with the check as its one tool, for programs that then need no shell.
pub fn client() -> i32 {
    let given: Vec<String> = std::env::args().skip(1).collect();
    if given == [check_mcp::ARGUMENT] {
        let ask = || {
            let (code, text) = ask_conyard()?;
            // Everything but 0 and 1 means that the checks did not run.
            match code {
                0 | 1 => Ok((code == 0, text)),
                _ => Err(text),
            }
        };
        let done = check_mcp::serve(io::stdin().lock(), io::stdout().lock(), ask);
        return if done.is_ok() { 0 } else { 2 };
    }
    if !given.is_empty() {
        eprintln!("{NAME} takes no arguments");
        return 2;
    }
    match ask_conyard() {
        Ok((code, output)) => {
            print!("{output}");
            code
        }
        Err(why) => {
            eprintln!("{why}");
            2
        }
    }
}

/// Lets Conyard run the checks. The number is 0 when they passed and 1 when not.
fn ask_conyard() -> Result<(i32, String), String> {
    let ask = || -> io::Result<String> {
        let path = std::env::var_os(SOCKET).ok_or(io::ErrorKind::NotFound)?;
        let mut text = String::new();
        UnixStream::connect(path)?.read_to_string(&mut text)?;
        Ok(text)
    };
    let text = ask().map_err(|e| format!("cannot reach Conyard: {e}"))?;
    let (code, output) = text.split_once('\n').unwrap_or(("2", ""));
    Ok((code.parse().unwrap_or(2), output.into()))
}

pub fn socket_env(socket: &Path) -> (&'static str, PathBuf) {
    (SOCKET, socket.into())
}

/// The end of a text, cut at a line.
pub fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let from = text.ceil_char_boundary(text.len() - max);
    let cut = text[from..].split_once('\n').map_or("", |(_, rest)| rest);
    format!("[start left out]\n{cut}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use Status::*;

    fn parsed(text: &str) -> Vec<(String, Status)> {
        parse_tests(text).into_iter().collect()
    }

    #[test]
    fn tidy_does_nothing_without_fix_commands() {
        let config: Config = toml::from_str("checks=['true']\ntest_format='none'\n").unwrap();
        let at = Path::new("/nonexistent-for-tidy");
        assert_eq!(tidy(&config, at, at, at).unwrap(), None);
    }

    #[test]
    fn reads_unittest() {
        let text = "test_a (m.C.test_a) ... ok\n\
            test_b (m.C.test_b)\nWhat it does ... FAIL\n\
            test_c (m.C.test_c) ... some log\nmore\nok\n\
            test_d (m.C.test_d) ... skipped 'no camera'\n\
            test_e (m.C.test_e) ... never ends\n";
        let statuses: Vec<_> = parsed(text).into_iter().map(|t| t.1).collect();
        assert_eq!(statuses, [Pass, Fail, Pass, Skip, Unknown]);
    }

    #[test]
    fn reads_cargo_and_pytest() {
        let text = "     Running unittests src/lib.rs (target/debug/deps/x-1f)\n\
            test a::b ... ok\ntest a::c ... ignored, slow\n   Doc-tests x\n\
            test src/lib.rs - f (line 3) ... FAILED\n\
            tests/t.py::test_z PASSED   [ 50%]\n";
        assert_eq!(
            parsed(text),
            [
                ("doc x: src/lib.rs - f".into(), Fail),
                ("tests/t.py::test_z".into(), Pass),
                ("unittests src/lib.rs: a::b".into(), Pass),
                ("unittests src/lib.rs: a::c".into(), Skip),
            ]
        );
    }

    #[test]
    fn public_facts_hold_no_line_of_the_output() {
        let step = |command: &str, output: &str| Step {
            command: command.into(),
            passed: true,
            ended: "exit code 0".into(),
            output: output.into(),
        };
        let mut report = Report {
            passed: true,
            tests: Tests::from([("a".into(), Status::Pass), ("b".into(), Status::Skip)]),
            output: "== secret".into(),
            ms: 0,
            doubt: None,
            touched: Vec::new(),
            steps: vec![
                step("fmt", ""),
                step("test", "== secret\n$ secret\nRan secret"),
            ],
        };
        let told = [
            "$ fmt [exit code 0]",
            "$ test [exit code 0]",
            "1 test passed",
        ];
        assert_eq!(facts(&report), told);
        report.tests.insert("c".into(), Status::Pass);
        assert_eq!(facts(&report)[2], "2 tests passed");
    }

    #[test]
    fn a_file_that_was_written_back_still_counts_as_touched() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        fs::create_dir(path("tests")).unwrap();
        for name in ["same", "tests/back", "gone", "swapped"] {
            fs::write(path(name), "text").unwrap();
        }
        let before = stamps(dir.path());
        assert_eq!(before.len(), 4);
        let old = fs::metadata(path("tests/back"))
            .unwrap()
            .modified()
            .unwrap();
        let file = fs::File::create(path("tests/back")).unwrap();
        (&file).write_all(b"text").unwrap();
        file.set_modified(old).unwrap();
        fs::remove_file(path("gone")).unwrap();
        fs::write(path("new"), "text").unwrap();
        fs::rename(path("new"), path("swapped")).unwrap();
        fs::read(path("same")).unwrap();
        let found = touched(&before, &stamps(dir.path()));
        assert_eq!(found, ["gone", "swapped", "tests/back"]);
        // A folder that is gone or cannot be read is no error.
        assert!(stamps(&path("nowhere")).is_empty());
    }

    #[test]
    fn an_early_failure_is_shown_first() {
        let step = |command: &str, passed: bool, output: &str| Step {
            command: command.into(),
            passed,
            ended: format!("exit code {}", i32::from(!passed)),
            output: output.into(),
        };
        let mut report = Report {
            passed: false,
            tests: Tests::new(),
            output: String::new(),
            ms: 0,
            doubt: None,
            touched: Vec::new(),
            steps: vec![
                step("fmt", false, "Diff in a.rs"),
                step("test", true, &"fine\n".repeat(5000)),
            ],
        };
        let text = report.brief(2000);
        assert!(
            text.starts_with("1 of 2 checks FAILED.\n- FAILED: fmt"),
            "{text}"
        );
        assert!(text.contains("Diff in a.rs") && !text.contains("fine"));
        report.steps[0].output = "long\n".repeat(5000);
        assert!(report.brief(2000).len() < 2200);
        report.steps.remove(0);
        assert!(report.brief(2000).starts_with("All checks passed."));
    }

    #[test]
    fn printed_results_need_a_fitting_summary() {
        let line = "test_a (m.C.test_a) ... ok\n";
        assert!(doubt(line).unwrap().contains("summary"));
        assert_eq!(
            doubt(&format!("{line}\nRan 1 test in 0.001s\n\nOK\n")),
            None
        );
        let two = format!("{line}test_b (m.C.test_b) ... ok\nRan 1 test in 0.001s\n");
        assert!(doubt(&two).unwrap().contains("counted only 1"));

        let cargo = "test a ... ok\n";
        assert!(doubt(cargo).is_some());
        let end = "test result: ok. 1 passed; 0 failed; 0 ignored\n";
        assert_eq!(doubt(&format!("{cargo}{end}test b ... ok\n{end}")), None);

        let pytest = "t.py::test_a PASSED [100%]\n";
        assert!(doubt(pytest).is_some());
        assert_eq!(
            doubt(&format!("{pytest}==== 1 passed in 0.01s ====\n")),
            None
        );
        assert_eq!(doubt("no tests here"), None);
    }

    #[test]
    fn two_new_tests_do_not_replace_an_old_one() {
        let before = parse_tests("test_a (m.C.test_a) ... ok\n");
        let after = parse_tests("test_b (m.C.test_b) ... ok\ntest_c (m.C.test_c) ... ok\n");
        assert_eq!(
            compare(&before, &after),
            ["test_a (m.C.test_a) disappeared"]
        );
        let skipped = parse_tests("test_a (m.C.test_a) ... skipped 'x'\n");
        assert_eq!(compare(&before, &skipped).len(), 1);
        assert!(compare(&before, &before).is_empty());
    }

    #[test]
    fn repeated_test_names_keep_the_worse_result() {
        let mut tests = Tests::new();
        add(&mut tests, "test_a".into(), Pass);
        add(&mut tests, "test_a".into(), Fail);
        assert_eq!(tests["test_a"], Fail);

        tests.clear();
        add(&mut tests, "test_a".into(), Fail);
        add(&mut tests, "test_a".into(), Pass);
        assert_eq!(tests["test_a"], Fail);

        tests.clear();
        add(&mut tests, "test_a".into(), Pass);
        add(&mut tests, "test_a".into(), Skip);
        assert_eq!(tests["test_a"], Skip);
    }

    #[test]
    fn tail_cuts_at_a_line_start() {
        assert_eq!(tail("short\ntext", 100), "short\ntext");

        let text = "first\nsecond\nthird\nfourth\nfifth";
        let result = tail(text, 10);
        assert!(result.starts_with("[start left out]\n"));
        assert!(result.ends_with("fifth"));
        let body = result.strip_prefix("[start left out]\n").unwrap();
        assert!(text.ends_with(body));
        assert_eq!(text.as_bytes()[text.len() - body.len() - 1], b'\n');
    }

    #[test]
    fn tail_handles_multibyte_characters() {
        let text = "αβγδ\nläst lïne 😀";
        // Byte 5 of the text falls inside γ, so the cut must move to a char boundary.
        assert_eq!(tail(text, 20), "[start left out]\nläst lïne 😀");
        for max in 0..=text.len() {
            let _ = tail(text, max);
        }
    }
}
