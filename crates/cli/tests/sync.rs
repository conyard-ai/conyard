//! `conyard sync` keeps reading the other tasks when one pull request fails.

use conyard_engine::{
    intake::Contract,
    queue::{Ending, New, Owner, Queue, State},
};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

const GH: &str = r#"#!/bin/bash
case "$3" in
  *pull/1) echo "no network" >&2; exit 1 ;;
  *pull/2) echo '{"state":"CLOSED","reviewDecision":null,"latestReviews":[]}' ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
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
    let out = Command::new(env!("CARGO_BIN_EXE_conyard"))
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
