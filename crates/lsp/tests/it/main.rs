//! The language server end to end: framed messages in, framed messages out, over in-memory
//! streams, on a synthetic PBIP project written by the test.

use std::io::Cursor;
use std::path::Path;

use bicraft_lsp::{Frame, Options, path_uri, read_message, serve};
use serde_json::{Value, json};

#[path = "../../../../testsupport/tempdir.rs"]
mod tempdir;
use tempdir::TempDir;

const SALES: &str = "table Sales\n\n\tmeasure Total = SUM(Sales[Amont])\n\n\tcolumn Amount\n\t\tdataType: decimal\n\t\tsummarizeBy: sum\n\t\tsourceColumn: Amount\n\n\tcolumn Qty\n\t\tdataType: int64\n\t\tsourceColumn: Qty\n";

/// A project `Shop` whose `Sales` table has the columns Amount and Qty and the measure Total.
fn project(dir: &Path) {
    let def = dir.join("Shop.SemanticModel").join("definition");
    std::fs::create_dir_all(def.join("tables")).unwrap();
    std::fs::write(dir.join("Shop.pbip"), "{}").unwrap();
    std::fs::write(
        def.join("database.tmdl"),
        "database Shop\n\tcompatibilityLevel: 1600\n",
    )
    .unwrap();
    std::fs::write(
        def.join("model.tmdl"),
        "model Model\n\tculture: en-US\n\nref table Sales\n",
    )
    .unwrap();
    std::fs::write(
        def.join("tables").join("Sales.tmdl"),
        SALES.replace("Amont", "Amount"),
    )
    .unwrap();
}

/// The framed bytes of messages.
fn frames(messages: &[Value]) -> Vec<u8> {
    let mut out = Vec::new();
    for m in messages {
        bicraft_lsp::write_message(&mut out, m).unwrap();
    }
    out
}

/// Runs a whole session; the messages the server wrote, and whether it ended cleanly.
fn session(input: Vec<u8>, options: Options) -> (Vec<Value>, bool) {
    let mut output = Vec::new();
    let mut log = Vec::new();
    let clean = serve(Cursor::new(input), &mut output, options, &mut log).unwrap();
    let mut r = Cursor::new(output);
    let mut out = Vec::new();
    while let Some(f) = read_message(&mut r).unwrap() {
        match f {
            Frame::Body(b) => out.push(serde_json::from_slice(&b).unwrap()),
            Frame::Skipped(why) => panic!("the server wrote a bad frame: {why}"),
        }
    }
    (out, clean)
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn note(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

fn open(uri: &str, text: &str) -> Value {
    note(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "", "version": 1, "text": text}}),
    )
}

fn change(uri: &str, version: u64, text: &str) -> Value {
    note(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}),
    )
}

fn at(uri: &str, id: u64, method: &str, line: usize, character: usize) -> Value {
    request(
        id,
        method,
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}}),
    )
}

fn result(out: &[Value], id: u64) -> &Value {
    out.iter()
        .find(|m| m["id"] == json!(id))
        .unwrap_or_else(|| panic!("no answer to request {id}"))
}

/// The diagnostics published for `uri`, in order.
fn published<'a>(out: &'a [Value], uri: &str) -> Vec<&'a Vec<Value>> {
    out.iter()
        .filter(|m| m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == uri)
        .map(|m| m["params"]["diagnostics"].as_array().unwrap())
        .collect()
}

/// The text a protocol range covers, its characters counted in UTF-16 units.
fn covered(text: &str, range: &Value) -> String {
    let unit = |line: usize, ch: usize| -> usize {
        let start: usize = text.split('\n').take(line).map(|l| l.len() + 1).sum();
        let l = text.split('\n').nth(line).unwrap_or("");
        let mut units = 0;
        for (i, c) in l.char_indices() {
            if units >= ch {
                return start + i;
            }
            units += c.len_utf16();
        }
        start + l.len()
    };
    let p = |k: &str| {
        unit(
            range[k]["line"].as_u64().unwrap() as usize,
            range[k]["character"].as_u64().unwrap() as usize,
        )
    };
    text[p("start")..p("end")].to_string()
}

fn init(root: &Path) -> Vec<Value> {
    vec![
        request(
            1,
            "initialize",
            json!({"rootUri": path_uri(root), "capabilities": {}}),
        ),
        note("initialized", json!({})),
    ]
}

#[test]
fn a_session_checks_completes_and_jumps_across_the_project() {
    let dir = TempDir::new("lsp-session");
    project(&dir);
    let sales = path_uri(&dir.join("Shop.SemanticModel/definition/tables/Sales.tmdl"));
    let query = path_uri(&dir.join("queries.dax"));
    let typing = path_uri(&dir.join("typing.dax"));
    let def = dir.join("Shop.SemanticModel/definition");
    let settings: Vec<(String, String)> = ["model.tmdl", "database.tmdl"]
        .iter()
        .map(|f| {
            (
                path_uri(&def.join(f)),
                std::fs::read_to_string(def.join(f)).unwrap(),
            )
        })
        .collect();
    let query_text = "EVALUATE ROW(\"x\", [Total], \"y\", [Margin])";
    let typing_text = "EVALUATE ROW(\"x\", SUM(Sales[";
    let with_margin = format!(
        "{}\n\tmeasure Margin = [Total] * 2\n",
        SALES.replace("Amont", "Amount")
    );
    let mut msgs = init(&dir);
    msgs.extend([
        // an unknown column in an unsaved measure
        open(&sales, SALES),
        // fixed
        change(&sales, 2, &SALES.replace("Amont", "Amount")),
        // a query using a measure the saved files do not have yet
        open(&query, query_text),
        // the unsaved TMDL buffer adds it
        change(&sales, 3, &with_margin),
        at(&query, 2, "textDocument/definition", 0, 20),
        open(&typing, typing_text),
        at(&typing, 3, "textDocument/completion", 0, typing_text.len()),
        at(&typing, 4, "textDocument/hover", 0, 19),
        at(&typing, 5, "textDocument/signatureHelp", 0, typing_text.len()),
        request(
            6,
            "textDocument/formatting",
            json!({"textDocument": {"uri": query}, "options": {"tabSize": 4, "insertSpaces": true}}),
        ),
        open(&settings[0].0, &settings[0].1),
        open(&settings[1].0, &settings[1].1),
        request(7, "shutdown", Value::Null),
        note("exit", Value::Null),
    ]);
    let (out, clean) = session(frames(&msgs), Options::default());
    assert!(clean, "shutdown then exit ends cleanly");
    assert!(result(&out, 1)["result"]["capabilities"]["definitionProvider"] == true);

    // the unknown column, at its reference in the measure's line
    let on_sales = published(&out, &sales);
    let first = on_sales.first().unwrap();
    assert_eq!(first.len(), 1, "{first:?}");
    let d = &first[0];
    assert_eq!(d["severity"], 1);
    assert_eq!(d["range"]["start"]["line"], 2);
    let text = covered(SALES, &d["range"]);
    assert_eq!(text, "Sales[Amont]", "the range covers the reference");
    assert_eq!(d["code"], "unknown-column");
    assert!(!d["message"].as_str().unwrap().ends_with(']'), "{d}");
    // the fix clears it
    assert!(on_sales.get(1).unwrap().is_empty());

    // [Margin] is unknown until the unsaved TMDL buffer declares it
    let on_query = published(&out, &query);
    let unknown = |ds: &Vec<Value>| {
        ds.iter()
            .any(|d| d["message"].as_str().unwrap().contains("Margin"))
    };
    assert!(unknown(on_query.first().unwrap()), "{on_query:?}");
    assert!(!unknown(on_query.last().unwrap()), "{on_query:?}");

    // [Total] jumps to its line in the TMDL file
    let def = &result(&out, 2)["result"];
    assert_eq!(def["uri"], json!(sales));
    assert_eq!(def["range"]["start"]["line"], 2);

    // after `Sales[`: the table's columns
    let items = result(&out, 3)["result"]["items"].as_array().unwrap();
    let labels: Vec<&str> = items.iter().map(|i| i["label"].as_str().unwrap()).collect();
    assert!(labels.iter().any(|l| l.contains("[Amount]")), "{labels:?}");
    assert!(labels.iter().any(|l| l.contains("[Qty]")), "{labels:?}");

    // SUM's signature, in the hover and the signature help
    let hover = result(&out, 4)["result"]["contents"]["value"].as_str().unwrap();
    assert!(hover.contains("SUM("), "{hover}");
    let help = &result(&out, 5)["result"];
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .starts_with("SUM("),
        "{help}"
    );

    // the model's own settings files hold nothing to report
    for (uri, _) in &settings {
        let ds = published(&out, uri);
        assert!(!ds.is_empty() && ds.iter().all(|d| d.is_empty()), "{uri}: {ds:?}");
    }

    // the query laid out by dax.format
    let edits = result(&out, 6)["result"].as_array().unwrap();
    assert!(!edits.is_empty());
}

#[test]
fn positions_count_utf16_units() {
    let dir = TempDir::new("lsp-utf16");
    project(&dir);
    let uri = path_uri(&dir.join("q.dax"));
    // characters outside the basic plane take two UTF-16 units, accents one, both several bytes
    let text = "EVALUATE ROW(\"é😀\", SUM(Sales[Amont]))";
    let mut msgs = init(&dir);
    msgs.push(open(&uri, text));
    let (out, _) = session(frames(&msgs), Options::default());
    let ds = published(&out, &uri);
    let d = ds.first().unwrap().first().unwrap();
    let covered = covered(text, &d["range"]);
    assert_eq!(covered, "Sales[Amont]");
}

#[test]
fn ranged_changes_count_utf16_units() {
    let dir = TempDir::new("lsp-utf16-change");
    project(&dir);
    let uri = path_uri(&dir.join("q.dax"));
    let text = "EVALUATE ROW(\"é😀\", SUM(Sales[Amont]))";
    // the "n" of "Amont" is UTF-16 unit 33: the emoji counts two units
    let at = text.find("nt]").unwrap();
    let unit: usize = text[..at].chars().map(char::len_utf16).sum();
    assert_eq!(unit, 33);
    let mut msgs = init(&dir);
    msgs.push(open(&uri, text));
    msgs.push(note(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [
            {"range": {"start": {"line": 0, "character": unit}, "end": {"line": 0, "character": unit}}, "text": "u"}
        ]}),
    ));
    let (out, _) = session(frames(&msgs), Options::default());
    let ds = published(&out, &uri);
    assert!(
        !ds.first().unwrap().is_empty(),
        "the misspelt column is reported first"
    );
    assert!(
        ds.last().unwrap().is_empty(),
        "the inserted letter fixes it: {ds:?}"
    );
}

#[test]
fn malformed_messages_are_answered_or_dropped() {
    let mut input = Vec::new();
    // no Content-Length
    input.extend_from_slice(b"Content-Type: x\r\n\r\n");
    // a length that is not a number, then its body
    input.extend_from_slice(b"Content-Length: lots\r\n\r\n");
    // a header line without a colon
    input.extend_from_slice(b"garbage\r\n\r\n");
    // an overlong header line
    input.extend_from_slice(&vec![b'x'; 20_000]);
    input.extend_from_slice(b"\r\n\r\n");
    // not JSON, then not an object
    for body in [&b"{nope"[..], b"[1,2]", b"42"] {
        input.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
        input.extend_from_slice(body);
    }
    // a request before initialize, a request without a method
    input.extend(frames(&[
        request(1, "textDocument/hover", json!({})),
        json!({"jsonrpc": "2.0", "id": 2}),
    ]));
    // the stream still works: initialize, a request with bad params, an unknown method
    input.extend(frames(&[
        request(3, "initialize", json!({})),
        request(4, "textDocument/hover", json!({"textDocument": 5})),
        request(5, "workspace/unknown", json!({})),
        note("textDocument/didOpen", json!({"textDocument": {"uri": "file:///%ZZ%00.dax", "text": 7}})),
        note("textDocument/didChange", json!({"textDocument": {"uri": "untitled:1"}, "contentChanges": [{"range": {"start": {"line": 99, "character": 99}, "end": {"line": 0, "character": 0}}, "text": "x"}]})),
        note("exit", Value::Null),
    ]));
    let (out, clean) = session(input, Options::default());
    assert!(!clean, "exit without shutdown is not clean");
    let errors: Vec<i64> = out.iter().filter_map(|m| m["error"]["code"].as_i64()).collect();
    // parse error, invalid request twice, not initialized, invalid request, invalid params,
    // method not found
    assert_eq!(
        errors,
        vec![-32700, -32600, -32600, -32002, -32600, -32602, -32601]
    );
    assert!(result(&out, 3)["result"]["capabilities"].is_object());
}

#[test]
fn a_body_longer_than_the_input_ends_the_session() {
    let input = b"Content-Length: 99999999999\r\n\r\n{}".to_vec();
    let (out, clean) = session(input, Options::default());
    assert!(out.is_empty() && !clean);
}
