//! Texts in the order of the model's language (G250), wherever they are ordered: DAX, a
//! visual's rows and legend, visual calculations, the Data view, lists of values. The words and
//! their orders are those Power BI Desktop 2.161.851.0 showed (tests/desktop/text_languages.json;
//! docs/formats/vertipaq-system-tables.md, section 5, for fr-CA, es-ES and pl-PL), en-US's those
//! of its default order.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::general::set_storage_engine;
use super::inject_table;
use super::store::ColData;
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
        // a visual calculation walks the words in their order, `ILIK` and `ilik` two members in
        // Turkish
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
        // the lists of values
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

/// A text looked up in a column of an opened PBIX is found again once the model's language changed: the
/// table of its values' keys was made for the language before.
#[test]
fn a_text_already_looked_up_is_found_in_a_new_language() {
    let dir = crate::tempdir::TempDir::new("engine-new-language-keys");
    let path = dir.path().join("words.pbix");
    let mut made = session("en-US", &["a", "b", "cote", "coté", "côte"]);
    run(
        &mut made,
        "file.save_as",
        json!({"path": path, "overwrite": true}),
    );
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    for culture in ["en-US", "fr-FR", "en-US"] {
        run(&mut s, "model.set", json!({"culture": culture}));
        for filter in ["TREATAS({\"cote\"}, W[Word])", "W[Word] = \"cote\""] {
            let q = format!("EVALUATE ROW(\"x\", CALCULATE(COUNTROWS(W), {filter}))");
            let out = run(&mut s, "dax.evaluate", json!({"query": q}));
            let got = out["results"][0]["rows"][0]["[x]"].as_f64();
            assert_eq!(got, Some(1.0), "{culture} {filter}");
        }
    }
}

/// Two texts that are two values of a column keep each its own place, whatever names them: a
/// sort-by column, a filter of the Data view.
#[test]
fn values_a_language_tells_apart_are_never_taken_for_one() {
    for (culture, a, b) in [
        ("tr-TR", "ILIK", "ilik"),
        ("en-US", "École", "école"),
        ("en-US", "Ωmega", "ωmega"),
    ] {
        // `b`, then `z`, then `a` by the sort-by column `N`
        let mut s = session(culture, &[b, "z", a, "zz", "zzz"]);
        run(
            &mut s,
            "column.set",
            json!({"table": "W", "name": "Word", "sort_by_column": "N"}),
        );
        let word = json!({"role": "Values", "field": "W[Word]"});
        let table = visual(&mut s, "tableEx", json!([word]));
        assert_eq!(
            first(&rows(&mut s, &table)),
            [b, "z", a, "zz", "zzz"],
            "{culture}"
        );
        for (filter, want) in [
            (json!({"column": "Word", "op": "=", "value": a}), vec![a]),
            (json!({"column": "Word", "values": [b]}), vec![b]),
            (json!({"column": "Word", "values": ["ZZ", "none"]}), vec!["zz"]),
        ] {
            let page = run(
                &mut s,
                "table.rows",
                json!({"table": "W", "columns": ["Word"], "filter": [filter]}),
            );
            let got: Vec<Vec<Value>> = serde_json::from_value(page["rows"].clone()).unwrap();
            assert_eq!(first(&got), want, "{culture} {filter}");
        }
    }
}

/// What the web page needs to list a visual's values in the engine's order, which a browser cannot
/// compute: the order of a legend and of a matrix's columns, by the language or a sort-by column.
#[test]
fn the_page_is_told_the_order_of_the_values_it_places() {
    for (culture, words) in ORDERS {
        // `N`, the rows' order, goes the other way
        let mut backwards = words;
        backwards.reverse();
        let mut s = session(culture, &backwards);
        let fields = json!([
            {"role": "Category", "field": "W[N]"},
            {"role": "Series", "field": "W[Word]"},
            {"role": "Y", "field": "Sum(W[N])"}
        ]);
        let chart = visual(&mut s, "clusteredColumnChart", fields);
        for (by, want) in [(None, words), (Some("N"), backwards)] {
            if let Some(n) = by {
                run(
                    &mut s,
                    "column.set",
                    json!({"table": "W", "name": "Word", "sort_by_column": n}),
                );
            }
            let snap = s.snapshot();
            let mut visuals = snap["report"]["pages"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|p| p["visuals"].as_array().unwrap());
            let v = visuals.find(|v| v["name"] == json!(chart)).unwrap();
            let (cols, rows) = (&v["data"]["columns"], v["data"]["rows"].as_array().unwrap());
            let at = cols
                .as_array()
                .unwrap()
                .iter()
                .position(|c| c["name"] == "Word")
                .unwrap_or_else(|| panic!("{v}"));
            let listed: Vec<&str> = match cols[at]["order"].as_array() {
                Some(o) => o
                    .iter()
                    .map(|r| rows[r.as_u64().unwrap() as usize][at].as_str().unwrap())
                    .collect(),
                None => rows.iter().map(|r| r[at].as_str().unwrap()).collect(),
            };
            assert_eq!(listed, want, "{culture}, sorted by {by:?}");
        }
    }
}

/// The values a slicer's selection, a click and a colour name reach the web page as its rows spell
/// them, by the language: the page finds them by equality (G293).
#[test]
fn the_page_is_given_a_named_value_as_its_rows_spell_it() {
    for (culture, word, named, other) in [
        ("tr-TR", "ILIK", "ılık", "ilik"),
        ("en-US", "Ecole", "ECOLE", "École"),
        ("fr-FR", "École", "école", "Ecole"),
    ] {
        let mut s = session(culture, &[word, other, "x", "y", "z"]);
        let slicer = visual(&mut s, "slicer", json!([{"role": "Values", "field": "W[Word]"}]));
        let fields = json!([{"role": "Category", "field": "W[Word]"}, {"role": "Y", "field": "Sum(W[N])"}]);
        let chart = visual(&mut s, "clusteredColumnChart", fields);
        for v in [named, other] {
            run(
                &mut s,
                "visual.series",
                json!({"page": "P", "visual": chart, "series": [{"target": {"field": "W[Word]", "value": v}, "color": "#010203"}]}),
            );
        }
        run(
            &mut s,
            "view.interact",
            json!({"action": "slicer_set", "page": "P", "visual": slicer, "values": [named]}),
        );
        run(
            &mut s,
            "view.interact",
            json!({"action": "select", "page": "P", "visual": chart, "point": [{"c": 0, "v": named}]}),
        );
        let snap = s.snapshot();
        let pages = snap["report"]["pages"].as_array().unwrap();
        let visuals: Vec<&Value> = pages
            .iter()
            .flat_map(|p| p["visuals"].as_array().unwrap())
            .collect();
        let of = |n: &str| *visuals.iter().find(|v| v["name"] == json!(n)).unwrap();
        assert_eq!(of(&slicer)["slicer"]["selected"], json!([word]), "{culture}");
        assert!(of(&slicer)["slicer"].get("missing").is_none(), "{culture}");
        let v = of(&chart);
        assert_eq!(
            v["interaction"]["selected"]["points"],
            json!([[{"c": 0, "v": word}]]),
            "{culture}"
        );
        // the chart shows the slicer's value alone: the other colour's value is in no row
        let colours: Vec<&Value> = v["format"]["series_colors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| &c["value"])
            .collect();
        assert_eq!(colours, [&json!(word), &json!(other)], "{culture}");
    }
}

/// Places that keep a value of the data and find it again (G369): a key influencers class, a list
/// group, the members of a matrix and the nodes of an organization chart, each named by another
/// spelling of the value and, beside it, a value the language keeps apart.
const SPELLINGS: [(&str, &str, &str, &str); 3] = [
    ("tr-TR", "ILIK", "ılık", "ilik"),
    ("en-US", "Nord", "NORD", "Nörd"),
    ("fr-FR", "École", "école", "Ecole"),
];

#[test]
fn a_group_lists_a_value_once_whatever_its_spelling() {
    for (culture, word, named, other) in SPELLINGS {
        let mut s = session(culture, &[word, other, "x", "y", "z"]);
        let group = |a: &str, b: &str| {
            json!({"table": "W", "column": "Word", "kind": "list", "name": "G",
                   "groups": [{"name": "a", "values": [a]}, {"name": "b", "values": [b]}]})
        };
        let e = s.execute("column.group", &group(word, named)).unwrap_err();
        assert!(e.contains("more than one group"), "{culture}: {e}");
        run(&mut s, "column.group", group(named, other));
        // Group data on the point `word`: it leaves the group that lists it by the other spelling
        let fields = json!([{"role": "Category", "field": "W[Word]"}, {"role": "Y", "field": "Sum(W[N])"}]);
        let chart = visual(&mut s, "clusteredColumnChart", fields);
        run(
            &mut s,
            "visual.group_points",
            json!({"page": "P", "visual": chart, "point": [{"c": 0, "v": word}], "name": "G", "group": "c"}),
        );
        let snap = s.snapshot();
        let g = snap["model"]["tables"][0]["columns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "G")
            .unwrap()["group"]["groups"]
            .clone();
        assert_eq!(
            g,
            json!([{"name": "b", "values": [other]}, {"name": "c", "values": [word]}]),
            "{culture}"
        );
    }
}

#[test]
fn a_matrixs_saved_member_is_the_datas_whatever_its_spelling() {
    for (culture, word, named, other) in SPELLINGS {
        let mut s = session(culture, &[word, other, "x", "y", "z"]);
        let fields = json!([{"role": "Rows", "field": "W[Word]"}, {"role": "Rows", "field": "W[N]"}, {"role": "Values", "field": "Sum(W[N])"}]);
        let name = visual(&mut s, "pivotTable", fields);
        let expand = |s: &mut Session, v: &str| {
            run(
                s,
                "visual.expand",
                json!({"page": "P", "visual": name, "path": [v]}),
            );
        };
        expand(&mut s, named);
        expand(&mut s, other);
        let snap = s.snapshot();
        let v = snap["report"]["pages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|p| p["visuals"].as_array().unwrap())
            .find(|v| v["name"] == json!(name))
            .unwrap()
            .clone();
        assert_eq!(
            v["data"]["row_expansion"]["toggled"],
            json!([[word], [other]]),
            "{culture}: {}",
            v["data"]
        );
    }
}

#[test]
fn a_node_is_toggled_whatever_the_spelling_of_its_id() {
    for (culture, word, named, other) in SPELLINGS {
        let keys = bicraft_vertipaq::system::TextStorage::for_culture(culture, false);
        let v = bicraft_report::Visual {
            visual_type: Some(crate::chart_pack::find("org").unwrap().guid.into()),
            ..Default::default()
        };
        let list = [named.to_string(), other.to_string()];
        let after = crate::chart_pack::toggled_after(&v, Some(&list), word, &keys).unwrap();
        assert_eq!(after, [other], "{culture}");
    }
}

/// The groups of a `SUMMARIZE`, found by the columns' codes or by the rows' values, are the values the
/// language stores: two spellings of one are one group, spelled as its first row.
#[test]
fn spellings_of_one_value_are_one_group() {
    let words = [
        "apple", "ILIK", "Apple", "école", "ilik", "École", "APPLE", "ILIK",
    ];
    for (culture, want) in [
        ("en-US", vec!["apple", "ILIK", "école", "École"]),
        ("fr-FR", vec!["apple", "ILIK", "école"]),
        ("tr-TR", vec!["apple", "ILIK", "école", "ilik"]),
    ] {
        let mut s = session(culture, &["a", "b", "c", "d", "e"]);
        let column = |v: Vec<CellValue>| super::as_loaded(ColData::from_stored(v).unwrap(), culture);
        let texts = words.map(|w| CellValue::Text(w.into())).to_vec();
        let ones = vec![CellValue::Int(1); words.len()];
        let columns = vec![("Word".into(), column(texts)), ("N".into(), column(ones))];
        inject_table(&s, "W", words.len(), columns);
        for storage in [true, false] {
            set_storage_engine(storage);
            for by in ["W[Word]", "W[N], W[Word]", "ROLLUP(W[Word])"] {
                let q = format!("EVALUATE SUMMARIZE(W, {by})");
                let out = run(&mut s, "dax.evaluate", json!({"query": q}));
                let mut got: Vec<&str> = out["results"][0]["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|r| r["W[Word]"].as_str())
                    .collect();
                got.sort_by_key(|w| words.iter().position(|x| x == w));
                let mut want = want.clone();
                want.sort_by_key(|w| words.iter().position(|x| x == w));
                assert_eq!(got, want, "{culture} {by}, storage {storage}");
            }
        }
        set_storage_engine(true);
    }
}
