//! Says whether a proven change still holds on the newest commit of the main branch.

use crate::{
    check::Report,
    fresh::{self, Joined},
    workspace::{Workspace, git_index},
};
use std::{fs, path::Path};

/// What became of a proven change on the newest commit of the main branch.
#[derive(Debug, PartialEq)]
pub enum Recheck {
    /// The change rests on the newest commit itself.
    Same,
    /// The newest commit holds the work already.
    Done,
    /// The joined change passed the checks on the newest code.
    Holds,
    /// Why the change no longer holds.
    Broken(String),
}

/// Says whether `patch`, proven on `base`, still holds on `newest` of the main branch.
/// `check` sees one clean copy with the joined change; no real check runs here.
/// `out` keeps the joined change only when it holds.
#[allow(clippy::too_many_arguments)]
pub fn recheck(
    work: &Path,
    root: &Path,
    main_ref: &str,
    base: &str,
    newest: &str,
    patch: &Path,
    out: &Path,
    check: impl FnOnce(&Workspace, &Path) -> Result<Report, String>,
) -> Result<Recheck, String> {
    let result = (|| {
        // A patch we cannot read is our own mistake, not a fight with the newest code.
        let _ = fs::read(patch)
            .map_err(|e| format!("cannot read the patch {}: {e}", patch.display()))?;
        fs::create_dir_all(work).map_err(|e| format!("cannot prepare {}: {e}", work.display()))?;
        let index = work.join("index");
        match fresh::join(root, &index, base, newest, patch, out) {
            Ok(Joined::Same) => Ok(Recheck::Same),
            Ok(Joined::Empty) => Ok(Recheck::Done),
            Ok(Joined::Clash(files)) => Ok(Recheck::Broken(format!(
                "It no longer fits the newest code in: {}",
                files.join(", ")
            ))),
            Err(why) if why.starts_with("git apply failed") && fits(root, &index, base, patch) => {
                Ok(Recheck::Broken(format!(
                    "It no longer fits the newest code: {why}"
                )))
            }
            // A damaged patch, a full disk or a missing commit says nothing about the change.
            Err(why) => Err(why),
            Ok(Joined::Fits) => check_joined(work, root, main_ref, newest, out, check),
        }
    })();
    if !matches!(result, Ok(Recheck::Holds)) {
        let _ = fs::remove_file(out);
    }
    result
}

/// Whether `patch` still applies to the commit it was made on. Then the patch and git are fine,
/// and only the newer code can be the reason that it does not apply there.
fn fits(root: &Path, index: &Path, base: &str, patch: &Path) -> bool {
    let apply = ["apply", "--cached", "--binary", "--whitespace=nowarn"];
    let done = patch.to_str().is_some_and(|file| {
        git_index(root, &["read-tree", base], index).is_ok()
            && git_index(root, &[&apply[..], &[file]].concat(), index).is_ok()
    });
    let _ = fs::remove_file(index);
    done
}

fn check_joined(
    work: &Path,
    root: &Path,
    main_ref: &str,
    newest: &str,
    out: &Path,
    check: impl FnOnce(&Workspace, &Path) -> Result<Report, String>,
) -> Result<Recheck, String> {
    // Workspace::new removes its own root on drop, so keep it away from `out` and `patch`.
    let space = work.join("space");
    let ws = Workspace::new(&space, root, main_ref, newest)?;
    let files = ws.fresh(Some(out))?;
    let report = check(&ws, &files)?;
    if !report.passed {
        return Ok(Recheck::Broken(format!(
            "Together with the newest code the checks fail\n{}",
            report.brief(2000)
        )));
    }
    if let Some(doubt) = &report.doubt {
        return Ok(Recheck::Broken(format!("{doubt}\n{}", report.brief(2000))));
    }
    Ok(Recheck::Holds)
}

#[cfg(test)]
mod tests {
    use super::{Recheck, recheck};
    use crate::{
        check::{Report, Step},
        workspace::{Workspace, git},
    };
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    /// A project with two base files, a patch against `base`, and a newer main commit.
    struct Setup {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        work: PathBuf,
        patch: PathBuf,
        out: PathBuf,
        base: String,
        newest: String,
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

    fn setup(agent: &[(&str, &str)], main: &[(&str, &str)]) -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        let work = tmp.path().join("work");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&work).unwrap();
        git(&root, &["init", "-q", "-b", "main"]).unwrap();
        commit(&root, "f.txt", "one\ntwo\nthree\n");
        let base = commit(&root, "g.txt", "a\nb\nc\n");
        for (file, text) in agent {
            fs::write(root.join(file), text).unwrap();
            git(&root, &["add", file]).unwrap();
        }
        let patch = work.join("change.diff");
        fs::write(
            &patch,
            git(&root, &["diff", "--cached", "--binary", &base]).unwrap(),
        )
        .unwrap();
        git(&root, &["reset", "-q", "--hard", "HEAD"]).unwrap();
        let mut newest = git(&root, &["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();
        for (file, text) in main {
            newest = commit(&root, file, text);
        }
        let out = work.join("out.diff");
        Setup {
            _tmp: tmp,
            root,
            work,
            patch,
            out,
            base,
            newest,
        }
    }

    fn report(passed: bool, doubt: Option<&str>) -> Report {
        Report {
            passed,
            tests: Default::default(),
            output: "the log\n".into(),
            ms: 1,
            doubt: doubt.map(str::to_string),
            steps: vec![Step {
                command: "cargo test".into(),
                passed,
                ended: "exit 0".into(),
                output: "the log\n".into(),
            }],
            touched: vec![],
        }
    }

    fn untouched(s: &Setup) {
        assert_eq!(git(&s.root, &["status", "--porcelain"]).unwrap().trim(), "");
        assert_eq!(
            git(&s.root, &["rev-parse", "HEAD"]).unwrap().trim(),
            s.newest
        );
        assert!(!s.work.join("index").exists());
        assert!(!s.out.exists());
    }

    fn call(
        s: &Setup,
        check: impl FnOnce(&Workspace, &Path) -> Result<Report, String>,
    ) -> Result<Recheck, String> {
        recheck(
            &s.work,
            &s.root,
            "refs/heads/main",
            &s.base,
            &s.newest,
            &s.patch,
            &s.out,
            check,
        )
    }

    #[test]
    fn the_same_commit_needs_no_check() {
        let s = setup(&[("f.txt", "patched\ntwo\nthree\n")], &[]);
        assert_eq!(
            call(&s, |_, _| panic!("must not check")).unwrap(),
            Recheck::Same
        );
        untouched(&s);
    }

    #[test]
    fn work_that_is_there_already_needs_no_check() {
        let s = setup(
            &[("f.txt", "patched\ntwo\nthree\n")],
            &[("f.txt", "patched\ntwo\nthree\n")],
        );
        assert_eq!(
            call(&s, |_, _| panic!("must not check")).unwrap(),
            Recheck::Done
        );
        untouched(&s);
    }

    #[test]
    fn a_clash_names_the_files() {
        let s = setup(
            &[
                ("f.txt", "one\ntwo\npatched\n"),
                ("g.txt", "a\nb\npatched\n"),
            ],
            &[("f.txt", "one\ntwo\nmain\n"), ("g.txt", "a\nb\nmain\n")],
        );
        assert_eq!(
            call(&s, |_, _| panic!("must not check")).unwrap(),
            Recheck::Broken("It no longer fits the newest code in: f.txt, g.txt".into())
        );
        untouched(&s);
    }

    #[test]
    fn adding_the_same_new_file_on_both_sides_is_a_git_error() {
        let s = setup(
            &[("new.txt", "from agent\n")],
            &[("new.txt", "from main\n")],
        );
        let why = match call(&s, |_, _| panic!("must not check")).unwrap() {
            Recheck::Broken(why) => why,
            other => panic!("expected Broken, got {other:?}"),
        };
        assert!(
            why.starts_with("It no longer fits the newest code: "),
            "{why}"
        );
        assert!(why.contains("git apply failed"), "{why}");
        untouched(&s);
    }

    #[test]
    fn a_file_that_the_main_branch_changed_and_the_patch_deletes_breaks() {
        let mut s = setup(&[], &[("f.txt", "one\ntwo\nmain\n")]);
        // The deletion is made from the base, as an agent would have made it.
        git(&s.root, &["read-tree", &s.base]).unwrap();
        git(&s.root, &["rm", "-q", "-f", "--cached", "f.txt"]).unwrap();
        let patch = git(&s.root, &["diff", "--cached", "--binary", &s.base]).unwrap();
        fs::write(&s.patch, patch).unwrap();
        git(&s.root, &["reset", "-q", "--hard", "HEAD"]).unwrap();
        s.newest = git(&s.root, &["rev-parse", "HEAD"]).unwrap().trim().into();
        let result = call(&s, |_, _| panic!("must not check")).unwrap();
        assert!(matches!(result, Recheck::Broken(_)), "{result:?}");
        untouched(&s);
    }

    #[test]
    fn a_damaged_patch_or_an_unknown_commit_is_an_error_and_no_clash() {
        let mut s = setup(
            &[("f.txt", "patched\ntwo\nthree\n")],
            &[("g.txt", "a\nb\nmain\n")],
        );
        let whole = fs::read_to_string(&s.patch).unwrap();
        fs::write(&s.patch, &whole[..whole.len() - 12]).unwrap();
        let why = call(&s, |_, _| panic!("must not check")).unwrap_err();
        assert!(why.contains("git apply failed"), "{why}");
        untouched(&s);

        fs::write(&s.patch, whole).unwrap();
        let newest = std::mem::replace(&mut s.newest, "0".repeat(40));
        let why = call(&s, |_, _| panic!("must not check")).unwrap_err();
        assert!(why.contains("read-tree"), "{why}");
        s.newest = newest;
        untouched(&s);
    }

    #[test]
    fn a_missing_patch_file_is_an_error() {
        let s = setup(&[("f.txt", "patched\ntwo\nthree\n")], &[]);
        fs::remove_file(&s.patch).unwrap();
        let why = call(&s, |_, _| panic!("must not check")).unwrap_err();
        assert!(why.contains("cannot read the patch"), "{why}");
        untouched(&s);
    }

    #[test]
    fn a_passing_check_sees_both_changes_and_out_keeps_the_joined_patch() {
        let s = setup(
            &[("f.txt", "patched\ntwo\nthree\n")],
            &[("f.txt", "one\ntwo\nmain\n")],
        );
        let newest = s.newest.clone();
        let result = call(&s, |ws, files| {
            assert_eq!(ws.base, newest);
            let text = fs::read_to_string(files.join("f.txt")).unwrap();
            assert!(text.contains("patched") && text.contains("main"), "{text}");
            Ok(report(true, None))
        })
        .unwrap();
        assert_eq!(result, Recheck::Holds);
        let out = fs::read_to_string(&s.out)
            .unwrap_or_else(|e| panic!("out is missing after Holds: {e}"));
        assert!(
            out.contains("diff --git a/f.txt b/f.txt") && out.contains("+patched"),
            "{out}"
        );
        assert_eq!(git(&s.root, &["status", "--porcelain"]).unwrap().trim(), "");
        assert!(!s.work.join("index").exists());
    }

    #[test]
    fn a_failing_check_breaks_and_removes_out() {
        let s = setup(
            &[("f.txt", "patched\ntwo\nthree\n")],
            &[("f.txt", "one\ntwo\nmain\n")],
        );
        let failed = report(false, None);
        let brief = failed.brief(2000);
        assert_eq!(
            call(&s, |_, _| Ok(failed)).unwrap(),
            Recheck::Broken(format!(
                "Together with the newest code the checks fail\n{brief}"
            ))
        );
        untouched(&s);
    }

    #[test]
    fn a_doubt_breaks_and_removes_out() {
        let s = setup(
            &[("f.txt", "patched\ntwo\nthree\n")],
            &[("f.txt", "one\ntwo\nmain\n")],
        );
        let doubtful = report(true, Some("the tests did not run"));
        let brief = doubtful.brief(2000);
        assert_eq!(
            call(&s, |_, _| Ok(doubtful)).unwrap(),
            Recheck::Broken(format!("the tests did not run\n{brief}"))
        );
        untouched(&s);
    }

    #[test]
    fn a_check_that_cannot_run_is_an_error() {
        let s = setup(
            &[("f.txt", "patched\ntwo\nthree\n")],
            &[("f.txt", "one\ntwo\nmain\n")],
        );
        assert_eq!(
            call(&s, |_, _| Err("the lock broke".into())).unwrap_err(),
            "the lock broke"
        );
        untouched(&s);
    }
}
