//! A reviews-only worker's tile says what it reads now (#991).

use conyard_engine::{overview, queue};
use conyard_web::view::board;

fn reviewer(name: &str, reviews_only: bool, state: &'static str) -> overview::WorkerInfo {
    overview::WorkerInfo {
        name: name.into(),
        local: false,
        effort: "default".into(),
        own_agent: false,
        reviews_only,
        state,
        tasks: Vec::new(),
    }
}

/// A card read by `by` since `since`; its clock is 1120 (changed_at 1000 + waiting 120).
fn reading_card(id: i64, pr: Option<&str>, by: &str, since: i64) -> overview::Card {
    overview::Card {
        id,
        state: queue::State::Review,
        pull_request: pr.map(|n| format!("https://github.com/acme/shop/pull/{n}")),
        changed_at: 1000,
        waiting: Some(120),
        reading: Some((by.into(), since)),
        ..Default::default()
    }
}

fn data(cards: Vec<overview::Card>, workers: Vec<overview::WorkerInfo>) -> overview::Overview {
    overview::Overview {
        cards,
        workers,
        broken: Vec::new(),
    }
}

#[test]
fn a_reviewer_that_reads_one_card_is_working_and_says_so() {
    // Off still counts as working: the review is really being read.
    let data = data(
        vec![reading_card(1, Some("12"), "alice", 940)],
        vec![reviewer("alice", true, "off")],
    );
    let html = board::page(&data).unwrap();
    assert!(html.contains("reads PR #12, 3 min"), "{html}");
    assert!(
        html.contains("<span class=\"worker-state__word\">working</span>"),
        "{html}"
    );
    assert!(!html.contains("worker-state__word\">off<"), "{html}");
}

#[test]
fn a_reviewer_that_reads_two_cards_names_the_longest_and_counts_the_rest() {
    let data = data(
        vec![
            reading_card(7, None, "alice", 940),
            reading_card(12, Some("12"), "alice", 1100),
        ],
        vec![reviewer("alice", true, "idle")],
    );
    let html = board::page(&data).unwrap();
    assert!(html.contains("reads task 7, 3 min and 1 more"), "{html}");
    assert!(!html.contains("reads PR #12"), "{html}");
}

#[test]
fn a_reviewer_that_reads_nothing_looks_as_before() {
    let data = data(
        vec![reading_card(1, Some("12"), "bob", 940)],
        vec![reviewer("alice", true, "idle")],
    );
    let html = board::page(&data).unwrap();
    assert!(html.contains("No task"), "{html}");
    assert!(
        html.contains("<span class=\"worker-state__word\">idle</span>"),
        "{html}"
    );
    assert!(!html.contains("reads "), "{html}");
}

#[test]
fn a_normal_worker_with_the_same_reading_is_unchanged() {
    let data = data(
        vec![reading_card(1, Some("12"), "alice", 940)],
        vec![reviewer("alice", false, "idle")],
    );
    let html = board::page(&data).unwrap();
    assert!(html.contains("No task"), "{html}");
    assert!(
        html.contains("<span class=\"worker-state__word\">idle</span>"),
        "{html}"
    );
    assert!(!html.contains("reads "), "{html}");
}

#[test]
fn the_live_update_shows_the_reading_too() {
    let data = data(
        vec![reading_card(1, Some("12"), "alice", 940)],
        vec![reviewer("alice", true, "off")],
    );
    let live = board::live(&data).unwrap();
    assert!(live.contains("reads PR #12, 3 min"), "{live}");
    assert!(
        live.contains("<span class=\"worker-state__word\">working</span>"),
        "{live}"
    );
}
