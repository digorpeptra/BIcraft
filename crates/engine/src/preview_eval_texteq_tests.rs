//! Which texts are one value (G243; docs/formats/export-data.md, "DAX comparisons of text"):
//! columns holding texts that differ by case, accents, width, kana, ligatures, combining marks
//! and blanks at the end, stored as the model's culture stores them. Random queries that compare,
//! look up, join and group them run with the reference evaluator and with the storage engine, cold
//! and warm, which must agree; a visual's filters must keep the values the same filter written in
//! DAX keeps.

use std::collections::HashSet;

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::filters::{CmpOp, Cond, Operand, Val};
use super::super::store::ColData;
use super::once_tests::{Rng, check, env};
use super::storage_tests::evaluate;
use super::{CCond, Matched, V};
use crate::Session;

const CULTURES: &[&str] = &[
    "en-US", "fr-FR", "tr-TR", "de-DE", "sv-SE", "da-DK", "el-GR", "ja-JP",
];

const WORDS: &[&str] = &[
    "apple",
    "Apple",
    "APPLE",
    "ωmega",
    "Ωmega",
    "ΩMEGA",
    "жук",
    "ЖУК",
    "straße",
    "strasse",
    "STRASSE",
    "Œuf",
    "oeuf",
    "é",
    "É",
    "e\u{301}",
    "E\u{301}",
    "e",
    "E",
    "Ａb",
    "Ab",
    "ab",
    "ア",
    "あ",
    "ｱ",
    "ガ",
    "ｶﾞ",
    "カ\u{3099}",
    "x",
    "X",
    "x ",
    "x\u{a0}",
    "x\u{3000}",
    "",
    " ",
    "ΟΔΟΣ",
    "οδος",
    "οδοσ",
    "I",
    "i",
    "İ",
    "ı",
    "\u{212a}",
    "k",
    "K",
    "co-op",
    "coop",
    "a\u{34f}x",
    "ax",
    "Ǆ",
    "ǆ",
    "ǅ",
    "aa",
    "å",
    "AA",
    "10",
    "😀x",
    "X\u{1f601}",
];

fn lit(t: &str) -> String {
    format!("\"{}\"", t.replace('"', "\"\""))
}

/// `W` (`Word` and `Other`, texts; `GKey`, a key of `G` in any case; `N`, the row) and `G` (`Key`,
/// one row per stored text; `Cat`). `few`: `Word` holds fewer values than the storage engine's
/// paths over a column's values take.
fn words(r: &mut Rng, culture: &str, few: bool) -> Session {
    let mut s = Session::new();
    let mut steps: Vec<(&str, Value)> = vec![("model.new", json!({"name": "Texts", "culture": culture}))];
    let tables: [(&str, &[(&str, &str)]); 2] = [
        (
            "W",
            &[
                ("Word", "string"),
                ("Other", "string"),
                ("GKey", "string"),
                ("N", "int64"),
            ],
        ),
        ("G", &[("Key", "string"), ("Cat", "int64")]),
    ];
    for (t, cols) in tables {
        steps.push((
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ));
        for (c, ty) in cols {
            steps.push(("column.add", json!({"table": t, "name": c, "data_type": ty})));
        }
    }
    steps.push(("relationship.add", json!({"from": "W[GKey]", "to": "G[Key]"})));
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    let rows = 260;
    let mut w: [Vec<CellValue>; 4] = Default::default();
    for n in 0..rows {
        let text = |r: &mut Rng| match r.below(20) {
            0 => CellValue::Null,
            // (more than a few values: their columns have paths of their own)
            n if n < 9 && !few => CellValue::Text(format!("{}{}", r.pick(WORDS), r.below(6))),
            _ => CellValue::Text(r.pick(WORDS).to_string()),
        };
        w[0].push(text(r));
        w[1].push(text(r));
        w[2].push(match r.below(12) {
            0 => CellValue::Null,
            _ => CellValue::Text(r.pick(WORDS).to_string()),
        });
        w[3].push(CellValue::Int(n));
    }
    let model = s.model.clone().unwrap();
    let stored = |v: Vec<CellValue>| crate::datasrc::stored_values(&model, true, &v);
    // some keys of `W` have no row in `G`
    let texts = |ws: &[&str]| ws.iter().map(|t| CellValue::Text(t.to_string())).collect();
    let mut keys: Vec<CellValue> = stored(texts(&WORDS[..WORDS.len() - 6]));
    let mut seen = HashSet::new();
    keys.retain(|k| seen.insert(format!("{k:?}")));
    let cats = (0..keys.len()).map(|i| CellValue::Int(i as i64 % 7)).collect();
    let n = keys.len();
    let col = |name: &str, v: Vec<CellValue>| (name.to_string(), ColData::from_stored(v).unwrap());
    let [word, other, gkey, no] = w;
    super::super::inject_table(
        &s,
        "W",
        rows as usize,
        vec![
            col("Word", stored(word)),
            col("Other", stored(other)),
            col("GKey", stored(gkey)),
            col("N", no),
        ],
    );
    super::super::inject_table(&s, "G", n, vec![col("Key", keys), col("Cat", cats)]);
    s
}

/// A text a condition compares with: a constant, or a value computed from data, written out or
/// held by a variable (`c`, `d`, `u`).
fn value(r: &mut Rng) -> String {
    match r.below(12) {
        0..=2 => lit(r.pick(WORDS)),
        3 => format!("UPPER({})", lit(r.pick(WORDS))),
        4 => "BLANK()".into(),
        5 | 6 => "d".into(),
        7 => "u".into(),
        8 | 9 => "c".into(),
        10 => format!("MAXX(FILTER(ALL(W), W[N] = {}), W[Word])", r.below(260)),
        _ => "[Pick]".into(),
    }
}

fn list(r: &mut Rng) -> String {
    let n = 1 + r.below(3);
    let items: Vec<String> = (0..n).map(|_| value(r)).collect();
    format!("{{{}}}", items.join(", "))
}

/// A condition on what a function of `W[Word]` gives, its other arguments constant or not.
fn part_of_word(r: &mut Rng) -> String {
    let word = r.pick(&[
        "W[Word]",
        "W[Word]",
        "W[Word]",
        "UPPER(W[Word])",
        "LEFT(W[Word], 3)",
    ]);
    let mut find: String = r.pick(WORDS).chars().take(1 + r.below(2) as usize).collect();
    if r.below(4) == 0 {
        find.insert_str(0, r.pick(&["?", "*", "~*", "x*"]));
    }
    let find = match r.below(12) {
        0 => value(r),
        _ => lit(&find),
    };
    let n = r.below(4);
    match r.below(10) {
        0 => format!("SEARCH({find}, {word}, 1, 0) >= 1"),
        1 => format!("SEARCH({find}, {word}, 1, 0) = 1"),
        2 => format!(
            "{}({find}, {word}, {n}, BLANK()) > {n}",
            r.pick(&["SEARCH", "FIND"])
        ),
        3 => format!(
            "NOT(ISBLANK({}({find}, {word}, , BLANK())))",
            r.pick(&["SEARCH", "FIND"])
        ),
        4 => format!("CONTAINSSTRING({word}, {find})"),
        5 => format!("CONTAINSSTRINGEXACT({word}, {find})"),
        6 => format!("{}({word}, {n}) = {find}", r.pick(&["LEFT", "RIGHT"])),
        7 => format!(
            "MID({word}, {}, {n}) {} {find}",
            1 + r.below(3),
            r.pick(&["=", "<", "=="])
        ),
        8 => format!(
            "{}({word}) {} {find}",
            r.pick(&["UPPER", "LOWER"]),
            r.pick(&["=", "=="])
        ),
        _ => format!("{}(LEN({word}) = {n})", r.pick(&["", "NOT"])),
    }
}

/// A condition on `W[Word]` alone (`one`), or on `W`'s columns.
fn condition(r: &mut Rng, one: bool, depth: u64) -> String {
    match r.below(16) {
        12..=15 => part_of_word(r),
        0 | 1 if depth < 2 => {
            let (a, b) = (condition(r, one, depth + 1), condition(r, one, depth + 1));
            format!("({a} {} {b})", r.pick(&["&&", "||"]))
        }
        2 => format!("NOT({})", condition(r, one, depth + 1)),
        3 | 4 => format!("W[Word] IN {}", list(r)),
        5 => format!("CONTAINSROW({}, W[Word])", list(r)),
        6 => format!("SWITCH(W[Word], {}, 1, {}, 2, 3) < 3", value(r), value(r)),
        7 if !one => format!(
            "(W[Word], W[Other]) IN {{({}, {}), ({}, {})}}",
            value(r),
            value(r),
            value(r),
            value(r)
        ),
        8 if !one => format!("W[Word] {} W[Other]", r.pick(&["=", "==", "<>", "<"])),
        9 => format!("{} {} W[Word]", value(r), r.pick(&["=", "==", "<>", "<="])),
        _ => format!(
            "W[Word] {} {}",
            r.pick(&["=", "==", "<>", "=", ">=", "<"]),
            value(r)
        ),
    }
}

fn item(r: &mut Rng) -> String {
    match r.below(15) {
        0 => format!("CALCULATE(COUNTROWS(W), {})", condition(r, true, 0)),
        1 => format!("CALCULATE(COUNTROWS(W), KEEPFILTERS({}))", condition(r, true, 0)),
        2 | 3 => {
            let src = r.pick(&["ALL(W[Word])", "VALUES(W[Word])", "DISTINCT(W[Word])"]);
            let cond = condition(r, true, 0);
            format!("CONCATENATEX(FILTER({src}, {cond}), W[Word], \"|\", W[Word])")
        }
        4 => format!(
            "CALCULATE(COUNTROWS(W), FILTER(ALL(W[Word]), {}))",
            condition(r, true, 0)
        ),
        5 | 6 => {
            let src = r.pick(&["ALL(W)", "W", "ALLSELECTED(W)"]);
            format!("SUMX(FILTER({src}, {}), W[N])", condition(r, false, 0))
        }
        7 => format!("CALCULATE(COUNTROWS(W), TREATAS({}, W[Word]))", list(r)),
        8 => format!("CALCULATE(COUNTROWS(W), TREATAS({}, G[Key]))", list(r)),
        9 => {
            let f = r.pick(&["INTERSECT", "EXCEPT"]);
            if r.below(2) == 0 {
                format!(
                    "CONCATENATEX({f}(VALUES(W[Word]), {}), W[Word], \"|\", W[Word])",
                    list(r)
                )
            } else {
                format!("COUNTROWS({f}({}, VALUES(W[Word])))", list(r))
            }
        }
        10 => format!("LOOKUPVALUE(G[Cat], G[Key], {}, -1)", value(r)),
        11 => format!(
            "IF(CONTAINS(W, W[Word], {}, W[Other], {}), 1, 0)",
            value(r),
            value(r)
        ),
        12 => format!("IF({} IN VALUES(W[Word]), 1, 0)", value(r)),
        13 => format!(
            "COUNTROWS(SUMMARIZE(FILTER(W, {}), G[Key], W[Word]))",
            condition(r, false, 0)
        ),
        _ => format!(
            "COUNTROWS(NATURALINNERJOIN(FILTER(VALUES(W[Word]), {}), SUMMARIZE(W, W[Word], W[Other])))",
            condition(r, true, 0)
        ),
    }
}

/// Texts compared, looked up, joined and grouped as the reference evaluator does, whether the
/// other side is a constant or computed, held by a variable or not: a variable computed from
/// data compares by `=`, which equates more texts than a column's own storage does.
#[test]
fn text_matching_agrees_with_the_reference_in_every_culture() {
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x243));
    let cases = env("BICRAFT_FUZZ_CASES", 800);
    let mut answered = 0u64;
    let mut s = Session::new();
    for i in 0..cases {
        if i % 20 == 0 {
            let culture = CULTURES[(i / 20) as usize % CULTURES.len()];
            let few = r.below(4) == 0;
            s = words(&mut r, culture, few);
        }
        let item = item(&mut r);
        let body = format!(
            "VAR c = {} VAR d = MAXX(FILTER(ALL(W), W[N] = {}), W[Word]) VAR u = {}(d) RETURN {item}",
            lit(r.pick(WORDS)),
            r.below(260),
            r.pick(&["UPPER", "LOWER"]),
        );
        let pick = format!(
            "DEFINE MEASURE W[Pick] = MAXX(FILTER(ALL(W), W[N] = {}), W[Word]) ",
            r.below(260)
        );
        let q = match r.below(3) {
            0 => format!("{pick}MEASURE W[M] = {body} EVALUATE SUMMARIZECOLUMNS(G[Cat], \"m\", [M])"),
            1 => format!("{pick}EVALUATE ADDCOLUMNS(VALUES(G[Cat]), \"m\", {body})"),
            _ => format!("{pick}EVALUATE ROW(\"m\", {body})"),
        };
        answered += u64::from(check(&mut s, &q).is_ok());
    }
    assert!(
        answered * 10 > cases * 9,
        "most queries have an answer: {answered} of {cases}"
    );
}

/// A function of a constant is a constant: a column of many values matches it as it stores its texts, where
/// `=` equates more of them.
#[test]
fn a_function_of_a_constant_matches_as_the_constant() {
    let mut s = words(&mut Rng(1), "en-US", false);
    for (f, constant) in [("UPPER(\"жук\")", "\"ЖУК\""), ("LEFT(\"éa\", 1)", "\"é\"")] {
        let mut kept = |t: &str| {
            let q = format!("EVALUATE CALCULATETABLE(VALUES(W[Word]), W[Word] = {t})");
            check(&mut s, &q).unwrap()["results"][0]["rows"].clone()
        };
        assert_eq!(kept(f), kept(constant), "{f}");
    }
}

/// The case the gap reported, and its sisters: a value computed from data, held by a variable,
/// over a column of many values.
#[test]
fn a_variable_computed_from_data_compares_by_equality_over_many_values() {
    let mut rows: Vec<String> = (0..100).map(|n| format!("{{\"w{n}\", {n}}}")).collect();
    for (n, t) in [(200, "ωmega"), (201, "Ωmega"), (202, "straße"), (203, "strasse")] {
        rows.push(format!("{{\"{t}\", {n}}}"));
    }
    let m = format!(
        "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Case"})).unwrap();
    s.execute("table.import", &json!({"name": "W", "m": m})).unwrap();
    // the counts for a computed value, for a constant
    for (cond, computed, constant) in [
        ("W[Word] = v", 2, 1),
        ("v == W[Word]", 2, 1),
        ("NOT(W[Word] <> v)", 2, 1),
        ("W[Word] IN {v}", 2, 1),
        ("W[Word] IN {\"w1\", v}", 3, 2),
    ] {
        for n in [200, 202] {
            for (v, want) in [
                (format!("MAXX(FILTER(ALL(W), W[N] = {n}), W[Word])"), computed),
                (lit(if n == 200 { "ωmega" } else { "straße" }), constant),
            ] {
                for f in [
                    format!("CALCULATE(COUNTROWS(W), {cond})"),
                    format!("COUNTROWS(FILTER(ALL(W[Word]), {cond}))"),
                    format!("COUNTROWS(FILTER(ALL(W), {cond}))"),
                ] {
                    let q = format!("EVALUATE ROW(\"n\", VAR v = {v} RETURN {f})");
                    for storage in [false, true] {
                        let got = evaluate(&mut s, &q, storage).unwrap();
                        let n = got["results"][0]["rows"][0]["[n]"].as_f64();
                        assert_eq!(n, Some(f64::from(want)), "storage engine {storage}: {q}");
                    }
                }
            }
        }
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A page with a table visual `t` of `W[Word]` and a sum, filtered by the JSON filters `filters`:
/// the words it lists (`null` a blank), with their sum.
fn visual_words(s: &mut Session, value: &str, filters: &Value) -> Vec<(Value, f64)> {
    if s.report.is_none() {
        run(s, "report.new", json!({}));
    }
    let page = format!("Words {}", s.report.as_ref().unwrap().pages.len());
    run(s, "page.add", json!({"display_name": page}));
    let made = run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "W[Word]"}, {"role": "Values", "field": value}]}),
    );
    let name = made["visual"].as_str().unwrap().to_string();
    if !filters.is_null() {
        s.report
            .as_mut()
            .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == page))
            .and_then(|p| p.visuals.iter_mut().find(|v| v.name == name))
            .unwrap()
            .filter_config = Some(json!({"filters": filters}));
    }
    let out = s
        .execute(
            "visual.rows",
            &json!({"page": page, "visual": name, "limit": 1000}),
        )
        .unwrap();
    let d = &out["data"];
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["truncated"], false, "{d}");
    d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r[0].clone(), r[1].as_f64().unwrap_or(0.0)))
        .collect()
}

/// `(word, sum)` of each row of the query, evaluated by the reference evaluator.
fn query_words(s: &mut Session, q: &str) -> Vec<(Value, f64)> {
    let out = evaluate(s, q, false).unwrap_or_else(|e| panic!("{q}: {e}"));
    out["results"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let r: Vec<&Value> = r.as_object().unwrap().values().collect();
            (r[0].clone(), r[1].as_f64().unwrap_or(0.0))
        })
        .collect()
}

fn sorted(mut rows: Vec<(Value, f64)>) -> Vec<(Value, f64)> {
    rows.sort_by_key(|(w, _)| w.to_string());
    rows
}

/// A filter card's `filter` over `W`'s columns `cols` with the condition `cond` (its columns
/// written `{0}`, `{1}`).
fn card(cond: Value) -> Value {
    json!([{"name": "f", "type": "Advanced", "filter": {
        "Version": 2,
        "From": [{"Name": "w", "Entity": "W", "Type": 0}],
        "Where": [{"Condition": cond}]
    }}])
}

fn column(c: &str) -> Value {
    json!({"Column": {"Expression": {"SourceRef": {"Source": "w"}}, "Property": c}})
}

fn literal(t: &str) -> Value {
    json!({"Literal": {"Value": format!("'{}'", t.replace('\'', "''"))}})
}

/// A slicer's list, a filter card's comparison, a selection's tuples and a measure's filter keep
/// in a visual the rows the same filter written in DAX keeps: a listed text is a constant, which
/// a column matches as it stores texts (`Ωmega` listed does not keep `ωmega` in en-US).
#[test]
fn a_visuals_filters_match_texts_as_the_same_filter_in_dax() {
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x244));
    let mut kept = 0usize;
    for culture in CULTURES {
        let mut s = words(&mut r, culture, false);
        for case in 0..env("BICRAFT_FUZZ_CASES", 12) {
            let (a, b, c) = (r.pick(WORDS), r.pick(WORDS), r.pick(WORDS));
            let listed = json!({"In": {
                "Expressions": [column("Word")],
                "Values": [[literal(a)], [literal(b)], [literal(c)]]
            }});
            let is = json!({"Comparison": {
                "ComparisonKind": 0, "Left": column("Word"), "Right": literal(a)
            }});
            let tuple = json!({"In": {
                "Expressions": [column("Word"), column("Other")],
                "Values": [[literal(a), literal(b)], [literal(b), literal(c)], [literal(c), literal(c)]]
            }});
            let (la, lb, lc) = (lit(a), lit(b), lit(c));
            let (cond, dax) = match case % 6 {
                0 => (listed, format!("W[Word] IN {{{la}, {lb}, {lc}}}")),
                1 => (
                    json!({"Not": {"Expression": listed}}),
                    format!("NOT(W[Word] IN {{{la}, {lb}, {lc}}})"),
                ),
                2 => (is, format!("W[Word] = {la}")),
                3 => (json!({"Not": {"Expression": is}}), format!("NOT(W[Word] = {la})")),
                4 => (
                    tuple,
                    format!("(W[Word], W[Other]) IN {{({la}, {lb}), ({lb}, {lc}), ({lc}, {lc})}}"),
                ),
                _ => (
                    json!({"Or": {"Left": is, "Right": {"Comparison": {
                        "ComparisonKind": 2, "Left": column("Word"), "Right": literal(b)
                    }}}}),
                    format!("W[Word] = {la} || W[Word] >= {lb}"),
                ),
            };
            let got = visual_words(&mut s, "Sum(W[N])", &card(cond));
            let want = query_words(
                &mut s,
                &format!(
                    "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(W[Word], \"n\", SUM(W[N])), FILTER(ALL(W[Word], W[Other]), {dax}))"
                ),
            );
            kept += want.len();
            assert_eq!(sorted(got), sorted(want), "{culture}: {dax}");
        }
        // the same filter inside a measure shown by the visual
        let a = lit(r.pick(WORDS));
        for (i, cond) in [
            format!("W[Word] = {a}"),
            format!("W[Word] <> {a}"),
            format!("W[Word] IN {{{a}, \"ωmega\"}}"),
        ]
        .iter()
        .enumerate()
        {
            let m = format!("CALCULATE(SUM(W[N]), KEEPFILTERS({cond}))");
            let name = format!("Kept {i}");
            s.execute(
                "measure.add",
                &json!({"table": "W", "name": name, "expression": m}),
            )
            .unwrap();
            let got = visual_words(&mut s, &format!("W[{name}]"), &Value::Null);
            let want = query_words(&mut s, &format!("EVALUATE SUMMARIZECOLUMNS(W[Word], \"n\", {m})"));
            kept += want.len();
            assert_eq!(sorted(got), sorted(want), "{culture}: {m}");
        }
    }
    assert!(kept > 0, "some filter keeps rows");
}

/// Texts the column stores apart are apart for window functions, joins on a column both sides
/// hold and `TOPNSKIP`, as they are for `DISTINCT` and `GROUPBY` (Desktop 2.161.732.0,
/// dax_text_case.json): rows told apart, one partition each, no row joined to another's.
#[test]
fn windows_joins_and_topnskip_keep_apart_the_texts_a_column_stores_apart() {
    let mut r = Rng(0x245);
    for culture in CULTURES {
        let mut s = words(&mut r, culture, false);
        for storage in [false, true] {
            let mut n = |e: &str| -> f64 {
                let q = format!("EVALUATE ROW(\"n\", {e})");
                let out = evaluate(&mut s, &q, storage).unwrap_or_else(|e| panic!("{culture} {q}: {e}"));
                out["results"][0]["rows"][0]["[n]"].as_f64().unwrap_or(0.0)
            };
            // (the column's own blank among them, which `ALLNOBLANKROW` keeps: G458)
            let all = n("COUNTROWS(DISTINCT(ALLNOBLANKROW(W[Word])))");
            for one_each in [
                "COUNTROWS(INDEX(1, ALL(W[Word], W[N]), ORDERBY(W[N]), PARTITIONBY(W[Word])))",
                "COUNTROWS(NATURALINNERJOIN(ALLNOBLANKROW(W[Word]), DISTINCT(W[Word])))",
                "COUNTROWS(NATURALLEFTOUTERJOIN(ALLNOBLANKROW(W[Word]), DISTINCT(W[Word])))",
                // each word finds itself: one row before it, and every one but the first has one
                "1 + COUNTROWS(FILTER(ALLNOBLANKROW(W[Word]), NOT ISEMPTY(OFFSET(-1, ALLNOBLANKROW(W[Word]), ORDERBY(W[Word])))))",
                // each has an index of its own
                "COUNTROWS(DISTINCT(SELECTCOLUMNS(SUBSTITUTEWITHINDEX(ALLNOBLANKROW(W[Word]), \"i\", \
                 ALLNOBLANKROW(W[Word]), W[Word]), \"j\", [i])))",
                "SUMX(ALLNOBLANKROW(W[Word]), COUNTROWS(WINDOW(0, REL, 0, REL, ALLNOBLANKROW(W[Word]), ORDERBY(W[Word]))))",
            ] {
                assert_eq!(
                    n(one_each),
                    all,
                    "{culture}, storage engine {storage}: {one_each}"
                );
            }
            // the rows of `W`'s words missing from a table of one word are added, each once
            let missing = "COUNTROWS(ADDMISSINGITEMS(W[Word], \
                           SUMMARIZECOLUMNS(W[Word], TREATAS({\"ωmega\"}, W[Word]), \"n\", COUNTROWS(W)), W[Word]))";
            assert_eq!(
                n(missing),
                n("COUNTROWS(VALUES(W[Word]))"),
                "{culture}, storage engine {storage}: {missing}"
            );
            for k in [1.0, 7.0, 20.0] {
                let e = format!("COUNTROWS(TOPNSKIP({k}, 3, ALLNOBLANKROW(W[Word]), W[Word]))");
                assert_eq!(n(&e), k, "{culture}, storage engine {storage}: {e}");
            }
        }
    }
}

/// In the views too, texts a column stores apart are two items: each has its sort-by value, its
/// place in a visual calculation, its selection, its highlight and its slicer item.
#[test]
fn views_keep_apart_the_items_a_column_stores_apart() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Case"}));
    let m = "#table(type table [Word = nullable text, N = Int64.Type, Rank = Int64.Type], \
             {{\"ωmega\", 10, 4}, {\"Ωmega\", 5, 1}, {\"apple\", 1, 3}, {\"éa\", 2, 2}})";
    run(&mut s, "table.import", json!({"name": "W", "m": m}));
    run(
        &mut s,
        "column.set",
        json!({"table": "W", "name": "Word", "sort_by_column": "Rank"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let add = |s: &mut Session, ty: &str, fields: Value| -> String {
        run(
            s,
            "visual.add",
            json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let values = json!([{"role": "Values", "field": "W[Word]"}, {"role": "Values", "field": "Sum(W[N])"}]);
    let bars = json!([{"role": "Category", "field": "W[Word]"}, {"role": "Y", "field": "Sum(W[N])"}]);
    let table = add(&mut s, "tableEx", values);
    let from = add(&mut s, "clusteredColumnChart", bars.clone());
    let to = add(&mut s, "clusteredColumnChart", bars);
    let slicer = add(&mut s, "slicer", json!([{"role": "Values", "field": "W[Word]"}]));
    s.execute(
        "visual.calculation.add",
        &json!({"page": "Main", "visual": table, "name": "Running", "expression": "RUNNINGSUM([Sum of N])"}),
    )
    .unwrap();
    let of = |s: &Session, name: &str| -> Value {
        let snap = s.snapshot();
        let pages = snap["report"]["pages"].as_array().unwrap().clone();
        pages
            .iter()
            .flat_map(|p| p["visuals"].as_array().unwrap().clone())
            .find(|v| v["name"] == *name)
            .unwrap()
    };
    // two keys, not one written twice; two values of a list group
    run(
        &mut s,
        "column.set",
        json!({"table": "W", "name": "Word", "is_key": true}),
    );
    run(
        &mut s,
        "column.set",
        json!({"table": "W", "name": "Word", "is_key": false}),
    );
    run(
        &mut s,
        "column.group",
        json!({"table": "W", "column": "Word", "kind": "list", "name": "Groups",
               "groups": [{"name": "small", "values": ["ωmega"]}, {"name": "capital", "values": ["Ωmega"]}]}),
    );
    // each row's place by its sort-by value, in the rows and in the running sum
    let rows = of(&s, &table)["data"]["rows"].clone();
    assert_eq!(
        rows,
        json!([["Ωmega", 5, 5], ["éa", 2, 7], ["apple", 1, 8], ["ωmega", 10, 18]])
    );
    // one point selected, one row highlighted
    s.execute(
        "view.interact",
        &json!({"action": "select", "page": "Main", "visual": from, "point": [{"c": 0, "v": "ωmega"}]}),
    )
    .unwrap();
    let selected = of(&s, &from)["interaction"]["selected"]["rows"].clone();
    assert_eq!(selected.as_array().map(Vec::len), Some(1), "{selected}");
    let shown = of(&s, &to)["data"].clone();
    let lit: Vec<Value> = shown["rows"]
        .as_array()
        .unwrap()
        .iter()
        .zip(shown["highlights"].as_array().unwrap())
        .filter(|(_, h)| !h[1].is_null())
        .map(|(r, h)| json!([r[0], h[1]]))
        .collect();
    assert_eq!(lit, vec![json!(["ωmega", 10])]);
    // two slicer items
    for value in ["ωmega", "Ωmega"] {
        s.execute(
            "view.interact",
            &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": value, "ctrl": true}),
        )
        .unwrap();
    }
    let picked = of(&s, &slicer)["slicer"]["selected"].clone();
    assert_eq!(picked, json!(["ωmega", "Ωmega"]));
    // one of them moved to another list group: the other stays in its own
    run(
        &mut s,
        "visual.group_points",
        json!({"page": "Main", "visual": from, "points": [[{"c": 0, "v": "ωmega"}]], "name": "Groups", "group": "moved"}),
    );
    let model = s.model.as_ref().unwrap();
    let groups = model
        .table("W")
        .unwrap()
        .columns
        .iter()
        .find(|c| c.name == "Groups");
    let dax = groups.and_then(|c| c.expression.clone()).unwrap();
    assert!(
        dax.contains("capital") && dax.contains("moved") && !dax.contains("small"),
        "{dax}"
    );
}

/// Keys a column stores apart are unique, and related to the rows that hold each.
#[test]
fn a_relationship_is_found_on_keys_stored_apart() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Case"}));
    for (name, m) in [
        (
            "Fact",
            "#table(type table [Word = text, N = Int64.Type], {{\"ω\", 1}, {\"Ω\", 2}, {\"ω\", 4}})",
        ),
        (
            "Dim",
            "#table(type table [Word = text], {{\"ω\"}, {\"Ω\"}, {\"é\"}, {\"É\"}})",
        ),
    ] {
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    let found = run(&mut s, "relationship.autodetect", json!({}));
    assert_eq!(found["candidates"][0]["to"], "Dim[Word]", "{found}");
    run(&mut s, "relationship.autodetect", json!({"apply": true}));
    let q = "EVALUATE SUMMARIZECOLUMNS(Dim[Word], \"n\", SUM(Fact[N]))";
    let want = vec![(json!("Ω"), 2.0), (json!("ω"), 5.0)];
    assert_eq!(sorted(query_words(&mut s, q)), want);
}

/// A visual calculation walks an axis in the order of its texts and compares them by `=`, as
/// DAX does: `é` between `e` and `f`, an accent written apart equal to the letter with it.
#[test]
fn a_visual_calculation_orders_and_compares_texts_as_dax() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Case"}));
    let m = "#table(type table [Word = nullable text, N = Int64.Type], \
             {{\"zoo\", 1}, {\"éa\", 2}, {\"apple\", 4}, {\"Œuf\", 8}})";
    run(&mut s, "table.import", json!({"name": "W", "m": m}));
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let table = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "W[Word]"}, {"role": "Values", "field": "Sum(W[N])"}]}),
    )["visual"]
        .clone();
    for (name, dax) in [
        ("Running", "RUNNINGSUM([Sum of N])"),
        ("Same", "IF([Word] = \"E\u{301}A\" || [Word] = \"oeuf\", 1, 0)"),
    ] {
        run(
            &mut s,
            "visual.calculation.add",
            json!({"page": "Main", "visual": table, "name": name, "expression": dax}),
        );
    }
    let out = run(&mut s, "visual.rows", json!({"page": "Main", "visual": table}));
    assert_eq!(
        out["data"]["rows"],
        json!([
            ["apple", 4, 4, 0],
            ["éa", 2, 6, 1],
            ["Œuf", 8, 14, 1],
            ["zoo", 1, 15, 0]
        ])
    );
}

/// A selection's tuples over columns of tables no relationship joins filter each table by the
/// tuples' part it holds, a text listed keeping the value its column stores.
#[test]
fn a_selection_over_unrelated_tables_keeps_the_texts_it_lists() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Case"}));
    for (name, m) in [
        (
            "W",
            "#table(type table [Word = nullable text, N = Int64.Type], \
             {{\"Ωmega\", 5}, {\"ωmega\", 10}, {\"apple\", 1}, {\"ωmega\", 20}})",
        ),
        (
            "U",
            "#table(type table [Tag = nullable text], {{\"a\"}, {\"b\"}})",
        ),
    ] {
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    let cond = json!([{"name": "f", "type": "Advanced", "filter": {
        "Version": 2,
        "From": [{"Name": "w", "Entity": "W", "Type": 0}, {"Name": "u", "Entity": "U", "Type": 0}],
        "Where": [{"Condition": {"In": {
            "Expressions": [
                column("Word"),
                {"Column": {"Expression": {"SourceRef": {"Source": "u"}}, "Property": "Tag"}}
            ],
            "Values": [[literal("ωmega"), literal("a")], [literal("apple"), literal("b")]]
        }}}]
    }}]);
    assert_eq!(
        sorted(visual_words(&mut s, "Sum(W[N])", &cond)),
        vec![(json!("apple"), 1.0), (json!("ωmega"), 30.0)]
    );
}

/// A list and an `is` refuse most texts by their length and their ASCII letters: they keep exactly
/// the texts the column stores as one value with a listed one, in every culture that weighs some
/// letters its own way.
#[test]
fn a_list_keeps_the_texts_stored_as_one_with_a_listed_one() {
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x249));
    // letters some culture takes together (`aa`, `ch`, `lj`), case pairs, word-sort marks,
    // characters without weight, marks and letters outside ASCII
    let parts = [
        "a", "A", "c", "C", "h", "H", "i", "I", "\u{131}", "\u{130}", "l", "L", "j", "J", "n", "s", "S", "z",
        "k", "K", "\u{212a}", "0", "9", " ", "-", "'", "_", "~", "\t", "\u{1}", "\u{2}", "\u{7f}", "\u{ad}",
        "\u{200b}", "\u{301}", "é", "É", "å", "Å", "ß", "Ω", "ω", "Ａ", "ｱ", "😀",
    ];
    let mut kept = 0usize;
    for culture in CULTURES.iter().chain(&[
        "cs-CZ",
        "sk-SK",
        "hu-HU",
        "hr-HR",
        "es-ES",
        "vi-VN",
        "pl-PL",
        "az-Latn-AZ",
        "nb-NO",
        "lt-LT",
    ]) {
        let keys = bicraft_vertipaq::system::TextStorage::for_culture(culture, false);
        for case in 0..env("BICRAFT_FUZZ_CASES", 4000) {
            let few = case % 2 == 0;
            let text = |r: &mut Rng| -> String {
                (0..r.below(4))
                    .map(|_| {
                        if few {
                            parts[r.below(26) as usize]
                        } else {
                            r.pick(&parts)
                        }
                    })
                    .collect()
            };
            let listed: Vec<String> = (0..1 + r.below(3)).map(|_| text(&mut r)).collect();
            // half the time a listed text with one part more or less, or in the other case
            let value = match r.below(4) {
                0 => listed[0].to_uppercase(),
                1 => format!("{}{}", listed[0], r.pick(&["\u{1}", "\u{ad}", "a", " "])),
                _ => text(&mut r),
            };
            let want: Vec<bool> = listed
                .iter()
                .map(|t| keys.equivalence_key(t) == keys.equivalence_key(&value))
                .collect();
            let col = Operand::Col {
                table: "W".into(),
                column: "Word".into(),
            };
            let list = Cond::In {
                exprs: vec![col.clone()],
                rows: listed.iter().map(|t| vec![Val::Text(t.clone())]).collect(),
            };
            let is = Cond::Cmp {
                op: CmpOp::Eq,
                left: col,
                right: Val::Text(listed[0].clone()),
            };
            let holds = |c: &Cond| {
                CCond::compile(
                    c,
                    &|_| Some(0),
                    &|_| Matched {
                        listed: Some(keys),
                        compared: Some(keys),
                    },
                    Default::default(),
                )
                .unwrap()
                .holds(&[V::Text(value.clone())])
            };
            assert_eq!(
                holds(&list),
                want.contains(&true),
                "{culture}: {value:?} in {listed:?}"
            );
            assert_eq!(holds(&is), want[0], "{culture}: {value:?} is {:?}", listed[0]);
            kept += usize::from(want.contains(&true));
        }
    }
    assert!(kept > 1000, "{kept}");
}

/// A list that filters a measure compares its texts by `=`, as DAX does with a computed value: a
/// measure holding `ωmega` is kept by a listed `Ωmega`, one holding `strasse` by `straße`.
#[test]
fn a_list_filters_a_measure_by_equality() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Measured"}));
    let m = "#table(type table [Word = text, N = Int64.Type], \
             {{\"ωmega\", 1}, {\"strasse\", 2}, {\"apple\", 4}})";
    run(&mut s, "table.import", json!({"name": "W", "m": m}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "W", "name": "Said", "expression": "MAXX(W, W[Word])"}),
    );
    let said = json!({"Measure": {"Expression": {"SourceRef": {"Source": "w"}}, "Property": "Said"}});
    for (listed, want) in [("Ωmega", "ωmega"), ("straße", "strasse"), ("APPLE", "apple")] {
        let cond = json!({"In": {"Expressions": [said], "Values": [[literal(listed)], [literal("none")]]}});
        let got: Vec<Value> = visual_words(&mut s, "Sum(W[N])", &card(cond))
            .into_iter()
            .map(|(w, _)| w)
            .collect();
        assert_eq!(got, [json!(want)], "listed {listed}");
    }
}

/// Expressions built one after the other at one address (G252): each reads its own column, and is
/// compared by its own rule, whatever the one before it was.
#[test]
fn an_expression_at_the_address_of_a_former_one_is_read_for_itself() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Places"})).unwrap();
    for (name, m) in [
        (
            "W",
            r#"#table(type table [Word = nullable text, Other = nullable text, Day = nullable date],
                {{"ωmega", "Ωmega", #date(2024, 3, 5)}})"#,
        ),
        (
            "Days",
            "#table(type table [Date = nullable date, Year = Int64.Type], {{#date(2024, 3, 5), 2024}})",
        ),
    ] {
        s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
    }
    s.execute("relationship.add", &json!({"from": "W[Day]", "to": "Days[Date]"}))
        .unwrap();
    let model = s.model.as_mut().unwrap();
    let relationship = Some(model.relationships[0].name.clone());
    model
        .table_mut("W")
        .and_then(|t| t.column_mut("Day"))
        .unwrap()
        .set_variations(&[bicraft_model::Variation {
            name: "Variation".into(),
            relationship,
            is_default: true,
            ..Default::default()
        }]);
    let limits = super::super::PreviewLimits {
        rows_per_visual: 10,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: 1_000,
        fallback_rows: 1_000,
        budget: std::time::Duration::from_secs(3600),
        now: 0.0,
        utc_offset: 0.0,
    };
    let mut st = s.preview.acquire(&s);
    let mut ctx = super::super::Ctx {
        s: &s,
        st: &mut st,
        model: s.model.as_ref().unwrap(),
        limits: &limits,
    };
    let mut eng = super::Engine::new(&mut ctx);
    let row = |eng: &super::Engine, t: &str| super::RowB::Row {
        table: eng.table_id(t).unwrap(),
        row: 0,
    };
    let (w, d) = (row(&eng, "W"), row(&eng, "Days"));
    let parse = |t: &str| bicraft_dax::parse_expression(t).0.unwrap();
    // both sides of a comparison, replaced in place
    let mut e = parse("1 = 1");
    let (true_, false_) = (V::Bool(true), V::Bool(false));
    for (lhs, rhs, in_days, want) in [
        ("W[Day]", "DATE(2024, 3, 5)", false, &true_),
        ("W[Day].[Year]", "2024", false, &true_),
        ("W[Day]", "2024", false, &false_),
        // a constant is matched as the column stores its texts, a row's value by `=`
        ("W[Word]", "\"Ωmega\"", false, &false_),
        ("W[Word]", "W[Other]", false, &true_),
        ("[Word]", "\"Ωmega\"", false, &false_),
        ("[Other]", "\"Ωmega\"", false, &true_),
        ("[Year]", "2024", true, &true_),
    ] {
        let bicraft_dax::ast::Expr::Binary { lhs: l, rhs: r, .. } = &mut e else {
            panic!("{e:?}");
        };
        (**l, **r) = (parse(lhs), parse(rhs));
        let (fc, vars) = (super::FCtx::default(), super::Env::new());
        let scope = super::Scope {
            fc: &fc,
            rc: std::slice::from_ref(if in_days { &d } else { &w }),
            env: &vars,
            depth: 0,
            mdepth: 0,
        };
        let got = eng.scalar(&e, &scope).ok();
        assert_eq!(format!("{got:?}"), format!("{:?}", Some(want)), "{lhs} = {rhs}");
    }
}

/// The evaluator takes an operator as the parser writes it, whatever its letters in the query.
#[test]
fn operators_of_letters_are_read_in_any_case() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Operators"}));
    for (test, want) in [
        ("2 in {1, 2}", true),
        ("3 In {1, 2}", false),
        ("not 3 IN {1, 2}", true),
    ] {
        let v = evaluate(&mut s, &format!("EVALUATE ROW(\"v\", {test})"), false).unwrap();
        assert_eq!(v["results"][0]["rows"][0]["[v]"], json!(want), "{test}: {v}");
    }
}

/// An identifier, a text or a number, asked for by `=`, `==` or `IN`, once its texts were read often enough to be
/// written out and once another question made the index of the values: the rows are the evaluator's.
#[test]
fn an_identifier_of_a_file_is_found_however_it_is_asked_for() {
    for culture in ["en-US", "fr-FR"] {
        let dir = crate::tempdir::TempDir::new("text-ids");
        // (numbers with others between them that no row has, some of them blank)
        let line = |i: u64| {
            let number = match i % 11 {
                0 => String::new(),
                _ => (7_000_000_000 + 3 * (i % 2_000)).to_string(),
            };
            match i % 7 {
                0 => format!("{i},{number},\n"),
                1 => format!("{i},{number},é{i}\n"),
                _ => format!("{i},{number},Id-{:05}\n", i % 900),
            }
        };
        let csv = dir.path().join("t.csv");
        let rows: String = (0..3_000).map(line).collect();
        std::fs::write(&csv, format!("N,Number,Key\n{rows}")).unwrap();
        let m = format!(
            "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\", Encoding = 65001]), \
             Headers = Table.PromoteHeaders(Source), \
             Typed = Table.TransformColumnTypes(Headers, {{{{\"N\", Int64.Type}}, {{\"Number\", Int64.Type}}, {{\"Key\", type text}}}}) in Typed",
            csv.to_string_lossy().replace('\\', "/")
        );
        let root = dir.path().to_string_lossy().into_owned();
        let file = dir.path().join("t.pbix").to_string_lossy().into_owned();
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Ids", "culture": culture}));
        run(
            &mut s,
            "table.import",
            json!({"name": "T", "m": m, "data_root": root.clone()}),
        );
        run(&mut s, "file.save_as", json!({"path": file, "data_root": root}));
        run(&mut s, "file.open", json!({"path": file}));
        let asked = [
            "T[Key] = \"id-00036\"",
            "T[Key] == \"ID-00036\"",
            "T[Key] IN {\"Id-00037\", \"É15\", \"none\"}",
            "T[Key] = \"É15\"",
            "T[Key] = \"\"",
            "T[Key] = \"id-0003\"",
            "T[Number] = 7000000303",
            "T[Number] == 7000000306",
            "T[Number] = 7000000304",
            "T[Number] = 7000000303.5",
            "T[Number] = 0",
            "T[Number] IN {7000000303, 7000000304, 7000000306, 12}",
            "T[Number] IN {7000000303, 0}",
            "T[Number] >= 7000000303 && T[Number] <= 7000000303",
        ];
        let rows = |s: &mut Session, storage: bool, what: &str| {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let q = format!(
                "EVALUATE SELECTCOLUMNS(CALCULATETABLE(T, {what}), \"n\", T[N], \"k\", T[Key]) ORDER BY [n]"
            );
            evaluate(s, &q, storage).unwrap()["results"][0]["rows"].clone()
        };
        let want: Vec<Value> = asked.iter().map(|w| rows(&mut s, false, w)).collect();
        assert!(want[0].as_array().unwrap().len() >= 2, "{}", want[0]);
        let by_scale = super::pred::told_by_a_scale();
        for turn in 0..3 {
            if turn == 1 {
                let d = {
                    let st = s.preview.lock();
                    let key = st.columns.iter().find(|((_, c), _)| c == "key");
                    key.and_then(|(_, d)| d.as_ref().ok().cloned()).unwrap()
                };
                d.values.decoded_often();
                rows(&mut s, true, asked[0]);
                assert!(d.values.texts_kept());
            }
            // (then the index is there)
            if turn == 2 {
                let q = "EVALUATE CALCULATETABLE(T, TREATAS({\"Id-00036\"}, T[Key]))";
                evaluate(&mut s, q, true).unwrap();
            }
            for (w, want) in asked.iter().zip(&want) {
                assert_eq!(&rows(&mut s, true, w), want, "{culture}, turn {turn}: {w}");
            }
        }
        assert!(super::pred::told_by_a_scale() > by_scale);
    }
}
