//! The archive page: a search and pages around the list of finished tasks (#393).

use crate::view::archive::{self, Archive};
use askama::Template;
use conyard_engine::{
    overview::{Card, Overview},
    queue::State,
};

/// Rows on one page, so a long history stays quick to load.
pub const PAGE_SIZE: usize = 50;
/// A longer search is cut; it only narrows a list.
const SEARCH_LIMIT: usize = 200;

#[derive(Template)]
#[template(path = "archive.html")]
struct Page<'a> {
    search: &'a str,
    /// All finished tasks that match, not only those on this page.
    total: usize,
    page: usize,
    pages: usize,
    archive: Archive,
}

/// The whole page. `page` starts at 1; a number out of range shows the nearest page.
pub fn page(mut data: Overview, search: &str, page: usize) -> Result<String, String> {
    let search: String = search.trim().chars().take(SEARCH_LIMIT).collect();
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    data.cards
        .retain(|c| finished(c.state) && words.iter().all(|w| matches(c, w)));
    data.cards
        .sort_by_key(|c| std::cmp::Reverse((c.changed_at, c.id)));
    let total = data.cards.len();
    let pages = total.div_ceil(PAGE_SIZE).max(1);
    let page = page.clamp(1, pages);
    data.cards = data
        .cards
        .into_iter()
        .skip((page - 1) * PAGE_SIZE)
        .take(PAGE_SIZE)
        .collect();
    Page {
        search: &search,
        total,
        page,
        pages,
        archive: archive::archive(&data),
    }
    .render()
    .map_err(|e| format!("cannot render the archive page: {e}"))
}

fn finished(state: State) -> bool {
    matches!(state, State::Merged | State::Rejected | State::Cancelled)
}

/// `#12` is only task 12. Any other word may be the number, or part of a text on the row.
fn matches(card: &Card, word: &str) -> bool {
    if let Some(number) = word.strip_prefix('#').and_then(|n| n.parse::<i64>().ok()) {
        return card.id == number;
    }
    card.id.to_string() == word
        || card.goal.to_lowercase().contains(word)
        || card.state.name().contains(word)
        || card
            .worker
            .as_ref()
            .is_some_and(|w| w.to_lowercase().contains(word))
        || card.labels.iter().any(|l| l.to_lowercase().contains(word))
}
