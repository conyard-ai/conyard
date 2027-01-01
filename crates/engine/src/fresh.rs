//! Gets the newest code from `origin` before a task starts.

use crate::publish::tool;
use crate::workspace::git_index;
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

/// Several workers look at the same time, and each look must not ask the network.
const FETCH_GAP: Duration = Duration::from_secs(60);

/// A file in the folder of git, with the time of the last fetch by Conyard. The one of git itself
/// also changes when somebody fetches from another place or only one branch.
const MARK: &str = "conyard-fetched";

/// Gets the newest code from `origin`, at most once every `FETCH_GAP`.
/// False when there is no `origin`, or when the last fetch is still recent.
pub(crate) fn fetch(root: &Path, now: SystemTime) -> Result<bool, String> {
    let remotes = tool("git", &["remote"], root)?;
    if !remotes.lines().any(|name| name.trim() == "origin") {
        return Ok(false);
    }
    let path = tool("git", &["rev-parse", "--git-path", MARK], root)?;
    let path = root.join(path.trim());
    // A time in the future counts as old, so it never hides new code.
    if let Ok(at) = fs::metadata(&path).and_then(|m| m.modified())
        && now.duration_since(at).is_ok_and(|age| age < FETCH_GAP)
    {
        return Ok(false);
    }
    tool("git", &["fetch", "-q", "origin"], root)?;
    // Without the mark the next look only fetches again.
    let _ = fs::write(&path, "");
    Ok(true)
}

/// Does the proven change still fit the newer commit of the main branch?
#[derive(Debug, PartialEq)]
pub enum Joined {
    /// The change rests on the newest commit itself.
    Same,
    /// The change fits, and `out` holds the new change from `newest`.
    Fits,
    /// The newest commit holds the work already.
    Empty,
    /// The change fights with the newest commit in these files.
    Clash(Vec<String>),
}

/// Joins the proven change (`base` with `patch`) and `newest` of the main branch, and says whether
/// it still fits. All git work goes through an index file of our own, so no file of the project,
/// its index or its history changes; the index file is gone on every way out.
pub fn join(
    root: &Path,
    index: &Path,
    base: &str,
    newest: &str,
    patch: &Path,
    out: &Path,
) -> Result<Joined, String> {
    let done = if base == newest {
        Ok(Joined::Same)
    } else {
        join_it(root, index, newest, patch, out)
    };
    let _ = fs::remove_file(index);
    done
}

fn join_it(
    root: &Path,
    index: &Path,
    newest: &str,
    patch: &Path,
    out: &Path,
) -> Result<Joined, String> {
    let file = patch
        .to_str()
        .ok_or("the patch path is not text")?
        .to_string();
    git_index(root, &["read-tree", newest], index)?;
    let args = [
        "apply",
        "--cached",
        "--3way",
        "--binary",
        "--whitespace=nowarn",
        file.as_str(),
    ];
    if git_index(root, &args, index).is_err() {
        let files = clashes(root, index)?;
        if !files.is_empty() {
            return Ok(Joined::Clash(files));
        }
        // git named no file, so its own words are the only reason.
        return Err(git_index(root, &args, index)?);
    }
    let tree = git_index(root, &["write-tree"], index)?.trim().to_string();
    let rev = format!("{newest}^{{tree}}");
    let now = git_index(root, &["rev-parse", rev.as_str()], index)?
        .trim()
        .to_string();
    if tree == now {
        return Ok(Joined::Empty);
    }
    let write = format!(
        "--output={}",
        out.to_str().ok_or("the output path is not text")?
    );
    git_index(
        root,
        &[
            "diff",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            write.as_str(),
            newest,
            tree.as_str(),
        ],
        index,
    )?;
    Ok(Joined::Fits)
}

/// The files git left unmerged, each once and sorted.
fn clashes(root: &Path, index: &Path) -> Result<Vec<String>, String> {
    let mut files: Vec<String> = git_index(root, &["ls-files", "-u"], index)?
        .lines()
        .filter_map(|line| line.split_once('\t').map(|(_, name)| name.to_string()))
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

/// git may not read the settings of the user inside a lock, so Conyard skips these when it checks
/// itself.
#[cfg(test)]
mod needs_lock {
    use super::{FETCH_GAP, MARK, fetch};
    use crate::workspace::git;
    use std::{
        fs,
        path::{Path, PathBuf},
        time::SystemTime,
    };

    fn commit(dir: &Path, file: &str) -> String {
        fs::write(dir.join(file), "code\n").unwrap();
        git(dir, &["add", file]).unwrap();
        git(
            dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "new",
            ],
        )
        .unwrap();
        git(dir, &["rev-parse", "HEAD"]).unwrap().trim().into()
    }

    fn init(dir: &Path) {
        git(dir, &["init", "-q", "-b", "main"]).unwrap();
        commit(dir, "first.txt");
    }

    struct Pair {
        _tmp: tempfile::TempDir,
        origin: PathBuf,
        local: PathBuf,
    }

    fn pair() -> Pair {
        let tmp = tempfile::tempdir().unwrap();
        let origin = tmp.path().join("origin");
        let local = tmp.path().join("local");
        fs::create_dir(&origin).unwrap();
        init(&origin);
        git(
            tmp.path(),
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                local.to_str().unwrap(),
            ],
        )
        .unwrap();
        Pair {
            _tmp: tmp,
            origin,
            local,
        }
    }

    /// The newest commit of the origin that this copy knows.
    fn known(p: &Pair) -> String {
        let commit = git(&p.local, &["rev-parse", "origin/main"]).unwrap();
        commit.trim().into()
    }

    fn mark(p: &Pair) -> PathBuf {
        let rel = git(&p.local, &["rev-parse", "--git-path", MARK])
            .unwrap()
            .trim()
            .to_string();
        p.local.join(rel)
    }

    fn set_mark(path: &Path, at: SystemTime) {
        let f = fs::File::create(path).unwrap();
        f.set_modified(at).unwrap();
    }

    #[test]
    fn a_commit_in_origin_is_known_after_the_fetch() {
        let p = pair();
        let before = known(&p);
        assert!(fetch(&p.local, SystemTime::now()).unwrap());
        let made = commit(&p.origin, "later.txt");
        assert_ne!(made, before);
        set_mark(&mark(&p), SystemTime::now() - FETCH_GAP * 2);
        assert!(fetch(&p.local, SystemTime::now()).unwrap());
        assert_eq!(known(&p), made);
    }

    #[test]
    fn a_recent_fetch_is_not_repeated_but_two_minutes_later_is() {
        let p = pair();
        let before = known(&p);
        assert!(fetch(&p.local, SystemTime::now()).unwrap());
        let made = commit(&p.origin, "later.txt");
        assert!(!fetch(&p.local, SystemTime::now()).unwrap());
        assert_eq!(known(&p), before);
        // A time in the future also counts as old.
        set_mark(&mark(&p), SystemTime::now() + FETCH_GAP * 2);
        assert!(fetch(&p.local, SystemTime::now()).unwrap());
        assert_eq!(known(&p), made);
        let newest = commit(&p.origin, "newest.txt");
        assert!(fetch(&p.local, SystemTime::now() + FETCH_GAP * 2).unwrap());
        assert_eq!(known(&p), newest);
    }

    #[test]
    fn a_fetch_from_another_place_does_not_count() {
        let p = pair();
        let made = commit(&p.origin, "later.txt");
        let other = pair();
        let from = other.origin.to_str().unwrap();
        git(&p.local, &["fetch", "-q", from, "main"]).unwrap();
        assert!(fetch(&p.local, SystemTime::now()).unwrap());
        assert_eq!(known(&p), made);
    }

    #[test]
    fn no_origin_gives_false() {
        let tmp = tempfile::tempdir().unwrap();
        init(tmp.path());
        assert!(!fetch(tmp.path(), SystemTime::now()).unwrap());
        assert!(!tmp.path().join(".git/FETCH_HEAD").exists());
    }

    #[test]
    fn a_gone_origin_gives_an_error() {
        let p = pair();
        fs::remove_dir_all(&p.origin).unwrap();
        set_mark(&mark(&p), SystemTime::now() - FETCH_GAP * 2);
        assert!(fetch(&p.local, SystemTime::now()).is_err());
    }
}

/// Each test builds a small project in a temporary folder and asks whether the change fits.
#[cfg(test)]
mod tests {
    use super::{Joined, join};
    use crate::workspace::git;
    use std::{fs, path::Path};

    /// A project with one file, and its last commit.
    fn project(dir: &Path, file: &str, text: &str) -> String {
        git(dir, &["init", "-q", "-b", "main"]).unwrap();
        commit(dir, file, text)
    }

    fn commit(dir: &Path, file: &str, text: &str) -> String {
        fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", file]).unwrap();
        git(
            dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "new",
            ],
        )
        .unwrap();
        git(dir, &["rev-parse", "HEAD"]).unwrap().trim().into()
    }

    /// The change of `file` against `base`, saved as a patch; the project stays clean.
    fn make_patch(dir: &Path, base: &str, file: &str, text: &str, into: &Path) {
        fs::write(dir.join(file), text).unwrap();
        fs::write(into, git(dir, &["diff", base]).unwrap()).unwrap();
        git(dir, &["checkout", "--", file]).unwrap();
    }

    fn clean(dir: &Path) -> bool {
        git(dir, &["status", "--porcelain"])
            .unwrap()
            .trim()
            .is_empty()
    }

    #[test]
    fn a_change_in_another_place_joins_and_holds_both() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("repo");
        let work = tmp.path().join("work");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&work).unwrap();
        let base = project(&dir, "f.txt", "one\ntwo\nthree\n");
        let newest = commit(&dir, "f.txt", "one\ntwo\nmain\n");
        let patch = work.join("change.diff");
        make_patch(&dir, &base, "f.txt", "patched\ntwo\nthree\n", &patch);
        let index = work.join("index");
        let out = work.join("out.diff");
        assert_eq!(
            join(&dir, &index, &base, &newest, &patch, &out).unwrap(),
            Joined::Fits
        );
        let text = fs::read_to_string(&out).unwrap();
        // The new change, and the main change kept beside it.
        assert!(text.contains("+patched") && text.contains(" main"));
        assert!(clean(&dir));
        assert!(!index.exists());
    }

    #[test]
    fn the_same_line_gives_clash_with_the_file_name() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("repo");
        let work = tmp.path().join("work");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&work).unwrap();
        let base = project(&dir, "f.txt", "one\ntwo\nthree\n");
        let newest = commit(&dir, "f.txt", "one\ntwo\nmain\n");
        let patch = work.join("change.diff");
        make_patch(&dir, &base, "f.txt", "one\ntwo\npatched\n", &patch);
        let index = work.join("index");
        let out = work.join("out.diff");
        assert_eq!(
            join(&dir, &index, &base, &newest, &patch, &out).unwrap(),
            Joined::Clash(vec!["f.txt".into()])
        );
        assert!(!out.exists());
        assert!(!index.exists());
        assert!(clean(&dir));
    }

    #[test]
    fn work_that_is_in_the_main_branch_already_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("repo");
        let work = tmp.path().join("work");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&work).unwrap();
        let base = project(&dir, "f.txt", "one\n");
        let newest = commit(&dir, "f.txt", "one\nmain\n");
        let patch = work.join("change.diff");
        make_patch(&dir, &base, "f.txt", "one\nmain\n", &patch);
        let index = work.join("index");
        let out = work.join("out.diff");
        assert_eq!(
            join(&dir, &index, &base, &newest, &patch, &out).unwrap(),
            Joined::Empty
        );
        assert!(!out.exists());
        assert!(!index.exists());
        assert!(clean(&dir));
    }

    #[test]
    fn the_same_commit_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("repo");
        let work = tmp.path().join("work");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&work).unwrap();
        let base = project(&dir, "f.txt", "one\ntwo\nthree\n");
        let patch = work.join("change.diff");
        make_patch(&dir, &base, "f.txt", "patched\ntwo\nthree\n", &patch);
        let index = work.join("index");
        let out = work.join("out.diff");
        assert_eq!(
            join(&dir, &index, &base, &base, &patch, &out).unwrap(),
            Joined::Same
        );
        assert!(!out.exists());
        assert!(!index.exists());
        assert!(clean(&dir));
    }
}
