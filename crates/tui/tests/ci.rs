//! GitHub's checks on the terminal board (docs/UI.md, docs/BOARD.md).

use conyard_engine::{
    ci::{Ci, FailedCheck},
    overview::{Card, Overview, WorkerInfo},
    queue::{CiSeen, Review, State},
};
use conyard_tui::view::draw;
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};

fn card(id: i64, said: Ci) -> Card {
    Card {
        id,
        goal: "Fix the rounding".into(),
        state: State::Review,
        pull_request: Some("https://github.com/o/r/pull/7".into()),
        ci: Some(CiSeen {
            said,
            at: Some(1000),
        }),
        changed_at: id,
        // Only what this test is about. New fields need no change here.
        ..Card::default()
    }
}

fn failed(name: &str) -> Ci {
    Ci::Failed(vec![FailedCheck {
        name: name.into(),
        link: None,
    }])
}

fn board(cards: Vec<Card>, workers: Vec<WorkerInfo>) -> Overview {
    Overview {
        cards,
        workers,
        broken: Vec::new(),
    }
}

fn screen(data: &Overview) -> String {
    let mut t = Terminal::new(TestBackend::new(160, 20)).unwrap();
    t.draw(|f| draw(f, data, None)).unwrap();
    let b = t.backend().buffer();
    (0..20)
        .map(|y| {
            (0..160)
                .map(|x| b[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn buffer(data: &Overview) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(160, 20)).unwrap();
    t.draw(|f| draw(f, data, None)).unwrap();
    t.backend().buffer().clone()
}

/// Finds the first cell holding `needle` and returns its row.
fn row_of(b: &Buffer, needle: &str) -> u16 {
    for y in 0..b.area().height {
        let line: String = (0..b.area().width).map(|x| b[(x, y)].symbol()).collect();
        if line.contains(needle) {
            return y;
        }
    }
    panic!("the board holds no {needle:?}");
}

#[test]
fn a_failed_check_holds_a_card_under_needs_you_even_when_approved() {
    let mut c = card(20, failed("build"));
    c.review = Some(Review::Approved);
    let text = screen(&board(vec![c], Vec::new()));
    assert!(
        text.contains("Needs you (1)") && text.contains("Ready for you (0)"),
        "{text}"
    );
    assert!(text.contains("GitHub: build failed"), "{text}");
    assert!(!text.contains("Code review"), "{text}");
    assert!(
        text.contains("review"),
        "the state word stays review: {text}"
    );
}

#[test]
fn running_checks_stand_under_code_review_without_a_reviewer() {
    let data = board(vec![card(21, Ci::Running)], Vec::new());
    let text = screen(&data);
    assert!(
        text.contains("Code review (1)") && text.contains("Ready for you (0)"),
        "{text}"
    );
    assert!(text.contains("GitHub is checking"), "{text}");
    let b = buffer(&data);
    let goal = row_of(&b, "Fix the rounding");
    let words = row_of(&b, "GitHub is checking");
    assert_eq!(words, goal + 1, "the words stand below the goal");
}

#[test]
fn passed_checks_leave_the_card_under_ready_for_you_without_an_extra_line() {
    let data = board(vec![card(22, Ci::Passed)], Vec::new());
    let text = screen(&data);
    assert!(
        text.contains("Ready for you (1)") && text.contains("Needs you (0)"),
        "{text}"
    );
    assert!(text.contains("#22 P0"), "{text}");
    assert!(!text.contains("GitHub"), "{text}");
    let b = buffer(&data);
    let goal = row_of(&b, "Fix the rounding");
    // The one line below the goal is the worker footer, not a line of checks.
    let below = text.lines().nth(goal as usize + 1).unwrap();
    assert!(below.trim_start().starts_with('-'), "{text}");
}

#[test]
fn an_escape_character_in_a_check_name_never_reaches_the_screen() {
    let data = board(vec![card(23, failed("bu\u{1b}ild"))], Vec::new());
    let text = screen(&data);
    assert!(
        text.lines().all(|l| l.chars().all(|c| !c.is_control())),
        "{text}"
    );
    assert!(text.contains("GitHub: build failed"), "{text}");
}
