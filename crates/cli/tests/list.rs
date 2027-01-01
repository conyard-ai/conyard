//! `conyard list`, `conyard list --open` and `conyard list --reasons`.

mod own_home;

use conyard_engine::{
    intake::Contract,
    queue::{Claim, Ending, New, Owner, Queue, State},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn queue(&self) -> Queue {
        Queue::open(&self.0.path().join("conyard")).unwrap()
    }

    fn call(&self, args: &[&str]) -> std::process::Output {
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

    fn conyard(&self, args: &[&str]) -> String {
        let out = self.call(args);
        assert!(
            out.status.success(),
            "{args:?}: {:?}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

fn add(queue: &mut Queue, key: &str) -> i64 {
    add_contract(queue, key, "")
}

fn add_contract(queue: &mut Queue, key: &str, extra: &str) -> i64 {
    let contract = Contract::parse(&format!(
        "goal='g'\ndone_when='d'\nkind='code'\npaths=['{key}']\n{extra}"
    ))
    .unwrap();
    queue
        .add(&New {
            project: Path::new("/p"),
            source: "test",
            source_key: key,
            contract: &contract,
            worker: None,
            priority: 0,
        })
        .unwrap()
        .0
}

fn claim(queue: &mut Queue, id: i64) -> Claim {
    let owner = Owner {
        pid: 1,
        started: "x".into(),
    };
    queue
        .claim(Some(id), &owner, |_| Ok(("w".into(), "sha".into())))
        .unwrap()
        .unwrap()
}

fn in_state(queue: &mut Queue, state: State) -> i64 {
    let id = add(queue, state.name());
    match state {
        State::Queued | State::Proposed | State::Cancelled => {
            if state == State::Cancelled {
                queue.decide(id, state, None).unwrap();
            }
        }
        State::Running => {
            claim(queue, id);
        }
        State::Checking => {
            let c = claim(queue, id);
            queue.step(&c, State::Checking).unwrap();
        }
        State::NeedsYou | State::Review | State::Merged | State::Rejected => {
            let c = claim(queue, id);
            queue.step(&c, State::Checking).unwrap();
            queue
                .finish(
                    &c,
                    &Ending {
                        state: if state == State::NeedsYou {
                            State::NeedsYou
                        } else {
                            State::Review
                        },
                        reason: if state == State::NeedsYou {
                            Some("question")
                        } else {
                            None
                        },
                        session: None,
                        patch: None,
                        tokens_in: 0,
                        tokens_out: 0,
                    },
                )
                .unwrap();
            if matches!(state, State::Merged | State::Rejected) {
                queue.decide(id, state, None).unwrap();
            }
        }
    }
    id
}

#[test]
fn list_keeps_all_tasks_and_open_lists_only_the_open_ones() {
    let home = Home::new();
    let mut queue = home.queue();
    // `proposed` cannot be reached through the queue's user transitions; the pure
    // function's unit test in `work.rs` covers all nine states.
    for state in [
        State::Queued,
        State::Running,
        State::Checking,
        State::Review,
        State::NeedsYou,
        State::Merged,
        State::Rejected,
        State::Cancelled,
    ] {
        in_state(&mut queue, state);
    }

    let all = home.conyard(&["list"]);
    for name in [
        "queued",
        "running",
        "checking",
        "review",
        "needs_you",
        "merged",
        "rejected",
        "cancelled",
    ] {
        assert!(all.contains(name), "{name} is missing from:\n{all}");
    }

    let open = home.conyard(&["list", "--open"]);
    for name in ["queued", "running", "checking", "review", "needs_you"] {
        assert!(open.contains(name), "{name} is missing from:\n{open}");
    }
    for name in ["merged", "rejected", "cancelled"] {
        assert!(!open.contains(name), "{name} is still in:\n{open}");
    }
}

#[test]
fn list_open_says_so_when_there_are_no_open_tasks() {
    let home = Home::new();
    let mut queue = home.queue();
    for state in [State::Merged, State::Rejected, State::Cancelled] {
        in_state(&mut queue, state);
    }

    assert_eq!(home.conyard(&["list", "--open"]), "No open tasks.\n");
    let all = home.conyard(&["list"]);
    assert!(all.contains("merged") && all.contains("rejected") && all.contains("cancelled"));
}

#[test]
fn empty_queue_keeps_its_message_without_open_and_says_no_open_tasks_with_it() {
    let home = Home::new();
    assert_eq!(
        home.conyard(&["list"]),
        "No tasks yet. Add one with: conyard add task.toml\n"
    );
    assert_eq!(home.conyard(&["list", "--open"]), "No open tasks.\n");
}

#[test]
fn show_says_what_a_queued_task_waits_for() {
    let home = Home::new();
    let mut queue = home.queue();
    let issue = add_contract(&mut queue, "issue.rs", "after=[12]\n");
    let free = add_contract(&mut queue, "worker.rs", "");
    let running = in_state(&mut queue, State::Running);
    drop(queue);

    let out = home.conyard(&["show", &issue.to_string()]);
    assert!(out.lines().any(|l| l == "Waits for  issue #12"), "{out}");
    let out = home.conyard(&["show", &free.to_string()]);
    assert!(
        out.lines().any(|l| l == "Waits for  a free worker"),
        "{out}"
    );
    let out = home.conyard(&["show", &running.to_string()]);
    assert!(!out.contains("Waits for"), "{out}");
}

/// One more task in review, with its own path so it does not hold back another.
fn reviewed(queue: &mut Queue, key: &str) -> i64 {
    let id = add(queue, key);
    let c = claim(queue, id);
    queue.step(&c, State::Checking).unwrap();
    queue
        .finish(
            &c,
            &Ending {
                state: State::Review,
                reason: None,
                session: None,
                patch: None,
                tokens_in: 0,
                tokens_out: 0,
            },
        )
        .unwrap();
    id
}

#[test]
fn show_says_what_the_code_review_found() {
    let home = Home::new();
    let mut queue = home.queue();
    let id = in_state(&mut queue, State::Review);
    let other = reviewed(&mut queue, "other.rs");
    queue.reserve(id, "branch", "c").unwrap();
    queue
        .record_pull_request(id, "https://github.com/o/r/pull/7")
        .unwrap();
    queue.record_code_review(id, "c", Some(2)).unwrap();
    drop(queue);

    // Both have a report card, so only the missing review keeps the sentence away.
    for task in [id, other] {
        let dir = home.0.path().join(format!("conyard/runs/{task}/1"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("result.json"),
            "{\"verified\": true, \"flags\": []}",
        )
        .unwrap();
    }

    let out = home.conyard(&["show", &id.to_string()]);
    assert!(
        out.contains("A model read the newest commit and had 2 findings. Nobody proved them yet."),
        "{out}"
    );
    let out = home.conyard(&["show", &other.to_string()]);
    assert!(!out.contains("A model read"), "{out}");
}

fn stop(queue: &mut Queue, key: &str, why: &str) -> i64 {
    let id = add(queue, key);
    let c = claim(queue, id);
    queue.step(&c, State::Checking).unwrap();
    queue
        .finish(
            &c,
            &Ending {
                state: State::NeedsYou,
                reason: Some(why),
                session: None,
                patch: None,
                tokens_in: 0,
                tokens_out: 0,
            },
        )
        .unwrap();
    id
}

#[test]
fn reasons_counts_stops_most_common_first_with_one_example_task() {
    let home = Home::new();
    let mut queue = home.queue();
    let silent = stop(&mut queue, "silent-1", "the agent stopped answering");
    stop(&mut queue, "silent-2", "the agent stopped answering");
    let lines = stop(
        &mut queue,
        "lines",
        "the change has 420 lines, the limit is 400",
    );
    stop(&mut queue, "unknown", "something new from another version");

    let out = home.conyard(&["list", "--reasons"]);
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 3, "{out}");
    assert!(
        rows[0].contains("2") && rows[0].contains("model went silent"),
        "{out}"
    );
    assert!(rows[0].contains(&format!("example task {silent}")), "{out}");
    assert!(
        rows[1].contains("1") && rows[1].contains("too many lines"),
        "{out}"
    );
    assert!(rows[1].contains(&format!("example task {lines}")), "{out}");
    assert!(rows[2].contains("1") && rows[2].contains("other"), "{out}");
}

#[test]
fn reasons_says_nothing_stopped_on_an_empty_queue() {
    let home = Home::new();
    assert_eq!(
        home.conyard(&["list", "--reasons"]),
        "Nothing stopped in the last 30 days.\n"
    );
}

/// An enabled git project, a task file, and a local worker whose server is off,
/// so it only does not answer.
fn silent_setup(home: &Home) -> (PathBuf, PathBuf) {
    let root = home.0.path().join("project");
    fs::create_dir_all(root.join(".conyard")).unwrap();
    fs::write(
        root.join(".conyard/project.toml"),
        "checks = ['true']\ntest_format = 'none'\n",
    )
    .unwrap();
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
    let task = home.0.path().join("task.toml");
    fs::write(
        &task,
        "goal='g'\ndone_when='a is new'\nkind='code'\npaths=['a']\n",
    )
    .unwrap();
    fs::create_dir_all(home.0.path().join("conyard")).unwrap();
    fs::write(
        home.0.path().join("conyard/settings.toml"),
        "[[workers]]\nname='silent'\ncli='opencode'\nmodel='no-such-provider/m'\nlocal=true\n",
    )
    .unwrap();
    fs::create_dir_all(home.0.path().join("home")).unwrap();
    fs::write(
        home.0.path().join("home/opencode.json"),
        r#"{"providers":{"no-such-provider":{"settings":{"baseURL":"http://127.0.0.1:9"}}}}"#,
    )
    .unwrap();
    home.conyard(&["enable", "--yes", "--project", root.to_str().unwrap()]);
    (root, task)
}

#[test]
fn add_queues_a_task_for_a_silent_worker() {
    let home = Home::new();
    let (root, task) = silent_setup(&home);
    let out = home.conyard(&[
        "add",
        task.to_str().unwrap(),
        "--worker",
        "silent",
        "--project",
        root.to_str().unwrap(),
    ]);
    assert!(
        out.contains("The worker does not answer now, so the task waits."),
        "{out}"
    );
    assert!(out.contains("Task 1 is queued"), "{out}");
    let tasks = home.queue().tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].state, State::Queued);

    // Added again, nothing new waits, so only the present state is told.
    let task = task.to_str().unwrap();
    let root = root.to_str().unwrap();
    let again = home.conyard(&["add", task, "--worker", "silent", "--project", root]);
    assert!(again.contains("already task 1"), "{again}");
    assert!(!again.contains("so the task waits"), "{again}");
    assert_eq!(tasks[0].worker.as_deref(), Some("silent"));
}

#[test]
fn add_and_run_refuse_an_unknown_worker() {
    let home = Home::new();
    let (root, task) = silent_setup(&home);
    let (root, task) = (root.to_str().unwrap(), task.to_str().unwrap());

    let unknown = home.call(&["add", task, "--worker", "nobody", "--project", root]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("not an approved worker"));
    let unknown = home.call(&["run", task, "--worker", "nobody", "--project", root]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(home.queue().tasks().unwrap().is_empty());
}

/// `conyard run` notes when it started. It asks `ps` for that, which the lock of the
/// checks forbids. Conyard leaves these out there, and CI runs them.
mod needs_lock {
    use super::*;

    #[test]
    fn run_lets_a_task_wait_for_a_silent_worker() {
        let home = Home::new();
        let (root, task) = silent_setup(&home);
        let (root, task) = (root.to_str().unwrap(), task.to_str().unwrap());
        let run = home.call(&["run", task, "--worker", "silent", "--project", root]);
        assert_eq!(run.status.code(), Some(1));
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(
            said.contains("Task 1 waits, because the worker silent does not answer.")
                && said.contains("`conyard work`")
                && said.contains("`conyard cancel 1`"),
            "{said}"
        );
        let tasks = home.queue().tasks().unwrap();
        assert_eq!((tasks.len(), tasks[0].state), (1, State::Queued));
    }
}

/// A stand-in for `gh` that answers with one issue owned by the user.
fn fake_issue(home: &Home, body: &str) {
    let bin = home.0.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(
        bin.join("gh"),
        "#!/bin/sh\nhere=$(dirname \"$0\")\n\
         if [ \"$1 $2\" = 'api user' ]; then echo me; else cat \"$here/issue.json\"; fi\n",
    )
    .unwrap();
    fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        bin.join("issue.json"),
        format!(r#"{{"author":{{"login":"me"}},"state":"OPEN","body":{body:?},"labels":[]}}"#),
    )
    .unwrap();
}

#[test]
fn add_issue_queues_a_task_for_a_silent_worker_and_refuses_unknown() {
    let home = Home::new();
    let (root, _) = silent_setup(&home);
    fake_issue(
        &home,
        "```toml\ngoal='g'\ndone_when='a is new'\nkind='code'\npaths=['a']\n```\n",
    );
    let root = root.to_str().unwrap();
    let call = |args: &[&str]| {
        let out = home.call(args);
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text.into_owned())
    };

    let (ok, out) = call(&[
        "add",
        "--issue",
        "7",
        "--worker",
        "silent",
        "--project",
        root,
    ]);
    assert!(
        ok && out.contains("The worker does not answer now, so the task waits."),
        "{out}"
    );
    assert!(out.contains("task 1"), "{out}");
    let tasks = home.queue().tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].worker.as_deref(), Some("silent"));

    let (ok, out) = call(&[
        "add",
        "--issue",
        "8",
        "--worker",
        "nobody",
        "--project",
        root,
    ]);
    assert!(!ok && out.contains("not an approved worker"), "{out}");
    assert_eq!(home.queue().tasks().unwrap().len(), 1);
}
