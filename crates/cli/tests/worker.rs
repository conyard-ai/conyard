//! `conyard worker NAME`: shows and sets the switch, end date and budget.

mod own_home;

use conyard_engine::{
    limits::{Limits, stamp},
    queue::Queue,
};
use std::{
    fs,
    path::PathBuf,
    process::Output,
    time::{SystemTime, UNIX_EPOCH},
};

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        fs::create_dir_all(home.dir()).unwrap();
        fs::write(
            home.dir().join("settings.toml"),
            "[[workers]]\nname='fast'\ncli='opencode'\nmodel='one/fast'\n\
             [[workers]]\nname='slow'\ncli='claude'\nmodel='two/slow'\n",
        )
        .unwrap();
        home
    }

    fn dir(&self) -> PathBuf {
        self.0.path().join("conyard")
    }

    fn limits(&self, name: &str) -> Limits {
        Queue::open(&self.dir()).unwrap().limits(name).unwrap()
    }

    fn call(&self, args: &[&str]) -> Output {
        own_home::conyard(self.0.path())
            .args(args)
            .env("CONYARD_HOME", self.dir())
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.call(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn refuse(&self, args: &[&str]) -> String {
        let out = self.call(args);
        assert!(!out.status.success(), "{args:?} was accepted");
        String::from_utf8_lossy(&out.stderr).into_owned()
    }
}

fn set_all(home: &Home) {
    let q = Queue::open(&home.dir()).unwrap();
    q.set_off("fast", "paused").unwrap();
    q.set_ends_at("fast", 1_893_542_399).unwrap();
    q.set_budget_requests("fast", 12).unwrap();
    q.set_budget_tokens("fast", 500).unwrap();
}

#[test]
fn help_says_the_limits_do_not_stop_a_worker_yet() {
    let home = Home::new();
    let out = home.ok(&["worker", "--help"]);
    assert!(out.contains("do not stop a worker yet"), "{out}");
}

#[test]
fn shows_an_on_worker_with_no_limits() {
    let home = Home::new();
    let out = home.ok(&["worker", "fast"]);
    assert!(out.contains("fast: on"), "{out}");
    assert!(out.contains("end date: none"), "{out}");
    assert!(out.contains("requests: none"), "{out}");
    assert!(out.contains("tokens: none"), "{out}");
    assert_eq!(home.limits("fast"), Limits::default());
}

#[test]
fn off_and_on_switch_the_worker() {
    let home = Home::new();
    let out = home.ok(&["worker", "fast", "--off", "cooling down"]);
    assert!(out.contains("fast: off (cooling down)"), "{out}");
    assert_eq!(home.limits("fast").off_why.as_deref(), Some("cooling down"));

    home.ok(&["worker", "fast", "--requests", "4", "--off"]);
    let got = home.limits("fast");
    assert_eq!(got.off_why.as_deref(), Some(""));
    assert_eq!(got.budget_requests, Some(4));

    let out = home.ok(&["worker", "fast", "--on"]);
    assert!(out.contains("fast: on"), "{out}");
    let got = home.limits("fast");
    assert_eq!(got.off_why, None);
    assert_eq!(got.budget_requests, Some(4));
}

#[test]
fn until_sets_the_end_of_that_day_in_utc() {
    let home = Home::new();
    // 2030-01-01 23:59:59 UTC.
    let out = home.ok(&["worker", "fast", "--until", "2030-01-01"]);
    assert!(out.contains("end date: 2030-01-01"), "{out}");
    assert_eq!(home.limits("fast").ends_at, Some(1_893_542_399));
    // A leap day is a real date.
    home.ok(&["worker", "fast", "--until", "2096-02-29"]);
    assert!(home.limits("fast").ends_at.is_some());
}

#[test]
fn the_leap_year_rule_needs_the_century_check() {
    let home = Home::new();
    let before = home.limits("fast");
    // 2100 divides by 4 but not by 400: not a leap year, so 02-29 is refused.
    let why = home.refuse(&["worker", "fast", "--until", "2100-02-29"]);
    assert!(!why.is_empty());
    assert_eq!(home.limits("fast"), before, "2100-02-29 changed the limits");
    // 2400 divides by 400: a leap year, so 02-29 is a real date.
    let out = home.ok(&["worker", "fast", "--until", "2400-02-29"]);
    assert!(out.contains("end date: 2400-02-29"), "{out}");
    // A plain date in a non-leap year is shown as given.
    let out = home.ok(&["worker", "fast", "--until", "2099-12-31"]);
    assert!(out.contains("end date: 2099-12-31"), "{out}");
}

#[test]
fn requests_and_tokens_set_the_budget_and_clear_removes_all_limits() {
    let home = Home::new();
    let out = home.ok(&["worker", "fast", "--requests", "12", "--tokens", "500"]);
    assert!(out.contains("requests: 12"), "{out}");
    assert!(out.contains("tokens: 500"), "{out}");
    assert_eq!(home.limits("fast").budget_requests, Some(12));
    assert_eq!(home.limits("fast").budget_tokens, Some(500));

    home.ok(&["worker", "fast", "--off", "paused", "--until", "2030-01-01"]);
    assert_eq!(home.limits("fast").off_why.as_deref(), Some("paused"));
    let out = home.ok(&["worker", "fast", "--clear"]);
    assert!(out.contains("fast: on"), "{out}");
    assert!(out.contains("end date: none"), "{out}");
    assert_eq!(home.limits("fast"), Limits::default());
}

#[test]
fn only_a_worker_of_the_settings_is_accepted() {
    let home = Home::new();
    for name in ["nobody", "one/fast", ""] {
        let why = home.refuse(&["worker", name, "--on"]);
        assert!(why.contains("not an approved worker"), "{why}");
    }
    assert_eq!(home.limits("nobody"), Limits::default());
}

#[test]
fn a_past_date_or_a_wrong_date_changes_nothing() {
    let home = Home::new();
    set_all(&home);
    let before = home.limits("fast");
    for date in [
        "2020-01-01",
        "2027-02-29",
        "2027-04-31",
        "2027-13-01",
        "2030-1-1",
        "later",
    ] {
        let why = home.refuse(&["worker", "fast", "--on", "--until", date]);
        assert!(!why.is_empty());
        assert_eq!(home.limits("fast"), before, "{date} changed the limits");
    }
}

#[test]
fn a_budget_below_one_changes_nothing() {
    let home = Home::new();
    set_all(&home);
    let before = home.limits("fast");
    for args in [
        ["worker", "fast", "--on", "--requests", "0"],
        ["worker", "fast", "--on", "--tokens", "0"],
        ["worker", "fast", "--on", "--requests", "-1"],
    ] {
        home.refuse(&args);
        assert_eq!(home.limits("fast"), before, "{args:?} changed the limits");
    }
}

#[test]
fn shows_a_rest_that_stands_and_none_when_it_is_over() {
    let home = Home::new();
    let q = Queue::open(&home.dir()).unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    q.set_rest("fast", now - 60).unwrap();
    let out = home.ok(&["worker", "fast"]);
    assert!(!out.contains("rests until:"), "{out}");

    q.clear_rest("fast").unwrap();
    q.set_rest("fast", now + 3600).unwrap();
    let out = home.ok(&["worker", "fast"]);
    assert!(
        out.contains(&format!("  rests until: {}", stamp(now + 3600))),
        "{out}"
    );
}

#[test]
fn on_and_clear_end_a_rest() {
    let home = Home::new();
    set_all(&home);
    let q = Queue::open(&home.dir()).unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    q.set_rest("fast", now + 3600).unwrap();

    let out = home.ok(&["worker", "fast", "--on"]);
    assert!(!out.contains("rests until:"), "{out}");
    assert!(out.contains("end date: 2030-01-01"), "{out}");
    assert!(out.contains("requests: 12"), "{out}");
    assert!(out.contains("tokens: 500"), "{out}");
    let got = home.limits("fast");
    assert_eq!(got.rests_until, None);
    assert_eq!(got.ends_at, Some(1_893_542_399));
    assert_eq!(got.budget_requests, Some(12));
    assert_eq!(got.budget_tokens, Some(500));

    q.set_rest("fast", now + 3600).unwrap();
    let out = home.ok(&["worker", "fast", "--clear"]);
    assert!(!out.contains("rests until:"), "{out}");
    assert_eq!(home.limits("fast"), Limits::default());
}
