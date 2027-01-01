//! The `.conyard/` folder of a project (PLAN section 5).

use crate::workspace::{git, main_ref};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

pub const FILE: &str = ".conyard/project.toml";

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestFormat {
    Unittest,
    Pytest,
    Cargo,
    /// Several of the above in one project.
    Mixed,
    /// Test names cannot be read, so results cannot be compared by name.
    None,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Missing means private.
    #[serde(default = "yes")]
    pub private: bool,
    pub setup: Option<String>,
    pub checks: Vec<String>,
    /// Commands that tidy the files before the patch is collected.
    #[serde(default)]
    pub fix: Vec<String>,
    #[serde(default)]
    pub tests: Vec<String>,
    pub test_format: TestFormat,
    #[serde(default)]
    pub protected: Vec<String>,
    /// Folders at the top of the project that a build tool fills, such as `target`. Between the
    /// checks that an agent asks for in one attempt they stay, so only changes are built again.
    /// The proof never uses them.
    #[serde(default)]
    pub keep_builds: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_s: u64,
    #[serde(default = "default_max_diff")]
    pub max_diff_lines: u64,
    /// Lines in files that match `tests`, counted apart. Missing: they count in
    /// `max_diff_lines`, so a project that set only that gets no looser check by an update.
    pub max_test_lines: Option<u64>,
}

/// One name without a way to another folder, and none that Conyard or git uses.
fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    let plain = matches!(parts.next(), Some(std::path::Component::Normal(n)) if n == name);
    // Many file systems take .Git for .git.
    let ours = [".git", ".conyard"]
        .iter()
        .any(|o| name.eq_ignore_ascii_case(o));
    plain && parts.next().is_none() && !ours && !name.contains(char::is_control)
}

fn yes() -> bool {
    true
}
fn default_timeout() -> u64 {
    300
}
fn default_max_diff() -> u64 {
    400
}

pub struct Project {
    pub root: PathBuf,
    pub main_ref: String,
    pub base_sha: String,
    pub config: Config,
    /// Git's id of the file's exact content. Approval is tied to it.
    pub config_id: String,
}

impl Project {
    /// Reads the project file from the main branch, never from the working folder.
    pub fn open(dir: &Path) -> Result<Self, String> {
        let root = git(dir, &["rev-parse", "--show-toplevel"])
            .map_err(|_| format!("{} is not in a git project", dir.display()))?;
        let root = PathBuf::from(root.trim());
        let main_ref = main_ref(&root)?;
        let base_sha = git(&root, &["rev-parse", &format!("{main_ref}^{{commit}}")])?;
        let base_sha = base_sha.trim().to_string();
        let at = format!("{base_sha}:{FILE}");
        let text = git(&root, &["show", &at]).map_err(|_| {
            format!("{FILE} is not on the main branch. Run `conyard init`, then commit it.")
        })?;
        let config: Config =
            toml::from_str(&text).map_err(|e| format!("{FILE} is not valid: {e}"))?;
        if config.checks.is_empty() {
            return Err(format!(
                "{FILE} has no checks, so no result could be proven"
            ));
        }
        for list in [&config.tests, &config.protected] {
            globs(list)?;
        }
        if let Some(odd) = config.keep_builds.iter().find(|k| !is_plain_name(k)) {
            return Err(format!(
                "{FILE}: `keep_builds` takes names of folders at the top of the project, not {odd:?}"
            ));
        }
        let config_id = git(&root, &["rev-parse", &at])?.trim().to_string();
        Ok(Project {
            root,
            main_ref,
            base_sha,
            config,
            config_id,
        })
    }

    pub fn summary(&self) -> String {
        let c = &self.config;
        let mut lines = vec![
            format!("Project   {}", self.root.display()),
            format!("Private   {}", if c.private { "yes" } else { "no" }),
        ];
        if let Some(setup) = &c.setup {
            lines.push(format!("Setup     {setup}"));
        }
        // The user approves tidy commands too, so they are shown with the checks.
        lines.extend(c.fix.iter().map(|x| format!("Tidy      {x}")));
        lines.extend(c.checks.iter().map(|x| format!("Check     {x}")));
        if !c.keep_builds.is_empty() {
            lines.push(format!("Kept      {}", c.keep_builds.join(", ")));
        }
        lines.push(format!("Protected {}", c.protected.join(", ")));
        // Control characters could hide part of a command from the reader.
        let shown = |l: &String| l.chars().flat_map(visible).collect::<String>();
        lines.iter().map(shown).collect::<Vec<_>>().join("\n")
    }

    pub fn is_enabled(&self, conyard_home: &Path) -> Result<bool, String> {
        Ok(read_enabled(conyard_home)?.get(&self.key()) == Some(&self.config_id))
    }

    pub fn enable(&self, conyard_home: &Path) -> Result<(), String> {
        let mut all = read_enabled(conyard_home)?;
        all.insert(self.key(), self.config_id.clone());
        let text = serde_json::to_string_pretty(&all).expect("a map of text");
        fs::create_dir_all(conyard_home)
            .and_then(|()| fs::write(conyard_home.join("enabled.json"), text))
            .map_err(|e| format!("cannot save the approval: {e}"))
    }

    fn key(&self) -> String {
        self.root.display().to_string()
    }
}

fn visible(c: char) -> Vec<char> {
    if c.is_control() || ('\u{200b}'..='\u{202e}').contains(&c) || c == '\u{feff}' {
        c.escape_unicode().collect()
    } else {
        vec![c]
    }
}

fn read_enabled(conyard_home: &Path) -> Result<BTreeMap<String, String>, String> {
    let path = conyard_home.join("enabled.json");
    match fs::read_to_string(&path) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|e| format!("{} is broken: {e}", path.display()))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// `*` stays inside one folder, `**` crosses folders, and `dir/` means all of it.
/// Case is ignored because the Mac's disk ignores it too.
pub fn globs(patterns: &[String]) -> Result<GlobSet, String> {
    let mut set = GlobSetBuilder::new();
    for p in patterns {
        let p = match p.strip_suffix('/') {
            Some(dir) => format!("{dir}/**"),
            None => p.clone(),
        };
        let glob = GlobBuilder::new(&p)
            .literal_separator(true)
            .case_insensitive(true)
            .build()
            .map_err(|e| format!("`{p}` is not a valid path pattern: {e}"))?;
        set.add(glob);
    }
    set.build().map_err(|e| e.to_string())
}

/// `conyard init`: detect without AI, then write the folder unless `dry_run`.
pub fn init(dir: &Path, dry_run: bool) -> Result<(), String> {
    let root = git(dir, &["rev-parse", "--show-toplevel"])
        .map_err(|_| format!("{} is not in a git project", dir.display()))?;
    let root = PathBuf::from(root.trim());
    let folder = root.join(".conyard");
    if folder.exists() {
        println!("This project already has a .conyard/ folder, so nothing was changed.");
        println!("Run `conyard enable` to see its checks and approve them.");
        return Ok(());
    }
    let text = detect(&root)?;
    println!("{text}");
    if dry_run {
        return Ok(());
    }
    let write = |name: &str, text: &str| -> std::io::Result<()> {
        fs::File::create_new(folder.join(name))?.write_all(text.as_bytes())
    };
    fs::create_dir(&folder)
        .and_then(|()| write("project.toml", &text))
        .and_then(|()| write(".gitignore", "local/\n"))
        .map_err(|e| format!("cannot write {}: {e}", folder.display()))?;
    println!("Written to .conyard/. Check it, commit it to the main branch, then run:");
    println!("  conyard enable");
    Ok(())
}

fn detect(root: &Path) -> Result<String, String> {
    // New files count too, because a first project is often not committed yet.
    let new_too = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let list = git(root, &new_too)?;
    let files: Vec<&str> = list.split('\0').filter(|f| !f.is_empty()).collect();
    let has = |name: &str| files.contains(&name);
    let read = |name: &str| fs::read_to_string(root.join(name)).unwrap_or_default();
    let name_of = |f: &str| f.rsplit('/').next().unwrap_or(f).to_string();

    let mut languages = Vec::new();
    let mut checks: Vec<String> = Vec::new();
    let mut fix: Vec<String> = Vec::new();
    let mut tests: Vec<String> = Vec::new();
    let mut formats = Vec::new();
    if has("Cargo.toml") {
        languages.push("Rust");
        fix.push("cargo fmt".into());
        checks.push("cargo test --offline".into());
        tests.push("tests/**".into());
        formats.push("cargo");
    }
    let python_tests: Vec<&str> = files
        .iter()
        .copied()
        .filter(|f| name_of(f).starts_with("test_") && f.ends_with(".py"))
        .collect();
    if files.iter().any(|f| f.ends_with(".py")) && !python_tests.is_empty() {
        languages.push("Python");
        let folder = ["tests", "test"]
            .into_iter()
            .find(|d| python_tests.iter().any(|f| f.starts_with(&format!("{d}/"))));
        let pytest = has("pytest.ini")
            || files.iter().any(|f| name_of(f) == "conftest.py")
            || read("pyproject.toml").contains("[tool.pytest")
            || python_tests
                .iter()
                .any(|f| read(f).contains("import pytest"));
        checks.push(match (pytest, folder) {
            (true, _) => "python3 -m pytest -v -p no:cacheprovider".into(),
            (false, Some(d)) => format!("python3 -m unittest discover -v -s {d}"),
            (false, None) => "python3 -m unittest discover -v".into(),
        });
        formats.push(if pytest { "pytest" } else { "unittest" });
        tests.push(folder.map_or("**/test_*.py".into(), |d| format!("{d}/**")));
    }
    if read("package.json").contains("\"test\":") {
        languages.push("JavaScript");
        checks.push("npm test".into());
        tests.extend(["**/*.test.*".into(), "**/*.spec.*".into()]);
        formats.push("none");
    }
    tests.dedup();
    let format = match formats[..] {
        [] => "none",
        [one] => one,
        _ => "mixed",
    };
    let list = |items: &[String]| {
        let quoted: Vec<_> = items.iter().map(|i| format!("{i:?}")).collect();
        format!("[{}]", quoted.join(", "))
    };
    let note = if checks.is_empty() {
        "\n# No tests were found. Add at least one check, or Conyard cannot prove a result."
    } else {
        ""
    };
    let found = if languages.is_empty() {
        "nothing it knows".to_string()
    } else {
        languages.join(", ")
    };
    let tidy = if fix.is_empty() {
        String::new()
    } else {
        format!("fix = {}\n", list(&fix))
    };
    Ok(format!(
        "# How Conyard checks this project. Detected: {found}.{note}\n\
         private = true\n\
         {tidy}\
         checks = {}\n\
         tests = {}\n\
         test_format = \"{format}\"\n\
         protected = [\".github/**\", \".conyard/**\"]\n\
         timeout_s = 300\n\
         max_diff_lines = 400\n\
         max_test_lines = 400\n",
        list(&checks),
        list(&tests),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_cannot_choose_models_or_limits() {
        let base = "checks=['x']\ntest_format='none'\n";
        assert!(toml::from_str::<Config>(base).unwrap().private);
        for extra in ["models=['any']", "workers=[]", "usage_limit=99"] {
            assert!(toml::from_str::<Config>(&format!("{base}{extra}")).is_err());
        }
    }

    #[test]
    fn globs_respect_folders() {
        let set = globs(&["src/*.py".into(), "docs/".into()]).unwrap();
        assert!(set.is_match("src/a.py") && set.is_match("docs/a/b.md"));
        assert!(!set.is_match("src/sub/a.py") && !set.is_match("other/src/a.py"));
        assert!(
            globs(&[".conyard/**".into()])
                .unwrap()
                .is_match(".Conyard/x")
        );
    }

    #[test]
    fn summary_shows_tidy_before_checks() {
        let base = "checks=['x']\nfix=['a', 'b']\ntest_format='none'\n";
        let config: Config = toml::from_str(base).unwrap();
        let project = Project {
            root: "/project".into(),
            main_ref: "refs/heads/main".into(),
            base_sha: "abc".into(),
            config,
            config_id: "def".into(),
        };
        let shown = project.summary();
        let a = shown.find("Tidy      a").unwrap();
        let b = shown.find("Tidy      b").unwrap();
        let check = shown.find("Check     x").unwrap();
        assert!(a < b && b < check, "{shown}");
    }

    #[test]
    fn detect_adds_cargo_fmt_only_for_rust() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]).unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("Cargo.toml"), "[package]\nname='x'\n").unwrap();
        fs::write(dir.path().join("src/lib.rs"), "#[test] fn it_works() {}\n").unwrap();
        let rust = detect(dir.path()).unwrap();
        assert!(rust.contains("fix = [\"cargo fmt\"]"), "{rust}");
        assert!(toml::from_str::<Config>(&rust).is_ok());

        fs::remove_file(dir.path().join("Cargo.toml")).unwrap();
        fs::remove_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("calc.py"), "x = 1\n").unwrap();
        fs::write(dir.path().join("test_calc.py"), "import unittest\n").unwrap();
        let python = detect(dir.path()).unwrap();
        assert!(!python.contains("fix ="), "{python}");
        assert!(toml::from_str::<Config>(&python).is_ok());
    }

    #[test]
    fn hidden_characters_are_shown() {
        let shown: String = "a\u{1b}[2K\u{202e}".chars().flat_map(visible).collect();
        assert!(!shown.contains('\u{1b}') && !shown.contains('\u{202e}'));
    }

    #[test]
    fn only_a_folder_at_the_top_can_be_kept_for_the_next_check() {
        for good in ["target", "node_modules", ".cache"] {
            assert!(is_plain_name(good), "{good}");
        }
        for odd in [
            "", ".", "..", "../x", "a/b", "/tmp", "target/", ".git", ".Conyard", "x\n",
        ] {
            assert!(!is_plain_name(odd), "{odd:?}");
        }
    }
}
