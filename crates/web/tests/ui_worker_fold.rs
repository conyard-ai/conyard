//! Live updates keep the worker fold as the person left it (docs/BOARD.md).

use askama::Template;
use conyard_web::view::worker::{self, Strip};
use std::path::Path;

#[derive(Template)]
#[template(path = "parts/strip.html")]
struct StripView<'a> {
    strip: Strip<'a>,
}

#[test]
fn the_script_remembers_the_rendered_worker_fold_and_its_summary_focus() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let js = std::fs::read_to_string(dir.join("assets/board.js")).unwrap();
    let workers = vec![worker::worker(
        "idle-own",
        true,
        true,
        false,
        worker::State::Idle,
        "No task",
    )];
    let html = StripView {
        strip: worker::strip(workers),
    }
    .render()
    .unwrap();

    assert!(html.contains("<details class=\"worker-fold\">"), "{html}");
    let (head, life) = js.split_once("function before()").unwrap();
    let (life, _) = life.split_once("function animate(").unwrap();
    assert!(head.contains("let foldOpen = null"), "{head}");
    assert!(
        life.contains("live.querySelector('details.worker-fold')"),
        "{life}"
    );
    assert!(life.contains("if (fold) foldOpen = fold.open"), "{life}");
    assert!(
        life.contains("if (fold && foldOpen !== null) fold.open = foldOpen"),
        "{life}"
    );
    assert!(
        life.contains("active === fold.querySelector('summary')")
            && life.contains("summary.focus({ preventScroll: true })"),
        "{life}"
    );
    // The details in the columns keep their own one-way open behaviour.
    assert!(
        life.contains("if (col && old.open.get(col.dataset.column)) d.open = true"),
        "{life}"
    );
}
