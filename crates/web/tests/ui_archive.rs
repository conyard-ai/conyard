//! Render tests for the archive part (docs/UI.md).

use askama::Template;
use conyard_engine::{overview, queue};
use conyard_web::view::archive;
use std::{fs, path::Path};

#[derive(Template)]
#[template(path = "parts/archive.html")]
struct ArchiveView<'a> {
    archive: &'a archive::Archive,
}

fn view(model: &archive::Archive) -> String {
    ArchiveView { archive: model }.render().unwrap()
}

fn card(id: i64, state: queue::State, changed_at: i64) -> overview::Card {
    overview::Card {
        id,
        state,
        changed_at,
        ..Default::default()
    }
}

fn fixture() -> overview::Overview {
    let mut old = card(10, queue::State::Merged, 1_772_326_800);
    old.goal = "Fix <script>alert(1)</script> & cart".into();
    old.worker = Some("local-w".into());
    old.took = Some(250);
    old.labels = vec!["area: <b>web</b>".into(), "P0".into()];
    old.pull_request = Some("https://github.com/o/r/pull/410".into());
    let mut rejected = card(11, queue::State::Rejected, 1_772_330_400);
    rejected.goal = "Bad patch".into();
    let mut cancelled = card(12, queue::State::Cancelled, 1_772_411_400);
    cancelled.goal = "Stopped work".into();
    let mut later = card(13, queue::State::Merged, 1_772_413_200);
    later.goal = "A & B".into();
    later.pull_request = Some("javascript:alert(1)".into());
    overview::Overview {
        cards: vec![
            old,
            rejected,
            cancelled,
            later,
            card(99, queue::State::Review, 1_772_415_000),
        ],
        workers: Vec::new(),
        broken: Vec::new(),
    }
}

#[test]
fn finished_tasks_are_grouped_by_day_newest_first() {
    let model = archive::archive(&fixture());
    assert_eq!(model.days.len(), 2);
    assert_eq!(
        (model.days[0].unix, model.days[0].label.as_str()),
        (1_772_409_600, "2026-03-02")
    );
    assert_eq!(
        (model.days[1].unix, model.days[1].label.as_str()),
        (1_772_323_200, "2026-03-01")
    );
    let ids: Vec<_> = model
        .days
        .iter()
        .flat_map(|d| d.rows.iter().map(|r| r.id))
        .collect();
    assert_eq!(ids, [13, 12, 11, 10]);
}

#[test]
fn each_row_draws_its_fields_and_state_with_colour() {
    let html = view(&archive::archive(&fixture()));
    assert!(
        html.contains("<time data-unix=\"1772409600\">2026-03-02</time>"),
        "{html}"
    );
    assert!(
        html.contains("<time data-unix=\"1772323200\">2026-03-01</time>"),
        "{html}"
    );
    assert!(html.contains("href=\"/tasks/10\""), "{html}");
    assert!(
        html.contains("local-w") && html.contains("4m 10s"),
        "{html}"
    );
    assert!(html.contains("PR #410"), "{html}");
    assert!(
        html.contains("href=\"https://github.com/o/r/pull/410\""),
        "{html}"
    );
    for (id, state, label, tone) in [
        (10, "merged", "Merged", "ok"),
        (11, "rejected", "Rejected", "bad"),
        (12, "cancelled", "Cancelled", "muted"),
    ] {
        assert!(
            html.contains(&format!("data-id=\"{id}\" data-state=\"{state}\"")),
            "{html}"
        );
        assert!(html.contains(&format!("badge--{tone}")), "{html}");
        assert!(
            html.contains(&format!("badge__word\">{label}</span>")),
            "{html}"
        );
    }
    assert!(!html.contains("data-id=\"99\""), "{html}");
}

#[test]
fn untrusted_text_is_escaped_and_unsafe_links_drop() {
    let html = view(&archive::archive(&fixture()));
    assert!(
        html.contains("&#60;script&#62;alert(1)&#60;/script&#62; &#38; cart"),
        "{html}"
    );
    assert!(html.contains("&#60;b&#62;web&#60;/b&#62;"), "{html}");
    assert!(html.contains("A &#38; B"), "{html}");
    assert!(
        !html.contains("<script>") && !html.contains("<b>web</b>"),
        "{html}"
    );
    assert!(!html.contains("javascript:"), "{html}");
}

#[test]
fn an_empty_list_says_nothing_is_finished_yet() {
    let only_open = overview::Overview {
        cards: vec![card(99, queue::State::Review, 100)],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = view(&archive::archive(&only_open));
    assert!(html.contains(archive::EMPTY), "{html}");
    assert!(html.contains("role=\"status\""), "{html}");
    assert!(!html.contains("<table") && !html.contains("<tr"), "{html}");
}

#[test]
fn archive_styles_use_only_theme_tokens() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let css = fs::read_to_string(dir.join("assets/archive.css")).unwrap();
    let tokens = fs::read_to_string(dir.join("assets/tokens.css")).unwrap();
    assert!(!css.contains('#'), "hard-coded colour");
    for name in css.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    let html = fs::read_to_string(dir.join("templates/parts/archive.html")).unwrap();
    let classes = html
        .split("class=\"")
        .skip(1)
        .flat_map(|s| s.split_once('"').unwrap().0.split_whitespace())
        .filter(|c| c.starts_with("archive"));
    for class in classes {
        assert!(css.contains(&format!(".{class}")), "no rule for {class}");
    }
}

#[test]
fn each_labelled_cell_names_its_column() {
    let html = view(&archive::archive(&fixture()));
    let head = html
        .split_once("<thead>")
        .unwrap()
        .1
        .split_once("</thead>")
        .unwrap()
        .0;
    let titles: Vec<&str> = head
        .split("<th scope=\"col\">")
        .skip(1)
        .map(|s| s.split_once("</th>").unwrap().0)
        .collect();
    assert_eq!(
        titles,
        ["#", "Goal", "Area", "Worker", "Took", "State", "PR"]
    );
    let mut rows = 0;
    for part in html.split("<tr class=\"archive-row\"").skip(1) {
        let row = part.split_once("</tr>").unwrap().0;
        rows += 1;
        let cells: Vec<&str> = row
            .split("<td")
            .skip(1)
            .map(|s| s.split_once('>').unwrap().0)
            .collect();
        assert_eq!(cells.len(), titles.len());
        for (cell, title) in cells.iter().zip(&titles) {
            if *title == "#" || *title == "Goal" {
                assert!(!cell.contains("data-label"), "{cell}");
            } else {
                assert!(cell.contains(&format!("data-label=\"{title}\"")), "{cell}");
            }
        }
    }
    assert_eq!(rows, 4);
}

/// What stands between the braces of the narrow-screen rule, and nothing after it.
fn narrow(styles: &str) -> &str {
    let rest = styles.split_once("@media (max-width: 640px) {").unwrap().1;
    let mut depth = 1;
    let end = rest.find(|c| {
        depth += i32::from(c == '{') - i32::from(c == '}');
        depth == 0
    });
    &rest[..end.unwrap()]
}

#[test]
fn archive_stacks_rows_on_narrow_screens() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let css = fs::read_to_string(dir.join("assets/archive.css")).unwrap();
    assert_eq!(css.matches("@media (max-width: 640px)").count(), 1);
    let block = narrow(&css);
    for need in [
        "position: absolute",
        "1px",
        "display: block",
        "content: attr(data-label)",
        "var(--muted)",
        "overflow-wrap: anywhere",
    ] {
        assert!(
            block.contains(need),
            "{need} missing from narrow-screen block"
        );
    }
    let page = fs::read_to_string(dir.join("assets/archive-page.css")).unwrap();
    assert_eq!(page.matches("@media (max-width: 640px)").count(), 1);
    let search = narrow(&page);
    for need in [
        ".archive-search",
        "width: 100%",
        "flex-wrap: wrap",
        "min-width: 0",
    ] {
        assert!(
            search.contains(need),
            "{need} missing from narrow-screen block"
        );
    }
}
