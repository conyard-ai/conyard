//! Cards that do not fit below each other are counted on the last line of the column.

use conyard_engine::{
    overview::{Card, Overview},
    queue::State,
};
use conyard_tui::view::draw;
use ratatui::{Terminal, backend::TestBackend};

fn card(id: i64, goal: &str) -> Card {
    Card {
        id,
        goal: goal.into(),
        state: State::Proposed,
        changed_at: id,
        ..Card::default()
    }
}

fn screen(w: u16, h: u16, data: &Overview, sel: Option<i64>) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| draw(f, data, sel)).unwrap();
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

fn column(count: i64) -> Overview {
    Overview {
        cards: (1..=count)
            .map(|id| card(id, &format!("Task {id}")))
            .collect(),
        workers: Vec::new(),
        broken: Vec::new(),
    }
}

fn single(id: i64) -> Overview {
    Overview {
        cards: vec![card(id, &format!("Task {id}"))],
        workers: Vec::new(),
        broken: Vec::new(),
    }
}

#[test]
fn three_cards_that_fit_show_no_more_line() {
    let text = screen(160, 40, &column(3), None);
    assert!(text.contains("Proposed (3)"));
    for id in 1..=3 {
        assert!(text.contains(&format!("#{id} P0")), "{text}");
    }
    assert!(!text.contains("more"), "{text}");
}

#[test]
fn ten_cards_in_a_low_window_count_the_hidden_ones() {
    let text = screen(160, 11, &column(10), None);
    let rows: Vec<_> = text.lines().collect();
    let shown = rows.iter().filter(|l| l.contains('#')).count();
    assert_eq!(shown, 1, "{text}");
    assert_eq!(rows.last().unwrap().trim_end(), "+9 more");
    assert_eq!(shown + 9, 10);
}

#[test]
fn the_count_never_hides_the_selected_card() {
    for h in 1..20 {
        let alone = screen(160, h, &column(1), Some(1)).contains("#1 P0");
        for count in 2..5 {
            let text = screen(160, h, &column(count), Some(1));
            assert_eq!(text.contains("#1 P0"), alone, "{h} lines:\n{text}");
        }
    }
}

#[test]
fn every_selected_card_is_drawn_whenever_it_is_drawn_alone() {
    for h in 1..=20 {
        for id in 1..=12 {
            let alone = screen(160, h, &single(id), Some(id)).contains(&format!("#{id} P0"));
            for count in id..=12 {
                if count < 2 {
                    continue;
                }
                let text = screen(160, h, &column(count), Some(id));
                assert_eq!(
                    text.contains(&format!("#{id} P0")),
                    alone,
                    "{h} lines, {count} cards, selected #{id}:\n{text}"
                );
            }
        }
    }
}

#[test]
fn a_window_with_one_line_does_not_fail() {
    let data = column(10);
    for (w, h) in [(160, 1), (1, 1)] {
        let text = screen(w, h, &data, None);
        assert_eq!(text.lines().count(), 1);
    }
}
