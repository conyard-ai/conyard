//! Pure view model for one task card (docs/UI.md).

use crate::view::{parts, worker};
use conyard_engine::{overview, queue, waits};

/// Why a queued task waits and when it goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retry {
    pub why: String,
    /// Unix second for `data-unix`, so the clock can be localised.
    pub unix: i64,
    /// Time of day in UTC as HH:MM, for a page without JavaScript.
    pub clock: String,
}

/// The reviewer shown in a box like the author's while their code read is live or done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reader {
    pub name: String,
    pub mark: worker::Mark,
    pub local: bool,
    /// What the reviewer says about this card.
    pub said: String,
}

/// The look of a card in Code review: its dot, the line below its title and its reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewLook {
    pub key: &'static str,
    pub word: &'static str,
    pub live: bool,
    pub line: String,
    pub reader: Option<Reader>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardView {
    pub id: i64,
    pub priority: i64,
    pub goal: String,
    /// The goal split into plain text and code, for the card's title.
    pub goal_parts: Vec<Part>,
    /// The goal without its backticks, for the title and the hidden preview.
    pub goal_plain: String,
    pub project: String,
    pub issue: Option<u64>,
    pub state: &'static str,
    pub label: &'static str,
    pub tone: &'static str,
    pub worker: Option<String>,
    /// How the worker runs this task, filled from the workers of the overview.
    pub mark: Option<worker::Mark>,
    pub local: Option<bool>,
    pub chip_word: &'static str,
    pub working: bool,
    pub step: Option<String>,
    pub seconds: Option<u64>,
    pub elapsed: Option<String>,
    pub attempt: Option<i64>,
    pub reason: Option<String>,
    /// Safe link to the details of the first failed check, when there is one.
    pub reason_href: Option<String>,
    pub retry: Option<Retry>,
    /// One quiet line for a queued card's wait, from `waits::words`.
    pub waits: Option<String>,
    pub show_progress: bool,
    pub show_question: bool,
    pub show_review: bool,
    pub show_done: bool,
    /// Plain review sentence: "changes asked by NAME", "commented by NAME" or "approved by NAME".
    pub review_line: Option<String>,
    /// One short line for a task in review: whether its newest commit was code reviewed.
    pub code_review_line: Option<String>,
    /// True when the code review has not read the newest commit yet, for the amber colour.
    pub code_review_waiting: bool,
    /// Given by the board to cards in Code review, for their dot and line below the title.
    pub review_look: Option<ReviewLook>,
    /// The reviewer box, while the code is read or after the review, in any column.
    pub reader: Option<Reader>,
    pub checks_label: Option<String>,
    pub took_label: Option<String>,
    /// Full contract and recent history for the hidden hover preview.
    pub done_when: String,
    pub preview_time: String,
    pub preview_attempt: String,
    pub tokens_label: String,
    pub preview_steps: Vec<String>,
    pub flag_text: String,
    pub has_flags: bool,
    pub pull_request: Option<String>,
    pub changed_at: i64,
    pub pull_request_url: Option<String>,
    /// Text after `area:` of the first area label, if any.
    pub area: Option<String>,
    /// Encoded `/#area=NAME` address for the area tag, if any.
    pub area_href: Option<String>,
    /// At most two kinds to show after the area.
    pub kinds: Vec<String>,
    /// Kinds left out after the first two.
    pub more_kinds: usize,
}

/// Sorts issue labels for a card: the text after `area:` of the first such label
/// is the area, priorities P0 to P3 are left out because the card shows them
/// already, and every other label stays in its given order as a kind.
pub fn sort_labels(labels: &[String]) -> (Option<String>, Vec<String>) {
    let mut area = None;
    let mut area_seen = false;
    let mut kinds = Vec::new();
    for label in labels {
        if !area_seen && let Some(name) = label.strip_prefix("area:") {
            area_seen = true;
            area = Some(name.trim().to_string()).filter(|s| !s.is_empty());
            continue;
        }
        if matches!(label.as_str(), "P0" | "P1" | "P2" | "P3") {
            continue;
        }
        kinds.push(label.clone());
    }
    (area, kinds)
}

/// Percent-encodes an area name for a `/#area=NAME` link. Every byte outside
/// the unreserved set is encoded, so spaces, quotes, HTML and address syntax
/// survive the trip through the fragment and back through the browser.
fn area_href(area: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::from("/#area=");
    for b in area.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0xF) as usize] as char);
        }
    }
    out
}

/// One sentence for the card. The rest, often a long log, is on the task's page.
fn short(reason: &str) -> String {
    let line = reason.trim().lines().next().unwrap_or("").trim();
    if line.chars().count() <= 160 {
        return line.to_string();
    }
    let cut: String = line.chars().take(159).collect();
    format!("{}…", cut.trim_end())
}

/// One piece of a goal: plain text, or code that was between two backticks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub code: bool,
}

fn push_plain(parts: &mut Vec<Part>, text: &mut String) {
    if !text.is_empty() {
        parts.push(Part {
            text: std::mem::take(text),
            code: false,
        });
    }
}

/// Splits a goal into plain text and code. Text between two backticks on the
/// same line is code. A lone backtick, and an empty pair of two backticks in a
/// row, stay as plain text with their backticks.
pub fn split_goal(goal: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut rest = goal;
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        let line = after.split('\n').next().unwrap_or("");
        match line.find('`') {
            Some(close) if close > 0 => {
                text.push_str(&rest[..open]);
                push_plain(&mut parts, &mut text);
                parts.push(Part {
                    text: line[..close].to_string(),
                    code: true,
                });
                rest = &after[close + 1..];
            }
            Some(_) => {
                text.push_str(&rest[..open + 2]);
                rest = &after[1..];
            }
            None => {
                text.push_str(&rest[..open + 1]);
                rest = after;
            }
        }
    }
    text.push_str(rest);
    push_plain(&mut parts, &mut text);
    parts
}

/// The goal as plain words: the code parts without their backticks.
pub fn plain_goal(parts: &[Part]) -> String {
    parts.iter().map(|part| part.text.as_str()).collect()
}

/// Elapsed running time as "2m 14s".
pub fn format_time(seconds: u64) -> String {
    format!("{}m {:02}s", seconds / 60, seconds % 60)
}

/// Clock time of a postponement as "14:32" UTC.
fn retry_clock(unix: i64) -> String {
    let secs = unix.rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, (secs / 60) % 60)
}

/// Why a queued task waits and until when. Other states never wait for a time.
fn retry(card: &overview::Card) -> Option<Retry> {
    let unix = card
        .not_before
        .filter(|_| card.state == queue::State::Queued)?;
    Some(Retry {
        why: short(card.reason.as_deref().unwrap_or("Waiting")),
        unix,
        clock: retry_clock(unix),
    })
}

pub fn from_card(card: &overview::Card) -> CardView {
    use queue::State::*;
    let (chip_word, working) = match card.state {
        Running | Checking => ("working", true),
        Proposed => ("suggested", false),
        Queued => ("planned", false),
        NeedsYou => ("asked", false),
        _ => ("wrote this", false),
    };
    let pull_request = pr_number(&card.pull_request);
    let took_label = matches!(card.state, Review | Merged)
        .then(|| card.took.map(|s| format!("took {}", format_time(s))))
        .flatten();
    let flag_text = if card.flags.is_empty() {
        "no flags".to_string()
    } else if card.flags.len() == 1 {
        card.flags[0].clone()
    } else {
        format!("{} flags", card.flags.len())
    };
    let preview_time = if working {
        match card.seconds {
            Some(s) => format!("running {}", format_time(s)),
            None => "running".to_string(),
        }
    } else {
        match card.waiting {
            Some(s) => format!("waiting {}", format_time(s)),
            None => "waiting".to_string(),
        }
    };
    let preview_attempt = match card.attempt {
        Some(n) => format!("attempt {n}"),
        None => "no attempt yet".to_string(),
    };
    let tokens_label = if card.tokens_in == 0 && card.tokens_out == 0 {
        "no tokens yet".to_string()
    } else {
        format!(
            "{} tokens in · {} tokens out",
            card.tokens_in, card.tokens_out
        )
    };
    let goal_parts = split_goal(&card.goal);
    let goal_plain = plain_goal(&goal_parts);
    let (area, all_kinds) = sort_labels(&card.labels);
    let area_href = area.as_deref().map(area_href);
    let kinds = all_kinds.iter().take(2).cloned().collect();
    let more_kinds = all_kinds.len().saturating_sub(2);
    let retry = retry(card);
    let code_review = card.code_review;
    let code_review_line = code_review_line(card);
    let code_review_waiting =
        code_review == Some(queue::CodeReview::Waiting) && code_review_line.is_some();
    // A postponed card keeps its own line with the reason and time.
    let waits = (card.state == queue::State::Queued && retry.is_none())
        .then(|| card.waits.as_ref().and_then(waits::words))
        .flatten();
    CardView {
        id: card.id,
        priority: card.priority,
        goal: card.goal.clone(),
        goal_parts,
        goal_plain,
        project: card.project.clone(),
        issue: card.issue,
        state: card.state.name(),
        label: parts::state_label(card.state),
        tone: parts::state_tone(card.state),
        worker: card.worker.clone(),
        mark: None,
        local: card.local,
        chip_word,
        working,
        step: card.step.clone(),
        seconds: card.seconds,
        elapsed: card.seconds.map(format_time),
        attempt: card.attempt,
        reason: card.reason.as_deref().map(short),
        reason_href: None,
        retry,
        waits,
        show_progress: working,
        show_question: card.state == NeedsYou,
        show_review: card.state == Review,
        show_done: card.state == Merged,
        review_line: review_line(card),
        code_review_line,
        code_review_waiting,
        review_look: None,
        reader: None,
        checks_label: card.checks.map(|n| format!("{n} tests passed")),
        took_label,
        done_when: card.done_when.clone(),
        preview_time,
        preview_attempt,
        tokens_label,
        preview_steps: card.recent_steps.clone(),
        flag_text,
        has_flags: !card.flags.is_empty(),
        pull_request,
        changed_at: card.changed_at,
        pull_request_url: github(&card.pull_request),
        area,
        area_href,
        kinds,
        more_kinds,
    }
}

/// The view of a pull request whose GitHub checks failed: it stands in Needs you.
pub fn from_failed(card: &overview::Card, words: String, reason_href: Option<String>) -> CardView {
    let mut needs = card.clone();
    needs.state = queue::State::NeedsYou;
    let mut view = from_card(&needs);
    view.reason = Some(words);
    view.reason_href = reason_href;
    view
}

/// Names the reviewer in words so the review never depends on colour alone.
fn review_line(card: &overview::Card) -> Option<String> {
    if card.state != queue::State::Review {
        return None;
    }
    let review = card.review?;
    let said = review.name();
    let phrase = match review {
        queue::Review::Changes => "changes asked by",
        queue::Review::Commented => "commented by",
        queue::Review::Approved => "approved by",
    };
    let login = card
        .reviewers
        .iter()
        .find(|r| r.said == said && !r.login.trim().is_empty())?
        .login
        .as_str();
    Some(format!("{phrase} {login}"))
}

/// One short line saying whether the code review read the newest commit of the pull request.
fn code_review_line(card: &overview::Card) -> Option<String> {
    if card.state != queue::State::Review {
        return None;
    }
    match card.code_review? {
        // A card in Code review shows its look instead (board.rs), so this line is for the rest.
        queue::CodeReview::Waiting => Some("code not reviewed".into()),
        queue::CodeReview::Read(None) => Some("code reviewed".into()),
        queue::CodeReview::Read(Some(1)) => Some("code reviewed, 1 finding".into()),
        queue::CodeReview::Read(Some(n)) => Some(format!("code reviewed, {n} findings")),
    }
}

/// The only outside address a page may link to. Nothing is loaded from it.
fn github(url: &Option<String>) -> Option<String> {
    let url = url.as_deref()?;
    url.starts_with("https://github.com/").then(|| url.into())
}

/// The number at the end of a pull request's address.
pub(super) fn pr_number(url: &Option<String>) -> Option<String> {
    url.as_deref()?
        .split('/')
        .rev()
        .find(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(state: queue::State) -> overview::Card {
        overview::Card {
            id: 42,
            goal: "Fix cart tax rounding".into(),
            done_when: "three-item totals match".into(),
            priority: 0,
            project: "demo-shop".into(),
            issue: Some(126),
            state,
            reason: None,
            not_before: None,
            worker: Some("local-w".into()),
            local: Some(true),
            seconds: None,
            waiting: Some(80),
            attempt: None,
            step: None,
            recent_steps: Vec::new(),
            checks: None,
            took: None,
            tokens_in: 0,
            tokens_out: 0,
            flags: Vec::new(),
            pull_request: None,
            changed_at: 100,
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
    fn labels_keep_the_first_area_and_drop_priorities() {
        let labels: Vec<String> = ["bug", "P1", "area: web", "ui", "area: api", "P0", "checks"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            sort_labels(&labels),
            (
                Some("web".into()),
                vec![
                    "bug".into(),
                    "ui".into(),
                    "area: api".into(),
                    "checks".into()
                ]
            )
        );
        assert_eq!(sort_labels(&[]), (None, Vec::new()));
    }

    #[test]
    fn a_long_reason_becomes_one_sentence() {
        assert_eq!(
            short("the checks fail.\ntest a ... ok\ntest b"),
            "the checks fail."
        );
        let long = short(&"word ".repeat(100));
        assert!(long.chars().count() <= 160 && long.ends_with('…'));
    }

    #[test]
    fn times_are_short_and_padded() {
        assert_eq!(format_time(0), "0m 00s");
        assert_eq!(format_time(134), "2m 14s");
        assert_eq!(format_time(3605), "60m 05s");
    }

    #[test]
    fn a_queued_card_shares_the_wait_line_and_a_running_one_has_none() {
        let mut c = card(queue::State::Queued);
        c.waits = Some(waits::Reason::Held(70, "assets/board.css".into()));
        assert_eq!(
            from_card(&c).waits.as_deref(),
            Some("waits for #70 (board.css)")
        );
        c.not_before = Some(14 * 3600);
        assert_eq!(from_card(&c).waits, None);
        assert!(from_card(&c).retry.is_some());
        let mut running = card(queue::State::Running);
        running.waits = c.waits.clone();
        assert_eq!(from_card(&running).waits, None);
    }

    #[test]
    fn a_running_card_keeps_step_time_and_turn() {
        let mut c = card(queue::State::Running);
        c.seconds = Some(134);
        c.attempt = Some(2);
        c.step = Some("edit src/work.rs".into());
        c.recent_steps = vec!["read src/a.rs".into(), "edit src/work.rs".into()];
        c.tokens_in = 12;
        c.tokens_out = 34;
        let view = from_card(&c);
        assert!(view.show_progress && view.working);
        assert_eq!(view.elapsed.as_deref(), Some("2m 14s"));
        assert_eq!(
            (view.attempt, view.step.as_deref()),
            (Some(2), Some("edit src/work.rs"))
        );
        assert_eq!(view.chip_word, "working");
        assert_eq!(view.state, "running");
        assert_eq!(view.preview_time, "running 2m 14s");
        assert_eq!(view.preview_attempt, "attempt 2");
        assert_eq!(view.tokens_label, "12 tokens in · 34 tokens out");
        assert_eq!(view.preview_steps.len(), 2);
    }

    #[test]
    fn a_waiting_card_previews_its_waiting_time_and_contract() {
        let view = from_card(&card(queue::State::Queued));
        assert_eq!(view.preview_time, "waiting 1m 20s");
        assert_eq!(view.done_when, "three-item totals match");
        assert_eq!(view.preview_attempt, "no attempt yet");
        assert_eq!(view.tokens_label, "no tokens yet");
    }

    #[test]
    fn a_review_card_shows_the_pull_request_number_and_flags() {
        let mut c = card(queue::State::Review);
        c.checks = Some(24);
        c.flags = vec!["deleted lines".into()];
        c.pull_request = Some("https://github.com/o/r/pull/404".into());
        let view = from_card(&c);
        assert!(view.show_review && !view.show_progress);
        assert_eq!(view.pull_request.as_deref(), Some("404"));
        assert_eq!(view.checks_label.as_deref(), Some("24 tests passed"));
        assert_eq!(view.flag_text, "deleted lines");
        assert!(view.has_flags);
        assert_eq!(from_card(&card(queue::State::Review)).flag_text, "no flags");
    }

    #[test]
    fn review_and_done_cards_format_the_run_duration() {
        for state in [queue::State::Review, queue::State::Merged] {
            let mut c = card(state);
            c.took = Some(250);
            assert_eq!(from_card(&c).took_label.as_deref(), Some("took 4m 10s"));
            assert_eq!(from_card(&card(state)).took_label, None);
        }
        let mut running = card(queue::State::Running);
        running.took = Some(250);
        assert_eq!(from_card(&running).took_label, None);
    }

    #[test]
    fn a_review_card_names_who_said_what_in_plain_words() {
        let mut c = card(queue::State::Review);
        c.reviewers = vec![
            queue::Reviewer {
                login: "<b>bob</b>".into(),
                said: "changes".into(),
            },
            queue::Reviewer {
                login: "alice".into(),
                said: "approved".into(),
            },
        ];
        c.review = Some(queue::Review::Changes);
        assert_eq!(
            from_card(&c).review_line.as_deref(),
            Some("changes asked by <b>bob</b>")
        );
        c.review = Some(queue::Review::Approved);
        assert_eq!(
            from_card(&c).review_line.as_deref(),
            Some("approved by alice")
        );
        c.review = Some(queue::Review::Commented);
        c.reviewers = vec![queue::Reviewer {
            login: "carol".into(),
            said: "commented".into(),
        }];
        assert_eq!(
            from_card(&c).review_line.as_deref(),
            Some("commented by carol")
        );
        assert_eq!(from_card(&card(queue::State::Review)).review_line, None);
        assert_eq!(from_card(&card(queue::State::Merged)).review_line, None);
    }

    #[test]
    fn a_review_card_says_whether_its_newest_commit_was_code_reviewed() {
        let mut c = card(queue::State::Review);
        c.pull_request = Some("https://github.com/o/r/pull/404".into());
        c.code_review = Some(queue::CodeReview::Waiting);
        let view = from_card(&c);
        assert_eq!(view.code_review_line.as_deref(), Some("code not reviewed"));
        assert!(view.code_review_waiting);

        c.code_review = Some(queue::CodeReview::Read(None));
        let view = from_card(&c);
        assert_eq!(view.code_review_line.as_deref(), Some("code reviewed"));
        assert!(!view.code_review_waiting);

        c.code_review = Some(queue::CodeReview::Read(Some(1)));
        assert_eq!(
            from_card(&c).code_review_line.as_deref(),
            Some("code reviewed, 1 finding")
        );

        c.code_review = Some(queue::CodeReview::Read(Some(2)));
        assert_eq!(
            from_card(&c).code_review_line.as_deref(),
            Some("code reviewed, 2 findings")
        );

        c.code_review = None;
        assert_eq!(from_card(&c).code_review_line, None);

        c.code_review = Some(queue::CodeReview::Waiting);
        for state in [queue::State::Merged, queue::State::Rejected] {
            c.pull_request = Some("https://github.com/o/r/pull/404".into());
            c.state = state;
            assert_eq!(from_card(&c).code_review_line, None);
            assert!(!from_card(&c).code_review_waiting);
        }
    }

    #[test]
    fn a_reading_card_keeps_the_plain_line_here() {
        // Who reads a card in Code review is named by its look on the board (ui_reading.rs).
        let mut c = card(queue::State::Review);
        c.code_review = Some(queue::CodeReview::Waiting);
        c.reading = Some(("alice".into(), 150));
        let view = from_card(&c);
        assert_eq!(view.code_review_line.as_deref(), Some("code not reviewed"));
        assert!(view.code_review_waiting);
    }
}
