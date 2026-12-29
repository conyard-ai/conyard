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
            worker::State::Working,
            "Task #311 running",
        ),
        (
            "fast-hosted",
            false,
            worker::State::Working,
            "Task #313 checking",
        ),
        ("idle-hosted", false, worker::State::Idle, "No task"),
        (
            "strong-hosted",
            false,
            worker::State::CoolingDown,
            "52% window · ready 14:22",
        ),
        ("spare-local", true, worker::State::Off, "off · no slot"),
    ];
    let workers: Vec<_> = cases
        .iter()
        .map(|(name, local, state, current)| worker::worker(name, *local, *state, current))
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
    for (tile, (name, local, state, current)) in tiles.iter().zip(cases.iter()) {
        let tier = if *local {
            worker::LOCAL
        } else {
            worker::HOSTED
        };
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
        let name = if local { "local-coder" } else { "fast-hosted" };
        let chip = worker::chip(name, local, *state);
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
