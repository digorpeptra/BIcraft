//! Fuzz smoke test: mutated byte streams through the language server (framing, JSON-RPC, the
//! lifecycle, document sync and every request) must get answers or be dropped, never panic, hang
//! or exhaust memory. Documents use `untitled:` URIs, so no input reaches the file system unless a
//! mutation makes a `file:` URI, which the server only reads.

use std::io::Cursor;

use serde_json::{Value, json};

fn framed(messages: &[Value]) -> Vec<u8> {
    let mut out = Vec::new();
    for m in messages {
        bicraft_lsp::write_message(&mut out, m).unwrap();
    }
    out
}

fn at(id: u64, method: &str, uri: &str, line: usize, character: usize) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method,
        "params": {"textDocument": {"uri": uri}, "position": {"line": line, "character": character}}})
}

fn seeds() -> Vec<Vec<u8>> {
    let open = |uri: &str, text: &str| {
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "languageId": "", "version": 1, "text": text}}})
    };
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let mut out = Vec::new();
    for (uri, text) in [
        ("untitled:q.dax", "EVALUATE ROW(\"x\", SUM(Sales[Amount]))"),
        (
            "untitled:m.m",
            "let\n    Source = Table.FromRows({}),\n    Next = Table.AddColumn(Source, \"x\", each 1)\nin\n    Next",
        ),
        (
            "untitled:t.tmdl",
            "table Sales\n\n\tmeasure Total = SUM(Sales[Amount])\n\n\tcolumn Amount\n\t\tdataType: decimal\n",
        ),
        // the layout: descriptions, fences, a partition's M, grouped objects, a JSON annotation
        (
            "untitled:f.tmdl",
            "/// é\n\ntable 'É'\n    /// d\n    measure M =   ```\n            SUM ( 'É'[x] )  \n            ```\n        formatString:0\n    partition p = m\n        source =\n            let a = 1 in a\n    annotation A =\n            {\n              \"k\": 1\n            }\n\nrole R\n\tmember 'a@b' = activeDirectory\n\tmember c\n",
        ),
        // a model of its own, read from its buffer
        (
            "file:///bicraft-lsp-smoke/model.bim",
            "{\n \"model\": {\"tables\": [{\"name\": \"é\", \"columns\": [{\"name\": \"c\"}], \"measures\": [{\"name\": \"m\", \"expression\": \"1\"}]}]}\n}\n",
        ),
    ] {
        out.push(framed(&[
            init.clone(),
            open(uri, text),
            json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {"textDocument": {"uri": uri, "version": 2},
                "contentChanges": [{"range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 9}}, "text": "é😀["}]}}),
            at(2, "textDocument/completion", uri, 0, 12),
            at(3, "textDocument/hover", uri, 0, 2),
            at(4, "textDocument/signatureHelp", uri, 0, 20),
            at(5, "textDocument/definition", uri, 2, 30),
            json!({"jsonrpc": "2.0", "id": 6, "method": "textDocument/formatting", "params": {"textDocument": {"uri": uri}}}),
            json!({"jsonrpc": "2.0", "method": "textDocument/didClose", "params": {"textDocument": {"uri": uri}}}),
            json!({"jsonrpc": "2.0", "id": 7, "method": "shutdown"}),
            json!({"jsonrpc": "2.0", "method": "exit"}),
        ]));
    }
    out
}

/// One session over the bytes; the log and the output are thrown away.
fn session(data: &[u8]) {
    let mut output = Vec::new();
    let mut log = Vec::new();
    let _ = bicraft_lsp::serve(
        Cursor::new(data),
        &mut output,
        bicraft_lsp::Options::default(),
        &mut log,
    );
}

#[test]
fn lsp_session() {
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"Content-Length: "[..],
        b"\r\n\r\n",
        b"\"method\":\"textDocument/didChange\"",
        b"\"character\":",
        b"\"line\":",
        b"file:///",
        b"[",
        b"'",
    ]);
    smoke::run("lsp_session", &seeds(), &dict, 2000, session);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
