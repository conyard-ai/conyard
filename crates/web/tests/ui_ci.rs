//! GitHub's checks of the newest commit decide where a pull request stands (docs/BOARD.md).

use conyard_engine::{
    ci::{Ci, FailedCheck},
    overview, queue,
};
use conyard_web::view::{board, card};

fn ci_card(id: i64, said: Ci) -> overview::Card {
    overview::Card {
        id,
        state: queue::State::Review,
        pull_request: Some(format!("https://github.com/o/r/pull/{id}")),
        code_review: Some(queue::CodeReview::Read(None)),
        ci: Some(queue::CiSeen {
            said,
            at: Some(100),
        }),
        changed_at: 100,
        ..Default::default()
    }
}

fn failed(name: &str, link: Option<&str>) -> FailedCheck {
    FailedCheck {
        name: name.into(),
        link: link.map(str::to_string),
    }
}

fn of(cards: Vec<overview::Card>) -> overview::Overview {
    overview::Overview {
        cards,
        workers: Vec::new(),
        broken: Vec::new(),
    }
}

fn ids(data: &overview::Overview, column: &str) -> Vec<i64> {
    board::board(data)
        .columns
        .iter()
        .find(|c| c.key == column)
        .unwrap()
        .cards
        .iter()
        .map(|c| c.id)
        .collect()
}

fn look_of(data: &overview::Overview, column: &str) -> Option<card::ReviewLook> {
    board::board(data)
        .columns
        .iter()
        .find(|c| c.key == column)
        .unwrap()
        .cards
        .first()
        .and_then(|c| c.review_look.clone())
}

fn card_html(html: &str, id: i64) -> &str {
    let needle = format!("data-id=\"{id}\" data-state=");
    let start = html.find(&needle).unwrap();
    let rest = &html[start..];
    &rest[..rest.find("</article>").unwrap()]
}

#[test]
fn passed_checks_keep_a_card_ready_for_you() {
    let data = of(vec![ci_card(1, Ci::Passed)]);
    assert_eq!(ids(&data, "review"), vec![1]);
    assert_eq!(ids(&data, "needs"), Vec::<i64>::new());
    assert_eq!(ids(&data, "code-review"), Vec::<i64>::new());
    let html = board::page(&data).unwrap();
    let card = card_html(&html, 1);
    assert!(card.contains("data-state=\"review\""), "{card}");
    assert!(!card.contains("Needs you"), "{card}");
    assert!(!card.contains("data-look="), "{card}");
    assert!(!card.contains("no checks on GitHub"), "{card}");
}

#[test]
fn a_failed_check_moves_a_card_to_needs_you_with_words_and_a_link() {
    let failed_checks = vec![
        failed("build", Some("https://example.com/build")),
        failed("lint", Some("https://example.com/lint")),
    ];
    let data = of(vec![ci_card(1, Ci::Failed(failed_checks))]);
    assert_eq!(ids(&data, "needs"), vec![1]);
    assert_eq!(board::board(&data).needs_you, 1);
    assert_eq!(ids(&data, "review"), Vec::<i64>::new());
    assert_eq!(ids(&data, "approved"), Vec::<i64>::new());
    let html = board::page(&data).unwrap();
    let card = card_html(&html, 1);
    assert!(card.contains("data-state=\"needs_you\""), "{card}");
    assert!(
        card.contains("<b>Needs you</b>GitHub: build and 1 more failed"),
        "{card}"
    );
    assert!(
        card.contains(
            "<a class=\"link-btn\" href=\"https://example.com/build\" target=\"_blank\" rel=\"noreferrer\">check details</a>"
        ),
        "{card}"
    );
    assert!(!card.contains("https://example.com/lint"), "{card}");
    assert!(!card.contains("data-look="), "{card}");
}

#[test]
fn a_failed_check_without_a_link_shows_only_the_words() {
    let data = of(vec![ci_card(1, Ci::Failed(vec![failed("build", None)]))]);
    assert_eq!(ids(&data, "needs"), vec![1]);
    let html = board::page(&data).unwrap();
    let card = card_html(&html, 1);
    assert!(
        card.contains("<b>Needs you</b>GitHub: build failed"),
        "{card}"
    );
    assert!(!card.contains("check details"), "{card}");
    assert!(!card.contains("href=\"https://"), "{card}");
}

#[test]
fn running_checks_move_a_read_card_to_code_review_with_a_waits_look() {
    let data = of(vec![ci_card(1, Ci::Running)]);
    assert_eq!(ids(&data, "code-review"), vec![1]);
    assert_eq!(ids(&data, "review"), Vec::<i64>::new());
    let look = look_of(&data, "code-review").unwrap();
    assert_eq!(look.key, "wait");
    assert_eq!(look.word, "Waits");
    assert_eq!(look.line, "GitHub is checking");
    let html = board::page(&data).unwrap();
    let card = card_html(&html, 1);
    assert!(card.contains("data-look=\"wait\""), "{card}");
    assert!(
        card.contains("<span class=\"visually-hidden\">Waits</span>"),
        "{card}"
    );
    assert!(
        card.contains("<div class=\"review-look\">GitHub is checking</div>"),
        "{card}"
    );
    assert!(!card.contains("Needs you"), "{card}");
    assert!(!card.contains("code reviewed"), "{card}");
}

#[test]
fn unknown_checks_move_a_read_card_to_code_review_with_a_waits_look() {
    let data = of(vec![ci_card(1, Ci::Unknown)]);
    assert_eq!(ids(&data, "code-review"), vec![1]);
    let look = look_of(&data, "code-review").unwrap();
    assert_eq!(look.key, "wait");
    assert_eq!(look.word, "Waits");
    assert_eq!(look.line, "What GitHub's checks say is not known yet");
    let html = board::page(&data).unwrap();
    assert!(
        card_html(&html, 1).contains(
            "<div class=\"review-look\">What GitHub&#39;s checks say is not known yet</div>"
        ),
        "{html}"
    );
}

#[test]
fn no_checks_on_github_says_so_in_the_quiet_line() {
    let data = of(vec![ci_card(1, Ci::Nothing)]);
    assert_eq!(ids(&data, "review"), vec![1]);
    assert_eq!(ids(&data, "code-review"), Vec::<i64>::new());
    let html = board::page(&data).unwrap();
    let card = card_html(&html, 1);
    assert!(
        card.contains(
            "<div class=\"extra\"><div class=\"step-line\">no checks on GitHub</div></div>"
        ),
        "{card}"
    );
    assert!(!card.contains("Needs you"), "{card}");
    assert!(!card.contains("data-look="), "{card}");
}

#[test]
fn an_approved_card_whose_check_failed_stands_in_needs_you_never_approved() {
    let mut card = ci_card(
        1,
        Ci::Failed(vec![failed("build", Some("https://example.com/build"))]),
    );
    card.review = Some(queue::Review::Approved);
    let data = of(vec![card]);
    assert_eq!(ids(&data, "needs"), vec![1]);
    assert_eq!(ids(&data, "approved"), Vec::<i64>::new());
    assert_eq!(ids(&data, "review"), Vec::<i64>::new());
    let html = board::page(&data).unwrap();
    let card = card_html(&html, 1);
    assert!(card.contains("data-state=\"needs_you\""), "{card}");
    assert!(
        card.contains("<b>Needs you</b>GitHub: build failed"),
        "{card}"
    );
    assert!(card.contains("https://example.com/build"), "{card}");
}

#[test]
fn an_approved_card_with_checks_waiting_stands_in_code_review_never_approved() {
    let mut card = ci_card(1, Ci::Running);
    card.review = Some(queue::Review::Approved);
    let data = of(vec![card]);
    assert_eq!(ids(&data, "code-review"), vec![1]);
    assert_eq!(ids(&data, "approved"), Vec::<i64>::new());
    let look = look_of(&data, "code-review").unwrap();
    assert_eq!(look.key, "wait");
    assert_eq!(look.line, "GitHub is checking");
}

#[test]
fn a_check_name_with_script_is_shown_as_text() {
    let name = "<script>alert(1)</script>";
    let link = "https://example.com/<script>";
    let data = of(vec![ci_card(1, Ci::Failed(vec![failed(name, Some(link))]))]);
    assert_eq!(ids(&data, "needs"), vec![1]);
    let html = board::page(&data).unwrap();
    let card = card_html(&html, 1);
    assert!(!card.contains("<script>"), "{card}");
    assert!(
        card.contains("GitHub: &#60;script&#62;alert(1)&#60;/script&#62; failed"),
        "{card}"
    );
    assert!(
        card.contains("href=\"https://example.com/&#60;script&#62;\""),
        "{card}"
    );
}

#[test]
fn a_card_without_a_pull_request_stands_as_today() {
    let mut card = ci_card(
        1,
        Ci::Failed(vec![failed("build", Some("https://example.com/build"))]),
    );
    card.pull_request = None;
    assert_eq!(ids(&of(vec![card.clone()]), "review"), vec![1]);
    assert_eq!(ids(&of(vec![card.clone()]), "needs"), Vec::<i64>::new());

    card.review = Some(queue::Review::Approved);
    assert_eq!(ids(&of(vec![card.clone()]), "approved"), vec![1]);
    let html = board::page(&of(vec![card])).unwrap();
    let card = card_html(&html, 1);
    assert!(card.contains("data-state=\"review\""), "{card}");
    assert!(!card.contains("Needs you"), "{card}");
    assert!(!card.contains("check details"), "{card}");
    assert!(!card.contains("no checks on GitHub"), "{card}");
}

#[test]
fn a_failed_card_keeps_its_worker_mark_and_its_reader() {
    let worker = |name: &str, reviews_only: bool| overview::WorkerInfo {
        name: name.into(),
        local: true,
        effort: "default".into(),
        own_agent: true,
        reviews_only,
        state: "idle",
        tasks: Vec::new(),
    };
    let mut card = ci_card(1, Ci::Failed(vec![failed("build", None)]));
    card.worker = Some("writer".into());
    card.read_by = Some("alice".into());
    let mut data = of(vec![card]);
    data.workers = vec![worker("writer", false), worker("alice", true)];
    let all = board::board(&data);
    let needs = all.columns.iter().find(|c| c.key == "needs").unwrap();
    assert!(needs.cards[0].mark.is_some());
    assert!(needs.cards[0].reader.is_some());
}

#[test]
fn only_a_safe_link_leads_to_the_failed_check() {
    for link in ["http://example.com/build", "javascript:alert(1)"] {
        let data = of(vec![ci_card(
            1,
            Ci::Failed(vec![failed("build", Some(link))]),
        )]);
        let html = board::page(&data).unwrap();
        let card = card_html(&html, 1);
        assert!(card.contains("GitHub: build failed"), "{card}");
        assert!(!card.contains("check details"), "{card}");
        assert!(!card.contains(link), "{card}");
    }
}
