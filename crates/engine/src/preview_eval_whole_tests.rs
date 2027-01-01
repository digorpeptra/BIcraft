//! Whole numbers past 2^53 stay whole (G286): identifiers of 17 to 19 digits that share their
//! nearest double, read, compared, looked up, added, sorted, filtered and shown, whichever way a
//! query is answered.
//!
//! Each list of queries runs to its end and prints all it finds wrong.
//!
//! `cargo test --release -p bicraft-engine whole_micro -- --ignored --nocapture` times queries over
//! columns of such numbers (`BICRAFT_MICRO_ROWS` sales, default 1 M): the best of five, cold.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::same_tests::{Few, all_answers, inject, run, session, steps, text};
use crate::Session;

/// The identifiers of the products "one", "two" and "three": one double for the three.
const A: i64 = 1_234_567_890_123_456_781;
const B: i64 = A + 1;
const C: i64 = A + 2;

/// Three products numbered [`A`], [`B`] and [`C`] that sold 10, 3,200 and nothing.
fn three() -> Few {
    let mut d = Few::new();
    for (id, name) in [(A, "one"), (B, "two"), (C, "three")] {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Name", text(name))]);
        // (its one-to-one partner: without one, `Prod` shows a blank row)
        d.row("Info", &[("Id", CellValue::Int(id))]);
    }
    for (id, n) in [(A, 10), (B, 200), (B, 3_000)] {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(id)), ("Qty", CellValue::Int(n))],
        );
    }
    d
}

/// Runs each query every way and compares its rows (a list of values per row, in the order of the
/// columns) with those given.
fn check(s: &mut Session, cases: &[(&str, Value)]) {
    let mut wrong = Vec::new();
    for (q, want) in cases {
        for (way, got) in all_answers(s, q) {
            let got = match got {
                Ok(v) => {
                    let columns: Vec<String> = v["results"][0]["columns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|c| c["name"].as_str().unwrap_or_default().to_string())
                        .collect();
                    let rows = v["results"][0]["rows"].as_array().cloned().unwrap_or_default();
                    let row = |r: &Value| columns.iter().map(|c| r[c].clone()).collect::<Vec<_>>();
                    json!(rows.iter().map(row).collect::<Vec<_>>())
                }
                Err(e) => json!(e),
            };
            if got != *want {
                wrong.push(format!("{q}\n  {way}: {got}\n  want {want}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} answers are wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn neighbouring_identifiers_have_their_own_totals() {
    check(
        &mut session(&three().0),
        &[
            (
                "EVALUATE ROW(\"x\", SUMX(VALUES(Prod[Id]), [Units]))",
                json!([[3_210]]),
            ),
            (
                "EVALUATE ROW(\"x\", SUMX(DISTINCT(Sales[Prod]), [Units]))",
                json!([[3_210]]),
            ),
            (
                "EVALUATE ROW(\"x\", MAXX(VALUES(Prod[Id]), [Units]))",
                json!([[3_200]]),
            ),
            (
                "EVALUATE ADDCOLUMNS(VALUES(Prod[Id]), \"n\", [Units]) ORDER BY Prod[Id]",
                json!([[A, 10], [B, 3_200], [C, null]]),
            ),
            (
                "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"n\", [Units]) ORDER BY Prod[Id]",
                json!([[A, 10], [B, 3_200]]),
            ),
            (
                "EVALUATE SUMMARIZE(Sales, Prod[Id], \"n\", SUM(Sales[Qty])) ORDER BY Prod[Id]",
                json!([[A, 10], [B, 3_200]]),
            ),
            (
                "EVALUATE GROUPBY(Sales, Sales[Prod], \"n\", SUMX(CURRENTGROUP(), Sales[Qty])) ORDER BY Sales[Prod]",
                json!([[A, 10], [B, 3_200]]),
            ),
        ],
    );
}

#[test]
fn an_identifier_in_a_filter_is_itself_alone() {
    let q = |filter: &str| format!("EVALUATE ROW(\"x\", CALCULATE([Units], {filter}))");
    let cases = [
        (format!("Prod[Id] = {B}"), json!(3_200)),
        (format!("Prod[Id] == {A}"), json!(10)),
        (format!("Prod[Id] <> {B}"), json!(10)),
        (format!("Prod[Id] > {A}"), json!(3_200)),
        (format!("Prod[Id] >= {B}"), json!(3_200)),
        (format!("Prod[Id] < {B}"), json!(10)),
        (format!("Prod[Id] <= {A}"), json!(10)),
        (format!("Prod[Id] IN {{{B}}}"), json!(3_200)),
        (format!("NOT Prod[Id] IN {{{B}, {C}}}"), json!(10)),
        (format!("Sales[Prod] = {B}"), json!(3_200)),
        (format!("Sales[Prod] > {A}"), json!(3_200)),
        (format!("TREATAS({{{B}}}, Prod[Id])"), json!(3_200)),
        (format!("TREATAS({{{A}, {C}}}, Sales[Prod])"), json!(10)),
        (
            "TREATAS(FILTER(VALUES(Prod[Id]), [Units] > 10), Sales[Prod])".into(),
            json!(3_200),
        ),
        (format!("FILTER(ALL(Prod[Id]), Prod[Id] = {B})"), json!(3_200)),
        (format!("FILTER(Prod, Prod[Id] = {A})"), json!(10)),
        (format!("FILTER(Sales, RELATED(Prod[Id]) = {A})"), json!(10)),
        (format!("FILTER(ALL(Prod), Prod[Id] = {A} + 1)"), json!(3_200)),
        (
            format!("KEEPFILTERS(Prod[Id] = {A} || Prod[Id] = {C})"),
            json!(10),
        ),
        (
            "FILTER(ALL(Prod[Id]), Prod[Id] < MAX(Sales[Prod]))".into(),
            json!(10),
        ),
    ]
    .map(|(f, v)| (q(&f), json!([[v]])));
    let cases: Vec<(&str, Value)> = cases.iter().map(|(q, v)| (q.as_str(), v.clone())).collect();
    check(&mut session(&three().0), &cases);
}

#[test]
fn identifiers_are_counted_and_looked_up_apart() {
    let one = |e: &str| format!("EVALUATE ROW(\"x\", {e})");
    let cases = [
        (one("DISTINCTCOUNT(Prod[Id])"), json!(3)),
        (
            one("COUNTROWS(DISTINCT(SELECTCOLUMNS(Sales, \"p\", Sales[Prod])))"),
            json!(2),
        ),
        (
            one("COUNTROWS(DISTINCT(SELECTCOLUMNS(Sales, \"p\", Sales[Prod] + 0)))"),
            json!(2),
        ),
        (
            one("COUNTROWS(EXCEPT(VALUES(Prod[Id]), VALUES(Sales[Prod])))"),
            json!(1),
        ),
        (
            one("COUNTROWS(INTERSECT(VALUES(Prod[Id]), VALUES(Sales[Prod])))"),
            json!(2),
        ),
        (
            one("COUNTROWS(DISTINCT(UNION(VALUES(Prod[Id]), VALUES(Sales[Prod]))))"),
            json!(3),
        ),
        (
            one(&format!("LOOKUPVALUE(Prod[Name], Prod[Id], {B})")),
            json!("two"),
        ),
        (one(&format!("CONTAINS(Sales, Sales[Prod], {C})")), json!(false)),
        (one(&format!("{C} IN VALUES(Sales[Prod])")), json!(false)),
        (
            one(&format!("CONTAINSROW(VALUES(Sales[Prod]), {B})")),
            json!(true),
        ),
        (
            one("CONCATENATEX(Sales, RELATED(Prod[Name]), \",\", Sales[Qty])"),
            json!("one,two,two"),
        ),
        (
            one("COUNTROWS(FILTER(Sales, Sales[Prod] = RELATED(Prod[Id])))"),
            json!(3),
        ),
        (
            one(
                "COUNTROWS(FILTER(CROSSJOIN(VALUES(Prod[Id]), VALUES(Sales[Prod])), Prod[Id] = Sales[Prod]))",
            ),
            json!(2),
        ),
    ]
    .map(|(q, v)| (q, json!([[v]])));
    let cases: Vec<(&str, Value)> = cases.iter().map(|(q, v)| (q.as_str(), v.clone())).collect();
    check(&mut session(&three().0), &cases);
}

#[test]
fn an_identifier_read_as_a_value_keeps_its_digits() {
    let of = |id: i64, e: &str| {
        format!(
            "EVALUATE CALCULATETABLE(ROW(\"x\", {e}), Prod[Name] = \"{}\")",
            if id == A { "one" } else { "two" }
        )
    };
    let switch = format!("SWITCH(SELECTEDVALUE(Prod[Id]), {A}, \"a\", {B}, \"b\", \"other\")");
    let is = format!("IF(MAX(Prod[Id]) = {A}, \"a\", \"other\")");
    let cases = [
        (of(B, &switch), json!("b")),
        (of(A, &switch), json!("a")),
        (of(B, &is), json!("other")),
        (of(B, "SELECTEDVALUE(Prod[Id])"), json!(B)),
        (of(A, "MIN(Prod[Id])"), json!(A)),
        (of(B, "MAXX(Prod, Prod[Id])"), json!(B)),
        (of(B, "VALUES(Prod[Id])"), json!(B)),
        (of(B, "MEDIAN(Prod[Id])"), json!(B)),
        (of(B, "VAR x = MAX(Prod[Id]) RETURN x"), json!(B)),
        (of(B, "COALESCE(BLANK(), MAX(Prod[Id]))"), json!(B)),
        (of(B, "MAX(Prod[Id]) & \"\""), json!(B.to_string())),
        (of(B, "\"n\" & SELECTEDVALUE(Prod[Id])"), json!(format!("n{B}"))),
        (of(B, "CONVERT(MAX(Prod[Id]), STRING)"), json!(B.to_string())),
        (of(B, "CONVERT(MAX(Prod[Id]), INTEGER)"), json!(B)),
        (
            of(B, "CONCATENATEX(VALUES(Prod[Id]), Prod[Id])"),
            json!(B.to_string()),
        ),
        (of(B, "FORMAT(MAX(Prod[Id]), \"0\")"), json!(B.to_string())),
        (
            of(B, "FORMAT(MAX(Prod[Id]), \"#,0\")"),
            json!("1,234,567,890,123,456,782"),
        ),
        (
            of(B, "FORMAT(MAX(Prod[Id]), \"General Number\")"),
            json!(B.to_string()),
        ),
        (of(B, "RIGHT(MAX(Prod[Id]), 3)"), json!("782")),
        (of(B, "LEN(MAX(Prod[Id]))"), json!(19)),
    ]
    .map(|(q, v)| (q, json!([[v]])));
    let cases: Vec<(&str, Value)> = cases.iter().map(|(q, v)| (q.as_str(), v.clone())).collect();
    check(&mut session(&three().0), &cases);
}

#[test]
fn identifiers_sort_by_their_last_digits() {
    let first = "EVALUATE TOPN(1, Prod, Prod[Id], DESC)";
    let mut s = session(&three().0);
    let rows = all_answers(&mut s, first);
    for (way, got) in rows {
        assert_eq!(
            got.unwrap()["results"][0]["rows"][0]["Prod[Name]"],
            "three",
            "{way}"
        );
    }
    check(
        &mut s,
        &[
            (
                "EVALUATE VALUES(Prod[Id]) ORDER BY Prod[Id] DESC",
                json!([[C], [B], [A]]),
            ),
            (
                "EVALUATE SELECTCOLUMNS(Prod, \"n\", Prod[Name], \"i\", Prod[Id] + 0) ORDER BY [i] DESC",
                json!([["three", C], ["two", B], ["one", A]]),
            ),
            (
                "EVALUATE ADDCOLUMNS(VALUES(Prod[Name]), \"r\", RANKX(ALL(Prod[Name]), CALCULATE(MAX(Prod[Id])))) ORDER BY [r]",
                json!([["three", 1], ["two", 2], ["one", 3]]),
            ),
            (
                "EVALUATE ADDCOLUMNS(VALUES(Prod[Id]), \"r\", RANKX(ALL(Prod[Id]), Prod[Id], , ASC, DENSE)) ORDER BY [r]",
                json!([[A, 1], [B, 2], [C, 3]]),
            ),
            (
                "EVALUATE ROW(\"x\", CONCATENATEX(Prod, Prod[Name], \",\", Prod[Id], DESC))",
                json!([["three,two,one"]]),
            ),
            (
                "EVALUATE ADDCOLUMNS(VALUES(Prod[Id]), \"p\", SELECTCOLUMNS(OFFSET(-1, ALL(Prod[Id]), ORDERBY(Prod[Id])), Prod[Id])) ORDER BY Prod[Id]",
                json!([[A, null], [B, A], [C, B]]),
            ),
        ],
    );
}

/// `+`, `-` and `*` of two whole numbers are whole, and of a whole and a decimal number decimal; a
/// division is decimal (<https://learn.microsoft.com/power-bi/connect-data/desktop-data-types>,
/// the implicit conversions of the arithmetic operators).
#[test]
fn arithmetic_on_identifiers_is_whole() {
    let one = |e: &str| format!("EVALUATE CALCULATETABLE(ROW(\"x\", {e}), Prod[Name] = \"two\")");
    let id = "MAX(Prod[Id])";
    let cases = [
        (one(&format!("{id} + 1")), json!(C)),
        (one(&format!("{id} - 1")), json!(A)),
        (one(&format!("1 + {id}")), json!(C)),
        (one(&format!("{id} - {A}")), json!(1)),
        (one(&format!("{A} - {id}")), json!(-1)),
        (one(&format!("{id} + BLANK()")), json!(B)),
        (one(&format!("-{id}")), json!(-B)),
        (one(&format!("ABS(-{id})")), json!(B)),
        (one(&format!("{id} * 3")), json!(B * 3)),
        (one(&format!("INT({id})")), json!(B)),
        (one(&format!("TRUNC({id})")), json!(B)),
        (one(&format!("ROUND({id}, 0)")), json!(B)),
        (one(&format!("MOD({id}, 1000)")), json!(782)),
        (one(&format!("QUOTIENT({id}, 1000)")), json!(B / 1000)),
        (one(&format!("MAX({id}, {A})")), json!(B)),
        (one(&format!("MIN({id}, {C})")), json!(B)),
        (one(&format!("{id} * 1.0")), json!(B as f64)),
        (one(&format!("DIVIDE({id}, 1)")), json!(B as f64)),
        (one(&format!("{id} / 1")), json!(B as f64)),
        // two numbers a double holds, whose product or sum it does not
        (
            one("3037000499 * 3037000499"),
            json!(3_037_000_499i64 * 3_037_000_499),
        ),
        (one("9007199254740991 + 2"), json!(9_007_199_254_740_993i64)),
        (one("9007199254740991 + 2.0"), json!(9_007_199_254_740_992f64)),
        (
            one("SWITCH(2, 1, 5, 2, 3037000499, 7) * 3037000499"),
            json!(3_037_000_499i64 * 3_037_000_499),
        ),
        (
            one("SWITCH(2, 1, 5.0, 2, 3037000499, 7) * 3037000499"),
            json!((3_037_000_499i64 * 3_037_000_499) as f64),
        ),
        (
            one("SUMX({1, 2}, [Value] * 1000000000 * 1000000000 + 1)"),
            json!(3_000_000_000_000_000_002i64),
        ),
    ]
    .map(|(q, v)| (q, json!([[v]])));
    let cases: Vec<(&str, Value)> = cases.iter().map(|(q, v)| (q.as_str(), v.clone())).collect();
    check(&mut session(&three().0), &cases);
}

/// A variable is of its definition's type: a product or a sum of whole numbers through variables is
/// whole however large, and a decimal one is decimal, whatever its value.
#[test]
fn arithmetic_on_a_variable_has_the_type_of_its_definition() {
    let r = 3_037_000_499i64;
    let square = json!(r * r);
    let decimal = json!((r * r) as f64);
    let one = |e: &str| format!("EVALUATE ROW(\"x\", {e})");
    let measured = |e: &str| format!("DEFINE MEASURE Sales[m] = {e} EVALUATE ROW(\"x\", [m])");
    let e = |def: &str, body: &str| format!("VAR a = {def} RETURN {body}");
    let units = "CALCULATE([Units], Prod[Name] = \"one\")";
    let mut cases = Vec::new();
    for q in [&one as &dyn Fn(&str) -> String, &measured] {
        cases.extend([
            (q(&e(&r.to_string(), "a * a")), square.clone()),
            (q(&e(&format!("{r}.0"), "a * a")), decimal.clone()),
            (q(&e(&format!("{r} * 1.0"), &format!("a * {r}"))), decimal.clone()),
            (
                q(&e(units, "a * 100000000 * 1000000001")),
                json!(1_000_000_001_000_000_000i64),
            ),
            (
                q(&e(units, "a * 100000000 * 1000000001 + 1")),
                json!(1_000_000_001_000_000_001i64),
            ),
            (q(&e(&r.to_string(), "VAR b = a RETURN b * a")), square.clone()),
            // an inner variable of the same name is another one
            (
                q(&e(
                    &r.to_string(),
                    &format!("(VAR a = {r}.0 RETURN a * a) - a * a"),
                )),
                json!((r * r) as f64 - (r * r) as f64),
            ),
            (
                q(&e(&r.to_string(), &format!("(VAR a = {r}.0 RETURN a * a)"))),
                decimal.clone(),
            ),
            (
                q(&e("9007199254740991", "a + 2")),
                json!(9_007_199_254_740_993i64),
            ),
            (
                q(&format!(
                    "SUMX(FILTER(ALL(Prod), VAR x = Prod[Id] - {A} + {r} RETURN MOD(x * {r}, 10) = {}), 1)",
                    r * r % 10
                )),
                json!(1),
            ),
        ]);
    }
    cases.push((
        format!("DEFINE VAR a = {r} EVALUATE ROW(\"x\", a * a)"),
        square.clone(),
    ));
    let cases: Vec<(&str, Value)> = cases.iter().map(|(q, v)| (q.as_str(), json!([[v]]))).collect();
    check(&mut session(&three().0), &cases);
}

#[test]
fn a_series_of_identifiers_counts_each_one() {
    let max = i64::MAX;
    let cases = [
        (format!("{A}, {C}"), json!([[A], [B], [C]])),
        (format!("{A}, {C}, 2"), json!([[A], [C]])),
        (format!("-{B}, 1 - {B}"), json!([[-B], [1 - B]])),
        (format!("{C}, {A}"), json!([])),
        (format!("{max} - 1, {max}"), json!([[max - 1], [max]])),
    ]
    .map(|(a, v)| (format!("EVALUATE GENERATESERIES({a})"), v));
    let cases: Vec<(&str, Value)> = cases.iter().map(|(q, v)| (q.as_str(), v.clone())).collect();
    check(&mut session(&three().0), &cases);
}

/// A sum of whole numbers is whole, whatever its size, in every way of adding.
#[test]
fn sums_of_whole_numbers_keep_their_last_digits() {
    let mut d = three();
    for n in [9_007_199_254_740_993, 9_007_199_254_740_993, 1] {
        d.row(
            "Sales",
            &[
                ("Prod", CellValue::Int(C)),
                ("Qty", CellValue::Int(n)),
                ("Tag", text("x")),
            ],
        );
    }
    let all = 2 * 9_007_199_254_740_993i64 + 1;
    check(
        &mut session(&d.0),
        &[
            ("EVALUATE ROW(\"x\", [Units])", json!([[all + 3_210]])),
            (
                "EVALUATE ROW(\"x\", SUMX(Sales, Sales[Qty]))",
                json!([[all + 3_210]]),
            ),
            (
                "EVALUATE ROW(\"x\", SUMX(Sales, Sales[Qty] + 1))",
                json!([[all + 3_216]]),
            ),
            (
                "EVALUATE ROW(\"x\", SUMX(VALUES(Prod[Name]), [Units]))",
                json!([[all + 3_210]]),
            ),
            (
                "EVALUATE ROW(\"x\", CALCULATE([Units], Sales[Tag] = \"x\"))",
                json!([[all]]),
            ),
            (
                "EVALUATE ROW(\"x\", SUMX(FILTER(Sales, Sales[Tag] = \"x\"), Sales[Qty]))",
                json!([[all]]),
            ),
            (
                "EVALUATE ROW(\"x\", SUMX(Sales, IF(Sales[Tag] = \"x\", Sales[Qty])))",
                json!([[all]]),
            ),
            (
                "EVALUATE ROW(\"x\", CALCULATE([Units], ALL(Sales)) - 1)",
                json!([[all + 3_209]]),
            ),
            (
                "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"n\", [Units]) ORDER BY Prod[Name]",
                json!([["one", 10], ["three", all], ["two", 3_200]]),
            ),
            (
                "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"n\", [Units] - 1) ORDER BY [n] DESC",
                json!([["three", all - 1], ["two", 3_199], ["one", 9]]),
            ),
            (
                "EVALUATE TOPN(1, SUMMARIZECOLUMNS(Prod[Name], \"n\", [Units]), [n], DESC)",
                json!([["three", all]]),
            ),
            ("EVALUATE ROW(\"x\", SUM(Prod[Id]))", json!([[A + B + C]])),
        ],
    );
}

/// The rows of a table iterated in every cell at once (G238) add and rank whole numbers past 2^53 as
/// such: two totals of one double have their own ranks, and their sum its last digit.
#[test]
fn rows_iterated_in_the_cells_keep_the_last_digits() {
    let big = 9_007_199_254_740_992i64;
    let mut d = Few::new();
    for (id, cat, n) in [(1, "k", big), (2, "k", big + 1), (3, "k", 2), (4, "l", 5)] {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Cat", text(cat))]);
        d.row("Info", &[("Id", CellValue::Int(id))]);
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(id)), ("Qty", CellValue::Int(n))],
        );
    }
    let mut s = session(&d.0);
    check(
        &mut s,
        &[
            (
                "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"x\", SUMX(VALUES(Prod[Id]), [Units])) ORDER BY Prod[Cat]",
                json!([["k", 2 * big + 3], ["l", 5]]),
            ),
            (
                "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", RANKX(ALL(Prod[Id]), [Units])) ORDER BY Prod[Id]",
                json!([[1, 2], [2, 1], [3, 4], [4, 3]]),
            ),
            (
                "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", RANKX(ALLSELECTED(Prod[Id]), [Units] + 0)) ORDER BY Prod[Id]",
                json!([[1, 2], [2, 1], [3, 4], [4, 3]]),
            ),
        ],
    );
}

/// A report on [`three`]: each visual's field list and filter, and the rows it shows.
fn shown(fields: &[&str], kind: &str, filter: Option<Value>, sort: Option<Value>) -> (Session, Value, Value) {
    let d = three();
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
    let fields: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let add = json!({"page": page, "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
    let v = run(&mut s, "visual.add", add)["visual"].clone();
    for (id, p) in [("visual.filter", filter), ("visual.set_sort", sort)] {
        if let Some(mut p) = p {
            p["page"] = page.clone();
            p["visual"] = v.clone();
            run(&mut s, id, p);
        }
    }
    inject(&s, &d.0);
    (s, page, v)
}

#[test]
fn visuals_filter_and_sort_identifiers_apart() {
    let mut wrong = Vec::new();
    let desc = json!({"field": "Prod[Id]", "direction": "desc"});
    for (fields, kind, filter, sort, want) in [
        (
            vec!["Prod[Id]", "[Units]"],
            "tableEx",
            None,
            None,
            json!([[A, 10], [B, 3_200]]),
        ),
        (vec!["Prod[Id]"], "listSlicer", None, None, json!([[A], [B], [C]])),
        (
            vec!["Prod[Name]", "Prod[Id]"],
            "tableEx",
            None,
            Some(desc.clone()),
            json!([["three", C], ["two", B], ["one", A]]),
        ),
        (
            vec!["Prod[Name]", "[Units]"],
            "tableEx",
            Some(json!({"field": "Prod[Id]", "in": [B]})),
            None,
            json!([["two", 3_200]]),
        ),
        (
            vec!["Prod[Name]", "[Units]"],
            "tableEx",
            Some(json!({"field": "Prod[Id]", "op": "<", "value": B})),
            None,
            json!([["one", 10]]),
        ),
        (
            vec!["Prod[Name]", "Prod[Id]"],
            "tableEx",
            Some(json!({"field": "Prod[Id]", "op": ">", "value": A})),
            Some(desc),
            json!([["three", C], ["two", B]]),
        ),
        (
            vec!["Prod[Name]", "Max(Prod[Id])"],
            "tableEx",
            None,
            None,
            json!([["one", A], ["three", C], ["two", B]]),
        ),
    ] {
        let (mut s, page, v) = shown(&fields, kind, filter.clone(), sort);
        for storage in [false, true] {
            super::set_storage_engine(storage);
            run(&mut s, "dax.clear_cache", json!({}));
            let got = run(&mut s, "visual.rows", json!({"page": page, "visual": v}));
            super::set_storage_engine(true);
            if got["data"]["rows"] != want {
                wrong.push(format!(
                    "{fields:?} {filter:?} storage {storage}: {} want {want}",
                    got["data"]
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The click on a slicer's item keeps that item's rows, and a second click takes it off.
#[test]
fn a_slicer_click_selects_one_identifier() {
    let (mut s, page, slicer) = shown(&["Prod[Id]"], "listSlicer", None, None);
    let fields = json!([{"role": "Values", "field": "Prod[Name]"}, {"role": "Values", "field": "[Units]"}]);
    let table = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 200, "width": 300, "height": 200, "fields": fields}),
    )["visual"]
        .clone();
    inject(&s, &three().0);
    let rows = |s: &mut Session| {
        run(s, "visual.rows", json!({"page": page, "visual": table}))["data"]["rows"].clone()
    };
    let click = json!({"page": page, "visual": slicer, "action": "slicer_toggle", "value": B});
    run(&mut s, "view.interact", click.clone());
    assert_eq!(rows(&mut s), json!([["two", 3_200]]));
    let other = json!({"page": page, "visual": slicer, "action": "slicer_toggle", "value": A});
    run(&mut s, "view.interact", other);
    assert_eq!(rows(&mut s), json!([["one", 10]]));
}

#[test]
fn an_exported_identifier_keeps_its_digits() {
    let dir = crate::tempdir::TempDir::new("whole-export");
    let (mut s, page, v) = shown(
        &["Prod[Name]", "Prod[Id]", "Max(Prod[Id])"],
        "tableEx",
        None,
        None,
    );
    let path = dir.join("ids.csv");
    run(
        &mut s,
        "visual.export_data",
        json!({"page": page, "visual": v, "out": path}),
    );
    let csv = std::fs::read_to_string(&path).unwrap();
    for id in [A, B, C] {
        assert_eq!(csv.matches(&id.to_string()).count(), 2, "{csv}");
    }
}

/// An export of more combinations than the general evaluator takes is read a row at a time, by an
/// evaluator of its own ([`super::super::Ir`]): the same sums, products and extremes.
#[test]
fn an_export_read_a_row_at_a_time_adds_whole_numbers() {
    let dir = crate::tempdir::TempDir::new("whole-rows");
    let (mut s, page, _) = shown(&["Sales[Prod]"], "listSlicer", None, None);
    let measures = [
        ("Ids", "SUM(Sales[Prod])", json!([A, 2 * B])),
        ("Last", "MAX(Sales[Prod])", json!([A, B])),
        ("Next", "MAXX(Sales, Sales[Prod] + 1)", json!([B, C])),
        ("Added", "SUMX(Sales, Sales[Prod] - 1)", json!([A - 1, 2 * A])),
        (
            "Apart",
            "SUMX(Sales, Sales[Prod] - 1234567890123456780)",
            json!([1, 4]),
        ),
        ("Less", "MIN([Last], 1234567890123456781)", json!([A, A])),
        ("Back", "-[Last]", json!([-A, -B])),
        (
            "Wide",
            "[Units] * 1000000000000 * 1000",
            json!([10_000_000_000_000_000i64, 3_200_000_000_000_000_000i64]),
        ),
        ("Real", "[Last] * 1.0", json!([A as f64, B as f64])),
        ("One", "IF([Last] = 1234567890123456782, 1, 0)", json!([0, 1])),
    ];
    let mut fields = vec![json!({"role": "Values", "field": "Sales[Prod]"})];
    for (name, dax, _) in &measures {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        );
        fields.push(json!({"role": "Values", "field": format!("[{name}]")}));
    }
    let add = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 200, "width": 300, "height": 200, "fields": fields});
    let v = run(&mut s, "visual.add", add)["visual"].clone();
    inject(&s, &three().0);
    for (cap, way) in [(None, "general"), (Some(1), "a row at a time")] {
        super::set_candidates_cap(cap);
        let path = dir.join(format!("{}.csv", cap.unwrap_or(0)));
        let done = s.execute(
            "visual.export_data",
            &json!({"page": page, "visual": v, "out": path}),
        );
        super::set_candidates_cap(None);
        done.unwrap_or_else(|e| panic!("{way}: {e}"));
        let csv = std::fs::read_to_string(&path).unwrap();
        let rows: Vec<Vec<&str>> = csv.lines().skip(1).map(|l| l.split(',').collect()).collect();
        let mut wrong = Vec::new();
        for (r, id) in [A, B].iter().enumerate() {
            assert_eq!(rows[r][0], id.to_string(), "{way}: {csv}");
            for (c, (name, _, want)) in measures.iter().enumerate() {
                let got: Value = serde_json::from_str(rows[r][c + 1]).unwrap();
                if got != want[r] {
                    wrong.push(format!("{way} [{name}] row {r}: {got}, want {}", want[r]));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}

/// The products of a column by a whole number and by a decimal one are two sums: one kept does not answer the other.
#[test]
fn a_kept_sum_of_whole_products_is_not_that_of_decimal_ones() {
    let q = 3_002_399_751_580_331i64; // three times it is 2^53 + 1
    let mut d = Few::new();
    for id in 1..=3 {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Cat", text("k"))]);
        d.row("Info", &[("Id", CellValue::Int(id))]);
    }
    for i in 0..400 {
        let n = if i == 0 { q } else { 0 };
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(1 + i % 3)), ("Qty", CellValue::Int(n))],
        );
    }
    let (whole, decimal) = (json!(3 * q), json!((3 * q) as f64));
    let upto = |by: &str| {
        format!("CALCULATE(SUMX(Sales, Sales[Qty] * {by}), FILTER(ALL(Prod[Id]), Prod[Id] <= MAX(Prod[Id])))")
    };
    let running = format!(
        "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", {}, \"y\", {}) ORDER BY Prod[Id]",
        upto("3"),
        upto("3.0")
    );
    let grouped = "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"x\", SUMX(Sales, Sales[Qty] * 3), \
                   \"y\", SUMX(Sales, Sales[Qty] * 3.0))";
    check(
        &mut session(&d.0),
        &[
            (grouped, json!([["k", whole, decimal]])),
            (
                running.as_str(),
                json!([[1, whole, decimal], [2, whole, decimal], [3, whole, decimal]]),
            ),
        ],
    );
}

/// Time per query over identifiers of 19 digits and quantities whose sums pass 2^53 (see the
/// module's notes).
#[test]
#[ignore = "micro-bench: cargo test --release -p bicraft-engine whole_micro -- --ignored --nocapture"]
fn whole_micro() {
    let rows = super::storage_tests::env_rows("BICRAFT_MICRO_ROWS", 1_000_000);
    let products = 20_000;
    let mut d = Few::new();
    d.0.seg = 65_536;
    for k in 0..products {
        let id = CellValue::Int(A + k);
        d.row("Prod", &[("Id", id), ("Name", text(format!("p{}", k % 500)))]);
    }
    for k in 0..rows as i64 {
        let id = CellValue::Int(A + k.wrapping_mul(7_919) % products);
        // (a million of them add up to just under 2^63)
        let n = CellValue::Int(9_007_199_254_000 + k % 1_000);
        d.row("Sales", &[("Prod", id), ("Qty", n)]);
    }
    let mut s = session(&d.0);
    for (what, q) in [
        ("sum", "EVALUATE ROW(\"x\", [Units])".to_string()),
        (
            "sum by name",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"n\", [Units])".to_string(),
        ),
        (
            "sum by id",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"n\", [Units])".to_string(),
        ),
        (
            "top by sum",
            "EVALUATE TOPN(10, SUMMARIZECOLUMNS(Prod[Id], \"n\", [Units]), [n], DESC)".to_string(),
        ),
        (
            "largest id",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"n\", MAX(Sales[Prod]))".to_string(),
        ),
        (
            "sorted ids",
            "EVALUATE VALUES(Prod[Id]) ORDER BY Prod[Id] DESC".to_string(),
        ),
        (
            "rank",
            "EVALUATE ADDCOLUMNS(VALUES(Prod[Name]), \"r\", RANKX(ALL(Prod[Name]), [Units]))".to_string(),
        ),
        (
            "sum of rows",
            "EVALUATE ROW(\"x\", SUMX(Sales, Sales[Qty] + 1))".to_string(),
        ),
        (
            "one id",
            format!("EVALUATE ROW(\"x\", CALCULATE([Units], Prod[Id] = {}))", A + 77),
        ),
    ] {
        let ms = super::storage_tests::median_ms_with(&mut s, &q, true, 5, true).unwrap();
        println!("{what:<12} {ms:>9.2} ms");
    }
}
