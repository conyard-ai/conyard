//! Render tests for the worker chip and strip (docs/UI.md).

use askama::Template;
use conyard_web::view::worker::{self, Chip, Strip};
use std::{fs, path::Path};

const STRIP_CSS: &str = "assets/strip.css";
const TOKENS_CSS: &str = "assets/tokens.css";

#[derive(Template)]
#[template(path = "parts/worker.html")]
struct ChipView<'a> {
    chip: Chip<'a>,
}

#[derive(Template)]
#[template(path = "parts/strip.html")]
struct StripView<'a> {
    strip: Strip<'a>,
}

/// Two own and three other workers: one working of each kind, plus idle, off and cooling down.
fn workers() -> Vec<worker::Worker<'static>> {
    [
        (
            "local-w",
            true,
            true,
            worker::State::Working,
            "Task #311 running",
        ),
        (
            "hosted-w",
            false,
            false,
            worker::State::Working,
            "Task #313 checking",
        ),
        ("hosted-3", false, false, worker::State::Idle, "No task"),
        ("local-2", true, true, worker::State::Off, "off · no slot"),
        (
            "hosted-2",
            false,
            false,
            worker::State::CoolingDown,
            "52% window",
        ),
    ]
    .iter()
    .map(|(name, local, own_agent, state, current)| {
        worker::worker(name, *local, *own_agent, false, *state, current)
    })
    .collect()
}

/// Render the strip for the given workers.
fn strip_html(workers: Vec<worker::Worker<'static>>) -> String {
    StripView {
        strip: worker::strip(workers),
    }
    .render()
    .unwrap()
}

fn css(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

fn tiles(html: &str) -> Vec<&str> {
    html.split("<div class=\"worker-tile\">")
        .skip(1)
        .map(|s| s.split_once("</div>").unwrap().0)
        .collect()
}

/// Slice of one group inside the fold, from its heading to the next group or the end.
fn group_html<'a>(html: &'a str, key: &str) -> &'a str {
    let start = html.find(&format!("data-group=\"{key}\"")).unwrap();
    let end = html[start + 1..]
        .find("data-group=\"")
        .map(|at| start + 1 + at)
        .unwrap_or(html.len());
    &html[start..end]
}

fn fold(html: &str) -> &str {
    let start = html.find("<details class=\"worker-fold\">").unwrap();
    &html[start..html[start..].find("</details>").unwrap() + start]
}

#[test]
fn both_groups_have_their_symbol_in_the_heading_and_no_legend() {
    let html = strip_html(workers());
    let own = "<h2 class=\"worker-strip__heading\">◆ Conyard&#39;s own harness</h2>";
    let other = "<h2 class=\"worker-strip__heading\">↗ Through other programs</h2>";
    let folded = fold(&html);
    assert!(folded.contains(own) && folded.find(own).unwrap() < folded.find(other).unwrap());
    assert!(folded.contains(other) && !folded.contains("worker-strip__legend"));
    assert!(!folded.contains("◆ Conyard&#39;s own agent · ↗ through another program"));
}

#[test]
fn working_workers_are_tiles_with_their_task_before_name_and_state_chips() {
    let html = strip_html(workers());
    let all = tiles(&html);
    assert_eq!(all.len(), 2, "{html}");
    for (tile, (name, tier, own_agent, current)) in all.iter().zip([
        ("local-w", worker::LOCAL, true, "Task #311 running"),
        ("hosted-w", worker::HOSTED, false, "Task #313 checking"),
    ]) {
        let mark = worker::mark(own_agent, false);
        let text = if own_agent {
            "Conyard&#39;s own agent"
        } else {
            worker::OTHER_TEXT
        };
        assert!(
            tile.contains(&format!(
                "worker-chip__mark--{}\" title=\"{text}\"><span aria-hidden=\"true\">{}</span><span class=\"visually-hidden\">{text}</span></span><span class=\"worker-chip__name\">{name}</span><span class=\"worker-chip__tier\">{tier}</span>",
                mark.key, mark.symbol
            )) && tile.contains(&format!("<p class=\"worker-tile__now\">{current}</p>"))
                && tile.contains("dot--live")
                && tile.contains("<span class=\"worker-state__word\">working</span>"),
            "{tile}"
        );
    }
    assert!(
        html.find("<div class=\"worker-strip__tiles\">").unwrap()
            < html.find("<details class=\"worker-fold\">").unwrap()
    );
    assert!(
        !html
            .split("<details")
            .next()
            .unwrap()
            .contains("worker-strip__heading"),
        "{html}"
    );
    let folded = fold(&html);
    assert_eq!(folded.matches("<div class=\"worker-tile\">").count(), 0);
    assert!(!folded.contains("No task"), "{folded}");
    assert!(group_html(folded, "own").contains("data-worker=\"local-2\""));
    assert!(group_html(folded, "own").contains("<span class=\"worker-state__word\">off</span>"));
    let other = group_html(folded, "other");
    let chips: Vec<_> = other
        .split("<li class=\"worker-strip__chip\">")
        .skip(1)
        .collect();
    assert_eq!(chips.len(), 2, "{other}");
    assert!(
        chips[0].contains("data-worker=\"hosted-3\"")
            && chips[0].contains("<span class=\"worker-state__word\">idle</span>")
    );
    assert!(
        chips[1].contains("data-worker=\"hosted-2\"")
            && chips[1].contains("<span class=\"worker-state__word\">cooling down</span>")
    );
}

#[test]
fn an_empty_group_is_left_out() {
    let own = || worker::worker("own-w", true, true, false, worker::State::Idle, "No task");
    let other = || {
        worker::worker(
            "other-w",
            false,
            false,
            false,
            worker::State::Idle,
            "No task",
        )
    };
    for (workers, heading) in [
        (vec![own(), own()], "◆ Conyard&#39;s own harness"),
        (vec![other()], "↗ Through other programs"),
        (Vec::new(), ""),
    ] {
        let html = strip_html(workers);
        assert_eq!(html.contains("worker-strip__group"), !heading.is_empty());
        assert_eq!(
            html.matches("<h2 class=\"worker-strip__heading\">").count(),
            usize::from(!heading.is_empty())
        );
        if !heading.is_empty() {
            assert!(html.contains(heading), "{html}");
        }
        assert!(!html.contains("worker-strip__legend"), "{html}");
    }
}

#[test]
fn only_idle_workers_stand_as_chips_without_any_tile() {
    let html = strip_html(vec![
        worker::worker(
            "idle-own",
            true,
            true,
            false,
            worker::State::Idle,
            "No task",
        ),
        worker::worker(
            "cool-other",
            false,
            false,
            false,
            worker::State::CoolingDown,
            "52% window",
        ),
    ]);
    assert!(
        !html.contains("<div class=\"worker-tile\">") && !html.contains("No task"),
        "{html}"
    );
    assert!(html.contains("No worker is working"), "{html}");
    assert_eq!(html.matches("<li class=\"worker-strip__chip\">").count(), 2);
    assert!(
        html.contains("<span class=\"worker-state__word\">idle</span>")
            && html.contains("<span class=\"worker-state__word\">cooling down</span>")
    );
}

#[test]
fn strip_orders_groups_and_states_with_working_first() {
    let cases = [
        ("idle-own", true, true, worker::State::Idle, "No task"),
        (
            "cool-other",
            false,
            false,
            worker::State::CoolingDown,
            "52% window",
        ),
        (
            "work-other",
            false,
            false,
            worker::State::Working,
            "Task #313 checking",
        ),
        ("off-own", true, true, worker::State::Off, "off · no slot"),
        (
            "work-own",
            true,
            true,
            worker::State::Working,
            "Task #311 running",
        ),
        ("idle-other", false, false, worker::State::Idle, "No task"),
    ];
    let html = strip_html(
        cases
            .iter()
            .map(|(name, local, own_agent, state, current)| {
                worker::worker(name, *local, *own_agent, false, *state, current)
            })
            .collect(),
    );
    let names = |list: &str| -> Vec<String> {
        list.split("data-worker=\"")
            .skip(1)
            .map(|s| s.split_once('"').unwrap().0.to_string())
            .collect()
    };
    assert_eq!(names(&tiles(&html).join("")), ["work-other", "work-own"]);
    let folded = fold(&html);
    assert_eq!(names(group_html(folded, "own")), ["idle-own", "off-own"]);
    assert_eq!(
        names(group_html(folded, "other")),
        ["idle-other", "cool-other"]
    );
    assert_eq!(
        folded.matches("<li class=\"worker-strip__chip\">").count(),
        4
    );
}

#[test]
fn the_fold_is_closed_and_counts_each_state_omitting_zeros() {
    fn w(name: &'static str, state: worker::State) -> worker::Worker<'static> {
        worker::worker(name, true, true, false, state, "No task")
    }
    let html = strip_html(vec![
        w("a", worker::State::Idle),
        w("b", worker::State::Idle),
        w("c", worker::State::CoolingDown),
        w("d", worker::State::Off),
        worker::worker("work", true, true, false, worker::State::Working, "Task #1"),
    ]);
    let hidden = "<span class=\"visually-hidden\">Other workers: </span>";
    assert!(
        html.contains(&format!(
            "<details class=\"worker-fold\">\n    <summary>{hidden}2 idle, 1 cooling down, 1 off</summary>"
        )),
        "{html}"
    );
    for (state, summary) in [
        (worker::State::Idle, "1 idle"),
        (worker::State::CoolingDown, "1 cooling down"),
        (worker::State::Off, "1 off"),
    ] {
        let one = strip_html(vec![w("a", state)]);
        assert!(
            one.contains(&format!("<summary>{hidden}{summary}</summary>")),
            "{one}"
        );
        assert!(one.contains("No worker is working"), "{one}");
    }
    let working = strip_html(vec![worker::worker(
        "work",
        true,
        true,
        false,
        worker::State::Working,
        "Task #1",
    )]);
    assert!(!working.contains("<details"), "{working}");
    assert!(!working.contains("No worker is working"), "{working}");
    assert_eq!(strip_html(Vec::new()).matches("<details").count(), 0);
}

#[test]
fn the_fold_summary_names_other_workers_for_screen_readers() {
    let html = strip_html(workers());
    let summary = fold(&html)
        .split_once("<summary>")
        .unwrap()
        .1
        .split_once("</summary>")
        .unwrap()
        .0;
    let hidden = "<span class=\"visually-hidden\">Other workers: </span>";
    assert!(summary.starts_with(hidden), "{summary}");
    assert_eq!(
        summary.strip_prefix(hidden).unwrap(),
        "1 idle, 1 cooling down, 1 off"
    );
}

#[test]
fn strip_styles_use_only_theme_tokens() {
    let strip = css(STRIP_CSS);
    let tokens = css(TOKENS_CSS);
    assert!(!strip.contains('#'), "{STRIP_CSS} has a hard-coded colour");
    for name in strip.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    let rule = |selector| strip.split('}').find(|r| r.contains(selector)).unwrap();
    assert!(rule(".worker-state--amber").contains("var(--amber-text)"));
    assert!(rule(".worker-state--work").contains("var(--work)"));
    assert!(rule(".worker-chip__mark--own").contains("var(--work)"));
    assert!(rule(".worker-chip__mark--other").contains("var(--muted)"));
    let narrow = strip.split("@media (max-width: 640px)").nth(1).unwrap();
    assert!(
        narrow.contains(".worker-strip__groups") && narrow.contains("grid-template-columns: 1fr")
    );
    assert!(rule(".worker-strip__tiles").contains("flex-wrap: wrap"));
    assert!(rule(".worker-strip__chip .worker-chip").contains("white-space: nowrap"));
}

#[test]
fn every_chip_state_renders_a_text_word_beside_its_dot() {
    let dot = "<i class=\"dot\" aria-hidden=\"true\"></i>";
    let live = "<i class=\"dot dot--live\" aria-hidden=\"true\"></i>";
    for (i, state) in worker::ALL_STATES.iter().enumerate() {
        let local = i % 2 == 0;
        let own_agent = i % 3 == 0;
        let name = if local { "local-coder" } else { "fast-hosted" };
        let chip = worker::chip(name, local, own_agent, false, *state);
        let html = ChipView { chip }.render().unwrap();
        let tier = if local { worker::LOCAL } else { worker::HOSTED };
        assert!(
            html.contains(&format!("<span class=\"worker-chip__name\">{name}</span>")),
            "{html}"
        );
        assert!(
            html.contains(&format!("<span class=\"worker-chip__tier\">{tier}</span>")),
            "{html}"
        );
        let this_dot = if state.tone() == "work" { live } else { dot };
        assert_eq!(
            html.matches(dot).count() + html.matches(live).count(),
            1,
            "{html}"
        );
        assert_eq!(html.contains("dot--live"), state.tone() == "work", "{html}");
        assert!(
            html.contains(&format!(
                "{this_dot}<span class=\"worker-state__word\">{}</span>",
                state.word()
            )),
            "{html}"
        );
        assert!(
            html.contains(&format!("data-state=\"{}\"", state.key())),
            "{html}"
        );
        assert!(
            html.contains(&format!("worker-state--{}", state.tone())),
            "{html}"
        );
    }
}

#[test]
fn both_marks_show_their_symbol_title_and_screen_reader_text() {
    assert_eq!(
        (worker::OWN_SYMBOL, worker::OWN_TEXT),
        ("◆", "Conyard's own agent")
    );
    assert_eq!(
        (worker::OTHER_SYMBOL, worker::OTHER_TEXT),
        ("↗", "through another program")
    );
    assert_eq!(
        (worker::OWN_HEADING, worker::OTHER_HEADING),
        ("◆ Conyard's own harness", "↗ Through other programs")
    );
    let html = StripView {
        strip: worker::strip(vec![
            worker::worker("own-w", true, true, false, worker::State::Idle, "No task"),
            worker::worker(
                "other-w",
                false,
                false,
                false,
                worker::State::Idle,
                "No task",
            ),
        ]),
    }
    .render()
    .unwrap();
    let own = "<span class=\"worker-chip__mark worker-chip__mark--own\" title=\"Conyard&#39;s own agent\"><span aria-hidden=\"true\">◆</span><span class=\"visually-hidden\">Conyard&#39;s own agent</span></span><span class=\"worker-chip__name\">own-w</span>";
    let other = "<span class=\"worker-chip__mark worker-chip__mark--other\" title=\"through another program\"><span aria-hidden=\"true\">↗</span><span class=\"visually-hidden\">through another program</span></span><span class=\"worker-chip__name\">other-w</span>";
    assert!(html.contains(own), "{html}");
    assert!(html.contains(other), "{html}");
    assert!(html.contains("◆ Conyard&#39;s own harness"), "{html}");
    assert!(html.contains("↗ Through other programs"), "{html}");
}

#[test]
fn a_reviews_only_worker_has_its_own_mark_and_text() {
    assert_eq!(
        (worker::REVIEWS_SYMBOL, worker::REVIEWS_TEXT),
        ("◇", "only reviews")
    );
    let html = strip_html(vec![
        worker::worker("own-w", true, true, false, worker::State::Idle, "No task"),
        worker::worker(
            "review-w",
            false,
            false,
            true,
            worker::State::Idle,
            "No task",
        ),
        worker::worker(
            "other-w",
            false,
            false,
            false,
            worker::State::Idle,
            "No task",
        ),
    ]);
    let reviews = "<span class=\"worker-chip__mark worker-chip__mark--reviews\" title=\"only reviews\"><span aria-hidden=\"true\">◇</span><span class=\"visually-hidden\">only reviews</span></span><span class=\"worker-chip__name\">review-w</span>";
    assert!(html.contains(reviews), "{html}");
    let folded = fold(&html);
    assert!(
        folded.contains("<h2 class=\"worker-strip__heading\">◆ Conyard&#39;s own harness</h2>")
            && folded.contains("<h2 class=\"worker-strip__heading\">↗ Through other programs</h2>")
            && folded.contains("<h2 class=\"worker-strip__heading\">◇ Only reviews</h2>"),
        "{html}"
    );
    assert!(!group_html(folded, "own").contains("review-w"), "{html}");
    assert!(!group_html(folded, "other").contains("review-w"), "{html}");
    assert!(group_html(folded, "reviews").contains("review-w"), "{html}");
    assert_eq!(html.matches("data-group=\"").count(), 3);
}
