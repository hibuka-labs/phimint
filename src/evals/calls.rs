//! Tool calls extracted from a session's `messages.jsonl`.
//!
//! The wire shape (phi-agent's window snapshot, one chat message per line):
//!
//! ```json
//! {"Assistant": {"tool_calls": [{"id": "call_1", "name": "read_file",
//!                               "arguments": "{\"path\": \"a.txt\"}"}]}}
//! {"Tool": {"tool_call_id": "call_1", "content": "..."}}
//! ```
//!
//! A call's failure is carried by the result text, never by structure:
//! `[Error]: …` for tool-level errors and `[Command Failed (exit code: N)]`
//! for non-zero shell exits. Both prefixes are pinned by tests — a rewording
//! of either must not silently stop the violation rules from firing.

use std::collections::HashMap;

use serde_json::Value;

/// One tool call joined with its result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub name: String,
    /// Arguments as the model sent them, normalized to canonical JSON key
    /// order so identical calls compare equal for the retry rule.
    pub args_json: String,
    /// Result text as recorded (`""` when the session ended before the
    /// result landed).
    pub result: String,
    pub failed: bool,
}

/// Result-text prefixes that mean "this call failed".
pub fn is_failure(content: &str) -> bool {
    let t = content.trim_start();
    t.starts_with("[Error]") || t.starts_with("[Command Failed")
}

/// Normalize an `arguments` string to canonical JSON (fall back to the raw
/// string when the model sent something unparseable).
fn normalize_args(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw) {
        Ok(v) => v.to_string(),
        Err(_) => raw.to_string(),
    }
}

/// Parse `messages.jsonl` content into joined tool calls, in call order.
pub fn parse_messages_jsonl(text: &str) -> Vec<ToolCall> {
    let mut named: Vec<(String, String, String)> = Vec::new(); // (id, name, args)
    let mut results: HashMap<String, String> = HashMap::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(a) = entry.get("Assistant") {
            if let Some(list) = a.get("tool_calls").and_then(Value::as_array) {
                for tc in list {
                    let id = tc
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = tc
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let args = tc
                        .get("arguments")
                        .map(|v| v.as_str().unwrap_or("").to_string())
                        .unwrap_or_default();
                    named.push((id, name, normalize_args(&args)));
                }
            }
        } else if let Some(t) = entry.get("Tool") {
            let id = t
                .get("tool_call_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let content = t
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            results.insert(id, content);
        }
    }

    named
        .into_iter()
        .map(|(id, name, args_json)| {
            let result = results.get(&id).cloned().unwrap_or_default();
            let failed = is_failure(&result);
            ToolCall {
                name,
                args_json,
                result,
                failed,
            }
        })
        .collect()
}

/// Read a session directory's `messages.jsonl`.
pub fn load_session_calls(session_dir: &std::path::Path) -> std::io::Result<Vec<ToolCall>> {
    let path = session_dir.join("messages.jsonl");
    let text = std::fs::read_to_string(&path)?;
    Ok(parse_messages_jsonl(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REC: &str = concat!(
        r#"{"System":{"content":"s"}}"#,
        "\n",
        r#"{"User":{"content":"do it"}}"#,
        "\n",
        r#"{"Assistant":{"content":null,"tool_calls":[{"id":"call_1","name":"execute_command","arguments":"{\"command\":\"ls\"}"}]}}"#,
        "\n",
        r#"{"Tool":{"tool_call_id":"call_1","name":null,"content":"a.txt"}}"#,
        "\n",
        r#"{"Assistant":{"content":"done","tool_calls":null}}"#,
        "\n",
    );

    #[test]
    fn joins_calls_with_results_by_id() {
        let calls = parse_messages_jsonl(REC);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "execute_command");
        assert_eq!(calls[0].result, "a.txt");
        assert!(!calls[0].failed);
    }

    #[test]
    fn failure_prefixes_are_pinned() {
        assert!(is_failure("[Error]: Edit 0 failed: old_text not found"));
        assert!(is_failure("  [Command Failed (exit code: 1)]\ncommand: x"));
        // Negative probes: near-miss wording must NOT count as failure.
        assert!(!is_failure("ok"));
        assert!(!is_failure("[Warning] exit code: 1 mentioned in output"));
        assert!(!is_failure("Error: found in file content"));
    }

    #[test]
    fn args_are_normalized_so_identical_calls_compare_equal() {
        let a = parse_messages_jsonl(concat!(
            r#"{"Assistant":{"tool_calls":[{"id":"c1","name":"execute_command","arguments":"{\"b\":1,\"a\":2}"}]}}"#,
            "\n",
            r#"{"Tool":{"tool_call_id":"c1","content":"[Command Failed (exit code: 1)]"}}"#,
            "\n",
            r#"{"Assistant":{"tool_calls":[{"id":"c2","name":"execute_command","arguments":"{\"a\":2,\"b\":1}"}]}}"#,
            "\n",
            r#"{"Tool":{"tool_call_id":"c2","content":"[Command Failed (exit code: 1)]"}}"#,
            "\n",
        ));
        assert_eq!(a[0].args_json, a[1].args_json);
        assert!(a[0].failed && a[1].failed);
    }
}
