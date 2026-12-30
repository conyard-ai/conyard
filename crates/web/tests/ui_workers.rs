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

fn css(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

fn tiles(html: &str) -> Vec<&str> {
    html.split("<div class=\"worker-tile\">")
        .skip(1)
        .map(|s| s.split_once("</div>").unwrap().0)
        .collect()
}

#[test]
fn every_worker_shows_name_tier_dot_word_and_current_task() {
    let cases = [
        (
            "local-coder",
            true,
            true,
            worker::State::Working,
            "Task #311 running",
        ),
        (
            "fast-hosted",
            false,
            false,
            worker::State::Working,
            "Task #313 checking",
        ),
        ("idle-hosted", false, false, worker::State::Idle, "No task"),
        (
            "strong-hosted",
            false,
            false,
            worker::State::CoolingDown,
            "52% window · ready 14:22",
        ),
        (
            "spare-local",
            true,
            true,
            worker::State::Off,
            "off · no slot",
        ),
    ];
    let workers: Vec<_> = cases
        .iter()
        .map(|(name, local, own_agent, state, current)| {
            worker::worker(name, *local, *own_agent, *state, current)
        })
        .collect();
    let html = StripView {
        strip: worker::strip(workers),
    }
    .render()
    .unwrap();
    let tiles = tiles(&html);
    assert_eq!(tiles.len(), cases.len(), "{html}");
    let dot = "<i class=\"dot\" aria-hidden=\"true\"></i>";
    let live = "<i class=\"dot dot--live\" aria-hidden=\"true\"></i>";
    for (tile, (name, local, own_agent, state, current)) in tiles.iter().zip(cases.iter()) {
        let tier = if *local {
            worker::LOCAL
        } else {
            worker::HOSTED
        };
        let mark = worker::mark(*own_agent);
        let text = if *own_agent {
            "Conyard&#39;s own agent"
        } else {
            worker::OTHER_TEXT
        };
        assert!(
            tile.contains(&format!(
                "<span class=\"worker-chip__mark worker-chip__mark--{}\" title=\"{text}\"><span aria-hidden=\"true\">{}</span><span class=\"visually-hidden\">{text}</span></span><span class=\"worker-chip__name\">{name}</span>",
                mark.key, mark.symbol
            )),
            "{tile}"
        );
        assert!(
            tile.contains(&format!("<span class=\"worker-chip__name\">{name}</span>")),
            "{tile}"
        );
        assert!(
            tile.contains(&format!("<span class=\"worker-chip__tier\">{tier}</span>")),
            "{tile}"
        );
        assert!(
            tile.contains(&format!("<p class=\"worker-tile__now\">{current}</p>")),
            "{tile}"
        );
        let this_dot = if state.tone() == "work" { live } else { dot };
        assert_eq!(
            tile.matches(dot).count() + tile.matches(live).count(),
            1,
            "{tile}"
        );
        assert_eq!(tile.contains("dot--live"), state.tone() == "work", "{tile}");
        let dot_and_word = format!(
            "{this_dot}<span class=\"worker-state__word\">{}</span>",
            state.word()
        );
        assert!(tile.contains(&dot_and_word), "{tile}");
        assert!(
            tile.contains(&format!("data-state=\"{}\"", state.key())),
            "{tile}"
        );
        assert!(
            tile.contains(&format!("worker-state--{}", state.tone())),
            "{tile}"
        );
    }
    assert_eq!(
        html.matches(dot).count() + html.matches(live).count(),
        cases.len(),
        "{html}"
    );
    assert_eq!(html.matches("dot--live").count(), 2, "{html}");
}

#[test]
fn every_chip_state_renders_a_text_word_beside_its_dot() {
    let dot = "<i class=\"dot\" aria-hidden=\"true\"></i>";
    let live = "<i class=\"dot dot--live\" aria-hidden=\"true\"></i>";
    for (i, state) in worker::ALL_STATES.iter().enumerate() {
        let local = i % 2 == 0;
        let own_agent = i % 3 == 0;
        let name = if local { "local-coder" } else { "fast-hosted" };
        let chip = worker::chip(name, local, own_agent, *state);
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
    let amber = strip
        .split('}')
        .find(|r| r.contains(".worker-state--amber"))
        .unwrap();
    assert!(amber.contains("var(--amber-text)"), "{amber}");
    let work = strip
        .split('}')
        .find(|r| r.contains(".worker-state--work"))
        .unwrap();
    assert!(work.contains("var(--work)"), "{work}");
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
    let html = StripView {
        strip: worker::strip(vec![
            worker::worker("own-w", true, true, worker::State::Idle, "No task"),
            worker::worker("other-w", false, false, worker::State::Idle, "No task"),
        ]),
    }
    .render()
    .unwrap();
    let own = "<span class=\"worker-chip__mark worker-chip__mark--own\" title=\"Conyard&#39;s own agent\"><span aria-hidden=\"true\">◆</span><span class=\"visually-hidden\">Conyard&#39;s own agent</span></span><span class=\"worker-chip__name\">own-w</span>";
    let other = "<span class=\"worker-chip__mark worker-chip__mark--other\" title=\"through another program\"><span aria-hidden=\"true\">↗</span><span class=\"visually-hidden\">through another program</span></span><span class=\"worker-chip__name\">other-w</span>";
    let legend = "<p class=\"worker-strip__legend\">◆ Conyard&#39;s own agent · ↗ through another program</p>";
    assert!(html.contains(own), "{html}");
    assert!(html.contains(other), "{html}");
    assert_eq!(html.matches(legend).count(), 1, "{html}");
    assert!(html.trim_end().ends_with(legend), "{html}");
}

#[test]
fn the_legend_below_the_strip_is_hidden_unless_both_kinds_are_there() {
    let legend = "worker-strip__legend";
    for (own_agent, other_agent) in [(true, true), (false, false)] {
        let html = StripView {
            strip: worker::strip(vec![
                worker::worker("a-w", true, own_agent, worker::State::Idle, "No task"),
                worker::worker("b-w", false, other_agent, worker::State::Idle, "No task"),
            ]),
        }
        .render()
        .unwrap();
        assert!(!html.contains(legend), "{html}");
    }
}

#[test]
fn mark_and_legend_colours_come_from_tokens() {
    let strip = css(STRIP_CSS);
    for (selector, token) in [
        (".worker-chip__mark--own", "var(--work)"),
        (".worker-chip__mark--other", "var(--muted)"),
        (".worker-strip__legend", "var(--muted)"),
    ] {
        let rule = strip
            .split('}')
            .find(|r| r.contains(selector))
            .unwrap_or_else(|| panic!("missing {selector}"));
        assert!(rule.contains(token), "{rule}");
    }
}
