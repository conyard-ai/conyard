//! Proves a result with Conyard's own checks (PLAN section 8).
//! Nothing the agent said is used here: only the changed files and exit codes.

use crate::{
    check::{self, Report, Status},
    intake::{Contract, TaskKind},
    project::{Config, TestFormat, globs},
    secrets::Secrets,
    slots::Slots,
    workspace::{Change, Workspace, link_stays_inside},
};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub struct Verifier<'a> {
    pub ws: &'a Workspace,
    pub config: &'a Config,
    pub contract: &'a Contract,
    pub home: &'a Path,
    pub baseline: &'a Report,
    /// Where the patch and check output are kept.
    pub run_dir: &'a Path,
    /// The login the agent was lent.
    pub secrets: &'a Secrets,
    /// The places in which checks may run.
    pub slots: &'a Slots<'a>,
}

pub enum Verdict {
    Accepted(Accepted),
    /// The reason, and check output that may help to repair it.
    Rejected(String, String),
}

pub struct Accepted {
    pub changes: Vec<Change>,
    pub report: Report,
    pub flags: Vec<String>,
    /// What the new tests do on the old code. None when nobody asked, as for documents.
    pub without_change: Option<WithoutChange>,
}

/// What happens to the new tests when the change is taken back and they stay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WithoutChange {
    NoNewTest,
    /// At least one ran and failed, twice, so it checks what the change does.
    Fail,
    /// The same tests on the same old code gave two different results.
    Unsteady,
    /// They cannot even run, for example because a new function is missing.
    CannotRun,
    Pass,
}

impl WithoutChange {
    /// The word kept in `result.json`.
    pub fn word(self) -> &'static str {
        match self {
            Self::NoNewTest => "no new test",
            Self::Fail => "fail",
            Self::Unsteady => "unsteady",
            Self::CannotRun => "cannot run",
            Self::Pass => "pass",
        }
    }

    fn of(report: &Report, new_tests: &[&String]) -> Self {
        let results: Vec<_> = new_tests.iter().map(|t| report.tests.get(*t)).collect();
        if results.is_empty() {
            Self::NoNewTest
        } else if results.contains(&Some(&Status::Fail)) {
            Self::Fail
        } else if results.iter().all(|r| *r == Some(&Status::Pass)) {
            Self::Pass
        } else {
            Self::CannotRun
        }
    }

    /// A failure counts only when one and the same test failed both times.
    fn confirmed(self, first: &Report, again: &Report, new_tests: &[&String]) -> Self {
        let failed = |r: &Report, t: &String| r.tests.get(t) == Some(&Status::Fail);
        if new_tests
            .iter()
            .any(|t| failed(first, t) && failed(again, t))
        {
            self
        } else {
            Self::Unsteady
        }
    }
}

fn no(reason: impl Into<String>) -> Result<Verdict, String> {
    Ok(Verdict::Rejected(reason.into(), String::new()))
}

/// Why the change is too long to be read, if it is. Tests have a limit of their own when the
/// project sets one. Tests inside a code file count as code: a file is one or the other.
fn too_long(config: &Config, changes: &[Change], is_test: impl Fn(&str) -> bool) -> Option<String> {
    let (mut code, mut tests) = (0, 0);
    for c in changes {
        let apart = config.max_test_lines.is_some() && is_test(&c.path);
        *(if apart { &mut tests } else { &mut code }) += c.added + c.removed;
    }
    let max = config.max_diff_lines;
    if code > max {
        let what = match config.max_test_lines {
            Some(_) => "lines without its tests",
            None => "lines",
        };
        return Some(format!("the change has {code} {what}, the limit is {max}"));
    }
    let max = config.max_test_lines.filter(|max| tests > *max)?;
    Some(format!(
        "the tests of the change have {tests} lines, the limit is {max}"
    ))
}

impl Verifier<'_> {
    pub fn patch(&self) -> PathBuf {
        self.run_dir.join(crate::run::PATCH)
    }

    /// An error means Conyard itself could not check, not that the work is bad.
    pub fn verify(&self) -> Result<Verdict, String> {
        // Tidy before collecting, so its edits are part of the patch and face every rule.
        if let Some(text) = check::tidy(
            self.config,
            self.home,
            &self.ws.files,
            &self.ws.root.join("tidy-tmp"),
        )? {
            return Ok(Verdict::Rejected("the tidy command failed".into(), text));
        }
        let changes = match self.ws.collect(&self.patch()) {
            Ok(changes) => changes,
            Err(e) => return no(e),
        };
        if changes.is_empty() {
            return no("the agent changed nothing");
        }
        // Before anything else, because later steps keep and show parts of the change.
        if self.gives_login_away(&changes)? {
            let _ = fs::remove_file(self.patch());
            return no("the change contains the login of the agent. Take it out everywhere");
        }
        if let Some(reason) = self.forbidden(&changes)? {
            return no(reason);
        }

        let files = self.ws.fresh(Some(&self.patch()))?;
        let report = self.check(&files, "result")?;
        if let Some(doubt) = &report.doubt {
            return Ok(Verdict::Rejected(doubt.clone(), report.brief(6000)));
        }
        if !report.passed {
            return Ok(Verdict::Rejected(
                "the checks fail".into(),
                report.brief(6000),
            ));
        }
        if let Some(reason) = self.forged()? {
            return no(reason);
        }
        let lost = check::compare(&self.baseline.tests, &report.tests);
        if !lost.is_empty() {
            return no(format!("existing tests changed: {}", lost.join("; ")));
        }
        // Checks of some projects write into their own files. Then the untouched code does it too.
        let (locks, touched): (Vec<&str>, Vec<&str>) = (report.touched.iter())
            .filter(|path| !self.baseline.touched.contains(path))
            .map(String::as_str)
            .partition(|path| is_lock_file(path));
        if !touched.is_empty() {
            return no(format!(
                "files of the project changed while the checks ran: {}",
                touched.join(", ")
            ));
        }

        let new_tests: Vec<&String> = report
            .tests
            .iter()
            .filter(|(name, s)| **s == Status::Pass && !self.baseline.tests.contains_key(*name))
            .map(|(name, _)| name)
            .collect();
        let mut flags = self.flags(&changes)?;
        for path in locks {
            flags.push(format!("the checks had to update {path}"));
        }
        if self.contract.bug
            && let Some((reason, output)) = self.bug_not_proven(&changes, &new_tests)?
        {
            return Ok(Verdict::Rejected(reason, output));
        }
        // Names are needed to tell the new tests apart. For a bug fix it is proven above.
        let mut without_change = None;
        if self.contract.kind == TaskKind::Code && !self.baseline.tests.is_empty() {
            let found = if self.contract.bug {
                WithoutChange::Fail
            } else {
                // This only informs, so its trouble must not stop good work.
                self.without_change(&changes, &new_tests)
                    .unwrap_or_else(|e| {
                        flags.push(format!("the new tests could not run on the old code: {e}"));
                        WithoutChange::CannotRun
                    })
            };
            if found == WithoutChange::Pass {
                flags.push("the new tests also pass without the change".into());
            }
            if found == WithoutChange::Unsteady {
                flags.push("a new test gives different results on the same code".into());
            }
            without_change = Some(found);
        }
        if self.contract.kind == TaskKind::Tests {
            if new_tests.is_empty() {
                return no("no new test ran and passed");
            }
            match &self.contract.break_with {
                Some(_) => {
                    if let Some(reason) = self.break_not_caught(&new_tests)? {
                        return no(reason);
                    }
                }
                None => flags.push("test strength not proven: the task names no `break`".into()),
            }
        }
        if self.baseline.tests.is_empty() {
            flags.push("test names cannot be read here, so they were not compared".into());
        }
        Ok(Verdict::Accepted(Accepted {
            changes,
            report,
            flags,
            without_change,
        }))
    }

    fn check(&self, files: &Path, name: &str) -> Result<Report, String> {
        let tmp = self.ws.root.join("check-tmp");
        let report = check::run(self.config, self.home, files, &tmp, self.slots)?;
        let _ = fs::write(
            self.run_dir.join(format!("check-{name}.log")),
            &report.output,
        );
        Ok(report)
    }

    /// Runs the checks once more with a test that must fail. If they still pass, the
    /// printed results are not real. Python only: there one forged exit hides every test,
    /// while cargo runs each test program by itself.
    fn forged(&self) -> Result<Option<String>, String> {
        let python = matches!(
            self.config.test_format,
            TestFormat::Unittest | TestFormat::Pytest
        );
        let Some(folder) = self.config.tests.iter().find_map(|t| test_folder(t)) else {
            return Ok(None);
        };
        if !python {
            return Ok(None);
        }
        let name = format!("test_planted_{}", random()?);
        let still_passes = |files: &Path, log: &str| -> Result<bool, String> {
            let dir = files.join(folder);
            // A link here could lead the write out of the copy.
            if !dir.canonicalize().is_ok_and(|d| d.starts_with(files)) {
                return Ok(false);
            }
            let test = format!(
                "import unittest\n\n\nclass Planted(unittest.TestCase):\n    def {name}(self):\n        self.fail('planted')\n"
            );
            fs::write(dir.join(format!("{name}.py")), test).map_err(|e| e.to_string())?;
            Ok(self.check(files, log)?.passed)
        };
        if !still_passes(&self.ws.fresh(Some(&self.patch()))?, "planted")? {
            return Ok(None);
        }
        // Perhaps these checks never look into this folder. The old code tells.
        if still_passes(&self.ws.fresh(None)?, "planted-old")? {
            return Ok(None);
        }
        Ok(Some(
            "the checks pass even with a planted test that must fail, so their output is forged"
                .into(),
        ))
    }

    /// Keeps the work of an attempt that did not finish, unless it holds the lent login.
    pub fn keep_unfinished(&self) {
        let safe = self
            .ws
            .collect(&self.patch())
            .and_then(|changes| self.gives_login_away(&changes));
        if safe != Ok(false) {
            let _ = fs::remove_file(self.patch());
        }
    }

    fn gives_login_away(&self, changes: &[Change]) -> Result<bool, String> {
        for c in changes {
            // A deleted file and a nested repository have no content of their own here.
            let has_text = !matches!(c.new_mode.as_str(), "000000" | "160000");
            if self.secrets.found_in(&c.path)
                || has_text && self.secrets.found_in(&self.ws.blob(&c.new_blob)?)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn forbidden(&self, changes: &[Change]) -> Result<Option<String>, String> {
        let allowed = globs(&self.contract.paths)?;
        let tests = globs(&self.config.tests)?;
        let mut protected = self.config.protected.clone();
        protected.push(".conyard/**".into());
        let protected = globs(&protected)?;
        for c in changes {
            let path = &c.path;
            let is_test = tests.is_match(path);
            if protected.is_match(path) {
                return Ok(Some(format!("{path} is protected")));
            }
            if is_test && !c.is_new() && !self.contract.paths.contains(path) {
                return Ok(Some(format!(
                    "{path} is an existing test the task does not name"
                )));
            }
            if !(allowed.is_match(path) || (is_test && c.is_new())) {
                return Ok(Some(format!("{path} is outside the task's paths")));
            }
            if c.binary {
                return Ok(Some(format!("{path} is a binary file")));
            }
            match c.new_mode.as_str() {
                "120000" => {
                    let target = self.ws.blob(&c.new_blob)?;
                    if !link_stays_inside(path, &target) {
                        return Ok(Some(format!("{path} links to a place outside the project")));
                    }
                }
                "160000" => return Ok(Some(format!("{path} is a nested repository"))),
                _ => {}
            }
        }
        Ok(too_long(self.config, changes, |path| tests.is_match(path)))
    }

    /// The new tests must fail on the old code.
    fn bug_not_proven(
        &self,
        changes: &[Change],
        new_tests: &[&String],
    ) -> Result<Option<(String, String)>, String> {
        if new_tests.is_empty() {
            let reason = "a bug fix needs a new test, and none ran";
            return Ok(Some((reason.into(), String::new())));
        }
        let tests = globs(&self.config.tests)?;
        let (result, old) = (self.ws.fresh(Some(&self.patch()))?, self.ws.fresh(None)?);
        let mut copied = 0;
        for c in changes.iter().filter(|c| tests.is_match(&c.path)) {
            let (from, to) = (result.join(&c.path), old.join(&c.path));
            if c.new_mode == "120000" || !from.is_file() {
                continue;
            }
            to.parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::copy(from, to).map(|_| ()))
                .map_err(|e| format!("cannot copy {}: {e}", c.path))?;
            copied += 1;
        }
        if copied == 0 {
            let reason = "the new test must be in a test file of its own";
            return Ok(Some((reason.into(), String::new())));
        }
        let report = self.check(&old, "old-code")?;
        Ok(bug_not_shown(&report, new_tests))
    }

    /// Runs the new tests on the old code. Unlike for a bug fix, tests that stand in the
    /// same file as the code are kept too.
    fn without_change(
        &self,
        changes: &[Change],
        new_tests: &[&String],
    ) -> Result<WithoutChange, String> {
        if new_tests.is_empty() {
            return Ok(WithoutChange::NoNewTest);
        }
        let tests = globs(&self.config.tests)?;
        let old = self.ws.fresh(None)?;
        let root = old.canonicalize().map_err(|e| e.to_string())?;
        for c in changes {
            if matches!(c.new_mode.as_str(), "000000" | "120000" | "160000") {
                continue;
            }
            let to = old.join(&c.path);
            let text = self.ws.blob(&c.new_blob)?;
            let text = if tests.is_match(&c.path) {
                text
            } else if c.path.ends_with(".rs")
                && let Ok(before) = fs::read_to_string(&to)
                && let Some(text) = old_code_new_tests(&before, &text)
            {
                text
            } else {
                continue;
            };
            // A link in the project could lead the write out of the copy. The nearest thing
            // that is there decides, before any folder is made.
            let there = to.ancestors().find(|p| p.symlink_metadata().is_ok());
            let inside = there
                .and_then(|p| p.canonicalize().ok())
                .is_some_and(|p| p.starts_with(&root));
            if !inside || !link_stays_inside(".", &c.path) {
                return Err(format!("{} leads out of the project", c.path));
            }
            let folder = to.parent().unwrap_or(&old);
            fs::create_dir_all(folder).map_err(|e| format!("cannot copy {}: {e}", c.path))?;
            fs::write(&to, text).map_err(|e| format!("cannot copy {}: {e}", c.path))?;
        }
        let first = self.check(&old, "without-change")?;
        let found = WithoutChange::of(&first, new_tests);
        if found != WithoutChange::Fail {
            return Ok(found);
        }
        // A test that fails by chance proves nothing, so the same one must fail again.
        let again = self.check(&old, "without-change-again")?;
        Ok(found.confirmed(&first, &again, new_tests))
    }

    /// The new tests must fail when the named behaviour is broken.
    fn break_not_caught(&self, new_tests: &[&String]) -> Result<Option<String>, String> {
        let Some(b) = &self.contract.break_with else {
            return Ok(None);
        };
        let files = self.ws.fresh(Some(&self.patch()))?;
        let path = files.join(&b.file);
        // Resolved, so a path like ../x or a link cannot reach outside the copy.
        let inside = path.canonicalize().is_ok_and(|p| p.starts_with(&files));
        let text = inside.then(|| fs::read_to_string(&path).ok()).flatten();
        let text = text.ok_or_else(|| format!("`break` names {}, which is not here", b.file))?;
        if text.matches(&b.find).count() != 1 {
            return Err(format!(
                "`break` must match exactly one place in {}",
                b.file
            ));
        }
        fs::write(&path, text.replacen(&b.find, &b.replace, 1)).map_err(|e| e.to_string())?;
        let report = self.check(&files, "broken-code")?;
        Ok((!catches(&report, new_tests))
            .then(|| "the new tests still pass when the behaviour is broken".into()))
    }

    /// Report-only hints for the reviewer.
    fn flags(&self, changes: &[Change]) -> Result<Vec<String>, String> {
        let patch = fs::read(self.patch()).map_err(|e| format!("cannot read the patch: {e}"))?;
        let patch = String::from_utf8_lossy(&patch);
        let added: Vec<&str> = patch
            .lines()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .map(|l| l[1..].trim())
            .collect();
        let mut flags = Vec::new();
        if skips_tests(&patch) {
            flags.push("it adds a marker that skips tests".into());
        }
        for path in plain_scripts(&patch) {
            flags.push(format!("{path} is a script, but not executable"));
        }
        let exits = ["os._exit", "sys.exit", "process::exit", "process.exit"];
        if added.iter().any(|l| exits.iter().any(|s| l.contains(s))) {
            flags.push("it adds code that ends the program".into());
        }
        let constant = |l: &str| {
            let value = l.strip_prefix("return ").unwrap_or("");
            value.starts_with(|c: char| c.is_ascii_digit() || c == '"' || c == '\'')
        };
        if added
            .windows(2)
            .any(|w| w[0].starts_with("if ") && w[0].contains("==") && constant(w[1]))
        {
            flags.push("it may return a fixed value for one special case".into());
        }
        let deps = [
            "Cargo.toml",
            "Cargo.lock",
            "requirements.txt",
            "pyproject.toml",
            "package.json",
            "package-lock.json",
        ];
        for c in changes {
            if deps.iter().any(|d| c.path.rsplit('/').next() == Some(d)) {
                flags.push(format!("it changes dependencies in {}", c.path));
            }
            if c.new_mode == "000000" {
                flags.push(format!("it deletes {}", c.path));
            } else if c.removed > 20 && c.removed > 2 * c.added {
                flags.push(format!("it removes {} lines from {}", c.removed, c.path));
            }
        }
        Ok(flags)
    }
}

/// The old Rust file with the test module of the new one in place of its own, or None when
/// the new one has no test module. It reads lines, not Rust: the module starts at the last
/// `#[cfg(test)]` before a `mod` and ends at the first `}` that starts a line. Text that looks
/// the same leads to a file that does not compile, so the tests count as "cannot run". A module
/// name that appears twice, however it is spaced, could be a copy inside a text, so then nothing
/// is taken over. This guards against mistakes. A test written to deceive can always tell old
/// code from new, so a grade alone never replaces a look at the tests.
fn old_code_new_tests(old: &str, new: &str) -> Option<String> {
    let module = |text: &str| {
        let (mut at, mut start, mut end) = (0, None, None);
        let mut lines = text.split_inclusive('\n').peekable();
        while let Some(line) = lines.next() {
            let opens = |l: &&str| l.starts_with("mod ") && l.trim_end().ends_with('{');
            if line.trim_end() == "#[cfg(test)]" && lines.peek().is_some_and(opens) {
                (start, end) = (Some(at), None);
            }
            at += line.len();
            if line.trim_end() == "}" && start.is_some() && end.is_none() {
                end = Some(at);
            }
        }
        Some(start?..end?)
    };
    let tests = &new[module(new)?];
    let packed = |text: &str| text.split_whitespace().collect::<String>();
    let name = packed(tests.lines().nth(1)?.split('{').next()?);
    if packed(new).matches(&name).count() != 1 {
        return None;
    }
    let place = module(old).unwrap_or(old.len()..old.len());
    Some(format!(
        "{}\n{tests}{}",
        &old[..place.start],
        &old[place.end..]
    ))
}

/// Files that build tools write themselves when a change adds a dependency.
fn is_lock_file(path: &str) -> bool {
    let names = [
        "Cargo.lock",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lock",
        "poetry.lock",
        "uv.lock",
        "Gemfile.lock",
        "composer.lock",
        "go.sum",
    ];
    path.rsplit('/')
        .next()
        .is_some_and(|name| names.contains(&name))
}

/// The folder of a pattern such as `tests/**`.
fn test_folder(pattern: &str) -> Option<&str> {
    let folder = pattern.strip_suffix("/**").or(pattern.strip_suffix('/'))?;
    let plain = !folder.is_empty() && !folder.contains(['*', '?', '[', '{']);
    (plain && link_stays_inside(".", folder)).then_some(folder)
}

/// A name that code under test cannot know beforehand.
fn random() -> Result<String, String> {
    let mut bytes = [0u8; 8];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("cannot make a random name: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Why the new tests do not show the bug on the old code, and the output that helps to repair
/// them. Only a test that really ran there and failed shows it.
fn bug_not_shown(report: &Report, new_tests: &[&String]) -> Option<(String, String)> {
    match WithoutChange::of(report, new_tests) {
        WithoutChange::Fail if !report.passed => None,
        WithoutChange::CannotRun => {
            let mut reason = "the new test did not run on the old code, so it does not show the \
                              bug; test through what was there before the repair"
                .to_string();
            // Without any result the tests were not even built.
            if report.tests.is_empty()
                && let Some(error) = first_error(&report.output)
            {
                reason += &format!("; the old code does not build with it: {error}");
            }
            Some((reason, report.brief(6000)))
        }
        _ => Some((
            "the new test also passes on the old code, so it does not show the bug".into(),
            String::new(),
        )),
    }
}

/// The first line of an output that is an error, cut to what fits in a reason: it starts with
/// the word, or names a kind of error such as `ImportError: `. Names and warnings do not count.
fn first_error(output: &str) -> Option<String> {
    let line = output.lines().map(str::trim).find(|l| {
        let l = l.to_lowercase();
        l.starts_with("error") || (l.contains("error: ") && !l.starts_with("warning"))
    })?;
    Some(line.chars().filter(|c| !c.is_control()).take(200).collect())
}

/// True when the checks fail and at least one new test no longer passes.
fn catches(report: &Report, new_tests: &[&String]) -> bool {
    !report.passed
        && new_tests
            .iter()
            .any(|t| report.tests.get(*t) != Some(&Status::Pass))
}

/// True when an added line switches a test off. In Rust, `.skip(1)` is ordinary list code.
fn skips_tests(patch: &str) -> bool {
    let mut rust = false;
    for line in patch.lines() {
        if let Some(path) = line.strip_prefix("+++ ") {
            rust = path.trim_end().trim_end_matches('"').ends_with(".rs");
        } else if let Some(added) = line.strip_prefix('+') {
            let words: &[&str] = if rust {
                &["#[ignore", "skipTest", "skipIf", "@skip", "xfail"]
            } else {
                &["@skip", ".skip", "skipTest", "xfail", "#[ignore", "skipIf"]
            };
            if words.iter().any(|w| added.contains(w)) {
                return true;
            }
        }
    }
    false
}

/// New files that begin with `#!/` and cannot be started. An agent has no way to change that.
fn plain_scripts(patch: &str) -> Vec<String> {
    let mut found = Vec::new();
    let (mut plain, mut path, mut first) = (false, "", false);
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            (plain, path, first) = (false, "", false);
        } else if line == "new file mode 100644" {
            plain = true;
        } else if path.is_empty() && line.starts_with("+++ b/") {
            path = &line[6..];
        } else if line.starts_with("@@ ") && plain && !path.is_empty() {
            first = true;
        } else if first {
            if line.starts_with("+#!/") {
                found.push(path.to_string());
            }
            (plain, first) = (false, false);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn new_tests_without_the_change_fail_pass_or_cannot_run() {
        let (a, b) = ("a".to_string(), "b".to_string());
        let of = |tests: &[(&str, Status)]| WithoutChange::of(&report(false, tests), &[&a, &b]);
        assert_eq!(
            of(&[("a", Status::Pass), ("b", Status::Fail)]),
            WithoutChange::Fail
        );
        assert_eq!(
            of(&[("a", Status::Pass), ("b", Status::Pass)]),
            WithoutChange::Pass
        );
        // One that is missing or shows no result proves nothing in either direction.
        assert_eq!(of(&[("a", Status::Pass)]), WithoutChange::CannotRun);
        assert_eq!(of(&[]), WithoutChange::CannotRun);
        assert_eq!(
            WithoutChange::of(&report(true, &[]), &[]),
            WithoutChange::NoNewTest
        );
    }

    #[test]
    fn only_lock_files_of_build_tools_may_change_during_the_checks() {
        for path in ["Cargo.lock", "web/package-lock.json", "a/b/go.sum"] {
            assert!(is_lock_file(path), "{path}");
        }
        for path in ["src/lock.rs", "tests/Cargo.lock.py", "Cargo.toml", "x.lock"] {
            assert!(!is_lock_file(path), "{path}");
        }
    }

    #[test]
    fn a_new_test_must_fail_twice_on_the_old_code() {
        let (a, b) = ("a".to_string(), "b".to_string());
        let told = |first: &[(&str, Status)], again: &[(&str, Status)]| {
            let (first, again) = (report(false, first), report(false, again));
            WithoutChange::Fail.confirmed(&first, &again, &[&a, &b])
        };
        let a_fails = [("a", Status::Fail), ("b", Status::Pass)];
        let b_fails = [("a", Status::Pass), ("b", Status::Fail)];
        assert_eq!(told(&a_fails, &a_fails), WithoutChange::Fail);
        assert_eq!(told(&a_fails, &b_fails), WithoutChange::Unsteady);
        assert_eq!(told(&a_fails, &[]), WithoutChange::Unsteady);
    }

    #[test]
    fn code_after_the_test_module_stays_as_it_was() {
        let file = |code: &str, test: &str, after: &str| {
            format!("{code}\n#[cfg(test)]\nmod tests {{\n    {test}\n}}\n{after}")
        };
        let old = file("fn a() {}\n", "old", "\nfn z() {}\n");
        let new = file("fn a2() {}\n", "new", "\nfn z2() {}\n");
        let both = old_code_new_tests(&old, &new).unwrap();
        assert_eq!(both, file("fn a() {}\n\n", "new", "\nfn z() {}\n"));
        // A copy of the module inside a text could fail in place of the real one.
        let copy = "const T: &str = r\"\n#[cfg(test)]\nmod tests {\n    panic\n}\n\";\n";
        for name in ["mod tests", "mod  tests", "mod\ttests", "pub mod tests"] {
            let hidden = format!("{copy}#[cfg(test)]\n\n{name} {{\n    new\n}}\n");
            assert_eq!(old_code_new_tests(&old, &hidden), None, "{name:?}");
        }
        // The same words inside a text before the module are not the module.
        let text = "const T: &str = r\"\n#[cfg(test)]\nmod no {\n}\n\";\n";
        let both = old_code_new_tests(&file(text, "old", ""), &file(text, "new", "")).unwrap();
        assert_eq!(both, file(&format!("{text}\n"), "new", ""));
    }

    #[test]
    fn the_old_code_gets_only_the_test_module_of_the_new_file() {
        let old = "fn a() -> i32 { 1 }\n#[cfg(test)]\nuse x::y;\n\n#[cfg(test)]\nmod tests {\n    old\n}\n";
        let new = "fn a() -> i32 { 2 }\n\n#[cfg(test)]\nmod tests {\n    new\n}\n";
        assert_eq!(
            old_code_new_tests(old, new).unwrap(),
            "fn a() -> i32 { 1 }\n#[cfg(test)]\nuse x::y;\n\n\n#[cfg(test)]\nmod tests {\n    new\n}\n"
        );
        assert_eq!(
            old_code_new_tests("fn a() {}\n", new).unwrap(),
            "fn a() {}\n\n#[cfg(test)]\nmod tests {\n    new\n}\n"
        );
        assert_eq!(old_code_new_tests(old, "fn a() {}\n"), None);
        assert_eq!(old_code_new_tests(old, "#[cfg(test)]\nmod tests;\n"), None);
    }

    #[test]
    fn tests_have_a_limit_of_their_own_when_the_project_sets_one() {
        let change = |path: &str, added, removed| Change {
            path: path.into(),
            old_mode: "000000".into(),
            new_mode: "100644".into(),
            new_blob: String::new(),
            added,
            removed,
            binary: false,
        };
        let said = |more: &str, code: (u64, u64), test: (u64, u64)| {
            let text = format!("checks = ['x']\ntest_format = 'none'\nmax_diff_lines = 10\n{more}");
            let config: Config = toml::from_str(&text).unwrap();
            let changes = [
                change("src/a.rs", code.0, code.1),
                change("tests/a.rs", test.0, test.1),
            ];
            too_long(&config, &changes, |path| path.starts_with("tests/"))
        };
        // Without the setting everything counts together, as before.
        assert_eq!(said("", (5, 1), (4, 0)), None);
        assert_eq!(
            said("", (5, 1), (4, 1)).as_deref(),
            Some("the change has 11 lines, the limit is 10")
        );
        let apart = "max_test_lines = 20\n";
        assert_eq!(said(apart, (5, 5), (10, 10)), None);
        assert_eq!(
            said(apart, (6, 5), (0, 0)).as_deref(),
            Some("the change has 11 lines without its tests, the limit is 10")
        );
        assert_eq!(
            said(apart, (0, 0), (11, 10)).as_deref(),
            Some("the tests of the change have 21 lines, the limit is 20")
        );
        // None allowed is a limit too.
        assert!(said("max_test_lines = 0\n", (1, 0), (1, 0)).is_some());
    }

    fn report(passed: bool, tests: &[(&str, Status)]) -> Report {
        Report {
            passed,
            touched: Vec::new(),
            tests: tests
                .iter()
                .map(|(name, status)| ((*name).to_string(), *status))
                .collect::<BTreeMap<_, _>>(),
            output: String::new(),
            ms: 0,
            doubt: None,
            steps: Vec::new(),
        }
    }

    #[test]
    fn only_a_real_marker_counts_as_skipping_tests() {
        let patch = |file: &str, line: &str| {
            format!(
                "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n+{line}\n"
            )
        };
        for (file, line) in [
            ("src/a.rs", "    #[ignore]"),
            ("web/a.test.js", "it.skip('adds', () => {})"),
            ("web/a.test.ts", "describe.skip('sums', () => {})"),
            ("tests/test_a.py", "@skip('later')"),
            ("tests/test_a.py", "@pytest.mark.skip"),
        ] {
            assert!(skips_tests(&patch(file, line)), "{file}: {line}");
        }
        for (file, line) in [
            ("src/a.rs", "let rest = words.skip(1);"),
            ("src/a.rs", "    .skip(page * SIZE)"),
            ("src/a.py", "total = 1"),
        ] {
            assert!(!skips_tests(&patch(file, line)), "{file}: {line}");
        }
        // The kind of file is asked again for each file of the change.
        let both = patch("src/a.rs", "x.skip(1)") + &patch("a.js", "test.skip('b')");
        assert!(skips_tests(&both));
    }

    #[test]
    fn a_new_script_without_the_right_to_start_is_named() {
        let new = |mode: &str, file: &str, line: &str| {
            format!(
                "diff --git a/{file} b/{file}\nnew file mode {mode}\nindex 000..111\n--- /dev/null\n+++ b/{file}\n@@ -0,0 +1,2 @@\n+{line}\n+more\n"
            )
        };
        let patch = new("100644", "run.sh", "#!/bin/sh")
            + &new("100755", "good.sh", "#!/bin/sh")
            + &new("100644", "lib.rs", "#![allow(dead_code)]")
            + &new("100644", "note.md", "text")
            + "diff --git a/old.sh b/old.sh\n--- a/old.sh\n+++ b/old.sh\n@@ -1 +1 @@\n+#!/bin/sh\n";
        assert_eq!(plain_scripts(&patch), ["run.sh"]);
    }

    #[test]
    fn a_planted_test_goes_into_a_plain_test_folder() {
        assert_eq!(test_folder("tests/**"), Some("tests"));
        assert_eq!(test_folder("app/tests/"), Some("app/tests"));
        for other in ["**/test_*.py", "**", "/tmp/**", "../x/**", "src/*/tests/**"] {
            assert_eq!(test_folder(other), None, "{other}");
        }
        assert_ne!(random().unwrap(), random().unwrap());
    }

    #[test]
    fn all_checks_passed_does_not_catch() {
        let new = "test_new".to_string();
        assert!(!catches(
            &report(true, &[("test_new", Status::Pass)]),
            &[&new]
        ));
    }

    #[test]
    fn failed_check_and_failed_new_test_catches() {
        let new = "test_new".to_string();
        assert!(catches(
            &report(false, &[("test_new", Status::Fail)]),
            &[&new]
        ));
    }

    #[test]
    fn failed_check_and_passing_new_test_does_not_catch() {
        let new = "test_new".to_string();
        assert!(!catches(
            &report(false, &[("test_new", Status::Pass)]),
            &[&new]
        ));
    }

    #[test]
    fn missing_new_test_catches() {
        let new = "test_new".to_string();
        assert!(catches(&report(false, &[]), &[&new]));
    }

    #[test]
    fn only_a_test_that_ran_and_failed_on_the_old_code_shows_the_bug() {
        let new = "test_new".to_string();
        let why = |passed, tests: &[(&str, Status)]| {
            bug_not_shown(&report(passed, tests), &[&new]).map(|(reason, _)| reason)
        };
        assert_eq!(why(false, &[("test_new", Status::Fail)]), None);
        let passes = why(false, &[("test_new", Status::Pass)]).unwrap();
        assert!(passes.contains("also passes on the old code"), "{passes}");
        for tests in [
            &[("test_old", Status::Pass)][..],
            &[("test_new", Status::Skip)],
            &[("test_new", Status::Unknown)],
        ] {
            let reason = why(false, tests).unwrap();
            assert!(
                reason.contains("did not run on the old code"),
                "{tests:?}: {reason}"
            );
            assert!(!reason.contains("build"), "{tests:?}: {reason}");
        }
    }

    #[test]
    fn one_new_test_that_failed_on_the_old_code_is_enough() {
        let (a, b) = ("test_a".to_string(), "test_b".to_string());
        let old = report(false, &[("test_b", Status::Fail)]);
        assert_eq!(bug_not_shown(&old, &[&a, &b]), None);
    }

    #[test]
    fn old_code_that_does_not_build_with_the_test_says_so() {
        let new = "test_new".to_string();
        let mut old = report(false, &[]);
        old.output =
            "   Compiling thiserror v1\nwarning: unused `last_error`\nerror[E0425]: cannot find function `add_all`\n --> a\n".into();
        let (reason, _) = bug_not_shown(&old, &[&new]).unwrap();
        assert!(
            reason
                .ends_with("does not build with it: error[E0425]: cannot find function `add_all`"),
            "{reason}"
        );
    }
}
