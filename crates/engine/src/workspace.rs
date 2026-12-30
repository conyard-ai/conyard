//! The agent's copy of the files. Git's own data stays outside it, because an agent
//! that can edit git settings can make a plain `git diff` run any program.

use crate::process;
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    ffi::OsStr,
    fs,
    hash::Hasher,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, SystemTime},
};

/// Copies folders and links as they are, with the times of the files, by which build tools see
/// what changed. On a Mac the copies share their storage.
const COPY: &str = if cfg!(target_os = "macos") {
    "-cRPp"
} else {
    "-RPp"
};

const LIMIT: Duration = Duration::from_secs(120);

/// Files that would change how the agent's CLI behaves. They are taken out of its copy.
const RESERVED: [&str; 4] = [".opencode", "opencode.json", "opencode.jsonc", ".claude"];
const AGENT_CONFIG: &str = "opencode.json";

fn run_git(dir: &Path, args: &[&str], index: Option<&Path>) -> Result<String, String> {
    let mut all = vec![
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.attributesFile=/dev/null",
        "-c",
        "core.excludesFile=/dev/null",
        "-c",
        "core.autocrlf=false",
        "-c",
        "core.quotePath=false",
    ];
    all.extend(args);
    let null = OsStr::new("/dev/null");
    let mut env = vec![
        ("GIT_CONFIG_GLOBAL", null),
        ("GIT_CONFIG_SYSTEM", null),
        ("GIT_TERMINAL_PROMPT", OsStr::new("0")),
    ];
    if let Some(index) = index {
        env.push(("GIT_INDEX_FILE", index.as_os_str()));
    }
    let out = process::run_env("git", &all, dir, &env, LIMIT)
        .map_err(|e| format!("cannot start git: {e}"))?;
    if out.code != Some(0) {
        let name = args.iter().find(|a| !a.starts_with('-')).unwrap_or(&"");
        let why = match (out.stderr.trim(), out.code) {
            ("", Some(code)) => format!("exit code {code}"),
            (_, None) if out.too_much => {
                format!("it wrote more than {} MB", process::MAX_OUTPUT >> 20)
            }
            ("", None) if out.timed_out => "it took too long".to_string(),
            ("", None) => format!("it was ended by signal {}", out.signal.unwrap_or(0)),
            (text, _) => text.to_string(),
        };
        return Err(format!("git {name} failed: {why}"));
    }
    Ok(out.stdout)
}

/// Runs git without any user settings, hooks or helper programs.
pub fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    run_git(dir, args, None)
}

/// The same, with an index file of its own, so the user's index stays untouched.
pub fn git_index(dir: &Path, args: &[&str], index: &Path) -> Result<String, String> {
    run_git(dir, args, Some(index))
}

/// The full name of the project's main branch.
pub fn main_ref(root: &Path) -> Result<String, String> {
    let exists = |r: &str| git(root, &["rev-parse", "--verify", "--quiet", r]).is_ok();
    let remote = git(
        root,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    );
    let mut names = vec!["main".to_string(), "master".to_string()];
    if let Some(name) = remote
        .ok()
        .and_then(|r| Some(r.trim().split_once('/')?.1.to_string()))
    {
        names.insert(0, name);
    }
    for name in names {
        let here = format!("refs/heads/{name}");
        let there = format!("refs/remotes/origin/{name}");
        return Ok(match (exists(&here), exists(&there)) {
            (true, true) => {
                // After a merge on GitHub the user's own branch is often behind.
                let behind = ["merge-base", "--is-ancestor", &here, &there];
                if git(root, &behind).is_ok() {
                    there
                } else {
                    here
                }
            }
            (true, false) => here,
            (false, true) => there,
            (false, false) => continue,
        });
    }
    Err("cannot tell which branch is the main one".into())
}

#[derive(Debug, Clone)]
pub struct Change {
    pub path: String,
    pub old_mode: String,
    pub new_mode: String,
    pub new_blob: String,
    pub added: u64,
    pub removed: u64,
    pub binary: bool,
}

impl Change {
    pub fn is_new(&self) -> bool {
        self.old_mode == "000000"
    }
}

/// One attempt's folders. Removed when dropped.
pub struct Workspace {
    pub root: PathBuf,
    pub files: PathBuf,
    pub bin: PathBuf,
    pub private: PathBuf,
    git_dir: PathBuf,
    pub base: String,
    copies: AtomicU32,
    /// What stood in each file at the last check that kept its build, as a short number.
    seen: Mutex<HashMap<PathBuf, u64>>,
}

impl Workspace {
    pub fn new(root: &Path, project: &Path, main_ref: &str, base: &str) -> Result<Self, String> {
        let io = |e: std::io::Error| format!("cannot prepare {}: {e}", root.display());
        fs::create_dir_all(root).map_err(io)?;
        let root = root.canonicalize().map_err(io)?;
        let ws = Workspace {
            files: root.join("files"),
            bin: root.join("bin"),
            private: root.join("private"),
            git_dir: root.join("git"),
            root,
            base: base.to_string(),
            copies: 0.into(),
            seen: Mutex::default(),
        };
        for dir in [&ws.files, &ws.bin, &ws.private] {
            fs::create_dir(dir).map_err(io)?;
        }
        let git_dir = ws.git_dir.display().to_string();
        git(&ws.root, &["init", "-q", "--bare", "--template=", &git_dir])?;
        let refspec = format!("+{main_ref}:refs/heads/base");
        let from = project.display().to_string();
        git(&ws.git_dir, &["fetch", "-q", "--no-tags", &from, &refspec])?;
        ws.fill(&ws.files, "agent")?;
        Ok(ws)
    }

    /// The folders of an attempt that a stopped Conyard left behind.
    pub fn reopen(root: &Path, base: &str) -> Self {
        Workspace {
            files: root.join("files"),
            bin: root.join("bin"),
            private: root.join("private"),
            git_dir: root.join("git"),
            root: root.into(),
            base: base.to_string(),
            copies: AtomicU32::new(0),
            seen: Mutex::default(),
        }
    }

    fn git_in(&self, files: &Path, index: &str, args: &[&str]) -> Result<String, String> {
        let git_dir = format!("--git-dir={}", self.git_dir.display());
        let tree = format!("--work-tree={}", files.display());
        let mut all = vec![git_dir.as_str(), tree.as_str()];
        all.extend(args);
        run_git(files, &all, Some(&self.root.join(format!("index-{index}"))))
    }

    /// Writes the untouched base files into `dir`.
    fn fill(&self, dir: &Path, index: &str) -> Result<(), String> {
        self.git_in(dir, index, &["read-tree", &self.base])?;
        self.git_in(dir, index, &["checkout-index", "-a", "-f"])?;
        Ok(())
    }

    fn new_dir(&self) -> Result<(PathBuf, String), String> {
        let n = self.copies.fetch_add(1, Ordering::Relaxed) + 1;
        let name = format!("copy-{n}");
        let dir = self.root.join(&name);
        fs::create_dir(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Ok((dir, name))
    }

    /// A fresh copy of the base commit, with the patch applied when given.
    pub fn fresh(&self, patch: Option<&Path>) -> Result<PathBuf, String> {
        let (dir, name) = self.new_dir()?;
        self.fill(&dir, &name)?;
        if let Some(patch) = patch {
            let patch = patch.display().to_string();
            self.git_in(
                &dir,
                &name,
                &["apply", "--binary", "--whitespace=nowarn", &patch],
            )?;
        }
        Ok(dir)
    }

    /// Swaps the project's own CLI settings for ours before the agent starts.
    pub fn install_agent_config(&self, config: &str) -> Result<(), String> {
        self.remove_reserved()?;
        fs::write(self.files.join(AGENT_CONFIG), config)
            .map_err(|e| format!("cannot write the agent's permissions: {e}"))
    }

    fn remove_reserved(&self) -> Result<(), String> {
        for name in RESERVED {
            remove(&self.files.join(name))?;
        }
        Ok(())
    }

    /// Saves everything the agent changed to `patch` and lists it.
    pub fn collect(&self, patch: &Path) -> Result<Vec<Change>, String> {
        // Put the project's own CLI settings back, so they never count as changes.
        self.remove_reserved()?;
        self.git_in(&self.files, "agent", &["read-tree", &self.base])?;
        for name in RESERVED {
            let kept = self.git_in(&self.files, "agent", &["ls-files", "--", name])?;
            for path in kept.lines() {
                self.git_in(&self.files, "agent", &["checkout-index", "-f", "--", path])?;
            }
        }
        // Git would read the settings of a repository hidden inside the files.
        if let Some(found) = find_git(&self.files)? {
            return Err(format!("it created git data at {}", found.display()));
        }
        self.git_in(&self.files, "agent", &["add", "-A", "--", "."])?;
        let diff = |more: &[&str]| {
            let mut args = vec!["diff", "--cached", "--no-renames", "--no-ext-diff"];
            args.extend(["--no-textconv"]);
            args.extend(more);
            args.push(&self.base);
            self.git_in(&self.files, "agent", &args)
        };
        diff(&["--binary", &format!("--output={}", patch.display())])?;
        let raw = diff(&["--raw", "-z", "--no-abbrev"])?;
        let counts = diff(&["--numstat", "-z"])?;
        let mut changes = Vec::new();
        let mut parts = raw.split('\0');
        while let (Some(info), Some(path)) = (parts.next(), parts.next()) {
            let f: Vec<&str> = info.trim_start_matches(':').split(' ').collect();
            if f.len() < 5 {
                return Err("cannot read git's list of changes".into());
            }
            let count = counts
                .split('\0')
                .map(|l| l.splitn(3, '\t').collect::<Vec<_>>())
                .find(|l| l.get(2) == Some(&path))
                .ok_or("cannot read git's line counts")?;
            changes.push(Change {
                path: path.to_string(),
                old_mode: f[0].into(),
                new_mode: f[1].into(),
                new_blob: f[3].into(),
                added: count[0].parse().unwrap_or(0),
                removed: count[1].parse().unwrap_or(0),
                binary: count[0] == "-",
            });
        }
        Ok(changes)
    }

    pub fn blob(&self, id: &str) -> Result<String, String> {
        git(&self.git_dir, &["cat-file", "blob", id])
    }

    /// A copy of the agent's files as they are now, for running checks on.
    pub fn snapshot(&self, name: &str) -> Result<PathBuf, String> {
        let to = self.root.join(name);
        remove(&to)?;
        let (from, dest) = (self.files.display().to_string(), to.display().to_string());
        let out = process::run("/bin/cp", &[COPY, &from, &dest], &self.root, LIMIT)
            .map_err(|e| e.to_string())?;
        if out.code != Some(0) {
            return Err(format!("cannot copy the files: {}", out.stderr.trim()));
        }
        remove(&to.join(AGENT_CONFIG))?;
        Ok(to)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Workspace {
    /// The same copy as `snapshot`, but the folders in `keep` stay from the copy before, such as
    /// what a build tool made. So the next check builds only what changed. Only for checks that
    /// an agent asks for: the proof always starts from nothing.
    pub fn snapshot_keeping(&self, name: &str, keep: &[String]) -> Result<PathBuf, String> {
        if keep.is_empty() {
            return self.snapshot(name);
        }
        let (old, aside) = (self.root.join(name), self.root.join(format!("{name}-kept")));
        remove(&aside)?;
        fs::create_dir(&aside).map_err(|e| format!("cannot keep a build: {e}"))?;
        // A link instead of a folder is not kept: it could lead somewhere else.
        let real = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
        // A build that cannot be kept only costs time, so no error here stops the check.
        for (n, folder) in keep.iter().enumerate() {
            if real(&old) && real(&old.join(folder)) {
                let _ = fs::rename(old.join(folder), aside.join(n.to_string()));
            }
        }
        let new = self.snapshot(name)?;
        // Without right times a build tool could take old work for new, so then nothing is kept.
        let keep = if self.renew_times(&new) { keep } else { &[] };
        for (n, folder) in keep.iter().enumerate() {
            // What the agent wrote there itself comes first.
            let (from, to) = (aside.join(n.to_string()), new.join(folder));
            if real(&from) && fs::symlink_metadata(&to).is_err() {
                let _ = fs::rename(from, to);
            }
        }
        remove(&aside)?;
        Ok(new)
    }

    /// Gives every file with other content than at the check before the time of now. A build
    /// tool trusts the times, and a file with new content may still have an old one. False when
    /// that was not possible for every such file.
    fn renew_times(&self, copy: &Path) -> bool {
        fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => walk(&entry.path(), found),
                    Ok(kind) if kind.is_file() => found.push(entry.path()),
                    _ => {}
                }
            }
        }
        let mut files = Vec::new();
        walk(copy, &mut files);
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let (mut now_seen, mut all) = (HashMap::new(), true);
        let now = SystemTime::now();
        for path in files {
            // Opened for reading only, so that a file without permission to write works too.
            let Ok(mut file) = fs::File::open(&path) else {
                all = false;
                continue;
            };
            let mut bytes = Vec::new();
            if file.read_to_end(&mut bytes).is_err() {
                all = false;
                continue;
            }
            let mut hash = DefaultHasher::new();
            hash.write(&bytes);
            let name = path.strip_prefix(copy).unwrap_or(&path).to_path_buf();
            let number = hash.finish();
            if seen.get(&name) != Some(&number) {
                all &= file.set_modified(now).is_ok();
            }
            now_seen.insert(name, number);
        }
        *seen = now_seen;
        all
    }
}

/// Removes a file, link or folder, without following links.
pub fn remove(path: &Path) -> Result<(), String> {
    let result = match fs::symlink_metadata(path) {
        Err(_) => return Ok(()),
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    };
    result.map_err(|e| format!("cannot remove {}: {e}", path.display()))
}

fn find_git(dir: &Path) -> Result<Option<PathBuf>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if entry.file_name().eq_ignore_ascii_case(".git") {
            return Ok(Some(path));
        }
        // file_type does not follow links.
        if entry.file_type().is_ok_and(|t| t.is_dir())
            && let Some(found) = find_git(&path)?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// True when a link at `path` pointing to `target` stays inside the project.
pub fn link_stays_inside(path: &str, target: &str) -> bool {
    let mut depth = Path::new(path).components().count() as i64 - 1;
    for part in Path::new(target).components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::ParentDir => depth -= 1,
            Component::CurDir => {}
            _ => return false,
        }
        if depth < 0 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newer_main_branch_counts() {
        let dir = tempfile::tempdir().unwrap();
        let at = |args: &[&str]| {
            let name = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
            git(dir.path(), &[&name[..], args].concat()).unwrap()
        };
        at(&["init", "-q", "-b", "main"]);
        at(&["commit", "-q", "--allow-empty", "-m", "one"]);
        assert_eq!(main_ref(dir.path()).unwrap(), "refs/heads/main");
        at(&["commit", "-q", "--allow-empty", "-m", "two"]);
        at(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        at(&["update-ref", "refs/heads/main", "HEAD~1"]);
        assert_eq!(main_ref(dir.path()).unwrap(), "refs/remotes/origin/main");
        // Work that was not pushed yet must not be lost from view.
        at(&["commit", "-q", "--allow-empty", "-m", "mine"]);
        assert_eq!(main_ref(dir.path()).unwrap(), "refs/heads/main");
    }

    #[test]
    fn a_kept_build_goes_into_the_next_copy_and_nothing_else_does() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::reopen(dir.path(), "base");
        fs::create_dir_all(ws.files.join("src")).unwrap();
        fs::write(ws.files.join("src/a.rs"), "one").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(1_000);
        let file = fs::File::options()
            .write(true)
            .open(ws.files.join("src/a.rs"));
        file.unwrap().set_modified(old).unwrap();
        let keep = ["target".to_string(), "linked".to_string()];
        let copy = ws.snapshot_keeping("asked", &keep).unwrap();
        // What a check leaves behind: a build, another file, and a link with a kept name.
        fs::create_dir_all(copy.join("target/deps")).unwrap();
        fs::write(copy.join("target/deps/built"), "slow work").unwrap();
        fs::write(copy.join("report.txt"), "left behind").unwrap();
        fs::write(copy.join("src/a.rs"), "changed by a check").unwrap();
        std::os::unix::fs::symlink("/usr", copy.join("linked")).unwrap();

        let next = ws.snapshot_keeping("asked", &keep).unwrap();
        assert_eq!(next, copy, "a build tool wants the same place again");
        let read = |name: &str| fs::read_to_string(next.join(name)).ok();
        assert_eq!(read("target/deps/built").as_deref(), Some("slow work"));
        assert_eq!(read("src/a.rs").as_deref(), Some("one"));
        assert_eq!(read("report.txt"), None);
        assert!(fs::symlink_metadata(next.join("linked")).is_err());
        assert!(!dir.path().join("asked-kept").exists());
        // Otherwise the build tool would take every file for a changed one.
        let time = |dir: &Path| {
            fs::metadata(dir.join("src/a.rs"))
                .unwrap()
                .modified()
                .unwrap()
        };
        let first = time(&next);
        assert_eq!(time(&ws.snapshot_keeping("asked", &keep).unwrap()), first);
        // New content with an old time must not look like the file that was built.
        fs::write(ws.files.join("src/a.rs"), "two").unwrap();
        let file = fs::File::options()
            .write(true)
            .open(ws.files.join("src/a.rs"));
        file.unwrap()
            .set_modified(old - Duration::from_secs(500))
            .unwrap();
        let changed = time(&ws.snapshot_keeping("asked", &keep).unwrap());
        assert!(changed > first && changed > old + Duration::from_secs(900));

        // The same for a file without permission to write.
        fs::write(ws.files.join("src/a.rs"), "three").unwrap();
        let file = fs::File::options()
            .write(true)
            .open(ws.files.join("src/a.rs"));
        file.unwrap().set_modified(old).unwrap();
        let closed = std::os::unix::fs::PermissionsExt::from_mode(0o444);
        fs::set_permissions(ws.files.join("src/a.rs"), closed).unwrap();
        let locked = ws.snapshot_keeping("asked", &keep).unwrap();
        assert!(time(&locked) >= changed && locked.join("target/deps/built").exists());

        // Files of the agent with the same name come first, and a proof starts from nothing.
        fs::create_dir(ws.files.join("target")).unwrap();
        let mine = ws.snapshot_keeping("asked", &keep).unwrap();
        assert!(!mine.join("target/deps").exists());
        fs::create_dir_all(mine.join("target/deps")).unwrap();
        fs::remove_dir(ws.files.join("target")).unwrap();
        let proof = ws.snapshot("proof").unwrap();
        assert!(!proof.join("target").exists());
        assert!(
            !ws.snapshot_keeping("asked", &[])
                .unwrap()
                .join("target")
                .exists()
        );
    }

    #[test]
    fn a_build_is_dropped_when_a_changed_file_cannot_be_told_as_changed() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::reopen(dir.path(), "base");
        fs::create_dir_all(&ws.files).unwrap();
        let keep = ["target".to_string()];
        let copy = ws.snapshot_keeping("asked", &keep).unwrap();
        fs::create_dir(copy.join("target")).unwrap();
        fs::write(copy.join("closed"), "x").unwrap();
        assert!(ws.renew_times(&copy));
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o000);
        fs::set_permissions(copy.join("closed"), mode).unwrap();
        // The owner of a test on a build server may be allowed to read everything.
        if fs::read(copy.join("closed")).is_err() {
            assert!(!ws.renew_times(&copy));
        }
    }

    #[test]
    fn links_out_are_seen() {
        assert!(link_stays_inside("a/b", "../c"));
        assert!(!link_stays_inside("a/b", "../../c"));
        assert!(!link_stays_inside("a", "/etc/passwd"));
        assert!(!link_stays_inside("a", "../a"));
    }
}
