//! The board drawn with ratatui's TestBackend (docs/UI.md, docs/PLAN.md §11).

use conyard_engine::{
    overview::{Card, Overview, WorkerInfo},
    queue::{CodeReview, State},
    waits,
};
use conyard_tui::{app::App, view::draw};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    style::Color,
    text::Span,
};

const TITLES: [&str; 6] = [
    "Proposed",
    "Queued",
    "In progress",
    "Needs you",
    "Ready for you",
    "Done",
];

fn card(id: i64, state: State, goal: &str) -> Card {
    Card {
        id,
        goal: goal.into(),
        priority: 0,
        project: "demo".into(),
        issue: None,
        state,
        reason: None,
        worker: None,
        local: None,
        seconds: None,
        attempt: None,
        step: None,
        checks: None,
        took: None,
        flags: Vec::new(),
        pull_request: None,
        changed_at: id,
        // Only what this test is about. New fields need no change here.
        ..Card::default()
    }
}

fn worker(name: &str, local: bool, state: &'static str, task: Option<i64>) -> WorkerInfo {
    worker_kind(name, local, false, state, task)
}

/// A worker with its kind of agent set, for the symbol on its line.
fn worker_kind(
    name: &str,
    local: bool,
    own_agent: bool,
    state: &'static str,
    task: Option<i64>,
) -> WorkerInfo {
    WorkerInfo {
        name: name.into(),
        local,
        own_agent,
        reviews_only: false,
        effort: "default".into(),
        state,
        tasks: task.into_iter().collect(),
    }
}

fn screen(w: u16, h: u16, data: &Overview, sel: Option<i64>) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| draw(f, data, sel)).unwrap();
    let b = t.backend().buffer();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| b[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn buffer(w: u16, h: u16, data: &Overview, sel: Option<i64>) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| draw(f, data, sel)).unwrap();
    t.backend().buffer().clone()
}

/// Finds the first cell holding `needle` and returns its position.
fn cell_at(b: &Buffer, needle: &str) -> (u16, u16) {
    for y in 0..b.area().height {
        let row: String = (0..b.area().width).map(|x| b[(x, y)].symbol()).collect();
        if let Some(x) = row.find(needle) {
            // A dot is one cell but three bytes.
            return (row[..x].chars().count() as u16, y);
        }
    }
    panic!("the board holds no {needle:?}");
}

#[test]
fn empty_board_shows_headers_and_counts() {
    let empty = Overview {
        cards: Vec::new(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let all = screen(160, 40, &empty, None);
    assert!(all.contains("Workers: none"));
    for t in TITLES {
        assert!(all.contains(&format!("{t} (0)")), "{t}");
    }
    let narrow = screen(80, 24, &empty, None);
    assert!(narrow.contains("Proposed (0)"));
    assert!(!TITLES[1..].iter().any(|t| narrow.contains(*t)));
}

#[test]
fn worker_line_shows_name_tier_state_and_task() {
    let data = Overview {
        cards: Vec::new(),
        workers: vec![
            worker("local-w", true, "working", Some(42)),
            worker("host-w", false, "idle", None),
        ],
        broken: Vec::new(),
    };
    for (w, h) in [(160, 40), (80, 24)] {
        let strip = screen(w, h, &data, None);
        assert!(strip.contains("↗ local-w local working #42"), "{strip}");
        assert!(!strip.contains("host-w"), "{strip}");
        assert!(strip.contains("  |  1 idle"), "{strip}");
    }
}

#[test]
fn worker_line_marks_its_kind_before_the_name() {
    let own_only = Overview {
        cards: Vec::new(),
        workers: vec![worker_kind("own-w", true, true, "working", Some(7))],
        broken: Vec::new(),
    };
    let text = screen(160, 40, &own_only, None);
    assert!(text.contains("◆ own-w local working #7"), "{text}");
    assert!(!text.contains('↗'), "{text}");
    assert!(!text.contains("◆ own agent"), "{text}");
    let other_only = Overview {
        cards: Vec::new(),
        workers: vec![worker("host-w", false, "idle", None)],
        broken: Vec::new(),
    };
    let text = screen(160, 40, &other_only, None);
    assert!(text.contains("Workers: 1 idle"), "{text}");
    assert!(!text.contains('↗'), "{text}");
    assert!(!text.contains("↗ other program"), "{text}");
}

#[test]
fn worker_line_ends_with_a_legend_when_both_kinds_run() {
    let data = Overview {
        cards: Vec::new(),
        workers: vec![
            worker_kind("own-w", true, true, "working", Some(7)),
            worker("host-w", false, "working", Some(8)),
        ],
        broken: Vec::new(),
    };
    let text = screen(200, 40, &data, None);
    assert!(text.contains("◆ own-w local working #7"), "{text}");
    assert!(text.contains("↗ host-w hosted working #8"), "{text}");
    assert!(text.contains("· ◆ own agent  ↗ other program"), "{text}");
}

#[test]
fn a_reviews_only_worker_has_its_own_symbol_and_legend() {
    let reviewer = || WorkerInfo {
        reviews_only: true,
        ..worker("review-w", false, "working", Some(11))
    };
    let only = Overview {
        cards: Vec::new(),
        workers: vec![reviewer()],
        broken: Vec::new(),
    };
    let text = screen(160, 40, &only, None);
    assert!(text.contains("◇ review-w hosted working #11"), "{text}");
    assert!(!text.contains('↗') && !text.contains('◆'), "{text}");
    assert!(!text.contains("only reviews"), "{text}");
    let with_own = Overview {
        cards: Vec::new(),
        workers: vec![
            worker_kind("own-w", true, true, "working", Some(7)),
            reviewer(),
        ],
        broken: Vec::new(),
    };
    let text = screen(200, 40, &with_own, None);
    assert!(text.contains("◇ review-w hosted working #11"), "{text}");
    assert!(text.contains("· ◆ own agent  ◇ only reviews"), "{text}");
    let all = Overview {
        cards: Vec::new(),
        workers: vec![
            worker_kind("own-w", true, true, "working", Some(7)),
            worker("host-w", false, "working", Some(8)),
            reviewer(),
        ],
        broken: Vec::new(),
    };
    let text = screen(240, 40, &all, None);
    assert!(text.contains("↗ host-w hosted working #8"), "{text}");
    assert!(
        text.contains("· ◆ own agent  ↗ other program  ◇ only reviews"),
        "{text}"
    );
}

#[test]
fn while_nobody_works_the_row_below_the_workers_says_why() {
    let mut held = card(70, State::Queued, "Fix board layout");
    held.waits = Some(waits::Reason::Held(
        50,
        "crates/web/assets/board.css".into(),
    ));
    let reviews = Overview {
        cards: vec![
            card(50, State::Review, "First"),
            card(51, State::Review, "Second"),
            card(52, State::Review, "Third"),
            held,
        ],
        workers: vec![
            worker_kind("own-w", true, true, "idle", None),
            worker("host-w", false, "idle", None),
        ],
        broken: Vec::new(),
    };
    // Also in a narrow window, where the row of the workers is cut off.
    for width in [240, 80, 40] {
        let text = screen(width, 40, &reviews, None);
        let mut rows = text.lines();
        assert!(rows.next().unwrap().starts_with("Workers: "), "{text}");
        assert_eq!(
            rows.next().unwrap().trim_end(),
            "3 results wait for your review",
            "{text}"
        );
    }
    let empty = Overview {
        cards: Vec::new(),
        workers: vec![worker("local-w", true, "idle", None)],
        broken: Vec::new(),
    };
    let text = screen(160, 40, &empty, None);
    assert!(
        text.contains("No task is ready to start") && !text.contains('·'),
        "{text}"
    );
}

#[test]
fn running_or_checking_card_leaves_the_worker_line_as_before() {
    for state in [State::Running, State::Checking] {
        let data = Overview {
            cards: vec![card(12, state, "Replace queries")],
            workers: vec![worker("local-w", true, "working", Some(12))],
            broken: Vec::new(),
        };
        let text = screen(160, 40, &data, None);
        assert!(
            text.contains("Workers: ↗ local-w local working #12"),
            "{text}"
        );
        assert!(!text.contains('·'), "{text}");
        assert_eq!(text.lines().nth(1).unwrap().trim(), "", "{text}");
    }
}

#[test]
fn worker_line_keeps_its_marks_in_a_narrow_window() {
    let data = Overview {
        cards: Vec::new(),
        workers: vec![
            worker_kind("own-w", true, true, "working", Some(7)),
            worker("host-w", false, "working", Some(8)),
        ],
        broken: Vec::new(),
    };
    let text = screen(40, 6, &data, None);
    assert!(text.contains('◆') && text.contains('↗'), "{text}");
    assert!(
        text.lines().all(|l| l.chars().all(|c| !c.is_control())),
        "{text}"
    );
}

#[test]
fn worker_line_lists_only_working_workers_and_counts_the_others() {
    let mut workers: Vec<_> = (1..=12)
        .map(|i| worker(&format!("w{i}"), i % 2 == 0, "idle", None))
        .collect();
    workers[1] = worker_kind("own-w", true, true, "working", Some(7));
    workers[4] = worker("host-w", false, "working", Some(8));
    workers[9] = WorkerInfo {
        reviews_only: true,
        ..worker("review-w", false, "working", Some(11))
    };
    let data = Overview {
        cards: Vec::new(),
        workers,
        broken: Vec::new(),
    };
    let text = screen(240, 40, &data, None);
    let first = text.lines().next().unwrap().trim_end();
    assert_eq!(
        first,
        "Workers: ◆ own-w local working #7  |  ↗ host-w hosted working #8  |  ◇ review-w hosted working #11  |  9 idle · ◆ own agent  ↗ other program  ◇ only reviews  |  effort: own-w default, host-w default, review-w default"
    );
    assert!(!first.contains("w1 "), "{first}");
}

#[test]
fn all_idle_workers_count_without_a_legend() {
    let data = Overview {
        cards: Vec::new(),
        workers: (1..=11)
            .map(|i| worker(&format!("w{i}"), true, "idle", None))
            .collect(),
        broken: Vec::new(),
    };
    let text = screen(160, 40, &data, None);
    assert_eq!(text.lines().next().unwrap().trim_end(), "Workers: 11 idle");
    assert!(!text.contains('·'), "{text}");
}

#[test]
fn all_working_workers_are_listed_without_a_count() {
    let data = Overview {
        cards: Vec::new(),
        workers: vec![
            worker("a-w", true, "working", Some(1)),
            worker_kind("b-w", false, true, "working", Some(2)),
        ],
        broken: Vec::new(),
    };
    let text = screen(160, 40, &data, None);
    assert_eq!(
        text.lines().next().unwrap().trim_end(),
        "Workers: ↗ a-w local working #1  |  ◆ b-w hosted working #2 · ◆ own agent  ↗ other program  |  effort: a-w default, b-w default"
    );
    assert!(!text.contains("idle"), "{text}");
}

#[test]
fn working_worker_at_the_end_of_twelve_fits_in_a_narrow_window() {
    let mut workers: Vec<_> = (1..=11)
        .map(|i| worker(&format!("w{i}"), true, "idle", None))
        .collect();
    workers.push(worker("last-w", false, "working", Some(99)));
    let data = Overview {
        cards: Vec::new(),
        workers,
        broken: Vec::new(),
    };
    let text = screen(80, 24, &data, None);
    assert_eq!(
        text.lines().next().unwrap().trim_end(),
        "Workers: ↗ last-w hosted working #99  |  11 idle  |  effort: last-w default"
    );
}

/// Workers that are not working, in one state.
fn resting(count: usize, state: &'static str) -> Vec<WorkerInfo> {
    (1..=count)
        .map(|i| worker(&format!("{state}-w{i}"), true, state, None))
        .collect()
}

#[test]
fn idle_and_off_are_counted_separately_without_a_working_worker() {
    let mut held = card(70, State::Queued, "Fix board layout");
    held.waits = Some(waits::Reason::Held(
        50,
        "crates/web/assets/board.css".into(),
    ));
    let mut workers = resting(3, "idle");
    workers.extend(resting(2, "off"));
    let data = Overview {
        cards: vec![
            card(50, State::Review, "First"),
            card(51, State::Review, "Second"),
            card(52, State::Review, "Third"),
            held,
        ],
        workers,
        broken: Vec::new(),
    };
    let text = screen(160, 40, &data, None);
    let mut rows = text.lines();
    assert_eq!(rows.next().unwrap().trim_end(), "Workers: 3 idle, 2 off");
    assert_eq!(
        rows.next().unwrap().trim_end(),
        "3 results wait for your review"
    );
    assert!(!text.contains('·'), "{text}");
}

#[test]
fn idle_and_off_are_counted_separately_after_working_workers() {
    let mut workers = vec![
        worker_kind("own-w", true, true, "working", Some(7)),
        worker("host-w", false, "working", Some(8)),
    ];
    workers.extend(resting(3, "idle"));
    workers.extend(resting(2, "off"));
    let data = Overview {
        cards: Vec::new(),
        workers,
        broken: Vec::new(),
    };
    let text = screen(200, 40, &data, None);
    assert_eq!(
        text.lines().next().unwrap().trim_end(),
        "Workers: ◆ own-w local working #7  |  ↗ host-w hosted working #8  |  3 idle, 2 off · ◆ own agent  ↗ other program  |  effort: own-w default, host-w default"
    );
    assert_eq!(
        text.lines().nth(1).unwrap().trim_end(),
        "No task is ready to start",
        "{text}"
    );
}

#[test]
fn only_off_is_counted_without_idle() {
    for working in [false, true] {
        let mut workers = resting(2, "off");
        if working {
            workers.push(worker("work-w", false, "working", Some(12)));
        }
        let data = Overview {
            cards: Vec::new(),
            workers,
            broken: Vec::new(),
        };
        let text = screen(160, 40, &data, None);
        let expected = if working {
            "Workers: ↗ work-w hosted working #12  |  2 off  |  effort: work-w default"
        } else {
            "Workers: 2 off"
        };
        assert_eq!(text.lines().next().unwrap().trim_end(), expected);
        assert!(!text.contains("idle"), "{text}");
    }
}

#[test]
fn only_idle_is_counted_without_off() {
    for working in [false, true] {
        let mut workers = resting(3, "idle");
        if working {
            workers.push(worker("work-w", false, "working", Some(12)));
        }
        let data = Overview {
            cards: Vec::new(),
            workers,
            broken: Vec::new(),
        };
        let text = screen(160, 40, &data, None);
        let expected = if working {
            "Workers: ↗ work-w hosted working #12  |  3 idle  |  effort: work-w default"
        } else {
            "Workers: 3 idle"
        };
        assert_eq!(text.lines().next().unwrap().trim_end(), expected);
        assert!(!text.contains("off"), "{text}");
    }
}

#[test]
fn wide_board_shows_columns_counts_cards_step_and_time() {
    let mut running = card(12, State::Running, "Replace N+1 queries");
    running.priority = 2;
    running.worker = Some("local-w".into());
    running.local = Some(true);
    running.seconds = Some(134);
    running.step = Some("edit src/work.rs".into());
    let mut checking = card(13, State::Checking, "Check the diff");
    checking.worker = Some("host-w".into());
    checking.local = Some(false);
    checking.seconds = Some(5);
    checking.step = Some("cargo test".into());
    let mut needs = card(30, State::NeedsYou, "Which branch should we keep?");
    needs.priority = 1;
    let data = Overview {
        cards: vec![
            card(11, State::Proposed, "Cache category counts"),
            running,
            checking,
            needs,
            card(50, State::Review, "Tidy imports"),
            card(60, State::Merged, "Fix cart tax rounding"),
            card(70, State::Rejected, "Not wanted"),
            card(71, State::Cancelled, "Stopped"),
        ],
        workers: vec![worker("local-w", true, "working", Some(12))],
        broken: Vec::new(),
    };
    let text = screen(160, 40, &data, None);
    for h in [
        "Proposed (1)",
        "Queued (0)",
        "In progress (2)",
        "Needs you (1)",
        "Ready for you (1)",
        "Done (1)",
    ] {
        assert!(text.contains(h), "{h}");
    }
    for want in [
        "#11 P0",
        "#12 P2",
        "Replace N+1 queries",
        "local-w local",
        "2m 14s",
        "edit src/work.rs",
        "Check the diff",
        "0m 05s",
        "cargo test",
        "Which branch should we",
        "keep?",
        "#30 P1",
        "host-w hosted",
    ] {
        assert!(text.contains(want), "{want}");
    }
    assert!(!text.contains("Not wanted") && !text.contains("Stopped"));
    let row = text.lines().position(|l| l.contains("#12 P2")).unwrap();
    assert!(text.lines().nth(row).unwrap()[52..78].contains("#12 P2"));
}

#[test]
fn long_goals_take_at_most_two_lines_at_both_sizes() {
    let long = "Refactor the checkout pricing engine so tax rounding is stable across \
                currencies and coupons and discounts and refunds and every edge case \
                in the legacy test suite without changing the public API";
    let mut c = card(7, State::Queued, long);
    c.worker = Some("w".into());
    c.local = Some(true);
    let data = Overview {
        cards: vec![c],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    for (w, h) in [(160, 40), (80, 24)] {
        let text = screen(w, h, &data, Some(7));
        let rows: Vec<_> = text.lines().collect();
        let head = rows.iter().position(|l| l.contains("#7 P0")).unwrap();
        assert!(rows[head + 1].contains("Refactor"));
        assert!(rows[head + 2].contains('…'));
        assert!(rows[head + 3].contains("w local"));
        assert!(rows[head + 2].trim().chars().count() <= if w < 100 { 80 } else { 26 });
    }
}

#[test]
fn control_characters_in_goals_and_steps_are_removed() {
    let mut c = card(9, State::Running, "Fix \x1b[31mrounding\r\n\t\0bug");
    c.worker = Some("local-w".into());
    c.local = Some(true);
    c.seconds = Some(134);
    c.step = Some("read \x1b[32msrc/work.rs\r\n\t\x07now".into());
    let data = Overview {
        cards: vec![c],
        workers: vec![worker("local-w", true, "working", Some(9))],
        broken: Vec::new(),
    };
    let text = screen(80, 24, &data, Some(9));
    assert!(text.contains("Fix [31mroundingbug"));
    assert!(text.contains("read [32msrc/work.rsnow"));
    assert!(text.lines().all(|l| l.chars().all(|c| !c.is_control())));
}

#[test]
fn queued_cards_say_what_they_wait_for_and_clean_the_file_name() {
    let mut held = card(70, State::Queued, "Fix board layout");
    held.waits = Some(waits::Reason::Held(
        69,
        "crates/web/assets/board.css".into(),
    ));
    let mut after = card(71, State::Queued, "Add tax tests");
    after.waits = Some(waits::Reason::After(166));
    let mut free = card(72, State::Queued, "Tidy imports");
    free.waits = Some(waits::Reason::FreeWorker);
    let mut running = card(73, State::Running, "Ship it");
    running.waits = Some(waits::Reason::FreeWorker);
    let mut unsafe_card = card(74, State::Queued, "Clean markup");
    unsafe_card.waits = Some(waits::Reason::Held(69, "src/\x1b[31mboard.css".into()));
    let mut postponed = card(75, State::Queued, "Wait a bit");
    postponed.waits = Some(waits::Reason::Until(14 * 3600));
    let data = Overview {
        cards: vec![held, after, free, running, unsafe_card, postponed],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let text = screen(180, 40, &data, None);
    for want in [
        "waits for #69 (board.css)",
        "waits for issue #166",
        "waits for a free worker",
        "waits for #69 ([31mboard.css)",
    ] {
        assert!(text.contains(want), "{want} in {text}");
    }
    assert_eq!(text.matches("waits for a free worker").count(), 1);
    assert!(text.lines().all(|l| l.chars().all(|c| !c.is_control())));
}

#[test]
fn selected_card_is_marked_and_narrow_shows_its_column() {
    let mut needs = card(30, State::NeedsYou, "Pick a branch name");
    needs.priority = 1;
    let data = Overview {
        cards: vec![
            card(1, State::Proposed, "Proposed work"),
            card(2, State::Queued, "Queued work"),
            needs,
            card(4, State::Review, "Review this"),
            card(5, State::Merged, "Already done"),
        ],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    for (w, h) in [(160, 40), (80, 24)] {
        let text = screen(w, h, &data, Some(30));
        let shown = TITLES.iter().filter(|t| text.contains(**t)).count();
        assert_eq!(shown, if w < 100 { 1 } else { 6 });
        assert!(text.contains("Needs you (1)") && text.contains("> ○ #30 P1"));
        assert!(
            text.contains('┌') && text.contains('┐') && text.contains('└') && text.contains('┘')
        );
        assert!(text.lines().any(|l| l.contains('│') && l.contains('>')));
    }
    let narrow = screen(80, 24, &data, None);
    assert!(narrow.contains("Proposed (1)") && !narrow.contains("Queued (1)"));
}

#[test]
fn state_colors_and_dots_follow_ui_md() {
    let data = Overview {
        cards: vec![
            card(11, State::Proposed, "Cache counts"),
            card(12, State::Queued, "Wait for a slot"),
            card(13, State::Running, "Replace queries"),
            card(14, State::Checking, "Check the diff"),
            card(15, State::NeedsYou, "Which branch?"),
            card(16, State::Review, "Tidy imports"),
            card(17, State::Merged, "Fix tax rounding"),
        ],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let b = buffer(160, 40, &data, None);
    let expected: &[(i64, Color, &str)] = &[
        (11, Color::Yellow, "○"),
        (12, Color::Gray, "○"),
        (13, Color::Blue, "●"),
        (14, Color::Blue, "●"),
        (15, Color::Yellow, "○"),
        (16, Color::Green, "○"),
        (17, Color::Green, "○"),
    ];
    for (id, color, dot) in expected {
        let (x, y) = cell_at(&b, &format!("#{} P0", id));
        assert_eq!(b[(x, y)].fg, *color, "card #{}", id);
        let row: String = (0..b.area().width).map(|cx| b[(cx, y)].symbol()).collect();
        assert_eq!(
            b[(x - 2, y)].symbol(),
            *dot,
            "dot of card #{}: {:?}",
            id,
            row
        );
    }
    let titles: &[(usize, Color)] = &[
        (0, Color::Yellow),
        (1, Color::Gray),
        (2, Color::Blue),
        (3, Color::Yellow),
        (4, Color::Green),
        (5, Color::Green),
    ];
    for (i, color) in titles {
        let (x, y) = cell_at(&b, TITLES[*i]);
        assert_eq!(b[(x, y)].fg, *color, "title {}", TITLES[*i]);
    }
}

#[test]
fn board_ends_at_widths_one_two_three_and_ten() {
    let long = "Refactor the checkout pricing engine so tax rounding is stable across currencies and coupons";
    let data = Overview {
        cards: vec![card(7, State::Queued, long)],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    for w in [1, 2, 3, 10] {
        let text = screen(w, 5, &data, Some(7));
        assert!(
            text.lines().all(|l| l.chars().all(|c| !c.is_control())),
            "width {w}"
        );
    }
    assert!(screen(10, 5, &data, Some(7)).contains("Queued (1)"));
}

#[test]
fn wide_goal_text_stays_inside_its_column() {
    let data = Overview {
        cards: vec![card(
            7,
            State::Queued,
            "中文测试 中文测试 中文测试 中文测试",
        )],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let mut t = Terminal::new(TestBackend::new(160, 12)).unwrap();
    t.draw(|f| draw(f, &data, Some(7))).unwrap();
    let b = t.backend().buffer();
    // A wide symbol occupies its cell and the next one (a blank placeholder).
    fn row_cells(b: &Buffer, y: u16, x0: u16, x1: u16) -> usize {
        let mut cells = 0;
        let mut x = x0;
        while x < x1 {
            let w = Span::raw(b[(x, y)].symbol()).width();
            cells += w;
            x += w.max(1) as u16;
        }
        cells
    }
    let base = 160 / TITLES.len() as u16;
    assert!(screen(160, 12, &data, Some(7)).contains('中'));
    for y in 2..12 {
        for i in 0..TITLES.len() {
            let x0 = i as u16 * base;
            assert!(
                row_cells(b, y, x0, x0 + base) <= base as usize,
                "row {y} column {i}"
            );
        }
    }
}

#[test]
fn broken_main_branch_appears_under_the_worker_line_in_amber() {
    let mut data = Overview {
        cards: Vec::new(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let plain = screen(160, 12, &data, None);
    assert!(!plain.contains("The main branch of"), "{plain}");

    let line = "The main branch of demo-shop fails its checks at abcdef12: error: test failed";
    data.broken = vec![line.into()];
    let b = buffer(160, 12, &data, None);
    let text = screen(160, 12, &data, None);
    assert_eq!(text.lines().next().unwrap().trim_end(), "Workers: none");
    assert_eq!(text.lines().nth(1).unwrap().trim_end(), line);
    let (x, y) = cell_at(&b, "The main branch");
    assert_eq!(y, 1);
    assert_eq!(b[(x, y)].fg, Color::Yellow);
    assert_eq!(text.lines().nth(2).unwrap().trim(), "");
    assert!(text.lines().nth(3).unwrap().contains("Proposed (0)"));

    data.broken
        .push("The main branch of other fails its checks at 9999aaaa: cargo test failed".into());
    let two = screen(160, 12, &data, None);
    assert!(two.contains("demo-shop"), "{two}");
    assert!(two.contains("other fails"), "{two}");
    assert!(two.contains("Proposed (0)"), "{two}");
    assert!(two.lines().all(|l| l.chars().all(|c| !c.is_control())));
}

/// A worker that only reviews, switched on.
fn reviewer(state: &'static str) -> WorkerInfo {
    WorkerInfo {
        reviews_only: true,
        ..worker_kind("reviewer", true, false, state, None)
    }
}

fn waiting_review(id: i64) -> Card {
    Card {
        code_review: Some(CodeReview::Waiting),
        ..card(id, State::Review, "Check the diff")
    }
}

#[test]
fn code_review_column_appears_only_with_a_reviewer() {
    let with = Overview {
        cards: vec![waiting_review(20)],
        workers: vec![reviewer("idle")],
        broken: Vec::new(),
    };
    let text = screen(160, 20, &with, None);
    assert!(text.contains("Code review (1)") && text.contains("Ready for you (0)"));
    assert!(text.contains("#20 P0"));
    let b = buffer(160, 20, &with, None);
    let (x, y) = cell_at(&b, "Code review");
    assert_eq!(b[(x, y)].fg, Color::Green);
    let without = Overview {
        workers: Vec::new(),
        ..with
    };
    let text = screen(160, 20, &without, None);
    assert!(!text.contains("Code review") && text.contains("Ready for you (1)"));
}

#[test]
fn a_read_card_moves_to_ready_for_you_and_keeps_selection() {
    let mut data = Overview {
        cards: vec![waiting_review(20)],
        workers: vec![reviewer("idle")],
        broken: Vec::new(),
    };
    let mut app = App::default();
    app.sync(&data);
    assert_eq!(app.selected, Some(20));
    data.cards[0].code_review = Some(CodeReview::Read(None));
    app.sync(&data);
    assert_eq!(app.selected, Some(20));
    let text = screen(160, 20, &data, app.selected);
    assert!(text.contains("Code review (0)") && text.contains("Ready for you (1)"));
    assert!(text.contains("> ○ #20 P0"), "{text}");
}

#[test]
fn right_from_needs_you_reaches_code_review() {
    let data = Overview {
        cards: vec![
            card(10, State::NeedsYou, "Pick a branch"),
            waiting_review(20),
        ],
        workers: vec![reviewer("idle")],
        broken: Vec::new(),
    };
    let mut app = App::default();
    app.sync(&data);
    assert_eq!(app.selected, Some(10));
    assert!(!app.key(&data, KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)));
    assert_eq!(app.selected, Some(20));
}

#[test]
fn ready_for_you_is_sorted_by_priority_and_number() {
    let mut urgent = card(42, State::Review, "Urgent");
    urgent.priority = 0;
    let mut late = card(41, State::Review, "Later");
    late.priority = 2;
    let mut early = card(40, State::Review, "Earlier");
    early.priority = 2;
    let data = Overview {
        cards: vec![late, early, urgent],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let text = screen(160, 40, &data, None);
    let row = |id: &str| text.find(id).unwrap_or_else(|| panic!("{id} in {text}"));
    assert!(row("#42 P0") < row("#40 P2") && row("#40 P2") < row("#41 P2"));
}
