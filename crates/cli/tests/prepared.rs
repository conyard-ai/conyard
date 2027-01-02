//! `conyard add` refuses a task whose preparation has problems, unless `--anyway` says why.

mod own_home;

use conyard_engine::queue::Queue;
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Output};

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn queue(&self) -> Queue {
        Queue::open(&self.0.path().join("conyard")).unwrap()
    }

    fn call(&self, args: &[&str]) -> Output {
        let mut cmd = own_home::conyard(self.0.path());
        cmd.args(args);
        let bin = self.0.path().join("bin");
        if bin.is_dir() {
            cmd.env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            );
        }
        cmd.output().unwrap()
    }

    fn text(out: &Output) -> String {
        (String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr)).into_owned()
    }
}

/// A committed git project with one file and an approved worker that needs no key.
fn setup(home: &Home) -> (PathBuf, PathBuf) {
    let root = home.0.path().join("project");
    fs::create_dir_all(root.join(".conyard")).unwrap();
    fs::write(
        root.join(".conyard/project.toml"),
        "checks = ['true --skip slow_one']\ntest_format = 'none'\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
    let git = |args: &[&str]| {
        let ok = own_home::git(&root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success());
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "x"]);
    fs::create_dir_all(home.0.path().join("conyard")).unwrap();
    fs::write(
        home.0.path().join("conyard/settings.toml"),
        "[[workers]]\nname='fake'\ncli='opencode'\nmodel='made-up/model'\n",
    )
    .unwrap();
    let root_s = root.to_str().unwrap();
    let enabled = home.call(&["enable", "--yes", "--project", root_s]);
    assert!(enabled.status.success(), "{}", Home::text(&enabled));
    let task = home.0.path().join("task.toml");
    fs::write(
        &task,
        "goal='g'\ndone_when='d'\nkind='code'\npaths=['src/gone.rs']\n",
    )
    .unwrap();
    (root, task)
}

#[test]
fn a_missing_path_is_refused_and_the_queue_stays_empty() {
    let home = Home::new();
    let (root, task) = setup(&home);
    let out = home.call(&[
        "add",
        task.to_str().unwrap(),
        "--project",
        root.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(2));
    let text = Home::text(&out);
    assert!(
        text.contains("The task was not added:\n")
            && text.contains("- src/gone.rs does not exist. Correct it, or say that it is new.\n")
            && text.contains("Correct it, or add it with --anyway \"REASON\"."),
        "{text}"
    );
    assert!(home.queue().tasks().unwrap().is_empty());
}

#[test]
fn a_reason_adds_the_task_and_prints_the_problem() {
    let home = Home::new();
    let (root, task) = setup(&home);
    let out = home.call(&[
        "add",
        task.to_str().unwrap(),
        "--project",
        root.to_str().unwrap(),
        "--anyway",
        "it is on another branch",
    ]);
    assert!(out.status.success(), "{}", Home::text(&out));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Task 1 is queued")
            && text.contains(
                "Added anyway: src/gone.rs does not exist. Correct it, or say that it is new."
            ),
        "{text}"
    );
    assert_eq!(home.queue().tasks().unwrap().len(), 1);

    let again = home.call(&[
        "add",
        task.to_str().unwrap(),
        "--project",
        root.to_str().unwrap(),
        "--anyway",
        "it is on another branch",
    ]);
    let text = Home::text(&again);
    assert!(
        text.contains("already task 1")
            && text.contains("Not prepared: src/gone.rs")
            && !text.contains("Added anyway"),
        "{text}"
    );
}

#[test]
fn a_proof_that_the_checks_leave_out_is_refused() {
    let home = Home::new();
    let (root, task) = setup(&home);
    fs::write(
        &task,
        "goal='g'\ndone_when='The test slow_one passes.'\nkind='code'\npaths=['src/a.rs']\n",
    )
    .unwrap();
    let out = home.call(&[
        "add",
        task.to_str().unwrap(),
        "--project",
        root.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(2));
    let text = Home::text(&out);
    assert!(text.contains("slow_one works only outside"), "{text}");
    assert!(home.queue().tasks().unwrap().is_empty());
}

#[test]
fn control_characters_of_a_task_never_reach_the_terminal() {
    let home = Home::new();
    let (root, task) = setup(&home);
    fs::write(
        &task,
        "goal='g'\ndone_when='d'\nkind='code'\npaths=[\"src/go\\u0007ne\\r.rs\"]\n",
    )
    .unwrap();
    for extra in [&[][..], &["--anyway", "why not"][..]] {
        let mut args = vec![
            "add",
            task.to_str().unwrap(),
            "--project",
            root.to_str().unwrap(),
        ];
        args.extend(extra);
        let text = Home::text(&home.call(&args));
        assert!(text.contains("src/gone.rs does not exist"), "{text:?}");
        assert!(!text.contains(['\u{7}', '\r']), "{text:?}");
    }
}

#[test]
fn an_empty_reason_is_refused() {
    let home = Home::new();
    let (root, task) = setup(&home);
    for reason in ["", "   "] {
        let out = home.call(&[
            "add",
            task.to_str().unwrap(),
            "--project",
            root.to_str().unwrap(),
            "--anyway",
            reason,
        ]);
        assert_eq!(out.status.code(), Some(2));
        assert!(Home::text(&out).contains("reason"), "{reason}");
        assert!(home.queue().tasks().unwrap().is_empty());
    }
}

#[test]
fn a_well_prepared_task_is_added_without_an_extra_line() {
    let home = Home::new();
    let (root, task) = setup(&home);
    fs::write(
        &task,
        "goal='g'\ndone_when='d'\nkind='code'\npaths=['src/a.rs']\n",
    )
    .unwrap();
    let out = home.call(&[
        "add",
        task.to_str().unwrap(),
        "--project",
        root.to_str().unwrap(),
    ]);
    assert!(out.status.success(), "{}", Home::text(&out));
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        text,
        "Task 1 is queued. Start the queue with: conyard work\n"
    );
    assert_eq!(home.queue().tasks().unwrap().len(), 1);
}

#[test]
fn an_issue_with_a_missing_path_is_refused() {
    let home = Home::new();
    let (root, _) = setup(&home);
    let bin = home.0.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(
        bin.join("gh"),
        "#!/bin/sh\nhere=$(dirname \"$0\")\n\
         if [ \"$1 $2\" = 'api user' ]; then echo me; else cat \"$here/issue.json\"; fi\n",
    )
    .unwrap();
    fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
    let body = "```toml\ngoal='g'\ndone_when='d'\nkind='code'\npaths=['src/gone.rs']\n```\n";
    fs::write(
        bin.join("issue.json"),
        format!(r#"{{"author":{{"login":"me"}},"state":"OPEN","body":{body:?},"labels":[]}}"#),
    )
    .unwrap();
    let out = home.call(&["add", "--issue", "7", "--project", root.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(2));
    let text = Home::text(&out);
    assert!(
        text.contains("The task was not added:\n")
            && text.contains("- src/gone.rs does not exist. Correct it, or say that it is new.\n")
            && text.contains("Correct it, or add it with --anyway \"REASON\"."),
        "{text}"
    );
    assert!(home.queue().tasks().unwrap().is_empty());
}

#[test]
fn show_holds_the_reason_of_anyway_in_the_history() {
    let home = Home::new();
    let (root, task) = setup(&home);
    let added = home.call(&[
        "add",
        task.to_str().unwrap(),
        "--project",
        root.to_str().unwrap(),
        "--anyway",
        "it is on another branch",
    ]);
    assert!(added.status.success(), "{}", Home::text(&added));
    let text = Home::text(&home.call(&["show", "1"]));
    assert!(
        text.contains("anyway") && text.contains("it is on another branch"),
        "{text}"
    );
}

#[test]
fn a_well_prepared_task_with_a_reason_has_no_event_of_anyway() {
    let home = Home::new();
    let (root, task) = setup(&home);
    fs::write(
        &task,
        "goal='g'\ndone_when='d'\nkind='code'\npaths=['src/a.rs']\n",
    )
    .unwrap();
    let added = home.call(&[
        "add",
        task.to_str().unwrap(),
        "--project",
        root.to_str().unwrap(),
        "--anyway",
        "for the record",
    ]);
    assert!(added.status.success(), "{}", Home::text(&added));
    let text = Home::text(&home.call(&["show", "1"]));
    assert!(
        !text.contains("anyway") && !text.contains("for the record"),
        "{text}"
    );
}

#[test]
fn adding_a_known_task_again_does_not_repeat_the_reason_of_anyway() {
    let home = Home::new();
    let (root, task) = setup(&home);
    for reason in ["it is on another branch", "said a second time"] {
        let added = home.call(&[
            "add",
            task.to_str().unwrap(),
            "--project",
            root.to_str().unwrap(),
            "--anyway",
            reason,
        ]);
        assert!(added.status.success(), "{}", Home::text(&added));
    }
    let events = home.queue().events(1).unwrap();
    let reasons: Vec<_> = events.iter().filter(|e| e.1 == "anyway").collect();
    assert_eq!(reasons.len(), 1, "{events:?}");
    assert_eq!(reasons[0].2, "it is on another branch");
}

#[test]
fn a_protected_file_is_refused_and_anyway_adds_it() {
    let home = Home::new();
    let (root, task) = setup(&home);
    fs::write(
        &task,
        "goal='g'\ndone_when='d'\nkind='code'\npaths=['.conyard/project.toml']\n",
    )
    .unwrap();
    let mut args = vec![
        "add",
        task.to_str().unwrap(),
        "--project",
        root.to_str().unwrap(),
    ];
    let out = home.call(&args);
    assert_eq!(out.status.code(), Some(2));
    let text = Home::text(&out);
    assert!(
        text.contains("The task was not added:\n")
            && text.contains(
                "- .conyard/project.toml is protected, so no task may change it. \
                 Take it out of the paths.\n"
            )
            && text.contains("Correct it, or add it with --anyway \"REASON\"."),
        "{text}"
    );
    assert!(home.queue().tasks().unwrap().is_empty());

    args.extend(["--anyway", "a rule change"]);
    let out = home.call(&args);
    assert!(out.status.success(), "{}", Home::text(&out));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Task 1 is queued")
            && text.contains("Added anyway: .conyard/project.toml is protected"),
        "{text}"
    );
    assert_eq!(home.queue().tasks().unwrap().len(), 1);
}
