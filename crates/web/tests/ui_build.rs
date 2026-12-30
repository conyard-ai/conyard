//! An open board loads itself again once after its assets change (docs/BOARD.md).

use conyard_engine::overview;
use conyard_web::view::{board, build};

const JS: &str = include_str!("../assets/board.js");

fn build_tag(html: &str) -> &str {
    const MARKER: &str = "<span id=\"build\" hidden data-build=\"";
    let at = html
        .find(MARKER)
        .unwrap_or_else(|| panic!("build tag missing from {html}"));
    let rest = &html[at + MARKER.len()..];
    let end = rest.find('"').expect("unclosed build value");
    assert!(rest[end..].starts_with("\"></span>"), "{rest}");
    &rest[..end]
}

#[test]
fn page_and_live_update_carry_the_same_short_build() {
    let hash = build::build();
    assert_eq!(hash.len(), 16);
    assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()), "{hash}");
    assert_eq!(build::build(), hash);

    let data = overview::Overview {
        cards: Vec::new(),
        workers: Vec::new(),
    };
    let page = board::page(&data).unwrap();
    let live = board::live(&data).unwrap();
    assert!(
        live.starts_with("<div class=\"view-head\"><span id=\"build\""),
        "{live}"
    );
    assert!(page.contains(&live), "{page}");
    assert_eq!(page.matches("id=\"build\"").count(), 1);
    assert_eq!(live.matches("id=\"build\"").count(), 1);
    assert_eq!(build_tag(&page), hash);
    assert_eq!(build_tag(&live), hash);
    assert_eq!(build_tag(&page), build_tag(&live));
}

#[test]
fn board_js_compares_the_build_before_it_changes_anything() {
    let apply = JS
        .split_once("function apply(html) {")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    let parse = apply.find("tpl.innerHTML = html;").expect("parse");
    let check = apply.find("shouldReload(").expect("build check");
    let reload = apply.find("location.reload();").expect("reload");
    let change = apply
        .find("live.replaceChildren(tpl.content);")
        .expect("replace");
    assert!(
        parse < check && check < reload && reload < change,
        "{apply}"
    );
    assert!(apply[check..].contains("return;"), "{apply}");
    assert!(apply.contains(
        "shouldReload(buildValue(document), incoming, document.activeElement, sessionStorage)"
    ));
}

#[test]
fn board_js_reloads_once_for_a_new_build_outside_a_field() {
    let rules = JS
        .split_once("function shouldReload(")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    assert!(JS.contains("const BUILD_KEY = 'conyard-build';"));
    assert!(
        rules.contains("!now || !incoming || now === incoming"),
        "{rules}"
    );
    assert!(rules.contains("['INPUT', 'TEXTAREA', 'SELECT']"), "{rules}");
    assert!(rules.contains("store.getItem(BUILD_KEY)"), "{rules}");
    assert!(rules.contains("seen === incoming"), "{rules}");
    assert!(
        rules.contains("store.setItem(BUILD_KEY, incoming)"),
        "{rules}"
    );
    assert_eq!(
        rules.matches("catch (_) { return false; }").count(),
        2,
        "{rules}"
    );
}
