//! `conyard sync` keeps reading the other tasks when one pull request fails.

mod own_home;

use conyard_engine::{
    ci::{Ci, FailedCheck},
    intake::Contract,
    queue::{CodeReview, Ending, New, Owner, Queue, State},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const GH: &str = r#"#!/bin/bash
if [ "$1 $2" = "api user" ]; then echo me; exit 0; fi
case "$3" in
  *pull/1) echo "no network" >&2; exit 1 ;;
  *pull/2) echo '{"state":"CLOSED","reviewDecision":null,"latestReviews":[],"headRefOid":"c2","reviews":[]}' ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
esac
"#;

const REVIEW_GH: &str = r#"#!/bin/bash
echo "$*" >> "$(dirname "$0")/../gh.log"
case "$1 $2" in
  "api user") echo me ;;
  "pr view")
    case "$3" in
      *pull/3) echo '{"state":"OPEN","reviewDecision":null,"latestReviews":[],"headRefOid":"head3","reviews":[{"author":{"login":"me"},"body":"AI review\n<!-- conyard-review head3 findings=2 -->"}]}' ;;
      *pull/4) echo '{"state":"OPEN","reviewDecision":null,"latestReviews":[],"headRefOid":"head4","reviews":[]}' ;;
      *) echo "unexpected: $*" >&2; exit 9 ;;
    esac ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
esac
"#;

const ISSUE_GH: &str = r#"#!/bin/bash
echo "$PWD $*" >> "$(dirname "$0")/../gh.log"
case "$3" in
  19) echo "no network" >&2; exit 1 ;;
  *) echo '{"state":"CLOSED","stateReason":"COMPLETED"}' ;;
esac
"#;

fn review_task(queue: &mut Queue, project: &Path, key: &str, url: &str) -> i64 {
    let contract =
        Contract::parse("goal='Fix it'\ndone_when='d'\npaths=['a']\nkind='code'").unwrap();
    let new = New {
        project,
        source: "test",
        source_key: key,
        contract: &contract,
        worker: None,
        priority: 0,
    };
    let id = queue.add(&new).unwrap().0;
    let owner = Owner {
        pid: 1,
        started: "x".into(),
    };
    let claim = queue
        .claim(Some(id), &owner, |_| Ok(("w".into(), "sha".into())))
        .unwrap()
        .unwrap();
    queue.step(&claim, State::Checking).unwrap();
    let end = Ending {
        state: State::Review,
        reason: None,
        session: None,
        patch: None,
        tokens_in: 0,
        tokens_out: 0,
    };
    queue.finish(&claim, &end).unwrap();
    queue.reserve(id, "b", "c").unwrap();
    queue.record_pull_request(id, url).unwrap();
    id
}

/// A small real project whose `origin` holds one newer commit not yet fetched here.
fn project_with_origin(dir: &Path, name: &str) -> (PathBuf, String) {
    let (origin, work, project) = (
        dir.join(format!("{name}.git")),
        dir.join(format!("{name}-work")),
        dir.join(name),
    );
    fs::create_dir_all(&origin).unwrap();
    fs::create_dir_all(&work).unwrap();
    let o = origin.display().to_string();
    for args in [
        &["init", "-q", "--bare"][..],
        &["symbolic-ref", "HEAD", "refs/heads/main"],
    ] {
        git(&origin, args);
    }
    git(&work, &["init", "-q", "-b", "main"]);
    fs::write(work.join("a"), "one\n").unwrap();
    for args in [
        &["add", "a"][..],
        &["commit", "-q", "-m", "first"],
        &["remote", "add", "origin", &o],
        &["push", "-q", "origin", "main"],
    ] {
        git(&work, args);
    }
    let clone = project.display().to_string();
    git(dir, &["clone", "-q", &o, &clone]);
    fs::write(work.join("a"), "two\n").unwrap();
    git(&work, &["commit", "-q", "-am", "second"]);
    git(&work, &["push", "-q", "origin", "main"]);
    let newest = git(&work, &["rev-parse", "HEAD"]);
    (project.canonicalize().unwrap(), newest)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = own_home::git(dir).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {} {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn a_broken_first_pull_request_does_not_stop_the_second() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&home).unwrap();
    let mut queue = Queue::open(&home).unwrap();
    let first = review_task(&mut queue, &project, "one", "https://example.test/pull/1");
    let second = review_task(&mut queue, &project, "two", "https://example.test/pull/2");
    drop(queue);

    let bin = dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    fs::write(&gh, GH).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = own_home::conyard(dir.path())
        .arg("sync")
        .current_dir(&project)
        .env("CONYARD_HOME", &home)
        .env("PATH", path)
        .output()
        .unwrap();

    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success(), "{text}");
    assert!(text.contains(&format!("Task {first}")), "{text}");
    assert!(text.contains("no network"), "{text}");
    assert!(
        text.contains(&format!("Task {second} is now rejected")),
        "{text}"
    );

    let queue = Queue::open(&home).unwrap();
    assert_eq!(queue.task(first).unwrap().state, State::Review);
    assert_eq!(queue.task(second).unwrap().state, State::Rejected);
}

#[test]
fn a_completed_issue_frees_the_task_that_waited_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let (project, newest) = project_with_origin(dir.path(), "project");
    assert_ne!(git(&project, &["rev-parse", "origin/main"]), newest);
    fs::create_dir_all(&home).unwrap();

    let contract = Contract::parse(
        "goal='Fix it'\ndone_when='d'\npaths=['a']\nkind='code'\nafter=[3, 17, 19]",
    )
    .unwrap();
    let owner = Owner {
        pid: 1,
        started: "x".into(),
    };
    {
        let mut queue = Queue::open(&home).unwrap();
        let new = New {
            project: &project,
            source: "test",
            source_key: "waiting",
            contract: &contract,
            worker: None,
            priority: 0,
        };
        queue.add(&new).unwrap();
    }

    let bin = dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    fs::write(&gh, ISSUE_GH).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    let log = dir.path().join("gh.log");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let sync = || {
        let out = own_home::conyard(dir.path())
            .arg("sync")
            .current_dir(&project)
            .env("CONYARD_HOME", &home)
            .env("PATH", &path)
            .output()
            .unwrap();
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (out.status.success(), text)
    };

    let (ok, text) = sync();
    assert!(!ok, "{text}");
    assert!(!text.contains("Issue 3 could not be read"), "{text}");
    assert!(text.contains("Issue 19 could not be read"), "{text}");
    assert!(
        text.contains("Issue 17 is done, so tasks that waited for it can start."),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(&log)
            .unwrap_or_else(|e| panic!("{e}: {text}"))
            .trim(),
        format!(
            "{} issue view 3 --json state,stateReason\n\
             {} issue view 17 --json state,stateReason\n\
             {} issue view 19 --json state,stateReason",
            project.display(),
            project.display(),
            project.display()
        )
    );

    let mut queue = Queue::open(&home).unwrap();
    let claim = |queue: &mut Queue| {
        let base = |_: &_| Ok(("w".into(), "sha".into()));
        queue.claim(None, &owner, base).unwrap()
    };
    assert!(claim(&mut queue).is_none(), "issue 19 is still open");
    // The waiting task starts from the code that closed the issue.
    assert_eq!(git(&project, &["rev-parse", "origin/main"]), newest);
    assert_eq!(
        queue.merged_issues().unwrap(),
        vec![
            (project.display().to_string(), "17".into()),
            (project.display().to_string(), "3".into())
        ]
    );

    // GitHub answers again: only the issue that is still awaited is asked, and the task starts.
    fs::write(&gh, ISSUE_GH.replace("  19)", "  none)")).unwrap();
    fs::write(&log, "").unwrap();
    let (ok, text) = sync();
    assert!(ok, "{text}");
    assert_eq!(
        text.lines().next(),
        Some("Issue 19 is done, so tasks that waited for it can start."),
        "{text}"
    );
    assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);
    assert!(claim(&mut queue).is_some());
}

#[test]
fn sync_records_our_review_of_the_newest_commit() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let project = project.canonicalize().unwrap();
    fs::create_dir_all(&home).unwrap();
    let mut queue = Queue::open(&home).unwrap();
    review_task(
        &mut queue,
        &project,
        "reviewed",
        "https://example.test/pull/3",
    );
    review_task(
        &mut queue,
        &project,
        "unread",
        "https://example.test/pull/4",
    );
    drop(queue);

    let bin = dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    fs::write(&gh, REVIEW_GH).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    let log = dir.path().join("gh.log");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = own_home::conyard(dir.path())
        .arg("sync")
        .current_dir(&project)
        .env("CONYARD_HOME", &home)
        .env("PATH", &path)
        .output()
        .unwrap();
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{text}");

    let calls = fs::read_to_string(&log).unwrap_or_else(|e| panic!("{e}: {text}"));
    assert_eq!(
        calls
            .lines()
            .filter(|line| *line == "api user -q .login")
            .count(),
        1,
        "{calls}"
    );
    assert_eq!(
        calls
            .lines()
            .filter(|line| line.contains("state,reviewDecision,latestReviews,headRefOid,reviews"))
            .count(),
        2,
        "{calls}"
    );

    let queue = Queue::open(&home).unwrap();
    let reviews: Vec<_> = queue
        .summaries()
        .unwrap()
        .into_iter()
        .map(|s| s.code_review)
        .collect();
    assert_eq!(
        reviews,
        vec![Some(CodeReview::Read(Some(2))), Some(CodeReview::Waiting)]
    );
}

/// Runs the real `conyard sync` in `project` with this fake `gh` and returns its errors.
fn failing_sync(dir: &Path, project: &Path, gh_text: &str) -> String {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    fs::write(&gh, gh_text).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = own_home::conyard(dir)
        .arg("sync")
        .current_dir(project)
        .env("CONYARD_HOME", dir.join("home"))
        .env("PATH", &path)
        .output()
        .unwrap();
    assert!(!out.status.success());
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_merge_is_recorded_also_when_our_login_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let mut queue = Queue::open(&dir.path().join("home")).unwrap();
    let id = review_task(
        &mut queue,
        dir.path(),
        "done",
        "https://example.test/pull/2",
    );
    let refuses = GH.replace("then echo me; exit 0;", "then echo refused >&2; exit 1;");
    assert_ne!(refuses, GH);
    let said = failing_sync(dir.path(), dir.path(), &refuses);
    assert!(said.contains("could not be recognised"), "{said}");
    assert_eq!(queue.task(id).unwrap().state, State::Rejected);
}

#[test]
fn a_project_that_is_gone_does_not_hide_the_reviews_of_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let mut queue = Queue::open(&dir.path().join("home")).unwrap();
    let gone = dir.path().join("gone");
    review_task(&mut queue, &gone, "gone", "https://example.test/pull/4");
    let id = review_task(
        &mut queue,
        dir.path(),
        "here",
        "https://example.test/pull/3",
    );
    failing_sync(dir.path(), dir.path(), REVIEW_GH);
    let all = queue.summaries().unwrap();
    let here = all.iter().find(|s| s.id == id).unwrap();
    assert_eq!(here.code_review, Some(CodeReview::Read(Some(2))));
}

#[test]
fn each_project_recognises_the_reviews_of_its_own_account() {
    let dir = tempfile::tempdir().unwrap();
    let mut queue = Queue::open(&dir.path().join("home")).unwrap();
    // The fake `gh` is another person in the folder `other`, as with a second account.
    let gh = REVIEW_GH
        .replace("echo me ;;", "basename \"$PWD\" ;;")
        .replace("\"login\":\"me\"", "\"login\":\"here\"");
    let (here, other) = (dir.path().join("here"), dir.path().join("other"));
    fs::create_dir_all(&here).unwrap();
    fs::create_dir_all(&other).unwrap();
    let foreign = review_task(&mut queue, &other, "other", "https://example.test/pull/3");
    let ours = review_task(&mut queue, &here, "here", "https://example.test/pull/3");
    let gone = dir.path().join("gone");
    review_task(&mut queue, &gone, "gone", "https://example.test/pull/4");
    failing_sync(dir.path(), dir.path(), &gh);
    let all = queue.summaries().unwrap();
    let said = |id| all.iter().find(|s| s.id == id).unwrap().code_review;
    assert_eq!(said(foreign), Some(CodeReview::Waiting));
    assert_eq!(said(ours), Some(CodeReview::Read(Some(2))));
}

#[test]
fn an_issue_is_not_done_before_its_code_could_be_fetched() {
    let dir = tempfile::tempdir().unwrap();
    let (project, _) = project_with_origin(dir.path(), "project");
    fs::rename(dir.path().join("project.git"), dir.path().join("moved.git")).unwrap();
    let mut queue = Queue::open(&dir.path().join("home")).unwrap();
    let contract =
        Contract::parse("goal='g'\ndone_when='d'\npaths=['a']\nkind='code'\nafter=[17]").unwrap();
    let new = New {
        project: &project,
        source: "test",
        source_key: "waiting",
        contract: &contract,
        worker: None,
        priority: 0,
    };
    queue.add(&new).unwrap();
    let said = failing_sync(dir.path(), &project, ISSUE_GH);
    assert!(said.contains("Issue 17"), "{said}");
    assert_eq!(queue.merged_issues().unwrap(), []);

    // Without `origin` the task starts from the project's own main branch, so it need not wait.
    git(&project, &["remote", "remove", "origin"]);
    let out = own_home::conyard(dir.path())
        .arg("sync")
        .current_dir(&project)
        .env("CONYARD_HOME", dir.path().join("home"))
        .env(
            "PATH",
            format!(
                "{}:{}",
                dir.path().join("bin").display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(queue.merged_issues().unwrap().len(), 1);
}

const MERGED_GH: &str = r#"#!/bin/bash
if [ "$1 $2" = "api user" ]; then echo me; exit 0; fi
if [ "$1 $2" = "pr view" ]; then echo '{"state":"MERGED","reviewDecision":null,"latestReviews":[],"headRefOid":"c2","reviews":[]}'; exit 0; fi
echo "unexpected: $*" >&2; exit 9
"#;

fn queued_task(queue: &mut Queue, project: &Path) {
    let contract =
        Contract::parse("goal='Stay queued'\ndone_when='d'\npaths=['a']\nkind='code'").unwrap();
    queue
        .add(&New {
            project,
            source: "test",
            source_key: "queued",
            contract: &contract,
            worker: None,
            priority: 0,
        })
        .unwrap();
}

fn sync_out(dir: &Path, project: &Path, home: &Path, bin: Option<&Path>) -> String {
    let mut cmd = own_home::conyard(dir);
    cmd.arg("sync")
        .current_dir(project)
        .env("CONYARD_HOME", home);
    if let Some(bin) = bin {
        cmd.env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        );
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn sync_names_one_merged_pull_request_and_not_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let (project, _) = project_with_origin(dir.path(), "project");
    fs::create_dir_all(&home).unwrap();
    let mut queue = Queue::open(&home).unwrap();
    let id = review_task(
        &mut queue,
        &project,
        "merged",
        "https://example.test/pull/2",
    );
    queued_task(&mut queue, &project);
    drop(queue);

    let bin = dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    fs::write(&gh, MERGED_GH).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        sync_out(dir.path(), &project, &home, Some(&bin)),
        format!("Task {id} is now merged.\n")
    );
}

#[test]
fn sync_without_a_change_prints_one_line() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&project).unwrap();
    let mut queue = Queue::open(&home).unwrap();
    queued_task(&mut queue, &project);
    drop(queue);

    assert_eq!(
        sync_out(dir.path(), &project, &home, None),
        "Nothing changed on GitHub.\n"
    );
}

const CI_GH: &str = r#"#!/bin/bash
if [ "$1 $2" = "api user" ]; then echo me; exit 0; fi
case "$5" in *statusCheckRollup*) ;; *) echo "not asked: $*" >&2; exit 9 ;; esac
case "$3" in
  *pull/1)
    if [ -f "$(dirname "$0")/../answered" ]; then
      echo '{"state":"OPEN","reviewDecision":null,"latestReviews":[],"headRefOid":"c1","reviews":[]}'
    else
      echo '{"state":"OPEN","reviewDecision":null,"latestReviews":[],"headRefOid":"c1","reviews":[],"statusCheckRollup":[{"name":"build","status":"COMPLETED","conclusion":"FAILURE"}]}'
      touch "$(dirname "$0")/../answered"
    fi ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
esac
"#;

#[test]
fn sync_keeps_a_failed_check_after_a_sync_without_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&project).unwrap();
    let mut queue = Queue::open(&home).unwrap();
    let id = review_task(&mut queue, &project, "ci", "https://example.test/pull/1");
    drop(queue);

    let bin = dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    fs::write(&gh, CI_GH).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();

    let expected = Ci::Failed(vec![FailedCheck {
        name: "build".into(),
        link: None,
    }]);
    assert_eq!(
        sync_out(dir.path(), &project, &home, Some(&bin)),
        "Nothing changed on GitHub.\n"
    );
    let queue = Queue::open(&home).unwrap();
    let first = queue
        .summaries()
        .unwrap()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap()
        .ci
        .unwrap();
    assert_eq!(first.said, expected);
    let at = first.at.unwrap();
    drop(queue);

    assert_eq!(
        sync_out(dir.path(), &project, &home, Some(&bin)),
        "Nothing changed on GitHub.\n"
    );
    let queue = Queue::open(&home).unwrap();
    let again = queue
        .summaries()
        .unwrap()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap()
        .ci
        .unwrap();
    assert_eq!(again, first);
    assert_eq!(again.at, Some(at));
}
