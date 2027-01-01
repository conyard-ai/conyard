//! What `conyard list` and `conyard show` print.

use super::*;
use crate::{ci::Ci, queue::CodeReview};

/// `conyard list`
pub fn list() -> Result<(), String> {
    list_from(&open()?, false)
}

/// `conyard list --open`
pub fn list_open() -> Result<(), String> {
    list_from(&open()?, true)
}

pub(super) fn list_from(queue: &Queue, open_only: bool) -> Result<(), String> {
    let tasks: Vec<Task> = queue
        .tasks()?
        .into_iter()
        .filter(|t| !open_only || is_open(t.state))
        .collect();
    if tasks.is_empty() {
        if open_only {
            println!("No open tasks.");
        } else {
            println!("No tasks yet. Add one with: conyard add task.toml");
        }
        return Ok(());
    }
    println!("{:>4}  {:<2}  {:<9}  GOAL", "ID", "P", "STATE");
    for t in tasks {
        let goal: String = clean(one_line(&t.contract.goal)).chars().take(58).collect();
        println!(
            "{:>4}  P{}  {:<9}  {goal}",
            t.id,
            t.priority,
            t.state.name()
        );
        if let (State::NeedsYou, Some(why)) = (t.state, &t.reason) {
            let why: String = clean(one_line(why)).chars().take(58).collect();
            println!("{:>21}  {why}", "");
        }
    }
    Ok(())
}

/// Removes control characters from text shown to the user, keeping line breaks. A tab
/// becomes a space.
/// Pure: no files, no state.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}

fn one_line(text: &str) -> &str {
    text.trim().lines().next().unwrap_or("")
}

/// The newest numbered run folder of a task, if any exists.
pub(crate) fn newest_run(conyard_home: &Path, id: i64) -> Option<PathBuf> {
    let dir = conyard_home.join("runs").join(id.to_string());
    let Ok(entries) = fs::read_dir(&dir) else {
        return None;
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let n = name.parse::<i64>().ok()?;
            (n.to_string() == name && entry.path().is_dir()).then_some(n)
        })
        .max()
        .map(|n| dir.join(n.to_string()))
}

/// Up to 8 newest steps from the agent's raw output, in the same shape as queue events (PLAN section 11).
fn recent_steps(conyard_home: &Path, id: i64) -> Vec<String> {
    let Some(dir) = newest_run(conyard_home, id) else {
        return Vec::new();
    };
    let Ok(bytes) = fs::read(dir.join("events.jsonl")) else {
        return Vec::new();
    };
    step_lines(&String::from_utf8_lossy(&bytes))
}

/// Turns the text of one `events.jsonl` into the newest step lines. Pure: no files, no state.
/// Unknown events, lines without a timestamp and a half-written last line are skipped.
/// Shared with `overview`, so the board shows the same steps as `conyard show`.
pub(crate) fn step_lines(text: &str) -> Vec<String> {
    let mut first: Option<u64> = None;
    let mut lines = Vec::new();
    for raw in text.lines() {
        let Ok(event) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let Some(t) = event["timestamp"].as_u64() else {
            continue;
        };
        // OpenCode reports epoch milliseconds; epoch seconds or plain milliseconds work too.
        let ms = if (1_000_000_000..100_000_000_000).contains(&t) {
            t * 1000
        } else {
            t
        };
        let seconds = ms.saturating_sub(*first.get_or_insert(ms)) / 1000;
        let part = &event["part"];
        let (tool, detail) = match event["type"].as_str() {
            Some("text") => (
                "says",
                part["text"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or(""),
            ),
            Some("tool_use") => {
                let input = &part["state"]["input"];
                let detail = ["command", "pattern", "path"]
                    .into_iter()
                    .find_map(|key| input[key].as_str())
                    .unwrap_or("");
                (part["tool"].as_str().unwrap_or("?"), detail)
            }
            _ => continue,
        };
        lines.push(step_line(seconds, tool, detail));
    }
    let oldest = lines.len().saturating_sub(8);
    lines[oldest..].to_vec()
}

fn step_line(seconds: u64, tool: &str, detail: &str) -> String {
    let text = format!("{:>7} s  {:<10} {}", seconds, tool, detail.trim());
    clean(&text)
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect()
}

/// Turns the text of one `result.json` into the review lines of `conyard show`:
/// one `Look closer` per flag, then the worker with its token counts (PLAN section 8, step 7).
/// Pure: no files, no state. Broken JSON gives no lines, and a missing file reads as empty.
fn result_lines(text: &str) -> Vec<String> {
    let Ok(result) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for flag in result["flags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        lines.push(format!("Look closer: {}", clean(flag).replace('\n', " ")));
    }
    let worker = clean(result["worker"].as_str().unwrap_or("an unknown worker")).replace('\n', " ");
    let count = |name: &str| result[name].as_u64().unwrap_or(0);
    lines.push(format!(
        "Worker {worker}: {} tokens in, {} tokens out.",
        count("tokens_in"),
        count("tokens_out"),
    ));
    lines
}

/// Turns the text of one `result.json` into the report card lines of `conyard show`
/// (PLAN section 8). Only a verified result has a card. Pure: no files, no state.
fn card_lines(contract: &Contract, text: &str, review: Option<CodeReview>) -> Vec<String> {
    let Ok(result) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(mut entries) = grades::card(contract, &result) else {
        return Vec::new();
    };
    grades::tell_review(&mut entries, review);
    let (worst, not_checked) = grades::summary(&entries);
    let mut lines = vec![format!(
        "Report card: worst grade {}, {not_checked} {} not checked.",
        worst.map_or("none", grades::Grade::name),
        if not_checked == 1 { "area" } else { "areas" }
    )];
    for entry in entries {
        lines.push(format!(
            "  {}: {} · {}",
            entry.area.name(),
            entry.grade.name(),
            entry.evidence
        ));
    }
    lines
}

/// The one line under a queued task's contract, from `waits::words` without the
/// doubled "waits for". A postponed task has no line here.
fn wait_line(waits: Option<&waits::Reason>) -> Option<String> {
    waits.and_then(waits::words).and_then(|words| {
        words
            .strip_prefix("waits for ")
            .map(|rest| format!("Waits for  {rest}"))
    })
}

/// The one line under a review card's contract, naming what GitHub's checks said
/// about its pull request. Pure: no files, no clock.
fn github_line(view: &overview::Overview, id: i64) -> Option<String> {
    let card = view.cards.iter().find(|c| c.id == id)?;
    if card.state != State::Review || card.pull_request.is_none() {
        return None;
    }
    let said = &card.ci.as_ref()?.said;
    let words = match view.held(card) {
        Some(overview::Held::Failed(words)) => {
            let link = match said {
                Ci::Failed(failed) => failed.first().and_then(|f| f.link.as_deref()),
                _ => None,
            };
            match link {
                Some(link) => format!("{words} ({link})"),
                None => words,
            }
        }
        Some(overview::Held::Waits(words)) => words,
        None => match said {
            Ci::Passed => "passed on GitHub".into(),
            Ci::Nothing => "none on GitHub".into(),
            _ => return None,
        },
    };
    Some(format!("Checks     {words}"))
}

/// `conyard show`
pub fn show(id: i64) -> Result<(), String> {
    let place = Place::find()?;
    let queue = Queue::open(&place.conyard_home)?;
    let t = queue.task(id)?;
    println!("Task {id} · P{} · {}", t.priority, t.state.name());
    println!("Project    {}", clean(&t.project));
    println!("Goal       {}", clean(&t.contract.goal));
    println!("Done when  {}", clean(&t.contract.done_when));
    println!("Paths      {}", clean(&t.contract.paths.join(", ")));
    if !t.contract.not.is_empty() {
        println!("Not        {}", clean(&t.contract.not.join(", ")));
    }
    if t.state == State::Queued {
        let merged = overview::merged_issues(Some(&queue));
        let reasons =
            overview::wait_reasons(&queue.tasks()?, &merged, queue.most_waiting(), unix_now());
        if let Some(line) = wait_line(reasons.get(&id)) {
            println!("{}", clean(&line));
        }
    }
    if t.state == State::Review
        && let Ok(view) = overview::read(&place.conyard_home)
        && let Some(line) = github_line(&view, id)
    {
        println!("{}", clean(&line));
    }
    if let Some(why) = &t.reason {
        println!("\n{}", clean(why));
    }
    println!();
    let events = queue.events(id)?;
    let first = events.first().map_or(0, |e| e.0);
    for (at, kind, data) in &events {
        println!("{:>7} s  {kind:<10} {}", at - first, clean(one_line(data)));
    }
    if matches!(t.state, State::Running | State::Checking) {
        for line in recent_steps(&place.conyard_home, id) {
            println!("{line}");
        }
    }
    if let Some(patch) = queue.patch(id)? {
        println!("\nPatch: {}", clean(&patch));
    }
    // A missing or unreadable result.json is silent, never an error.
    if let Some(dir) = newest_run(&place.conyard_home, id) {
        let text = fs::read_to_string(dir.join("result.json")).unwrap_or_default();
        for line in result_lines(&text) {
            println!("{line}");
        }
        let code_review = queue
            .summaries()?
            .into_iter()
            .find(|s| s.id == id)
            .and_then(|s| s.code_review);
        for line in card_lines(&t.contract, &text, code_review) {
            println!("{line}");
        }
    }
    match t.state {
        State::Review => {
            println!("Next: conyard publish {id}, conyard apply {id}, or conyard reject {id}")
        }
        State::NeedsYou => println!("Next: conyard retry {id}, or conyard cancel {id}"),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fixture, *};
    use crate::{ci::FailedCheck, overview::Card, queue::CiSeen};

    fn ci_card(id: i64, said: Ci, state: State, pr: bool) -> Card {
        Card {
            id,
            state,
            pull_request: pr.then(|| "https://github.com/o/r/pull/7".into()),
            ci: Some(CiSeen { said, at: None }),
            ..Card::default()
        }
    }

    fn board(cards: Vec<Card>) -> overview::Overview {
        overview::Overview {
            cards,
            workers: Vec::new(),
            broken: Vec::new(),
        }
    }

    fn failed(names: &[(&str, Option<&str>)]) -> Ci {
        Ci::Failed(
            names
                .iter()
                .map(|(name, link)| FailedCheck {
                    name: (*name).into(),
                    link: link.map(str::to_string),
                })
                .collect(),
        )
    }

    #[test]
    fn github_line_names_every_answer_of_githubs_checks() {
        let view = board(vec![
            ci_card(1, Ci::Passed, State::Review, true),
            ci_card(2, Ci::Nothing, State::Review, true),
            ci_card(3, Ci::Running, State::Review, true),
            ci_card(4, Ci::Unknown, State::Review, true),
            ci_card(5, failed(&[("build", None)]), State::Review, true),
            ci_card(
                6,
                failed(&[("build", Some("https://example.test/build"))]),
                State::Review,
                true,
            ),
            ci_card(
                7,
                failed(&[
                    ("build", Some("https://example.test/build")),
                    ("test", None),
                    ("lint", None),
                ]),
                State::Review,
                true,
            ),
        ]);
        assert_eq!(
            github_line(&view, 1),
            Some("Checks     passed on GitHub".into())
        );
        assert_eq!(
            github_line(&view, 2),
            Some("Checks     none on GitHub".into())
        );
        assert_eq!(
            github_line(&view, 3),
            Some("Checks     GitHub is checking".into())
        );
        assert_eq!(
            github_line(&view, 4),
            Some("Checks     What GitHub's checks say is not known yet".into())
        );
        assert_eq!(
            github_line(&view, 5),
            Some("Checks     GitHub: build failed".into())
        );
        assert_eq!(
            github_line(&view, 6),
            Some("Checks     GitHub: build failed (https://example.test/build)".into())
        );
        assert_eq!(
            github_line(&view, 7),
            Some("Checks     GitHub: build and 2 more failed (https://example.test/build)".into())
        );
        assert_eq!(github_line(&view, 8), None);
    }

    #[test]
    fn github_line_needs_a_review_card_with_a_pull_request_and_ci() {
        let view = board(vec![
            ci_card(1, Ci::Passed, State::Review, false),
            ci_card(2, Ci::Running, State::Review, false),
            ci_card(3, failed(&[("build", None)]), State::Review, false),
            ci_card(4, Ci::Passed, State::Queued, true),
            ci_card(5, Ci::Running, State::Running, true),
            ci_card(6, failed(&[("build", None)]), State::Merged, true),
            Card {
                id: 7,
                state: State::Review,
                pull_request: Some("https://github.com/o/r/pull/7".into()),
                ..Card::default()
            },
        ]);
        for id in 1..=7 {
            assert_eq!(github_line(&view, id), None, "card {id}");
        }
    }

    #[test]
    fn wait_line_uses_the_words_without_the_doubled_waits_for() {
        assert_eq!(
            wait_line(Some(&waits::Reason::After(12))),
            Some("Waits for  issue #12".into())
        );
        assert_eq!(
            wait_line(Some(&waits::Reason::Held(7, "src/queue.rs".into()))),
            Some("Waits for  #7 (queue.rs)".into())
        );
        assert_eq!(
            wait_line(Some(&waits::Reason::FreeWorker)),
            Some("Waits for  a free worker".into())
        );
        assert_eq!(wait_line(Some(&waits::Reason::Until(100))), None);
        assert_eq!(wait_line(None), None);
    }

    #[test]
    fn step_lines_of_the_recorded_sample() {
        let lines = step_lines(include_str!("../../tests/fixtures/opencode-fix.jsonl"));
        assert_eq!(lines.len(), 8);
        assert_eq!(lines[0], "      4 s  edit       calc.py");
        assert_eq!(lines[1], "      7 s  shell      conyard-check .");
        assert_eq!(lines[2], "     12 s  shell      conyard-check");
        assert_eq!(lines[3], "     16 s  glob       **/*conyard*");
        assert_eq!(lines[4], "     19 s  shell      ls .");
        assert_eq!(lines[5], "     23 s  read       ..");
        assert_eq!(lines[6], "     27 s  read       calc.py");
        assert!(
            lines[7].starts_with("     31 s  says       Fixed `calc.py`"),
            "{}",
            lines[7]
        );
        assert!(!lines.iter().any(|l| l.contains("I'll start")));
        for line in &lines {
            assert!(line.chars().count() <= 80, "{line}");
            assert!(!line.chars().any(char::is_control), "{line}");
        }
    }

    #[test]
    fn step_lines_tolerate_odd_lines_and_cut_to_80_chars() {
        use serde_json::json;
        let mut text = json!({
            "type": "step_start",
            "timestamp": 1_798_458_375_103_u64,
            "part": {}
        })
        .to_string();
        text.push('\n');
        text.push_str(
            &json!({
                "type": "tool_use",
                "timestamp": 1_798_458_375_603_u64,
                "part": {
                    "tool": "shell",
                    "state": {"input": {"command": format!("conyard-check\t{}", "x".repeat(100))}}
                }
            })
            .to_string(),
        );
        text.push('\n');
        text.push_str(
            &json!({
                "type": "text",
                "timestamp": 1_798_458_376_103_u64,
                "part": {"text": "hello\u{001b}[31m there\nsecond line"}
            })
            .to_string(),
        );
        text.push_str("\n{\"type\":\"tool_use\",\"timestamp\":1798458377");

        let lines = step_lines(&text);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0].chars().count(), 80);
        assert!(
            lines[0].starts_with("      0 s  shell      conyard-check"),
            "{}",
            lines[0]
        );
        assert_eq!(lines[1], "      1 s  says       hello[31m there");
        assert!(!lines.iter().any(|l| l.contains("second line")));
        assert!(!lines.iter().any(|l| l.chars().any(char::is_control)));
    }

    #[test]
    fn step_lines_skip_an_event_without_a_time_between_two_with_one() {
        use serde_json::json;
        let text = format!(
            "{}\n{}\n{}",
            json!({"type": "tool_use", "timestamp": 1_798_458_375_103_u64,
                   "part": {"tool": "read", "state": {"input": {"path": "calc.py"}}}}),
            json!({"type": "text", "part": {"text": "no time here"}}),
            json!({"type": "tool_use", "timestamp": 1_798_458_376_103_u64,
                   "part": {"tool": "shell", "state": {"input": {"command": "ls ."}}}})
        );
        assert_eq!(
            step_lines(&text),
            vec![
                "      0 s  read       calc.py",
                "      1 s  shell      ls ."
            ]
        );
    }

    #[test]
    fn step_line_shows_a_tab_as_one_space_and_cuts_after_that() {
        assert_eq!(
            step_line(3, "shell", "git\tstatus"),
            "      3 s  shell      git status"
        );
        assert_eq!(
            step_line(1, "shell", "a\u{0007}b"),
            "      1 s  shell      ab"
        );
        assert_eq!(step_line(1, "shell", &"x".repeat(100)).chars().count(), 80);
    }

    #[test]
    fn clean_removes_control_characters_and_keeps_line_breaks_and_letters() {
        let dirty = "Fix\t\u{001b}[31mcaf\u{0007}é\r\nПривет 日本語\nline two";
        let text = clean(dirty);
        assert_eq!(text, "Fix [31mcafé\nПривет 日本語\nline two");
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'));
    }

    #[test]
    fn result_lines_lists_each_flag_and_the_worker() {
        use serde_json::json;
        let text = json!({
            "worker": "local",
            "flags": ["it adds a marker that skips tests", "it deletes old/calc.py"],
            "tokens_in": 1234_u64,
            "tokens_out": 567_u64,
        })
        .to_string();
        assert_eq!(
            result_lines(&text),
            vec![
                "Look closer: it adds a marker that skips tests".to_string(),
                "Look closer: it deletes old/calc.py".to_string(),
                "Worker local: 1234 tokens in, 567 tokens out.".to_string(),
            ]
        );
    }

    #[test]
    fn result_lines_without_flags_show_only_the_worker() {
        use serde_json::json;
        let text =
            json!({"worker": "small", "tokens_in": 10_u64, "tokens_out": 20_u64}).to_string();
        assert_eq!(
            result_lines(&text),
            vec!["Worker small: 10 tokens in, 20 tokens out.".to_string()]
        );
    }

    #[test]
    fn result_lines_put_a_worker_name_with_a_line_end_on_one_line() {
        use serde_json::json;
        let text = json!({"worker": "local\nmachine", "tokens_in": 5_u64, "tokens_out": 6_u64})
            .to_string();
        let lines = result_lines(&text);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0], "Worker local machine: 5 tokens in, 6 tokens out.");
    }

    #[test]
    fn result_lines_of_broken_json_are_empty() {
        let odd = r#"{"worker":"w","flags":["it deletes a\u001b[2J\nb"]}"#;
        assert_eq!(result_lines(odd)[0], "Look closer: it deletes a[2J b");
        assert!(result_lines("not json at all").is_empty());
        assert!(result_lines("").is_empty());
        assert!(result_lines("{\"worker\": \"local\", \"flags\": [").is_empty());
    }

    #[test]
    fn card_lines_grade_a_verified_result_and_skip_an_unverified_one() {
        use serde_json::json;
        let contract =
            Contract::parse("goal='g'\ndone_when='d'\nkind='code'\nbug=true\npaths=['src/a.rs']\n")
                .unwrap();
        let verified = json!({
            "verified": true,
            "flags": ["it adds a marker that skips tests"],
            "worker": "local",
            "tokens_in": 10,
            "tokens_out": 20,
        })
        .to_string();
        let lines = card_lines(&contract, &verified, None);
        assert_eq!(lines.len(), 8, "{lines:?}");
        assert_eq!(
            lines[0],
            "Report card: worst grade weak, 2 areas not checked."
        );
        assert_eq!(
            lines[1],
            "  goal: proven · A new test failed on the old code, so the change is needed."
        );
        assert!(
            lines
                .iter()
                .any(|l| l == "  code quality: weak · The change adds a marker that skips tests.")
        );
        assert_eq!(
            lines[7],
            "  independent review: not checked · No independent review of the change was recorded."
        );
        assert!(card_lines(&contract, &json!({"verified": false}).to_string(), None).is_empty());
        assert!(card_lines(&contract, "not json", None).is_empty());
    }

    #[test]
    fn the_newest_run_folder_result_is_read_and_broken_is_silent() {
        let mut f = Fixture::new();
        let id = f.add("flags");
        // No run folder at all: nothing to read, and not an error.
        assert!(newest_run(&f.place.conyard_home, id).is_none());
        fs::create_dir_all(f.place.run_dir(id, 1)).unwrap();
        fs::write(f.place.run_dir(id, 1).join("result.json"), "{broken").unwrap();
        let dir = newest_run(&f.place.conyard_home, id).unwrap();
        assert!(
            result_lines(&fs::read_to_string(dir.join("result.json")).unwrap_or_default())
                .is_empty()
        );
        // The newest folder wins.
        fs::create_dir_all(f.place.run_dir(id, 2)).unwrap();
        fs::write(
            f.place.run_dir(id, 2).join("result.json"),
            r#"{"worker": "local", "flags": ["it deletes x"], "tokens_in": 5, "tokens_out": 6}"#,
        )
        .unwrap();
        let dir = newest_run(&f.place.conyard_home, id).unwrap();
        assert_eq!(
            result_lines(&fs::read_to_string(dir.join("result.json")).unwrap_or_default()),
            vec![
                "Look closer: it deletes x".to_string(),
                "Worker local: 5 tokens in, 6 tokens out.".to_string(),
            ]
        );
    }

    #[test]
    fn recent_steps_reads_the_newest_run_folder_or_nothing() {
        let mut f = Fixture::new();
        let id = f.add("steps");
        assert!(recent_steps(&f.place.conyard_home, id).is_empty());
        fs::create_dir_all(f.place.run_dir(id, 1)).unwrap();
        fs::write(f.place.run_dir(id, 1).join("events.jsonl"), "not json").unwrap();
        assert!(recent_steps(&f.place.conyard_home, id).is_empty());
        fs::create_dir_all(f.place.run_dir(id, 2)).unwrap();
        let sample = include_str!("../../tests/fixtures/opencode-fix.jsonl");
        fs::write(f.place.run_dir(id, 2).join("events.jsonl"), sample).unwrap();
        assert_eq!(recent_steps(&f.place.conyard_home, id), step_lines(sample));
    }
}
