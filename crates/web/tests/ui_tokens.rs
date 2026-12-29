//! Brand tokens and light/dark theme contrast (docs/UI.md).

use conyard_web::view::theme;

use std::{collections::BTreeMap, fs, path::Path};

const TOKENS: &str = "assets/tokens.css";

fn without_comments(css: &str) -> String {
    let mut out = String::new();
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start + 2..].find("*/") else {
            panic!("unclosed CSS comment");
        };
        rest = &rest[start + 2 + end + 2..];
    }
    out.push_str(rest);
    out
}

fn declarations(css: &str, selector: &str) -> BTreeMap<String, String> {
    let mut search = 0;
    let start = loop {
        let Some(at) = css[search..].find(selector) else {
            panic!("{TOKENS} is missing {selector}");
        };
        let at = search + at;
        if css[at + selector.len()..].trim_start().starts_with('{') {
            break at;
        }
        search = at + selector.len();
    };
    let body = &css[start + selector.len()..];
    let body = body.trim_start().strip_prefix('{').unwrap();
    let end = body
        .find('}')
        .unwrap_or_else(|| panic!("{selector} is unclosed"));
    let mut tokens = BTreeMap::new();
    for decl in body[..end].split(';') {
        let decl = decl.trim();
        if decl.is_empty() {
            continue;
        }
        let Some((name, value)) = decl.split_once(':') else {
            panic!("bad declaration in {selector}: {decl}");
        };
        tokens.insert(name.trim().to_string(), value.trim().to_string());
    }
    tokens
}

#[test]
fn tokens_and_contrast_in_both_themes() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(TOKENS);
    let css = fs::read_to_string(&path).unwrap();
    let plain = without_comments(&css);
    let themes = [
        (":root", declarations(&plain, ":root")),
        (
            "[data-theme=\"dark\"]",
            declarations(&plain, "[data-theme=\"dark\"]"),
        ),
    ];

    for (name, tokens) in &themes {
        for required in theme::REQUIRED {
            assert!(
                tokens.contains_key(*required),
                "{name} is missing {required}"
            );
        }
        let keys: Vec<_> = tokens.keys().collect();
        let expected: Vec<_> = themes[0].1.keys().collect();
        assert_eq!(keys, expected, "{name} declares a different set of tokens");
        for (token, hex) in theme::BRAND {
            assert_eq!(
                tokens.get(token).map(String::as_str),
                Some(hex),
                "{name} has the wrong {token}"
            );
            assert!(css.contains(hex), "{TOKENS} is missing {hex}");
        }
        for (fg, bg) in theme::TEXT_PAIRS {
            let fg_value = tokens
                .get(*fg)
                .unwrap_or_else(|| panic!("{name} is missing {fg}"));
            let bg_value = tokens
                .get(*bg)
                .unwrap_or_else(|| panic!("{name} is missing {bg}"));
            let ratio = theme::contrast(fg_value, bg_value)
                .unwrap_or_else(|e| panic!("{name} {fg} on {bg}: {e}"));
            assert!(
                ratio >= theme::MIN_CONTRAST,
                "{name}: {fg} ({fg_value}) on {bg} ({bg_value}) is {ratio:.2}:1, need at least {:.1}:1",
                theme::MIN_CONTRAST
            );
        }
    }
}

#[test]
fn work_contrast_and_breath_in_both_themes() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(TOKENS);
    let css = fs::read_to_string(&path).unwrap();
    let plain = without_comments(&css);
    let themes = [
        (":root", declarations(&plain, ":root")),
        (
            "[data-theme=\"dark\"]",
            declarations(&plain, "[data-theme=\"dark\"]"),
        ),
    ];
    let pairs = [
        ("--work", "--work-soft"),
        ("--work", "--bg"),
        ("--work", "--surface"),
        ("--work", "--surface-2"),
        ("--work", "--surface-3"),
    ];

    for (name, tokens) in &themes {
        assert_eq!(
            tokens.get("--breath").map(String::as_str),
            Some("2.4s"),
            "{name} has the wrong --breath"
        );
        for (fg, bg) in pairs {
            let fg_value = tokens
                .get(fg)
                .unwrap_or_else(|| panic!("{name} is missing {fg}"));
            let bg_value = tokens
                .get(bg)
                .unwrap_or_else(|| panic!("{name} is missing {bg}"));
            let ratio = theme::contrast(fg_value, bg_value)
                .unwrap_or_else(|e| panic!("{name} {fg} on {bg}: {e}"));
            assert!(
                ratio >= theme::MIN_CONTRAST,
                "{name}: {fg} ({fg_value}) on {bg} ({bg_value}) is {ratio:.2}:1, need at least {:.1}:1",
                theme::MIN_CONTRAST
            );
        }
    }
}
