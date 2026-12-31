//! Reads how much of a plan a run used (#59).
//!
//! Claude reports its usage windows in `rate_limit_event` lines of
//! `claude -p --output-format stream-json`. Unknown fields are tolerated, and a
//! missing percentage stays unknown rather than becoming zero (PLAN section 6).
//!
//! OpenCode steps are read from the recorded event lines of
//! `opencode run --format json`: a `step_finish` line is a request with its
//! tokens, a `retry` line is a refused request, and `total` counts the
//! requests of a span of time. A missing token number stays unknown rather
//! than becoming zero.
//!
//! The headers of an answer can also tell us what a provider still allows.
//! Resets are read as a duration from `now`, and a missing or broken header
//! stays unknown rather than becoming zero (PLAN section 6).

use serde_json::{Map, Value};

/// What the headers of a provider answer say is still left.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Left {
    pub requests: Option<u64>,
    pub requests_limit: Option<u64>,
    pub tokens: Option<u64>,
    pub tokens_limit: Option<u64>,
    /// Unix seconds when the allowance resets, rounded up.
    pub resets_at: Option<i64>,
}

/// Reads remaining allowance from the headers of a provider answer.
///
/// Names are matched without regard to case. A reset may be a number of
/// seconds or a duration such as `2m59.56s`, `7.66s`, `120ms` or `1h2m`.
/// `resets_at` is the later of the reset headers, in Unix seconds rounded up.
/// Unknown or broken values stay `None`, never zero.
pub fn left(headers: &[(String, String)], now: i64) -> Left {
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    let mut resets: Vec<i64> = Vec::new();
    for name in [
        "x-ratelimit-reset-requests",
        "x-ratelimit-reset-tokens",
        "retry-after",
    ] {
        if let Some(at) = header(name).and_then(|value| reset_from(value, now)) {
            resets.push(at);
        }
    }
    Left {
        requests: header("x-ratelimit-remaining-requests").and_then(count),
        requests_limit: header("x-ratelimit-limit-requests").and_then(count),
        tokens: header("x-ratelimit-remaining-tokens").and_then(count),
        tokens_limit: header("x-ratelimit-limit-tokens").and_then(count),
        resets_at: resets.into_iter().max(),
    }
}

/// When a provider that refused because its plan is used up works again, in Unix seconds.
///
/// `retry-after` is its own answer to that. Without it the limit with nothing left counts,
/// and with two of them the later one. If a used-up limit names no time, the answer is
/// unknown. When no header says which limit is used up, the earliest reset is taken: asking
/// too early costs one refusal, waiting for the wrong limit could cost days.
pub fn works_again_at(headers: &[(String, String)], now: i64) -> Option<i64> {
    let only = |names: &[&str]| {
        let wanted = |key: &str| names.iter().any(|name| key.eq_ignore_ascii_case(name));
        let headers = headers.iter().filter(|(key, _)| wanted(key));
        left(&headers.cloned().collect::<Vec<_>>(), now).resets_at
    };
    if let Some(at) = only(&["retry-after"]) {
        return Some(at);
    }
    let all = left(headers, now);
    let limits = [
        (all.requests, only(&["x-ratelimit-reset-requests"])),
        (all.tokens, only(&["x-ratelimit-reset-tokens"])),
    ];
    let used_up = |(rest, _): &&(Option<u64>, Option<i64>)| *rest == Some(0);
    if limits.iter().any(|limit| used_up(&limit)) {
        let times: Option<Vec<i64>> = limits.iter().filter(used_up).map(|(_, at)| *at).collect();
        return times?.into_iter().max();
    }
    limits.iter().filter_map(|(_, at)| *at).min()
}

fn count(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('+') {
        return None;
    }
    raw.parse().ok()
}

/// Seconds until a reset, as a plain number or a duration of h, m, s and ms.
fn seconds(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        let value: f64 = raw.parse().ok()?;
        return (value.is_finite() && value >= 0.0).then_some(value);
    }
    let mut total = 0.0;
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if i == start {
            return None;
        }
        let amount: f64 = raw[start..i].parse().ok()?;
        let (unit, scale) = match &bytes[i..] {
            [b'm', b's', ..] => ("ms", 0.001),
            [b'h', ..] => ("h", 3_600.0),
            [b'm', ..] => ("m", 60.0),
            [b's', ..] => ("s", 1.0),
            _ => return None,
        };
        total += amount * scale;
        i += unit.len();
    }
    (total.is_finite() && total >= 0.0).then_some(total)
}

fn reset_from(raw: &str, now: i64) -> Option<i64> {
    let rounded = seconds(raw)?.ceil();
    if !rounded.is_finite() || rounded >= i64::MAX as f64 {
        return None;
    }
    now.checked_add(rounded as i64)
}

/// One usage window of a plan, such as the 5-hour or weekly window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Window {
    pub name: String,
    /// Percentage of the window used, when the CLI reported one.
    pub used_percent: Option<f64>,
    /// Unix seconds when the window resets, when reported.
    pub resets_at: Option<i64>,
}

/// The windows reported by one line, plus our own token counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub windows: Vec<Window>,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

impl Usage {
    pub fn from_claude(line: &str) -> Option<Self> {
        from_claude(line)
    }

    pub fn estimate(tokens: u64, allowance: Option<u64>) -> Option<f64> {
        estimate(tokens, allowance)
    }

    pub fn may_start(windows: &[Window], limit: f64) -> Result<Option<String>, String> {
        may_start(windows, limit)
    }
}

/// Reads one `rate_limit_event` line of `claude -p --output-format stream-json`.
/// Returns `None` for broken lines and other event types; a `rate_limit_event`
/// with missing numbers still yields a window whose numbers are `None`.
pub fn from_claude(line: &str) -> Option<Usage> {
    let event: Value = serde_json::from_str(line).ok()?;
    if event["type"].as_str() != Some("rate_limit_event") {
        return None;
    }

    let mut infos: Vec<&Value> = Vec::new();
    for candidate in [
        &event["event"]["rate_limit_info"],
        &event["rate_limit_info"],
        &event["event"]["rate_limits"],
        &event["rate_limits"],
        &event["event"],
    ] {
        match candidate {
            Value::Array(items) => infos.extend(items),
            Value::Object(map) if !map.is_empty() => infos.push(candidate),
            _ => {}
        }
    }

    let windows: Vec<Window> = infos.iter().filter_map(|info| window_from(info)).collect();
    if windows.is_empty() {
        return None;
    }

    let usage = &event["message"]["usage"];
    let tokens_in = usage["input_tokens"]
        .as_u64()
        .or_else(|| event["usage"]["input_tokens"].as_u64())
        .or_else(|| event["tokens_in"].as_u64())
        .unwrap_or(0);
    let tokens_out = usage["output_tokens"]
        .as_u64()
        .or_else(|| event["usage"]["output_tokens"].as_u64())
        .or_else(|| event["tokens_out"].as_u64())
        .unwrap_or(0);

    Some(Usage {
        windows,
        tokens_in,
        tokens_out,
    })
}

/// A percentage only when an allowance is known; zero allowance is unknown too.
pub fn estimate(tokens: u64, allowance: Option<u64>) -> Option<f64> {
    let allowance = allowance.filter(|a| *a > 0)?;
    Some(tokens as f64 * 100.0 / allowance as f64)
}

/// Whether a new run may start with every known window below `limit` percent.
///
/// A window with an unknown percentage is not treated as 0: the start is
/// allowed with a note in `Ok(Some(..))`, so the caller can fall back to our
/// own token counts instead of believing usage is empty.
pub fn may_start(windows: &[Window], limit: f64) -> Result<Option<String>, String> {
    let mut unknown = Vec::new();
    for window in windows {
        match window.used_percent.filter(|p| p.is_finite()) {
            Some(used) if used >= limit => {
                return Err(format!(
                    "{} usage is {}%, at or above the {}% limit",
                    window.name, used, limit
                ));
            }
            Some(_) => {}
            None => unknown.push(window.name.as_str()),
        }
    }
    if unknown.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "{} usage is unknown (not 0%); fall back to counted tokens",
        unknown.join(", ")
    )))
}

/// One short line for a window, e.g. `5-hour: 52% used, resets in 1h 05m`.
///
/// The percentage is a whole number. A window without a percentage reads as
/// `usage unknown`, never as 0% (PLAN section 6), and a reset time already
/// passed reads as `resets now`. No reset time means no reset part.
pub fn describe(window: &Window, now: i64) -> String {
    let used = match window.used_percent.filter(|p| p.is_finite() && *p >= 0.0) {
        Some(used) => format!("{:.0}% used", used),
        None => return format!("{}: usage unknown", window.name),
    };
    match window.resets_at {
        Some(at) if at > now => format!(
            "{}: {}, resets in {}",
            window.name,
            used,
            format_reset_in(at - now)
        ),
        Some(_) => format!("{}: {}, resets now", window.name, used),
        None => format!("{}: {}", window.name, used),
    }
}

/// A remaining time as `1h 05m`, or `2d 3h` when a day or more is left.
fn format_reset_in(seconds: i64) -> String {
    let days = seconds / 86_400;
    if days > 0 {
        return format!("{days}d {}h", (seconds % 86_400) / 3_600);
    }
    format!("{}h {:02}m", seconds / 3_600, (seconds % 3_600) / 60)
}

fn window_from(info: &Value) -> Option<Window> {
    let map = info.as_object()?;
    let name = ["rateLimitType", "rate_limit_type", "window", "name"]
        .into_iter()
        .find_map(|key| map.get(key).and_then(Value::as_str))
        .unwrap_or("unknown");
    let used_percent = percent(map);
    let resets_at = resets_at(map);
    if name == "unknown" && used_percent.is_none() && resets_at.is_none() {
        return None;
    }
    Some(Window {
        name: name.to_string(),
        used_percent,
        resets_at,
    })
}

fn percent(map: &Map<String, Value>) -> Option<f64> {
    for key in ["used_percent", "usedPercent", "percent", "percentage"] {
        if let Some(value) = map.get(key).and_then(Value::as_f64) {
            return finite_percent(value);
        }
    }
    // Claude reports `utilization` as a 0..1 fraction.
    let utilization = map.get("utilization").and_then(Value::as_f64)?;
    let as_percent = if utilization <= 1.0 {
        utilization * 100.0
    } else {
        utilization
    };
    finite_percent(as_percent)
}

fn finite_percent(value: f64) -> Option<f64> {
    (value.is_finite() && value >= 0.0).then_some(value)
}

fn resets_at(map: &Map<String, Value>) -> Option<i64> {
    let raw = map
        .get("resetsAt")
        .or_else(|| map.get("resets_at"))
        .or_else(|| map.get("reset_at"))?;
    let number = raw
        .as_i64()
        .or_else(|| raw.as_u64().and_then(|n| i64::try_from(n).ok()))
        .or_else(|| raw.as_f64().filter(|f| f.is_finite()).map(|f| f as i64))
        .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<i64>().ok()))?;
    // Claude reports epoch milliseconds; store Unix seconds.
    Some(if number.abs() > 100_000_000_000 {
        number / 1000
    } else {
        number
    })
}

/// One recorded OpenCode step: a request the run made, or one it refused.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// Unix seconds when the step finished or was refused. The event's
    /// `timestamp` is epoch milliseconds; it is stored as seconds.
    pub time: i64,
    /// Tokens read into the model, when the event reported them.
    pub tokens_in: Option<u64>,
    /// Tokens the model wrote, when the event reported them.
    pub tokens_out: Option<u64>,
    /// True when the run refused the request instead of spending tokens on it.
    pub refused: bool,
}

/// Counts of the requests inside one span of time.
#[derive(Debug, Clone, PartialEq)]
pub struct Total {
    pub requests: u64,
    pub refused: u64,
    /// Tokens read in. `None` when any counted request that was not refused
    /// lacks the number, so missing data never looks like zero; with no
    /// requests in the span it is `Some(0)`.
    pub tokens_in: Option<u64>,
    /// Tokens written, with the same rule as `tokens_in`.
    pub tokens_out: Option<u64>,
}

/// Reads one event line of `opencode run --format json`.
///
/// A `step_finish` line is a request: tokens in are `part.tokens.input` plus
/// `part.tokens.cache.read`, tokens out are `part.tokens.output` plus
/// `part.tokens.reasoning`. A `retry` line is a refused request without
/// tokens. Every other event, every broken line, and any line without a
/// millisecond `timestamp` is `None`. Unknown fields are tolerated; a missing
/// token number stays `None` rather than becoming zero.
pub fn from_opencode(line: &str) -> Option<Request> {
    let event: Value = serde_json::from_str(line).ok()?;
    let time = event["timestamp"].as_i64()?.checked_div(1_000)?;
    match event["type"].as_str() {
        Some("step_finish") => {
            let tokens = &event["part"]["tokens"];
            Some(Request {
                time,
                tokens_in: token_sum(&tokens["input"], &tokens["cache"]["read"]),
                tokens_out: token_sum(&tokens["output"], &tokens["reasoning"]),
                refused: false,
            })
        }
        Some("retry") => Some(Request {
            time,
            tokens_in: None,
            tokens_out: None,
            refused: true,
        }),
        _ => None,
    }
}

/// The sum of two token numbers; `None` when either number is missing.
fn token_sum(a: &Value, b: &Value) -> Option<u64> {
    match (a.as_u64(), b.as_u64()) {
        (Some(first), Some(second)) => first.checked_add(second),
        _ => None,
    }
}

/// Counts the requests whose time is inside `from <= time < to`.
///
/// Refused requests count in `requests` and `refused` but never add tokens.
/// A token sum is `None` when any counted request that was not refused lacks
/// its number; with no requests in the span both sums are `Some(0)`.
pub fn total(requests: &[Request], from: i64, to: i64) -> Total {
    let mut total = Total {
        requests: 0,
        refused: 0,
        tokens_in: Some(0),
        tokens_out: Some(0),
    };
    for request in requests {
        if request.time < from || request.time >= to {
            continue;
        }
        total.requests += 1;
        if request.refused {
            total.refused += 1;
            continue;
        }
        total.tokens_in = add_token(total.tokens_in, request.tokens_in);
        total.tokens_out = add_token(total.tokens_out, request.tokens_out);
    }
    total
}

fn add_token(sum: Option<u64>, value: Option<u64>) -> Option<u64> {
    match (sum, value) {
        (Some(known), Some(more)) => known.checked_add(more),
        _ => None,
    }
}

/// Where the numbers of an [`Outlook`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A provider report whose reset is still ahead.
    Reported,
    /// Our own counted requests against a known limit.
    Estimated,
    /// No current report and no known limit: nothing is guessed.
    Unknown,
}

/// How much of a worker's allowance is left, and how many more tasks fit in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outlook {
    /// Percent of the tightest allowance still left, when known.
    pub left_percent: Option<u8>,
    /// More runs that fit at the average use of one run, rounded down.
    /// `None` when there was no run to average.
    pub more: Option<u64>,
    /// Unix seconds when the reported allowance resets, when ahead of `now`.
    pub resets_at: Option<i64>,
    pub source: Source,
}

/// Predicts how many more tasks a worker can do before its limit (PLAN section 6).
///
/// A report with a reset still ahead wins: the tightest of requests and tokens
/// counts. Without one, a known limit in requests minus our counted requests is
/// used. Otherwise nothing is guessed. `more` divides what is left by the
/// average use of one run, rounded down, and is `None` without any run.
pub fn outlook(
    left: Option<&Left>,
    used: &Total,
    runs: u64,
    known_limit: Option<u64>,
    now: i64,
) -> Outlook {
    if let Some(report) = left.filter(|l| l.resets_at.is_some_and(|at| at > now)) {
        let tokens_used = used
            .tokens_in
            .zip(used.tokens_out)
            .and_then(|(input, output)| input.checked_add(output));
        let req_percent = report
            .requests
            .zip(report.requests_limit.filter(|n| *n > 0))
            .map(|(left, limit)| percent_left(left, limit));
        let tok_percent = report
            .tokens
            .zip(report.tokens_limit.filter(|n| *n > 0))
            .map(|(left, limit)| percent_left(left, limit));
        return Outlook {
            left_percent: tighter(req_percent, tok_percent),
            more: tighter(
                more_runs(report.requests, Some(used.requests), runs),
                more_runs(report.tokens, tokens_used, runs),
            ),
            resets_at: report.resets_at,
            source: Source::Reported,
        };
    }

    if let Some(limit) = known_limit {
        let left_requests = limit.saturating_sub(used.requests);
        let left_percent = (limit > 0).then(|| percent_left(left_requests, limit));
        return Outlook {
            left_percent,
            more: more_runs(Some(left_requests), Some(used.requests), runs),
            resets_at: None,
            source: Source::Estimated,
        };
    }

    Outlook {
        left_percent: None,
        more: None,
        resets_at: None,
        source: Source::Unknown,
    }
}

fn percent_left(left: u64, limit: u64) -> u8 {
    ((left as u128 * 100 / limit as u128).min(100)) as u8
}

fn more_runs(left: Option<u64>, used: Option<u64>, runs: u64) -> Option<u64> {
    if runs == 0 {
        return None;
    }
    let left = left?;
    if left == 0 {
        return Some(0);
    }
    let used = used?;
    if used == 0 {
        return None;
    }
    let more = left as u128 * runs as u128 / used as u128;
    Some(u64::try_from(more).unwrap_or(u64::MAX))
}

fn tighter<T: Ord>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_claude_rate_limit_event_and_tolerates_unknown_fields() {
        let line = r#"{"type":"rate_limit_event","timestamp":1798458375103,"event":{"rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","utilization":0.42,"resetsAt":1798460000000,"future":{"anything":true}}},"extra":"ignored"}"#;
        let usage = from_claude(line).unwrap();
        assert_eq!(
            usage.windows,
            vec![Window {
                name: "five_hour".into(),
                used_percent: Some(42.0),
                resets_at: Some(1_798_460_000),
            }]
        );
        assert_eq!((usage.tokens_in, usage.tokens_out), (0, 0));
    }

    #[test]
    fn reads_percentages_seconds_and_multiple_windows() {
        let line = r#"{"type":"rate_limit_event","event":{"rate_limits":[{"rate_limit_type":"five_hour","used_percent":49.5,"resets_at":1798460000},{"name":"weekly","utilization":0.15,"resetsAt":1799000000}]}}"#;
        let usage = Usage::from_claude(line).unwrap();
        assert_eq!(usage.windows.len(), 2);
        assert_eq!(usage.windows[0].name, "five_hour");
        assert_eq!(usage.windows[0].used_percent, Some(49.5));
        assert_eq!(usage.windows[0].resets_at, Some(1_798_460_000));
        assert_eq!(usage.windows[1].name, "weekly");
        assert_eq!(usage.windows[1].used_percent, Some(15.0));
        assert_eq!(usage.windows[1].resets_at, Some(1_799_000_000));
    }

    #[test]
    fn reads_token_counts_when_the_line_has_them() {
        let line = r#"{"type":"rate_limit_event","event":{"rate_limit_info":{"rateLimitType":"five_hour","utilization":0}},"message":{"usage":{"input_tokens":120,"output_tokens":30}}}"#;
        let usage = from_claude(line).unwrap();
        assert_eq!(usage.windows[0].used_percent, Some(0.0));
        assert_eq!((usage.tokens_in, usage.tokens_out), (120, 30));
    }

    #[test]
    fn broken_lines_and_other_events_return_none() {
        for line in [
            "",
            "not json",
            "{\"type\":\"rate_limit_event\"",
            r#"{"type":"assistant","message":{"content":[]}}"#,
            r#"{"type":"rate_limit_event","event":{}}"#,
            r#"{"type":"rate_limit_event","event":"broken"}"#,
            r#"{"type":"rate_limit_event","event":{"unrelated":1}}"#,
        ] {
            assert_eq!(from_claude(line), None, "should reject {line}");
        }
    }

    #[test]
    fn missing_numbers_are_unknown_not_zero() {
        let line = r#"{"type":"rate_limit_event","event":{"rate_limit_info":{"status":"allowed","rateLimitType":"seven_day","resetsAt":"not a time"}}}"#;
        let usage = from_claude(line).unwrap();
        assert_eq!(
            usage.windows,
            vec![Window {
                name: "seven_day".into(),
                used_percent: None,
                resets_at: None,
            }]
        );
        let note = may_start(&usage.windows, 50.0).unwrap().unwrap();
        assert!(note.contains("seven_day"), "{note}");
    }

    #[test]
    fn estimate_needs_a_known_allowance() {
        assert_eq!(estimate(250, None), None);
        assert_eq!(estimate(250, Some(0)), None);
        assert_eq!(estimate(250, Some(1000)), Some(25.0));
        assert_eq!(estimate(1200, Some(1000)), Some(120.0));
        assert_eq!(Usage::estimate(0, Some(1000)), Some(0.0));
    }

    #[test]
    fn may_start_refuses_at_or_above_the_limit_and_names_the_window() {
        let below = Window {
            name: "five_hour".into(),
            used_percent: Some(49.9),
            resets_at: None,
        };
        assert_eq!(Usage::may_start(&[below], 50.0), Ok(None));

        let at_limit = Window {
            name: "five_hour".into(),
            used_percent: Some(50.0),
            resets_at: None,
        };
        let error = may_start(&[at_limit], 50.0).unwrap_err();
        assert!(error.contains("five_hour"), "{error}");
        assert!(error.contains("50"), "{error}");

        let above = Window {
            name: "weekly".into(),
            used_percent: Some(80.0),
            resets_at: None,
        };
        let known_low = Window {
            name: "five_hour".into(),
            used_percent: Some(10.0),
            resets_at: None,
        };
        let error = may_start(&[known_low, above], 50.0).unwrap_err();
        assert!(error.contains("weekly"), "{error}");
    }

    #[test]
    fn may_start_notes_unknown_percentages_instead_of_treating_them_as_zero() {
        let windows = [
            Window {
                name: "five_hour".into(),
                used_percent: Some(12.0),
                resets_at: None,
            },
            Window {
                name: "weekly".into(),
                used_percent: None,
                resets_at: None,
            },
        ];
        let note = may_start(&windows, 50.0).unwrap().unwrap();
        assert!(note.contains("weekly"), "{note}");
        assert!(note.contains("unknown"), "{note}");
        assert!(!note.contains("five_hour"), "{note}");
    }

    #[test]
    fn describe_shows_used_percent_and_reset_time() {
        let window = Window {
            name: "5-hour".into(),
            used_percent: Some(52.0),
            resets_at: Some(1_000_000),
        };
        let now = 1_000_000 - (3_600 + 5 * 60);
        assert_eq!(describe(&window, now), "5-hour: 52% used, resets in 1h 05m");
    }

    #[test]
    fn describe_rounds_percentages_to_whole_numbers() {
        let window = Window {
            name: "weekly".into(),
            used_percent: Some(79.6),
            resets_at: None,
        };
        assert_eq!(describe(&window, 0), "weekly: 80% used");
    }

    #[test]
    fn describe_omits_reset_part_when_reset_time_unknown() {
        let window = Window {
            name: "weekly".into(),
            used_percent: Some(80.0),
            resets_at: None,
        };
        assert_eq!(describe(&window, 0), "weekly: 80% used");
    }

    #[test]
    fn describe_says_usage_unknown_without_a_percentage() {
        let window = Window {
            name: "5-hour".into(),
            used_percent: None,
            resets_at: Some(1_000_000),
        };
        assert_eq!(describe(&window, 0), "5-hour: usage unknown");
    }

    #[test]
    fn describe_says_resets_now_when_the_reset_time_passed() {
        let passed = Window {
            name: "5-hour".into(),
            used_percent: Some(52.0),
            resets_at: Some(900_000),
        };
        assert_eq!(describe(&passed, 1_000_000), "5-hour: 52% used, resets now");

        let exactly_now = Window {
            name: "weekly".into(),
            used_percent: Some(10.0),
            resets_at: Some(1_000_000),
        };
        assert_eq!(
            describe(&exactly_now, 1_000_000),
            "weekly: 10% used, resets now"
        );
    }

    #[test]
    fn describe_shows_days_when_more_than_a_day_is_left() {
        let window = Window {
            name: "weekly".into(),
            used_percent: Some(15.0),
            resets_at: Some(2 * 86_400 + 3 * 3_600 + 1_000_000),
        };
        assert_eq!(
            describe(&window, 1_000_000),
            "weekly: 15% used, resets in 2d 3h"
        );
    }

    #[test]
    fn describe_treats_unusable_percentages_as_unknown() {
        let nan = Window {
            name: "5-hour".into(),
            used_percent: Some(f64::NAN),
            resets_at: None,
        };
        assert_eq!(describe(&nan, 0), "5-hour: usage unknown");
    }

    #[test]
    fn from_opencode_reads_a_step_finish_line() {
        let line = r#"{"type":"step_finish","timestamp":1798458375250,"sessionID":"ses_x","part":{"type":"step-finish","reason":"stop","cost":0,"tokens":{"input":2339,"output":26,"reasoning":121,"cache":{"read":768,"write":0}}}}"#;
        let request = from_opencode(line).unwrap();
        assert_eq!(request.time, 1_798_458_375);
        assert_eq!(request.tokens_in, Some(2339 + 768));
        assert_eq!(request.tokens_out, Some(26 + 121));
        assert!(!request.refused);
    }

    #[test]
    fn from_opencode_reads_a_retry_line_as_refused_without_tokens() {
        let line = r#"{"type":"retry","timestamp":1798458375250,"attempt":2}"#;
        let request = from_opencode(line).unwrap();
        assert_eq!(request.time, 1_798_458_375);
        assert_eq!(request.tokens_in, None);
        assert_eq!(request.tokens_out, None);
        assert!(request.refused);
    }

    #[test]
    fn from_opencode_rejects_other_events_and_broken_lines() {
        for line in [
            "",
            "not json",
            "{\"type\":\"step_finish\"",
            "5",
            r#"{"type":"text","timestamp":1798458375240}"#,
            r#"{"type":"step_start","timestamp":1798458375103}"#,
            r#"{"type":"step_finish"}"#,
            r#"{"type":"retry"}"#,
            r#"{"type":"step_finish","timestamp":"soon"}"#,
        ] {
            assert_eq!(from_opencode(line), None, "should reject {line}");
        }
    }

    #[test]
    fn from_opencode_keeps_missing_token_fields_unknown_not_zero() {
        let no_tokens = r#"{"type":"step_finish","timestamp":1798458375250,"part":{"type":"step-finish","reason":"stop"}}"#;
        let request = from_opencode(no_tokens).unwrap();
        assert_eq!(request.time, 1_798_458_375);
        assert_eq!(request.tokens_in, None);
        assert_eq!(request.tokens_out, None);

        let partial = r#"{"type":"step_finish","timestamp":1798458375250,"part":{"tokens":{"output":46,"reasoning":121}}}"#;
        let request = from_opencode(partial).unwrap();
        assert_eq!(request.tokens_in, None);
        assert_eq!(request.tokens_out, Some(46 + 121));
    }

    #[test]
    fn total_counts_the_span_from_included_to_excluded() {
        let requests = vec![
            Request {
                time: 99,
                tokens_in: Some(1),
                tokens_out: Some(1),
                refused: false,
            },
            Request {
                time: 100,
                tokens_in: Some(2),
                tokens_out: Some(2),
                refused: false,
            },
            Request {
                time: 199,
                tokens_in: Some(3),
                tokens_out: Some(3),
                refused: false,
            },
            Request {
                time: 200,
                tokens_in: Some(4),
                tokens_out: Some(4),
                refused: false,
            },
        ];
        let counted = total(&requests, 100, 200);
        assert_eq!(counted.requests, 2);
        assert_eq!(counted.refused, 0);
        assert_eq!(counted.tokens_in, Some(5));
        assert_eq!(counted.tokens_out, Some(5));
    }

    #[test]
    fn total_counts_hour_and_day_boundaries() {
        let requests = vec![
            Request {
                time: 3_599,
                tokens_in: Some(1),
                tokens_out: Some(1),
                refused: false,
            },
            Request {
                time: 3_600,
                tokens_in: Some(1),
                tokens_out: Some(1),
                refused: false,
            },
            Request {
                time: 86_399,
                tokens_in: Some(1),
                tokens_out: Some(1),
                refused: false,
            },
            Request {
                time: 86_400,
                tokens_in: Some(1),
                tokens_out: Some(1),
                refused: false,
            },
        ];
        let day = total(&requests, 0, 86_400);
        assert_eq!(day.requests, 3);
        assert_eq!(day.tokens_in, Some(3));
        assert_eq!(day.tokens_out, Some(3));

        let hour = total(&requests, 0, 3_600);
        assert_eq!(hour.requests, 1);
        assert_eq!(hour.tokens_in, Some(1));

        // The request at 86_400 belongs to the next day, not to the first one.
        let next_day = total(&requests, 86_400, 172_800);
        assert_eq!(next_day.requests, 1);
        assert_eq!(next_day.tokens_in, Some(1));
    }

    #[test]
    fn total_skips_refused_requests_when_adding_tokens() {
        let requests = vec![
            Request {
                time: 10,
                tokens_in: Some(5),
                tokens_out: Some(2),
                refused: false,
            },
            Request {
                time: 20,
                tokens_in: Some(999),
                tokens_out: Some(999),
                refused: true,
            },
            Request {
                time: 30,
                tokens_in: Some(7),
                tokens_out: Some(1),
                refused: false,
            },
        ];
        let counted = total(&requests, 0, 40);
        assert_eq!(counted.requests, 3);
        assert_eq!(counted.refused, 1);
        assert_eq!(counted.tokens_in, Some(12));
        assert_eq!(counted.tokens_out, Some(3));
    }

    #[test]
    fn total_keeps_sums_unknown_when_a_counted_request_lacks_them() {
        let requests = vec![
            Request {
                time: 10,
                tokens_in: Some(5),
                tokens_out: Some(2),
                refused: false,
            },
            Request {
                time: 20,
                tokens_in: None,
                tokens_out: Some(3),
                refused: false,
            },
            Request {
                time: 30,
                tokens_in: Some(7),
                tokens_out: None,
                refused: false,
            },
        ];
        let counted = total(&requests, 0, 40);
        assert_eq!(counted.requests, 3);
        assert_eq!(counted.tokens_in, None);
        assert_eq!(counted.tokens_out, None);
    }

    #[test]
    fn total_with_no_requests_in_the_span_reads_zero_not_unknown() {
        let requests = vec![Request {
            time: 5_000,
            tokens_in: Some(1),
            tokens_out: Some(1),
            refused: false,
        }];
        let counted = total(&requests, 0, 3_600);
        assert_eq!(counted.requests, 0);
        assert_eq!(counted.refused, 0);
        assert_eq!(counted.tokens_in, Some(0));
        assert_eq!(counted.tokens_out, Some(0));

        let empty = total(&[], 0, 86_400);
        assert_eq!(
            empty,
            Total {
                requests: 0,
                refused: 0,
                tokens_in: Some(0),
                tokens_out: Some(0),
            }
        );
    }

    fn hdr(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn left_reads_remaining_and_limit_headers() {
        let now = 1_800_000_000;
        let headers = hdr(&[
            ("x-ratelimit-remaining-requests", "14"),
            ("x-ratelimit-limit-requests", "100"),
            ("x-ratelimit-remaining-tokens", "90000"),
            ("x-ratelimit-limit-tokens", "100000"),
            ("x-ratelimit-reset-requests", "20ms"),
            ("x-ratelimit-reset-tokens", "1h2m"),
            ("retry-after", "7.66s"),
            ("content-type", "application/json"),
        ]);
        assert_eq!(
            left(&headers, now),
            Left {
                requests: Some(14),
                requests_limit: Some(100),
                tokens: Some(90_000),
                tokens_limit: Some(100_000),
                resets_at: Some(now + 3_720),
            }
        );
    }

    #[test]
    fn left_matches_header_names_in_small_letters_or_mixed_case() {
        let headers = hdr(&[
            ("X-RateLimit-Remaining-Requests", "7"),
            ("X-RateLimit-Limit-Requests", "10"),
        ]);
        assert_eq!(
            left(&headers, 1_000),
            Left {
                requests: Some(7),
                requests_limit: Some(10),
                ..Left::default()
            }
        );
    }

    #[test]
    fn left_reads_each_form_of_reset_time_and_rounds_up() {
        let now = 1_800_000_000;
        let cases = [
            ("120", 120),
            ("7.66s", 8),
            ("2m59.56s", 180),
            ("120ms", 1),
            ("1h2m", 3_720),
            ("0ms", 0),
        ];
        for (raw, seconds) in cases {
            let got = left(&hdr(&[("retry-after", raw)]), now);
            assert_eq!(got.resets_at, Some(now + seconds), "should read {raw}");
            assert_eq!(got.requests, None, "{raw} is not a count");
        }
    }

    #[test]
    fn left_takes_the_later_of_the_reset_headers() {
        let now = 500;
        let headers = hdr(&[
            ("x-ratelimit-reset-requests", "2m59.56s"),
            ("x-ratelimit-reset-tokens", "7.66s"),
            ("retry-after", "120ms"),
        ]);
        assert_eq!(left(&headers, now).resets_at, Some(now + 180));

        let headers = hdr(&[
            ("x-ratelimit-reset-requests", "10"),
            ("x-ratelimit-reset-tokens", "1h2m"),
        ]);
        assert_eq!(left(&headers, now).resets_at, Some(now + 3_720));
    }

    #[test]
    fn the_used_up_limit_says_when_the_provider_works_again() {
        let requests = ("x-ratelimit-reset-requests", "10s");
        let tokens = ("X-RateLimit-Reset-Tokens", "20h");
        let none = |what| (what, "0");
        let (r, t) = (
            "x-ratelimit-remaining-requests",
            "x-ratelimit-remaining-tokens",
        );
        for (headers, wanted) in [
            (vec![requests, tokens, none(r), (t, "5")], Some(1_010)),
            (vec![requests, tokens, none(t), (r, "5")], Some(73_000)),
            (vec![requests, tokens, none(r), none(t)], Some(73_000)),
            // Nobody says which one it is.
            (vec![requests, tokens], Some(1_010)),
            (
                vec![requests, tokens, none(t), ("Retry-After", "60")],
                Some(1_060),
            ),
            // The limit without a time may be the later one.
            (vec![requests, none(r), none(t)], None),
            // The time of another limit says nothing about this one.
            (vec![none(r), tokens], None),
        ] {
            let owned: Vec<_> = (headers.iter())
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            assert_eq!(works_again_at(&owned, 1_000), wanted, "{headers:?}");
        }
    }

    #[test]
    fn left_keeps_missing_headers_unknown_not_zero() {
        assert_eq!(left(&[], 1_000), Left::default());
        let partial = hdr(&[("x-ratelimit-remaining-tokens", "0")]);
        assert_eq!(
            left(&partial, 1_000),
            Left {
                tokens: Some(0),
                ..Left::default()
            }
        );
    }

    #[test]
    fn left_treats_broken_and_negative_values_as_unknown() {
        let now = 1_000;
        let bad_counts = [
            "",
            "unknown",
            "many",
            "1.5",
            "+5",
            "-5",
            "NaN",
            "inf",
            "99999999999999999999999",
        ];
        for raw in bad_counts {
            let headers = hdr(&[
                ("x-ratelimit-remaining-requests", raw),
                ("x-ratelimit-limit-requests", raw),
                ("x-ratelimit-remaining-tokens", raw),
                ("x-ratelimit-limit-tokens", raw),
            ]);
            assert_eq!(left(&headers, now), Left::default(), "should reject {raw}");
        }
        let bad_times = [
            "", "soon", "-10", "-7.66s", "1h2q", "2m59.56", "5m-2s", "1d", "NaN", "inf",
        ];
        for raw in bad_times {
            assert_eq!(
                left(&hdr(&[("retry-after", raw)]), now),
                Left::default(),
                "should reject {raw}"
            );
        }
    }

    fn report(
        requests: Option<u64>,
        requests_limit: Option<u64>,
        tokens: Option<u64>,
        tokens_limit: Option<u64>,
        resets_at: Option<i64>,
    ) -> Left {
        Left {
            requests,
            requests_limit,
            tokens,
            tokens_limit,
            resets_at,
        }
    }

    fn spent(requests: u64, tokens_in: Option<u64>, tokens_out: Option<u64>) -> Total {
        Total {
            requests,
            refused: 0,
            tokens_in,
            tokens_out,
        }
    }

    fn want(
        left_percent: Option<u8>,
        more: Option<u64>,
        resets_at: Option<i64>,
        source: Source,
    ) -> Outlook {
        Outlook {
            left_percent,
            more,
            resets_at,
            source,
        }
    }

    #[test]
    fn outlook_covers_reported_estimated_unknown_used_up_and_zero_runs() {
        let now = 1_000;
        let ahead = Some(now + 600);
        let known = spent(4, Some(1_000), Some(500));
        type Case<'a> = (&'a str, Option<Left>, Total, u64, Option<u64>, Outlook);
        let cases: Vec<Case<'_>> = vec![
            (
                "reported, requests tighter",
                Some(report(
                    Some(10),
                    Some(100),
                    Some(90_000),
                    Some(100_000),
                    ahead,
                )),
                known.clone(),
                2,
                Some(100),
                want(Some(10), Some(5), ahead, Source::Reported),
            ),
            (
                "reported, tokens tighter",
                Some(report(
                    Some(90),
                    Some(100),
                    Some(1_000),
                    Some(100_000),
                    ahead,
                )),
                known.clone(),
                2,
                Some(100),
                want(Some(1), Some(1), ahead, Source::Reported),
            ),
            (
                "reported, limit used up",
                Some(report(
                    Some(0),
                    Some(100),
                    Some(10_000),
                    Some(100_000),
                    ahead,
                )),
                known.clone(),
                2,
                Some(100),
                want(Some(0), Some(0), ahead, Source::Reported),
            ),
            (
                "reported, unknown token use does not become zero",
                Some(report(
                    Some(40),
                    Some(100),
                    Some(90_000),
                    Some(100_000),
                    ahead,
                )),
                spent(4, None, Some(500)),
                2,
                Some(100),
                want(Some(40), Some(20), ahead, Source::Reported),
            ),
            (
                "reported, missing limit is not guessed",
                Some(report(Some(8), None, None, None, ahead)),
                known.clone(),
                2,
                Some(100),
                want(None, Some(4), ahead, Source::Reported),
            ),
            (
                "reported, no runs means no prediction",
                Some(report(
                    Some(10),
                    Some(100),
                    Some(90_000),
                    Some(100_000),
                    ahead,
                )),
                known.clone(),
                0,
                Some(100),
                want(Some(10), None, ahead, Source::Reported),
            ),
            (
                "reset in the past does not count, known limit estimates",
                Some(report(Some(50), Some(100), None, None, Some(now - 100))),
                spent(6, None, None),
                2,
                Some(20),
                want(Some(70), Some(4), None, Source::Estimated),
            ),
            (
                "reset exactly now does not count",
                Some(report(Some(50), Some(100), None, None, Some(now))),
                spent(6, None, None),
                2,
                None,
                want(None, None, None, Source::Unknown),
            ),
            (
                "estimated from a known limit",
                None,
                spent(6, None, None),
                2,
                Some(20),
                want(Some(70), Some(4), None, Source::Estimated),
            ),
            (
                "estimated, limit used up",
                None,
                spent(20, None, None),
                4,
                Some(20),
                want(Some(0), Some(0), None, Source::Estimated),
            ),
            (
                "estimated, past the limit",
                None,
                spent(25, None, None),
                5,
                Some(20),
                want(Some(0), Some(0), None, Source::Estimated),
            ),
            (
                "estimated, zero limit gives no percentage",
                None,
                spent(0, None, None),
                2,
                Some(0),
                want(None, Some(0), None, Source::Estimated),
            ),
            (
                "estimated, no runs means no prediction",
                None,
                spent(6, None, None),
                0,
                Some(20),
                want(Some(70), None, None, Source::Estimated),
            ),
            (
                "unknown without a current report or known limit",
                None,
                known,
                2,
                None,
                want(None, None, None, Source::Unknown),
            ),
        ];

        for (name, left, used, runs, limit, expected) in cases {
            assert_eq!(
                outlook(left.as_ref(), &used, runs, limit, now),
                expected,
                "case: {name}"
            );
        }
    }
}
