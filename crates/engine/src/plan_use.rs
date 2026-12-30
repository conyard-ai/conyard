//! Reads how much of a plan a provider says is used.
//!
//! Pure: parses one JSON answer body. Missing, negative or broken percentages
//! and unreadable reset times stay `None`, never zero (PLAN section 6).

use serde_json::Value;

/// One usage window of a plan, in the order rolling, weekly, monthly.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub name: String,
    /// Percent of the window used, when reported and plausible.
    pub used_percent: Option<f64>,
    /// Unix seconds when the window resets, when reported and readable.
    pub resets_at: Option<i64>,
}

/// Reads the plan's windows from a provider's answer body.
///
/// The windows stand under `usage`, or at the top level without it. A body that
/// is no JSON object gives an empty list; missing windows are left out.
pub fn read(body: &str) -> Vec<Window> {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(top) = root.as_object() else {
        return Vec::new();
    };
    let source = top.get("usage").and_then(Value::as_object).unwrap_or(top);
    ["rolling", "weekly", "monthly"]
        .into_iter()
        .filter_map(|name| {
            let window = source.get(name)?.as_object()?;
            Some(Window {
                name: name.into(),
                used_percent: percent(window.get("percent")),
                resets_at: resets_at(window.get("resetsAt")),
            })
        })
        .collect()
}

fn percent(value: Option<&Value>) -> Option<f64> {
    let value = value?.as_f64()?;
    (value.is_finite() && (0.0..=1000.0).contains(&value)).then_some(value)
}

fn resets_at(value: Option<&Value>) -> Option<i64> {
    let raw = value?;
    if let Some(text) = raw.as_str() {
        return timestamp(text).or_else(|| text.trim().parse::<i64>().ok().map(unix));
    }
    let number = raw
        .as_i64()
        .or_else(|| raw.as_u64().and_then(|n| i64::try_from(n).ok()))
        .or_else(|| raw.as_f64().filter(|f| f.is_finite()).map(|f| f as i64))?;
    Some(unix(number))
}

/// Epoch milliseconds are converted to seconds, as in `usage`.
fn unix(number: i64) -> i64 {
    if number.unsigned_abs() > 100_000_000_000 {
        number / 1_000
    } else {
        number
    }
}

/// Reads an RFC 3339 timestamp such as `2026-12-30T14:36:01.000Z`.
fn timestamp(raw: &str) -> Option<i64> {
    // Only plain signs, so that every place below is the beginning of a sign.
    let b = raw.as_bytes();
    if !raw.is_ascii()
        || b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let (y, mo, d) = (num(&raw[0..4])?, num(&raw[5..7])?, num(&raw[8..10])?);
    let (h, mi, s) = (num(&raw[11..13])?, num(&raw[14..16])?, num(&raw[17..19])?);
    if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let rest = &raw[19..];
    let at = rest.find(['Z', 'z', '+', '-'])?;
    let fraction = &rest[..at];
    if !fraction.is_empty()
        && !(fraction.len() > 1
            && fraction.starts_with('.')
            && fraction[1..].bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Some(days(y, mo, d) * 86_400 + h * 3_600 + mi * 60 + s - zone(&rest[at..])?)
}

fn num(raw: &str) -> Option<i64> {
    if raw.bytes().all(|b| b.is_ascii_digit()) {
        raw.parse().ok()
    } else {
        None
    }
}

fn zone(raw: &str) -> Option<i64> {
    if raw == "Z" || raw == "z" {
        return Some(0);
    }
    let b = raw.as_bytes();
    if b.len() != 6 || !matches!(b[0], b'+' | b'-') || b[3] != b':' {
        return None;
    }
    let h = num(&raw[1..3])?;
    let m = num(&raw[4..6])?;
    if h > 23 || m > 59 {
        return None;
    }
    let secs = h * 3_600 + m * 60;
    Some(if b[0] == b'-' { -secs } else { secs })
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's civil-from-days inverse).
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = y - (m <= 2) as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(windows: &[Window], rows: &[(&str, Option<f64>, Option<i64>)]) {
        assert_eq!(windows.len(), rows.len());
        for (got, (name, used, at)) in windows.iter().zip(rows) {
            assert_eq!(
                (got.name.as_str(), got.used_percent, got.resets_at),
                (*name, *used, *at)
            );
        }
    }

    #[test]
    fn reads_all_windows_under_usage_in_order() {
        let body = r#"{"usage":{"monthly":{"status":"ok","percent":88.5,"resetsAt":"2027-01-01T00:00:00.000Z"},"rolling":{"status":"ok","percent":2,"resetsAt":"2026-12-30T14:36:01.000Z"},"weekly":{"status":"ok","percent":17,"resetsAt":"2026-12-31T00:00:00Z"},"extra":"ignored"}}"#;
        check(
            &read(body),
            &[
                ("rolling", Some(2.0), Some(1_798_641_361)),
                ("weekly", Some(17.0), Some(1_798_675_200)),
                ("monthly", Some(88.5), Some(1_798_761_600)),
            ],
        );
    }

    #[test]
    fn reads_windows_at_the_top_without_usage() {
        let body = r#"{"rolling":{"status":"ok","percent":0},"weekly":{"status":"ok","percent":1000,"resetsAt":1799000000},"extra":true}"#;
        check(
            &read(body),
            &[
                ("rolling", Some(0.0), None),
                ("weekly", Some(1000.0), Some(1_799_000_000)),
            ],
        );
    }

    #[test]
    fn bad_percentages_are_none_never_zero() {
        let body = r#"{"usage":{"rolling":{"percent":-1},"weekly":{"percent":"2"},"monthly":{"percent":1000.1}}}"#;
        check(
            &read(body),
            &[
                ("rolling", None, None),
                ("weekly", None, None),
                ("monthly", None, None),
            ],
        );
        assert_eq!(
            read(r#"{"usage":{"rolling":{},"weekly":{"percent":null}}}"#)[0].used_percent,
            None
        );
    }

    #[test]
    fn unreadable_times_are_none() {
        let body = r#"{"usage":{"rolling":{"percent":2,"resetsAt":"not a time"},"weekly":{"percent":3,"resetsAt":"2026-02-30T14:36:01.000Z"},"monthly":{"percent":4,"resetsAt":true}}}"#;
        check(
            &read(body),
            &[
                ("rolling", Some(2.0), None),
                ("weekly", Some(3.0), None),
                ("monthly", Some(4.0), None),
            ],
        );
    }

    #[test]
    fn no_json_or_no_windows_gives_empty() {
        for body in [
            "",
            "not json",
            "[]",
            "null",
            "7",
            r#"{"usage":[]}"#,
            r#"{"other":{"percent":2}}"#,
        ] {
            assert!(read(body).is_empty(), "should give no windows for {body}");
        }
    }

    #[test]
    fn reads_utc_offsets_and_milliseconds() {
        let body = r#"{"rolling":{"percent":5,"resetsAt":"2026-12-30T14:36:01+01:00"},"weekly":{"percent":6,"resetsAt":1798641361000}}"#;
        check(
            &read(body),
            &[
                ("rolling", Some(5.0), Some(1_798_637_761)),
                ("weekly", Some(6.0), Some(1_798_641_361)),
            ],
        );
    }

    #[test]
    fn odd_times_are_unknown_and_never_a_crash() {
        let at = |time: Value| {
            let body = serde_json::json!({"rolling": {"percent": 1, "resetsAt": time}});
            read(&body.to_string())[0].resets_at
        };
        for odd in [
            "2026-12-30T14:36:0\u{e9}",
            "\u{e9}026-12-30T14:36:01Z",
            "2026-12-30T14:36:01.Z",
        ] {
            assert_eq!(at(odd.into()), None, "{odd}");
        }
        assert_eq!(at(i64::MIN.into()), Some(i64::MIN / 1_000));
        assert_eq!(at(i64::MIN.to_string().into()), Some(i64::MIN / 1_000));
    }
}
