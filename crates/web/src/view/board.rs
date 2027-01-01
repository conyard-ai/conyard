//! The columns of the board (#123, #127). Pure functions from Overview to view models.

use crate::view::{
    build,
    card::{self, CardView},
    worker::{self, Strip},
};
use askama::Template;
use conyard_engine::{
    ci::Ci,
    overview::{self, Held},
    queue,
};
use std::collections::HashMap;

/// Done stays short, so old merged work does not push the board down.
pub const DONE_LIMIT: usize = 20;
/// The newest Done cards stay visible; anything older folds into `older`.
pub const DONE_VISIBLE: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub key: &'static str,
    pub title: &'static str,
    pub subtitle: String,
    pub locked: bool,
    pub empty: &'static str,
    pub cards: Vec<CardView>,
    /// Done keeps its newest cards in `cards` and folds older ones here.
    /// Empty for every column except Done.
    pub older: Vec<CardView>,
    /// The number in the column head: all cards here, or every merged task for Done.
    pub total: usize,
    /// What is not shown as a card here: archived merged, rejected and cancelled tasks.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub columns: Vec<Column>,
    pub active: usize,
    pub needs_you: usize,
    pub review: usize,
    /// Amber notices for main branches that fail their checks.
    pub broken: Vec<String>,
}

/// Eight columns in the order of docs/UI.md.
pub fn board(data: &overview::Overview) -> Board {
    let marks: HashMap<&str, worker::Mark> = data
        .workers
        .iter()
        .map(|w| (w.name.as_str(), worker::mark(w.own_agent, w.reviews_only)))
        .collect();
    let mut proposed = Vec::new();
    let mut queued = Vec::new();
    let mut active = Vec::new();
    let mut needs_you = Vec::new();
    let mut code_review = Vec::new();
    let mut review = Vec::new();
    let mut approved = Vec::new();
    let mut merged = Vec::new();
    let reviewers: Vec<_> = data
        .workers
        .iter()
        .filter(|w| w.reviews_only && w.state != "off")
        .collect();
    let resting = !reviewers.is_empty() && reviewers.iter().all(|w| w.state == "cooling down");
    for c in &data.cards {
        let held = data.held(c);
        let mut view = card::from_card(c);
        view.mark = c
            .worker
            .as_deref()
            .and_then(|name| marks.get(name).copied());
        view.reader = c
            .read_by
            .as_deref()
            .and_then(|name| reader_box(data, name, read_words(c.code_review)));
        match c.state {
            queue::State::Proposed => proposed.push(view),
            queue::State::Queued => queued.push(view),
            queue::State::Running | queue::State::Checking => active.push(view),
            queue::State::NeedsYou => needs_you.push(view),
            queue::State::Review => match held {
                Some(Held::Failed(words)) => {
                    view = CardView {
                        mark: view.mark,
                        reader: view.reader,
                        ..card::from_failed(c, words, failed_link(c))
                    };
                    needs_you.push(view)
                }
                Some(Held::Waits(words)) => {
                    if data.waits_for_code_review(c) {
                        set_code_review_look(&mut view, c, data, resting);
                    } else {
                        view.code_review_line = None;
                        view.code_review_waiting = false;
                        view.review_look = Some(card::ReviewLook {
                            key: "wait",
                            word: "Waits",
                            live: false,
                            line: words,
                            reader: None,
                        });
                    }
                    code_review.push(view)
                }
                None if c.review == Some(queue::Review::Approved) => approved.push(view),
                None if data.waits_for_code_review(c) => {
                    set_code_review_look(&mut view, c, data, resting);
                    code_review.push(view)
                }
                None => {
                    if c.pull_request.is_some()
                        && c.ci.as_ref().is_some_and(|seen| seen.said == Ci::Nothing)
                    {
                        view.waits = Some("no checks on GitHub".into());
                    }
                    review.push(view)
                }
            },
            queue::State::Merged => merged.push(view),
            queue::State::Rejected | queue::State::Cancelled => {}
        }
    }
    let by_order = |list: &mut Vec<CardView>| list.sort_by_key(|c| (c.priority, c.id));
    for list in [
        &mut proposed,
        &mut queued,
        &mut active,
        &mut needs_you,
        &mut review,
        &mut approved,
    ] {
        by_order(list);
    }
    // Cards being read come first; the rest follow their pull request number, lowest first.
    code_review.sort_by_key(|c| {
        (
            !c.review_look.as_ref().is_some_and(|l| l.key == "read"),
            c.pull_request
                .as_deref()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(u64::MAX),
            c.priority,
            c.id,
        )
    });
    let reading = code_review
        .iter()
        .filter(|c| c.review_look.as_ref().is_some_and(|l| l.key == "read"))
        .count();
    let waiting = code_review.len() - reading;
    // Number and word stay on one line, so a narrow head breaks only between the two counts.
    let count = |n: usize, word: &str| (n > 0).then(|| format!("{n}\u{a0}{word}"));
    let code_subtitle = [count(reading, "reading"), count(waiting, "waiting")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    // Done is newest first: the newest DONE_VISIBLE stay in cards, the rest fold.
    merged.sort_by(|a, b| {
        b.changed_at
            .cmp(&a.changed_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    let merged_total = merged.len();
    merged.truncate(DONE_LIMIT);
    let done_older = merged.split_off(DONE_VISIBLE.min(merged.len()));
    let archived = merged_total - merged.len() - done_older.len();
    let rejected = data
        .cards
        .iter()
        .filter(|c| c.state == queue::State::Rejected)
        .count();
    let cancelled = data
        .cards
        .iter()
        .filter(|c| c.state == queue::State::Cancelled)
        .count();
    let mut notes = Vec::new();
    if archived > 0 {
        notes.push(format!("{archived} more in the archive"));
    }
    if rejected + cancelled > 0 {
        notes.push(format!(
            "{rejected} rejected · {cancelled} cancelled folded away"
        ));
    }
    let note = (!notes.is_empty()).then(|| notes.join(" · "));
    let proposed_total = proposed.len();
    let queued_total = queued.len();
    let approved_total = approved.len();
    let columns = vec![
        Column {
            key: "proposed",
            title: "Proposed",
            subtitle: "suggested".into(),
            locked: false,
            empty: "No proposed work",
            cards: proposed,
            older: Vec::new(),
            total: proposed_total,
            note: None,
        },
        Column {
            key: "queued",
            title: "Queued",
            subtitle: "priority".into(),
            locked: false,
            empty: "No tasks in this column",
            cards: queued,
            older: Vec::new(),
            total: queued_total,
            note: None,
        },
        Column {
            key: "progress",
            title: "In progress",
            subtitle: "live".into(),
            locked: true,
            empty: "Nothing running",
            cards: active.clone(),
            older: Vec::new(),
            total: active.len(),
            note: None,
        },
        Column {
            key: "needs",
            title: "Needs you",
            subtitle: "question".into(),
            locked: false,
            empty: "Nothing needs you — all clear",
            cards: needs_you.clone(),
            older: Vec::new(),
            total: needs_you.len(),
            note: None,
        },
        Column {
            key: "code-review",
            title: "Code review",
            subtitle: code_subtitle,
            locked: true,
            empty: "No code waits for a review",
            total: code_review.len(),
            cards: code_review,
            older: Vec::new(),
            note: None,
        },
        Column {
            key: "review",
            title: "Ready for you",
            subtitle: "proof".into(),
            locked: true,
            empty: "No pull requests to review",
            cards: review.clone(),
            older: Vec::new(),
            total: review.len(),
            note: None,
        },
        Column {
            key: "approved",
            title: "Approved",
            subtitle: "ready to merge".into(),
            locked: true,
            empty: "No approved pull requests yet",
            cards: approved,
            older: Vec::new(),
            total: approved_total,
            note: None,
        },
        Column {
            key: "done",
            title: "Done",
            subtitle: "merged".into(),
            locked: true,
            empty: "No merged tasks yet",
            cards: merged,
            older: done_older,
            total: merged_total,
            note,
        },
    ];
    Board {
        columns,
        active: active.len(),
        needs_you: needs_you.len(),
        review: review.len(),
        broken: data.broken.clone(),
    }
}

/// The words in the reviewer box after a reading.
fn read_words(review: Option<queue::CodeReview>) -> String {
    match review {
        Some(queue::CodeReview::Read(Some(0))) => "read this, no findings".into(),
        Some(queue::CodeReview::Read(Some(1))) => "read this, 1 finding".into(),
        Some(queue::CodeReview::Read(Some(n))) => format!("read this, {n} findings"),
        _ => "read a part of this".into(),
    }
}

/// Finds the worker by name and builds its box, while reading or after the review.
fn reader_box(data: &overview::Overview, name: &str, said: String) -> Option<card::Reader> {
    data.workers
        .iter()
        .find(|w| w.name == name)
        .map(|w| card::Reader {
            name: w.name.clone(),
            mark: worker::mark(w.own_agent, w.reviews_only),
            local: w.local,
            said,
        })
}

/// The look of a code review card: READ when a reviewer reads the code, WAITS otherwise.
fn review_look(
    card: &overview::Card,
    data: &overview::Overview,
    resting: bool,
) -> card::ReviewLook {
    let now = card.changed_at + card.waiting.unwrap_or(0) as i64;
    if let Some((name, since)) = &card.reading {
        let mins = u64::try_from(now.saturating_sub(*since)).unwrap_or(0) / 60;
        let line = if mins == 0 {
            format!("{name} reads the code, less than a minute")
        } else {
            format!("{name} reads the code, {mins} min")
        };
        let reader = reader_box(data, name, "reads this".into());
        return card::ReviewLook {
            key: "read",
            word: "Reading",
            live: true,
            line,
            reader,
        };
    }
    let line = if resting {
        "Waits, the reviewer rests".to_string()
    } else {
        let mins = card.waiting.unwrap_or(0) / 60;
        if mins == 0 {
            "Waits for a reviewer, less than a minute".to_string()
        } else {
            format!("Waits for a reviewer, {mins} min")
        }
    };
    card::ReviewLook {
        key: "wait",
        word: "Waits",
        live: false,
        line,
        reader: None,
    }
}

/// Give a card in Code review its look from the code review that is live or waiting.
fn set_code_review_look(
    view: &mut CardView,
    c: &overview::Card,
    data: &overview::Overview,
    resting: bool,
) {
    view.code_review_line = None;
    view.code_review_waiting = false;
    let look = review_look(c, data, resting);
    view.reader = look.reader.clone();
    view.review_look = Some(look);
}

/// Safe link to the first failed check, when GitHub gave one.
fn failed_link(c: &overview::Card) -> Option<String> {
    match &c.ci.as_ref()?.said {
        Ci::Failed(checks) => checks
            .first()
            .and_then(|check| check.link.as_deref())
            .filter(|link| link.starts_with("https://"))
            .map(str::to_string),
        _ => None,
    }
}

#[derive(Template)]
#[template(path = "board.html")]
struct Page<'a> {
    board: &'a Board,
    strip: &'a Strip<'a>,
    build: &'static str,
}

#[derive(Template)]
#[template(path = "parts/live.html")]
struct Live<'a> {
    board: &'a Board,
    strip: &'a Strip<'a>,
    build: &'static str,
}

/// The plain text for every task a worker does now: `#57 router`, `#58`, and so on.
fn task_line(tasks: &[i64], areas: &HashMap<i64, String>) -> String {
    if tasks.is_empty() {
        return "No task".into();
    }
    tasks
        .iter()
        .map(|id| match areas.get(id) {
            Some(area) => format!("#{id} {area}"),
            None => format!("#{id}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a reviews-only worker reads now: the card read for the longest time (#991).
fn reading_line(data: &overview::Overview, w: &overview::WorkerInfo) -> Option<String> {
    if !w.reviews_only {
        return None;
    }
    let reads: Vec<(&overview::Card, i64)> = data
        .cards
        .iter()
        .filter_map(|c| match &c.reading {
            Some((by, since)) if *by == w.name => Some((c, *since)),
            _ => None,
        })
        .collect();
    let &(card, since) = reads.iter().min_by_key(|(_, since)| *since)?;
    // The same clock as the card: its last change plus its waiting time.
    let now = card.changed_at + card.waiting.unwrap_or(0) as i64;
    let mins = u64::try_from(now.saturating_sub(since)).unwrap_or(0) / 60;
    let what = match card::pr_number(&card.pull_request) {
        Some(pr) => format!("PR #{pr}"),
        None => format!("task {}", card.id),
    };
    let time = match mins {
        0 => "less than a minute".to_string(),
        m => format!("{m} min"),
    };
    let more = match reads.len() - 1 {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    Some(format!("reads {what}, {time}{more}"))
}

/// What each worker does now, in the order of the settings.
fn current(data: &overview::Overview) -> Vec<String> {
    let areas: HashMap<i64, String> = data
        .cards
        .iter()
        .filter_map(|c| card::sort_labels(&c.labels).0.map(|area| (c.id, area)))
        .collect();
    data.workers
        .iter()
        .map(|w| reading_line(data, w).unwrap_or_else(|| task_line(&w.tasks, &areas)))
        .collect()
}

fn strip_of<'a>(data: &'a overview::Overview, current: &'a [String]) -> Strip<'a> {
    let state = |w: &overview::WorkerInfo| match w.state {
        // A reviewer that reads a card is really working, even when it is off.
        _ if reading_line(data, w).is_some() => worker::State::Working,
        "working" => worker::State::Working,
        "off" => worker::State::Off,
        "cooling down" => worker::State::CoolingDown,
        _ => worker::State::Idle,
    };
    let tiles = data.workers.iter().zip(current);
    let mut strip = worker::strip(
        tiles
            .map(|(w, now)| {
                worker::worker_with_effort(
                    &w.name,
                    w.local,
                    &w.effort,
                    w.own_agent,
                    w.reviews_only,
                    state(w),
                    now,
                )
            })
            .collect(),
    );
    strip.idle = overview::idle_line(&data.cards);
    strip
}

/// The whole board page, for a normal browser load.
pub fn page(data: &overview::Overview) -> Result<String, String> {
    let (board, now) = (&board(data), current(data));
    let strip = &strip_of(data, &now);
    Page {
        board,
        strip,
        build: build::build(),
    }
    .render()
    .map_err(|e| format!("cannot render the board: {e}"))
}

/// The head counts, strip and columns inside `#live`, for a live update.
pub fn live(data: &overview::Overview) -> Result<String, String> {
    let (board, now) = (&board(data), current(data));
    let strip = &strip_of(data, &now);
    Live {
        board,
        strip,
        build: build::build(),
    }
    .render()
    .map_err(|e| format!("cannot render the live board: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: i64, state: queue::State, priority: i64, changed_at: i64) -> overview::Card {
        overview::Card {
            id,
            goal: format!("Goal {id}"),
            done_when: "checks pass".into(),
            priority,
            project: "demo-shop".into(),
            issue: None,
            state,
            reason: None,
            not_before: None,
            worker: Some("w".into()),
            local: Some(true),
            seconds: None,
            waiting: Some(10),
            attempt: None,
            step: None,
            recent_steps: Vec::new(),
            took: None,
            checks: None,
            tokens_in: 0,
            tokens_out: 0,
            flags: Vec::new(),
            pull_request: None,
            changed_at,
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

    #[test]
    fn eight_columns_follow_docs_order() {
        let view = board(&overview::Overview {
            cards: Vec::new(),
            workers: Vec::new(),
            broken: Vec::new(),
        });
        let keys: Vec<_> = view.columns.iter().map(|c| c.key).collect();
        assert_eq!(
            keys,
            [
                "proposed",
                "queued",
                "progress",
                "needs",
                "code-review",
                "review",
                "approved",
                "done"
            ]
        );
        assert!(view.columns[3].empty.contains("Nothing needs you"));
        assert_eq!(view.columns[6].title, "Approved");
        assert_eq!(view.columns[6].subtitle, "ready to merge");
    }

    #[test]
    fn priority_orders_columns_and_done_shows_newest_twenty() {
        let mut cards = vec![
            card(1, queue::State::Queued, 2, 10),
            card(2, queue::State::Queued, 0, 10),
            card(3, queue::State::Queued, 2, 10),
            card(4, queue::State::Rejected, 0, 100),
            card(5, queue::State::Cancelled, 0, 100),
        ];
        for id in 10..35 {
            cards.push(card(id, queue::State::Merged, 1, id * 10));
        }
        let view = board(&overview::Overview {
            cards,
            workers: Vec::new(),
            broken: Vec::new(),
        });
        let ids = |key: &str, older: bool| {
            let col = view.columns.iter().find(|c| c.key == key).unwrap();
            let list = if older { &col.older } else { &col.cards };
            list.iter().map(|c| c.id).collect::<Vec<_>>()
        };
        assert_eq!(ids("queued", false), [2, 1, 3]);
        assert!(ids("queued", true).is_empty());
        assert_eq!(ids("done", false), (30..35).rev().collect::<Vec<_>>());
        assert_eq!(ids("done", true), (15..30).rev().collect::<Vec<_>>());
        assert_eq!(
            ids("done", false).len() + ids("done", true).len(),
            DONE_LIMIT
        );
        assert!(
            view.columns[7]
                .note
                .as_deref()
                .unwrap()
                .contains("1 rejected · 1 cancelled")
        );
        for list in [ids("done", false), ids("done", true)] {
            assert!(!list.contains(&4) && !list.contains(&5));
        }
    }

    #[test]
    fn approval_moves_a_card_to_approved_but_changes_asked_stays_in_review() {
        let mut ok = card(1, queue::State::Review, 1, 10);
        ok.review = Some(queue::Review::Approved);
        ok.reviewers = vec![queue::Reviewer {
            login: "alice".into(),
            said: "approved".into(),
        }];
        let mut changes = card(2, queue::State::Review, 0, 10);
        changes.review = Some(queue::Review::Changes);
        changes.reviewers = vec![queue::Reviewer {
            login: "bob".into(),
            said: "changes".into(),
        }];
        let view = board(&overview::Overview {
            cards: vec![ok, changes],
            workers: Vec::new(),
            broken: Vec::new(),
        });
        let column = |key: &str| {
            view.columns
                .iter()
                .find(|c| c.key == key)
                .unwrap()
                .cards
                .clone()
        };
        assert_eq!(
            column("approved").iter().map(|c| c.id).collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(
            column("review").iter().map(|c| c.id).collect::<Vec<_>>(),
            [2]
        );
        assert_eq!(view.review, 1);
        assert_eq!(
            column("review")[0].review_line.as_deref(),
            Some("changes asked by bob")
        );
        assert_eq!(
            column("approved")[0].review_line.as_deref(),
            Some("approved by alice")
        );
    }

    #[test]
    fn the_strip_names_every_task_a_worker_does() {
        let areas = HashMap::from([(8, "router".into())]);
        assert_eq!(task_line(&[], &areas), "No task");
        assert_eq!(task_line(&[8], &areas), "#8 router");
        assert_eq!(task_line(&[9], &areas), "#9");
        assert_eq!(task_line(&[8, 9], &areas), "#8 router, #9");
        assert_eq!(task_line(&[8, 9, 10], &areas), "#8 router, #9, #10");
    }

    #[test]
    fn the_strip_maps_a_resting_worker_to_cooling_down() {
        let data = overview::Overview {
            cards: Vec::new(),
            workers: vec![overview::WorkerInfo {
                name: "w".into(),
                local: false,
                effort: "default".into(),
                own_agent: false,
                reviews_only: false,
                state: "cooling down",
                tasks: Vec::new(),
            }],
            broken: Vec::new(),
        };
        let current = current(&data);
        let strip = strip_of(&data, &current);
        assert_eq!(strip.summary, "1 cooling down");
        assert_eq!(strip.groups[0].chips[0].key, "cooling_down");
    }

    fn reviewer(reviews_only: bool) -> overview::WorkerInfo {
        overview::WorkerInfo {
            name: "r".into(),
            local: false,
            effort: "default".into(),
            own_agent: false,
            reviews_only,
            state: "idle",
            tasks: Vec::new(),
        }
    }

    fn ids(view: &Board, key: &str) -> Vec<i64> {
        view.columns
            .iter()
            .find(|c| c.key == key)
            .unwrap()
            .cards
            .iter()
            .map(|c| c.id)
            .collect()
    }

    #[test]
    fn waiting_with_a_reviewer_goes_to_code_review_but_approved_stays() {
        let mut waiting = card(1, queue::State::Review, 1, 10);
        waiting.code_review = Some(queue::CodeReview::Waiting);
        let mut approved = card(2, queue::State::Review, 1, 10);
        approved.review = Some(queue::Review::Approved);
        approved.code_review = Some(queue::CodeReview::Waiting);
        let view = board(&overview::Overview {
            cards: vec![waiting, approved],
            workers: vec![reviewer(true)],
            broken: Vec::new(),
        });
        assert_eq!(ids(&view, "code-review"), [1]);
        assert_eq!(ids(&view, "review"), Vec::<i64>::new());
        assert_eq!(ids(&view, "approved"), [2]);
        assert_eq!(view.review, 0);
    }

    #[test]
    fn waiting_without_a_reviewer_or_a_fact_stays_in_review() {
        let mut waiting = card(1, queue::State::Review, 1, 10);
        waiting.code_review = Some(queue::CodeReview::Waiting);
        let unknown = card(2, queue::State::Review, 1, 10);
        let mut off = reviewer(true);
        off.state = "off";
        for workers in [vec![reviewer(false)], vec![off]] {
            let view = board(&overview::Overview {
                cards: vec![waiting.clone(), unknown.clone()],
                workers,
                broken: Vec::new(),
            });
            assert_eq!(ids(&view, "code-review"), Vec::<i64>::new());
            assert_eq!(ids(&view, "review"), [1, 2]);
            assert_eq!(view.review, 2);
        }
    }

    #[test]
    fn read_with_findings_goes_to_review_and_a_new_commit_brings_it_back() {
        let mut c = card(1, queue::State::Review, 1, 10);
        c.code_review = Some(queue::CodeReview::Read(Some(2)));
        let data = overview::Overview {
            cards: vec![c],
            workers: vec![reviewer(true)],
            broken: Vec::new(),
        };
        let read = board(&data);
        assert_eq!(ids(&read, "review"), [1]);
        assert_eq!(ids(&read, "code-review"), Vec::<i64>::new());

        let mut changed = data;
        changed.cards[0].code_review = Some(queue::CodeReview::Waiting);
        let fresh = board(&changed);
        assert_eq!(ids(&fresh, "code-review"), [1]);
        assert_eq!(ids(&fresh, "review"), Vec::<i64>::new());
    }
}
