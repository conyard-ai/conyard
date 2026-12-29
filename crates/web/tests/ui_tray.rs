//! Render test for the issues tray part (docs/UI.md step 6).

use askama::Template;
use conyard_engine::sources;
use conyard_web::view::tray;
use std::{fs, path::Path};

const TRAY_CSS: &str = "assets/tray.css";
const TRAY_HTML: &str = "templates/parts/tray.html";
const TOKENS_CSS: &str = "assets/tokens.css";

fn css(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

#[derive(Template)]
#[template(path = "parts/tray.html")]
struct TrayView<'a> {
    tray: &'a tray::Tray,
}

fn found(key: &str, title: &str, url: &str, mine: bool) -> sources::Found {
    sources::Found {
        source: "github".into(),
        key: key.into(),
        title: title.into(),
        url: url.into(),
        labels: vec!["P1".into(), "bug".into()],
        priority: 1,
        author: if mine { "me".into() } else { "other".into() },
        mine,
        ready: Ok(conyard_engine::intake::Contract::parse(
            "goal='Fix it'\ndone_when='a test passes'\npaths=['a.rs']\nkind='code'",
        )
        .unwrap()),
    }
}

fn render(found: &[sources::Found], approved: &[&str], tasks: &[&str]) -> String {
    let approved: Vec<String> = approved.iter().map(|s| s.to_string()).collect();
    let tasks: Vec<String> = tasks.iter().map(|s| s.to_string()).collect();
    let view = tray::tray(found, &approved, &tasks);
    TrayView { tray: &view }.render().unwrap()
}

#[test]
fn an_addable_issue_draws_a_form_to_tasks_with_worker_choice() {
    let html = render(
        &[found(
            "7",
            "Fix the board",
            "https://github.com/o/r/issues/7",
            true,
        )],
        &["fast-hosted"],
        &[],
    );
    assert!(html.contains("method=\"post\""), "{html}");
    assert!(html.contains("action=\"/tasks\""), "{html}");
    assert!(
        html.contains("name=\"source\"") && html.contains("value=\"github\""),
        "{html}"
    );
    assert!(
        html.contains("name=\"key\"") && html.contains("value=\"7\""),
        "{html}"
    );
    assert!(html.contains("<label"), "{html}");
    assert!(html.contains("<select name=\"worker\">"), "{html}");
    assert!(
        html.contains(&format!(
            "<option value=\"{}\">{}</option>",
            tray::ANY_WORKER,
            tray::ANY_WORKER
        )),
        "{html}"
    );
    assert!(
        html.contains("<option value=\"fast-hosted\">fast-hosted</option>"),
        "{html}"
    );
    assert!(html.contains(">Add to queue</button>"), "{html}");
    assert!(
        html.contains("href=\"https://github.com/o/r/issues/7\""),
        "{html}"
    );
}

#[test]
fn an_issue_that_cannot_be_added_shows_its_reason_and_no_form_or_link() {
    let html = render(
        &[found(
            "8",
            "Opened by someone else",
            "http://github.com/o/r/issues/8",
            false,
        )],
        &[],
        &[],
    );
    assert!(html.contains("Opened by someone else."), "{html}");
    assert!(!html.contains("<form"), "{html}");
    assert!(!html.contains("<a "), "an untrusted link was drawn, {html}");
}

#[test]
fn a_title_with_angle_brackets_and_ampersand_is_escaped() {
    let html = render(
        &[found(
            "9",
            "Fix <b>board</b> & login flow",
            "https://github.com/o/r/issues/9",
            true,
        )],
        &[],
        &[],
    );
    assert!(
        html.contains("Fix &#60;b&#62;board&#60;/b&#62; &#38; login flow"),
        "{html}"
    );
    assert!(!html.contains("<b>board</b>"), "{html}");
}

#[test]
fn the_empty_list_shows_its_line_and_nothing_else() {
    let html = render(&[], &[], &[]);
    assert!(html.contains(tray::NO_OPEN_ISSUES), "{html}");
    assert!(html.contains("role=\"status\""), "{html}");
    assert!(!html.contains("<form") && !html.contains("<li"), "{html}");
}

#[test]
fn tray_styles_use_only_theme_tokens() {
    let tray = css(TRAY_CSS);
    let tokens = css(TOKENS_CSS);
    assert!(!tray.contains('#'), "{TRAY_CSS} has a hard-coded colour");
    for name in tray.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    // A focused control stays clearly visible through a token, not a fixed colour.
    let focus = tray
        .split('}')
        .find(|rule| rule.contains(":focus-visible"))
        .expect("no focus-visible rule");
    assert!(focus.contains("var(--amber-text)"), "{focus}");
}

#[test]
fn every_tray_class_in_the_template_has_a_rule() {
    let html = css(TRAY_HTML);
    let tray = css(TRAY_CSS);
    let mut seen: Vec<&str> = Vec::new();
    for part in html.split("class=\"").skip(1) {
        let class = part.split('"').next().unwrap();
        for name in class.split_whitespace() {
            if name.starts_with("tray-") && !seen.contains(&name) {
                seen.push(name);
            }
        }
    }
    assert!(seen.len() >= 5, "template has few tray classes: {seen:?}");
    for name in seen {
        assert!(
            tray.contains(&format!(".{name}")),
            "{name} has no rule in {TRAY_CSS}"
        );
    }
}
