//! Minimal Model Context Protocol (MCP) server over stdio (`parrot mcp`).
//!
//! Coding agents can call Parrot as a tool without shell parsing: one tool,
//! `audit_diff`, runs the same audit as the CLI and returns the JSON report.
//! The server speaks newline-delimited JSON-RPC 2.0 and writes only protocol
//! messages to stdout; progress stays on stderr.

use crate::git::DiffMode;
use crate::Options;
use anyhow::Result;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

/// Read JSON-RPC messages from stdin until EOF and write responses to stdout.
pub fn serve() -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(request) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(response) = handle(&request) {
            writeln!(stdout, "{response}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// Handle one JSON-RPC request. Returns `None` for notifications (no `id`).
pub fn handle(request: &Value) -> Option<Value> {
    let id = request.get("id").cloned();
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if id.is_none() && method.starts_with("notifications/") {
        return None;
    }
    let id = id?;
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": request
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "parrot", "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => call_tool(request.get("params").unwrap_or(&Value::Null)),
        _ => Err(format!("unknown method: {method}")),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(message) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32602, "message": message }
        }),
    })
}

fn tools() -> Vec<Value> {
    vec![json!({
        "name": "audit_diff",
        "description": "Audit the tests and production lines touched by a git diff. Runs the static rules (PAR001-PAR011) and, unless static_only is true, diff-scoped mutation testing. Returns the full JSON report with findings, surviving mutants, and a summary.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "range": {
                    "type": "string",
                    "description": "Git range to audit, for example origin/main...HEAD or main..HEAD. Leave empty to audit the working tree against HEAD."
                },
                "static_only": {
                    "type": "boolean",
                    "description": "Run static rules only and skip mutation testing. Default: true.",
                    "default": true
                },
                "max_mutants": {
                    "type": "integer",
                    "description": "Maximum number of mutants to run (default 25).",
                    "minimum": 0
                },
                "dry_run": {
                    "type": "boolean",
                    "description": "Return the mutant plan without running tests. Default: false."
                }
            }
        }
    })]
}

fn call_tool(params: &Value) -> std::result::Result<Value, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if name != "audit_diff" {
        return Err(format!("unknown tool: {name}"));
    }
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let range = args
        .get("range")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_string);
    let mode = match range {
        Some(range) => DiffMode::Range(range),
        None => DiffMode::WorkingTree,
    };
    let options = Options {
        mode,
        static_only: args
            .get("static_only")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        max_mutants: args
            .get("max_mutants")
            .and_then(Value::as_u64)
            .map(|n| n as usize),
        timeout_multiplier: None,
        jobs: None,
        quiet: true,
        dry_run: args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        fail_on: None,
        fail_on_survivors: false,
        baseline: None,
        write_baseline: None,
        config: None,
        no_cache: false,
        no_test_selection: false,
        full_suite: false,
        confirm_survivors: true,
        cargo_features: Vec::new(),
        all_features: false,
    };
    let report = crate::run(options).map_err(|e| format!("{e:#}"))?;
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    Ok(json!({ "content": [{ "type": "text", "text": text }] }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_and_lists_the_audit_tool() {
        let init = handle(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }))
        .expect("response");
        assert_eq!(init["result"]["serverInfo"]["name"], "parrot");
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

        let list = handle(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        }))
        .expect("response");
        let tools = list["result"]["tools"].as_array().expect("tools");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "audit_diff");
        assert_eq!(tools[0]["inputSchema"]["type"], "object");
    }

    #[test]
    fn notifications_get_no_response() {
        assert!(handle(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .is_none());
    }

    #[test]
    fn unknown_method_and_tool_are_errors() {
        let bad_method = handle(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/list"
        }))
        .expect("response");
        assert!(bad_method["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown method"));

        let bad_tool = handle(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "nope", "arguments": {} }
        }))
        .expect("response");
        assert!(bad_tool["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown tool"));
    }
}
