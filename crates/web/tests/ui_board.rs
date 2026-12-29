//! Render tests for the live board page and its HTML (docs/UI.md).

use conyard_engine::{overview, queue};
use conyard_web::view::board;

fn card(id: i64, state: queue::State) -> overview::Card {
    overview::Card {
        id,
        goal: format!("Goal {id}"),
        done_when: format!("Goal {id} passes checks"),
        priority: 2,
        project: "demo-shop".into(),
        issue: Some(100 + id as u64),
        state,
        reason: None,
        worker: Some("local-w".into()),
        local: Some(true),
        seconds: None,
        waiting: Some(42),
        attempt: None,
        step: None,
        recent_steps: Vec::new(),
        checks: None,
        took: None,
        tokens_in: 0,
        tokens_out: 0,
        flags: Vec::new(),
        pull_request: None,
        changed_at: 1000 + id,
        review: None,
        reviewers: Vec::new(),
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
    running.recent_steps = vec![
        "read src/a.rs".into(),
        "edit src/work.rs".into(),
        "says <b>ready</b>".into(),
    ];
    running.tokens_in = 120;
    running.tokens_out = 34;
    cards.push(running);
    let mut needs = card(309, queue::State::NeedsYou);
    needs.reason = Some("Create a stub order or ignore unknown refunds?".into());
    cards.push(needs);
    let mut review = card(304, queue::State::Review);
    review.checks = Some(24);
    review.flags = vec!["deleted lines".into()];
    review.pull_request = Some("https://github.com/o/r/pull/404".into());
    review.took = Some(250);
    review.review = Some(queue::Review::Changes);
    review.reviewers = vec![queue::Reviewer {
        login: "<img src=x onerror=alert(1)>".into(),
        said: "changes".into(),
    }];
    cards.push(review);
    let mut approved = card(305, queue::State::Review);
    approved.review = Some(queue::Review::Approved);
    approved.reviewers = vec![queue::Reviewer {
        login: "alice".into(),
        said: "approved".into(),
    }];
    cards.push(approved);
    let mut commented = card(306, queue::State::Review);
    commented.review = Some(queue::Review::Commented);
    commented.reviewers = vec![queue::Reviewer {
        login: "carol".into(),
        said: "commented".into(),
    }];
    cards.push(commented);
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
                tasks: vec![311],
            },
            overview::WorkerInfo {
                name: "host-w".into(),
                local: false,
                state: "idle",
                tasks: Vec::new(),
            },
        ],
    }
}

#[test]
fn seven_columns_in_docs_order_with_counts_and_folded_done() {
    let html = board::page(&fixture()).unwrap();
    let keys = [
        "proposed", "queued", "progress", "needs", "review", "approved", "done",
    ];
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
fn every_goal_links_to_its_task_and_carries_a_hidden_preview() {
    let html = board::page(&fixture()).unwrap();
    assert!(
        html.contains("<a class=\"card-open\" href=\"/tasks/320\">"),
        "{html}"
    );
    assert!(
        html.contains("<a class=\"card-open\" href=\"/tasks/311\">"),
        "{html}"
    );
    assert!(html.contains("<div class=\"preview\" hidden>"), "{html}");
    assert!(
        html.contains("data-field=\"Done when\">Goal 311 passes checks"),
        "{html}"
    );
    assert!(
        html.contains("data-field=\"Time\">running 2m 14s"),
        "{html}"
    );
    assert!(html.contains("data-field=\"Attempt\">attempt 2"), "{html}");
    assert!(
        html.contains("data-field=\"Tokens\">120 tokens in · 34 tokens out"),
        "{html}"
    );
    assert!(html.contains("data-field=\"Step\">read src/a.rs"), "{html}");
    assert!(
        html.contains("data-field=\"Step\">says &#60;b&#62;ready&#60;/b&#62;"),
        "{html}"
    );
    assert!(!html.contains("says <b>ready</b>"));
    assert_eq!(html.matches("data-field=\"Step\"").count(), 3);
}

#[test]
fn live_is_only_the_strip_and_the_columns() {
    let data = fixture();
    let all = board::page(&data).unwrap();
    let part = board::live(&data).unwrap();
    assert!(!part.contains("<html") && !part.contains("<header"));
    assert!(!part.contains("id=\"live\""));
    assert!(part.contains("class=\"worker-strip\""));
    for key in [
        "proposed", "queued", "progress", "needs", "review", "approved", "done",
    ] {
        assert!(part.contains(&format!("data-column=\"{key}\"")));
    }
    assert!(all.contains(&part), "the live part does not match the page");
}

#[test]
fn the_worker_strip_shows_every_task_a_worker_does() {
    let html = board::page(&fixture()).unwrap();
    assert!(
        html.contains("<p class=\"worker-tile__now\">Task #311</p>"),
        "{html}"
    );
    assert!(
        html.contains("<p class=\"worker-tile__now\">No task</p>"),
        "{html}"
    );

    let mut many = fixture();
    many.workers[0].tasks = vec![8, 9];
    many.workers[1].tasks = vec![10];
    let html = board::page(&many).unwrap();
    assert!(
        html.contains("<p class=\"worker-tile__now\">Tasks #8, #9</p>"),
        "{html}"
    );
    assert!(
        html.contains("<p class=\"worker-tile__now\">Task #10</p>"),
        "{html}"
    );
    assert!(!html.contains("No task"), "{html}");
}

/// The markup of one column, up to the next column's opening tag.
fn column_html<'a>(html: &'a str, key: &str) -> &'a str {
    let start = html
        .find(&format!("data-column=\"{key}\""))
        .unwrap_or_else(|| panic!("missing column {key}"));
    let rest = &html[start..];
    let end = rest[1..]
        .find("data-column=\"")
        .map(|at| at + 1)
        .unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn an_approved_card_is_in_approved_and_changes_asked_stays_in_review() {
    let html = board::page(&fixture()).unwrap();
    let review = column_html(&html, "review");
    let approved = column_html(&html, "approved");
    assert!(
        review.contains("data-id=\"304\" data-state=\"review\""),
        "{review}"
    );
    assert!(!review.contains("data-id=\"305\""), "{review}");
    assert!(
        approved.contains("data-id=\"305\" data-state=\"review\""),
        "{approved}"
    );
    assert!(!approved.contains("data-id=\"304\""), "{approved}");
    assert!(review.contains("changes asked by"), "{review}");
    assert!(approved.contains("approved by alice"), "{approved}");
    assert!(review.contains("commented by carol"), "{review}");
    assert_eq!(
        review.matches("class=\"review-line\"").count(),
        2,
        "changes and comment lines"
    );
    assert_eq!(approved.matches("class=\"review-line\"").count(), 1);
}

#[test]
fn review_names_are_escaped_in_the_html() {
    let html = board::page(&fixture()).unwrap();
    assert!(
        html.contains("changes asked by &#60;img src=x onerror=alert(1)&#62;"),
        "{html}"
    );
    assert!(!html.contains("<img"), "untrusted markup in {html}");
}

#[test]
fn cards_show_a_state_dot_beside_their_number() {
    let html = board::page(&fixture()).unwrap();
    let top = |id| {
        let at = html.find(&format!("data-id=\"{id}\" data-state=")).unwrap();
        html[at..].split_once("</div>").unwrap().0
    };
    let live = "<i class=\"dot dot--live\" aria-hidden=\"true\"></i>";
    let still = "<i class=\"dot\" aria-hidden=\"true\"></i>";

    let running = top(311);
    assert!(running.contains(live), "{running}");
    assert!(
        running.contains("<span class=\"id\">#311</span>"),
        "{running}"
    );
    assert!(
        running.contains("<span class=\"visually-hidden\">Running</span>"),
        "{running}"
    );

    let waiting = top(314);
    assert!(
        waiting.contains(still) && !waiting.contains("dot--live"),
        "{waiting}"
    );
    assert!(
        waiting.contains("<span class=\"visually-hidden\">Queued</span>"),
        "{waiting}"
    );

    let finished = top(420);
    assert!(
        finished.contains(still) && !finished.contains("dot--live"),
        "{finished}"
    );
    assert!(
        finished.contains("<span class=\"visually-hidden\">Merged</span>"),
        "{finished}"
    );

    let one = overview::Overview {
        cards: vec![card(312, queue::State::Checking)],
        workers: Vec::new(),
    };
    let html = board::page(&one).unwrap();
    assert!(html.contains(live), "{html}");
    assert!(
        html.contains("<span class=\"visually-hidden\">Checking</span>"),
        "{html}"
    );
}

#[test]
fn card_edge_and_dot_colours_come_from_state_tokens() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let board = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let tokens = std::fs::read_to_string(dir.join("assets/tokens.css")).unwrap();
    assert!(!board.contains('#'), "board.css has a hard-coded colour");
    for name in board.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    let rule = |selector: &str| {
        board
            .split('}')
            .find(|r| r.contains(selector))
            .unwrap_or_else(|| panic!("missing {selector}"))
    };
    assert!(rule(".card {").contains("border-left: 3px"));
    for (state, token) in [
        ("queued", "--muted"),
        ("running", "--work"),
        ("checking", "--work"),
        ("needs_you", "--amber"),
        ("proposed", "--amber"),
        ("review", "--ok"),
        ("merged", "--ok"),
    ] {
        let edge = rule(&format!("[data-state=\"{state}\"]"));
        assert!(edge.contains(&format!("var({token})")), "{edge}");
        let dot = rule(&format!("[data-state=\"{state}\"] .card-top .dot"));
        assert!(dot.contains(&format!("var({token})")), "{dot}");
    }
}

#[test]
fn a_changed_card_flashes_in_the_colour_of_its_new_state() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let board = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let js = std::fs::read_to_string(dir.join("assets/board.js")).unwrap();
    let rule = |selector: &str| {
        board
            .split('}')
            .find(|r| r.contains(selector))
            .unwrap_or_else(|| panic!("missing {selector}"))
    };
    let highlight = js.split("function highlight").nth(1).unwrap();
    assert!(
        highlight.contains("card--changed") && highlight.contains("900"),
        "{highlight}"
    );
    let line = |needle: &str| {
        board
            .lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("missing {needle}"))
    };
    assert!(rule(".card--changed {").contains("animation-duration: .9s"));
    for (state, name, soft) in [
        ("review", "card-flash-ok", Some("--ok-soft")),
        ("merged", "card-flash-ok", Some("--ok-soft")),
        ("needs_you", "card-flash-amber", Some("--amber-soft")),
        ("running", "card-flash-work", Some("--work-soft")),
        ("checking", "card-flash-work", Some("--work-soft")),
        ("queued", "none", None),
    ] {
        let r = rule(&format!(".card--changed[data-state=\"{state}\"]"));
        assert!(r.contains(&format!("animation-name: {name}")), "{r}");
        if let Some(soft) = soft {
            let kf = line(&format!("@keyframes {name}"));
            assert!(
                kf.contains(&format!("var({soft})")) && kf.contains("var(--surface)"),
                "{kf}"
            );
        }
    }
    let reduced = board
        .split("@media (prefers-reduced-motion: reduce)")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    assert!(
        reduced.contains(".card--changed") && reduced.contains("animation: none"),
        "{reduced}"
    );
    for soft in ["--ok-soft", "--amber-soft", "--work-soft"] {
        assert!(reduced.contains(&format!("var({soft})")), "{reduced}");
    }
}
