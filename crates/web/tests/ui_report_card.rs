//! Render test for the `Report card` section of the task panel (docs/UI.md).

use conyard_engine::{
    grades::{Area, Entry, Grade},
    queue,
    story::{Attempt, Story},
};
use conyard_web::view::panel;

fn attempt(number: i64, card: Option<Vec<Entry>>) -> Attempt {
    Attempt {
        number,
        worker: "local-w".into(),
        started: 36_000,
        ended: Some(36_134),
        tokens_in: 120,
        tokens_out: 30,
        result_reason: None,
        flags: Vec::new(),
        card,
        checks: Vec::new(),
        steps: Vec::new(),
        logs_removed: false,
    }
}

fn entry(area: Area, grade: Grade, evidence: &str) -> Entry {
    Entry {
        area,
        grade,
        evidence: evidence.into(),
    }
}

fn story(attempts: Vec<Attempt>) -> Story {
    Story {
        id: 311,
        goal: "Fix rounding".into(),
        done_when: "totals match".into(),
        paths: vec!["src/tax.rs".into()],
        not: Vec::new(),
        state: queue::State::Review,
        reason: None,
        priority: 0,
        project: "demo-shop".into(),
        issue: None,
        worker: Some("local-w".into()),
        local: Some(true),
        pull_request: None,
        patch: None,
        attempts,
        entries: Vec::new(),
        note: None,
        code_review: Default::default(),
    }
}

#[test]
fn the_page_shows_the_report_card_of_the_newest_attempt_that_has_one() {
    let old = vec![
        entry(Area::Goal, Grade::Proven, "An older card, left out."),
        entry(Area::Security, Grade::NotChecked, "Old security line."),
    ];
    let new = vec![
        entry(
            Area::Goal,
            Grade::Proven,
            "A new test failed on the old code.",
        ),
        entry(
            Area::ExistingBehaviour,
            Grade::Weak,
            "Lines are removed, so existing behaviour is not fully proven.",
        ),
        entry(
            Area::Security,
            Grade::NotChecked,
            "No security check was run on the change.",
        ),
    ];
    let s = story(vec![attempt(1, Some(old)), attempt(2, Some(new))]);
    let html = panel::page(&s).unwrap();
    assert!(
        html.contains("<h2 id=\"report-h\">Report card</h2>"),
        "{html}"
    );
    assert!(
        html.contains("<p class=\"hint\">Worst grade: weak · 1 area not checked</p>"),
        "{html}"
    );
    // One row per area: the area, the grade as a word, and the evidence.
    assert!(html.contains("<dt>goal</dt>"), "{html}");
    assert!(
        html.contains("<span class=\"tag ok\">proven</span> A new test failed"),
        "{html}"
    );
    assert!(html.contains("on the old code.</dd>"), "{html}");
    assert!(html.contains("<dt>existing behaviour</dt>"), "{html}");
    assert!(
        html.contains("<span class=\"tag flag\">weak</span> Lines are removed"),
        "{html}"
    );
    assert!(html.contains("<dt>security</dt>"), "{html}");
    assert!(
        html.contains("<span class=\"tag muted\">not checked</span> No security check"),
        "{html}"
    );
    // Only the newest attempt with a card is shown.
    assert!(!html.contains("An older card"), "{html}");
    assert!(panel::live(&s).unwrap().contains("Report card"));
}

#[test]
fn a_task_without_a_card_shows_no_report_card_section() {
    let s = story(vec![attempt(1, None), attempt(2, None)]);
    let html = panel::page(&s).unwrap();
    assert!(!html.contains("Report card"), "{html}");
    assert!(!html.contains("report-h"), "{html}");
    assert!(!panel::live(&s).unwrap().contains("Report card"));
}

#[test]
fn a_card_of_an_earlier_attempt_says_so() {
    let card = vec![entry(Area::Goal, Grade::Proven, "A new test failed.")];
    let s = story(vec![attempt(1, Some(card)), attempt(2, None)]);
    let html = panel::page(&s).unwrap();
    assert!(
        html.contains("0 areas not checked · from attempt 1, not from the newest one</p>"),
        "{html}"
    );
}
