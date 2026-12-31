//! Reads `claude -p --output-format stream-json` into the event lines of `agent/own.rs`.
//!
//! Pure: no files, no programs, no clock. A missing time is written as `0`.

use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// Turns Claude's lines into the event lines that `runner::Progress` and the log readers know.
#[derive(Debug, Default)]
pub struct Translator {
    /// Tool calls waiting for their `tool_result`: id -> (name, input).
    calls: HashMap<String, (String, Value)>,
    /// `message.id` values whose usage has been counted already.
    seen: HashSet<String>,
}

impl Translator {
    /// Reads one Claude event line; returns zero or more events like `agent/own.rs` writes.
    pub fn read(&mut self, line: &str) -> Vec<Value> {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        let Some(sid) = event["session_id"].as_str() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        match event["type"].as_str() {
            Some("assistant") => self.assistant(&event, sid, &mut out),
            Some("user") => self.user(&event, sid, &mut out),
            Some("result") => result(&event, sid, &mut out),
            _ => {}
        }
        out
    }

    fn assistant(&mut self, event: &Value, sid: &str, out: &mut Vec<Value>) {
        let message = &event["message"];
        for block in message["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") => {
                    if let Some(text) = block["text"].as_str() {
                        let part = json!({"text": text});
                        emit(out, sid, "text", part);
                    }
                }
                Some("tool_use") => {
                    if let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) {
                        self.calls
                            .insert(id.to_string(), (name.to_string(), block["input"].clone()));
                    }
                }
                _ => {}
            }
        }
        // Claude repeats one assistant message across several lines; count its usage once.
        let Some(id) = message["id"].as_str() else {
            return;
        };
        if !self.seen.insert(id.to_string()) {
            return;
        }
        let usage = &message["usage"];
        let count = |key: &str| usage[key].as_u64().unwrap_or(0);
        let tokens = json!({
            "input": count("input_tokens").saturating_add(count("cache_creation_input_tokens")),
            "output": 0, "reasoning": 0,
            "cache": {"read": count("cache_read_input_tokens"), "write": 0},
        });
        emit(out, sid, "step_finish", json!({"tokens": tokens}));
    }

    fn user(&mut self, event: &Value, sid: &str, out: &mut Vec<Value>) {
        for block in event["message"]["content"].as_array().into_iter().flatten() {
            if block["type"].as_str() != Some("tool_result") {
                continue;
            }
            let Some(id) = block["tool_use_id"].as_str() else {
                continue;
            };
            let Some((name, input)) = self.calls.remove(id) else {
                continue;
            };
            let Some((tool, input)) = call(&name, &input) else {
                continue;
            };
            let text = match &block["content"] {
                Value::String(text) => text.clone(),
                Value::Array(items) => items
                    .iter()
                    .filter_map(|item| item["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            let (status, field) = if block["is_error"].as_bool().unwrap_or(false) {
                ("error", "error")
            } else {
                ("completed", "output")
            };
            let part = json!({"tool": tool, "state": {
                "status": status, "input": input, field: text,
            }});
            emit(out, sid, "tool_use", part);
        }
    }
}

/// One event in the form of `agent/own.rs::log`.
fn emit(out: &mut Vec<Value>, sid: &str, kind: &str, part: Value) {
    out.push(json!({"type": kind, "timestamp": 0, "sessionID": sid, "part": part}));
}

/// Turns a Claude tool call into the tool name and input that the board knows.
/// `file_path` becomes `path` everywhere. Extra fields of `Read` and `Grep` are kept when given.
fn call(name: &str, input: &Value) -> Option<(String, Value)> {
    let fields = input.as_object()?;
    let path = fields
        .get("file_path")
        .or_else(|| fields.get("path"))
        .and_then(Value::as_str);
    let str_field = |key: &str| fields.get(key).and_then(Value::as_str);
    let (tool, data) = match name {
        "Read" => {
            let mut data = json!({"path": path?});
            // Claude says which part of the file it read, when it gave them.
            for key in ["offset", "limit"] {
                if let Some(value) = fields.get(key).and_then(Value::as_u64) {
                    data[key] = json!(value);
                }
            }
            ("read", data)
        }
        "Edit" => {
            let data = json!({
                "path": path?, "old": str_field("old_string")?, "new": str_field("new_string")?,
            });
            ("edit", data)
        }
        "Write" => ("write", json!({"path": path?})),
        "Grep" => {
            let mut data = json!({"pattern": str_field("pattern")?, "path": path});
            for key in ["glob", "output_mode"] {
                if let Some(value) = str_field(key) {
                    data[key] = json!(value);
                }
            }
            for key in ["-A", "-B", "-C"] {
                if let Some(value) = fields.get(key).and_then(Value::as_u64) {
                    data[key] = json!(value);
                }
            }
            ("grep", data)
        }
        "Glob" => ("glob", json!({"pattern": str_field("pattern")?})),
        "Bash" => ("shell", json!({"command": str_field("command")?})),
        other => {
            let mut renamed = Map::new();
            for (k, v) in fields {
                let key = if k == "file_path" { "path" } else { k };
                renamed.insert(key.to_string(), v.clone());
            }
            return Some((other.to_lowercase(), Value::Object(renamed)));
        }
    };
    Some((tool.to_string(), data))
}

/// The last Claude line: output tokens once, and an error when the run failed.
fn result(event: &Value, sid: &str, out: &mut Vec<Value>) {
    let output = event["usage"]["output_tokens"].as_u64().unwrap_or(0);
    let tokens = json!({
        "input": 0, "output": output, "reasoning": 0,
        "cache": {"read": 0, "write": 0},
    });
    emit(out, sid, "step_finish", json!({"tokens": tokens}));
    if event["is_error"].as_bool().unwrap_or(false) {
        let message = event["result"]
            .as_str()
            .unwrap_or("claude reported an error");
        let mut error = json!({"message": message});
        if let Some(status) = api_status(message) {
            error["status"] = json!(status);
        }
        emit(out, sid, "error", json!({}));
        out.last_mut().unwrap()["error"] = error;
    }
}

/// Claude writes `API Error: 401 ...` in the result text when a request was refused.
fn api_status(message: &str) -> Option<u16> {
    let prefix = "API Error: ";
    for rest in message.split(prefix).skip(1) {
        let bytes = rest.as_bytes();
        if bytes
            .get(..3)
            .is_some_and(|code| code.iter().all(u8::is_ascii_digit))
            && !bytes.get(3).is_some_and(u8::is_ascii_digit)
        {
            return std::str::from_utf8(&bytes[..3]).ok()?.parse().ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Progress;

    fn line(kind: &str, value: Value) -> String {
        let map = value.as_object().unwrap().clone();
        let mut event = json!({"type": kind, "session_id": "made-up"});
        event.as_object_mut().unwrap().extend(map);
        event.to_string()
    }
    fn assistant(id: &str, content: Value, usage: Value) -> String {
        let message = json!({"id": id, "content": content, "usage": usage});
        line("assistant", json!({"message": message}))
    }
    fn tool_result(id: &str, content: Value, error: bool) -> String {
        let block = json!({"type": "tool_result", "tool_use_id": id,
            "content": content, "is_error": error});
        line("user", json!({"message": {"content": [block]}}))
    }

    #[test]
    fn text_and_one_step_finish_per_message_id() {
        let mut t = Translator::default();
        let usage = json!({"input_tokens": 10, "cache_creation_input_tokens": 4,
            "cache_read_input_tokens": 100, "output_tokens": 7});
        let raw = assistant(
            "m1",
            json!([{"type": "text", "text": "hello"}]),
            usage.clone(),
        );
        let events = t.read(&raw);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["type"], "text");
        assert_eq!(events[0]["timestamp"], 0);
        assert_eq!(events[0]["sessionID"], "made-up");
        assert_eq!(events[0]["part"]["text"], "hello");
        assert_eq!(events[1]["type"], "step_finish");
        assert_eq!(events[1]["part"]["tokens"]["input"], 14);
        assert_eq!(events[1]["part"]["tokens"]["cache"]["read"], 100);
        assert_eq!(events[1]["part"]["tokens"]["output"], 0);
        // A second line of the same message gives text, but no usage.
        let raw = assistant("m1", json!([{"type": "text", "text": "again"}]), usage);
        assert_eq!(t.read(&raw).len(), 1);
        let raw = assistant("m2", json!([]), json!({}));
        assert_eq!(t.read(&raw).len(), 1);
        let huge = json!({"input_tokens": u64::MAX, "cache_creation_input_tokens": 1});
        let events = t.read(&assistant("m3", json!([]), huge));
        assert_eq!(events[0]["part"]["tokens"]["input"], u64::MAX);
    }

    #[test]
    fn tool_results_carry_the_call_they_answer() {
        let mut t = Translator::default();
        let content = json!([
            {"type": "tool_use", "id": "c1", "name": "Read", "input": {"file_path": "a/one.txt"}},
            {"type": "tool_use", "id": "c2", "name": "Edit",
                "input": {"file_path": "a/one.txt", "old_string": "a", "new_string": "b"}},
            {"type": "tool_use", "id": "c3", "name": "Write", "input": {"file_path": "a/two.txt"}},
            {"type": "tool_use", "id": "c4", "name": "Grep",
                "input": {"pattern": "needle", "path": "a"}},
            {"type": "tool_use", "id": "c5", "name": "Glob", "input": {"pattern": "*.txt"}},
            {"type": "tool_use", "id": "c6", "name": "Bash", "input": {"command": "check"}},
            {"type": "tool_use", "id": "c7", "name": "Task",
                "input": {"file_path": "a/three.txt", "note": 2}},
            {"type": "tool_use", "id": "c8", "name": "Read", "input": {"file_path": "a/missing.txt"}},
        ]);
        let raw = assistant("m1", content, json!({}));
        t.read(&raw);
        let cases = json!([
            {"id": "c1", "tool": "read", "input": {"path": "a/one.txt"},
                "text": "one", "status": "completed", "field": "output"},
            {"id": "c2", "tool": "edit", "input": {"path": "a/one.txt", "old": "a", "new": "b"},
                "text": "two", "status": "completed", "field": "output"},
            {"id": "c3", "tool": "write", "input": {"path": "a/two.txt"},
                "text": "three", "status": "error", "field": "error"},
            {"id": "c4", "tool": "grep", "input": {"pattern": "needle", "path": "a"},
                "text": "four", "status": "completed", "field": "output"},
            {"id": "c5", "tool": "glob", "input": {"pattern": "*.txt"},
                "text": "five", "status": "completed", "field": "output"},
            {"id": "c6", "tool": "shell", "input": {"command": "check"},
                "text": "six", "status": "completed", "field": "output"},
            {"id": "c7", "tool": "task", "input": {"path": "a/three.txt", "note": 2},
                "text": "seven", "status": "error", "field": "error"},
        ]);
        let list = cases.as_array().unwrap();
        let mut events = Vec::new();
        for (i, case) in list.iter().enumerate() {
            let text = case["text"].as_str().unwrap();
            let content = if i % 2 == 0 {
                json!(text)
            } else {
                json!([{"type": "text", "text": text}])
            };
            let error = case["status"] == "error";
            events.extend(t.read(&tool_result(case["id"].as_str().unwrap(), content, error)));
        }
        assert_eq!(events.len(), list.len(), "c8 has no result");
        for (event, case) in events.iter().zip(list) {
            assert_eq!(event["type"], "tool_use");
            assert_eq!(event["sessionID"], "made-up");
            assert_eq!(event["part"]["tool"], case["tool"]);
            assert_eq!(event["part"]["state"]["input"], case["input"]);
            assert_eq!(event["part"]["state"]["status"], case["status"]);
            assert_eq!(
                event["part"]["state"][case["field"].as_str().unwrap()],
                case["text"]
            );
        }
        assert!(
            t.read(&tool_result("unknown", json!("nothing"), false))
                .is_empty()
        );
    }

    #[test]
    fn result_line_gives_output_and_error() {
        let mut t = Translator::default();
        let raw = line(
            "result",
            json!({"usage": {"output_tokens": 19}, "is_error": false}),
        );
        let events = t.read(&raw);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["part"]["tokens"]["output"], 19);
        assert_eq!(events[0]["part"]["tokens"]["input"], 0);
        let raw = line(
            "result",
            json!({"usage": {"output_tokens": 3},
            "is_error": true, "result": "failed"}),
        );
        let events = t.read(&raw);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["part"]["tokens"]["output"], 3);
        assert_eq!(events[1]["type"], "error");
        assert_eq!(events[1]["timestamp"], 0);
        assert_eq!(events[1]["sessionID"], "made-up");
        assert_eq!(events[1]["error"]["message"], "failed");
        assert!(events[1]["error"].get("status").is_none());
    }

    #[test]
    fn api_error_numbers_reach_progress_and_refusal() {
        use crate::refusal::Refusal;
        let cases = [
            ("API Error: 401 unauthorized", 401, Refusal::WrongKey),
            ("API Error: 529 overloaded", 529, Refusal::ProviderDown),
        ];
        for (text, status, expected) in cases {
            let mut t = Translator::default();
            let raw = line(
                "result",
                json!({"usage": {"output_tokens": 0},
                    "is_error": true, "result": text}),
            );
            let events = t.read(&raw);
            assert_eq!(events.len(), 2);
            assert_eq!(
                events[1]["error"],
                json!({"message": text, "status": status})
            );
            let event = events[1].to_string();
            assert_eq!(crate::refusal::read(&event), Some(expected));
            let mut p = Progress::default();
            p.read(&event);
            assert_eq!(p.refusal, Some(expected));
        }
        assert_eq!(api_status("API Error: 40 short"), None);
        assert_eq!(api_status("API Error: 4010 long"), None);
    }

    #[test]
    fn read_keeps_offset_and_limit_only_when_given() {
        let mut t = Translator::default();
        let mut events = |input: Value| {
            let raw = assistant(
                "m1",
                json!([{"type": "tool_use", "id": "c1", "name": "Read", "input": input}]),
                json!({}),
            );
            t.read(&raw);
            let events = t.read(&tool_result("c1", json!("body"), false));
            assert_eq!(events.len(), 1);
            events[0]["part"]["state"]["input"].clone()
        };
        let both = events(json!({"file_path": "a/one.txt", "offset": 10, "limit": 40}));
        assert_eq!(
            both,
            json!({"path": "a/one.txt", "offset": 10, "limit": 40})
        );
        assert_eq!(
            events(json!({"file_path": "a/one.txt"})),
            json!({"path": "a/one.txt"})
        );
        // A field that is not a number stays out.
        assert_eq!(
            events(json!({"file_path": "a/one.txt", "offset": "many"})),
            json!({"path": "a/one.txt"})
        );
    }

    #[test]
    fn grep_keeps_glob_and_the_context_fields() {
        let mut t = Translator::default();
        let raw = assistant(
            "m1",
            json!([{"type": "tool_use", "id": "g1", "name": "Grep",
                "input": {"pattern": "needle", "glob": "*.rs", "output_mode": "files_with_matches",
                    "-A": 2, "-C": 0}}]),
            json!({}),
        );
        t.read(&raw);
        let events = t.read(&tool_result("g1", json!("found"), false));
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0]["part"]["state"]["input"],
            json!({"pattern": "needle", "path": null, "glob": "*.rs",
                "output_mode": "files_with_matches", "-A": 2, "-C": 0})
        );
    }

    #[test]
    fn other_and_broken_lines_give_nothing() {
        let mut t = Translator::default();
        for raw in [
            "{oops",
            "[]",
            r#"{"type":"system","session_id":"made-up"}"#,
            r#"{"type":"rate_limit_event","session_id":"made-up"}"#,
            r#"{"type":"assistant","message":{"id":"x"}}"#,
            r#"{"type":"user","message":{"content":"plain prompt"}}"#,
        ] {
            assert!(t.read(raw).is_empty(), "{raw}");
        }
    }

    #[test]
    fn progress_adds_up_tokens_and_steps() {
        let mut t = Translator::default();
        let mut p = Progress::default();
        let mut feed = |raw: &str| {
            for event in t.read(raw) {
                assert_eq!(p.read(&event.to_string()), None);
            }
        };
        let usage = json!({"input_tokens": 20, "cache_creation_input_tokens": 5,
            "cache_read_input_tokens": 80});
        let call = json!({"type": "tool_use", "id": "c1", "name": "Read",
            "input": {"file_path": "a/one.txt"}});
        let raw = assistant("m1", json!([call]), usage.clone());
        feed(&raw);
        let raw = tool_result("c1", json!("hello"), false);
        feed(&raw);
        let raw = assistant("m1", json!([{"type": "text", "text": "done"}]), usage);
        feed(&raw);
        let raw = line(
            "result",
            json!({"usage": {"output_tokens": 12}, "is_error": false}),
        );
        feed(&raw);
        assert_eq!(p.session.as_deref(), Some("made-up"));
        assert_eq!(p.tokens_in, 25);
        assert_eq!(p.tokens_out, 12);
        assert_eq!(p.steps, 1);
        assert_eq!(p.answer, "done");
        assert_eq!(p.unknown_events, 0);
    }
}
