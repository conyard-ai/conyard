//! Render tests for the task panel and its diff, checks and log (docs/UI.md).

use conyard_engine::{
    queue,
    story::{Attempt, Check, Entry, Kind, Step, Story},
};
use conyard_web::view::{diff, panel};

fn story() -> Story {
    Story {
        id: 311,
        goal: "Fix <script>alert(1)</script> tax".into(),
        done_when: "three-item totals match".into(),
        paths: vec!["src/tax.rs".into(), "tests/tax.rs".into()],
        not: vec![".conyard/**".into(), "<b>docs/**</b>".into()],
        state: queue::State::Review,
        reason: Some("checks passed".into()),
        priority: 0,
        project: "demo-shop".into(),
        issue: Some(113),
        worker: Some("local-w".into()),
        local: Some(true),
        pull_request: Some("https://github.com/o/r/pull/404".into()),
        patch: Some(
            "--- a/src/tax.rs\n+++ b/src/tax.rs\n@@ -1 +1 @@\n-let tax = 0;\n+let tax = <script>round(x)</script>;\n".into(),
        ),
        attempts: vec![Attempt {
            number: 1,
            worker: "local-w".into(),
            started: 36_000,
            ended: Some(36_134),
            tokens_in: 120,
            tokens_out: 30,
            result_reason: Some("checks failed".into()),
            flags: vec!["deleted lines".into()],
            checks: vec![Check {
                command: "cargo test --lib".into(),
                passed: true,
                ended: "exit code 0".into(),
                output: "test tax ... ok\n<b>1 passed</b>".into(),
            }],
            steps: vec![Step {
                at: 36_100,
                text: "edit src/tax.rs".into(),
            }],
            card: None,
            logs_removed: false,
        }],
        entries: vec![
            Entry {
                at: 36_000,
                attempt: Some(1),
                kind: Kind::Decision,
                text: "Running".into(),
            },
            Entry {
                at: 36_100,
                attempt: Some(1),
                kind: Kind::Step,
                text: "edit src/tax.rs".into(),
            },
            Entry {
                at: 36_134,
                attempt: Some(1),
                kind: Kind::Check,
                text: "cargo test --lib — passed [exit code 0]".into(),
            },
            Entry {
                at: 36_200,
                attempt: None,
                kind: Kind::Link,
                text: "Pull request: https://github.com/o/r/pull/404".into(),
            },
        ],
        note: None,
        code_review: Default::default(),
    }
}

#[test]
fn the_panel_has_header_contract_attempts_checks_diff_and_log() {
    let html = panel::page(&story()).unwrap();
    assert!(html.contains("<title>Conyard — task #311</title>"));
    assert!(html.contains("<h1 id=\"task-title\">Task #311</h1>"));
    assert!(html.contains("badge--ok") && html.contains("Ready for you"));
    assert!(html.contains("local-w") && html.contains("local"));
    assert!(
        html.contains("started <time data-unix=\"36000\">10:00:00 UTC</time> · +0m 00s"),
        "{html}"
    );
    assert!(
        html.contains("ended <time data-unix=\"36134\">10:02:14 UTC</time> · +2m 14s"),
        "{html}"
    );
    assert!(html.contains("three-item totals match"));
    assert!(
        html.contains("<ul class=\"contract-list\"><li>src/tax.rs</li><li>tests/tax.rs</li></ul>"),
        "{html}"
    );
    assert!(html.contains("120 tokens in · 30 tokens out"));
    assert!(html.contains("deleted lines"));
    assert!(html.contains("<details class=\"check\">"));
    assert!(html.contains("cargo test --lib") && html.contains("exit code 0"));
    assert!(html.contains("test tax ... ok"));
    assert!(html.contains("<div class=\"add\">+let tax = "));
    assert!(html.contains("<div class=\"del\">-let tax = 0;</div>"));
    assert!(html.contains("<div class=\"hunk\">@@ -1 +1 @@</div>"));
    assert!(html.contains("data-events=\"/tasks/311/events\""));
    assert!(html.contains("data-kind=\"decision\"") && html.contains("data-kind=\"step\""));
    assert!(html.contains("data-kind=\"check\"") && html.contains("data-kind=\"link\""));
    assert!(html.contains("<time data-unix=\"36000\">10:00:00 UTC</time> · +0m 00s"));
}

#[test]
fn clock_times_are_time_elements_with_unix_seconds() {
    let html = panel::page(&story()).unwrap();
    // The start of the task.
    assert!(
        html.contains("started <time data-unix=\"36000\">10:00:00 UTC</time>"),
        "{html}"
    );
    // A log entry, and its end time in the attempt line.
    assert!(
        html.contains("<time data-unix=\"36100\">10:01:40 UTC</time> · +1m 40s"),
        "{html}"
    );
    assert!(
        html.contains("ended <time data-unix=\"36134\">10:02:14 UTC</time>"),
        "{html}"
    );
    // Every time element carries its unix seconds, so JS can localise it.
    assert_eq!(html.matches("<time data-unix=").count(), 8, "{html}");
}

#[test]
fn untrusted_text_is_escaped_and_no_inline_script_or_style_is_used() {
    let html = panel::page(&story()).unwrap();
    assert!(html.contains("Fix &#60;script&#62;alert(1)&#60;/script&#62; tax"));
    assert!(html.contains("&#60;b&#62;1 passed&#60;/b&#62;"));
    assert!(html.contains("+let tax = &#60;script&#62;round(x)&#60;/script&#62;"));
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(!html.contains("<b>1 passed</b>"));
    assert!(!html.contains("<script>") && !html.contains("<style") && !html.contains("style="));
    assert!(html.contains("/assets/panel.css") && html.contains("/assets/panel.js"));
    assert!(!html.contains("/assets/board.js"));
    // The only external link is the pull request; nothing is loaded from it.
    let outside = html.matches("http://").count() + html.matches("https://").count();
    let links = html.matches("https://github.com/o/r/pull/404").count();
    assert!(links > 0);
    assert_eq!(outside, links, "{html}");
    assert!(
        html.contains(
            "href=\"https://github.com/o/r/pull/404\" target=\"_blank\" rel=\"noreferrer\""
        )
    );
}

#[test]
fn filter_options_and_order_button_are_present() {
    let html = panel::page(&story()).unwrap();
    for (key, label) in [
        ("all", "All"),
        ("step", "Steps"),
        ("check", "Checks"),
        ("decision", "Decisions"),
    ] {
        assert!(
            html.contains(&format!("<option value=\"{key}\">{label}</option>")),
            "missing {label}"
        );
    }
    assert!(html.contains("id=\"log-filter\"") && html.contains("id=\"log-order\""));
    assert!(html.contains("Newest first"));
}

#[test]
fn live_is_only_the_story_contents_and_matches_the_page() {
    let s = story();
    let all = panel::page(&s).unwrap();
    let part = panel::live(&s).unwrap();
    assert!(!part.contains("<html") && !part.contains("<header"));
    assert!(!part.contains("id=\"live-story\""));
    assert!(all.contains(&part));
}

#[test]
fn a_long_diff_is_cut_with_a_note() {
    let mut s = story();
    s.patch = Some("+line\n".repeat(diff::LINE_LIMIT + 10));
    let html = panel::page(&s).unwrap();
    assert!(html.contains("Showing the first 1500 lines; the rest is left out."));
    assert_eq!(
        html.matches("<div class=\"add\">").count(),
        diff::LINE_LIMIT
    );
}

#[test]
fn removed_logs_and_entry_limit_show_plain_notes() {
    let mut s = story();
    s.attempts[0].logs_removed = true;
    s.note = Some("Logs are gone for 1 attempt.".into());
    let html = panel::page(&s).unwrap();
    assert!(html.contains("Logs are gone for this attempt."));
    assert!(html.contains("Logs are gone for 1 attempt."));
    assert!(panel::not_found().unwrap().contains("Task not found"));
}

#[test]
fn contract_not_is_a_list_and_escapes_entries() {
    let html = panel::page(&story()).unwrap();
    assert!(
        html.contains(
            "<dt>Not</dt><dd class=\"mono\"><ul class=\"contract-list\">\
             <li>.conyard/**</li><li>&#60;b&#62;docs/**&#60;/b&#62;</li></ul></dd>"
        ),
        "{html}"
    );
    assert!(!html.contains("<b>docs/**</b>"));
    assert!(!html.contains(".conyard/**, "));
}

#[test]
fn contract_without_not_leaves_the_row_out() {
    let mut s = story();
    s.not.clear();
    let html = panel::page(&s).unwrap();
    assert!(
        html.contains("<ul class=\"contract-list\"><li>src/tax.rs</li><li>tests/tax.rs</li></ul>"),
        "{html}"
    );
    assert!(!html.contains("<dt>Not</dt>"), "{html}");
}

#[test]
fn a_stopped_task_leads_with_a_plain_explanation_and_closes_the_contract() {
    let mut s = story();
    s.state = queue::State::NeedsYou;
    s.reason = Some("the checks fail\nAgent words after the reason".into());
    let html = panel::page(&s).unwrap();
    assert!(
        html.contains("<div class=\"panel-explain\">\n  <p class=\"explain-what\">The checks failed on the result.</p>"),
        "{html}"
    );
    assert!(html.contains("<p>The changed code did not pass the project&#39;s checks.</p>"));
    assert!(html.contains("<p>Fix what failed, then run `conyard retry 311`.</p>"));
    assert!(!html.contains("retry ID"));
    assert!(html.contains("<p class=\"explain-reason\"><small>the checks fail</small></p>"));
    assert!(!html.contains("Agent words after the reason"));
    assert!(!html.contains("class=\"panel-reason\""));
    assert!(
        html.contains("<details class=\"contract-details\" data-details=\"contract-needs_you\">"),
        "{html}"
    );
    assert!(
        panel::live(&s)
            .unwrap()
            .contains("<div class=\"panel-explain\">")
    );
}

#[test]
fn a_running_task_keeps_the_contract_open_and_shows_its_reason() {
    let mut s = story();
    s.state = queue::State::Running;
    s.reason = Some("working on the fix".into());
    let html = panel::page(&s).unwrap();
    assert!(
        html.contains(
            "<details class=\"contract-details\" data-details=\"contract-running\" open>"
        ),
        "{html}"
    );
    assert!(html.contains("<div class=\"panel-reason\">working on the fix</div>"));
    assert!(!html.contains("panel-explain"));
    assert!(!html.contains("conyard retry"));
}

#[test]
fn the_stopped_reason_is_escaped_and_the_command_gets_this_task_id() {
    let mut s = story();
    s.id = 742;
    s.state = queue::State::NeedsYou;
    s.reason = Some("<script>alert(1)</script>\n<b>not shown</b>".into());
    let html = panel::live(&s).unwrap();
    assert!(html.contains("Read the run log, fix what is wrong, then run `conyard retry 742`."));
    assert!(!html.contains("retry ID"));
    assert!(html.contains("<small>&#60;script&#62;alert(1)&#60;/script&#62;</small>"));
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(!html.contains("<b>not shown</b>"));
}
