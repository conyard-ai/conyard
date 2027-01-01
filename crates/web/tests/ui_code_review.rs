//! Render tests for the Code review section of the task page (docs/UI.md).

use conyard_engine::{
    queue,
    queue::reviews::{Did, Finding, Findings, Kept, Step as RStep},
    story::{Attempt, CodeReview, Story},
};
use conyard_web::view::{code_review, panel};
use queue::CodeReview::{Read, Waiting};

fn f(problems: &[&str], read_all: bool) -> Option<Findings> {
    let all = problems
        .iter()
        .map(|p| Finding {
            file: "src/tax.rs".into(),
            line: 7,
            problem: (*p).into(),
            example: "with 0 it fails".into(),
        })
        .collect();
    Some(Findings { all, read_all })
}

fn k(commit: &str, by: &str, did: Vec<Did>, findings: Option<Findings>) -> Kept {
    let steps = did
        .into_iter()
        .enumerate()
        .map(|(i, d)| RStep {
            at: 36_000 + i as i64 * 10,
            did: d,
        })
        .collect();
    Kept {
        commit: commit.into(),
        by: by.into(),
        steps,
        findings,
    }
}

fn story(
    answer: Option<queue::CodeReview>,
    reading: Option<(String, i64)>,
    kept: Vec<Kept>,
) -> Story {
    Story {
        id: 311,
        goal: "Fix tax".into(),
        done_when: "totals match".into(),
        paths: vec!["src/tax.rs".into()],
        not: Vec::new(),
        state: queue::State::Review,
        reason: None,
        priority: 0,
        project: "demo-shop".into(),
        issue: Some(113),
        worker: Some("local-w".into()),
        local: Some(true),
        pull_request: Some("https://github.com/o/r/pull/404".into()),
        patch: None,
        attempts: vec![Attempt {
            number: 1,
            worker: "local-w".into(),
            started: 36_000,
            ended: Some(36_134),
            tokens_in: 120,
            tokens_out: 30,
            result_reason: None,
            flags: Vec::new(),
            checks: Vec::new(),
            steps: Vec::new(),
            card: None,
            logs_removed: false,
        }],
        entries: Vec::new(),
        note: None,
        code_review: CodeReview {
            answer,
            reading,
            kept,
        },
    }
}

fn html(s: &Story) -> String {
    panel::page(s).unwrap()
}

#[test]
fn waiting_for_the_newest_commit_shows_an_older_reading() {
    let e = k(
        "abcdef123456",
        "alice",
        vec![Did::Started, Did::Read, Did::Posted],
        f(&[], true),
    );
    let p = html(&story(Some(Waiting), None, vec![e]));
    assert!(p.contains("<section class=\"sect\" aria-labelledby=\"code-review-h\">"));
    // Not the class `hint`, which a phone hides.
    assert!(p.contains("<p class=\"panel-note review-line\">The newest commit was not read yet."));
    assert!(p.contains("abcdef1") && p.contains("alice"));
    assert!(p.contains("</time> · +0m 00s</span> started"));
    assert!(p.contains("</time> · +0m 10s</span> finished reading"));
    assert!(p.contains("</time> · +0m 20s</span> posted"));
    assert!(p.contains("No findings."));
}

#[test]
fn being_read_with_a_part_names_the_reader_commit_and_start() {
    let e = k(
        "1234567890",
        "bob",
        vec![Did::Started, Did::Part { n: 2, of: 8 }],
        None,
    );
    let p = html(&story(Some(Waiting), Some(("bob".into(), 36_000)), vec![e]));
    assert!(p.contains("bob reads commit 1234567, part 2 of 8"));
    assert!(p.contains("· started <time data-unix=\"36000\">10:00:00 UTC</time>"));
    assert!(p.contains("</time> · +0m 10s</span> reads part 2 of 8"));
    assert!(!p.contains("No findings."));
}

#[test]
fn read_with_two_findings_shows_each_one_and_the_proof_note() {
    let a = f(&["wrong tax", "missing check"], true);
    let e = k(
        "1234567890",
        "bob",
        vec![Did::Started, Did::Read, Did::Posted],
        a,
    );
    let p = html(&story(Some(Read(Some(2))), None, vec![e]));
    assert!(p.contains("The newest commit was read: 2 findings. Nobody has proved them yet."));
    assert!(p.contains("src/tax.rs, line 7</span> wrong tax"));
    assert!(p.contains("For example: with 0 it fails"));
    assert!(p.contains("missing check"));
}

#[test]
fn read_without_findings_says_nothing_was_found() {
    let a = f(&[], true);
    let e = k(
        "1234567890",
        "bob",
        vec![Did::Started, Did::Read, Did::Posted],
        a,
    );
    let p = html(&story(Some(Read(Some(0))), None, vec![e]));
    assert!(p.contains("The newest commit was read. Nothing was found."));
    assert!(p.contains("No findings."));
}

#[test]
fn read_in_part_says_so_on_the_line_and_in_the_entry() {
    let a = f(&["wrong tax"], false);
    let e = k(
        "1234567890",
        "bob",
        vec![Did::Started, Did::Part { n: 1, of: 2 }],
        a,
    );
    let p = html(&story(Some(Read(None)), None, vec![e]));
    assert!(p.contains("Only a part of the newest commit was read."));
    assert!(p.contains("A part of the change was not read."));
}

#[test]
fn stopped_with_a_reason_says_why_without_broke_off() {
    let e = k(
        "1234567890",
        "bob",
        vec![
            Did::Started,
            Did::Stopped {
                why: "rate limit".into(),
            },
        ],
        None,
    );
    let p = html(&story(Some(Waiting), None, vec![e]));
    assert!(p.contains("stopped: rate limit"));
    assert!(!p.contains("It broke off without a reason."));
}

#[test]
fn broken_off_older_entry_says_so_and_only_newest_is_open() {
    let n = k(
        "aaaaaaa111",
        "bob",
        vec![Did::Started, Did::Part { n: 1, of: 4 }],
        None,
    );
    let o = k(
        "bbbbbbb222",
        "alice",
        vec![Did::Started, Did::Part { n: 2, of: 3 }],
        None,
    );
    let s = story(Some(Waiting), Some(("bob".into(), 36_000)), vec![n, o]);
    assert!(!code_review::section(&s).unwrap().entries[0].broke_off);
    assert!(code_review::section(&s).unwrap().entries[1].broke_off);
    let p = html(&s);
    assert!(p.contains("data-details=\"review-0\" open"));
    assert!(p.contains("data-details=\"review-1\""));
    assert!(!p.contains("data-details=\"review-1\" open"));
    assert_eq!(p.matches("It broke off without a reason.").count(), 1);
}

#[test]
fn no_code_review_at_all_has_no_section() {
    let s = story(None, None, Vec::new());
    assert!(code_review::section(&s).is_none());
    assert!(!html(&s).contains("code-review-h"));
}

#[test]
fn a_reading_that_nobody_does_any_more_broke_off() {
    let e = || k("1234567890", "bob", vec![Did::Started], None);
    let gone = story(Some(Waiting), None, vec![e()]);
    assert!(code_review::section(&gone).unwrap().entries[0].broke_off);
    let now = story(Some(Waiting), Some(("bob".into(), 36_000)), vec![e()]);
    assert!(!code_review::section(&now).unwrap().entries[0].broke_off);
}

#[test]
fn finding_text_is_escaped_and_never_a_link() {
    let text = "<script>alert(1)</script> at https://example.com/x";
    let a = f(&[text], true);
    let e = k("1234567890", "bob", vec![Did::Started, Did::Posted], a);
    let p = html(&story(Some(Read(Some(1))), None, vec![e]));
    assert!(p.contains("&#60;script&#62;alert(1)&#60;/script&#62; at https://example.com/x"));
    assert!(!p.contains("<script>"));
    assert!(!p.contains("href=\"https://example.com"));
    assert!(p.contains("<a class=\"link-btn\" href=\"https://github.com/o/r/pull/404\""));
}
