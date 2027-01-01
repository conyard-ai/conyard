//! `conyard pull` shows which labelled issues it would take, and changes nothing.

mod own_home;

use conyard_engine::{
    intake::Contract,
    queue::{New, Queue},
};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

/// A ready contract for the tasks that already stand in the queue.
const BLOCK: &str =
    "goal = \"Fix it\"\ndone_when = \"a test passes\"\npaths = [\"a\"]\nkind = \"code\"";

/// The issues of one label: one of mine and ready, one of somebody else, and one of mine
/// and ready again. The bodies hold the contract, as `gh` prints it.
const GH: &str = r#"#!/bin/bash
case "$1 $2" in
  "api user") echo me ;;
  "issue list")
    echo '['
    echo '{"number":12,"title":"Ready issue","url":"u","labels":[{"name":"conyard"}],"author":{"login":"me"},"body":"Text.\n\n```toml\ngoal = \"Fix it\"\ndone_when = \"a test passes\"\npaths = [\"a\"]\nkind = \"code\"\n```"}'
    echo ','
    echo '{"number":13,"title":"Other person","url":"u","labels":[{"name":"conyard"}],"author":{"login":"other"},"body":"Text."}'
    echo ','
    echo '{"number":14,"title":"Known here","url":"u","labels":[{"name":"conyard"}],"author":{"login":"me"},"body":"Text.\n\n```toml\ngoal = \"Fix it\"\ndone_when = \"a test passes\"\npaths = [\"a\"]\nkind = \"code\"\n```"}'
    echo ','
    echo '{"number":15,"title":"Ready elsewhere","url":"u","labels":[{"name":"conyard"}],"author":{"login":"me"},"body":"Text.\n\n```toml\ngoal = \"Fix it\"\ndone_when = \"a test passes\"\npaths = [\"a\"]\nkind = \"code\"\n```"}'
    echo ']'
    ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
esac
"#;

const BAD_GH: &str = "#!/bin/bash\necho \"no network\" >&2\nexit 1\n";

fn task(queue: &mut Queue, project: &Path, key: &str) {
    let contract = Contract::parse(BLOCK).unwrap();
    queue
        .add(&New {
            project,
            source: "github",
            source_key: key,
            contract: &contract,
            worker: None,
            priority: 0,
        })
        .unwrap();
}

/// What the queue holds now, so a look can be shown not to have changed it.
fn snapshot(queue: &Queue) -> Vec<(i64, String, usize)> {
    queue
        .tasks()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t.id,
                t.state.name().to_string(),
                queue.events(t.id).unwrap().len(),
            )
        })
        .collect()
}

fn fake_gh(script: &str, dir: &Path) -> String {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    fs::write(&gh, script).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap())
}

fn git_project(dir: &Path) {
    let done = own_home::git(dir).args(["init", "-q"]).status().unwrap();
    assert!(done.success());
}

#[test]
fn a_database_that_cannot_be_opened_is_an_error_and_not_an_empty_queue() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(home.join("conyard/conyard.db")).unwrap();
    git_project(&home);
    let out = own_home::conyard(&home)
        .arg("pull")
        .current_dir(&home)
        .env("PATH", fake_gh(GH, dir.path()))
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(text.contains("task database"), "{text}");
}

#[test]
fn one_line_for_each_issue_and_the_queue_stays_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let conyard = home.join("conyard");
    // git names a project by its real path, and so does the queue.
    let here = dir.path().canonicalize().unwrap().join("here");
    let below = here.join("src");
    let elsewhere = dir.path().join("elsewhere");
    fs::create_dir_all(&below).unwrap();
    git_project(&here);
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(&home).unwrap();

    let before;
    {
        let mut queue = Queue::open(&conyard).unwrap();
        // One issue number known in this project, one known only in another project.
        task(&mut queue, &here, "14");
        task(&mut queue, &elsewhere, "15");
        before = snapshot(&queue);
    }

    let path = fake_gh(GH, dir.path());
    // A folder below the top of the project is the same project.
    for folder in [&here, &below] {
        let out = own_home::conyard(&home)
            .arg("pull")
            .current_dir(folder)
            .env("PATH", &path)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let wrong = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{text}{wrong}");
        assert!(text.contains("#12 would be taken: Ready issue"), "{text}");
        assert!(
            text.contains("#13 is skipped, it was opened by someone else: Other person"),
            "{text}"
        );
        assert!(text.contains("#14 is skipped,"), "{text}");
        assert!(
            text.contains("#15 would be taken: Ready elsewhere"),
            "{text}"
        );
        assert!(
        text.contains(
            "2 of 4 issues with the label conyard would be taken. This only looks; nothing was added."
        ),
        "{text}"
    );
    }

    let queue = Queue::open(&conyard).unwrap();
    assert_eq!(snapshot(&queue), before, "the look changed the queue");
}

#[test]
fn a_failing_gh_is_reported_and_ends_with_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    git_project(&home);
    let path = fake_gh(BAD_GH, dir.path());
    let out = own_home::conyard(&home)
        .arg("pull")
        .current_dir(&home)
        .env("PATH", path)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(text.contains("no network"), "{text}");
}
