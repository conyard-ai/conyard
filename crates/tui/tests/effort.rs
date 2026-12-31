//! The effort word on the terminal board (docs/UI.md).

use conyard_engine::overview::{Overview, WorkerInfo};
use conyard_tui::view::draw;
use ratatui::{Terminal, backend::TestBackend};

fn worker(
    name: &str,
    local: bool,
    effort: &str,
    state: &'static str,
    task: Option<i64>,
) -> WorkerInfo {
    WorkerInfo {
        name: name.into(),
        local,
        effort: effort.into(),
        own_agent: false,
        reviews_only: false,
        state,
        tasks: task.into_iter().collect(),
    }
}

fn screen(w: u16, h: u16, data: &Overview) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| draw(f, data, None)).unwrap();
    let b = t.backend().buffer();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| b[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn working_workers_show_their_effort_at_the_end_of_the_line() {
    let data = Overview {
        cards: Vec::new(),
        broken: Vec::new(),
        workers: vec![
            worker("thinking-w", true, "high", "working", Some(7)),
            worker("host-w", false, "default", "working", Some(8)),
        ],
    };
    let text = screen(200, 40, &data);
    let first = text.lines().next().unwrap();
    assert!(
        first
            .trim_end()
            .ends_with("  |  effort: thinking-w high, host-w default"),
        "{first}"
    );
}
