//! The archive page: search, pages and escaping (#393).

use conyard_engine::{
    overview::{Card, Overview},
    queue::State,
};
use conyard_web::view::archive_page::{PAGE_SIZE, page};

fn card(id: i64, goal: &str, state: State) -> Card {
    Card {
        id,
        goal: goal.into(),
        state,
        changed_at: 1_772_326_800 + id,
        ..Default::default()
    }
}

fn data(cards: Vec<Card>) -> Overview {
    Overview {
        cards,
        workers: Vec::new(),
        broken: Vec::new(),
    }
}

/// The task numbers on the page, in order.
fn ids(html: &str) -> Vec<i64> {
    html.split("href=\"/tasks/")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().parse().unwrap())
        .collect()
}

fn some() -> Overview {
    let mut router = card(1, "Fix the Router", State::Merged);
    router.worker = Some("local-w".into());
    let mut login = card(12, "Better login", State::Cancelled);
    login.labels = vec!["area: web".into()];
    data(vec![
        router,
        login,
        card(13, "Fix 12 typos", State::Rejected),
        card(14, "Fix the open one", State::Review),
    ])
}

#[test]
fn every_word_must_match_and_a_number_finds_its_task() {
    let found = |search: &str| ids(&page(some(), search, 1).unwrap());
    assert_eq!(found(""), [13, 12, 1]);
    assert_eq!(found("fix ROUTER"), [1]);
    assert_eq!(found("fix"), [13, 1]);
    assert_eq!(found("local-w"), [1]);
    assert_eq!(found("web cancelled"), [12]);
    assert_eq!(found("12"), [13, 12]);
    assert_eq!(found("#12"), [12]);
    assert!(
        found("open").is_empty(),
        "an open task is not in the archive"
    );
}

#[test]
fn long_lists_come_in_pages_that_keep_the_search() {
    let last = i64::try_from(PAGE_SIZE).unwrap() + 3;
    let many = || data((1..=last).map(|n| card(n, "Fix", State::Merged)).collect());

    let first = page(many(), "fix", 1).unwrap();
    assert_eq!(ids(&first), (4..=last).rev().collect::<Vec<_>>());
    assert!(first.contains("Page 1 of 2"), "{first}");
    assert!(first.contains(&format!("{last} tasks")), "{first}");
    assert!(first.contains("Older") && !first.contains("Newer"));
    assert!(first.contains("<input type=\"hidden\" name=\"q\" value=\"fix\">"));

    let second = page(many(), "fix", 2).unwrap();
    assert_eq!(ids(&second), [3, 2, 1]);
    assert!(second.contains("Newer") && !second.contains("Older"));

    assert_eq!(page(many(), "fix", 0).unwrap(), first);
    assert_eq!(page(many(), "fix", usize::MAX).unwrap(), second);
}

#[test]
fn the_search_is_escaped_and_an_empty_result_says_so() {
    let html = page(some(), "\"><script>alert(1)</script>", 1).unwrap();
    assert!(!html.contains("<script>alert"), "{html}");
    assert!(html.contains("No finished task matches"), "{html}");
    assert!(html.contains("href=\"/archive\">Show all</a>"), "{html}");

    let nothing = page(data(Vec::new()), "", 1).unwrap();
    assert!(nothing.contains("Nothing is finished yet."), "{nothing}");
}
