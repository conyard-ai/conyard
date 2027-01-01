//! Render tests for the live board page and its HTML (docs/UI.md).

use conyard_engine::{overview, queue, waits};
use conyard_web::view::board;

fn card(id: i64, state: queue::State) -> overview::Card {
    overview::Card {
        id,
        goal: format!("Goal {id}"),
        done_when: format!("Goal {id} passes checks"),
        priority: 2,
        project: "demo-shop".into(),
        issue: Some(100 + id as u64),
        state,
        reason: None,
        not_before: None,
        worker: Some("local-w".into()),
        local: Some(true),
        seconds: None,
        waiting: Some(42),
        attempt: None,
        step: None,
        recent_steps: Vec::new(),
        checks: None,
        took: None,
        tokens_in: 0,
        tokens_out: 0,
        flags: Vec::new(),
        pull_request: None,
        changed_at: 1000 + id,
        review: None,
        reviewers: Vec::new(),
        labels: Vec::new(),
        waits: None,
        code_review: None,
        reading: None,
        read_by: None,
        ci: None,
    }
}

fn fixture() -> overview::Overview {
    let mut cards = Vec::new();
    let mut proposed = card(320, queue::State::Proposed);
    proposed.goal = "Add <script>alert(1)</script> to cart &amp; totals".into();
    proposed.issue = Some(126);
    cards.push(proposed);
    cards.push(card(323, queue::State::Proposed));
    cards.push(card(314, queue::State::Queued));
    let mut running = card(311, queue::State::Running);
    running.priority = 1;
    running.seconds = Some(134);
    running.attempt = Some(2);
    running.step = Some("edit src/work.rs".into());
    running.recent_steps = vec![
        "read src/a.rs".into(),
        "edit src/work.rs".into(),
        "says <b>ready</b>".into(),
    ];
    running.tokens_in = 120;
    running.tokens_out = 34;
    cards.push(running);
    let mut needs = card(309, queue::State::NeedsYou);
    needs.reason = Some("Create a stub order or ignore unknown refunds?".into());
    cards.push(needs);
    let mut review = card(304, queue::State::Review);
    review.checks = Some(24);
    review.flags = vec!["deleted lines".into()];
    review.pull_request = Some("https://github.com/o/r/pull/404".into());
    review.took = Some(250);
    review.review = Some(queue::Review::Changes);
    review.reviewers = vec![queue::Reviewer {
        login: "<img src=x onerror=alert(1)>".into(),
        said: "changes".into(),
    }];
    cards.push(review);
    let mut approved = card(305, queue::State::Review);
    approved.review = Some(queue::Review::Approved);
    approved.reviewers = vec![queue::Reviewer {
        login: "alice".into(),
        said: "approved".into(),
    }];
    cards.push(approved);
    let mut commented = card(306, queue::State::Review);
    commented.review = Some(queue::Review::Commented);
    commented.reviewers = vec![queue::Reviewer {
        login: "carol".into(),
        said: "commented".into(),
    }];
    cards.push(commented);
    for id in 400..425 {
        let mut merged = card(id, queue::State::Merged);
        if id == 424 {
            merged.took = Some(410);
        }
        cards.push(merged);
    }
    cards.push(card(500, queue::State::Rejected));
    cards.push(card(501, queue::State::Cancelled));
    overview::Overview {
        cards,
        workers: vec![
            overview::WorkerInfo {
                name: "local-w".into(),
                local: true,
                effort: "default".into(),
                own_agent: true,
                reviews_only: false,
                state: "working",
                tasks: vec![311],
            },
            overview::WorkerInfo {
                name: "host-w".into(),
                local: false,
                effort: "default".into(),
                own_agent: false,
                reviews_only: false,
                state: "idle",
                tasks: Vec::new(),
            },
        ],
        broken: Vec::new(),
    }
}

#[test]
fn eight_columns_in_docs_order_with_counts_and_folded_done() {
    let html = board::page(&fixture()).unwrap();
    let keys = [
        "proposed",
        "queued",
        "progress",
        "needs",
        "code-review",
        "review",
        "approved",
        "done",
    ];
    let mut last = 0;
    for key in keys {
        let at = html
            .find(&format!("data-column=\"{key}\""))
            .unwrap_or_else(|| panic!("missing {key} column"));
        assert!(at > last, "{key} is out of order");
        last = at;
    }
    assert!(html.contains("<span class=\"count\">2</span>"), "{html}");
    assert!(html.contains("<span class=\"count\">25</span>"), "{html}");
    assert!(
        html.contains("5 more in the archive · 1 rejected · 1 cancelled folded away"),
        "{html}"
    );
    assert!(!html.contains("data-state=\"rejected\""));
    assert!(!html.contains("data-state=\"cancelled\""));
    assert!(!html.contains("Nothing needs you"));
    assert!(html.contains("Create a stub order or ignore unknown refunds?"));
    assert!(html.contains("data-worker=") && html.contains("working"));
    assert!(html.contains("worker-state--muted") && html.contains("idle"));
}

#[test]
fn done_with_five_tasks_keeps_them_all_visible() {
    let data = overview::Overview {
        cards: (10..15).map(|id| card(id, queue::State::Merged)).collect(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let done = column_html(&html, "done");
    assert!(done.contains("<span class=\"count\">5</span>"), "{done}");
    assert!(!done.contains("<details"), "{done}");
    for id in 10..15 {
        assert!(done.contains(&format!("data-id=\"{id}\"")), "{done}");
    }
}

#[test]
fn done_counts_every_merged_task_and_notes_those_in_the_archive() {
    let mut cards: Vec<_> = (1..=25).map(|id| card(id, queue::State::Merged)).collect();
    cards.push(card(500, queue::State::Rejected));
    cards.push(card(501, queue::State::Cancelled));
    let html = board::page(&overview::Overview {
        cards,
        workers: Vec::new(),
        broken: Vec::new(),
    })
    .unwrap();
    let done = column_html(&html, "done");
    assert!(done.contains("<span class=\"count\">25</span>"), "{done}");
    assert!(done.contains("<summary>15 older</summary>"), "{done}");
    assert!(
        done.contains("5 more in the archive · 1 rejected · 1 cancelled folded away"),
        "{done}"
    );
    assert!(!done.contains("data-id=\"5\""), "{done}");

    let few = overview::Overview {
        cards: (10..13).map(|id| card(id, queue::State::Merged)).collect(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = board::page(&few).unwrap();
    let done = column_html(&html, "done");
    assert!(done.contains("<span class=\"count\">3</span>"), "{done}");
    assert!(!done.contains("more in the archive"), "{done}");
    assert!(!done.contains("class=\"folded\""), "{done}");
    assert!(!done.contains("<details"), "{done}");
}

#[test]
fn done_with_six_tasks_folds_the_oldest_away() {
    let data = overview::Overview {
        cards: (10..16).map(|id| card(id, queue::State::Merged)).collect(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let done = column_html(&html, "done");
    assert!(done.contains("<span class=\"count\">6</span>"), "{done}");
    let (open, folded) = done.split_once("<details").unwrap();
    // The five newest stay visible, newest first.
    for id in 11..16 {
        assert!(open.contains(&format!("data-id=\"{id}\"")), "{open}");
    }
    assert!(!open.contains("data-id=\"10\""), "{open}");
    // The sixth folds into a closed list whose summary counts it.
    assert!(folded.contains("<summary>1 older</summary>"), "{folded}");
    assert!(folded.contains("data-id=\"10\""), "{folded}");
}

#[test]
fn other_columns_keep_every_card_and_no_fold() {
    let data = overview::Overview {
        cards: (20..26).map(|id| card(id, queue::State::Queued)).collect(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = board::page(&data).unwrap();
    let queued = column_html(&html, "queued");
    assert!(
        queued.contains("<span class=\"count\">6</span>"),
        "{queued}"
    );
    assert!(!queued.contains("<details"), "{queued}");
    for id in 20..26 {
        assert!(queued.contains(&format!("data-id=\"{id}\"")), "{queued}");
    }
}

#[test]
fn cards_carry_id_and_state_and_escape_goals() {
    let html = board::page(&fixture()).unwrap();
    assert!(html.contains("data-id=\"320\" data-state=\"proposed\""));
    assert!(html.contains("data-id=\"311\" data-state=\"running\""));
    assert!(html.contains("data-id=\"304\" data-state=\"review\""));
    assert!(
        html.contains("Add &#60;script&#62;alert(1)&#60;/script&#62; to cart"),
        "{html}"
    );
    assert!(!html.contains("<script>alert(1)</script>"));
}

#[test]
fn a_running_card_shows_step_and_elapsed_time() {
    let html = board::page(&fixture()).unwrap();
    assert!(html.contains("edit src/work.rs"), "{html}");
    assert!(html.contains("data-seconds=\"134\">2m 14s"), "{html}");
    assert!(html.contains("Running · turn 2"), "{html}");
}

#[test]
fn a_review_card_shows_its_pull_request_and_proof() {
    let html = board::page(&fixture()).unwrap();
    assert!(html.contains("PR #404"), "{html}");
    let link = "href=\"https://github.com/o/r/pull/404\" target=\"_blank\" rel=\"noreferrer\"";
    assert!(html.contains(link), "{html}");
    assert!(html.contains("24 tests passed"), "{html}");
    assert!(html.contains("deleted lines"), "{html}");
}

#[test]
fn a_review_card_shows_whether_its_newest_commit_was_code_reviewed() {
    let mut data = fixture();
    let pr =
        "href=\"https://github.com/o/r/pull/404\" target=\"_blank\" rel=\"noreferrer\">PR #404</a>";
    let check = |data: &overview::Overview, want: Option<(&str, bool)>| {
        let html = board::page(data).unwrap();
        let one = card_html(&html, 304);
        match want {
            Some((line, waiting)) => {
                let cls = if waiting { "tag flag" } else { "tag" };
                assert!(
                    one.contains(&format!("{pr}<span class=\"{cls}\">{line}</span>")),
                    "{one}"
                );
            }
            None => {
                assert!(one.contains(pr), "{one}");
                assert!(!one.contains("code reviewed"), "{one}");
                assert!(!one.contains("code not reviewed"), "{one}");
            }
        }
    };
    check(&data, None);
    data.cards
        .iter_mut()
        .find(|c| c.id == 304)
        .unwrap()
        .code_review = Some(queue::CodeReview::Waiting);
    check(&data, Some(("code not reviewed", true)));
    data.cards
        .iter_mut()
        .find(|c| c.id == 304)
        .unwrap()
        .code_review = Some(queue::CodeReview::Read(None));
    check(&data, Some(("code reviewed", false)));
    data.cards
        .iter_mut()
        .find(|c| c.id == 304)
        .unwrap()
        .code_review = Some(queue::CodeReview::Read(Some(1)));
    check(&data, Some(("code reviewed, 1 finding", false)));
    data.cards
        .iter_mut()
        .find(|c| c.id == 304)
        .unwrap()
        .code_review = Some(queue::CodeReview::Read(Some(2)));
    check(&data, Some(("code reviewed, 2 findings", false)));

    // Merged and rejected cards show nothing, even with a pull request and a review.
    let url = Some("https://github.com/o/r/pull/404".into());
    let merged = data.cards.iter_mut().find(|c| c.id == 400).unwrap();
    merged.pull_request = url.clone();
    merged.code_review = Some(queue::CodeReview::Waiting);
    let rejected = data.cards.iter_mut().find(|c| c.id == 500).unwrap();
    rejected.pull_request = url;
    rejected.code_review = Some(queue::CodeReview::Read(Some(2)));
    let html = board::page(&data).unwrap();
    assert_eq!(html.matches("code not reviewed").count(), 0, "{html}");
    assert_eq!(html.matches("code reviewed").count(), 1, "{html}");
}

#[test]
fn review_and_done_cards_show_how_long_the_run_took() {
    let html = board::page(&fixture()).unwrap();
    assert!(html.contains("took 4m 10s"), "review duration missing");
    assert!(html.contains("took 6m 50s"), "done duration missing");
    assert_eq!(
        html.matches("took ").count(),
        2,
        "unexpected duration count"
    );
}

#[test]
fn the_page_has_no_external_address_or_inline_script_or_style() {
    let html = board::page(&fixture()).unwrap();
    // A link to a pull request is fine. Nothing may be loaded from outside.
    let outside = html.matches("http://").count() + html.matches("https://").count();
    let links = html.matches("<a class=\"link-btn\" href=\"https://github.com/");
    assert_eq!(outside, links.count(), "{html}");
    assert!(html.contains("<script src=\"/assets/board.js\" defer></script>"));
    assert!(!html.contains("<script>") && !html.contains("<style"));
    assert!(!html.contains("style="), "{html}");
    assert!(html.contains("id=\"status\"") && html.contains(">Live<"));
}

#[test]
fn every_goal_links_to_its_task_and_carries_a_hidden_preview() {
    let html = board::page(&fixture()).unwrap();
    assert!(
        html.contains("<a class=\"card-open\" href=\"/tasks/320\">"),
        "{html}"
    );
    assert!(
        html.contains("<a class=\"card-open\" href=\"/tasks/311\">"),
        "{html}"
    );
    assert!(html.contains("<div class=\"preview\" hidden>"), "{html}");
    assert!(
        html.contains("data-field=\"Done when\">Goal 311 passes checks"),
        "{html}"
    );
    assert!(
        html.contains("data-field=\"Time\">running 2m 14s"),
        "{html}"
    );
    assert!(html.contains("data-field=\"Attempt\">attempt 2"), "{html}");
    assert!(
        html.contains("data-field=\"Tokens\">120 tokens in · 34 tokens out"),
        "{html}"
    );
    assert!(html.contains("data-field=\"Step\">read src/a.rs"), "{html}");
    assert!(
        html.contains("data-field=\"Step\">says &#60;b&#62;ready&#60;/b&#62;"),
        "{html}"
    );
    assert!(!html.contains("says <b>ready</b>"));
    assert_eq!(html.matches("data-field=\"Step\"").count(), 3);
}

#[test]
fn live_is_only_the_strip_and_the_columns() {
    let data = fixture();
    let all = board::page(&data).unwrap();
    let part = board::live(&data).unwrap();
    assert!(!part.contains("<html") && !part.contains("<header"));
    assert!(!part.contains("id=\"live\""));
    assert!(part.contains("class=\"worker-strip\""));
    for key in [
        "proposed",
        "queued",
        "progress",
        "needs",
        "code-review",
        "review",
        "approved",
        "done",
    ] {
        assert!(part.contains(&format!("data-column=\"{key}\"")));
    }
    assert!(all.contains(&part), "the live part does not match the page");
}

#[test]
fn the_column_nav_names_all_eight_columns_with_their_numbers_and_links_to_sections() {
    let html = board::page(&fixture()).unwrap();
    let nav_start = html
        .find("<nav class=\"column-nav\" aria-label=\"Columns\">")
        .expect("column nav missing");
    let nav_end = nav_start + html[nav_start..].find("</nav>").unwrap();
    let nav = &html[nav_start..nav_end];
    assert!(
        nav_end < html.find("class=\"board\"").unwrap(),
        "nav sits above the columns"
    );
    assert_eq!(nav.matches("href=\"#col-").count(), 8);

    let keys = [
        "needs",
        "review",
        "proposed",
        "queued",
        "progress",
        "code-review",
        "approved",
        "done",
    ];
    let mut last = 0;
    for key in keys {
        let at = nav
            .find(&format!("href=\"#col-{key}\""))
            .unwrap_or_else(|| panic!("missing nav link for {key}"));
        assert!(at > last, "{key} is out of order in the nav");
        last = at;
        let end = at + nav[at..].find("</a>").unwrap();
        let link = &nav[at..end];
        let section = column_html(&html, key);
        assert!(
            html.contains(&format!("id=\"col-{key}\" data-column=\"{key}\"")),
            "{key} has no section with that id"
        );
        let title = section
            .split("<h2>")
            .nth(1)
            .unwrap()
            .split('<')
            .next()
            .unwrap();
        let count = section
            .split("<span class=\"count\">")
            .nth(1)
            .unwrap()
            .split('<')
            .next()
            .unwrap();
        assert!(link.contains(title), "{link} misses {title}");
        assert!(
            link.contains(&format!("<span class=\"count\">{count}</span>")),
            "{link} misses {count}"
        );
    }
    assert!(board::live(&fixture()).unwrap().contains(nav));
}

#[test]
fn narrow_board_shows_one_column_at_a_time_and_keeps_its_sideways_position() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let css = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let js = std::fs::read_to_string(dir.join("assets/board.js")).unwrap();
    assert!(css.contains(".column-nav { display: none; }"), "{css}");
    let narrow = css.split("@media (max-width: 640px)").nth(1).unwrap();
    let names = narrow.split_once(".column-nav {").unwrap().1;
    let names = names.split_once('}').unwrap().0;
    assert!(names.contains("display: flex; flex: none;"), "{names}");
    assert!(
        narrow.contains("overflow-x: auto") && narrow.contains("min-height: 44px"),
        "{narrow}"
    );
    assert!(narrow.contains("scroll-snap-type: x mandatory"), "{narrow}");
    assert!(
        narrow.contains("flex: 0 0 100%") && narrow.contains("scroll-snap-align: start"),
        "{narrow}"
    );
    assert!(!narrow.contains("max-height: 320px"), "{narrow}");
    let before = js
        .split_once("function before()")
        .unwrap()
        .1
        .split_once("function restore(")
        .unwrap()
        .0;
    let restore = js
        .split_once("function restore(")
        .unwrap()
        .1
        .split_once("function animate(")
        .unwrap()
        .0;
    assert!(before.contains("board.scrollLeft"), "{before}");
    assert!(
        restore.contains("board.scrollLeft = old.boardLeft"),
        "{restore}"
    );
    assert!(before.contains("columnNames.scrollLeft"), "{before}");
    assert!(
        restore.contains("columnNames.scrollLeft = old.namesLeft"),
        "{restore}"
    );
}

#[test]
fn the_worker_strip_shows_every_task_a_worker_does() {
    let mut data = fixture();
    set_labels(
        data.cards.iter_mut().find(|c| c.id == 311).unwrap(),
        &["area: router", "P1"],
    );
    data.workers[1].state = "working";
    data.workers[1].tasks = vec![312];
    let html = board::page(&data).unwrap();
    assert!(
        html.contains("<p class=\"worker-tile__now\">#311 router</p>"),
        "{html}"
    );
    assert!(
        html.contains("<p class=\"worker-tile__now\">#312</p>"),
        "{html}"
    );

    let mut many = fixture();
    set_labels(
        many.cards.iter_mut().find(|c| c.id == 311).unwrap(),
        &["area: router"],
    );
    many.workers[0].tasks = vec![8, 311];
    many.workers.push(overview::WorkerInfo {
        name: "third-w".into(),
        local: false,
        effort: "default".into(),
        own_agent: false,
        reviews_only: false,
        state: "working",
        tasks: vec![10, 12],
    });
    let html = board::page(&many).unwrap();
    assert!(
        html.contains("<p class=\"worker-tile__now\">#8, #311 router</p>"),
        "{html}"
    );
    assert!(
        html.contains("<p class=\"worker-tile__now\">#10, #12</p>"),
        "{html}"
    );
    assert!(
        html.contains(
            "<li class=\"worker-strip__chip\"><span class=\"worker-chip\" data-worker=\"host-w\">"
        ) && html.contains("<span class=\"worker-state__word\">idle</span>"),
        "{html}"
    );
    assert!(!html.contains("No task"), "{html}");
}

/// The markup of one column, up to the next column's opening tag.
fn column_html<'a>(html: &'a str, key: &str) -> &'a str {
    let start = html
        .find(&format!("data-column=\"{key}\""))
        .unwrap_or_else(|| panic!("missing column {key}"));
    let rest = &html[start..];
    let end = rest[1..]
        .find("data-column=\"")
        .map(|at| at + 1)
        .unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn an_approved_card_is_in_approved_and_changes_asked_stays_in_review() {
    let html = board::page(&fixture()).unwrap();
    let review = column_html(&html, "review");
    let approved = column_html(&html, "approved");
    assert!(
        review.contains("data-id=\"304\" data-state=\"review\""),
        "{review}"
    );
    assert!(!review.contains("data-id=\"305\""), "{review}");
    assert!(
        approved.contains("data-id=\"305\" data-state=\"review\""),
        "{approved}"
    );
    assert!(!approved.contains("data-id=\"304\""), "{approved}");
    assert!(review.contains("changes asked by"), "{review}");
    assert!(approved.contains("approved by alice"), "{approved}");
    assert!(review.contains("commented by carol"), "{review}");
    assert_eq!(
        review.matches("class=\"review-line\"").count(),
        2,
        "changes and comment lines"
    );
    assert_eq!(approved.matches("class=\"review-line\"").count(), 1);
}

#[test]
fn review_names_are_escaped_in_the_html() {
    let html = board::page(&fixture()).unwrap();
    assert!(
        html.contains("changes asked by &#60;img src=x onerror=alert(1)&#62;"),
        "{html}"
    );
    assert!(!html.contains("<img"), "untrusted markup in {html}");
}

#[test]
fn cards_show_a_state_dot_beside_their_number() {
    let html = board::page(&fixture()).unwrap();
    let top = |id| {
        let at = html.find(&format!("data-id=\"{id}\" data-state=")).unwrap();
        html[at..].split_once("</div>").unwrap().0
    };
    let live = "<i class=\"dot dot--live\" aria-hidden=\"true\"></i>";
    let still = "<i class=\"dot\" aria-hidden=\"true\"></i>";

    let running = top(311);
    assert!(running.contains(live), "{running}");
    assert!(
        running.contains("<span class=\"id\">#311</span>"),
        "{running}"
    );
    assert!(
        running.contains("<span class=\"visually-hidden\">Running</span>"),
        "{running}"
    );

    let waiting = top(314);
    assert!(
        waiting.contains(still) && !waiting.contains("dot--live"),
        "{waiting}"
    );
    assert!(
        waiting.contains("<span class=\"visually-hidden\">Queued</span>"),
        "{waiting}"
    );

    let finished = top(420);
    assert!(
        finished.contains(still) && !finished.contains("dot--live"),
        "{finished}"
    );
    assert!(
        finished.contains("<span class=\"visually-hidden\">Merged</span>"),
        "{finished}"
    );

    let one = overview::Overview {
        cards: vec![card(312, queue::State::Checking)],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let html = board::page(&one).unwrap();
    assert!(html.contains(live), "{html}");
    assert!(
        html.contains("<span class=\"visually-hidden\">Checking</span>"),
        "{html}"
    );
}

/// The markup of one card, for checking its tags in isolation.
fn card_html(html: &str, id: i64) -> &str {
    let start = html
        .find(&format!("data-id=\"{id}\" data-state="))
        .unwrap_or_else(|| panic!("missing card {id}"));
    let rest = &html[start..];
    &rest[..rest.find("</article>").unwrap()]
}

fn set_labels(card: &mut overview::Card, labels: &[&str]) {
    card.labels = labels.iter().map(|s| s.to_string()).collect();
}

#[test]
fn a_card_shows_its_area_first_and_two_kinds_without_priorities() {
    let mut data = fixture();
    set_labels(&mut data.cards[0], &["bug", "P0", "area: web", "ui"]);
    let html = board::page(&data).unwrap();
    let one = card_html(&html, 320);
    let area = "<a class=\"tag area\" href=\"/#area=web\">web</a>";
    let bug = "<span class=\"tag\">bug</span>";
    let ui = "<span class=\"tag\">ui</span>";
    assert!(
        one.contains(area) && one.contains(bug) && one.contains(ui),
        "{one}"
    );
    assert!(
        one.find(area).unwrap() < one.find(bug).unwrap()
            && one.find(bug).unwrap() < one.find(ui).unwrap(),
        "{one}"
    );
    assert!(!one.contains("+"), "no overflow on {one}");
}

#[test]
fn many_labels_fold_the_extra_kinds_into_a_count() {
    let mut data = fixture();
    set_labels(
        &mut data.cards[0],
        &["area: engine", "bug", "P1", "tests", "docs", "security"],
    );
    let html = board::page(&data).unwrap();
    let one = card_html(&html, 320);
    for tag in [
        "<a class=\"tag area\" href=\"/#area=engine\">engine</a>",
        "<span class=\"tag\">bug</span>",
        "<span class=\"tag\">tests</span>",
        "<span class=\"tag more\">+2</span>",
    ] {
        assert!(one.contains(tag), "missing {tag} in {one}");
    }
    assert!(!one.contains("docs") && !one.contains("security"), "{one}");
}

#[test]
fn a_card_carries_the_labels_of_its_task() {
    let home = tempfile::tempdir().unwrap();
    let mut q = queue::Queue::open(home.path()).unwrap();
    let contract = conyard_engine::intake::Contract::parse(
        "goal='Fix tax rounding'\ndone_when='totals match'\nkind='code'\npaths=['src/x.rs']",
    )
    .unwrap();
    let id = q
        .add(&queue::New {
            project: std::path::Path::new("/projects/demo-shop"),
            source: "github",
            source_key: "126",
            contract: &contract,
            worker: None,
            priority: 0,
        })
        .unwrap()
        .0;
    q.set_labels(id, &["area: web".into(), "bug".into(), "P0".into()])
        .unwrap();
    drop(q);

    let view = overview::read(home.path()).unwrap();
    assert_eq!(view.cards[0].labels, ["area: web", "bug", "P0"]);
    let html = board::page(&view).unwrap();
    let one = card_html(&html, id);
    assert!(
        one.contains("<a class=\"tag area\" href=\"/#area=web\">web</a>"),
        "{one}"
    );
    assert!(one.contains("data-area=\"web\""), "{one}");
    assert!(one.contains("<span class=\"tag\">bug</span>"), "{one}");
    assert!(!one.contains("<span class=\"tag\">P0</span>"), "{one}");
}

#[test]
fn a_postponed_queued_card_shows_why_it_waits_and_when_it_goes_on() {
    let home = tempfile::tempdir().unwrap();
    let mut q = queue::Queue::open(home.path()).unwrap();
    let contract = conyard_engine::intake::Contract::parse(
        "goal='Fix tax rounding'\ndone_when='totals match'\nkind='code'\npaths=['src/x.rs']",
    )
    .unwrap();
    let id = q
        .add(&queue::New {
            project: std::path::Path::new("/projects/demo-shop"),
            source: "file",
            source_key: "wait",
            contract: &contract,
            worker: None,
            priority: 0,
        })
        .unwrap()
        .0;
    let owner = queue::Owner {
        pid: 1,
        started: "x".into(),
    };
    let claim = q
        .claim(Some(id), &owner, |_| Ok(("local-w".into(), "sha".into())))
        .unwrap()
        .unwrap();
    let until = 14 * 3600 + 32 * 60;
    q.postpone(&claim, "Connection lost", until, None, None, None, true)
        .unwrap();
    drop(q);

    let view = overview::read(home.path()).unwrap();
    assert_eq!(view.cards[0].state, queue::State::Queued);
    let html = board::page(&view).unwrap();
    let queued = column_html(&html, "queued");
    assert!(
        queued.contains(&format!("data-id=\"{id}\" data-state=\"queued\"")),
        "{queued}"
    );
    let one = card_html(&html, id);
    assert!(
        one.contains(&format!(
            "Connection lost, tries again at <time data-unix=\"{until}\">14:32 UTC</time>"
        )),
        "{one}"
    );
    assert!(
        !one.contains("class=\"question\"") && !one.contains("Needs you"),
        "{one}"
    );
}

#[test]
fn queued_cards_say_what_they_wait_for_and_escape_the_file_name() {
    let mut held = card(71, queue::State::Queued);
    held.waits = Some(waits::Reason::Held(
        70,
        "crates/web/assets/board.css".into(),
    ));
    let mut after = card(72, queue::State::Queued);
    after.waits = Some(waits::Reason::After(166));
    let mut free = card(73, queue::State::Queued);
    free.waits = Some(waits::Reason::FreeWorker);
    let mut running = card(74, queue::State::Running);
    running.waits = Some(waits::Reason::FreeWorker);
    let mut unsafe_card = card(75, queue::State::Queued);
    unsafe_card.waits = Some(waits::Reason::Held(70, "assets/<b>board&.css".into()));
    let mut postponed = card(76, queue::State::Queued);
    postponed.not_before = Some(14 * 3600);
    postponed.reason = Some("Connection lost".into());
    postponed.waits = Some(waits::Reason::Until(14 * 3600));
    let html = board::page(&overview::Overview {
        cards: vec![held, after, free, running, unsafe_card, postponed],
        workers: Vec::new(),
        broken: Vec::new(),
    })
    .unwrap();
    assert!(card_html(&html, 71).contains("waits for #70 (board.css)"));
    assert!(card_html(&html, 72).contains("waits for issue #166"));
    assert!(card_html(&html, 73).contains("waits for a free worker"));
    assert!(!card_html(&html, 74).contains("waits for"));
    let escaped = card_html(&html, 75);
    assert!(
        escaped.contains("waits for #70 (&#60;b&#62;board&#38;.css)"),
        "{escaped}"
    );
    assert!(!escaped.contains("<b>") && !escaped.contains("board&.css"));
    let still = card_html(&html, 76);
    assert!(
        still
            .contains("Connection lost, tries again at <time data-unix=\"50400\">14:00 UTC</time>"),
        "{still}"
    );
    assert!(!still.contains("waits for"));
}

#[test]
fn a_card_without_labels_shows_no_tags_and_no_gap() {
    let html = board::page(&fixture()).unwrap();
    assert!(!html.contains("class=\"labels\""), "{html}");

    let mut data = fixture();
    set_labels(&mut data.cards[0], &["P2", "P3"]);
    let html = board::page(&data).unwrap();
    assert!(!html.contains("class=\"labels\""), "{html}");
}

#[test]
fn area_and_kind_labels_are_escaped_in_the_html() {
    let mut data = fixture();
    set_labels(
        &mut data.cards[0],
        &[
            "area: <b>web</b> & co + #1 %",
            "<script>alert(1)</script>",
            "a & b",
        ],
    );
    let html = board::page(&data).unwrap();
    let one = card_html(&html, 320);
    let odd = "&#60;b&#62;web&#60;/b&#62; &#38; co + #1 %";
    assert!(
        one.contains(&format!(
            "<a class=\"tag area\" href=\"/#area=%3Cb%3Eweb%3C%2Fb%3E%20%26%20co%20%2B%20%231%20%25\">{odd}</a>"
        )),
        "{one}"
    );
    assert!(one.contains(&format!("data-area=\"{odd}\"")), "{one}");
    assert!(
        one.contains("<span class=\"tag\">&#60;script&#62;alert(1)&#60;/script&#62;</span>"),
        "{one}"
    );
    assert!(
        one.contains("<span class=\"tag\">a &#38; b</span>"),
        "{one}"
    );
    assert!(!one.contains("<script>alert(1)</script>"), "{one}");
    assert!(!one.contains("<b>web</b>"), "{one}");
}

#[test]
fn every_card_carries_data_area_even_without_one() {
    let mut data = overview::Overview {
        cards: vec![card(1, queue::State::Queued), card(2, queue::State::Queued)],
        workers: Vec::new(),
        broken: Vec::new(),
    };
    set_labels(&mut data.cards[0], &["area: web", "P1"]);
    let html = board::page(&data).unwrap();
    let one = card_html(&html, 1);
    let two = card_html(&html, 2);
    assert!(
        one.contains("data-state=\"queued\" data-area=\"web\""),
        "{one}"
    );
    assert!(
        two.contains("data-state=\"queued\" data-area=\"\""),
        "{two}"
    );
    assert!(!two.contains("class=\"tag area\""), "{two}");
    let filter_line = html.split_once("<div id=\"live\">").unwrap().0;
    assert!(filter_line.contains("id=\"area-filter\""), "{filter_line}");
    assert!(filter_line.contains(">Show all</a>"), "{filter_line}");
}

#[test]
fn the_board_script_filters_by_the_fragment_without_innerhtml_for_areas() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let js = std::fs::read_to_string(dir.join("assets/board.js")).unwrap();
    let css = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let tokens = std::fs::read_to_string(dir.join("assets/tokens.css")).unwrap();
    assert!(
        js.contains("location.hash") && js.contains("URLSearchParams"),
        "{js}"
    );
    assert!(js.contains("hashchange") && js.contains("popstate"), "{js}");
    assert!(js.contains("applyArea();"), "{js}");
    assert!(
        js.contains("c.dataset.area !== area") && js.contains("c.hidden = hide"),
        "{js}"
    );
    assert!(
        js.contains("text.textContent = `Only ${area}, ${hidden} hidden`"),
        "{js}"
    );
    assert!(js.contains("history.pushState"), "{js}");
    assert!(
        !js.contains("innerHTML") || js.matches("innerHTML").count() == 1,
        "{js}"
    );
    assert!(css.contains(".area-filter"), "{css}");
    for name in css.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
}

#[test]
fn a_working_chip_breathes_in_work_colour_and_a_waiting_one_does_not() {
    let html = board::page(&fixture()).unwrap();
    let live = "<span class=\"state s-working\"><i class=\"dot dot--live\" aria-hidden=\"true\"></i>working</span>";
    let running = card_html(&html, 311);
    assert!(running.contains(live), "{running}");
    let waiting = card_html(&html, 314);
    assert!(
        waiting.contains("<span class=\"state\">planned</span>") && !waiting.contains("dot--live"),
        "{waiting}"
    );
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let board = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let rule = board
        .split('}')
        .find(|r| r.contains(".s-working .dot--live"))
        .unwrap_or_else(|| panic!("missing .s-working .dot--live"));
    assert!(rule.contains("var(--work)"), "{rule}");
}

#[test]
fn chip_tags_never_wrap_and_a_long_worker_name_is_cut_with_an_ellipsis() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let css = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let html = board::page(&fixture()).unwrap();
    let rule = |selector: &str| {
        css.split('}')
            .find(|r| r.contains(selector))
            .unwrap_or_else(|| panic!("missing {selector}"))
    };
    // The tier tag and the state word stay whole; the worker name gives way.
    for selector in [".chip .tier", ".chip .state"] {
        let r = rule(selector);
        assert!(r.contains("white-space: nowrap"), "{r}");
        assert!(r.contains("flex: none"), "{r}");
    }
    let name = rule(".chip .wname");
    assert!(
        name.contains("white-space: nowrap")
            && name.contains("overflow: hidden")
            && name.contains("text-overflow: ellipsis"),
        "{name}"
    );
    // The subtitle names the two colours the board really uses.
    assert!(html.contains("Blue is working, amber waits."), "{html}");
}

#[test]
fn card_edge_and_dot_colours_come_from_state_tokens() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let board = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let tokens = std::fs::read_to_string(dir.join("assets/tokens.css")).unwrap();
    assert!(!board.contains('#'), "board.css has a hard-coded colour");
    for name in board.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    let rule = |selector: &str| {
        board
            .split('}')
            .find(|r| r.contains(selector))
            .unwrap_or_else(|| panic!("missing {selector}"))
    };
    assert!(rule(".card {").contains("border-left: 3px"));
    for (state, token) in [
        ("queued", "--muted"),
        ("running", "--work"),
        ("checking", "--work"),
        ("needs_you", "--amber"),
        ("proposed", "--amber"),
        ("review", "--ok"),
        ("merged", "--ok"),
    ] {
        let edge = rule(&format!("[data-state=\"{state}\"]"));
        assert!(edge.contains(&format!("var({token})")), "{edge}");
        let dot = rule(&format!("[data-state=\"{state}\"] .card-top .dot"));
        assert!(dot.contains(&format!("var({token})")), "{dot}");
    }
}

#[test]
fn a_changed_card_flashes_in_the_colour_of_its_new_state() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let board = std::fs::read_to_string(dir.join("assets/board.css")).unwrap();
    let js = std::fs::read_to_string(dir.join("assets/board.js")).unwrap();
    let rule = |selector: &str| {
        board
            .split('}')
            .find(|r| r.contains(selector))
            .unwrap_or_else(|| panic!("missing {selector}"))
    };
    let highlight = js.split("function highlight").nth(1).unwrap();
    assert!(
        highlight.contains("card--changed") && highlight.contains("900"),
        "{highlight}"
    );
    let line = |needle: &str| {
        board
            .lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("missing {needle}"))
    };
    assert!(rule(".card--changed {").contains("animation-duration: .9s"));
    for (state, name, soft) in [
        ("review", "card-flash-ok", Some("--ok-soft")),
        ("merged", "card-flash-ok", Some("--ok-soft")),
        ("needs_you", "card-flash-amber", Some("--amber-soft")),
        ("running", "card-flash-work", Some("--work-soft")),
        ("checking", "card-flash-work", Some("--work-soft")),
        ("queued", "none", None),
    ] {
        let r = rule(&format!(".card--changed[data-state=\"{state}\"]"));
        assert!(r.contains(&format!("animation-name: {name}")), "{r}");
        if let Some(soft) = soft {
            let kf = line(&format!("@keyframes {name}"));
            assert!(
                kf.contains(&format!("var({soft})")) && kf.contains("var(--surface)"),
                "{kf}"
            );
        }
    }
    let reduced = board
        .split("@media (prefers-reduced-motion: reduce)")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    assert!(
        reduced.contains(".card--changed") && reduced.contains("animation: none"),
        "{reduced}"
    );
    for soft in ["--ok-soft", "--amber-soft", "--work-soft"] {
        assert!(reduced.contains(&format!("var({soft})")), "{reduced}");
    }
}

#[test]
fn the_strip_groups_workers_by_origin_and_has_no_legend() {
    let info = |name: &str, own_agent| overview::WorkerInfo {
        name: name.into(),
        local: true,
        effort: "default".into(),
        own_agent,
        reviews_only: false,
        state: "idle",
        tasks: Vec::new(),
    };
    let own_heading = "<h2 class=\"worker-strip__heading\">◆ Conyard&#39;s own harness</h2>";
    let other_heading = "<h2 class=\"worker-strip__heading\">↗ Through other programs</h2>";
    let chip = |name: &str| {
        format!(
            "<li class=\"worker-strip__chip\"><span class=\"worker-chip\" data-worker=\"{name}\">"
        )
    };

    for workers in [
        vec![info("other-w", false), info("own-w", true)],
        vec![info("own-w", true), info("other-w", false)],
    ] {
        let data = overview::Overview {
            cards: Vec::new(),
            workers,
            broken: Vec::new(),
        };
        let html = board::page(&data).unwrap();
        let live = board::live(&data).unwrap();
        for page in [&html, &live] {
            assert!(page.contains(own_heading), "{page}");
            assert!(page.contains(other_heading), "{page}");
            assert!(page.find(own_heading).unwrap() < page.find(other_heading).unwrap());
            assert!(page.contains(&chip("own-w")) && page.contains(&chip("other-w")));
            assert!(page.contains("<span class=\"worker-state__word\">idle</span>"));
            assert!(!page.contains("worker-strip__legend"), "{page}");
            assert!(!page.contains("worker-tile__now\">No task"), "{page}");
            assert_eq!(page.matches("data-group=\"").count(), 2);
        }
    }

    let only_own = overview::Overview {
        cards: Vec::new(),
        workers: vec![info("own-w", true), info("own-2", true)],
        broken: Vec::new(),
    };
    let html = board::page(&only_own).unwrap();
    assert_eq!(html.matches(own_heading).count(), 1, "{html}");
    assert!(!html.contains(other_heading), "{html}");
    assert_eq!(html.matches(&chip("own-w")).count(), 1);
    assert_eq!(html.matches(&chip("own-2")).count(), 1);

    let only_other = overview::Overview {
        cards: Vec::new(),
        workers: vec![info("other-w", false)],
        broken: Vec::new(),
    };
    let html = board::page(&only_other).unwrap();
    assert_eq!(html.matches(other_heading).count(), 1, "{html}");
    assert!(!html.contains(own_heading), "{html}");
    assert!(html.contains(&chip("other-w")), "{html}");
}

#[test]
fn the_quiet_strip_line_says_why_no_worker_is_working() {
    let quiet = |data: &overview::Overview| board::page(data).unwrap();

    let mut held = card(302, queue::State::Queued);
    held.waits = Some(waits::Reason::Held(301, "src/x.rs".into()));
    let mut reviews = vec![card(301, queue::State::Review), held];
    for id in 303..305 {
        reviews.push(card(id, queue::State::Review));
    }
    let data = overview::Overview {
        cards: reviews.clone(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let reason =
        "<p class=\"worker-strip__quiet\">No worker is working: 3 results wait for your review</p>";
    assert!(quiet(&data).contains(reason), "{}", quiet(&data));
    assert!(board::live(&data).unwrap().contains(reason));

    let none = overview::Overview {
        cards: Vec::new(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let empty =
        "<p class=\"worker-strip__quiet\">No worker is working: No task is ready to start</p>";
    assert!(quiet(&none).contains(empty), "{}", quiet(&none));

    reviews.push(card(310, queue::State::Running));
    // A running task whose worker is not in the settings any more: no tile, and no reason.
    let unknown = overview::Overview {
        cards: reviews.clone(),
        workers: Vec::new(),
        broken: Vec::new(),
    };
    let bare = "<p class=\"worker-strip__quiet\">No worker is working</p>";
    assert!(quiet(&unknown).contains(bare), "{}", quiet(&unknown));

    let running = overview::Overview {
        cards: reviews,
        workers: vec![overview::WorkerInfo {
            name: "local-w".into(),
            local: true,
            effort: "default".into(),
            own_agent: true,
            reviews_only: false,
            state: "working",
            tasks: vec![310],
        }],
        broken: Vec::new(),
    };
    let html = quiet(&running);
    assert!(!html.contains("No worker is working"), "{html}");
    assert!(
        html.contains("<p class=\"worker-tile__now\">#310</p>"),
        "{html}"
    );
}

#[test]
fn the_strip_shows_each_workers_effort_next_to_its_tier() {
    let data = overview::Overview {
        cards: Vec::new(),
        broken: Vec::new(),
        workers: vec![
            overview::WorkerInfo {
                name: "thinking-w".into(),
                local: true,
                effort: "high".into(),
                own_agent: true,
                reviews_only: false,
                state: "working",
                tasks: vec![1],
            },
            overview::WorkerInfo {
                name: "plain-w".into(),
                local: false,
                effort: "default".into(),
                own_agent: false,
                reviews_only: false,
                state: "idle",
                tasks: Vec::new(),
            },
        ],
    };
    for html in [board::page(&data).unwrap(), board::live(&data).unwrap()] {
        assert!(
            html.contains("<span class=\"worker-chip__tier\">local</span><span class=\"worker-chip__effort\">effort: high</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"worker-chip__tier\">hosted</span><span class=\"worker-chip__effort\">effort: default</span>"),
            "{html}"
        );
    }
}

#[test]
fn an_off_worker_appears_in_the_closed_line_as_off() {
    let info = |name: &str, state: &'static str| overview::WorkerInfo {
        name: name.into(),
        local: true,
        effort: "default".into(),
        own_agent: true,
        reviews_only: false,
        state,
        tasks: Vec::new(),
    };
    let data = overview::Overview {
        cards: Vec::new(),
        workers: vec![info("idle-w", "idle"), info("off-w", "off")],
        broken: Vec::new(),
    };
    let summary =
        "<summary><span class=\"visually-hidden\">Other workers: </span>1 idle, 1 off</summary>";
    let html = board::page(&data).unwrap();
    let live = board::live(&data).unwrap();
    for page in [&html, &live] {
        assert!(page.contains(summary), "{page}");
        assert!(page.contains("data-worker=\"off-w\""), "{page}");
        assert!(page.contains("data-state=\"off\""), "{page}");
    }
}

#[test]
fn a_resting_worker_appears_in_the_closed_line_as_cooling_down() {
    let info = |name: &str, state: &'static str| overview::WorkerInfo {
        name: name.into(),
        local: true,
        effort: "default".into(),
        own_agent: true,
        reviews_only: false,
        state,
        tasks: Vec::new(),
    };
    let data = overview::Overview {
        cards: Vec::new(),
        workers: vec![
            info("idle-w", "idle"),
            info("resting-w", "cooling down"),
            info("off-w", "off"),
        ],
        broken: Vec::new(),
    };
    let summary = "<summary><span class=\"visually-hidden\">Other workers: </span>1 idle, 1 cooling down, 1 off</summary>";
    let html = board::page(&data).unwrap();
    let live = board::live(&data).unwrap();
    for page in [&html, &live] {
        assert!(page.contains(summary), "{page}");
        assert!(page.contains("data-worker=\"resting-w\""), "{page}");
        assert!(page.contains("data-state=\"cooling_down\""), "{page}");
        assert!(
            page.contains("<span class=\"worker-state__word\">cooling down</span>"),
            "{page}"
        );
    }
}

#[test]
fn broken_main_branches_are_shown_above_the_columns_on_page_and_live() {
    let mut data = fixture();
    let all = board::page(&data).unwrap();
    assert!(!all.contains("broken-base"));
    assert!(all.contains(&board::live(&data).unwrap()));

    data.broken = vec![
        "The main branch of demo-shop fails its checks at abcdef12: error: test failed".into(),
    ];
    let one = board::page(&data).unwrap();
    assert_eq!(one.matches("The main branch of ").count(), 1, "{one}");
    assert!(
        one.contains(
            "The main branch of demo-shop fails its checks at abcdef12: error: test failed"
        )
    );
    assert!(one.find("broken-base").unwrap() < one.find("data-column=\"proposed\"").unwrap());
    let live = board::live(&data).unwrap();
    assert!(live.contains("demo-shop fails its checks") && one.contains(&live));

    data.broken
        .push("The main branch of <repo> fails its checks at 9999aaaa: cargo test failed".into());
    let two = board::page(&data).unwrap();
    assert_eq!(two.matches("The main branch of ").count(), 2, "{two}");
    assert!(two.contains("&#60;repo&#62;") && !two.contains("<repo>"));
    let live = board::live(&data).unwrap();
    assert!(live.contains("&#60;repo&#62; fails its checks") && two.contains(&live));
}

/// Found by looking at 360 pixels: the page slid sideways into empty space, "Sign out" stood
/// outside the screen, and a tap on a column name moved the row of names out of sight.
#[test]
fn on_a_narrow_screen_the_page_stays_and_the_column_names_stay_in_sight() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let board = std::fs::read_to_string(dir.join("board.css")).unwrap();
    let layout = std::fs::read_to_string(dir.join("layout.css")).unwrap();
    assert!(board.contains(".board { position: relative; display: flex;"));
    let narrow = board.split("@media (max-width: 640px)").nth(1).unwrap();
    assert!(narrow.contains(".column-nav { position: sticky; top: 0;"));
    assert!(narrow.contains("scroll-margin-top"));
    let head = layout.split("@media (max-width: 640px)").nth(1).unwrap();
    assert!(head.contains("flex-wrap: wrap"), "{head}");
}
