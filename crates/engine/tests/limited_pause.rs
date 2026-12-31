//! A pause that is not a try writes `limited` and does not count against the task.

use conyard_engine::{
    intake::Contract,
    queue::{New, Owner, Queue},
};
use std::path::Path;
use tempfile::tempdir;

#[test]
fn a_limited_pause_is_not_a_try() {
    let home = tempdir().unwrap();
    let mut q = Queue::open(home.path()).unwrap();
    let contract = Contract::parse("goal='g'\ndone_when='d'\nkind='code'\npaths=['a']").unwrap();
    let new = New {
        project: Path::new("/p"),
        source: "test",
        source_key: "1",
        contract: &contract,
        worker: None,
        priority: 0,
    };
    let id = q.add(&new).unwrap().0;
    let owner = Owner {
        pid: 1,
        started: "x".into(),
    };
    let claim = q
        .claim(None, &owner, |_| Ok(("w".into(), "sha".into())))
        .unwrap()
        .unwrap();
    q.postpone(&claim, "the worker rests", 0, None, None, None, false)
        .unwrap();
    assert_eq!(q.postponements(id).unwrap(), 0);
    let kinds: Vec<_> = q.events(id).unwrap().into_iter().map(|e| e.1).collect();
    assert!(kinds.contains(&"limited".to_string()));
    assert!(!kinds.contains(&"postponed".to_string()));
}
