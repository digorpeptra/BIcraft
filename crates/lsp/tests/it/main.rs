//! The language server end to end: framed messages in, framed messages out, over in-memory
//! streams, on a synthetic PBIP project written by the test.

use std::io::Cursor;
use std::path::Path;

use bicraft_lsp::{Frame, Options, Server, path_uri, read_message, serve};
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

/// A table whose M partition spans several lines; a non-ASCII text comes before its unknown name.
const DATA: &str = "table Data\n\n\tcolumn Amount\n\t\tdataType: int64\n\t\tsourceColumn: Amount\n\n\tpartition Data = m\n\t\tmode: import\n\t\tsource =\n\t\t\t\tlet\n\t\t\t\t    Source = #table({\"Amount\"}, {{1}}),\n\t\t\t\t    Étape = Table.AddColumn(Source, \"é😀\", each Undefinedd)\n\t\t\t\tin\n\t\t\t\t    Étape\n";

/// A shared expression in a ``` fence.
const EXPRESSIONS: &str = "expression Région = ```\n\t\tlet x = Text.Upper(\"é😀\") in xx\n\t\t```\n";

/// The UTF-16 position just after the first `needle` in `text`.
fn after(text: &str, needle: &str) -> (usize, usize) {
    let at = text.find(needle).unwrap() + needle.len();
    let line = text[..at].matches('\n').count();
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    (line, text[start..at].chars().map(char::len_utf16).sum())
}

#[test]
fn the_m_of_a_tmdl_file_is_checked_completed_and_explained() {
    let dir = TempDir::new("lsp-tmdl-m");
    project(&dir);
    let def = dir.join("Shop.SemanticModel/definition");
    let data = path_uri(&def.join("tables/Data.tmdl"));
    let exprs = path_uri(&def.join("expressions.tmdl"));
    let typing = DATA.replace("each Undefinedd", "each Table.Add");
    let (cl, cc) = after(&typing, "each Table.Add");
    let (hl, hc) = after(DATA, "Table.AddCol");
    let (sl, sc) = after(DATA, "Table.AddColumn(Sou");
    let mut msgs = init(&dir);
    msgs.extend([
        open(&data, DATA),
        open(&exprs, EXPRESSIONS),
        at(&data, 2, "textDocument/hover", hl, hc),
        at(&data, 3, "textDocument/signatureHelp", sl, sc),
        change(&data, 2, &typing),
        at(&data, 4, "textDocument/completion", cl, cc),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());

    // the unknown name of the partition's M, at its place in the file
    let on_data = published(&out, &data);
    let first = on_data.first().unwrap();
    let d = first
        .iter()
        .find(|d| d["code"] == "m-undefined-name")
        .unwrap_or_else(|| panic!("{first:?}"));
    assert_eq!(covered(DATA, &d["range"]), "Undefinedd", "{d}");
    // the fenced shared expression's
    let on_exprs = published(&out, &exprs);
    let d = on_exprs
        .first()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "m-undefined-name")
        .unwrap_or_else(|| panic!("{on_exprs:?}"));
    assert_eq!(covered(EXPRESSIONS, &d["range"]), "xx", "{d}");

    // the M library's function, its signature and the parameter typed
    let hover = &result(&out, 2)["result"];
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Table.AddColumn"),
        "{hover}"
    );
    assert_eq!(covered(DATA, &hover["range"]), "Table.AddColumn");
    let help = &result(&out, 3)["result"];
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .starts_with("Table.AddColumn"),
        "{help}"
    );
    assert_eq!(help["activeParameter"], 0, "{help}");

    // M suggestions replacing the name being typed
    let items = result(&out, 4)["result"]["items"].as_array().unwrap();
    let add = items
        .iter()
        .find(|i| i["label"] == "Table.AddColumn")
        .unwrap_or_else(|| panic!("{items:?}"));
    assert_eq!(covered(&typing, &add["textEdit"]["range"]), "Table.Add", "{add}");
}

/// A measure over several lines: a call opened on one line, a comment that spans two.
const MULTI: &str = "\tmeasure 'Marge é😀' =\n\t\t\tSUMX(\n\t\t\t\tSales,\n\t\t\t\t/* é😀\n\t\t\t\tSales[ */\n\t\t\t\tSales[Qty] * LEN(\"é😀\") + Sales[Q\n\t\t\t)\n";

#[test]
fn dax_in_a_tmdl_file_is_read_as_its_whole_expression() {
    let dir = TempDir::new("lsp-tmdl-dax");
    project(&dir);
    let sales = path_uri(&dir.join("Shop.SemanticModel/definition/tables/Sales.tmdl"));
    let text = format!("{}\n{MULTI}", SALES.replace("Amont", "Amount"));
    let (al, ac) = after(&text, "\t\t\t\tSales");
    let (cl, cc) = after(&text, "Sales[ ");
    let (ql, qc) = after(&text, "+ Sales[Q");
    let mut msgs = init(&dir);
    msgs.extend([
        open(&sales, &text),
        at(&sales, 2, "textDocument/signatureHelp", al, ac),
        at(&sales, 3, "textDocument/completion", cl, cc - 1),
        at(&sales, 4, "textDocument/completion", ql, qc),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());

    // the call opened on an earlier line
    let help = &result(&out, 2)["result"];
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .is_some_and(|l| l.starts_with("SUMX(")),
        "{help}"
    );
    assert_eq!(help["activeParameter"], 0, "{help}");
    // inside a comment opened on an earlier line: nothing to suggest
    let items = result(&out, 3)["result"]["items"].as_array().unwrap();
    assert!(items.is_empty(), "{items:?}");
    // the table's columns, replacing what is typed on a line with non-ASCII text
    let items = result(&out, 4)["result"]["items"].as_array().unwrap();
    let qty = items
        .iter()
        .find(|i| i["label"].as_str().unwrap().contains("[Qty]"))
        .unwrap_or_else(|| panic!("{items:?}"));
    assert_eq!(covered(&text, &qty["textEdit"]["range"]), "Sales[Q", "{qty}");
}

/// The names of document symbols, nested ones after their parent's.
fn symbol_names(symbols: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for s in symbols.as_array().unwrap() {
        out.push(s["name"].as_str().unwrap().to_string());
        if s.get("children").is_some() {
            out.extend(symbol_names(&s["children"]));
        }
    }
    out
}

#[test]
fn outlines_and_references_cover_the_project() {
    let dir = TempDir::new("lsp-outline-refs");
    project(&dir);
    let def = dir.join("Shop.SemanticModel/definition");
    let sales = path_uri(&def.join("tables/Sales.tmdl"));
    let exprs = path_uri(&def.join("expressions.tmdl"));
    let section = path_uri(&dir.join("queries.m"));
    let query = path_uri(&dir.join("q.dax"));
    let sales_text = format!(
        "{}\n\tmeasure 'Marge é😀' = [Total] * 2\n",
        SALES.replace("Amont", "Amount")
    );
    let section_text = "section S;\nshared #\"Ventes é😀\" = let a = 1 in a;";
    let query_text =
        "DEFINE\n\tMEASURE Sales[é😀] = [Total] + 1\n\tVAR v = 2\nEVALUATE ROW(\"é😀\", [Total], \"y\", v)";
    let (rl, rc) = after(query_text, "ROW(\"é😀\", [To");
    let (dl, dc) = after(&sales_text, "\tmeasure To");
    let mut msgs = init(&dir);
    msgs.extend([
        open(&sales, &sales_text),
        open(&exprs, EXPRESSIONS),
        open(&section, section_text),
        open(&query, query_text),
        request(2, "textDocument/documentSymbol", json!({"textDocument": {"uri": sales}})),
        request(3, "textDocument/documentSymbol", json!({"textDocument": {"uri": exprs}})),
        request(4, "textDocument/documentSymbol", json!({"textDocument": {"uri": section}})),
        request(5, "textDocument/documentSymbol", json!({"textDocument": {"uri": query}})),
        request(
            6,
            "textDocument/references",
            json!({"textDocument": {"uri": query}, "position": {"line": rl, "character": rc}, "context": {"includeDeclaration": true}}),
        ),
        request(
            7,
            "textDocument/references",
            json!({"textDocument": {"uri": sales}, "position": {"line": dl, "character": dc}, "context": {"includeDeclaration": false}}),
        ),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());

    // the table with its columns and measures, nested
    let symbols = &result(&out, 2)["result"];
    let table = &symbols[0];
    assert_eq!(table["name"], "Sales", "{symbols}");
    assert_eq!(table["kind"], 5);
    let names = symbol_names(&table["children"]);
    for n in ["Total", "Amount", "Qty", "Marge é😀"] {
        assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
    }
    let marge = table["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Marge é😀")
        .unwrap();
    assert!(
        covered(&sales_text, &marge["selectionRange"]).ends_with("[Total] * 2"),
        "{marge}"
    );
    // the table's range holds all its lines
    assert!(
        covered(&sales_text, &table["range"]).ends_with("[Total] * 2"),
        "{table}"
    );
    assert_eq!(symbol_names(&result(&out, 3)["result"]), vec!["Région"]);
    // a section document's query and its step
    let m = &result(&out, 4)["result"];
    assert_eq!(symbol_names(m), vec!["Ventes é😀", "a"], "{m}");
    assert_eq!(covered(section_text, &m[1]["range"]), "a");
    // the query's DEFINE items
    let q = &result(&out, 5)["result"];
    let names = symbol_names(q);
    assert!(
        names.len() == 2 && names[0].contains("é😀") && names[1] == "v",
        "{q}"
    );

    // [Total]: in the query twice, in the other measure, and its declaration
    let found = result(&out, 6)["result"].as_array().unwrap().clone();
    let text_of = |l: &Value| -> String {
        let text = if l["uri"] == json!(query) {
            query_text.to_string()
        } else if l["uri"] == json!(sales) {
            sales_text.clone()
        } else {
            panic!("{l}")
        };
        covered(&text, &l["range"])
    };
    let in_query: Vec<String> = found
        .iter()
        .filter(|l| l["uri"] == json!(query))
        .map(text_of)
        .collect();
    assert_eq!(in_query, vec!["[Total]", "[Total]"], "{found:?}");
    let in_sales: Vec<String> = found
        .iter()
        .filter(|l| l["uri"] == json!(sales))
        .map(text_of)
        .collect();
    assert_eq!(in_sales.len(), 2, "{found:?}");
    assert!(
        in_sales.iter().any(|t| t.starts_with("measure Total")),
        "{in_sales:?}"
    );
    assert!(in_sales.iter().any(|t| t == "[Total]"), "{in_sales:?}");
    // from its declaration, without it
    let found = result(&out, 7)["result"].as_array().unwrap();
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.iter().all(|l| text_of(l) == "[Total]"), "{found:?}");
}

/// The byte of a protocol position (UTF-16 units) in `text`.
fn byte_at(text: &str, pos: &Value) -> usize {
    let (line, ch) = (
        pos["line"].as_u64().unwrap() as usize,
        pos["character"].as_u64().unwrap() as usize,
    );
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
}

/// `text` with a workspace edit's edits for `uri` applied.
fn applied(text: &str, edit: &Value, uri: &str) -> String {
    let mut edits: Vec<(usize, usize, String)> = edit["changes"][uri]
        .as_array()
        .unwrap_or_else(|| panic!("no edits for {uri}: {edit}"))
        .iter()
        .map(|e| {
            (
                byte_at(text, &e["range"]["start"]),
                byte_at(text, &e["range"]["end"]),
                e["newText"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = text.to_string();
    for (a, b, t) in edits {
        out.replace_range(a..b, &t);
    }
    out
}

#[test]
fn a_rename_edits_every_file_or_is_refused() {
    let dir = TempDir::new("lsp-rename");
    project(&dir);
    let def = dir.join("Shop.SemanticModel/definition");
    let sales = path_uri(&def.join("tables/Sales.tmdl"));
    let model = path_uri(&def.join("model.tmdl"));
    let query = path_uri(&dir.join("q.dax"));
    // Qty sorted by Amount: a reference to the column outside DAX
    let sales_text = format!(
        "{}\n\tmeasure 'Marge é😀' = [Total] * 2\n",
        SALES.replace("Amont", "Amount").replace(
            "sourceColumn: Qty\n",
            "sourceColumn: Qty\n\t\tsortByColumn: Amount\n"
        )
    );
    let model_text = std::fs::read_to_string(def.join("model.tmdl")).unwrap();
    let query_text = "EVALUATE ROW(\"é😀\", [Total], \"y\", SUM(Sales[Amount]), \"z\", [Total])";
    let (ml, mc) = after(query_text, "ROW(\"é😀\", [To");
    let (tl, tc) = after(query_text, "SUM(Sa");
    let (cl, cc) = after(query_text, "SUM(Sales[Am");
    let rename = |id: u64, line: usize, character: usize, name: &str| {
        request(
            id,
            "textDocument/rename",
            json!({"textDocument": {"uri": query}, "position": {"line": line, "character": character}, "newName": name}),
        )
    };
    let mut msgs = init(&dir);
    msgs.extend([
        open(&sales, &sales_text),
        open(&query, query_text),
        rename(2, ml, mc, "Total é😀"),
        rename(3, tl, tc, "Ventes é"),
        rename(4, cl, cc, "Qty"),
        rename(5, cl, cc, "Montant é"),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());

    // the measure: its declaration and every [Total], in the TMDL file and the query
    let edit = &result(&out, 2)["result"];
    let s = applied(&sales_text, edit, &sales);
    assert!(s.contains("\tmeasure 'Total é😀' = SUM(Sales[Amount])\n"), "{s}");
    assert!(s.contains("\tmeasure 'Marge é😀' = [Total é😀] * 2\n"), "{s}");
    let q = applied(query_text, edit, &query);
    assert_eq!(q.matches("[Total é😀]").count(), 2, "{q}");
    assert!(!q.contains("[Total]"), "{q}");

    // the table: its declaration, the model's `ref table`, every reference in DAX
    let edit = &result(&out, 3)["result"];
    let s = applied(&sales_text, edit, &sales);
    assert!(s.starts_with("table 'Ventes é'\n"), "{s}");
    assert!(s.contains("SUM('Ventes é'[Amount])"), "{s}");
    let m = applied(&model_text, edit, &model);
    assert!(m.contains("ref table 'Ventes é'"), "{m}");
    let q = applied(query_text, edit, &query);
    assert!(q.contains("SUM('Ventes é'[Amount])"), "{q}");

    // a name the engine refuses: its message
    let refused = result(&out, 4);
    assert_eq!(refused["error"]["code"], -32803, "{refused}");
    assert!(
        refused["error"]["message"].as_str().unwrap().contains("Qty"),
        "{refused}"
    );

    // the column: its declaration, the sort-by column naming it, its references in DAX
    let edit = &result(&out, 5)["result"];
    let s = applied(&sales_text, edit, &sales);
    assert!(s.contains("\tcolumn 'Montant é'\n"), "{s}");
    assert!(s.contains("\t\tsortByColumn: 'Montant é'\n"), "{s}");
    assert!(s.contains("SUM(Sales[Montant é])"), "{s}");
    // its data still comes from the source's column
    assert!(s.contains("sourceColumn: Amount\n"), "{s}");
    let q = applied(query_text, edit, &query);
    assert!(q.contains("SUM(Sales[Montant é])"), "{q}");
}

/// A date table whose two columns sort each other.
const CAL: &str = "table Calendrier\n\n\tcolumn 'Mois é😀'\n\t\tdataType: string\n\t\tsourceColumn: Mois\n\t\tsortByColumn: Num\n\n\tcolumn Num\n\t\tdataType: int64\n\t\tsourceColumn: Num\n\t\tsortByColumn: 'Mois é😀'\n";

/// Two active relationships between Sales and Calendrier.
const RELS: &str = "relationship 'r1 é😀'\n\tfromColumn: Sales.Qty\n\ttoColumn: Calendrier.Num\n\nrelationship r2\n\tfromColumn: Sales.Amount\n\ttoColumn: Calendrier.Num\n";

#[test]
fn code_actions_are_the_fixes_of_the_models_findings() {
    let dir = TempDir::new("lsp-actions");
    project(&dir);
    let def = dir.join("Shop.SemanticModel/definition");
    std::fs::write(def.join("tables").join("Calendrier.tmdl"), CAL).unwrap();
    std::fs::write(def.join("relationships.tmdl"), RELS).unwrap();
    let cal = path_uri(&def.join("tables/Calendrier.tmdl"));
    let rels = path_uri(&def.join("relationships.tmdl"));
    let actions = |id: u64, uri: &str, line: usize| {
        request(
            id,
            "textDocument/codeAction",
            json!({"textDocument": {"uri": uri}, "range": {"start": {"line": line, "character": 0}, "end": {"line": line, "character": 3}}, "context": {"diagnostics": []}}),
        )
    };
    let (mois, _) = after(CAL, "\tcolumn 'Mois");
    let (r2, _) = after(RELS, "relationship r2");
    let mut msgs = init(&dir);
    msgs.extend([
        open(&cal, CAL),
        open(&rels, RELS),
        actions(2, &cal, mois),
        actions(3, &rels, r2),
        actions(4, &cal, 0),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());

    // the cycle's fix: its first column sorted by nothing
    let found = result(&out, 2)["result"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["kind"], "quickfix");
    let fixed = applied(CAL, &found[0]["edit"], &cal);
    assert!(fixed.contains("sourceColumn: Mois\n\n\tcolumn Num"), "{fixed}");
    assert!(fixed.contains("sortByColumn: 'Mois é😀'"), "{fixed}");
    // the second active relationship made inactive
    let found = result(&out, 3)["result"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let fixed = applied(RELS, &found[0]["edit"], &rels);
    assert!(
        fixed.ends_with(
            "relationship r2\n\tisActive: false\n\tfromColumn: Sales.Amount\n\ttoColumn: Calendrier.Num\n"
        ),
        "{fixed}"
    );
    // nothing on the table's own line
    assert!(result(&out, 4)["result"].as_array().unwrap().is_empty());
}

#[test]
fn files_changed_outside_the_editor_are_read_again() {
    let dir = TempDir::new("lsp-watched");
    project(&dir);
    let sales_path = dir.join("Shop.SemanticModel/definition/tables/Sales.tmdl");
    let sales = path_uri(&sales_path);
    let query = path_uri(&dir.join("q.dax"));
    let query_text = "EVALUATE ROW(\"é😀\", [Margin])";
    let mut server = Server::new(Options::default());
    let mut out = Vec::new();
    let mut send = |server: &mut Server, m: Value| out.extend(server.handle(m.to_string().as_bytes()));
    send(
        &mut server,
        request(
            1,
            "initialize",
            json!({"rootUri": path_uri(&dir), "capabilities": {"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": true}}}}),
        ),
    );
    send(&mut server, note("initialized", json!({})));
    send(&mut server, open(&query, query_text));
    // as after a checkout: the measure is saved by another program, the client reports the file
    std::fs::write(
        &sales_path,
        format!(
            "{}\n\tmeasure Margin = [Total] * 2\n",
            SALES.replace("Amont", "Amount")
        ),
    )
    .unwrap();
    send(
        &mut server,
        note(
            "workspace/didChangeWatchedFiles",
            json!({"changes": [{"uri": sales, "type": 2}]}),
        ),
    );

    // the server asks to be told of changes to the model's files
    let ask = out
        .iter()
        .find(|m| m["method"] == "client/registerCapability")
        .unwrap_or_else(|| panic!("{out:?}"));
    let watchers = ask["params"]["registrations"][0]["registerOptions"]["watchers"].to_string();
    assert!(watchers.contains("*.tmdl"), "{ask}");
    // unknown at first, at its place; known once the saved file is read again
    let ds = published(&out, &query);
    let d = ds
        .first()
        .unwrap()
        .iter()
        .find(|d| d["message"].as_str().unwrap().contains("Margin"))
        .unwrap_or_else(|| panic!("{ds:?}"));
    assert_eq!(covered(query_text, &d["range"]), "[Margin]");
    assert!(
        !ds.last()
            .unwrap()
            .iter()
            .any(|d| d["message"].as_str().unwrap().contains("Margin")),
        "{ds:?}"
    );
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

/// A table laid out by hand: space indentation, runs of blank lines, loose spacing, trailing
/// spaces, a description, a fenced measure, an unreadable one, DAX and M to lay out.
const UNTIDY: &str = "table   Été\n    lineageTag:abc   \n\n\n\n    /// Somme des é😀\n    measure   'Total é'   =   SUM ( Été[Montant] )+  LEN ( \"é😀\" )\n        formatString:    0.00\n        annotation Note = garde é\n    measure Clôture = ```\n            CALCULATE ( [Total é] ,ALL ( Été ) )  \n            ```\n        isHidden\n    measure Brouillon = SUM (\n    column Montant\n        dataType:int64\n        unknownThing:   é😀\n        sourceColumn: Montant\n    partition Été = m\n        mode: import\n        source =\n                let Source=#table({\"é😀\"},{{1}}) in   Source\n";

#[test]
fn a_tmdl_file_is_formatted_without_changing_what_it_says() {
    let dir = TempDir::new("lsp-format-tmdl");
    project(&dir);
    let def = dir.join("Shop.SemanticModel/definition");
    let ete = path_uri(&def.join("tables/Été.tmdl"));
    let broken = path_uri(&def.join("tables/Broken.tmdl"));
    let format = |id: u64, uri: &str| {
        request(
            id,
            "textDocument/formatting",
            json!({"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": true}}),
        )
    };
    let untidy = UNTIDY.replace('\n', "\r\n");
    let mut server = Server::new(Options::default());
    let send = |server: &mut Server, m: Value| server.handle(m.to_string().as_bytes());
    for m in init(&dir) {
        send(&mut server, m);
    }
    send(&mut server, open(&ete, &untidy));
    let out = send(&mut server, format(2, &ete));
    let edits = result(&out, 2)["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{out:?}"))
        .clone();
    assert_eq!(edits.len(), 1, "{out:?}");
    let new = applied(&untidy, &json!({"changes": {ete.as_str(): edits}}), &ete);

    // indentation, blank lines, spacing and trailing spaces; CRLF kept
    assert!(!new.replace("\r\n", "").contains('\n'), "{new:?}");
    let lf = new.replace("\r\n", "\n");
    assert!(
        lf.starts_with("table Été\n\tlineageTag: abc\n\n\t/// Somme des é😀\n\tmeasure 'Total é' = SUM(Été[Montant]) + LEN(\"é😀\")\n\t\tformatString: 0.00\n\n\t\tannotation Note = garde é\n\n\tmeasure Clôture = ```\n\t\t\tCALCULATE([Total é], ALL(Été))\n\t\t\t```\n\t\tisHidden\n"),
        "{lf}"
    );
    // a measure DAX cannot read stays as written, the unknown property too
    assert!(
        lf.contains("\tmeasure Brouillon = SUM (\n\n\tcolumn Montant\n"),
        "{lf}"
    );
    assert!(lf.contains("\t\tunknownThing: é😀\n"), "{lf}");
    // the partition's M laid out below `source =`
    assert!(
        lf.contains("\t\tsource =\n\t\t\t\tlet\n\t\t\t\t    Source = #table({\"é😀\"}, {{1}})\n\t\t\t\tin\n\t\t\t\t    Source\n"),
        "{lf}"
    );
    // the same model
    let read =
        |t: &str| bicraft_tmdl::read_documents(&[("tables/Été.tmdl".to_string(), t.to_string())]).unwrap();
    let (before, after) = (read(&untidy), read(&new));
    let names = |m: &bicraft_model::SemanticModel| {
        m.tables
            .iter()
            .flat_map(|t| {
                t.measures
                    .iter()
                    .map(|x| (x.name.clone(), x.description.clone(), x.format_string.clone()))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&before), names(&after));

    // formatting it again changes nothing
    send(&mut server, change(&ete, 2, &new));
    let out = send(&mut server, format(3, &ete));
    assert_eq!(result(&out, 3)["result"], json!([]), "{out:?}");

    // a file that does not parse gets no edit, and the log says why
    send(&mut server, open(&broken, "table Été é\n"));
    server.take_log();
    let out = send(&mut server, format(4, &broken));
    assert_eq!(result(&out, 4)["result"], json!([]), "{out:?}");
    let log = server.take_log().join("\n");
    assert!(log.contains("Broken.tmdl") && log.contains("quoted"), "{log}");
}

/// A `model.bim` of a table `Ventes é` with a column and a measure; `extra` is one more measure.
fn bim_text(extra: &str) -> String {
    format!(
        "{{\n  \"name\": \"Shop\",\n  \"compatibilityLevel\": 1567,\n  \"model\": {{\n    \"tables\": [\n      {{\n        \"name\": \"Ventes é\",\n        \"columns\": [\n          {{\"name\": \"Montant é😀\", \"dataType\": \"int64\", \"sourceColumn\": \"m\"}}\n        ],\n        \"measures\": [\n          {{\n            \"name\": \"Total é\",\n            \"expression\": \"SUM('Ventes é'[Montant é😀])\"\n          }}{extra}\n        ]\n      }}\n    ]\n  }}\n}}\n"
    )
}

#[test]
fn a_model_bim_follows_the_unsaved_buffer() {
    let dir = TempDir::new("lsp-bim");
    let folder = dir.join("Shop.SemanticModel");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(dir.join("Shop.pbip"), "{}").unwrap();
    std::fs::write(folder.join("model.bim"), bim_text("")).unwrap();
    let bim = path_uri(&folder.join("model.bim"));
    let query = path_uri(&dir.join("q.dax"));
    let typing = path_uri(&dir.join("t.dax"));
    let query_text = "EVALUATE ROW(\"é😀\", [Marge é])";
    let typing_text = "EVALUATE ROW(\"é😀\", SUM('Ventes é'[";
    let edited = bim_text(",\n          {\"name\": \"Marge é\", \"expression\": \"[Total é] * 2\"}");
    // the text is broken on its second line
    let broken = edited.replace("\"name\": \"Shop\",", "\"name\": \"Shop é😀\" oops,");
    let (ql, qc) = after(query_text, "[Mar");
    let (tl, tc) = after(typing_text, "'Ventes é'[");
    let mut msgs = init(&dir);
    msgs.extend([
        open(&query, query_text),
        open(&bim, &bim_text("")),
        change(&bim, 2, &edited),
        open(&typing, typing_text),
        at(&typing, 2, "textDocument/completion", tl, tc),
        at(&query, 3, "textDocument/definition", ql, qc),
        change(&bim, 3, &broken),
        at(&query, 4, "textDocument/hover", ql, qc),
        note("textDocument/didClose", json!({"textDocument": {"uri": bim}})),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());
    let unknown = |ds: &Vec<Value>| {
        ds.iter()
            .any(|d| d["message"].as_str().unwrap().contains("Marge é"))
    };

    // [Marge é] is unknown on disk, known with the unsaved buffer, still known while the buffer
    // is broken (the last model read), unknown again once it is closed
    let on_query: Vec<bool> = published(&out, &query).iter().map(|ds| unknown(ds)).collect();
    assert_eq!(on_query.first(), Some(&true), "{on_query:?}");
    assert_eq!(on_query.last(), Some(&true), "{on_query:?}");
    assert!(on_query[1..on_query.len() - 1].contains(&false), "{on_query:?}");
    assert!(!on_query[on_query.len() - 2], "{on_query:?}");

    // the buffer's break, at its place
    let on_bim = published(&out, &bim);
    assert!(on_bim.first().unwrap().is_empty(), "{on_bim:?}");
    let d = on_bim
        .iter()
        .rev()
        .find(|ds| !ds.is_empty())
        .unwrap_or_else(|| panic!("{on_bim:?}"))[0]
        .clone();
    assert_eq!(d["range"]["start"]["line"], 1, "{d}");
    assert!(covered(&broken, &d["range"]).starts_with("oops"), "{d}");

    // completion and hover read the model
    let items = result(&out, 2)["result"]["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|i| i["label"].as_str().unwrap().contains("Montant é😀")),
        "{items:?}"
    );
    let hover = &result(&out, 4)["result"]["contents"]["value"];
    assert!(
        hover.as_str().is_some_and(|h| h.contains("[Total é] * 2")),
        "{hover}"
    );

    // go to definition: the measure's line in model.bim
    let def = &result(&out, 3)["result"];
    assert_eq!(def["uri"], json!(bim), "{def}");
    assert!(
        covered(&edited, &def["range"]).starts_with("{\"name\": \"Marge é\""),
        "{def}"
    );
}

#[test]
fn a_rename_rewrites_the_bodies_of_a_querys_functions() {
    let dir = TempDir::new("lsp-rename-udf");
    project(&dir);
    let query = path_uri(&dir.join("q.dax"));
    let query_text = "DEFINE\n\tFUNCTION Fonction.é = /* é😀 = ( */ (x : SCALAR, y = [Total]) =>\n\t\tx + y + [Total] + SUM(Sales[Amount])\nEVALUATE ROW(\"é😀\", Fonction.é(1))";
    let (l, c) = after(query_text, "x + y + [To");
    let (cl, cc) = after(query_text, "SUM(Sales[Am");
    let rename = |id: u64, line: usize, character: usize, name: &str| {
        request(
            id,
            "textDocument/rename",
            json!({"textDocument": {"uri": query}, "position": {"line": line, "character": character}, "newName": name}),
        )
    };
    let mut msgs = init(&dir);
    msgs.extend([
        open(&query, query_text),
        rename(2, l, c, "Total é"),
        rename(3, cl, cc, "Montant é"),
        request(
            4,
            "textDocument/references",
            json!({"textDocument": {"uri": query}, "position": {"line": l, "character": c}, "context": {"includeDeclaration": false}}),
        ),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());

    let q = applied(query_text, &result(&out, 2)["result"], &query);
    assert!(
        q.contains("y = [Total é]) =>\n\t\tx + y + [Total é] + SUM"),
        "{q}"
    );
    let q = applied(query_text, &result(&out, 3)["result"], &query);
    assert!(q.contains("SUM(Sales[Montant é])"), "{q}");
    let found = result(&out, 4)["result"].as_array().unwrap();
    let in_query: Vec<_> = found
        .iter()
        .filter(|f| f["uri"] == json!(query))
        .map(|f| covered(query_text, &f["range"]))
        .collect();
    assert_eq!(in_query, vec!["[Total]", "[Total]"], "{found:?}");
}

/// The model's functions: one calls another, the first has a doc comment and periods in its name.
const FUNCTIONS: &str = "/// Adds the tax\n/// @param {NUMERIC} amount - é😀 before tax\n/// @param {NUMERIC} [rate] - its rate\nfunction 'Tax.Add' = (amount : NUMERIC, rate : NUMERIC = 0.1) => amount * (1 + rate)\n\nfunction Twice =\n\t\t(x) =>\n\t\t\t/* Tax.Add(1) */ Tax.Add(x) * 2\n";

/// A project with [`FUNCTIONS`] and a measure that calls one.
fn project_with_functions(dir: &Path) -> (String, String) {
    project(dir);
    let def = dir.join("Shop.SemanticModel/definition");
    std::fs::write(
        def.join("database.tmdl"),
        "database Shop\n\tcompatibilityLevel: 1702\n",
    )
    .unwrap();
    std::fs::write(def.join("functions.tmdl"), FUNCTIONS).unwrap();
    let sales = format!(
        "{}\n\tmeasure Net = \"é😀 Tax.Add(1)\" & tax.add([Total])\n",
        SALES.replace("Amont", "Amount")
    );
    std::fs::write(def.join("tables/Sales.tmdl"), &sales).unwrap();
    (sales, path_uri(&def.join("functions.tmdl")))
}

/// G97: completion, hover, signature help, go to definition and references know the model's
/// functions, and a query's own `DEFINE FUNCTION`, which hides the model's.
#[test]
fn the_models_functions_are_completed_explained_and_found() {
    let dir = TempDir::new("lsp-udf");
    let (sales_text, functions) = project_with_functions(&dir);
    let sales = path_uri(&dir.join("Shop.SemanticModel/definition/tables/Sales.tmdl"));
    let query = path_uri(&dir.join("q.dax"));
    let own = path_uri(&dir.join("own.dax"));
    let query_text = "EVALUATE ROW(\"é😀\", Tax.Add([Total], 0.2), \"y\", Twi";
    let own_text =
        "DEFINE\n\t/// Mine\n\tFUNCTION Tax.Add = (mine) => mine\nEVALUATE { Tax.Add(1), Twice(2) }";
    let (l, c) = after(query_text, "\"é😀\", Tax.A");
    let (al, ac) = after(query_text, "Tax.Add([Total], 0");
    let (el, ec) = after(query_text, "\"y\", Twi");
    let (ol, oc) = after(own_text, "{ Tax.A");
    let (dl, dc) = after(FUNCTIONS, "function 'Tax");
    let (sl, sc) = after(&sales_text, "& tax.a");
    let refs = |id: u64, uri: &str, line: usize, character: usize, declaration: bool| {
        request(
            id,
            "textDocument/references",
            json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}, "context": {"includeDeclaration": declaration}}),
        )
    };
    let mut msgs = init(&dir);
    msgs.extend([
        open(&query, query_text),
        open(&own, own_text),
        open(&sales, &sales_text),
        open(&functions, FUNCTIONS),
        at(&query, 2, "textDocument/hover", l, c),
        at(&query, 3, "textDocument/signatureHelp", al, ac),
        at(&query, 4, "textDocument/completion", el, ec),
        at(&query, 5, "textDocument/definition", l, c),
        at(&own, 6, "textDocument/hover", ol, oc),
        at(&own, 7, "textDocument/definition", ol, oc),
        refs(8, &query, l, c, true),
        refs(9, &functions, dl, dc, false),
        refs(10, &own, ol, oc, true),
        at(&sales, 11, "textDocument/hover", sl, sc),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());
    let hover = |id: u64| -> String {
        let h = &result(&out, id)["result"]["contents"]["value"];
        h.as_str().unwrap_or_else(|| panic!("no hover {id}")).to_string()
    };
    let h = hover(2);
    assert!(
        h.contains("Tax.Add(amount : NUMERIC[, rate") && h.contains("Adds the tax"),
        "{h}"
    );
    assert_eq!(hover(11), h, "the same in a TMDL file, whatever the letter case");
    let help = &result(&out, 3)["result"];
    assert!(
        help["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .starts_with("Tax.Add("),
        "{help}"
    );
    assert_eq!(help["activeParameter"], 1, "{help}");
    let items = result(&out, 4)["result"]["items"].as_array().unwrap();
    let twice = items
        .iter()
        .find(|i| i["label"] == "Twice")
        .unwrap_or_else(|| panic!("{items:?}"));
    assert_eq!(covered(query_text, &twice["textEdit"]["range"]), "Twi");
    assert_eq!(twice["detail"], "Twice(x)");
    let def = &result(&out, 5)["result"];
    assert_eq!(def["uri"], json!(functions), "{def}");
    assert!(
        covered(FUNCTIONS, &def["range"]).starts_with("function 'Tax.Add'"),
        "{def}"
    );

    // the query's own function: its doc comment, its declaration, its call alone
    assert!(
        hover(6).contains("Tax.Add(mine)") && hover(6).contains("Mine"),
        "{}",
        hover(6)
    );
    let def = &result(&out, 7)["result"];
    assert_eq!(
        (&def["uri"], &def["range"]["start"]["line"]),
        (&json!(own), &json!(2)),
        "{def}"
    );
    let found = result(&out, 10)["result"].as_array().unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .all(|f| f["uri"] == json!(own) && covered(own_text, &f["range"]) == "Tax.Add")
    );

    // the model's: the query, the measure, the other function and the declaration
    let texts = |id: u64| -> Vec<String> {
        let found = result(&out, id)["result"]
            .as_array()
            .unwrap_or_else(|| panic!("no references {id}"));
        let text = |u: &Value| match u {
            u if *u == json!(query) => query_text,
            u if *u == json!(sales) => sales_text.as_str(),
            u if *u == json!(functions) => FUNCTIONS,
            u => panic!("{u}"),
        };
        found
            .iter()
            .map(|f| covered(text(&f["uri"]), &f["range"]))
            .collect()
    };
    let mut all = texts(8);
    all.sort();
    assert_eq!(all.len(), 4, "{all:?}");
    assert!(
        all[0..2] == ["Tax.Add", "Tax.Add"] && all[2].starts_with("function 'Tax.Add'"),
        "{all:?}"
    );
    assert_eq!(all[3], "tax.add");
    assert_eq!(texts(9).len(), 3, "from its declaration, without it");
}

/// G97: a function's rename follows in every file, or is refused with the engine's message; a
/// query's own function is renamed in the query alone.
#[test]
fn a_function_is_renamed_where_it_is_called() {
    let dir = TempDir::new("lsp-udf-rename");
    let (sales_text, functions) = project_with_functions(&dir);
    let sales = path_uri(&dir.join("Shop.SemanticModel/definition/tables/Sales.tmdl"));
    let query = path_uri(&dir.join("q.dax"));
    let own = path_uri(&dir.join("own.dax"));
    let query_text = "EVALUATE ROW(\"é😀\", Tax.Add([Total], 0.2))";
    let own_text = "DEFINE\n\tFUNCTION Tax.Add = (mine) => mine\nEVALUATE { Tax.Add(1), Twice(2) }";
    let (l, c) = after(query_text, "\"é😀\", Tax.A");
    // just after the name, where an editor leaves the cursor
    let (ol, oc) = after(own_text, "FUNCTION Tax.Add");
    let rename = |id: u64, uri: &str, line: usize, character: usize, name: &str| {
        request(
            id,
            "textDocument/rename",
            json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}, "newName": name}),
        )
    };
    let mut msgs = init(&dir);
    msgs.extend([
        open(&query, query_text),
        open(&own, own_text),
        rename(2, &query, l, c, "Tva.é"),
        rename(3, &query, l, c, "Twice"),
        rename(4, &query, l, c, "SUM"),
        rename(5, &own, ol, oc, "Mine"),
        rename(6, &own, ol, oc, "SUM"),
        rename(7, &own, ol, oc, "Twice"),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());
    let edit = &result(&out, 2)["result"];
    let f = applied(FUNCTIONS, edit, &functions);
    assert!(f.contains("\nfunction 'Tva.é' = (amount"), "{f}");
    assert!(f.contains("/* Tax.Add(1) */ Tva.é(x) * 2"), "{f}");
    let s = applied(&sales_text, edit, &sales);
    assert!(s.contains("\"é😀 Tax.Add(1)\" & Tva.é([Total])"), "{s}");
    assert_eq!(
        applied(query_text, edit, &query),
        query_text.replace("Tax.Add", "Tva.é")
    );
    assert!(
        edit["changes"].get(&own).is_none(),
        "the query's own function is another: {edit}"
    );
    for (id, word) in [(3, "Twice"), (4, "SUM"), (6, "SUM"), (7, "Twice")] {
        let refused = result(&out, id);
        let message = refused["error"]["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{id}: {refused}"));
        assert!(message.contains(word), "{id}: {message}");
    }
    let edit = &result(&out, 5)["result"];
    assert_eq!(applied(own_text, edit, &own), own_text.replace("Tax.Add", "Mine"));
    assert_eq!(edit["changes"].as_object().unwrap().len(), 1, "{edit}");
}

/// G97: a function's parameter is found and renamed in its function alone, its comment included,
/// in a TMDL file and in a query; a name the function already has is refused.
#[test]
fn a_functions_parameter_is_found_and_renamed() {
    let dir = TempDir::new("lsp-udf-parameter");
    let (_, functions) = project_with_functions(&dir);
    let own = path_uri(&dir.join("own.dax"));
    let own_text = "DEFINE\n\t/// Mine\n\t/// @param {NUMERIC} mine - é😀 as given\n\tFUNCTION Own = (mine, other) => \"é😀 mine\" & mine + other\nEVALUATE { Own(1, 2) }";
    let (ul, uc) = after(FUNCTIONS, "=> amount * (1 + ra");
    let (dl, dc) = after(FUNCTIONS, "(amount : NUMERIC, rate");
    let (ol, oc) = after(own_text, "mine\" & mi");
    let ask = |id: u64, method: &str, uri: &str, line: usize, character: usize, more: Value| {
        let mut params =
            json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        for (k, v) in more.as_object().unwrap() {
            params[k] = v.clone();
        }
        request(id, &format!("textDocument/{method}"), params)
    };
    let with = json!({"context": {"includeDeclaration": true}});
    let to = |name: &str| json!({"newName": name});
    let mut msgs = init(&dir);
    msgs.extend([
        open(&functions, FUNCTIONS),
        open(&own, own_text),
        ask(2, "references", &functions, ul, uc, with.clone()),
        ask(3, "references", &own, ol, oc, with),
        ask(4, "rename", &functions, dl, dc, to("share")),
        ask(5, "rename", &own, ol, oc, to("given")),
        ask(6, "rename", &functions, dl, dc, to("amount")),
        ask(7, "rename", &own, ol, oc, to("other")),
        ask(8, "definition", &own, ol, oc, json!({})),
    ]);
    let (out, _) = session(frames(&msgs), Options::default());
    for (id, uri, text, name) in [(2, &functions, FUNCTIONS, "rate"), (3, &own, own_text, "mine")] {
        let found = result(&out, id)["result"].as_array().unwrap();
        assert_eq!(found.len(), 2, "{id}: {found:?}");
        assert!(
            found
                .iter()
                .all(|f| f["uri"] == json!(uri) && covered(text, &f["range"]) == name),
            "{id}: {found:?}"
        );
    }
    let edit = &result(&out, 4)["result"];
    let f = applied(FUNCTIONS, edit, &functions);
    assert!(f.contains("[share] - its rate"), "the comment follows: {f}");
    assert!(
        f.contains("share : NUMERIC = 0.1) => amount * (1 + share)"),
        "{f}"
    );
    let edit = &result(&out, 5)["result"];
    assert_eq!(
        applied(own_text, edit, &own),
        own_text
            .replace("} mine", "} given")
            .replace("(mine", "(given")
            .replace("& mine", "& given")
    );
    for (id, word) in [(6, "amount"), (7, "other")] {
        let refused = result(&out, id);
        let message = refused["error"]["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{id}: {refused}"));
        assert!(message.contains(word), "{id}: {message}");
    }
    let def = &result(&out, 8)["result"];
    assert_eq!(def["uri"], json!(own), "{def}");
    assert_eq!(covered(own_text, &def["range"]), "mine", "{def}");
    assert_eq!(
        def["range"],
        result(&out, 3)["result"][0]["range"],
        "its declaration"
    );
}
