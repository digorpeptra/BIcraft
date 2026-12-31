//! Fuzz smoke test (M7.3): mutated JSON-RPC lines must get a reply or be ignored, never panic,
//! hang or exhaust memory. Mirrors the `mcp_handle` cargo-fuzz target (docs/dev/checks.md, "The smoke tests"). Also the
//! `http_request` target: request heads through the HTTP endpoint's parsing, routing and
//! authentication.
//!
//! Each input is a session: one message per line, on a fresh server. Messages that could touch
//! the file system (open/save/project tools and `file.*` / `project.*` commands, or any `path` /
//! `dir` argument) are dropped before they reach the server, so fuzzing never writes files.

use bicraft_mcp::{Server, handle};
use serde_json::{Value, json};

/// Substrings (ASCII case-insensitive, in any decoded JSON key or string) that mark a message
/// able to reach the file system. Shared with the fuzz target.
const FS_WORDS: &[&str] = &["open", "inspect", "save", "project", "file", "path", "dir"];

fn touches_fs(v: &Value) -> bool {
    let bad = |s: &str| {
        let s = s.to_ascii_lowercase();
        FS_WORDS.iter().any(|w| s.contains(w))
    };
    match v {
        Value::String(s) => bad(s),
        Value::Array(a) => a.iter().any(touches_fs),
        Value::Object(o) => o.iter().any(|(k, v)| bad(k) || touches_fs(v)),
        _ => false,
    }
}

/// Runs one session. Shared logic with the `mcp_handle` fuzz target.
fn session(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let mut server = Server::new();
    for line in text.split('\n').take(64) {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim())
            && touches_fs(&v)
        {
            continue;
        }
        if let Some(reply) = handle(&mut server, line) {
            assert!(
                serde_json::from_str::<Value>(&reply).is_ok(),
                "reply is JSON: {reply}"
            );
        }
    }
}

fn call(id: i64, name: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})
}

fn lines(msgs: &[Value]) -> Vec<u8> {
    msgs.iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes()
}

fn seeds() -> Vec<Vec<u8>> {
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "fuzz", "version": "0"}}});
    let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let model = vec![
        init.clone(),
        initialized.clone(),
        call(2, "new_model", json!({"name": "M"})),
        call(
            3,
            "add_table",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": "let x = 1 in x"}}),
        ),
        call(
            4,
            "add_column",
            json!({"table": "Sales", "name": "Amount", "data_type": "decimal"}),
        ),
        call(
            5,
            "add_column",
            json!({"table": "Sales", "name": "Qty", "data_type": "int64", "expression": "1"}),
        ),
        call(
            6,
            "add_measure",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        call(
            7,
            "set_measure",
            json!({"name": "Total", "new_name": "Total Sales", "update_report": true}),
        ),
        call(
            8,
            "validate_dax",
            json!({"expression": "CALCULATE([Total Sales], Sales[Qty] > 1)", "table": "Sales"}),
        ),
        call(9, "validate_model", json!({})),
        call(10, "model_summary", json!({})),
        call(
            11,
            "add_relationship",
            json!({"from": "Sales[Qty]", "to": "Sales[Amount]"}),
        ),
    ];
    let report = vec![
        init.clone(),
        call(2, "new_model", json!({"name": "M"})),
        call(3, "add_table", json!({"name": "T"})),
        call(
            4,
            "add_column",
            json!({"table": "T", "name": "C", "data_type": "string"}),
        ),
        call(
            5,
            "add_page",
            json!({"display_name": "Page 1", "width": 1280, "height": 720}),
        ),
        call(6, "report_summary", json!({})),
        call(
            7,
            "add_visual",
            json!({"page": "Page 1", "visual_type": "card", "x": 0, "y": 0, "width": 100, "height": 50,
            "fields": [{"role": "Values", "field": "T[C]"}]}),
        ),
        call(8, "validate_report", json!({})),
        call(
            9,
            "validate_dax_query",
            json!({"query": "EVALUATE SUMMARIZECOLUMNS(T[C]) ORDER BY T[C]"}),
        ),
    ];
    let commands = vec![
        init.clone(),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        call(3, "list_commands", json!({"filter": "measure"})),
        call(
            4,
            "run_command",
            json!({"command": "model.new", "params": {"name": "M"}}),
        ),
        call(
            5,
            "batch",
            json!({"commands": [
                {"command": "table.add", "params": {"name": "T"}},
                {"command": "column.add", "params": {"table": "T", "name": "C", "data_type": "int64"}},
                {"command": "measure.add", "params": {"table": "T", "name": "m", "expression": "SUM(T[C])"}},
                {"command": "measure.move", "params": {"name": "m", "table": "T"}},
                {"command": "role.add", "params": {"name": "R"}},
                {"command": "dax.validate", "params": {"expression": "1 +"}}
            ]}),
        ),
        json!([{"jsonrpc": "2.0", "id": 6, "method": "ping"}, {"jsonrpc": "2.0", "id": 7, "method": "nope"}]),
        json!({"jsonrpc": "2.0", "id": null, "method": "tools/call"}),
    ];
    vec![
        lines(&model),
        lines(&report),
        lines(&commands),
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}".to_vec(),
    ]
}

#[test]
fn mcp_handle() {
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"\n"[..],
        b"\"method\":\"tools/call\"",
        b"\"arguments\":{}",
        b"\"id\":",
        b"\"force\":true",
    ]);
    smoke::run("mcp_handle", &seeds(), &dict, 2000, session);
}

// ------------------------------------------------------------------------------------------------
// http_request: one request head through the HTTP endpoint's parsing, routing and authentication
// (`bicraft_mcp::http::fuzz_request`, the `http_request` cargo-fuzz target)

/// Shared logic with the `http_request` fuzz target: a head that parses has a rooted path, at
/// most the server's header count, and no control byte (a tab aside) in any header value.
fn exercise_head(data: &[u8]) {
    if let Some(head) = bicraft_mcp::http::fuzz_request(data) {
        assert!(head.path.starts_with('/'), "{head:?}");
        assert!(head.headers.len() <= 64, "{head:?}");
        for (name, value) in &head.headers {
            assert!(
                !value.bytes().any(|b| b < b' ' && b != b'\t'),
                "a control byte passed in {name}: {value:?}"
            );
        }
    }
}

fn http_seeds() -> Vec<Vec<u8>> {
    let token = bicraft_mcp::http::FUZZ_TOKEN;
    let cookie = "0123456789abcdef".repeat(4);
    vec![
        format!(
            "POST /w/a/mcp HTTP/1.1\r\nHost: localhost:7878\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\n\
             Mcp-Name: =?base64?bGlzdF9jb21tYW5kcw==?=\r\nContent-Length: 2\r\n\r\n{{}}"
        ),
        "GET /w/a/files/dir/Ventes%20%C3%A9t%C3%A9.pbix HTTP/1.1\r\nHost: localhost\r\n\
         X-Forwarded-User: ana\r\nX-Forwarded-Email: ana@example.com\r\nX-Forwarded-Groups: bi,ops\r\n\r\n"
            .to_string(),
        format!(
            "GET /w/a/view/api/state?v=0123456789abcdef0123456789abcdef HTTP/1.1\r\nHost: localhost\r\n\
             Cookie: theme=dark; bicraft_view={cookie}\r\nSec-Fetch-Site: same-origin\r\n\r\n"
        ),
        "POST /w/a/mcp/view/0123456789abcdef0123456789abcdef HTTP/1.0\nHost: [::1]\n\
         Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJpc3MiOiJodHRwczovL2lzc3Vlci5leGFtcGxlIn0.c2ln\n\n"
            .to_string(),
        "PUT /w/a/files/..%2F..%2Fetc%2Fpasswd HTTP/1.1\r\nHost: localhost\r\nOverwrite: T\r\n\
         Content-Length: 0\r\n\r\n"
            .to_string(),
        "GET /.well-known/oauth-protected-resource/w/a/mcp HTTP/1.1\r\nHost: localhost\r\n\r\n".to_string(),
    ]
    .into_iter()
    .map(String::into_bytes)
    .collect()
}

#[test]
fn http_request() {
    let dict: &[&[u8]] = &[
        b"\r\n",
        b"\n",
        b": ",
        b"\r",
        b"\0",
        b"\t",
        b"%2F",
        b"%00",
        b"%C3%A9",
        b"..",
        b"\\",
        b"Bearer ",
        b"Basic ",
        b"Content-Length: ",
        b"Transfer-Encoding: chunked",
        b"Host: localhost",
        b"Cookie: bicraft_view=",
        b"X-Forwarded-User: ",
        b"=?base64?",
        b"?=",
        b"/w/a/",
        b"files/",
        b"view/",
        b"/mcp",
        b"HTTP/1.1",
    ];
    smoke::run("http_request", &http_seeds(), dict, 20_000, exercise_head);
}

#[test]
fn fs_messages_are_filtered() {
    for name in ["open_file", "inspect_file", "save", "save_as", "new_project"] {
        assert!(touches_fs(&call(1, name, json!({}))));
    }
    assert!(touches_fs(&call(
        1,
        "run_command",
        json!({"command": "FILE.SAVE_AS"})
    )));
    assert!(touches_fs(&json!([{"params": {"x": {"Path": "a"}}}])));
    assert!(!touches_fs(&call(1, "add_page", json!({"display_name": "P"}))));
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
