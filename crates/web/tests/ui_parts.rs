//! Render tests for the five parts and their styles (docs/UI.md).

use askama::Template;
use conyard_engine::queue;
use conyard_web::view::parts::{self, Badge, Button, Mark};
use std::{fs, path::Path};

const PARTS_CSS: &str = "assets/parts.css";
const TOKENS_CSS: &str = "assets/tokens.css";

#[derive(Template)]
#[template(path = "parts/button.html")]
struct ButtonView<'a> {
    button: Button<'a>,
}

#[derive(Template)]
#[template(path = "parts/badge.html")]
struct BadgeView<'a> {
    badge: Badge<'a>,
}

#[derive(Template)]
#[template(path = "parts/mark.html")]
struct MarkView<'a> {
    mark: Mark<'a>,
}

#[derive(Template)]
#[template(path = "parts/empty.html")]
struct EmptyView<'a> {
    message: &'a str,
    button: Button<'a>,
}

#[derive(Template)]
#[template(path = "parts/error.html")]
struct ErrorView<'a> {
    message: &'a str,
    button: Button<'a>,
}

fn css(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

fn buttons(html: &str) -> Vec<&str> {
    html.split("<button")
        .skip(1)
        .map(|s| s.split_once("</button>").unwrap().0)
        .collect()
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
    Some(&tag[at..at + tag[at..].find('"')?])
}

fn assert_button(tag: &str, name: &str) {
    assert!(tag.starts_with(" type=\"button\" class=\"btn "), "{tag}");
    let text = tag.split_once('>').unwrap().1.trim();
    assert_eq!(attr(tag, "aria-label").unwrap_or(text), name, "{tag}");
}

#[test]
fn every_queue_state_renders_a_text_label() {
    let names = "proposed queued running checking review merged rejected needs_you cancelled";
    assert_eq!(parts::ALL_STATES.len(), names.split(' ').count());
    let states: [queue::State; 9] = parts::ALL_STATES;
    for state in states {
        let badge = parts::state_badge(state);
        let tone = badge.tone;
        let html = BadgeView { badge }.render().unwrap();
        let label = parts::state_label(state);
        assert!(names.contains(state.name()), "{state:?}");
        assert!(!label.is_empty());
        assert!(
            html.contains(&format!("<span class=\"badge__word\">{label}</span>")),
            "{html}"
        );
        assert!(
            html.contains(&format!("data-state=\"{}\"", state.name())),
            "{html}"
        );
        let dot = if tone == "work" {
            "<i class=\"dot dot--live\" aria-hidden=\"true\"></i>"
        } else {
            "<i class=\"dot\" aria-hidden=\"true\"></i>"
        };
        assert!(html.contains(dot), "{html}");
        assert_eq!(html.contains("dot--live"), tone == "work", "{html}");
        assert!(html.contains(&format!("badge--{tone}")), "{html}");
    }
}

#[test]
fn working_badges_breathe_and_stop_for_reduced_motion() {
    let css = css(PARTS_CSS);
    let work = css.split('}').find(|r| r.contains(".badge--work")).unwrap();
    assert!(
        work.contains("var(--work-soft)") && work.contains("var(--work)"),
        "{work}"
    );
    let live = css.split('}').find(|r| r.contains(".dot--live")).unwrap();
    assert!(
        live.contains("var(--breath)") && live.contains("infinite"),
        "{live}"
    );
    assert!(css.contains("@keyframes dot-breath"), "{PARTS_CSS}");
    assert!(css.contains("opacity: 1;"), "{PARTS_CSS}");
    assert!(css.contains("opacity: 0.35;"), "{PARTS_CSS}");
    let reduced = css
        .split('}')
        .find(|r| r.contains("prefers-reduced-motion: reduce"))
        .unwrap();
    assert!(
        reduced.contains(".dot--live") && reduced.contains("animation: none"),
        "{reduced}"
    );
}

#[test]
fn every_button_has_an_accessible_name_and_visible_focus_style() {
    for b in [
        parts::button("Approve → Queued", parts::ButtonKind::Primary),
        parts::button("Move up priority", parts::ButtonKind::Secondary),
        parts::button("Cancel task", parts::ButtonKind::Danger),
        parts::icon_button("×", "Close task panel"),
    ] {
        let html = ButtonView { button: b.clone() }.render().unwrap();
        let tags = buttons(&html);
        assert_eq!(tags.len(), 1, "{html}");
        assert_button(tags[0], b.name);
        if b.label != b.name {
            assert!(attr(tags[0], "aria-label").is_some(), "{html}");
        }
    }
    let css = css(PARTS_CSS);
    let focus = css
        .split('}')
        .find(|r| r.contains(".btn:focus-visible"))
        .unwrap();
    assert!(
        focus.contains("outline:") && !focus.contains("none") && !focus.contains("outline: 0"),
        "{focus}"
    );
    for kind in [
        parts::ButtonKind::Primary,
        parts::ButtonKind::Secondary,
        parts::ButtonKind::Danger,
        parts::ButtonKind::Icon,
    ] {
        assert!(css.contains(&format!(".{}", kind.class())));
    }
}

#[test]
fn mark_has_an_accessible_name() {
    let html = MarkView {
        mark: parts::mark(),
    }
    .render()
    .unwrap();
    assert!(html.contains("role=\"img\""), "{html}");
    assert!(
        html.contains(&format!("aria-label=\"{}\"", parts::MARK_TITLE)),
        "{html}"
    );
    assert!(
        html.contains(&format!("<title>{}</title>", parts::MARK_TITLE)),
        "{html}"
    );
}

#[test]
fn empty_part_shows_a_message_and_a_recovery_action() {
    let empty = parts::empty(parts::EMPTY_COLUMN, parts::REFRESH);
    let html = EmptyView {
        message: empty.message,
        button: empty.button,
    }
    .render()
    .unwrap();
    assert!(html.contains("role=\"status\""), "{html}");
    assert!(html.contains(parts::EMPTY_COLUMN), "{html}");
    let tags = buttons(&html);
    assert_eq!(tags.len(), 1, "{html}");
    assert_button(tags[0], parts::REFRESH);
}

#[test]
fn error_part_shows_a_message_and_a_recovery_action() {
    let err = parts::error(parts::ERROR_MESSAGE, parts::TRY_AGAIN);
    let html = ErrorView {
        message: err.message,
        button: err.button,
    }
    .render()
    .unwrap();
    assert!(html.contains("role=\"alert\""), "{html}");
    assert!(html.contains(parts::ERROR_MESSAGE), "{html}");
    let tags = buttons(&html);
    assert_eq!(tags.len(), 1, "{html}");
    assert_button(tags[0], parts::TRY_AGAIN);
}

#[test]
fn part_styles_use_only_theme_tokens() {
    let parts = css(PARTS_CSS);
    let tokens = css(TOKENS_CSS);
    assert!(!parts.contains('#'), "{PARTS_CSS} has a hard-coded colour");
    for name in parts.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
}
