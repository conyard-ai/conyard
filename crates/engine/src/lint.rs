//! Turns the output of `cargo clippy --message-format=json` and of `ruff check --output-format=json`
//! into findings. Pure: no files, no programs, no clock.

use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// One finding on one line of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: String,
    pub file: String,
    pub line: usize,
    pub text: String,
}

/// Reads the JSON lines of `cargo clippy --message-format=json`.
///
/// Only objects with reason `compiler-message` whose message has a `code` count. The primary span
/// gives file and line, and its `text[0].text` the line of text. The same rule, file and line twice
/// counts once. A line that does not begin with `{` is skipped; a line that begins with `{` and is
/// not JSON is an error. Clippy carries its own text, so the reader stays unused here.
pub fn clippy(
    output: &str,
    _read: &dyn Fn(&str, usize) -> Option<String>,
) -> Result<Vec<Finding>, String> {
    let mut found: Vec<Finding> = Vec::new();
    let mut seen: HashSet<(String, String, usize)> = HashSet::new();
    for line in output.lines() {
        if !line.starts_with('{') {
            continue;
        }
        let value: Value =
            serde_json::from_str(line).map_err(|e| format!("clippy's line is not JSON: {e}"))?;
        if value["reason"].as_str() != Some("compiler-message") {
            continue;
        }
        let Some(finding) = message(&value["message"]) else {
            continue;
        };
        let key = (finding.rule.clone(), finding.file.clone(), finding.line);
        if seen.insert(key) {
            found.push(finding);
        }
    }
    Ok(found)
}

/// One `compiler-message` of clippy, or None when it has no code, no primary span or no file.
fn message(message: &Value) -> Option<Finding> {
    let rule = message["code"]["code"].as_str()?;
    let span = message["spans"]
        .as_array()?
        .iter()
        .find(|span| span["is_primary"].as_bool().unwrap_or(false))?;
    let file = span["file_name"].as_str()?;
    let line = span["line_start"].as_u64()?;
    let text = span["text"][0]["text"].as_str().unwrap_or_default();
    Some(Finding {
        rule: rule.to_string(),
        file: file.to_string(),
        line: line as usize,
        text: text.to_string(),
    })
}

/// Reads the array of `ruff check --output-format=json` with `code`, `filename` and
/// `location.row`. The text of the line comes from `read(file, line)`, and is empty when it
/// cannot be found. An entry without a code is left out; output that is not a complete array
/// is an error.
pub fn ruff(
    output: &str,
    read: &dyn Fn(&str, usize) -> Option<String>,
) -> Result<Vec<Finding>, String> {
    let entries: Value =
        serde_json::from_str(output).map_err(|e| format!("ruff's answer is not readable: {e}"))?;
    let Some(list) = entries.as_array() else {
        return Err("ruff's answer is not a list of findings".to_string());
    };
    let mut found = Vec::new();
    for entry in list {
        let Some(rule) = entry["code"].as_str() else {
            continue;
        };
        let Some(file) = entry["filename"].as_str() else {
            continue;
        };
        let Some(row) = entry["location"]["row"].as_u64() else {
            continue;
        };
        found.push(Finding {
            rule: rule.to_string(),
            file: file.to_string(),
            line: row as usize,
            text: read(file, row as usize).unwrap_or_default(),
        });
    }
    Ok(found)
}

/// The findings of `after` that are not already in `before`.
///
/// Two findings are the same when rule, file and trimmed text are the same, and equal ones are
/// counted. For each such key, the findings of `after` beyond their number in `before` are new,
/// the last ones by line. A finding whose file does not occur in `after` at all may match one with
/// the same rule and trimmed text in a file that does not occur in `before`, so a renamed file
/// gives nothing new. The result is sorted by file, line and rule.
pub fn new_ones(before: &[Finding], after: &[Finding]) -> Vec<Finding> {
    let before_files: HashSet<&str> = before.iter().map(|f| f.file.as_str()).collect();
    let after_files: HashSet<&str> = after.iter().map(|f| f.file.as_str()).collect();

    // A file on both sides keeps its name in the key. A vanished file and a newly appeared file
    // share the file-less key, so moving a finding to a renamed file does not make it new.
    fn key<'a>(f: &'a Finding, other: &HashSet<&str>) -> (&'a str, Option<&'a str>, &'a str) {
        let file = other.contains(f.file.as_str()).then_some(f.file.as_str());
        (f.rule.as_str(), file, f.text.trim())
    }

    let mut counts: HashMap<(&str, Option<&str>, &str), usize> = HashMap::new();
    for f in before {
        *counts.entry(key(f, &after_files)).or_default() += 1;
    }

    let mut grouped: HashMap<(&str, Option<&str>, &str), Vec<&Finding>> = HashMap::new();
    for f in after {
        grouped.entry(key(f, &before_files)).or_default().push(f);
    }

    let mut new = Vec::new();
    for (k, mut findings) in grouped {
        let known = counts.get(&k).copied().unwrap_or(0);
        findings.sort_by_key(|f| f.line);
        new.extend(findings.into_iter().skip(known).cloned());
    }
    // The rule too, because two findings of one line come out of the map in any order.
    new.sort_by(|a, b| (&a.file, a.line, &a.rule).cmp(&(&b.file, b.line, &b.rule)));
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing(_: &str, _: usize) -> Option<String> {
        None
    }
    fn reader(line: &str) -> impl Fn(&str, usize) -> Option<String> + '_ {
        move |_, _| Some(line.to_string())
    }

    /// One line in the form that clippy really prints, shortened to what is read here.
    fn clippy_line(rule: &str, file: &str, line: usize, text: &str) -> String {
        serde_json::json!({
            "reason": "compiler-message",
            "message": {
                "message": "what is wrong",
                "code": {"code": rule, "explanation": null},
                "level": "warning",
                "spans": [{
                    "file_name": file, "line_start": line, "line_end": line, "is_primary": true,
                    "text": [{"text": text, "highlight_start": 1, "highlight_end": 2}],
                }],
            },
        })
        .to_string()
    }

    fn finding(rule: &str, file: &str, line: usize, text: &str) -> Finding {
        Finding {
            rule: rule.into(),
            file: file.into(),
            line,
            text: text.into(),
        }
    }

    #[test]
    fn clippy_reads_the_primary_span_and_its_text() {
        let output = clippy_line(
            "clippy::needless_return",
            "src/a.rs",
            12,
            "unnecessary return",
        );
        assert_eq!(
            clippy(&output, &missing).unwrap(),
            vec![finding(
                "clippy::needless_return",
                "src/a.rs",
                12,
                "unnecessary return"
            )]
        );
        // A non-primary span does not name the file.
        let two = r#"{"reason":"compiler-message","message":{"code":{"code":"clippy::x","explanation":null},"spans":[{"is_primary":false,"file_name":"src/b.rs","line_start":3},{"is_primary":true,"file_name":"src/a.rs","line_start":1}]}}"#;
        assert_eq!(
            clippy(two, &missing).unwrap(),
            vec![finding("clippy::x", "src/a.rs", 1, "")]
        );
    }

    #[test]
    fn clippy_leaves_other_reasons_and_messages_without_code() {
        let output = [
            "{\"reason\":\"build-finished\",\"success\":true}".to_string(),
            "{\"reason\":\"compiler-message\",\"message\":{\"spans\":[]}}".to_string(),
            clippy_line("clippy::y", "src/a.rs", 4, "one"),
        ]
        .join("\n");
        assert_eq!(
            clippy(&output, &missing).unwrap(),
            vec![finding("clippy::y", "src/a.rs", 4, "one")]
        );
    }

    #[test]
    fn clippy_counts_the_same_rule_file_and_line_once() {
        let once = clippy_line("clippy::y", "src/a.rs", 4, "one");
        let twice = clippy_line("clippy::y", "src/a.rs", 4, "one");
        let other = clippy_line("clippy::y", "src/a.rs", 9, "one");
        assert_eq!(
            clippy(&format!("{once}\n{twice}\n{other}"), &missing).unwrap(),
            vec![
                finding("clippy::y", "src/a.rs", 4, "one"),
                finding("clippy::y", "src/a.rs", 9, "one")
            ]
        );
    }

    #[test]
    fn clippy_skips_plain_lines_and_errors_on_broken_json() {
        let good = clippy_line("clippy::y", "src/a.rs", 4, "one");
        assert_eq!(
            clippy(&format!("warning: a plain line\n\n{good}\n"), &missing).unwrap(),
            vec![finding("clippy::y", "src/a.rs", 4, "one")]
        );
        assert!(clippy("{not json", &missing).is_err());
        // Cut output: the line begins with `{` but stops early.
        assert!(clippy("{\"reason\":\"comp", &missing).is_err());
    }

    #[test]
    fn ruff_reads_code_filename_and_row() {
        let read = reader("let x = 1;");
        let output = r#"[{"code":"F841","filename":"src/a.rs","location":{"row":7}}]"#;
        assert_eq!(
            ruff(output, &read).unwrap(),
            vec![finding("F841", "src/a.rs", 7, "let x = 1;")]
        );
    }

    #[test]
    fn ruff_text_is_empty_when_the_line_cannot_be_found() {
        let output = r#"[{"code":"F841","filename":"src/a.rs","location":{"row":7}}]"#;
        assert_eq!(
            ruff(output, &missing).unwrap(),
            vec![finding("F841", "src/a.rs", 7, "")]
        );
    }

    #[test]
    fn ruff_leaves_an_entry_without_code() {
        let output = r#"[{"filename":"src/a.rs","location":{"row":7}},{"code":"E501","filename":"src/b.rs","location":{"row":2}}]"#;
        assert_eq!(
            ruff(output, &missing).unwrap(),
            vec![finding("E501", "src/b.rs", 2, "")]
        );
    }

    #[test]
    fn ruff_errors_on_output_that_is_not_a_complete_array() {
        assert!(ruff("", &missing).is_err());
        assert!(ruff("[{\"code\":\"E501\"", &missing).is_err());
        assert!(ruff("{\"code\":\"E501\"}", &missing).is_err());
        assert_eq!(ruff("[]", &missing).unwrap(), Vec::new());
    }

    #[test]
    fn new_ones_ignores_lines_added_above_and_trimmed_text() {
        let before = vec![
            finding("clippy::y", "src/a.rs", 4, "one"),
            finding("clippy::z", "src/a.rs", 9, "two"),
        ];
        let after = vec![
            finding("clippy::y", "src/a.rs", 6, "  one\n"),
            finding("clippy::z", "src/a.rs", 11, "two  "),
        ];
        assert_eq!(new_ones(&before, &after), Vec::new());
    }

    #[test]
    fn new_ones_reports_one_removed_and_one_added() {
        let before = vec![finding("clippy::y", "src/a.rs", 4, "one")];
        let after = vec![finding("clippy::z", "src/a.rs", 4, "two")];
        assert_eq!(new_ones(&before, &after), vec![after[0].clone()]);
    }

    #[test]
    fn new_ones_keeps_only_the_extra_of_a_second_identical_line() {
        let before = vec![finding("clippy::y", "src/a.rs", 4, "  one")];
        let after = vec![
            finding("clippy::y", "src/a.rs", 4, "one  "),
            finding("clippy::y", "src/a.rs", 8, "one"),
        ];
        assert_eq!(new_ones(&before, &after), vec![after[1].clone()]);
        // A copy added above still leaves the last one by line counted as new.
        let after_above = vec![
            finding("clippy::y", "src/a.rs", 2, "one"),
            finding("clippy::y", "src/a.rs", 4, "one"),
        ];
        assert_eq!(
            new_ones(&before, &after_above),
            vec![after_above[1].clone()]
        );
    }

    #[test]
    fn new_ones_of_one_line_always_come_in_the_same_order() {
        let after: Vec<_> = (0..20)
            .map(|n| finding(&format!("rule-{n:02}"), "src/a.rs", 4, "one"))
            .collect();
        assert_eq!(new_ones(&[], &after), after);
    }

    #[test]
    fn new_ones_matches_a_renamed_file_by_rule_and_text() {
        let before = vec![
            finding("clippy::y", "src/old.rs", 4, "one"),
            finding("clippy::z", "src/old.rs", 9, "two"),
        ];
        let after = vec![
            finding("clippy::y", "src/new.rs", 5, "  one"),
            finding("clippy::z", "src/new.rs", 10, "  two"),
        ];
        assert_eq!(new_ones(&before, &after), Vec::new());
        let extra = finding("clippy::z", "src/new.rs", 12, "two");
        let mut after = after;
        after.push(extra.clone());
        assert_eq!(new_ones(&before, &after), vec![extra]);
    }

    #[test]
    fn new_ones_reports_a_finding_on_an_untouched_line_and_sorts() {
        let before = vec![
            finding("clippy::y", "src/a.rs", 4, "one"),
            finding("clippy::z", "src/b.rs", 2, "two"),
        ];
        let new_a = finding("clippy::x", "src/a.rs", 9, "four");
        let new_b = finding("clippy::w", "src/b.rs", 7, "three");
        let after = vec![
            new_b.clone(),
            before[1].clone(),
            new_a.clone(),
            before[0].clone(),
        ];
        assert_eq!(new_ones(&before, &after), vec![new_a, new_b]);
    }
}
