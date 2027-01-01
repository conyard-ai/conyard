//! Code in a card's goal: split into parts, shown as code, always escaped.

use conyard_engine::{overview, queue};
use conyard_web::view::{
    board,
    card::{self, Part},
};

fn text(s: &str) -> Part {
    Part {
        text: s.into(),
        code: false,
    }
}

fn code(s: &str) -> Part {
    Part {
        text: s.into(),
        code: true,
    }
}

fn card(goal: &str) -> overview::Card {
    overview::Card {
        id: 1,
        goal: goal.into(),
        done_when: "checks pass".into(),
        priority: 1,
        project: "demo-shop".into(),
        issue: None,
        state: queue::State::Queued,
        reason: None,
        not_before: None,
        worker: None,
        local: None,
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
        changed_at: 100,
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

/// The markup of one card, for checking its tags in isolation.
fn card_html(html: &str) -> &str {
    let start = html.find("data-id=\"1\" data-state=").unwrap();
    let rest = &html[start..];
    &rest[..rest.find("</article>").unwrap()]
}

#[test]
fn a_goal_without_code_is_one_text_part() {
    assert_eq!(
        card::split_goal("Fix cart tax rounding"),
        vec![text("Fix cart tax rounding")]
    );
}

#[test]
fn one_code_part_sits_between_its_text() {
    assert_eq!(
        card::split_goal("Fix `cart.rs` rounding"),
        vec![text("Fix "), code("cart.rs"), text(" rounding")]
    );
}

#[test]
fn two_code_parts_keep_their_order() {
    assert_eq!(
        card::split_goal("`a` and `b`"),
        vec![code("a"), text(" and "), code("b")]
    );
}

#[test]
fn a_lone_backtick_stays_text() {
    assert_eq!(
        card::split_goal("Fix the ` rounding"),
        vec![text("Fix the ` rounding")]
    );
    assert_eq!(card::split_goal("a `b\nc`"), vec![text("a `b\nc`")]);
}

#[test]
fn an_empty_pair_stays_text() {
    assert_eq!(
        card::split_goal("Fix `` rounding"),
        vec![text("Fix `` rounding")]
    );
}

#[test]
fn html_inside_backticks_is_code_and_escaped() {
    let goal = "Fix `<b>x</b>` now";
    let parts = card::split_goal(goal);
    assert_eq!(parts[1], code("<b>x</b>"));
    assert_eq!(card::plain_goal(&parts), "Fix <b>x</b> now");
    let data = overview::Overview {
        cards: vec![card(goal)],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let one = card_html(&html);
    assert!(
        one.contains("<code>&#60;b&#62;x&#60;/b&#62;</code>"),
        "{one}"
    );
    assert!(!one.contains("<b>x"), "{one}");
    assert!(one.contains("Fix &#60;b&#62;x&#60;/b&#62; now"), "{one}");
    assert!(!one.contains('`'), "{one}");
}

#[test]
fn the_title_and_preview_keep_the_words_without_backticks() {
    let data = overview::Overview {
        cards: vec![card("Fix `cart.rs` rounding")],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let one = card_html(&html);
    assert!(one.contains("P1, Fix cart.rs rounding, demo-shop"), "{one}");
    assert!(
        one.contains("data-field=\"Goal\">Fix cart.rs rounding<"),
        "{one}"
    );
    assert!(one.contains("<code>cart.rs</code>"), "{one}");
}

#[test]
fn code_colours_come_from_tokens() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let css = std::fs::read_to_string(dir.join("assets/parts.css")).unwrap();
    let tokens = std::fs::read_to_string(dir.join("assets/tokens.css")).unwrap();
    let rule = css
        .split('}')
        .find(|r| r.contains(".card code"))
        .expect("missing .card code");
    assert!(!rule.contains('#'), "{rule}");
    for name in rule.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
}
