//! Keys and the live details view, without a terminal (docs/PLAN.md §11).

use conyard_engine::{
    overview::{Card, Overview},
    queue::State,
};
use conyard_tui::{app::App, view};
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
};

fn card(id: i64, state: State, goal: &str) -> Card {
    Card {
        id,
        goal: goal.into(),
        state,
        ..Card::default()
    }
}

fn board(cards: Vec<Card>) -> Overview {
    Overview {
        cards,
        workers: Vec::new(),
        broken: Vec::new(),
    }
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn started(data: &Overview) -> App {
    let mut app = App::default();
    app.sync(data);
    app
}

fn screen(app: &App, data: &Overview) -> String {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| {
        view::draw(f, data, app.selected);
        view::draw_details(f, data, app.selected.filter(|_| app.details));
    })
    .unwrap();
    let b = t.backend().buffer();
    (0..30)
        .map(|y| (0..100).map(|x| b[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn arrow_keys_and_hjkl_move_only_between_existing_cards() {
    let data = board(vec![
        card(1, State::Queued, "One"),
        card(2, State::Queued, "Two"),
        card(3, State::Running, "Three"),
        card(4, State::Checking, "Four"),
        card(5, State::NeedsYou, "Five"),
    ]);
    let mut app = started(&data);
    assert_eq!(app.selected, Some(1));
    let moves = [
        (KeyCode::Down, Some(2)),
        (KeyCode::Char('k'), Some(1)),
        (KeyCode::Up, Some(1)),
        (KeyCode::Char('l'), Some(3)),
        (KeyCode::Right, Some(5)),
        (KeyCode::Char('j'), Some(5)),
        (KeyCode::Char('h'), Some(3)),
        (KeyCode::Left, Some(1)),
        (KeyCode::Left, Some(1)),
        (KeyCode::Char('j'), Some(2)),
        (KeyCode::Char('l'), Some(4)),
        (KeyCode::Char('h'), Some(2)),
    ];
    for (code, want) in moves {
        assert!(!app.key(&data, press(code)));
        assert_eq!(app.selected, want, "after {code:?}");
    }
    assert!(!app.key(&data, ctrl('j')));
    assert_eq!(app.selected, Some(2));
}

#[test]
fn enter_esc_q_and_ctrl_c_open_close_and_leave() {
    let data = board(vec![card(1, State::Queued, "One")]);
    let mut app = started(&data);
    assert!(!app.details);
    assert!(!app.key(&data, press(KeyCode::Enter)) && app.details);
    assert!(!app.key(&data, press(KeyCode::Char('j'))) && app.details);
    assert!(!app.key(&data, press(KeyCode::Esc)) && !app.details);
    assert!(!app.key(&data, press(KeyCode::Enter)) && app.details);
    assert!(!app.key(&data, press(KeyCode::Enter)) && !app.details);
    assert!(app.key(&data, ctrl('c')));
    assert!(app.key(&data, press(KeyCode::Char('q'))));
}

#[test]
fn an_empty_board_keeps_no_selection_and_never_opens_details() {
    let empty = board(Vec::new());
    let mut app = started(&empty);
    assert_eq!((app.selected, app.details), (None, false));
    let codes = ['h', 'j', 'k', 'l'].into_iter().map(KeyCode::Char).chain([
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Enter,
        KeyCode::Esc,
    ]);
    for code in codes {
        assert!(!app.key(&empty, press(code)), "{code:?}");
        assert_eq!((app.selected, app.details), (None, false));
    }
    assert!(app.key(&empty, press(KeyCode::Char('q'))));
    assert!(started(&empty).key(&empty, ctrl('c')));
}

#[test]
fn a_disappearing_card_closes_details_and_keeps_movement_valid() {
    let queued = |ids: &[i64]| {
        ids.iter()
            .map(|&id| card(id, State::Queued, "Queued"))
            .collect::<Vec<_>>()
    };
    let mut data = board([queued(&[1, 2, 3]), vec![card(5, State::NeedsYou, "Five")]].concat());
    let mut app = started(&data);
    app.key(&data, press(KeyCode::Enter));
    assert!(app.details);
    data = board([queued(&[2, 3]), vec![card(5, State::NeedsYou, "Five")]].concat());
    app.sync(&data);
    assert_eq!(app.selected, Some(2));
    assert!(!app.details);
    for (code, want) in [(KeyCode::Down, Some(3)), (KeyCode::Right, Some(5))] {
        for _ in 0..4 {
            assert!(!app.key(&data, press(code)));
            assert!(data.cards.iter().any(|c| Some(c.id) == app.selected));
        }
        assert_eq!(app.selected, want);
    }
    let empty = board(Vec::new());
    assert!(!app.key(&empty, press(KeyCode::Char('j'))));
    assert_eq!((app.selected, app.details), (None, false));
}

#[test]
fn drawn_details_show_goal_done_when_reason_and_recent_steps() {
    let mut c = card(7, State::NeedsYou, "Pick a branch name");
    c.done_when = "A branch is chosen and recorded".into();
    c.reason = Some("Two branches look alike".into());
    c.recent_steps = vec![
        "read crates/tui/src/view.rs".into(),
        "asked about the branch".into(),
    ];
    let data = board(vec![c]);
    let mut app = started(&data);
    assert!(!screen(&app, &data).contains("Goal:"));
    app.key(&data, press(KeyCode::Enter));
    let shown = screen(&app, &data);
    for want in [
        "Task #7",
        "Goal: Pick a branch name",
        "Done when: A branch is chosen and recorded",
        "Reason: Two branches look alike",
        "Recent steps:",
        "read crates/tui/src/view.rs",
        "asked about the branch",
    ] {
        assert!(shown.contains(want), "{want}");
    }
    app.key(&data, press(KeyCode::Esc));
    assert!(!screen(&app, &data).contains("Recent steps:"));
}
