//! Render tests for the live board page and its HTML (docs/UI.md).

use conyard_engine::{overview, queue};
use conyard_web::view::board;

fn card(id: i64, state: queue::State) -> overview::Card {
    overview::Card {
        id,
        goal: format!("Goal {id}"),
        priority: 2,
        project: "demo-shop".into(),
        issue: Some(100 + id as u64),
        state,
        reason: None,
        worker: Some("local-w".into()),
        local: Some(true),
        seconds: None,
        attempt: None,
        step: None,
        checks: None,
        took: None,
        flags: Vec::new(),
        pull_request: None,
        changed_at: 1000 + id,
    }
}

fn fixture() -> overview::Overview {
    let mut cards = Vec::new();
    let mut proposed = card(320, queue::State::Proposed);
    proposed.goal = "Add <script>alert(1)</script> to cart &amp; totals".into();
    proposed.issue = Some(126);
    cards.push(proposed);
    cards.push(card(323, queue::State::Proposed));
    cards.push(card(314, queue::State::Queued));
    let mut running = card(311, queue::State::Running);
    running.priority = 1;
    running.seconds = Some(134);
    running.attempt = Some(2);
    running.step = Some("edit src/work.rs".into());
    cards.push(running);
    let mut needs = card(309, queue::State::NeedsYou);
    needs.reason = Some("Create a stub order or ignore unknown refunds?".into());
    cards.push(needs);
    let mut review = card(304, queue::State::Review);
    review.checks = Some(24);
    review.flags = vec!["deleted lines".into()];
    review.pull_request = Some("https://github.com/o/r/pull/404".into());
    review.took = Some(250);
    cards.push(review);
    for id in 400..425 {
        let mut merged = card(id, queue::State::Merged);
        if id == 424 {
            merged.took = Some(410);
        }
        cards.push(merged);
    }
    cards.push(card(500, queue::State::Rejected));
    cards.push(card(501, queue::State::Cancelled));
    overview::Overview {
        cards,
        workers: vec![
            overview::WorkerInfo {
                name: "local-w".into(),
                local: true,
                state: "working",
                task: Some(311),
            },
            overview::WorkerInfo {
                name: "host-w".into(),
                local: false,
                state: "idle",
                task: None,
            },
        ],
    }
}

#[test]
fn six_columns_in_docs_order_with_counts_and_folded_done() {
    let html = board::page(&fixture()).unwrap();
    let keys = ["proposed", "queued", "progress", "needs", "review", "done"];
    let mut last = 0;
    for key in keys {
        let at = html
            .find(&format!("data-column=\"{key}\""))
            .unwrap_or_else(|| panic!("missing {key} column"));
        assert!(at > last, "{key} is out of order");
        last = at;
    }
    assert!(html.contains("<span class=\"count\">2</span>"), "{html}");
    assert!(html.contains("<span class=\"count\">20</span>"), "{html}");
    assert!(
        html.contains("1 rejected · 1 cancelled folded away"),
        "{html}"
    );
    assert!(!html.contains("data-state=\"rejected\""));
    assert!(!html.contains("data-state=\"cancelled\""));
    assert!(!html.contains("Nothing needs you"));
    assert!(html.contains("Create a stub order or ignore unknown refunds?"));
    assert!(html.contains("data-worker=") && html.contains("working"));
    assert!(html.contains("worker-state--muted") && html.contains("idle"));
}

#[test]
fn cards_carry_id_and_state_and_escape_goals() {
    let html = board::page(&fixture()).unwrap();
    assert!(html.contains("data-id=\"320\" data-state=\"proposed\""));
    assert!(html.contains("data-id=\"311\" data-state=\"running\""));
    assert!(html.contains("data-id=\"304\" data-state=\"review\""));
    assert!(
        html.contains("Add &#60;script&#62;alert(1)&#60;/script&#62; to cart"),
        "{html}"
    );
    assert!(!html.contains("<script>alert(1)</script>"));
}

#[test]
fn a_running_card_shows_step_and_elapsed_time() {
    let html = board::page(&fixture()).unwrap();
    assert!(html.contains("edit src/work.rs"), "{html}");
    assert!(html.contains("data-seconds=\"134\">2m 14s"), "{html}");
    assert!(html.contains("Running · turn 2"), "{html}");
}

#[test]
fn a_review_card_shows_its_pull_request_and_proof() {
    let html = board::page(&fixture()).unwrap();
    assert!(html.contains("PR #404"), "{html}");
    let link = "href=\"https://github.com/o/r/pull/404\" target=\"_blank\" rel=\"noreferrer\"";
    assert!(html.contains(link), "{html}");
    assert!(html.contains("24 tests passed"), "{html}");
    assert!(html.contains("deleted lines"), "{html}");
}

#[test]
fn review_and_done_cards_show_how_long_the_run_took() {
    let html = board::page(&fixture()).unwrap();
    assert!(html.contains("took 4m 10s"), "review duration missing");
    assert!(html.contains("took 6m 50s"), "done duration missing");
    assert_eq!(
        html.matches("took ").count(),
        2,
        "unexpected duration count"
    );
}

#[test]
fn the_page_has_no_external_address_or_inline_script_or_style() {
    let html = board::page(&fixture()).unwrap();
    // A link to a pull request is fine. Nothing may be loaded from outside.
    let outside = html.matches("http://").count() + html.matches("https://").count();
    let links = html.matches("<a class=\"link-btn\" href=\"https://github.com/");
    assert_eq!(outside, links.count(), "{html}");
    assert!(html.contains("<script src=\"/assets/board.js\" defer></script>"));
    assert!(!html.contains("<script>") && !html.contains("<style"));
    assert!(!html.contains("style="), "{html}");
    assert!(html.contains("id=\"status\"") && html.contains(">Live<"));
}

#[test]
fn live_is_only_the_strip_and_the_columns() {
    let data = fixture();
    let all = board::page(&data).unwrap();
    let part = board::live(&data).unwrap();
    assert!(!part.contains("<html") && !part.contains("<header"));
    assert!(!part.contains("id=\"live\""));
    assert!(part.contains("class=\"worker-strip\""));
    for key in ["proposed", "queued", "progress", "needs", "review", "done"] {
        assert!(part.contains(&format!("data-column=\"{key}\"")));
    }
    assert!(all.contains(&part), "the live part does not match the page");
}
