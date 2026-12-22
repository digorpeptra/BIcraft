//! Texts in the order of the model's language (G250), wherever they are ordered: DAX, a
//! visual's rows and legend, visual calculations, the Data view, lists of values. The words and
//! their orders are those Power BI Desktop 2.161.851.0 showed (tests/desktop/text_languages.json;
//! docs/formats/vertipaq-system-tables.md, section 5, for fr-CA, es-ES and pl-PL), en-US's those
//! of its default order.

use serde_json::{Value, json};

use super::general::set_storage_engine;
use crate::Session;

/// Each language's words in its order; the French and Turkish ones have another in en-US.
const ORDERS: [(&str, [&str; 5]); 7] = [
    ("fr-CA", ["cote", "côte", "coté", "côté", "eleve"]),
    ("es-ES", ["cote", "coté", "côte", "côté", "eleve"]),
    ("pl-PL", ["eleve", "élevé", "élevè", "élève", "h"]),
    ("fr-FR", ["cote", "côte", "coté", "ecole", "École"]),
    ("tr-TR", ["cay", "Çay", "ILIK", "ışık", "ilik"]),
    ("de-DE", ["Ärger", "Mueller", "Muller", "Müller", "STRASSE"]),
    ("en-US", ["cote", "coté", "côte", "ecole", "École"]),
];

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// `W` (`Word`, and `N`, the word's place in `words` from 1), its rows shuffled.
fn session(culture: &str, words: &[&str]) -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = [3, 0, 4, 2, 1]
        .iter()
        .map(|i| format!("{{\"{}\", {}}}", words[*i], i + 1))
        .collect();
    let m = format!(
        "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    run(&mut s, "model.new", json!({"name": "L", "culture": culture}));
    run(&mut s, "table.import", json!({"name": "W", "m": m}));
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "P"}));
    s
}

fn visual(s: &mut Session, kind: &str, fields: Value) -> String {
    let made = run(
        s,
        "visual.add",
        json!({"page": "P", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    );
    made["visual"].as_str().unwrap().to_string()
}

fn rows(s: &mut Session, visual: &str) -> Vec<Vec<Value>> {
    let out = run(
        s,
        "visual.rows",
        json!({"page": "P", "visual": visual, "limit": 100}),
    );
    assert_eq!(out["data"]["status"], "ok", "{out}");
    serde_json::from_value(out["data"]["rows"].clone()).unwrap()
}

fn first(rows: &[Vec<Value>]) -> Vec<String> {
    rows.iter()
        .map(|r| r[0].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn dax_orders_texts_by_the_models_language() {
    for (culture, words) in ORDERS {
        let mut s = session(culture, &words);
        let (low, high) = (words[0], words[4]);
        let listed = words.join("|");
        for storage in [true, false] {
            set_storage_engine(storage);
            for (what, dax, want) in [
                ("MIN", "MIN(W[Word])", low),
                ("MAX", "MAX(W[Word])", high),
                ("MINX", "MINX(W, W[Word] & \"\")", low),
                ("MAXX", "MAXX(W, W[Word] & \"\")", high),
                (
                    "CONCATENATEX",
                    "CONCATENATEX(W, W[Word], \"|\", W[Word])",
                    &listed,
                ),
                (
                    "TOPN",
                    "CONCATENATEX(TOPN(1, VALUES(W[Word]), W[Word], ASC), W[Word])",
                    low,
                ),
                (
                    "TOPN of a table",
                    "CONCATENATEX(TOPN(1, ADDCOLUMNS(W, \"k\", W[Word] & \"\"), [k]), W[Word])",
                    high,
                ),
                (
                    "INDEX",
                    "CONCATENATEX(INDEX(1, ALL(W[Word]), ORDERBY(W[Word], DESC)), W[Word])",
                    high,
                ),
                (
                    "FIRSTNONBLANK",
                    "CONCATENATEX(FIRSTNONBLANK(W[Word], 1), W[Word])",
                    low,
                ),
                (
                    // each word is after the words before it: 0, 1, 2, 3, 4
                    "<",
                    "CONCATENATEX(W, VAR v = W[Word] RETURN COUNTROWS(FILTER(ALL(W), W[Word] < v)) + 0, \"\", W[N])",
                    "01234",
                ),
                (
                    "a filter",
                    "CONCATENATEX(W, VAR v = W[Word] RETURN CALCULATE(COUNTROWS(W), ALL(W), W[Word] >= v), \"\", W[N])",
                    "54321",
                ),
                (
                    "RANK",
                    "CONCATENATEX(W, RANK(DENSE, ALL(W[Word]), ORDERBY(W[Word])), \"\", W[N])",
                    "12345",
                ),
            ] {
                let q = format!("EVALUATE ROW(\"x\", {dax})");
                let out = run(&mut s, "dax.evaluate", json!({"query": q}));
                assert_eq!(
                    out["results"][0]["rows"][0]["[x]"], want,
                    "{culture} {what}, storage {storage}"
                );
            }
            for (order, want) in [
                ("W[Word]", words.to_vec()),
                ("W[Word] & \"\"", words.to_vec()),
                ("W[Word] DESC", words.iter().rev().copied().collect()),
            ] {
                let q = format!("EVALUATE VALUES(W[Word]) ORDER BY {order}");
                let out = run(&mut s, "dax.evaluate", json!({"query": q}));
                let got: Vec<&str> = out["results"][0]["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["W[Word]"].as_str().unwrap())
                    .collect();
                assert_eq!(got, want, "{culture} ORDER BY {order}, storage {storage}");
            }
        }
        set_storage_engine(true);
    }
}

#[test]
fn visuals_and_lists_order_texts_by_the_models_language() {
    for (culture, words) in ORDERS {
        let mut s = session(culture, &words);
        let word = json!({"role": "Values", "field": "W[Word]"});
        let sum = json!({"role": "Values", "field": "Sum(W[N])"});
        let table = visual(&mut s, "tableEx", json!([word, sum]));
        assert_eq!(first(&rows(&mut s, &table)), words, "{culture} a table");
        for (field, want) in [("Min(W[Word])", words[0]), ("Max(W[Word])", words[4])] {
            let card = visual(&mut s, "card", json!([{"role": "Values", "field": field}]));
            assert_eq!(first(&rows(&mut s, &card)), [want], "{culture} {field}");
        }
        // a visual calculation walks the words in their order (its matrix takes `ILIK` and `ilik`
        // for one value, which they are not in Turkish: G253)
        if culture == "tr-TR" {
            continue;
        }
        run(
            &mut s,
            "visual.calculation.add",
            json!({"page": "P", "visual": table, "name": "Row", "expression": "ROWNUMBER(ORDERBY([Word]))"}),
        );
        let got: Vec<f64> = rows(&mut s, &table)
            .iter()
            .map(|r| r[2].as_f64().unwrap())
            .collect();
        assert_eq!(got, [1.0, 2.0, 3.0, 4.0, 5.0], "{culture} ROWNUMBER");
        // the lists of values, where en-US keeps its lower-case code points (G253)
        if culture == "en-US" {
            continue;
        }
        let page = run(
            &mut s,
            "table.rows",
            json!({"table": "W", "columns": ["Word"], "sort": {"column": "Word"}, "limit": 10}),
        );
        let got: Vec<Vec<Value>> = serde_json::from_value(page["rows"].clone()).unwrap();
        assert_eq!(first(&got), words, "{culture} the Data view");
        let listed = super::distinct_values(&s, "W", "Word", 100).unwrap().unwrap();
        assert_eq!(listed, words.map(|w| json!(w)), "{culture} a column's values");
    }
}

/// `=` stays what it is in every language: the texts that have a place of their own in the
/// language's order are found though they are not neighbours in it.
#[test]
fn equality_does_not_follow_the_language() {
    let mut rows: Vec<String> = (0..100).map(|n| format!("{{\"w{n}\", {n}}}")).collect();
    // `I` and `i` are `=` everywhere; `ırk` comes between them in Turkish
    for (n, t) in [(200, "Ilık"), (201, "ırk"), (202, "ilık")] {
        rows.push(format!("{{\"{t}\", {n}}}"));
    }
    let m = format!(
        "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    for culture in ["en-US", "tr-TR", "az-Latn-AZ"] {
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "L", "culture": culture}));
        run(&mut s, "table.import", json!({"name": "W", "m": m}));
        for (op, storage, want) in [
            ("=", true, 2),
            ("=", false, 2),
            ("<>", true, 101),
            ("<>", false, 101),
        ] {
            set_storage_engine(storage);
            let q = format!(
                "EVALUATE ROW(\"x\", VAR v = MAXX(FILTER(W, W[N] = 202), W[Word]) \
                 RETURN COUNTROWS(FILTER(W, W[Word] {op} v)))"
            );
            let out = run(&mut s, "dax.evaluate", json!({"query": q}));
            let got = &out["results"][0]["rows"][0]["[x]"];
            assert_eq!(
                got.as_f64(),
                Some(f64::from(want)),
                "{culture} {op}, storage {storage}"
            );
        }
        set_storage_engine(true);
    }
}

/// A column of an opened PBIX, sorted before the model's language changed, is sorted again in the
/// new one: its data, and the order kept with it, stay in memory.
#[test]
fn a_column_already_sorted_follows_a_new_language() {
    let dir = crate::tempdir::TempDir::new("engine-new-language");
    let path = dir.path().join("words.pbix");
    let mut made = session("en-US", &["a", "b", "cote", "coté", "côte"]);
    run(
        &mut made,
        "file.save_as",
        json!({"path": path, "overwrite": true}),
    );
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    for (culture, last) in [("en-US", "côte"), ("fr-FR", "coté"), ("en-US", "côte")] {
        run(&mut s, "model.set", json!({"culture": culture}));
        let q = "EVALUATE ROW(\"x\", MAX(W[Word]))";
        let out = run(&mut s, "dax.evaluate", json!({"query": q}));
        assert_eq!(out["results"][0]["rows"][0]["[x]"], last, "{culture}");
    }
}
