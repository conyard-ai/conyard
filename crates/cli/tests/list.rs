//! `conyard list` and `conyard list --open`.

use conyard_engine::{
    intake::Contract,
    queue::{Claim, Ending, New, Owner, Queue, State},
};
use std::{path::Path, process::Command};

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn queue(&self) -> Queue {
        Queue::open(&self.0.path().join("conyard")).unwrap()
    }

    fn conyard(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_conyard"))
            .args(args)
            .env("CONYARD_HOME", self.0.path().join("conyard"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {:?}", out.status);
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

fn add(queue: &mut Queue, key: &str) -> i64 {
    let contract = Contract::parse(&format!(
        "goal='g'\ndone_when='d'\nkind='code'\npaths=['{key}']"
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
