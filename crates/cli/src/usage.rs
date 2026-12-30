//! `conyard usage`: what each worker really used in three spans of time.

use conyard_engine::{meter, queue::Queue, reasons::step_ins, settings};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const WATCH_EVERY: Duration = Duration::from_secs(5);
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// `conyard usage`, printed again every five seconds with `--watch` until Ctrl-C.
pub async fn run(watch: bool) -> Result<bool, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let conyard_home = settings::conyard_home(Path::new(&home));
    loop {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs() as i64;
        for line in snapshot(&conyard_home, now)? {
            println!("{line}");
        }
        io::stdout().flush().map_err(|e| e.to_string())?;
        if !watch {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(WATCH_EVERY) => {}
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    Ok(true)
}

/// Reads the meter for the three spans and makes the lines to print.
fn snapshot(conyard_home: &Path, now: i64) -> Result<Vec<String>, String> {
    let day = now - now.rem_euclid(DAY);
    let spans = [
        ("last hour", now - HOUR, now),
        ("today (UTC)", day, now),
        ("last 30 days", now - 30 * DAY, now),
    ];
    let mut data: Vec<(&str, Vec<meter::Used>)> = Vec::new();
    for (label, from, to) in spans {
        let used = if conyard_home.join("conyard.db").exists() {
            meter::by_worker(conyard_home, from, to)?
        } else {
            Vec::new()
        };
        data.push((label, used));
    }
    let refs: Vec<(&str, &[meter::Used])> = data
        .iter()
        .map(|(label, used)| (*label, used.as_slice()))
        .collect();
    let mut out = lines(&refs);
    // One more line must not cost the reader the numbers above it.
    match recent_merged_line(conyard_home, now) {
        Ok(line) => out.extend(line),
        Err(why) => out.push(format!("The merged tasks could not be counted: {why}")),
    }
    Ok(out)
}

/// The merged-tasks line for the last 30 days, or nothing without a database
/// or without tasks merged in that span.
fn recent_merged_line(conyard_home: &Path, now: i64) -> Result<Option<String>, String> {
    if !conyard_home.join("conyard.db").exists() {
        return Ok(None);
    }
    let queue = Queue::open_read_only(conyard_home)?;
    let from = now - 30 * DAY;
    let mut histories = Vec::new();
    for task in queue.tasks()? {
        let events = queue.events(task.id)?;
        let merged_recently = events
            .last()
            .is_some_and(|(at, kind, _)| kind == "merged" && (from..=now).contains(at));
        if merged_recently {
            histories.push(step_ins::of_task(&events));
        }
    }
    Ok(merged_text(&step_ins::tally(&histories)))
}

/// The merged-tasks line from step-in counts. Pure: no clock, no files.
fn merged_text(summary: &step_ins::Summary) -> Option<String> {
    if summary.total == 0 {
        return None;
    }
    let word = if summary.total == 1 { "task" } else { "tasks" };
    let mut line = format!(
        "Merged in the last 30 days: {} {}, {} needed nobody in Conyard.",
        summary.total, word, summary.nobody
    );
    if !summary.kinds.is_empty() {
        let common: Vec<String> = summary
            .kinds
            .iter()
            .map(|(kind, times)| format!("{} {}", kind.name(), times))
            .collect();
        line.push_str(&format!(" Most common: {}", common.join(", ")));
    }
    Some(line)
}

/// One block per worker with one line for each span. Pure: no clock, no files.
pub fn lines(spans: &[(&str, &[meter::Used])]) -> Vec<String> {
    let names: BTreeSet<&str> = spans
        .iter()
        .flat_map(|(_, used)| used.iter().map(|u| u.worker.as_str()))
        .collect();
    let mut out = Vec::new();
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            out.push(String::new());
        }
        out.push((*name).to_string());
        for (label, used) in spans {
            let entry = used.iter().find(|u| u.worker == *name);
            let (requests, refused, tokens_in, tokens_out, reported, unknown) = match entry {
                Some(u) => (
                    u.usage.requests,
                    u.usage.refused,
                    u.usage.tokens_in,
                    u.usage.tokens_out,
                    u.cost,
                    u.unknown_runs,
                ),
                None => (0, 0, Some(0), Some(0), None, 0),
            };
            let line = format!(
                "{} requests, {} refused, {}{} in, {} out, {}{}",
                requests,
                refused,
                if unknown > 0 { "at least " } else { "" },
                tokens(tokens_in),
                tokens(tokens_out),
                cost(reported),
                unknown_note(unknown)
            );
            out.push(format!("  {:<14}{}", format!("{label}:"), line));
        }
    }
    out
}

/// Runs without a log make the token sums lower bounds and get named at the end.
fn unknown_note(runs: usize) -> String {
    if runs == 0 {
        return String::new();
    }
    let word = if runs == 1 { "run" } else { "runs" };
    format!(", {runs} {word} unknown")
}

fn tokens(value: Option<u64>) -> String {
    value.map(short).unwrap_or_else(|| "unknown".into())
}

/// A reported cost of zero means the provider did not report one.
fn cost(value: Option<f64>) -> String {
    match value.filter(|c| c.is_finite() && *c > 0.0) {
        Some(c) if c >= 0.01 => format!("${c:.2}"),
        Some(c) => format!("${c:.4}"),
        None => "none reported".into(),
    }
}

/// Shortens large numbers: 1_200_000 becomes `1.2M`, 1_000 becomes `1K`.
fn short(n: u64) -> String {
    const UNITS: [&str; 4] = ["K", "M", "B", "T"];
    if n < 1_000 {
        return n.to_string();
    }
    let mut value = n as f64 / 1_000.0;
    let mut unit = 0;
    while value >= 1_000.0 && unit + 1 < UNITS.len() {
        value /= 1_000.0;
        unit += 1;
    }
    let text = format!("{value:.1}");
    let text = text.strip_suffix(".0").unwrap_or(&text);
    if text == "1000" && unit + 1 < UNITS.len() {
        return format!("1{}", UNITS[unit + 1]);
    }
    format!("{text}{}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use conyard_engine::usage::Total;

    fn used(
        worker: &str,
        requests: u64,
        refused: u64,
        tokens_in: Option<u64>,
        tokens_out: Option<u64>,
        cost: Option<f64>,
    ) -> meter::Used {
        meter::Used {
            worker: worker.into(),
            attempts: 1,
            usage: Total {
                requests,
                refused,
                tokens_in,
                tokens_out,
            },
            cost,
            unknown_runs: 0,
        }
    }

    #[test]
    fn a_normal_worker_shows_all_three_spans_and_shortens_large_numbers() {
        let hour = [used("fix", 2, 1, Some(1_200), Some(300), Some(0.4))];
        let day = [used("fix", 10, 2, Some(6_400), Some(1_100), Some(1.2))];
        let month = [used(
            "fix",
            40,
            3,
            Some(1_200_000),
            Some(54_300),
            Some(4.85),
        )];
        assert_eq!(
            lines(&[
                ("last hour", &hour),
                ("today", &day),
                ("last 30 days", &month),
            ]),
            [
                "fix",
                "  last hour:    2 requests, 1 refused, 1.2K in, 300 out, $0.40",
                "  today:        10 requests, 2 refused, 6.4K in, 1.1K out, $1.20",
                "  last 30 days: 40 requests, 3 refused, 1.2M in, 54.3K out, $4.85",
            ]
        );
    }

    #[test]
    fn unknown_tokens_read_unknown() {
        let hour = [used("fix", 1, 0, None, Some(50), Some(0.2))];
        assert_eq!(
            lines(&[("last hour", &hour)]),
            [
                "fix",
                "  last hour:    1 requests, 0 refused, unknown in, 50 out, $0.20",
            ]
        );
        assert_eq!(short(1_000), "1K");
        assert_eq!(short(999_999), "1M");
    }

    #[test]
    fn a_cost_of_zero_or_missing_reads_none_reported() {
        let hour = [used("fix", 1, 0, Some(10), Some(5), Some(0.0))];
        let day = [used("fix", 2, 0, Some(20), Some(10), None)];
        assert_eq!(
            lines(&[("last hour", &hour), ("today", &day)]),
            [
                "fix",
                "  last hour:    1 requests, 0 refused, 10 in, 5 out, none reported",
                "  today:        2 requests, 0 refused, 20 in, 10 out, none reported",
            ]
        );
    }

    #[test]
    fn one_unknown_run_marks_the_tokens_as_a_lower_bound() {
        let hour = [meter::Used {
            unknown_runs: 1,
            ..used("fix", 2, 0, Some(1_200), Some(300), Some(0.4))
        }];
        assert_eq!(
            lines(&[("last hour", &hour)]),
            [
                "fix",
                "  last hour:    2 requests, 0 refused, at least 1.2K in, 300 out, $0.40, 1 run unknown",
            ]
        );
    }

    #[test]
    fn two_unknown_runs_read_runs_in_plural() {
        let hour = [meter::Used {
            unknown_runs: 2,
            ..used("fix", 3, 1, Some(10), Some(5), None)
        }];
        assert_eq!(
            lines(&[("last hour", &hour)]),
            [
                "fix",
                "  last hour:    3 requests, 1 refused, at least 10 in, 5 out, none reported, 2 runs unknown",
            ]
        );
    }

    #[test]
    fn no_unknown_runs_reads_exact_numbers() {
        let hour = [used("fix", 2, 0, Some(10), Some(5), Some(0.2))];
        assert_eq!(
            lines(&[("last hour", &hour)]),
            [
                "fix",
                "  last hour:    2 requests, 0 refused, 10 in, 5 out, $0.20",
            ]
        );
    }

    #[test]
    fn no_workers_prints_nothing() {
        assert!(lines(&[]).is_empty());
        assert!(lines(&[("last hour", &[])]).is_empty());
    }

    #[test]
    fn the_line_counts_merged_tasks_of_the_last_thirty_days() {
        use conyard_engine::{
            intake::Contract,
            queue::{Ending, New, Owner, State},
        };
        let home = tempfile::tempdir().unwrap();
        assert_eq!(recent_merged_line(home.path(), 0), Ok(None));
        let mut queue = Queue::open(home.path()).unwrap();
        let mut review = |key: &str| {
            let text = format!("goal='g'\ndone_when='d'\npaths=['{key}']\nkind='code'\n");
            let new = New {
                project: Path::new("/p"),
                source: "test",
                source_key: key,
                contract: &Contract::parse(&text).unwrap(),
                worker: None,
                priority: 2,
            };
            let id = queue.add(&new).unwrap().0;
            let owner = Owner {
                pid: 1,
                started: "now".into(),
            };
            let start = |_: &_| Ok(("w".to_string(), "base".to_string()));
            let claim = queue.claim(Some(id), &owner, start).unwrap().unwrap();
            let ending = Ending {
                state: State::Review,
                reason: None,
                session: None,
                patch: None,
                tokens_in: 0,
                tokens_out: 0,
            };
            queue.step(&claim, State::Checking).unwrap();
            queue.finish(&claim, &ending).unwrap();
            id
        };
        let merged = review("a");
        review("b");
        queue.decide(merged, State::Merged, None).unwrap();
        let at = queue.events(merged).unwrap().last().unwrap().0;
        let line = |now| recent_merged_line(home.path(), now).unwrap();
        let one = "Merged in the last 30 days: 1 task, 1 needed nobody in Conyard.";
        assert_eq!(line(at).as_deref(), Some(one));
        assert_eq!(line(at + 30 * DAY).as_deref(), Some(one));
        assert_eq!(line(at + 30 * DAY + 1), None);
    }

    #[test]
    fn no_merged_tasks_left_out_the_line() {
        assert_eq!(merged_text(&step_ins::Summary::default()), None);
    }

    #[test]
    fn all_merged_tasks_needed_nobody() {
        let summary = step_ins::Summary {
            nobody: 3,
            total: 3,
            kinds: Vec::new(),
        };
        assert_eq!(
            merged_text(&summary),
            Some("Merged in the last 30 days: 3 tasks, 3 needed nobody in Conyard.".into())
        );
    }

    #[test]
    fn some_merged_tasks_needed_somebody() {
        let summary = step_ins::Summary {
            nobody: 9,
            total: 12,
            kinds: vec![
                (step_ins::StepIn::StartedAgain, 2),
                (step_ins::StepIn::ContractChanged, 1),
            ],
        };
        assert_eq!(
            merged_text(&summary),
            Some(
                "Merged in the last 30 days: 12 tasks, 9 needed nobody in Conyard. \
                 Most common: started again 2, contract changed 1"
                    .into()
            )
        );
    }

    #[test]
    fn one_merged_task_reads_singular() {
        let summary = step_ins::Summary {
            nobody: 1,
            total: 1,
            kinds: Vec::new(),
        };
        assert_eq!(
            merged_text(&summary),
            Some("Merged in the last 30 days: 1 task, 1 needed nobody in Conyard.".into())
        );
        let summary = step_ins::Summary {
            nobody: 0,
            total: 1,
            kinds: vec![(step_ins::StepIn::StartedAgain, 1)],
        };
        assert_eq!(
            merged_text(&summary),
            Some(
                "Merged in the last 30 days: 1 task, 0 needed nobody in Conyard. \
                 Most common: started again 1"
                    .into()
            )
        );
    }
}
