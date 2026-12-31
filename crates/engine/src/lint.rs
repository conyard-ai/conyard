//! Turns the output of `cargo clippy --message-format=json` and of `ruff check --output-format=json`
//! into findings. Pure: no files, no programs, no clock.

use serde_json::Value;
use std::collections::HashSet;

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
}
