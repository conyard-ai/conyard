//! Render tests for the login page (docs/UI.md): the card, the token field,
//! the error and its styles.

use askama::Template;
use conyard_web::view::parts::{self, Mark};
use std::{fs, path::Path};

const PARTS_CSS: &str = "assets/parts.css";
const TOKENS_CSS: &str = "assets/tokens.css";

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage<'a> {
    error: &'a str,
}

#[derive(Template)]
#[template(path = "parts/mark.html")]
struct MarkView<'a> {
    mark: Mark<'a>,
}

fn css(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

fn rule(css: &str, selector: &str) -> String {
    let at = css
        .find(selector)
        .unwrap_or_else(|| panic!("{PARTS_CSS} is missing {selector}"));
    let body = &css[at..];
    let body = body.split_once('{').unwrap().1;
    body.split_once('}').unwrap().0.to_string()
}

#[test]
fn login_card_shows_the_mark_the_name_and_one_short_sentence() {
    let html = LoginPage { error: "" }.render().unwrap();
    let mark = MarkView {
        mark: parts::mark(),
    }
    .render()
    .unwrap();
    assert!(
        html.contains(mark.as_str()),
        "the mark of parts/mark.html is missing: {html}"
    );
    assert!(
        html.contains("<h1 class=\"login-card__name\">Conyard</h1>"),
        "{html}"
    );
    let open = "login-card__line\">";
    let at = html.find(open).expect("the card has one sentence");
    let sentence = html[at + open.len()..].split_once("</p>").unwrap().0;
    assert!(
        !sentence.is_empty() && sentence.len() < 80,
        "sentence too long: {sentence}"
    );
    assert!(sentence.contains("token"), "{sentence}");
}

#[test]
fn token_field_and_hidden_username_work_for_password_managers() {
    let html = LoginPage { error: "" }.render().unwrap();
    assert!(
        html.contains("method=\"post\"") && html.contains("action=\"/login\""),
        "{html}"
    );
    assert!(
        html.contains("name=\"token\"") && html.contains("type=\"password\""),
        "{html}"
    );
    assert!(html.contains("autocomplete=\"current-password\""), "{html}");
    assert!(
        html.contains("name=\"username\"") && html.contains("value=\"conyard\""),
        "{html}"
    );
    assert!(html.contains("autocomplete=\"username\""), "{html}");
    assert!(html.contains("class=\"visually-hidden\""), "{html}");
    assert!(html.contains("login-card__submit"), "{html}");
    assert!(
        rule(&css(PARTS_CSS), ".login-card__submit").contains("width: 100%"),
        "button not full width"
    );
    assert!(
        html.contains("web-token") && html.contains("~/.conyard/web-token"),
        "{html}"
    );
}

#[test]
fn error_stands_above_the_field_and_is_linked_to_it() {
    let html = LoginPage {
        error: "Wrong token.",
    }
    .render()
    .unwrap();
    let error_at = html.find("id=\"token-error\"").expect("error has an id");
    let field_at = html.find("id=\"token\"").expect("field has an id");
    assert!(
        error_at < field_at,
        "the error must stand above the field: {html}"
    );
    assert!(
        html.contains("role=\"alert\"") && html.contains("Wrong token."),
        "{html}"
    );
    assert!(html.contains("aria-describedby=\"token-error\""), "{html}");
    assert!(html.contains("aria-invalid=\"true\""), "{html}");
    let clean = LoginPage { error: "" }.render().unwrap();
    assert!(!clean.contains("role=\"alert\""), "{clean}");
    assert!(
        !clean.contains("token-error") && !clean.contains("aria-describedby"),
        "{clean}"
    );
    assert!(!clean.contains("aria-invalid"), "{clean}");
}

#[test]
fn login_styles_use_only_tokens_and_fit_a_narrow_screen() {
    let parts_css = css(PARTS_CSS);
    let tokens = css(TOKENS_CSS);
    assert!(
        !parts_css.contains('#'),
        "{PARTS_CSS} has a hard-coded colour"
    );
    for name in parts_css.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    let hidden = rule(&parts_css, ".visually-hidden");
    assert!(
        hidden.contains("position: absolute") && hidden.contains("clip:"),
        "{hidden}"
    );
    assert!(
        parts_css.contains("@media"),
        "no narrow-screen rule in {PARTS_CSS}"
    );
}

/// parts.css is on every page, so a name from the board would change its cards.
#[test]
fn login_styles_do_not_touch_the_board() {
    let board = css("assets/board.css");
    let parts_css = css(PARTS_CSS);
    let login = parts_css.split("/* Login page").nth(1).unwrap();
    for name in login.split('.').skip(1) {
        let name: String = name
            .chars()
            .take_while(|c| c.is_alphanumeric() || "-_".contains(*c))
            .collect();
        // Numbers such as `1.4` are no class names.
        if !name.starts_with(|c: char| c.is_alphabetic()) || name == "css" {
            continue;
        }
        assert!(
            !board.contains(&format!(".{name} ")),
            "the board uses .{name} too"
        );
    }
}
