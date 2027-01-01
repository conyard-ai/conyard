//! An open task panel loads itself again once after its assets change (docs/BOARD.md).

use conyard_engine::{overview, queue, story::Story};
use conyard_web::view::{board, build, panel};

const JS: &str = include_str!("../assets/panel.js");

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

fn story() -> Story {
    Story {
        id: 311,
        goal: "Fix tax".into(),
        done_when: "totals match".into(),
        paths: Vec::new(),
        not: Vec::new(),
        state: queue::State::Review,
        reason: None,
        priority: 0,
        project: "demo-shop".into(),
        issue: None,
        worker: None,
        local: None,
        pull_request: None,
        patch: None,
        attempts: Vec::new(),
        entries: Vec::new(),
        note: None,
        code_review: Default::default(),
    }
}

#[test]
fn page_and_live_update_carry_the_same_short_build_apart_from_the_board() {
    let hash = build::panel_build();
    assert_eq!(hash.len(), 16);
    assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()), "{hash}");
    assert_eq!(build::panel_build(), hash);
    assert_ne!(hash, build::build());

    let s = story();
    let page = panel::page(&s).unwrap();
    let live = panel::live(&s).unwrap();
    assert!(
        live.starts_with("<div class=\"panel-head\"><span id=\"build\""),
        "{live}"
    );
    assert!(page.contains(&live), "{page}");
    assert_eq!(page.matches("id=\"build\"").count(), 1);
    assert_eq!(live.matches("id=\"build\"").count(), 1);
    assert_eq!(build_tag(&page), hash);
    assert_eq!(build_tag(&live), hash);
    assert_eq!(build_tag(&page), build_tag(&live));

    let data = overview::Overview {
        cards: Vec::new(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    assert_ne!(build_tag(&board::page(&data).unwrap()), hash);
}

#[test]
fn panel_js_compares_the_build_before_it_changes_anything() {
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
        .find("host.replaceChildren(tpl.content);")
        .expect("replace");
    assert!(
        parse < check && check < reload && reload < change,
        "{apply}"
    );
    assert!(apply[check..].contains("return;"), "{apply}");
    // Declared twice, the whole script would not start.
    assert_eq!(apply.matches("const tpl").count(), 1, "{apply}");
    assert!(
        apply.contains("shouldReload(pageBuild, buildValue(tpl.content), document.activeElement)")
    );
    // Read once: an update that was shown while somebody typed must not count as this page.
    assert_eq!(JS.matches("buildValue(document)").count(), 1);
    assert!(JS.contains("\nconst pageBuild = buildValue(document);\n"));
}

#[test]
fn panel_js_reloads_once_for_a_new_build_outside_a_field() {
    let rules = JS
        .split_once("function shouldReload(")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    assert!(JS.contains("const BUILD_KEY = 'conyard-build-panel';"));
    assert!(
        rules.contains("!now || !incoming || now === incoming"),
        "{rules}"
    );
    assert!(rules.contains("['INPUT', 'TEXTAREA', 'SELECT']"), "{rules}");
    // Also asking for the storage can fail, so every use of it stands inside the `try`.
    let (before, inside) = rules.split_once("  try {").unwrap();
    assert!(!before.contains("sessionStorage"), "{rules}");
    assert!(
        inside.contains("if (sessionStorage.getItem(BUILD_KEY) === incoming) return false;")
            && inside.contains("sessionStorage.setItem(BUILD_KEY, incoming);")
            && inside.contains("catch (_) { return false; }"),
        "{rules}"
    );
    assert_eq!(JS.matches("sessionStorage").count(), 2);
}
