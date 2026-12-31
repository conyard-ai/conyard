//! `conyard idea` and `conyard ideas`.

mod own_home;

use conyard_engine::{ideas::IdeaState, queue::Queue};
use std::process::Output;

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn queue(&self) -> Queue {
        Queue::open(&self.0.path().join("conyard")).unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        own_home::conyard(self.0.path())
            .args(args)
            .env("CONYARD_HOME", self.0.path().join("conyard"))
            .output()
            .unwrap()
    }

    fn conyard(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {:?}", out.status);
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

#[test]
fn the_command_uses_its_own_home() {
    let home = Home::new();
    let cmd = own_home::conyard(home.0.path());
    let got = cmd
        .get_envs()
        .find_map(|(key, value)| (key == "HOME").then_some(value));
    assert_eq!(got, Some(Some(home.0.path().join("home").as_os_str())));
    assert_ne!(got, Some(std::env::var_os("HOME").as_deref()));
}

#[test]
fn idea_adds_in_order_and_ideas_shows_numbers_and_first_lines() {
    let home = Home::new();
    assert_eq!(home.conyard(&["idea", "first idea"]).trim(), "1");
    assert_eq!(
        home.conyard(&["idea", "second line one\nsecond line two"])
            .trim(),
        "2"
    );
    assert_eq!(home.conyard(&["idea", "third"]).trim(), "3");

    let out = home.conyard(&["ideas"]);
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 3, "{out}");
    assert_eq!(rows[0].split_whitespace().next(), Some("1"));
    assert!(rows[0].contains("first idea"), "{out}");
    assert_eq!(rows[1].split_whitespace().next(), Some("2"));
    assert!(rows[1].contains("second line one"), "{out}");
    assert!(!rows[1].contains("second line two"), "{out}");
    assert_eq!(rows[2].split_whitespace().next(), Some("3"));
    assert!(rows[2].contains("third"), "{out}");

    let ideas = home.queue().list_ideas().unwrap();
    assert_eq!(
        ideas.iter().map(|i| i.state).collect::<Vec<_>>(),
        vec![IdeaState::Open; 3]
    );
}

#[test]
fn idea_done_ticks_one_off_and_ideas_all_shows_states() {
    let home = Home::new();
    home.conyard(&["idea", "one"]);
    home.conyard(&["idea", "two"]);
    let third: i64 = home.conyard(&["idea", "three"]).trim().parse().unwrap();
    home.queue()
        .change_idea_state(third, IdeaState::Planned)
        .unwrap();
    home.conyard(&["idea", "--done", "1"]);

    let out = home.conyard(&["ideas"]);
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 1, "{out}");
    assert!(rows[0].contains("two"), "{out}");

    let all = home.conyard(&["ideas", "--all"]);
    let rows: Vec<&str> = all.lines().collect();
    assert_eq!(rows.len(), 4, "{all}");
    assert!(rows[1].contains("done") && rows[1].contains("one"), "{all}");
    assert!(rows[2].contains("open") && rows[2].contains("two"), "{all}");
    assert!(
        rows[3].contains("planned") && rows[3].contains("three"),
        "{all}"
    );
}

#[test]
fn empty_lists_say_so() {
    let home = Home::new();
    assert_eq!(home.conyard(&["ideas"]), "No open ideas.\n");
    assert_eq!(home.conyard(&["ideas", "--all"]), "No ideas yet.\n");

    home.conyard(&["idea", "only one"]);
    home.conyard(&["idea", "--done", "1"]);
    assert_eq!(home.conyard(&["ideas"]), "No open ideas.\n");
    assert!(home.conyard(&["ideas", "--all"]).contains("only one"));
}

#[test]
fn empty_text_and_unknown_number_are_refused() {
    let home = Home::new();
    let out = home.run(&["idea", ""]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("empty"), "{err}");
    assert!(home.queue().list_ideas().unwrap().is_empty());

    let out = home.run(&["idea", "--done", "99"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("#99"), "{err}");
}

#[test]
fn control_characters_never_reach_the_terminal() {
    let home = Home::new();
    home.conyard(&["idea", "\x1b[2Jclear\x07 a\rb"]);
    for args in [&["ideas"][..], &["ideas", "--all"]] {
        let out = home.conyard(args);
        assert!(out.contains("[2Jclear ab"), "{out:?}");
        assert!(!out.contains(['\x1b', '\x07', '\r']), "{out:?}");
    }
}
