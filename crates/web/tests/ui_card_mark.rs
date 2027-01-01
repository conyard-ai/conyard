//! Render tests for the mark on a task card (docs/HARNESS.md).

use conyard_engine::{overview, queue};
use conyard_web::view::{board, card, worker};

fn card(id: i64, name: Option<&str>) -> overview::Card {
    overview::Card {
        id,
        goal: format!("Goal {id}"),
        done_when: "checks pass".into(),
        priority: 1,
        project: "demo-shop".into(),
        issue: None,
        state: queue::State::Running,
        reason: None,
        not_before: None,
        worker: name.map(str::to_string),
        local: Some(true),
        seconds: None,
        waiting: None,
        attempt: None,
        step: None,
        recent_steps: Vec::new(),
        took: None,
        checks: None,
        tokens_in: 0,
        tokens_out: 0,
        flags: Vec::new(),
        pull_request: None,
        changed_at: 100 + id,
        review: None,
        reviewers: Vec::new(),
        labels: Vec::new(),
        waits: None,
        code_review: None,
        reading: None,
        read_by: None,
        ci: None,
    }
}

fn info(name: &str, own_agent: bool) -> overview::WorkerInfo {
    overview::WorkerInfo {
        name: name.into(),
        local: true,
        effort: "default".into(),
        own_agent,
        reviews_only: false,
        state: "working",
        tasks: Vec::new(),
    }
}

/// The markup of one card, for checking its tags in isolation.
fn card_html(html: &str, id: i64) -> &str {
    let start = html
        .find(&format!("data-id=\"{id}\" data-state="))
        .unwrap_or_else(|| panic!("missing card {id}"));
    let rest = &html[start..];
    &rest[..rest.find("</article>").unwrap()]
}

/// The symbol span of a worker tile, with the same title and hidden text.
fn mark_html(mark: worker::Mark) -> String {
    let text = mark.text.replace('\'', "&#39;");
    format!(
        "<span class=\"card-mark card-mark--{}\" title=\"{text}\"><span aria-hidden=\"true\">{}</span><span class=\"visually-hidden\">{text}</span></span>",
        mark.key, mark.symbol
    )
}

#[test]
fn from_card_leaves_the_mark_empty() {
    let view = card::from_card(&card(1, Some("own-w")));
    assert_eq!(view.worker.as_deref(), Some("own-w"));
    assert_eq!(view.mark, None);
}

#[test]
fn an_own_harness_card_marks_the_worker_and_names_the_harness() {
    let data = overview::Overview {
        cards: vec![card(1, Some("own-w"))],
        workers: vec![info("own-w", true), info("other-w", false)],
        broken: Vec::new(),
    };
    let own = mark_html(worker::mark(true, false));
    let badge = "<span class=\"tag own-harness\">own harness</span>";
    let name = "<span class=\"wname\">own-w</span>";
    for html in [board::page(&data).unwrap(), board::live(&data).unwrap()] {
        let one = card_html(&html, 1);
        assert!(one.contains(&own), "{one}");
        assert!(one.contains(badge), "{one}");
        assert!(one.find(&own).unwrap() < one.find(name).unwrap(), "{one}");
    }
}

#[test]
fn another_program_shows_its_symbol_without_the_own_badge() {
    let data = overview::Overview {
        cards: vec![card(2, Some("other-w"))],
        workers: vec![info("own-w", true), info("other-w", false)],
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let one = card_html(&html, 2);
    assert!(
        one.contains(&mark_html(worker::mark(false, false))),
        "{one}"
    );
    assert!(
        one.contains("<span class=\"wname\">other-w</span>"),
        "{one}"
    );
    assert!(!one.contains("own harness"), "{one}");
}

#[test]
fn a_reviews_only_card_shows_the_reviewer_mark_without_the_own_badge() {
    let mut reviewer = info("review-w", false);
    reviewer.reviews_only = true;
    let data = overview::Overview {
        cards: vec![card(5, Some("review-w"))],
        workers: vec![reviewer],
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let one = card_html(&html, 5);
    let mark = mark_html(worker::mark(false, true));
    assert!(one.contains(&mark), "{one}");
    assert!(
        mark.contains("◇") && mark.contains("only reviews"),
        "{mark}"
    );
    assert!(!one.contains("own harness"), "{one}");
}

#[test]
fn an_unknown_worker_keeps_its_name_but_has_no_mark() {
    let data = overview::Overview {
        cards: vec![card(3, Some("gone-w"))],
        workers: vec![info("own-w", true), info("other-w", false)],
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let one = card_html(&html, 3);
    assert!(one.contains("<span class=\"wname\">gone-w</span>"), "{one}");
    assert!(!one.contains("card-mark"), "{one}");
    assert!(!one.contains("own harness"), "{one}");
}

#[test]
fn a_card_without_a_worker_has_no_chip_or_mark() {
    let data = overview::Overview {
        cards: vec![card(4, None)],
        workers: vec![info("own-w", true)],
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let one = card_html(&html, 4);
    assert!(!one.contains("class=\"chip\""), "{one}");
    assert!(!one.contains("card-mark"), "{one}");
    assert!(!one.contains("own harness"), "{one}");
}

#[test]
fn card_mark_colours_come_from_tokens() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let css = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let tokens = std::fs::read_to_string(dir.join("assets/tokens.css")).unwrap();
    assert!(!css.contains('#'), "board.css has a hard-coded colour");
    for name in css.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    for (selector, token) in [
        (".card-mark--own", "var(--work)"),
        (".card-mark--other", "var(--muted)"),
        (".chip .own-harness", "var(--work-soft)"),
    ] {
        let rule = css
            .split('}')
            .find(|r| r.contains(selector))
            .unwrap_or_else(|| panic!("missing {selector}"));
        assert!(rule.contains(token), "{rule}");
    }
}
