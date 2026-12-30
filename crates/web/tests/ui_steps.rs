//! Render test for event and step rows, one ordered list item per row (docs/UI.md).

use askama::Template;
use conyard_web::view::steps::{self, Step};
use std::{fs, path::Path};

const STEPS_CSS: &str = "assets/steps.css";
const TOKENS_CSS: &str = "assets/tokens.css";

#[derive(Template)]
#[template(path = "parts/step.html")]
struct StepView<'a> {
    step: &'a Step,
}

#[derive(Template)]
#[template(
    source = "<ol class=\"steps\">{% for step in rows %}{% include \"parts/step.html\" %}{% endfor %}</ol>",
    ext = "html"
)]
struct StepsView {
    rows: Vec<Step>,
}

/// One fixture per known event kind, in the order of `steps::KNOWN_KINDS`.
const FIXTURES: [(&str, &str); 17] = [
    ("added", "issue #124"),
    ("proposed", "suggested from an open issue"),
    ("queued", "waiting for a slot"),
    ("running", "claimed by a local worker, attempt 1"),
    ("checking", "baseline checks on clean copy"),
    ("review", "checks passed, patch saved"),
    ("merged", "pull request #404 merged"),
    ("rejected", "diff guard: protected file changed"),
    ("needs_you", "Approve adding a dependency?"),
    ("cancelled", "stopped by you"),
    ("publishing", "branch conyard/311"),
    ("pull_request", "pull request #404 opened"),
    ("reviewed", "changes asked by bob"),
    ("updated", "github"),
    ("postponed", "no worker answers"),
    ("limited", "the token budget of 500 is reached"),
    ("not_asked", "gh issue view 7 failed: no network"),
];

const UNKNOWN_KIND: &str = "future_event";
const UNKNOWN_DATA: &str = "<b>raw</b> \u{1b}[31mtext\u{1b}[0m & \"quotes\"";

fn css(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

fn items(html: &str) -> Vec<&str> {
    html.match_indices("<li ")
        .map(|(at, _)| {
            let end = html[at..].find("</li>").unwrap();
            &html[at..at + end]
        })
        .collect()
}

fn rule<'a>(css: &'a str, selector: &str) -> &'a str {
    let at = css
        .find(&format!("{selector} {{"))
        .unwrap_or_else(|| panic!("{selector} is missing from steps.css"));
    let body = &css[at..];
    &body[..body.find('}').unwrap()]
}

fn fixture_events() -> Vec<(i64, String, String)> {
    let mut events: Vec<(i64, String, String)> = FIXTURES
        .iter()
        .enumerate()
        .map(|(i, (kind, data))| (100 + i as i64 * 7, (*kind).into(), (*data).into()))
        .collect();
    events.push((
        100 + FIXTURES.len() as i64 * 7,
        UNKNOWN_KIND.into(),
        UNKNOWN_DATA.into(),
    ));
    events
}

#[test]
fn every_known_event_kind_and_an_unknown_kind_renders_one_ordered_row() {
    let kinds: Vec<&str> = FIXTURES.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, steps::KNOWN_KINDS);
    assert!(!kinds.contains(&UNKNOWN_KIND));

    let events = fixture_events();
    let rows = steps::from_events(&events);
    assert_eq!(rows.len(), events.len());
    let html = StepsView { rows }.render().unwrap();
    assert_eq!(html.matches("<ol class=\"steps\">").count(), 1);
    assert!(html.ends_with("</ol>"), "{html}");

    let lis = items(&html);
    assert_eq!(lis.len(), events.len(), "{html}");

    for (i, (kind, data)) in FIXTURES.iter().enumerate() {
        let li = lis[i];
        assert!(
            li.starts_with(&format!("<li class=\"step\" data-kind=\"{kind}\"")),
            "{li}"
        );
        assert!(li.contains(&format!(">{}s</span>", i * 7)), "{li}");
        assert!(
            li.contains(&format!(
                "<span class=\"step__k\">{}</span>",
                steps::kind_label(kind)
            )),
            "{li}"
        );
        let text = li
            .split_once("<span class=\"step__x\">")
            .unwrap()
            .1
            .strip_suffix("</span>")
            .unwrap();
        assert!(text.starts_with(data), "{li}");
        assert!(
            !text.contains('<') && !text.contains('>'),
            "untrusted markup in {li}"
        );
    }

    let unknown = lis[FIXTURES.len()];
    assert!(
        unknown.contains(&format!("data-kind=\"{UNKNOWN_KIND}\"")),
        "{unknown}"
    );
    assert!(
        unknown.contains("<span class=\"step__k\">future_event</span>"),
        "{unknown}"
    );
    assert!(unknown.contains("&#60;b&#62;raw&#60;/b&#62;"), "{unknown}");
    assert!(
        unknown.contains("&#38;") && unknown.contains("&#34;"),
        "{unknown}"
    );
    assert!(!html.contains("<b>raw</b>"), "{html}");
    assert!(!html.contains('\u{1b}'), "{html}");
}

#[test]
fn an_updated_event_renders_its_row_with_text() {
    let html = StepsView {
        rows: steps::from_events(&[(100, "updated".into(), "github".into())]),
    }
    .render()
    .unwrap();
    let lis = items(&html);
    assert_eq!(lis.len(), 1, "{html}");
    let li = lis[0];
    assert!(li.contains("data-kind=\"updated\""), "{li}");
    assert!(
        li.contains("<span class=\"step__k\">Updated</span>"),
        "{li}"
    );
    assert!(li.contains("<span class=\"step__x\">github</span>"), "{li}");
}

#[test]
fn one_step_part_keeps_its_text_in_order() {
    let row = &steps::from_events(&fixture_events())[3];
    let html = StepView { step: row }.render().unwrap();
    assert_eq!(items(&html).len(), 1, "{html}");
    assert!(html.contains("data-kind=\"running\""), "{html}");
    assert!(
        html.contains("claimed by a local worker, attempt 1"),
        "{html}"
    );
}

#[test]
fn long_log_lines_wrap_without_horizontal_overflow() {
    let long = format!("cargo test --lib {}", "x".repeat(600));
    let html = StepsView {
        rows: steps::from_events(&[(10, "running".into(), long.clone())]),
    }
    .render()
    .unwrap();
    assert_eq!(items(&html).len(), 1, "{html}");
    assert!(html.contains(&long), "long log line was truncated");

    let line = format!("{}s read {}", "9".repeat(400), "y".repeat(400));
    let html = StepsView {
        rows: steps::from_lines(std::slice::from_ref(&line)),
    }
    .render()
    .unwrap();
    assert_eq!(items(&html).len(), 1, "{html}");
    assert!(html.contains(&line), "long step line was truncated");

    let styles = css(STEPS_CSS);
    let tokens = css(TOKENS_CSS);
    assert!(!styles.contains('#'), "{STEPS_CSS} has a hard-coded colour");
    for part in styles.split("var(--").skip(1) {
        let token = part.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    assert!(
        !styles.contains("white-space: nowrap"),
        "{STEPS_CSS} prevents wrapping"
    );
    assert!(
        !styles.contains("overflow-x:"),
        "{STEPS_CSS} scrolls sideways"
    );
    assert!(rule(&styles, ".step").contains("min-width: 0"));
    assert!(rule(&styles, ".step").contains("max-width: 100%"));
    assert!(rule(&styles, ".step").contains("flex-wrap: wrap"));
    assert!(rule(&styles, ".step__x").contains("min-width: 0"));
    assert!(rule(&styles, ".step__x").contains("overflow-wrap: anywhere"));
    assert!(rule(&styles, ".step__x").contains("white-space: pre-wrap"));
}

#[test]
fn empty_and_odd_rows_render_without_panic() {
    let html = StepsView { rows: vec![] }.render().unwrap();
    assert_eq!(html, "<ol class=\"steps\"></ol>");

    let events = vec![
        (i64::MIN, "".into(), "".into()),
        (i64::MAX, "a\0b".into(), "🦀\r\nline".into()),
    ];
    let html = StepsView {
        rows: steps::from_events(&events),
    }
    .render()
    .unwrap();
    assert_eq!(items(&html).len(), 2, "{html}");
    assert!(!html.contains('\0') && !html.contains('\r'), "{html}");
    assert!(html.contains("🦀"), "{html}");
}
