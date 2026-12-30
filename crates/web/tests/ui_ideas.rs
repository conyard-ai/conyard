//! Render tests for the ideas checklist (docs/UI.md).

use askama::Template;
use conyard_engine::ideas::{Idea, IdeaState};
use conyard_web::view::ideas;
use std::{fs, path::Path};

#[derive(Template)]
#[template(path = "parts/ideas.html")]
struct IdeasView<'a> {
    ideas: &'a ideas::Ideas,
}

fn view(model: &ideas::Ideas) -> String {
    IdeasView { ideas: model }.render().unwrap()
}

fn idea(id: i64, text: &str, date: i64, state: IdeaState) -> Idea {
    Idea {
        id,
        text: text.into(),
        date,
        position: id,
        state,
    }
}

fn fixture() -> Vec<Idea> {
    vec![
        idea(1, "First open", 1_772_326_800, IdeaState::Open),
        idea(2, "Done early", 1_772_326_900, IdeaState::Done),
        idea(3, "Planned A", 1_772_330_400, IdeaState::Planned),
        idea(4, "Second open", 1_772_330_500, IdeaState::Open),
        idea(5, "Planned B", 1_772_411_400, IdeaState::Planned),
        idea(6, "Done later", 1_772_413_200, IdeaState::Done),
    ]
}

fn row_tag(html: &str, id: i64) -> &str {
    html.split(&format!("data-id=\"{id}\""))
        .nth(1)
        .unwrap()
        .split_once("</li>")
        .unwrap()
        .0
}

#[test]
fn open_then_planned_then_done_keep_their_order() {
    let model = ideas::ideas(&fixture());
    let ids = |rows: &[ideas::Row]| rows.iter().map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(ids(&model.open), [1, 4]);
    assert_eq!(ids(&model.planned), [3, 5]);
    assert_eq!(ids(&model.done), [2, 6]);

    let html = view(&model);
    let order: Vec<i64> = html
        .split("data-id=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap().parse().unwrap())
        .collect();
    assert_eq!(order, [1, 4, 3, 5, 2, 6], "{html}");
}

#[test]
fn every_state_has_a_date_and_a_checkbox_form() {
    let html = view(&ideas::ideas(&fixture()));
    assert!(
        html.contains("<time data-unix=\"1772326800\">2026-03-01</time>"),
        "{html}"
    );
    assert!(
        html.contains("<time data-unix=\"1772411400\">2026-03-02</time>"),
        "{html}"
    );
    assert!(html.contains("<details class=\"ideas-done\">"), "{html}");
    assert!(html.contains("<summary>Done (2)</summary>"), "{html}");
    assert!(html.contains("badge--amber\">Planned</span>"), "{html}");
    for (id, state, action, name, tick) in [
        (1, "open", "/ideas/1/done", "Mark idea #1 as done", false),
        (4, "open", "/ideas/4/done", "Mark idea #4 as done", false),
        (3, "planned", "/ideas/3/done", "Mark idea #3 as done", false),
        (5, "planned", "/ideas/5/done", "Mark idea #5 as done", false),
        (2, "done", "/ideas/2/open", "Reopen idea #2", true),
        (6, "done", "/ideas/6/open", "Reopen idea #6", true),
    ] {
        let row = row_tag(&html, id);
        assert!(row.contains(&format!("data-state=\"{state}\"")), "{row}");
        assert!(
            row.contains(&format!(
                "<form class=\"ideas-check-form\" method=\"post\" action=\"{action}\">"
            )),
            "{row}"
        );
        assert!(
            row.contains(&format!("class=\"ideas-check\" aria-label=\"{name}\">")),
            "{row}"
        );
        assert_eq!(row.contains(">✓</button>"), tick, "{row}");
    }
}

#[test]
fn the_add_form_has_one_text_field_and_the_button_add() {
    let html = view(&ideas::ideas(&fixture()));
    assert_eq!(ideas::MAX_TEXT, 2000);
    assert!(
        html.contains("<form class=\"ideas-add\" method=\"post\" action=\"/ideas\">"),
        "{html}"
    );
    assert_eq!(html.matches("<input").count(), 1, "{html}");
    assert!(
        html.contains("type=\"text\" name=\"text\" maxlength=\"2000\""),
        "{html}"
    );
    assert!(
        html.contains("<button type=\"submit\" class=\"btn btn--primary\">Add</button>"),
        "{html}"
    );
    assert!(!html.contains("<script"), "no JavaScript in {html}");
}

#[test]
fn text_is_escaped_and_line_breaks_are_preserved() {
    let list = vec![idea(
        9,
        "<script>alert(1)</script> & \"hi\"\nsecond line",
        1_772_326_800,
        IdeaState::Open,
    )];
    let html = view(&ideas::ideas(&list));
    assert!(!html.contains("<script>"), "{html}");
    assert!(
        html.contains("&#60;script&#62;alert(1)&#60;/script&#62; &#38; &#34;hi&#34;\nsecond line"),
        "{html}"
    );
    let css =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/ideas.css")).unwrap();
    let text = css
        .split('}')
        .find(|r| r.trim_start().starts_with(".ideas-text {"))
        .expect("no .ideas-text rule");
    assert!(text.contains("white-space: pre-wrap"), "{text}");
}

#[test]
fn an_empty_list_invites_to_write_the_first_idea() {
    let html = view(&ideas::ideas(&[]));
    assert!(html.contains(ideas::EMPTY), "{html}");
    assert!(html.contains("role=\"status\""), "{html}");
    assert!(html.contains("action=\"/ideas\""), "{html}");
    assert!(
        !html.contains("<li") && !html.contains("<details"),
        "{html}"
    );
}

#[test]
fn ideas_styles_use_only_theme_tokens_and_cover_the_template() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let css = fs::read_to_string(dir.join("assets/ideas.css")).unwrap();
    let tokens = fs::read_to_string(dir.join("assets/tokens.css")).unwrap();
    assert!(!css.contains('#'), "hard-coded colour");
    for name in css.split("var(--").skip(1) {
        let token = name.split(')').next().unwrap();
        assert!(
            tokens.contains(&format!("--{token}:")),
            "unknown token {token}"
        );
    }
    let html = fs::read_to_string(dir.join("templates/parts/ideas.html")).unwrap();
    let classes = html
        .split("class=\"")
        .skip(1)
        .flat_map(|s| s.split_once('"').unwrap().0.split_whitespace())
        .filter(|c| c.starts_with("ideas"));
    for class in classes {
        assert!(css.contains(&format!(".{class}")), "no rule for {class}");
    }
}
