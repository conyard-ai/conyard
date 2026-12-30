//! The check as a tool of a small server (Model Context Protocol, one line of JSON for each
//! message). An agent program that takes such tools then needs no shell to run the checks, so
//! its model can start no program at all.

use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// The argument that turns `conyard-check` into this server.
pub const ARGUMENT: &str = "--mcp";
/// The name of the server and of its one tool.
pub const SERVER: &str = "conyard";
pub const TOOL: &str = "check";

/// Answers until the other side closes. `ask` runs the checks: whether they passed, and the
/// text for the model.
pub fn serve(
    input: impl BufRead,
    mut output: impl Write,
    ask: impl Fn() -> Result<(bool, String), String>,
) -> std::io::Result<()> {
    for line in input.lines() {
        let Some(answer) = answer(&line?, &ask) else {
            continue;
        };
        writeln!(output, "{answer}")?;
        output.flush()?;
    }
    Ok(())
}

/// The answer to one message. Notes, which have no id, get none.
fn answer(line: &str, ask: impl Fn() -> Result<(bool, String), String>) -> Option<Value> {
    if line.trim().is_empty() {
        return None;
    }
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(refuse(&Value::Null, -32700, "this is no JSON"));
    };
    let id = message.get("id").filter(|id| !id.is_null())?;
    let given = &message["params"];
    let result = match message["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            // The version that the other side speaks; the few messages here are the same in all.
            "protocolVersion": given["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")},
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": [{
            "name": TOOL,
            "description": "Runs all checks of the project on your changes. It takes a while, \
                            so run it once your changes are complete.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
        }]}),
        "tools/call" if given["name"].as_str() == Some(TOOL) => {
            // Failed checks are a normal answer. Only checks that could not run are an error.
            let (failed, text) = match ask() {
                Ok((true, _)) => (false, "All checks pass.".to_string()),
                Ok((false, text)) => (false, text),
                Err(why) => (true, why),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": failed})
        }
        "tools/call" => return Some(refuse(id, -32602, "there is only the tool `check`")),
        _ => return Some(refuse(id, -32601, "this server only has the tool `check`")),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn refuse(id: &Value, code: i32, why: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": why}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn talk(lines: &[Value], ask: impl Fn() -> Result<(bool, String), String>) -> Vec<Value> {
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut output = Vec::new();
        serve(input.as_bytes(), &mut output, ask).unwrap();
        let output = String::from_utf8(output).unwrap();
        output
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn call(id: u32, tool: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": {}}})
    }

    #[test]
    fn a_program_gets_to_know_the_one_tool() {
        let got = talk(
            &[
                json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                    "params": {"protocolVersion": "2024-11-05", "capabilities": {}}}),
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list"}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
            ],
            || panic!("nobody asked for the checks"),
        );
        assert_eq!(got.len(), 3, "a note gets no answer: {got:?}");
        assert_eq!(got[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!((&got[0]["id"], &got[1]["id"]), (&json!(0), &json!("a")));
        let tools = got[1]["result"]["tools"].as_array().unwrap();
        assert_eq!((tools.len(), &tools[0]["name"]), (1, &json!(TOOL)));
        assert_eq!(got[2]["result"], json!({}));
    }

    #[test]
    fn the_checks_run_once_for_each_call_and_their_text_is_given() {
        let ran = Cell::new(0);
        let got = talk(&[call(1, TOOL), call(2, TOOL), call(3, TOOL)], || {
            ran.set(ran.get() + 1);
            match ran.get() {
                1 => Ok((false, "1 of 3 checks FAILED.\nline 2".into())),
                2 => Ok((true, "a long text".into())),
                _ => Err("cannot reach Conyard".into()),
            }
        });
        assert_eq!(ran.get(), 3);
        let result = |n: usize| {
            let result = &got[n]["result"];
            let text = result["content"][0]["text"].as_str().unwrap().to_string();
            (result["isError"].as_bool().unwrap(), text)
        };
        assert_eq!(result(0), (false, "1 of 3 checks FAILED.\nline 2".into()));
        assert_eq!(result(1), (false, "All checks pass.".into()));
        assert_eq!(result(2), (true, "cannot reach Conyard".into()));
    }

    #[test]
    fn anything_else_is_refused_and_runs_nothing() {
        let got = talk(
            &[
                call(1, "bash"),
                json!({"jsonrpc": "2.0", "id": 2, "method": "resources/list"}),
                json!({"jsonrpc": "2.0", "id": 3}),
                json!("no object"),
                json!({"jsonrpc": "2.0", "method": "tools/call", "params": {"name": TOOL}}),
            ],
            || panic!("nothing here may run the checks"),
        );
        let codes: Vec<_> = got
            .iter()
            .map(|a| a["error"]["code"].as_i64().unwrap())
            .collect();
        assert_eq!(codes, [-32602, -32601, -32601]);
        let mut output = Vec::new();
        serve("{broken\n\n".as_bytes(), &mut output, || panic!("no")).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("-32700") && output.lines().count() == 1);
    }
}
