//! Render test for the usage table (docs/UI.md, #59).

use askama::Template;
use conyard_engine::meter::Used;
use conyard_engine::usage::Total;
use conyard_web::view::usage;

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
