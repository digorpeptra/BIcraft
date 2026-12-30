//! Faults of the plan by blocks that a reader found and no draw had (G1038): each the smallest question that shows it, with the
//! answer that the page of its function gives, on data written here.

use serde_json::{Value, json};

use super::super::storage_tests::evaluate;
use super::tests::{by_blocks, by_blocks_shared};
use crate::Session;

fn model(tables: &[(&str, &str)]) -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Read"})).unwrap();
    for (name, m) in tables {
        s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
    }
    s
}

/// The rows of the answer of the plan, each its values in the order of its columns.
fn rows(s: &mut Session, q: &str) -> Result<Vec<Vec<Value>>, String> {
    let (got, why) = by_blocks(s, q);
    assert_eq!(why, None, "{q}");
    let got = got?;
    let t = &got["results"][0];
    let names: Vec<String> = t["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().or(c.as_str()).unwrap().to_owned())
        .collect();
    let of = |r: &Value| names.iter().map(|n| r[n].clone()).collect();
    Ok(t["rows"].as_array().unwrap().iter().map(of).collect())
}

/// Asks each question; the values wanted are those of the rows in order.
fn asked(s: &mut Session, all: &[(&str, Value)]) {
    let mut wrong = Vec::new();
    for (q, want) in all {
        let got = rows(s, q).map(|r| json!(r));
        let same = got.as_ref().is_ok_and(|g| alike(g, want));
        if !same {
            wrong.push(format!("{q}\n  want {want}\n  got  {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Whether two values are the same, a number however it is written.
fn alike(a: &Value, b: &Value) -> bool {
    match (a.as_array(), b.as_array(), a.as_f64(), b.as_f64()) {
        (Some(a), Some(b), ..) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b)),
        (_, _, Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

const PAIRS: &str = "#table(type table [k=Int64.Type, z=Int64.Type], {{1,2},{2,1},{3,3}})";

/// A row made in each row of another table is that row's: <https://learn.microsoft.com/dax/row-function-dax>.
#[test]
fn a_row_made_in_each_row_stays_with_it() {
    let mut s = model(&[("T", PAIRS)]);
    asked(
        &mut s,
        &[
            (
                "EVALUATE GENERATE(T, FILTER(ROW(\"a\", T[k]), [a] > 2)) ORDER BY T[k]",
                json!([[3, 3, 3]]),
            ),
            (
                "EVALUATE ADDCOLUMNS(T, \"r\", SUMX(FILTER(ROW(\"a\", T[k]), [a] > T[z]), [a])) ORDER BY T[k]",
                json!([[1, 2, null], [2, 1, 2], [3, 3, null]]),
            ),
            (
                "EVALUATE ADDCOLUMNS(T, \"r\", (T[k], T[z]) IN ROW(\"a\", T[z], \"b\", T[k])) ORDER BY T[k]",
                json!([[1, 2, false], [2, 1, false], [3, 3, true]]),
            ),
            (
                "EVALUATE ADDCOLUMNS(T, \"r\", IFERROR(SUMX(VAR e = IF(T[k] = 1, ERROR(\"x\"), 0) RETURN ROW(\"a\", T[k] + e), \
                 [a]), -1)) ORDER BY T[k]",
                json!([[1, 2, -1], [2, 1, 2], [3, 3, 3]]),
            ),
            (
                "EVALUATE SUMMARIZECOLUMNS(T[z], \"r\", SUMX(FILTER(ROW(\"a\", SUM(T[k])), [a] > 1), [a])) ORDER BY T[z]",
                json!([[1, 2], [3, 3]]),
            ),
        ],
    );
}

/// A condition on a column is `FILTER(ALL(column), condition)`: the column named in an iterator of its value is that of the
/// filter's row, not of a row around (<https://learn.microsoft.com/dax/calculate-function-dax>).
#[test]
fn a_filters_value_names_the_filters_own_column() {
    let mut s = model(&[
        (
            "T",
            "#table(type table [q=Int64.Type], {{1},{2},{2},{3},{7},{null}})",
        ),
        ("D", "#table(type table [k=Int64.Type], {{1},{2},{3}})"),
    ]);
    let kept = "MAXX(FILTER(ALL(D[k]), D[k] = T[q]), D[k])";
    for on in [
        format!("T[q] = {kept}"),
        format!("KEEPFILTERS(T[q] = {kept})"),
        format!("FILTER(ALL(T[q]), T[q] = {kept})"),
        "T[q] = SELECTEDVALUE(D[k], T[q])".to_owned(),
    ] {
        // (each value that D has equals itself, and the blank a blank; SELECTEDVALUE has several: every one)
        let all = if on.contains("SELECTED") { 6 } else { 5 };
        let q = format!("EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(T), {on}))");
        asked(&mut s, &[(&q, json!([[all]]))]);
        if !on.contains("KEEP") {
            let q = format!(
                "EVALUATE ADDCOLUMNS(FILTER(VALUES(T[q]), T[q] > 2), \"a\", CALCULATE(COUNTROWS(T), {on})) ORDER BY T[q]"
            );
            asked(&mut s, &[(&q, json!([[3, all], [7, all]]))]);
        }
    }
    // (in rows that have the column, it is theirs)
    asked(
        &mut s,
        &[
            (
                "EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(T), T[q] = MAXX(T, T[q])))",
                json!([[1]]),
            ),
            (
                "EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(T), T[q] < MAXX(FILTER(ALL(T[q]), T[q] < 7), T[q])))",
                json!([[4]]),
            ),
        ],
    );
}

/// A related column under a new name is a value: no filter of a row further out on that column is replaced by it.
#[test]
fn a_related_column_renamed_is_no_member() {
    let mut s = model(&[
        (
            "T",
            "#table(type table [k=Int64.Type, x=Int64.Type], {{1,10},{2,20},{3,40},{3,80}})",
        ),
        (
            "D",
            "#table(type table [k=Int64.Type, g=text], {{1,\"a\"},{2,\"a\"},{3,\"b\"}})",
        ),
    ]);
    s.execute("relationship.add", &json!({"from": "T[k]", "to": "D[k]"}))
        .unwrap();
    s.execute(
        "measure.add",
        &json!({"table": "T", "name": "M", "expression": "SUM(T[x])"}),
    )
    .unwrap();
    // (each group of D, and the rows of T it leads to: the pairs of other groups have none)
    asked(
        &mut s,
        &[(
            "EVALUATE ADDCOLUMNS(VALUES(D[g]), \"a\", \
             SUMX(DISTINCT(SELECTCOLUMNS(T, \"b\", RELATED(D[g]), \"c\", T[k])), [M])) ORDER BY D[g]",
            json!([["a", 30], ["b", 120]]),
        )],
    );
}

/// `RAND` is asked again for each row (`docs/formats/dax-functions.md`).
#[test]
fn a_random_number_is_another_in_each_row() {
    let list = "Table.FromList({1..200}, each {_}, type table [i=Int64.Type])";
    let mut s = model(&[("I", list)]);
    for x in [
        "COUNTROWS(DISTINCT(SELECTCOLUMNS(I, \"r\", RAND())))",
        "SUMX(I, IF(RAND() > 0.5, 1, 0))",
        "COUNTROWS(DISTINCT(SELECTCOLUMNS(FILTER(I, I[i] > 100), \"r\", I[i] * 0 + RAND())))",
    ] {
        let got = rows(&mut s, &format!("EVALUATE ROW(\"a\", {x})")).unwrap()[0][0].as_f64();
        assert!(
            got > Some(1.0) && (got < Some(200.0) || x.starts_with("COUNT")),
            "{x}: {got:?}"
        );
    }
}

/// Zero, however it is written, is the descending order (<https://learn.microsoft.com/dax/topn-function-dax>); without a key a
/// grouping of no row is one group, as in every way of evaluating.
#[test]
fn a_zero_is_an_order_and_no_key_is_a_group() {
    let list = "Table.FromList({1..12}, each {_}, type table [k=Int64.Type])";
    let mut s = model(&[("T", PAIRS), ("N", list)]);
    asked(
        &mut s,
        &[
            (
                "EVALUATE ROW(\"a\", SUMX(TOPN(1, T, T[k], 0.0), T[k]))",
                json!([[3]]),
            ),
            (
                "EVALUATE ROW(\"a\", SUMX(TOPN(1, T, T[k], 1.0), T[k]))",
                json!([[1]]),
            ),
            (
                "EVALUATE GROUPBY(FILTER(N, N[k] > 100), \"a\", SUMX(CURRENTGROUP(), N[k]))",
                json!([[null]]),
            ),
        ],
    );
}

/// Whole numbers are 64-bit integers (<https://learn.microsoft.com/power-bi/connect-data/desktop-data-types>): a group of several
/// cells, none of which adds up past 2^53, does not lose its last unit.
#[test]
fn a_group_of_several_cells_keeps_its_last_unit() {
    let big = "Table.FromList(List.Transform({1..24}, (r) => {Number.Mod(r, 12), 1125899906842624 + (if r = 1 then 1 else 0), 1}), \
               each _, type table [i=Int64.Type, a=Int64.Type, b=Int64.Type])";
    let mut s = model(&[("J", big)]);
    let q = "EVALUATE GROUPBY(ADDCOLUMNS(J, \"p\", MOD(J[i], 2)), [p], \"s\", SUMX(CURRENTGROUP(), J[a] * J[b])) ORDER BY [p]";
    let got = rows(&mut s, q).unwrap();
    // (twelve rows each)
    let all = 12 * 1_125_899_906_842_624i64;
    assert_eq!(got[0][1], json!(all));
    assert_eq!(got[1][1], json!(all + 1));
}

/// A number compared with a text is an error whatever was asked of the column before, by the engine as it is too.
#[test]
fn a_number_beside_a_text_is_an_error_after_any_question() {
    let m = "Table.FromList(List.Transform({1..300}, (r) => {if Number.Mod(r, 9) = 0 then null else Number.Mod(r * 31, 199) - 10}), \
             each _, type table [a=Int64.Type])";
    let mut s = model(&[("T", m), ("U", m)]);
    for (t, before) in [("T", "T[a] == 5"), ("U", "TREATAS({5, 0}, U[a])")] {
        let of = |x: &str| format!("EVALUATE ROW(\"a\", CALCULATE(COUNTROWS({t}), {x}))");
        rows(&mut s, &of(before)).unwrap();
        let q = of(&format!("{t}[a] == \"3\""));
        for got in [
            rows(&mut s, &q).map(|_| ()),
            evaluate(&mut s, &q, true).map(|_| ()),
        ] {
            let told = got.unwrap_err();
            assert!(
                told.contains("cannot compare a text value with a number"),
                "{q}: {told}"
            );
        }
    }
}

/// One `SUBSTITUTE` for each character taken out, as many as the parser lets one be in another.
#[test]
fn texts_changed_a_hundred_times_are_answered() {
    let mut s = model(&[("T", "#table(type table [s=text], {{\"a-b\"}, {\"c+d\"}, {null}})")]);
    for deep in [62, 63, 64, 100, 120] {
        let mut x = "T[s]".to_owned();
        for i in 0..deep {
            x = format!(
                "SUBSTITUTE({x}, \"{}\", \"\")",
                if i % 2 == 0 { "-" } else { "+" }
            );
        }
        let q = format!("EVALUATE ROW(\"a\", CONCATENATEX(T, {x}, \",\", T[s], DESC))");
        asked(&mut s, &[(&q, json!([["cd,ab,"]]))]);
    }
}

/// One value in one row, where the table has it several times (<https://learn.microsoft.com/dax/firstnonblank-function-dax>).
#[test]
fn the_first_value_that_is_there_is_one_row() {
    let mut s = model(&[("T", "#table(type table [v=Int64.Type], {{2},{1},{1},{null},{2}})")]);
    asked(
        &mut s,
        &[
            (
                "EVALUATE ROW(\"a\", FIRSTNONBLANK(SELECTCOLUMNS(T, \"c\", T[v]), 1))",
                json!([[null]]),
            ),
            (
                "EVALUATE ROW(\"a\", FIRSTNONBLANK(FILTER(SELECTCOLUMNS(T, \"c\", T[v]), [c] > 0), 1), \"b\", \
                 COUNTROWS(LASTNONBLANK(SELECTCOLUMNS(T, \"c\", T[v]), 1)))",
                json!([[1, 1]]),
            ),
        ],
    );
}

/// How a cell of a visual spells a text does not come from another cell.
#[test]
fn a_cell_keeps_its_own_spelling() {
    let mut s = model(&[(
        "B",
        "#table(type table [i=Int64.Type, g=text], {{1,\"p\"},{2,\"p\"},{3,\"q\"},{4,\"q\"}})",
    )]);
    for made in [
        "SELECTCOLUMNS(B, \"c\", {})",
        "ADDCOLUMNS(VALUES(B[i]), \"c\", {})",
    ] {
        let of = made.replace("{}", "IF(B[i] < 3, \"yes\", \"YES\")");
        let q =
            format!("EVALUATE SUMMARIZECOLUMNS(B[g], \"r\", CONCATENATEX({of}, [c], \",\")) ORDER BY B[g]");
        asked(&mut s, &[(&q, json!([["p", "yes,yes"], ["q", "YES,YES"]]))]);
    }
}

/// A list that has a text is one of texts, written out or held by a variable
/// (<https://learn.microsoft.com/dax/table-constructor>: one type a column).
#[test]
fn a_list_of_texts_and_numbers_is_one_of_texts() {
    let mut s = model(&[("T", "#table(type table [s=text], {{\"ab\"},{\"1b\"},{\"cd\"}})")]);
    asked(
        &mut s,
        &[
            (
                "EVALUATE ROW(\"a\", COUNTROWS(FILTER(ADDCOLUMNS(T, \"c\", LEFT(T[s], 1)), [c] IN {\"a\", 1})))",
                json!([[2]]),
            ),
            (
                "EVALUATE ROW(\"a\", VAR list = {\"a\", 1} RETURN COUNTROWS(FILTER(ADDCOLUMNS(T, \"c\", LEFT(T[s], 1)), [c] IN list)))",
                json!([[2]]),
            ),
        ],
    );
}

/// `IN` finds what `=` finds: a whole number that no double holds, and the decimal number nearest to it.
#[test]
fn a_large_whole_number_is_in_a_list_of_decimal_ones() {
    let mut s = model(&[(
        "L",
        "#table(type table [i=Int64.Type], {{9007199254740993}, {5}})",
    )]);
    asked(
        &mut s,
        &[(
            "EVALUATE ROW(\"a\", COUNTROWS(FILTER(L, L[i] IN SELECTCOLUMNS(L, \"a\", L[i] * 1.0))), \"b\", \
             COUNTROWS(FILTER(SELECTCOLUMNS(L, \"a\", L[i] * 1.0), [a] IN VALUES(L[i]))), \"c\", \
             COUNTROWS(FILTER(L, L[i] IN SELECTCOLUMNS(L, \"a\", L[i] - 1))))",
            json!([[2, 2, null]]),
        )],
    );
}

/// The three least amounts of the type are three amounts.
#[test]
fn the_least_amounts_do_not_tie() {
    let least = "VAR a = CURRENCY(-922337203685477) \
                 VAR t = {a - CURRENCY(0.5808), a - CURRENCY(0.5807), a - CURRENCY(0.5806)}";
    let q = |e: &str| format!("EVALUATE {least} RETURN ROW(\"n\", COUNTROWS({e}))");
    let (one, two) = (q("TOPN(1, t, [Value], ASC)"), q("TOPN(2, t, [Value], DESC)"));
    let mut s = model(&[("T", PAIRS)]);
    asked(&mut s, &[(&one, json!([[1]])), (&two, json!([[2]]))]);
}

/// A model of more groups than a word has bits: those that apply nothing take no answer away, one past the 64th applies.
#[test]
fn a_model_of_many_calculation_groups_is_answered() {
    let mut s = model(&[("T", PAIRS)]);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
    run(
        "measure.add",
        json!({"table": "T", "name": "N", "expression": "SUM(T[z])"}),
    );
    for g in 0..66 {
        let name = format!("G{g:02}");
        run("calculation_group.add", json!({"name": name}));
        run(
            "calculation_item.add",
            json!({"group": name, "name": "twice", "expression": "2 * SELECTEDMEASURE()"}),
        );
    }
    let under = |g: &str| format!("EVALUATE ROW(\"n\", CALCULATE([N], '{g}'[Name] = \"twice\"))");
    let (first, last) = (under("G00"), under("G65"));
    asked(
        &mut s,
        &[
            ("EVALUATE ROW(\"n\", [N])", json!([[6]])),
            (&first, json!([[12]])),
            (&last, json!([[12]])),
        ],
    );
}

/// The two figures of G959, by each way a person or a program asks: a query, a visual, its rows, its export.
mod figures_a_page_showed_wrong {
    use super::super::super::same_tests::run;
    use super::*;

    fn retail(as_of: &str) -> Session {
        let mut s = Session::new();
        let p = json!({"id": "retail", "lang": "en", "as_of": as_of});
        run(&mut s, "template.new", p);
        run(&mut s, "view.set_as_of", json!({"as_of": as_of}));
        run(&mut s, "page.add", json!({"display_name": "Case"}));
        s
    }

    fn add(s: &mut Session, fields: &[&str]) -> String {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let p = json!({"page": "Case", "visual_type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 600,
                       "fields": fields});
        run(s, "visual.add", p)["visual"].as_str().unwrap().to_owned()
    }

    fn shown(s: &mut Session, v: &str) -> Value {
        run(s, "visual.rows", json!({"page": "Case", "visual": v}))["data"].clone()
    }

    /// `DATESBETWEEN` over the first day of the month, a column of the calendar that is not its key, under a filter on one day.
    #[test]
    fn days_by_a_column_that_is_not_the_key_are_those_of_the_month() {
        let mut s = retail("2026-06-15");
        let between =
            "CALCULATE(COUNTROWS(Sales), DATESBETWEEN('Date'[MonthStart], BLANK(), MAX('Date'[MonthStart])))";
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": "Until", "expression": between}),
        );
        for day in ["2025-01-13", "2025-03-04", "2026-05-31"] {
            let [y, m, d]: [u32; 3] = day
                .split('-')
                .map(|x| x.parse().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            // (the sales until the end of the month, told by the dates alone)
            let right = rows(
                &mut s,
                &format!(
                    "EVALUATE SUMMARIZECOLUMNS(Store[Weight], \"a\", CALCULATE(COUNTROWS(Sales), \
                     FILTER(ALL('Date'), 'Date'[Date] < EDATE(DATE({y},{m},1), 1)))) ORDER BY Store[Weight]"
                ),
            )
            .unwrap();
            assert!(right.len() > 3, "{right:?}");
            let day_filter = format!("TREATAS({{DATE({y},{m},{d})}}, 'Date'[Date])");
            for e in [between, "[Until]"] {
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS(Store[Weight], {day_filter}, \"a\", {e}) ORDER BY Store[Weight]"
                );
                assert_eq!(rows(&mut s, &q).unwrap(), right, "{q}");
            }
            for row in &right {
                let q = format!(
                    "EVALUATE CALCULATETABLE(ROW(\"a\", [Until]), {day_filter}, Store[Weight] = {})",
                    row[0]
                );
                assert_eq!(rows(&mut s, &q).unwrap(), [[row[1].clone()]], "{q}");
            }
            let v = add(&mut s, &["Store[Weight]", "[Until]"]);
            let filter = json!({"page": "Case", "visual": v, "field": "'Date'[Date]", "in": [day]});
            run(&mut s, "visual.filter", filter);
            let plain = |r: &Value| {
                r.as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_f64().unwrap())
                    .collect::<Vec<_>>()
            };
            let mut of_visual: Vec<Vec<f64>> = shown(&mut s, &v)["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(plain)
                .collect();
            of_visual.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let right: Vec<Vec<f64>> = right.iter().map(|r| plain(&json!(r))).collect();
            assert_eq!(of_visual, right, "the visual, {day}");
            // (what a server gives its readers' pages, and a query asked of it by several)
            let snap = s.snapshot();
            let mut all = snap["report"]["pages"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|p| p["visuals"].as_array().unwrap());
            let on_page = all.find(|x| x["name"] == v.as_str()).unwrap()["data"]["rows"].clone();
            let mut on_page: Vec<Vec<f64>> = on_page.as_array().unwrap().iter().map(plain).collect();
            on_page.sort_by(|a, b| a[0].total_cmp(&b[0]));
            assert_eq!(on_page, right, "the page, {day}");
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Store[Weight], {day_filter}, \"a\", [Until]) ORDER BY Store[Weight]"
            );
            let shared = by_blocks_shared(&s, &q).unwrap();
            assert_eq!(shared["results"][0]["row_count"], right.len(), "{shared}");
            let dir = crate::tempdir::TempDir::new("figures-export");
            let out = dir.join("out.csv");
            run(
                &mut s,
                "visual.export_data",
                json!({"page": "Case", "visual": v, "out": out}),
            );
            let text = std::fs::read_to_string(&out).unwrap();
            let line = |l: &str| {
                l.split([',', ';'])
                    .map(|x| x.trim_matches('"').parse().unwrap())
                    .collect::<Vec<f64>>()
            };
            let mut exported: Vec<Vec<f64>> = text.lines().skip(1).map(line).collect();
            exported.sort_by(|a, b| a[0].total_cmp(&b[0]));
            assert_eq!(exported, right, "the export, {day}: {text}");
            run(&mut s, "visual.remove", json!({"page": "Case", "visual": v}));
        }
    }

    /// The format of a measure that reads `ISINSCOPE`, under a visual's top N: that of the value beside it.
    #[test]
    fn a_format_under_a_top_n_is_that_of_the_value_shown() {
        let mut s = retail("2026-06-15");
        let e = "IF(ISINSCOPE('Date'[MonthStart]), COUNTROWS(Sales))";
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": "Lines", "expression": e}),
        );
        let m = s
            .model
            .as_mut()
            .unwrap()
            .tables
            .iter_mut()
            .flat_map(|t| &mut t.measures);
        for m in m.filter(|m| m.name == "Lines") {
            let f = "IF(COUNTROWS(Sales) > 250, \"#,0.0 \"\"big\"\"\", \"0.00\")";
            m.extra
                .insert("formatStringDefinition".into(), json!({"expression": f}));
        }
        s.revision += 1;
        let v = add(&mut s, &["'Date'[MonthStart]", "[Lines]"]);
        let p =
            json!({"page": "Case", "visual": v, "field": "'Date'[MonthStart]", "top": 5, "by": "[Lines]"});
        run(&mut s, "visual.filter", p);
        let d = shown(&mut s, &v);
        let of = &d["formats"]["columns"][0];
        assert_eq!(of["c"], 1, "{d}");
        let mut met = [0, 0];
        for (row, format) in d["rows"]
            .as_array()
            .unwrap()
            .iter()
            .zip(of["rows"].as_array().unwrap())
        {
            let big = row[1].as_f64().unwrap() > 250.0;
            let format = &d["formats"]["texts"][format.as_u64().unwrap() as usize];
            assert_eq!(format, if big { "#,0.0 \"big\"" } else { "0.00" }, "{row}: {d}");
            met[usize::from(big)] += 1;
        }
        // (the fifth month ties with others)
        assert!(met[0] > 1 && met[1] == 4, "{met:?}");
    }
}
