//! The counts at the top of the board travel with the live columns (docs/UI.md).

use conyard_engine::{overview, queue};
use conyard_web::view::board;

fn card(id: usize, state: queue::State) -> overview::Card {
    overview::Card {
        id: id as i64,
        goal: format!("Goal {id}"),
        state,
        ..Default::default()
    }
}

fn data(active: usize, needs_you: usize, review: usize) -> overview::Overview {
    let mut cards = Vec::new();
    for id in 0..active {
        cards.push(card(id, queue::State::Running));
    }
    for id in active..active + needs_you {
        cards.push(card(id, queue::State::NeedsYou));
    }
    for id in active + needs_you..active + needs_you + review {
        cards.push(card(id, queue::State::Review));
    }
    overview::Overview {
        cards,
        workers: Vec::new(),
        broken: Vec::new(),
    }
}

#[test]
fn live_carries_the_head_counts() {
    let html = board::live(&data(2, 3, 1)).unwrap();
    assert!(html.starts_with("<div class=\"view-head\">"), "{html}");
    assert_eq!(html.matches("class=\"head-counts\"").count(), 1);
    for count in ["2 running", "3 need you", "1 ready for review"] {
        assert_eq!(html.matches(count).count(), 1, "{count} in {html}");
    }
    assert!(html.contains("<span class=\"tag flag\">3 need you</span>"));
}

#[test]
fn head_counts_change_with_the_columns() {
    let first = board::live(&data(2, 3, 1)).unwrap();
    let second = board::live(&data(1, 0, 4)).unwrap();
    for count in ["1 running", "0 need you", "4 ready for review"] {
        assert_eq!(second.matches(count).count(), 1, "{count} in {second}");
    }
    for count in ["2 running", "3 need you", "1 ready for review"] {
        assert!(!second.contains(count), "{count} in {second}");
    }
    assert!(first.contains("class=\"tag flag\""));
    assert!(!second.contains("class=\"tag flag\""));
}

#[test]
fn full_page_has_each_count_once() {
    let data = data(2, 3, 1);
    let page = board::page(&data).unwrap();
    assert_eq!(page.matches("class=\"view-head\"").count(), 1);
    assert_eq!(page.matches("class=\"head-counts\"").count(), 1);
    for count in ["2 running", "3 need you", "1 ready for review"] {
        assert_eq!(page.matches(count).count(), 1, "{count} in {page}");
    }
    assert!(page.contains(&board::live(&data).unwrap()));
}
