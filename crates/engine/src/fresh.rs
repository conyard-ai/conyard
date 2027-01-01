//! Gets the newest code from `origin` before a task starts.

use crate::publish::tool;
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
