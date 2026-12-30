//! One request to a model with tools, and what its answer asks for (docs/HARNESS.md, section 4).
//! Pure: it only builds and reads JSON.

use serde_json::{Value, json};

/// One turn of the conversation with a model.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    System(String),
    User(String),
    /// What the model said, and the calls it asked us to run.
    Assistant {
        text: String,
        calls: Vec<Call>,
        thinking: Option<Thinking>,
    },
    /// The result of one call, sent back under the id of that call.
    Tool {
        id: String,
        result: String,
    },
}

/// What a model thought before its answer. It goes back to the model, because without it a
/// model forgets its plan between two calls.
#[derive(Debug, Clone, PartialEq)]
pub struct Thinking {
    /// The field in which the provider gave it, and wants it back.
    field: &'static str,
    pub text: String,
}

/// The fields in which providers give the thinking as text.
const THINKING: [&str; 2] = ["reasoning_content", "reasoning"];

/// One tool call asked for by the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// Always an object; broken arguments carry a note for the model instead.
    pub arguments: Value,
}

/// A tool the model may ask for, with the JSON schema of its arguments.
#[derive(Debug, Clone)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

/// What the model answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<Call>,
    pub thinking: Option<Thinking>,
    /// The model stopped because it reached `max_tokens`.
    pub cut: bool,
    /// None when the provider did not say, which is not the same as zero.
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    /// How many of the answer's tokens were thinking.
    pub tokens_thinking: Option<u64>,
    /// Tokens of the conversation the provider read again instead of recomputing.
    pub tokens_read_again: Option<u64>,
}

/// The JSON body of a request to `/chat/completions`.
pub fn request(model: &str, messages: &[Message], tools: &[Tool], max_tokens: u32) -> Value {
    let messages: Vec<Value> = messages.iter().map(message).collect();
    let mut body = json!({"model": model, "messages": messages, "max_tokens": max_tokens});
    // Left out when there are none, because some providers refuse what they do not know.
    if !tools.is_empty() {
        body["tools"] = tools.iter().map(tool).collect();
    }
    body
}

fn message(m: &Message) -> Value {
    match m {
        Message::System(text) => json!({"role": "system", "content": text}),
        Message::User(text) => json!({"role": "user", "content": text}),
        Message::Assistant {
            text,
            calls,
            thinking,
        } => {
            // Null instead of leaving it out, because some servers want the field.
            let said = (!text.is_empty() || calls.is_empty()).then_some(text);
            let mut out = json!({"role": "assistant", "content": said});
            if !calls.is_empty() {
                out["tool_calls"] = calls.iter().map(call).collect();
            }
            if let Some(thinking) = thinking {
                out[thinking.field] = json!(thinking.text);
            }
            out
        }
        Message::Tool { id, result } => {
            json!({"role": "tool", "tool_call_id": id, "content": result})
        }
    }
}

fn call(c: &Call) -> Value {
    json!({
        "id": c.id,
        "type": "function",
        "function": {"name": c.name, "arguments": c.arguments.to_string()}
    })
}

fn tool(t: &Tool) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": t.name,
            "description": t.description,
            "parameters": t.schema
        }
    })
}

/// Read the first choice of a chat completions answer. Errors are for the model.
pub fn reply(body: &Value) -> Result<Reply, String> {
    let Some(choice) = body["choices"].as_array().and_then(|c| c.first()) else {
        return Err(
            "the answer has no choice; ask the model to answer again with a shorter request".into(),
        );
    };
    let cut = choice["finish_reason"].as_str() == Some("length");
    let text = text_of(&choice["message"]["content"]);
    let calls = match choice["message"]["tool_calls"].as_array() {
        Some(list) => list
            .iter()
            .enumerate()
            .map(|(at, raw)| read_call(raw, at))
            .collect::<Result<Vec<_>, _>>()?,
        None => Vec::new(),
    };
    if text.trim().is_empty() && calls.is_empty() && !cut {
        return Err("the answer has no text or tool calls; tell the model to answer or call one of its tools".into());
    }
    let thinking = THINKING.iter().find_map(|&field| {
        let text = choice["message"][field].as_str()?;
        let text = text.to_string();
        (!text.trim().is_empty()).then_some(Thinking { field, text })
    });
    let usage = &body["usage"];
    Ok(Reply {
        text,
        calls,
        thinking,
        cut,
        tokens_in: usage["prompt_tokens"].as_u64(),
        tokens_out: usage["completion_tokens"].as_u64(),
        tokens_thinking: usage["completion_tokens_details"]["reasoning_tokens"].as_u64(),
        tokens_read_again: usage["prompt_tokens_details"]["cached_tokens"].as_u64(),
    })
}

/// Starts unlike the ids that providers give, so that it cannot meet one of them.
fn made_up_id(at: usize) -> String {
    format!("conyard-call-{at}")
}

/// The text of an answer. Some providers give it as a list of parts.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => String::new(),
    }
}

fn read_call(raw: &Value, at: usize) -> Result<Call, String> {
    let name = raw["function"]["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| {
            "a tool call has no name; tell the model to name one of the tools it was given"
                .to_string()
        })?;
    let id = raw["id"]
        .as_str()
        .filter(|i| !i.is_empty())
        .map(String::from)
        .unwrap_or_else(|| made_up_id(at));
    let given = match &raw["function"]["arguments"] {
        Value::String(text) => serde_json::from_str::<Value>(text).ok(),
        Value::Null => None,
        other => Some(other.clone()),
    };
    let arguments = given.filter(Value::is_object).unwrap_or_else(|| {
        json!({"note": format!("the arguments of {name} are not a JSON object; give an object with the fields of the tool")})
    });
    Ok(Call {
        id,
        name: name.into(),
        arguments,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str) -> Tool {
        Tool {
            name: name.into(),
            description: format!("the tool {name}"),
            schema: json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}),
        }
    }

    #[test]
    fn a_request_carries_messages_tools_and_a_limit() {
        let body = request(
            "made-up/model",
            &[
                Message::System("be brief".into()),
                Message::User("read a file".into()),
                Message::Assistant {
                    text: String::new(),
                    calls: vec![Call {
                        id: "conyard-call-0".into(),
                        name: "read".into(),
                        arguments: json!({"path": "src/main.rs"}),
                    }],
                    thinking: None,
                },
                Message::Tool {
                    id: "conyard-call-0".into(),
                    result: "one line".into(),
                },
            ],
            &[tool("read")],
            64,
        );
        assert_eq!(body["model"], "made-up/model");
        assert_eq!(body["max_tokens"], 64);
        assert_eq!(
            body["messages"][0],
            json!({"role": "system", "content": "be brief"})
        );
        assert_eq!(
            body["messages"][1],
            json!({"role": "user", "content": "read a file"})
        );
        assert_eq!(
            body["messages"][2],
            json!({"role": "assistant", "content": null, "tool_calls": [{
                "id": "conyard-call-0", "type": "function",
                "function": {"name": "read", "arguments": "{\"path\":\"src/main.rs\"}"}
            }]})
        );
        assert_eq!(
            body["messages"][3],
            json!({"role": "tool", "tool_call_id": "conyard-call-0", "content": "one line"})
        );
        assert_eq!(
            body["tools"][0],
            json!({"type": "function", "function": {
                "name": "read", "description": "the tool read",
                "parameters": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}
            }})
        );
    }

    #[test]
    fn thinking_goes_back_in_the_field_it_came_in() {
        for field in THINKING {
            let mut said = json!({"content": "x"});
            said[field] = json!("first a, then b");
            let usage = json!({"completion_tokens_details": {"reasoning_tokens": 5}});
            let got = reply(&json!({"choices": [{"message": said}], "usage": usage})).unwrap();
            assert_eq!(got.tokens_thinking, Some(5));
            assert_eq!(got.thinking.as_ref().unwrap().text, "first a, then b");
            let back = Message::Assistant {
                text: got.text,
                calls: got.calls,
                thinking: got.thinking,
            };
            let body = request("m", &[back], &[], 9);
            let sent = body["messages"][0].as_object().unwrap();
            assert_eq!(sent[field], "first a, then b");
            assert_eq!(sent.len(), 3, "{sent:?}");
        }
        // Nothing, an empty text, or a form we do not know: the request stays as it was.
        for odd in [json!(null), json!(" "), json!([{"text": "x"}])] {
            let body = json!({"choices": [{"message": {"content": "x", "reasoning": odd}}]});
            assert_eq!(reply(&body).unwrap().thinking, None);
        }
    }

    #[test]
    fn text_only() {
        let got = reply(&json!({
            "choices": [{"message": {"role": "assistant", "content": "done"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 3, "prompt_tokens_details": {"cached_tokens": 8}}
        }))
        .unwrap();
        assert_eq!(got.text, "done");
        assert!(got.calls.is_empty());
        assert!(!got.cut);
        assert_eq!(
            (got.tokens_in, got.tokens_out, got.tokens_read_again),
            (Some(12), Some(3), Some(8))
        );
    }

    #[test]
    fn one_call() {
        let got = reply(&json!({
            "choices": [{"message": {"content": null, "tool_calls": [{
                "id": "call_1", "type": "function",
                "function": {"name": "read", "arguments": "{\"path\":\"src/main.rs\"}"}
            }]}, "finish_reason": "tool_calls"}]
        }))
        .unwrap();
        assert_eq!(got.text, "");
        assert!(!got.cut);
        assert_eq!(
            got.calls,
            vec![Call {
                id: "call_1".into(),
                name: "read".into(),
                arguments: json!({"path": "src/main.rs"})
            }]
        );
    }

    #[test]
    fn two_calls() {
        let got = reply(&json!({
            "choices": [{"message": {"content": "checking", "tool_calls": [
                {"id": "a", "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"a.rs\"}"}},
                {"id": "b", "type": "function", "function": {"name": "edit", "arguments": "{\"path\":\"a.rs\",\"old\":\"x\",\"new\":\"y\"}"}}
            ]}, "finish_reason": "tool_calls"}]
        }))
        .unwrap();
        assert_eq!(got.text, "checking");
        assert_eq!(got.calls.len(), 2);
        assert_eq!(
            (got.calls[0].id.as_str(), got.calls[1].id.as_str()),
            ("a", "b")
        );
        assert_eq!(got.calls[1].arguments["new"], "y");
    }

    #[test]
    fn broken_arguments_are_a_note_not_an_error() {
        for bad in ["not json", "[1, 2]", "\"text\"", ""] {
            let got = reply(&json!({
                "choices": [{"message": {"content": null, "tool_calls": [{
                    "id": "call_1", "type": "function",
                    "function": {"name": "read", "arguments": bad}
                }]}, "finish_reason": "tool_calls"}]
            }))
            .unwrap();
            let note = got.calls[0].arguments["note"].as_str().unwrap();
            assert!(note.contains("not a JSON object"), "{bad}: {note}");
            assert!(note.contains("object"), "{bad}: {note}");
            assert_eq!(got.calls[0].id, "call_1");
            assert_eq!(got.calls[0].name, "read");
        }
    }

    #[test]
    fn a_missing_id_is_made_from_its_position() {
        let got = reply(&json!({
            "choices": [{"message": {"tool_calls": [
                {"type": "function", "function": {"name": "read", "arguments": "{}"}},
                {"id": "given", "type": "function", "function": {"name": "write", "arguments": "{}"}},
                {"id": null, "type": "function", "function": {"name": "check", "arguments": "{}"}}
            ]}, "finish_reason": "tool_calls"}]
        }))
        .unwrap();
        assert_eq!(
            got.calls.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["conyard-call-0", "given", "conyard-call-2"]
        );
    }

    #[test]
    fn a_cut_answer_needs_no_text_or_calls() {
        let got = reply(&json!({
            "choices": [{"message": {"content": null}, "finish_reason": "length"}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 64}
        }))
        .unwrap();
        assert_eq!((got.text.as_str(), got.cut), ("", true));
        assert!(got.calls.is_empty());
        assert_eq!(got.tokens_read_again, None);
    }

    #[test]
    fn no_usage_and_no_empty_answer() {
        let got = reply(&json!({"choices": [{"message": {"content": "hi"}}]})).unwrap();
        assert_eq!(got.text, "hi");
        assert_eq!(
            (got.tokens_in, got.tokens_out, got.tokens_read_again),
            (None, None, None)
        );

        let empty = reply(&json!({"choices": [{"message": {"content": null}}]})).unwrap_err();
        assert!(empty.contains("no text or tool calls"), "{empty}");
        assert!(empty.contains("tell the model"), "{empty}");
        let none = reply(&json!({"choices": []})).unwrap_err();
        assert!(none.contains("ask the model"), "{none}");
    }

    #[test]
    fn an_answer_in_parts_keeps_its_text() {
        let parts = json!([{"type": "text", "text": "one "}, {"type": "image"}, {"text": "two"}]);
        let body = json!({"choices": [{"message": {"content": parts}}]});
        assert_eq!(reply(&body).unwrap().text, "one two");
        let none = json!({"choices": [{"message": {"content": []}}]});
        assert!(reply(&none).is_err());
    }

    #[test]
    fn a_turn_with_calls_only_has_an_empty_content_field() {
        let call = Call {
            id: "a".into(),
            name: "read".into(),
            arguments: json!({}),
        };
        let turn = |text: &str, calls: Vec<Call>| {
            let text = text.to_string();
            request(
                "m",
                &[Message::Assistant {
                    text,
                    calls,
                    thinking: None,
                }],
                &[],
                9,
            )["messages"][0]
                .clone()
        };
        assert_eq!(turn("", vec![call]).get("content"), Some(&Value::Null));
        assert_eq!(turn("", vec![])["content"], "");
        assert_eq!(turn("hi", vec![])["content"], "hi");
    }
}
