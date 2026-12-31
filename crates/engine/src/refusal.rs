//! Why a provider refused a request, and what Conyard should do next.
//!
//! Reads `retry` and `error` lines of `opencode run --format json`; `error` may
//! hold `type`, `message` and `status`. Only fixed plain wording leaves this
//! module, because a provider's message can contain a key.

use serde_json::{Map, Value};

/// Why a provider turned a request down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TooFast,
    UsedUp,
    NoMoney,
    WrongKey,
    ProviderDown,
    Unknown,
}

/// What to do next; times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Wait(i64),
    Rest(i64),
    SwitchOff(String),
}

/// Reads one OpenCode `retry` or `error` line; other or broken lines give `None`.
pub fn read(line: &str) -> Option<Refusal> {
    let event: Value = serde_json::from_str(line).ok()?;
    if !matches!(event["type"].as_str(), Some("retry" | "error")) {
        return None;
    }
    let error = event.get("error")?.as_object()?;
    let data = error.get("data").and_then(Value::as_object);
    let kind = text(field(error, data, &["type", "name"])).unwrap_or("");
    let message = text(field(error, data, &["message"])).unwrap_or("");
    let status = status(field(error, data, &["status", "statusCode"]));
    if kind.is_empty() && message.is_empty() && status.is_none() {
        return None;
    }
    Some(classify(kind, message, status))
}

/// What to do after `tries` refusals at `now`, with `resets_at` if known.
pub fn next(refusal: Refusal, tries: u32, now: i64, resets_at: Option<i64>) -> Next {
    match refusal {
        Refusal::TooFast => Next::Wait(resets_at.unwrap_or(now.saturating_add(backoff(tries)))),
        Refusal::UsedUp => Next::Rest(resets_at.unwrap_or(now.saturating_add(3_600))),
        Refusal::NoMoney => Next::SwitchOff("no money left; add credits or check billing".into()),
        Refusal::WrongKey => Next::SwitchOff("wrong key; check the key in settings".into()),
        Refusal::ProviderDown => Next::Wait(now.saturating_add(backoff(tries))),
        Refusal::Unknown => Next::SwitchOff("refused for an unknown reason; ask the user".into()),
    }
}

/// Five seconds doubled with each try, capped at five minutes.
fn backoff(tries: u32) -> i64 {
    (5_i64 << tries.min(6)).min(300)
}

fn field<'a>(
    error: &'a Map<String, Value>,
    data: Option<&'a Map<String, Value>>,
    keys: &[&str],
) -> Option<&'a Value> {
    let find = |map: &'a Map<String, Value>| {
        keys.iter()
            .find_map(|key| map.get(*key))
            .filter(|value| !value.is_null())
    };
    find(error).or_else(|| data.and_then(find))
}

fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn status(value: Option<&Value>) -> Option<i64> {
    let v = value?;
    v.as_i64()
        .or_else(|| v.as_u64().and_then(|n| i64::try_from(n).ok()))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn classify(kind: &str, message: &str, status: Option<i64>) -> Refusal {
    let words = message.to_ascii_lowercase();
    let kind = kind.to_ascii_lowercase();
    let used_up = used_up(&words);
    match status {
        Some(402) => return Refusal::NoMoney,
        Some(401 | 403) => return Refusal::WrongKey,
        Some(500..=599) => return Refusal::ProviderDown,
        Some(429) => {
            return if used_up {
                Refusal::UsedUp
            } else {
                Refusal::TooFast
            };
        }
        _ => {}
    }
    if kind.contains("provider.no-route")
        || words.contains("provider.no-route")
        || words.trim_start().starts_with("model unavailable")
        || any(
            &words,
            &["timed out", "timed_out", "timedout", "time out", "timeout"],
        )
        || kind.contains("timeout")
        || kind.contains("timed_out")
    {
        return Refusal::ProviderDown;
    }
    // A load balancer is a machine, not an account.
    let account = words.replace("load balanc", "");
    if any(&account, &["credit", "balance", "billing"])
        || any(&kind, &["credit", "billing", "payment"])
    {
        return Refusal::NoMoney;
    }
    if used_up {
        return Refusal::UsedUp;
    }
    if any(
        &words,
        &[
            "rate limit",
            "too many requests",
            "throttl",
            "slow down",
            "retry after",
        ],
    ) || kind.contains("rate_limit")
    {
        return Refusal::TooFast;
    }
    if any(
        &words,
        &[
            "api key",
            "unauthoriz",
            "forbidden",
            "authentication",
            "credential",
            "wrong key",
        ],
    ) || any(&kind, &["auth", "key"])
    {
        return Refusal::WrongKey;
    }
    if kind.contains("provider.transport")
        || words.contains("provider.transport")
        || any(
            &words,
            &[
                "service unavailable",
                "bad gateway",
                "gateway timeout",
                "connection refused",
                "connection reset",
                "network error",
                "server error",
            ],
        )
    {
        return Refusal::ProviderDown;
    }
    Refusal::Unknown
}

/// A quota, a daily or monthly limit, or a used-up plan.
fn used_up(words: &str) -> bool {
    let window = any(words, &["daily", "monthly", "weekly"])
        && any(words, &["limit", "used up", "exhaust", "reached"]);
    let plan = words.contains("plan")
        && any(
            words,
            &[
                "used up", "exhaust", "limit", "reached", "ran out", "upgrade",
            ],
        );
    words.contains("quota") || window || plan
}

fn any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}
