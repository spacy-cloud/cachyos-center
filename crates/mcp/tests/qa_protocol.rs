//! Additional protocol checks from the independent review of PR #3 (rmcp
//! 3.5 -> 3.12). They pin behaviour that the update changed or could change
//! and that `host.rs` does not cover:
//!
//! - methods of capabilities the server does not advertise (prompts,
//!   resources) are rejected with "method not found" (-32601);
//! - every success output carries all fields its `outputSchema` marks as
//!   required (rmcp 3.9 generates the schema for the serialize contract);
//! - an oversized request line is answered and does not kill the server.
//!
//! Raw JSON-RPC over stdio, temporary XDG directories, nothing is written
//! outside of them.

use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const BINARY: &str = env!("CARGO_BIN_EXE_cachyos-center-mcp");

struct Server {
    _root: tempfile::TempDir,
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Server {
    async fn start(mcp_enabled: bool) -> Self {
        let root = tempfile::tempdir().expect("temporary directory");
        let mut cmd = Command::new(BINARY);
        for dir in ["config", "data", "cache", "state"] {
            let path = root.path().join(dir);
            std::fs::create_dir_all(&path).expect("XDG directory");
            cmd.env(format!("XDG_{}_HOME", dir.to_uppercase()), path);
        }
        if mcp_enabled {
            let dir = root.path().join("config").join("cachyos-center");
            std::fs::create_dir_all(&dir).expect("settings directory");
            std::fs::write(dir.join("settings.toml"), "mcpEnabled = true\n").expect("settings");
        }
        let mut child = cmd
            .env("CACHYOS_CENTER_LOG", "error")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn cachyos-center-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
        let mut server = Self {
            _root: root,
            child,
            stdin,
            lines,
        };
        let init = server
            .request(json!({
                "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "qa-protocol", "version": "0" }
                }
            }))
            .await;
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        server
            .send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string())
            .await;
        server
    }

    async fn send(&mut self, line: &str) {
        self.stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("write request");
        self.stdin.flush().await.expect("flush");
    }

    /// Sends one request and returns the response with the same id.
    async fn request(&mut self, request: Value) -> Value {
        let id = request["id"].clone();
        self.send(&request.to_string()).await;
        loop {
            let line = tokio::time::timeout(Duration::from_secs(30), self.lines.next_line())
                .await
                .expect("response in time")
                .expect("read stdout")
                .expect("server closed stdout");
            let message: Value = serde_json::from_str(&line).expect("stdout line is JSON");
            if message["id"] == id {
                return message;
            }
        }
    }

    async fn finish(mut self) {
        drop(self.stdin);
        let status = tokio::time::timeout(Duration::from_secs(10), self.child.wait())
            .await
            .expect("server exits after EOF")
            .expect("exit status");
        assert!(status.success(), "{status}");
    }
}

#[tokio::test]
async fn unadvertised_capabilities_are_method_not_found() {
    let mut server = Server::start(false).await;
    for (id, method) in [(1, "prompts/list"), (2, "resources/list")] {
        let answer = server
            .request(json!({ "jsonrpc": "2.0", "id": id, "method": method }))
            .await;
        assert_eq!(answer["error"]["code"], -32601, "{method}: {answer}");
    }
    let ping = server
        .request(json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }))
        .await;
    assert_eq!(ping["result"], json!({}), "{ping}");
    server.finish().await;
}

/// Resolves a local `$ref` (`#/$defs/...`).
fn resolve<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    match schema.get("$ref").and_then(Value::as_str) {
        Some(reference) => {
            let pointer = reference.strip_prefix('#').expect("local reference");
            resolve(root, root.pointer(pointer).expect("reference target"))
        }
        None => schema,
    }
}

/// Collects required fields missing in `value`, following `properties`,
/// `items` and `$ref`; for `anyOf` the branch with the fewest misses counts.
fn missing_required(
    root: &Value,
    schema: &Value,
    value: &Value,
    path: &str,
    out: &mut Vec<String>,
) {
    let schema = resolve(root, schema);
    if let Some(branches) = schema.get("anyOf").and_then(Value::as_array) {
        let best = branches
            .iter()
            .map(|b| {
                let mut misses = Vec::new();
                missing_required(root, b, value, path, &mut misses);
                misses
            })
            .min_by_key(Vec::len)
            .unwrap_or_default();
        out.extend(best);
        return;
    }
    match value {
        Value::Object(map) => {
            for field in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !map.contains_key(field) {
                    out.push(format!("{path}.{field}"));
                }
            }
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                for (key, item) in map {
                    if let Some(sub) = properties.get(key) {
                        missing_required(root, sub, item, &format!("{path}.{key}"), out);
                    }
                }
            }
        }
        Value::Array(items) => {
            if let Some(sub) = schema.get("items") {
                for (i, item) in items.iter().enumerate().take(20) {
                    missing_required(root, sub, item, &format!("{path}[{i}]"), out);
                }
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn outputs_carry_every_required_field_of_their_schema() {
    let mut server = Server::start(true).await;
    let list = server
        .request(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .await;
    let tools = list["result"]["tools"].as_array().expect("tools").clone();
    let calls = [
        ("system_get_summary", json!({})),
        ("updates_list", json!({})),
        ("packages_search", json!({ "query": "linux", "limit": 5 })),
        ("packages_installed", json!({ "limit": 3 })),
        ("operations_recent", json!({ "limit": 20 })),
        ("health_get", json!({})),
        ("packages_search", json!({ "query": "a" })), // error body
    ];
    let mut checked = 0;
    for (i, (name, arguments)) in calls.into_iter().enumerate() {
        let schema = tools
            .iter()
            .find(|t| t["name"] == name)
            .map(|t| t["outputSchema"].clone())
            .expect("tool listed");
        let answer = server
            .request(json!({
                "jsonrpc": "2.0", "id": 10 + i, "method": "tools/call",
                "params": { "name": name, "arguments": arguments }
            }))
            .await;
        let content = &answer["result"]["structuredContent"];
        assert!(content.is_object(), "{name}: {answer}");
        let mut misses = Vec::new();
        missing_required(&schema, &schema, content, "$", &mut misses);
        assert!(
            misses.is_empty(),
            "{name}: required fields missing: {misses:?}"
        );
        checked += 1;
    }
    assert_eq!(checked, 7);
    server.finish().await;
}

#[tokio::test]
async fn oversized_request_is_answered_and_the_server_survives() {
    let mut server = Server::start(true).await;
    let query = "x".repeat(20 * 1024 * 1024);
    let answer = server
        .request(json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "packages_search", "arguments": { "query": query } }
        }))
        .await;
    let rejected = answer.get("error").is_some() || answer["result"]["isError"] == json!(true);
    assert!(
        rejected,
        "oversized request accepted: {}",
        &answer.to_string()[..200.min(answer.to_string().len())]
    );
    let ping = server
        .request(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .await;
    assert_eq!(ping["result"], json!({}), "{ping}");
    server.finish().await;
}
