//! Render test for the usage table (docs/UI.md, #59).

use askama::Template;
use conyard_engine::meter::Used;
use conyard_engine::usage::Total;
use conyard_web::view::usage;
use std::{fs, path::Path};

const USAGE_CSS: &str = "assets/usage.css";
const TOKENS_CSS: &str = "assets/tokens.css";
const TEMPLATE: &str = "templates/parts/usage.html";

fn css(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

#[derive(Template)]
#[template(path = "parts/usage.html")]
struct UsageView<'a> {
    usage: usage::Usage<'a>,
}

fn render<'a>(view: usage::Usage<'a>) -> String {
    UsageView { usage: view }.render().unwrap()
}

fn used(worker: &str, usage: Total, cost: Option<f64>) -> Used {
    Used {
        worker: worker.into(),
        attempts: 1,
        usage,
        cost,
        unknown_runs: 0,
    }
}

fn empty_view() -> usage::Usage<'static> {
    usage::usage(&[], &[], &[])
}

#[test]
fn table_lists_two_workers_with_their_numbers() {
    let hour = vec![
        used(
            "alpha",
            Total {
                requests: 3,
                refused: 1,
                tokens_in: Some(120),
                tokens_out: Some(40),
            },
            Some(1.5),
        ),
        used(
            "beta",
            Total {
                requests: 2,
                refused: 0,
                tokens_in: Some(80),
                tokens_out: Some(20),
            },
            Some(0.75),
        ),
    ];
    let html = render(usage::usage(&hour, &[], &[]));

    assert!(html.contains("<caption>last hour</caption>"));
    assert!(html.contains("<th scope=\"row\">alpha</th>"));
    assert!(html.contains("<th scope=\"row\">beta</th>"));
    assert!(html.contains(">3<"));
    assert!(html.contains(">1 refused<"));
    assert!(html.contains(">120<"));
    assert!(html.contains(">40<"));
    assert!(html.contains("$1.50"));
    assert!(html.contains("$0.75"));
    assert!(html.contains("usage-refused"));
    for label in usage::SPANS {
        assert!(html.contains(&format!("<caption>{label}</caption>")));
    }
}

#[test]
fn unknown_numbers_read_the_word_not_zero() {
    let hour = vec![used(
        "alpha",
        Total {
            requests: 0,
            refused: 0,
            tokens_in: None,
            tokens_out: None,
        },
        None,
    )];
    let html = render(usage::usage(&hour, &[], &[]));

    assert!(html.contains(">unknown<"));
    // Unknown tokens and cost never read as zero; only the known zero counts do.
    assert!(html.contains("unknown"));
    assert!(!html.contains("$0.00"));
}

#[test]
fn a_worker_name_is_escaped() {
    let hour = vec![used(
        "<script>alert(1)</script>",
        Total {
            requests: 1,
            refused: 0,
            tokens_in: Some(1),
            tokens_out: Some(1),
        },
        Some(0.1),
    )];
    let html = render(usage::usage(&hour, &[], &[]));

    assert!(
        html.contains("&#60;script&#62;alert(1)&#60;/script&#62;"),
        "{html}"
    );
    assert!(!html.contains("<script>"), "untrusted markup in {html}");
}

#[test]
fn an_empty_list_says_nothing_was_used_yet() {
    let html = render(empty_view());

    assert!(html.contains(usage::NO_USAGE));
    assert!(html.contains("role=\"status\""));
    assert!(!html.contains("<th scope=\"row\">"));
}

#[test]
fn usage_styles_use_only_theme_tokens() {
    let styles = css(USAGE_CSS);
    let tokens = css(TOKENS_CSS);
    assert!(!styles.contains('#'), "{USAGE_CSS} has a hard-coded colour");
    for part in styles.split("var(--").skip(1) {
        let token = part.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    // Numbers sit right in mono, in columns that line up between the tables.
    let cells = styles
        .split('}')
        .find(|rule| rule.contains(".usage-table td"))
        .expect("no .usage-table td rule");
    assert!(cells.contains("text-align: right"), "{cells}");
    assert!(cells.contains("var(--mono)"), "{cells}");
    let table = styles
        .split('}')
        .find(|rule| rule.contains(".usage-table"))
        .expect("no .usage-table rule");
    assert!(table.contains("table-layout: fixed"), "{table}");
    // A refused count reads in --bad, never a fixed colour.
    let refused = styles
        .split('}')
        .find(|rule| rule.contains(".usage-refused"))
        .expect("no .usage-refused rule");
    assert!(refused.contains("var(--bad)"), "{refused}");
}

#[test]
fn every_usage_class_in_the_template_has_a_rule() {
    let template = css(TEMPLATE);
    let styles = css(USAGE_CSS);
    let mut seen: Vec<&str> = Vec::new();
    for part in template.split("class=\"").skip(1) {
        let class = part.split('"').next().unwrap();
        for name in class.split_whitespace() {
            if name.starts_with("usage-") && !seen.contains(&name) {
                seen.push(name);
            }
        }
    }
    assert_eq!(seen.len(), 3, "template has other usage classes: {seen:?}");
    for name in seen {
        assert!(
            styles.contains(&format!(".{name}")),
            "{name} has no rule in {USAGE_CSS}"
        );
    }
}

#[test]
fn each_numbered_cell_names_its_column() {
    let hour = vec![used(
        "alpha",
        Total {
            requests: 3,
            refused: 1,
            tokens_in: Some(120),
            tokens_out: Some(40),
        },
        Some(1.5),
    )];
    let html = render(usage::usage(&hour, &[], &[]));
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
        [
            "Worker",
            "Requests",
            "Refused",
            "Tokens in",
            "Tokens out",
            "Reported cost"
        ]
    );
    let body = html
        .split_once("<tbody>")
        .unwrap()
        .1
        .split_once("</tbody>")
        .unwrap()
        .0;
    let mut rows = 0;
    for row in body.split("<tr>").skip(1) {
        if !row.contains("<th scope=\"row\">") {
            continue;
        }
        rows += 1;
        let cells: Vec<&str> = row
            .split("<td")
            .skip(1)
            .map(|s| s.split_once('>').unwrap().0)
            .collect();
        assert_eq!(cells.len(), titles.len() - 1);
        for (cell, title) in cells.iter().zip(titles.iter().skip(1)) {
            assert!(cell.contains(&format!("data-label=\"{title}\"")), "{cell}");
        }
    }
    assert_eq!(rows, 1);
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
fn usage_stacks_rows_on_narrow_screens() {
    let styles = css(USAGE_CSS);
    assert_eq!(styles.matches("@media (max-width: 640px)").count(), 1);
    let block = narrow(&styles);
    for need in [
        "position: absolute",
        "1px",
        "display: block",
        "min-width: 0",
        "content: attr(data-label)",
        "var(--muted)",
        "overflow-wrap: anywhere",
    ] {
        assert!(
            block.contains(need),
            "{need} missing from narrow-screen block"
        );
    }
}
