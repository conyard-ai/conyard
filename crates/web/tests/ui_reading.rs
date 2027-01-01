//! A card in Code review says who reads its code, or that it waits (docs/BOARD.md).

use conyard_engine::{overview, queue};
use conyard_web::view::{board, card};

fn review_card(
    id: i64,
    reading: Option<(&str, i64)>,
    code_review: queue::CodeReview,
) -> overview::Card {
    overview::Card {
        id,
        state: queue::State::Review,
        pull_request: Some(format!("https://github.com/o/r/pull/{id}")),
        code_review: Some(code_review),
        changed_at: 1000,
        waiting: Some(120),
        reading: reading.map(|(name, since)| (name.into(), since)),
        ..Default::default()
    }
}

fn reviewer(state: &'static str) -> overview::WorkerInfo {
    overview::WorkerInfo {
        name: "alice".into(),
        local: true,
        effort: "default".into(),
        own_agent: true,
        reviews_only: true,
        state,
        tasks: Vec::new(),
    }
}

fn overview_of(
    cards: Vec<overview::Card>,
    workers: Vec<overview::WorkerInfo>,
) -> overview::Overview {
    overview::Overview {
        cards,
        workers,
        broken: Vec::new(),
    }
}

/// The `chip` boxes of the cards, in the order they appear in the page.
fn card_chips(html: &str) -> Vec<&str> {
    html.split("<div class=\"chip")
        .skip(1)
        .map(|part| part.split("</div>").next().unwrap())
        .collect()
}

fn hosted_reader(name: &str) -> overview::WorkerInfo {
    overview::WorkerInfo {
        name: name.into(),
        local: false,
        effort: "default".into(),
        own_agent: false,
        reviews_only: true,
        state: "working",
        tasks: Vec::new(),
    }
}

fn reader_of(data: &overview::Overview) -> Option<card::Reader> {
    let board = board::board(data);
    let col = board
        .columns
        .iter()
        .find(|c| c.key == "code-review")
        .unwrap();
    col.cards[0]
        .review_look
        .as_ref()
        .and_then(|l| l.reader.clone())
}

/// The line under the title of the first card in a column, when it has a look.
fn look_line(data: &overview::Overview, column: &str) -> Option<String> {
    let board = board::board(data);
    let col = board.columns.iter().find(|c| c.key == column).unwrap();
    col.cards
        .first()
        .and_then(|c| c.review_look.as_ref())
        .map(|l| l.line.clone())
}

#[test]
fn a_card_being_read_says_who_reads_and_how_long() {
    let data = overview_of(
        vec![review_card(
            1,
            Some(("alice", 940)),
            queue::CodeReview::Waiting,
        )],
        vec![reviewer("working")],
    );
    assert_eq!(
        look_line(&data, "code-review").as_deref(),
        Some("alice reads the code, 3 min")
    );
    let html = board::page(&data).unwrap();
    assert!(html.contains("data-look=\"read\""), "{html}");
    let css = include_str!("../assets/board.css");
    assert!(css.contains(".card[data-look=\"read\"] { border-left-color: var(--work); }"));
    assert!(
        html.contains("<i class=\"dot dot--live\" aria-hidden=\"true\"></i><span class=\"visually-hidden\">Reading</span>"),
        "{html}"
    );
}

#[test]
fn a_waiting_card_says_how_long_it_waits_for_a_reviewer() {
    let mut card = review_card(1, None, queue::CodeReview::Waiting);
    card.waiting = Some(720);
    let data = overview_of(vec![card.clone()], vec![reviewer("idle")]);
    assert_eq!(
        look_line(&data, "code-review").as_deref(),
        Some("Waits for a reviewer, 12 min")
    );
    card.waiting = Some(30);
    let data = overview_of(vec![card], vec![reviewer("idle")]);
    assert_eq!(
        look_line(&data, "code-review").as_deref(),
        Some("Waits for a reviewer, less than a minute")
    );
    let html = board::page(&data).unwrap();
    assert!(html.contains("data-look=\"wait\""), "{html}");
    assert!(
        html.contains(
            "<i class=\"dot\" aria-hidden=\"true\"></i><span class=\"visually-hidden\">Waits</span>"
        ),
        "{html}"
    );
}

#[test]
fn a_waiting_card_says_the_reviewer_rests_only_when_every_reviewer_does() {
    let card = review_card(1, None, queue::CodeReview::Waiting);
    let resting = overview_of(vec![card.clone()], vec![reviewer("cooling down")]);
    assert_eq!(
        look_line(&resting, "code-review").as_deref(),
        Some("Waits, the reviewer rests")
    );
    let mixed = overview_of(vec![card], vec![reviewer("cooling down"), reviewer("idle")]);
    assert_eq!(
        look_line(&mixed, "code-review").as_deref(),
        Some("Waits for a reviewer, 2 min")
    );
}

#[test]
fn a_card_already_read_by_the_code_review_has_no_look() {
    let data = overview_of(
        vec![review_card(1, None, queue::CodeReview::Read(None))],
        vec![reviewer("idle")],
    );
    assert_eq!(look_line(&data, "code-review"), None);
    let html = board::page(&data).unwrap();
    assert!(!html.contains("data-look="), "{html}");
    assert!(html.contains("code reviewed"), "{html}");
}

#[test]
fn a_card_without_a_reviewer_has_no_look() {
    let data = overview_of(
        vec![review_card(1, None, queue::CodeReview::Waiting)],
        Vec::new(),
    );
    assert_eq!(look_line(&data, "code-review"), None);
    assert_eq!(look_line(&data, "review"), None);
    let html = board::page(&data).unwrap();
    assert!(!html.contains("data-look="), "{html}");
    assert!(html.contains("code not reviewed"), "{html}");
}

#[test]
fn a_reader_with_html_signs_is_shown_as_text() {
    let name = "<b>alice</b> & <script>alert(1)</script>";
    let mut card = review_card(1, Some((name, 940)), queue::CodeReview::Waiting);
    card.worker = Some("bob".into());
    let data = overview_of(vec![card], vec![hosted_reader(name)]);
    let html = board::page(&data).unwrap();
    assert!(
        html.contains("&#60;b&#62;alice&#60;/b&#62; &#38; &#60;script&#62;alert(1)&#60;/script&#62; reads the code, 3 min"),
        "{html}"
    );
    assert!(!html.contains("<b>alice</b>"));
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(!html.contains("code not reviewed"));
    let chips = card_chips(&html);
    assert_eq!(chips.len(), 2, "{html}");
    assert!(
        chips[1].contains(
            "&#60;b&#62;alice&#60;/b&#62; &#38; &#60;script&#62;alert(1)&#60;/script&#62;"
        ),
        "{}",
        chips[1]
    );
    assert!(chips[1].contains("reads this"), "{}", chips[1]);
    assert!(
        !chips[1].contains("<script>alert(1)</script>"),
        "{}",
        chips[1]
    );
}

#[test]
fn a_read_card_shows_the_author_and_the_reader() {
    let mut card = review_card(1, Some(("alice", 940)), queue::CodeReview::Waiting);
    card.worker = Some("bob".into());
    let data = overview_of(vec![card], vec![hosted_reader("alice")]);
    let reader = reader_of(&data).unwrap();
    assert_eq!(reader.name, "alice");
    assert!(!reader.local);
    assert_eq!(reader.mark.key, "reviews");
    let html = board::page(&data).unwrap();
    let chips = card_chips(&html);
    assert_eq!(chips.len(), 2, "{html}");
    assert!(
        chips[0].contains(">bob<") && chips[0].contains("wrote this"),
        "{}",
        chips[0]
    );
    assert!(chips[1].starts_with(" chip--reader\""), "{}", chips[1]);
    assert!(html.contains("class=\"chip chip--reader\""), "{html}");
    for class in ["who", "wname", "tier", "state"] {
        assert!(
            chips[1].contains(&format!("class=\"{class}\"")),
            "{}",
            chips[1]
        );
    }
    assert!(chips[1].contains("card-mark"), "{}", chips[1]);
    assert!(chips[1].contains(">alice<"), "{}", chips[1]);
    assert!(chips[1].contains("hosted"), "{}", chips[1]);
    assert!(chips[1].contains("reads this"), "{}", chips[1]);
    assert!(html.contains("alice reads the code, 3 min"), "{html}");
}

#[test]
fn a_waiting_card_and_an_unknown_reader_show_only_the_author() {
    let mut waiting = review_card(1, None, queue::CodeReview::Waiting);
    waiting.worker = Some("bob".into());
    let mut unknown = review_card(2, Some(("nobody", 940)), queue::CodeReview::Waiting);
    unknown.worker = Some("bob".into());
    let workers = vec![hosted_reader("alice")];
    for (card, line) in [
        (waiting, "Waits for a reviewer, 2 min"),
        (unknown, "nobody reads the code, 3 min"),
    ] {
        let data = overview_of(vec![card], workers.clone());
        assert_eq!(reader_of(&data), None);
        let html = board::page(&data).unwrap();
        assert!(html.contains(line), "{html}");
        let chips = card_chips(&html);
        assert_eq!(chips.len(), 1, "{html}");
        assert!(chips[0].contains("wrote this"), "{}", chips[0]);
        assert!(!html.contains("chip--reader"), "{html}");
        assert!(!html.contains("reads this"), "{html}");
    }
}

/// The head of the column and the pull requests in it, from top to bottom.
fn head_and_order(cards: Vec<overview::Card>) -> (String, Vec<String>) {
    let board = board::board(&overview_of(cards, vec![reviewer("idle")]));
    let col = board
        .columns
        .into_iter()
        .find(|c| c.key == "code-review")
        .unwrap();
    let order = col.cards.into_iter().filter_map(|c| c.pull_request);
    (col.subtitle, order.collect())
}

#[test]
fn the_head_counts_what_is_read_and_what_waits() {
    let waits = |id| review_card(id, None, queue::CodeReview::Waiting);
    let read = |id| review_card(id, Some(("alice", 940)), queue::CodeReview::Waiting);
    assert_eq!(head_and_order(vec![]).0, "");
    assert_eq!(head_and_order(vec![waits(1), waits(2)]).0, "2\u{a0}waiting");
    assert_eq!(head_and_order(vec![read(1), read(2)]).0, "2\u{a0}reading");
    let (head, _) = head_and_order(vec![waits(1), read(2), waits(3)]);
    assert_eq!(head, "1\u{a0}reading, 2\u{a0}waiting");
    // The live update carries the same head.
    let data = overview_of(vec![waits(1), read(2)], vec![reviewer("idle")]);
    let live = board::live(&data).unwrap();
    assert!(live.contains("1\u{a0}reading, 1\u{a0}waiting"), "{live}");
}

#[test]
fn what_is_read_stands_on_top_and_the_oldest_pull_request_waits_next() {
    let mut urgent = review_card(30, None, queue::CodeReview::Waiting);
    urgent.priority = 0;
    let mut old = review_card(9, None, queue::CodeReview::Waiting);
    old.priority = 3;
    let read = review_card(40, Some(("alice", 940)), queue::CodeReview::Waiting);
    // The reviewer takes the oldest first, whatever the priority of the task.
    assert_eq!(head_and_order(vec![urgent, old, read]).1, ["40", "9", "30"]);
}

/// The words of the reviewer box after a reading, and the page that carries it.
fn after_reading(by: Option<&str>, review: queue::CodeReview) -> (Option<String>, String) {
    let mut c = review_card(1, None, review);
    c.worker = Some("bob".into());
    c.read_by = by.map(str::to_string);
    let data = overview_of(vec![c], vec![hosted_reader("alice")]);
    let view = board::board(&data);
    let card = view
        .columns
        .iter()
        .flat_map(|col| col.cards.iter())
        .next()
        .unwrap();
    let said = card.reader.as_ref().map(|r| r.said.clone());
    let html = board::page(&data).unwrap();
    assert_eq!(html.contains("chip--reader"), said.is_some(), "{html}");
    if let Some(said) = &said {
        assert!(html.contains(said), "{html}");
    }
    (said, html)
}

#[test]
fn a_read_card_with_two_findings_says_how_many() {
    let (said, html) = after_reading(Some("alice"), queue::CodeReview::Read(Some(2)));
    assert_eq!(said.as_deref(), Some("read this, 2 findings"));
    let chips = card_chips(&html);
    assert_eq!(chips.len(), 2, "{html}");
    assert!(
        chips[0].contains(">bob<") && chips[0].contains("wrote this"),
        "{}",
        chips[0]
    );
    assert!(chips[1].starts_with(" chip--reader\""), "{}", chips[1]);
    for class in ["who", "wname", "tier", "state"] {
        assert!(
            chips[1].contains(&format!("class=\"{class}\"")),
            "{}",
            chips[1]
        );
    }
    assert!(chips[1].contains("card-mark--reviews"), "{}", chips[1]);
    assert!(
        chips[1].contains(">alice<") && chips[1].contains("hosted"),
        "{}",
        chips[1]
    );
    // The box stays when such a card stands in another column.
    let mut approved = review_card(1, None, queue::CodeReview::Read(Some(2)));
    approved.review = Some(queue::Review::Approved);
    approved.worker = Some("bob".into());
    approved.read_by = Some("alice".into());
    let approved_html =
        board::page(&overview_of(vec![approved], vec![hosted_reader("alice")])).unwrap();
    assert!(
        approved_html.contains("read this, 2 findings"),
        "{approved_html}"
    );
}

#[test]
fn a_read_card_with_one_finding_says_one_finding() {
    let (said, _) = after_reading(Some("alice"), queue::CodeReview::Read(Some(1)));
    assert_eq!(said.as_deref(), Some("read this, 1 finding"));
}

#[test]
fn a_read_card_with_no_findings_says_no_findings() {
    let (said, _) = after_reading(Some("alice"), queue::CodeReview::Read(Some(0)));
    assert_eq!(said.as_deref(), Some("read this, no findings"));
}

#[test]
fn a_partly_read_card_says_a_part_of_this() {
    let (said, _) = after_reading(Some("alice"), queue::CodeReview::Read(None));
    assert_eq!(said.as_deref(), Some("read a part of this"));
}

#[test]
fn an_unknown_reviewer_has_no_reader_box() {
    let (said, html) = after_reading(Some("nobody"), queue::CodeReview::Read(Some(1)));
    assert_eq!(said, None);
    let chips = card_chips(&html);
    assert_eq!(chips.len(), 1, "{html}");
    assert!(chips[0].contains("wrote this"), "{}", chips[0]);
}

#[test]
fn a_waiting_card_has_no_reader_box() {
    let (said, html) = after_reading(None, queue::CodeReview::Waiting);
    assert_eq!(said, None);
    assert!(html.contains("Waits for a reviewer, 2 min"), "{html}");
    let chips = card_chips(&html);
    assert_eq!(chips.len(), 1, "{html}");
    assert!(chips[0].contains("wrote this"), "{}", chips[0]);
}
