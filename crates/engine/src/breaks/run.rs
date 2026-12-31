//! Breaks the changed lines of a proven task one at a time and reports the ones no check noticed.

use crate::{
    breaks::{self, Break, Outcome},
    check,
    project::{self, Project},
    queue::Queue,
    run::{self, Place},
    slots::Slots,
    workspace::Workspace,
};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

/// Checks each derived break of a task's patch in one clean copy and prints what the tests saw.
/// Returns false when at least one break was not noticed.
pub fn run(id: i64, max: usize) -> Result<bool, String> {
    let place = Place::find()?;
    let queue = Queue::open_read_only(&place.conyard_home)?;
    let task = queue.task(id)?;
    let patch = queue
        .patch(id)?
        .ok_or_else(|| format!("task {id} has no patch"))?;
    let base = queue.base(id)?;
    let text =
        fs::read_to_string(&patch).map_err(|e| format!("cannot read the patch {patch}: {e}"))?;
    let breaks = breaks::derive(&text, max);
    if breaks.is_empty() {
        println!("Task {id} has no lines that can be broken.");
        return Ok(true);
    }
    let project = run::open_enabled(Path::new(&task.project), &place.conyard_home)?;
    place.locks_hold()?;
    let own = place.conyard_home.join("work").join(run::new_id());
    let work = own.join("breaks");
    // The copy goes when its workspace is dropped, also after an error. Its folder is empty then.
    let judged = judge_breaks(&work, &project, &base, Path::new(&patch), &place, &breaks);
    let _ = fs::remove_dir(&own);
    let judged = judged?;
    let mut noticed = 0;
    let mut unnoticed = 0;
    let mut not_counted = 0;
    for (b, outcome) in &judged {
        let verdict = match outcome {
            Outcome::Noticed => {
                noticed += 1;
                "noticed".to_string()
            }
            Outcome::Unnoticed => {
                unnoticed += 1;
                "NOT NOTICED".to_string()
            }
            Outcome::NotCounted(why) => {
                not_counted += 1;
                format!("not counted ({why})")
            }
        };
        println!("{verdict} {}:{}", b.file, b.line);
        println!("  - {}", b.old_line);
        println!("  + {}", b.broken_line);
    }
    println!(
        "{} breaks: {noticed} noticed, {unnoticed} not noticed, {not_counted} not counted.",
        judged.len()
    );
    Ok(unnoticed == 0)
}

/// One clean copy with the patch, checked once unbroken and once for each break.
fn judge_breaks(
    work: &Path,
    project: &Project,
    base: &str,
    patch: &Path,
    place: &Place,
    breaks: &[Break],
) -> Result<Vec<(Break, Outcome)>, String> {
    let ws = Workspace::new(work, &project.root, &project.main_ref, base)?;
    let files = ws.fresh(Some(patch))?;
    let tmp = ws.root.join("check-tmp");
    let slots = place.slots(&crate::work::stopping);
    let report = check::run(&project.config, &place.home, &files, &tmp, &slots)?;
    if !report.passed {
        return Err(format!(
            "the patch of this task does not pass its checks, so breaks cannot be judged:\n{}",
            report.brief(2000).trim_end()
        ));
    }
    let mut judged = Vec::with_capacity(breaks.len());
    for b in breaks {
        let outcome = one(b, &files, &project.config, place, &tmp, &slots)?;
        judged.push((b.clone(), outcome));
    }
    Ok(judged)
}

/// The file of a break inside the copy. An absolute path would replace the folder of the copy,
/// and `..` or a link would leave it, so the break would land in a real file.
fn inside(files: &Path, file: &str) -> Result<PathBuf, String> {
    let unsafe_path = || format!("break names an unsafe path: {file}");
    let parts = Path::new(file).components();
    if !{ parts }.all(|part| matches!(part, Component::Normal(_))) {
        return Err(unsafe_path());
    }
    let real = |path: &Path| {
        path.canonicalize()
            .map_err(|e| format!("cannot find {file}: {e}"))
    };
    let path = real(&files.join(file))?;
    if !path.starts_with(real(files)?) {
        return Err(unsafe_path());
    }
    Ok(path)
}

/// Writes one broken line, runs the checks, and always puts the old text back.
fn one(
    b: &Break,
    files: &Path,
    config: &project::Config,
    place: &Place,
    tmp: &Path,
    slots: &Slots,
) -> Result<Outcome, String> {
    let path = inside(files, &b.file)?;
    let old = fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", b.file))?;
    let broken = breaks::apply(&old, b)?;
    let checked = (|| -> Result<Outcome, String> {
        fs::write(&path, &broken).map_err(|e| format!("cannot write {}: {e}", b.file))?;
        let report = check::run(config, &place.home, files, tmp, slots)?;
        Ok(breaks::judge(&report))
    })();
    let restored = fs::write(&path, &old).map_err(|e| format!("cannot restore {}: {e}", b.file));
    match (checked, restored) {
        (Ok(outcome), Ok(())) => Ok(outcome),
        (Err(why), _) => Err(why),
        (Ok(_), Err(why)) => Err(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_break_never_leaves_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("copy");
        fs::create_dir_all(files.join("src")).unwrap();
        fs::write(files.join("src/a.rs"), "a").unwrap();
        let outside = dir.path().join("real.rs");
        fs::write(&outside, "real").unwrap();
        std::os::unix::fs::symlink(&outside, files.join("src/link.rs")).unwrap();
        assert!(inside(&files, "src/a.rs").unwrap().ends_with("src/a.rs"));
        let absolute = outside.display().to_string();
        for file in [
            absolute.as_str(),
            "../real.rs",
            "src/../../real.rs",
            "src/link.rs",
        ] {
            let why = inside(&files, file).unwrap_err();
            assert!(why.contains("unsafe path"), "{file}: {why}");
        }
        assert!(inside(&files, "src/gone.rs").is_err());
    }
}
