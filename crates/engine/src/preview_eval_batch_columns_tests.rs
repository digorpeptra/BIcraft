//! Members, averages, medians and counts of values under filters on two and three columns together, by the plan by blocks and by
//! the general evaluator: conditions joined by "or", combinations given, beside other relationships, other directions and
//! roles; and whole numbers past what a double holds, added up in every way there is.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others (`preview_eval_batch_tests.rs`).

use super::super::same_tests::{Draw, agree, literal, reference, session, several, text_literal, wider};
use super::super::same_tests::{EXACT, view_as_reader};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::coverage_tests::model as coverage;
use super::tests::{Family, by_blocks, compared, value};
use crate::Session;

/// The columns of one table that a filter is on together, each with whether it holds texts.
const TOGETHER: &[&[(&str, bool)]] = &[
    &[("Sales[Qty]", false), ("Sales[Tag]", true)],
    &[("Sales[Qty]", false), ("Sales[Tag]", true)],
    &[("Sales[Prod]", false), ("Sales[Tag]", true)],
    &[
        ("Sales[Qty]", false),
        ("Sales[Tag]", true),
        ("Sales[Weight]", false),
    ],
    &[
        ("Sales[Prod]", false),
        ("Sales[Qty]", false),
        ("Sales[Tag]", true),
    ],
    &[("Prod[Id]", false), ("Prod[Name]", true)],
    &[("Prod[Name]", true), ("Prod[Cat]", true), ("Prod[Price]", false)],
    &[("Cal[Year]", false), ("Cal[Month]", false)],
    &[("Cat[Key]", true), ("Cat[Name]", true)],
];

/// A filter on several columns of a table, and one of these.
fn together(r: &mut Draw) -> (String, &'static str) {
    let cols = *r.pick::<&[(&str, bool)]>(TOGETHER);
    let own = r.pick::<(&str, bool)>(cols).0;
    let names: Vec<&str> = cols.iter().map(|c| c.0).collect();
    let names = names.join(", ");
    let mut test = String::new();
    for (i, (c, texts)) in cols.iter().enumerate() {
        if i > 0 {
            test.push_str(r.pick::<&str>(&[" || ", " || ", " && "]));
        }
        let of = match (*texts, *c) {
            (true, _) => text_literal(r),
            (_, "Cal[Year]") => "2024".into(),
            (_, "Cal[Month]") => (1 + r.below(12)).to_string(),
            _ => literal(r),
        };
        let op = r.pick::<&str>(&["=", "<>", "<=", ">", ">="]);
        test.push_str(&format!("{c} {op} {of}"));
    }
    let table = own.split('[').next().unwrap_or_default();
    let filter = match r.below(8) {
        0 => format!("FILTER(SUMMARIZE({table}, {names}), {test})"),
        1 => format!("KEEPFILTERS(FILTER(ALL({names}), {test}))"),
        2 => format!("FILTER(ALL({table}), {test})"),
        3 => format!("FILTER({table}, {test})"),
        4 => format!("TREATAS(TOPN({}, ALL({names}), {own}), {names})", 2 + r.below(9)),
        5 => test,
        _ => format!("FILTER(ALL({names}), {test})"),
    };
    (filter, own)
}

/// What is made of the members of a column, or of the values it has.
fn of_members(r: &mut Draw, own: &str) -> String {
    let c = match r.chance(65) {
        true => own.to_string(),
        false => r.group().to_string(),
    };
    let v = value(r);
    let v = match r.below(6) {
        0 => format!("CALCULATE({v}, KEEPFILTERS(Sales[Qty] > {}))", r.below(4)),
        1 => format!("CALCULATE({v}, ALL({}))", r.group()),
        2 => format!("DIVIDE(CALCULATE({v}), CALCULATE(COUNTROWS(Sales)))"),
        _ => format!("CALCULATE({v})"),
    };
    let of = r.pick::<&str>(&["VALUES", "VALUES", "DISTINCT"]);
    let fold = r.pick::<&str>(&[
        "SUMX", "AVERAGEX", "AVERAGEX", "MEDIANX", "MINX", "MAXX", "COUNTX",
    ]);
    match r.below(12) {
        0 => format!("COUNTROWS(FILTER({of}({c}), {v} > {}))", r.below(5)),
        1 => format!("COUNTROWS(FILTER({of}({c}), NOT ISBLANK({v})))"),
        2 => format!("SUMX(TOPN({}, {of}({c}), {v}, DESC), {v})", 1 + r.below(4)),
        3 => format!("PERCENTILEX.INC({of}({c}), {v}, 0.{})", 1 + r.below(9)),
        4 => format!("COUNTROWS({of}({c}))"),
        5 => {
            let agg = r.pick::<&str>(&["AVERAGE", "MEDIAN", "DISTINCTCOUNT", "DISTINCTCOUNTNOBLANK"]);
            let x = r.pick::<&str>(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]", "Prod[Price]"]);
            format!("{agg}({x})")
        }
        6 => {
            let other = r.group();
            format!("SUMX({of}({other}), CALCULATE({fold}({of}({c}), {v})))")
        }
        7 => format!("SUMX(ADDCOLUMNS({of}({c}), \"@v\", {v}), [@v])"),
        _ => format!("{fold}({of}({c}), {v})"),
    }
}

fn several_columns(r: &mut Draw) -> String {
    let (filter, own) = together(r);
    let mut filters = filter;
    if r.chance(25) {
        filters = format!("{filters}, {}", together(r).0);
    }
    if r.chance(45) {
        let mut others = vec![
            "CROSSFILTER(Sales[Prod], Prod[Id], BOTH)",
            "CROSSFILTER(Sales[Prod], Prod[Id], NONE)",
            "CROSSFILTER(Prod[Cat], Cat[Key], BOTH)",
        ];
        if r.ships() {
            others.extend(["USERELATIONSHIP(Sales[Ship], Cal[Date])"; 3]);
        }
        filters = format!("{filters}, {}", r.pick::<&str>(&others));
    }
    let x = of_members(r, own);
    let g = r.group();
    let k = r.group();
    let both = if g == k {
        g.to_string()
    } else {
        format!("{g}, {k}")
    };
    match r.below(8) {
        0 => format!("EVALUATE ROW(\"a\", CALCULATE({x}, {filters}))"),
        1 => format!("EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x})), {filters})"),
        2 => format!("EVALUATE SUMMARIZECOLUMNS({both}, \"a\", CALCULATE({x}, {filters}))"),
        3 => format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS({g}, \"a\", {x}), {filters})"),
        4 => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"a\", CALCULATE({x}, {filters}), \"b\", {x})"),
        _ => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x}, {filters}))"),
    }
}

const DRAWN: &[Family] = &[("columns", several_columns)];

#[test]
fn filters_on_several_columns_answer_as_the_general_evaluator() {
    compared(wider, DRAWN);
}

#[test]
fn filters_on_several_columns_where_rows_lead_to_several_members() {
    compared(|r| several(r, false), DRAWN);
}

#[test]
fn filters_on_several_columns_under_roles() {
    compared(|r| several(r, true), DRAWN);
}

/// A member that the filters around do not list gives nothing, though its own filter would show it rows: as a filter it
/// replaces its column in a filter on several (`CALCULATE` replaces the filters on the columns it sets,
/// <https://learn.microsoft.com/dax/calculate-function-dax>).
#[test]
fn a_member_out_of_a_filter_on_several_columns_is_not_among_the_values() {
    let mut s = session(&coverage(&mut Rng(679_244_066)));
    let or = "FILTER(ALL(Sales[Qty], Sales[Tag]), Sales[Qty] <= 2.0 || Sales[Tag] = \"01\")";
    let given = "TREATAS({(1, \"01\"), (2, \"x\")}, Sales[Qty], Sales[Tag])";
    let lines = "CALCULATE(COUNTROWS(Sales))";
    for filter in [or, given] {
        for x in [
            format!("SUMX(VALUES(Sales[Tag]), {lines})"),
            format!("AVERAGEX(VALUES(Sales[Tag]), {lines})"),
            format!("COUNTROWS(FILTER(VALUES(Sales[Tag]), {lines} > 0))"),
            format!("COUNTX(VALUES(Sales[Qty]), {lines})"),
        ] {
            for q in [
                format!("EVALUATE ADDCOLUMNS(VALUES(Cat[Key]), \"a\", CALCULATE({x}, {filter}))"),
                format!("EVALUATE SUMMARIZECOLUMNS(Cat[Key], {filter}, \"a\", {x})"),
            ] {
                let (got, why) = by_blocks(&mut s, &q);
                assert_eq!(why, None, "{q}");
                assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}\n{got:?}");
            }
        }
    }
}

/// The first value by the general evaluator, the engine as it is and the plan.
fn each_way(s: &mut Session, q: &str) -> [Result<serde_json::Value, String>; 3] {
    let (plan, why) = by_blocks(s, q);
    assert_eq!(why, None, "{q}");
    [reference(s, q), evaluate(s, q, true), plan]
        .map(|a| a.map(|v| v["results"][0]["rows"][0]["[a]"].clone()))
}

/// Twelve whole numbers whose sums are past 2^53, asked by every way there is to add them up: the integer type holds 19
/// digits (<https://learn.microsoft.com/power-bi/connect-data/desktop-data-types>).
#[test]
fn whole_numbers_past_2_53_are_exact_by_every_way() {
    const N: i64 = 8_999_999_999_999_999;
    let mut s = Session::new();
    s.execute("model.new", &serde_json::json!({"name": "Wholes"}))
        .unwrap();
    let rows: Vec<String> = (0..12)
        .map(|i| format!("{{{N}, \"{}\", {}}}", ["a", "b", "c"][i % 3], i / 4))
        .collect();
    let m = format!(
        "#table(type table [n = Int64.Type, t = text, k = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    s.execute("table.import", &serde_json::json!({"name": "T", "m": m}))
        .unwrap();
    let all = 12 * N;
    let grouped = |x: &str| {
        format!(
            "SUMX(GROUPBY(SELECTCOLUMNS(T, \"g0\", T[t], \"n\", T[n]), [g0], \"s\", SUMX(CURRENTGROUP(), {x})), [s])"
        )
    };
    let sums = [
        "SUM(T[n])".to_owned(),
        "SUMX(T, T[n])".into(),
        "SUMX(T, IF(T[k] = T[k], T[n], BLANK()))".into(),
        "SUMX(T, SWITCH(TRUE(), T[k] < 9, T[n]))".into(),
        "SUMX(T, COALESCE(T[n], 0))".into(),
        "SUMX(T, VAR v = T[n] RETURN v)".into(),
        "SUMX(FILTER(T, T[k] >= 0), T[n])".into(),
        "SUMX(VALUES(T[t]), CALCULATE(SUM(T[n])))".into(),
        "SUMX(VALUES(T[t]), IF(CALCULATE(COUNTROWS(T)) > 0, CALCULATE(SUM(T[n]))))".into(),
        "SUMX(SUMMARIZE(T, T[t], T[k]), CALCULATE(SUM(T[n])))".into(),
        "SUMX(SUMMARIZECOLUMNS(T[t], \"s\", SUM(T[n])), [s])".into(),
        "SUMX(ADDCOLUMNS(VALUES(T[k]), \"s\", CALCULATE(SUMX(T, T[n]))), [s])".into(),
        "SUMX(UNION(T, FILTER(T, FALSE())), [n])".into(),
        "SUMX(TOPN(12, T, T[n]), T[n])".into(),
        "SUMX(SELECTCOLUMNS(T, \"q\", T[n]), IF([q] > 0, [q]))".into(),
        "CALCULATE(SUM(T[n]), FILTER(ALL(T[t], T[k]), T[t] = \"a\" || T[k] >= 0))".into(),
        "CALCULATE(SUM(T[n]), T[k] IN {0, 1}) + CALCULATE(SUM(T[n]), T[k] = 2)".into(),
        "MAXX(VALUES(T[k]), CALCULATE(SUM(T[n]), FILTER(ALL(T[k]), T[k] <= MAX(T[k]))))".into(),
        grouped("[n]"),
        grouped("IF([g0] == [g0], [n], BLANK())"),
        grouped("IF([g0] = \"a\" || [g0] <> \"a\", [n])"),
        grouped("COALESCE([n], 0)"),
    ];
    let mut wrong = Vec::new();
    let mut asked = |q: &str, want: serde_json::Value| {
        let got = each_way(&mut s, q);
        if got.iter().any(|g| g.as_ref() != Ok(&want)) {
            wrong.push(format!("{q}\n  wanted {want}, {got:?}"));
        }
    };
    for x in sums {
        asked(&format!("EVALUATE ROW(\"a\", {x})"), serde_json::json!(all));
    }
    // the least, the greatest and those of a group, a digit from another
    for x in [
        "MIN(T[n])",
        "MAX(T[n])",
        "MAXX(T, IF(T[k] = T[k], T[n]))",
        "MINX(VALUES(T[t]), CALCULATE(MIN(T[n])))",
        "MAXX(GROUPBY(T, T[t], \"m\", MAXX(CURRENTGROUP(), IF(T[t] == T[t], T[n]))), [m])",
        "SELECTEDVALUE(T[n])",
        "SUMX(VALUES(T[n]), T[n])",
        "SUMX(DISTINCT(T[n]), IF(T[n] > 0, T[n]))",
    ] {
        asked(&format!("EVALUATE ROW(\"a\", {x})"), serde_json::json!(N));
    }
    // each cell of a grouping, by its own rows
    for x in [
        "SUM(T[n])",
        "SUMX(T, IF(T[t] == T[t], T[n]))",
        "SUMX(VALUES(T[k]), CALCULATE(SUM(T[n])))",
    ] {
        for q in [
            format!("EVALUATE SUMMARIZECOLUMNS(T[t], \"a\", {x})"),
            format!("EVALUATE ADDCOLUMNS(VALUES(T[t]), \"a\", CALCULATE({x}))"),
        ] {
            asked(&q, serde_json::json!(4 * N));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// The questions kept of the draws, each with the number of its model.
const KEPT: &[(u64, bool, &str)] = &[];

#[test]
fn faults_found_under_several_columns_stay_corrected() {
    let mut wrong = Vec::new();
    for (seed, held, q) in KEPT {
        let d = several(&mut Rng(*seed), *held);
        let mut s = session(&d);
        view_as_reader(&mut s, &d);
        let (got, why) = by_blocks(&mut s, q);
        let want = reference(&mut s, q);
        if why.is_some() || !agree(&want, &got, false, EXACT) {
            wrong.push(format!("{seed} {q}\n  {why:?} {want:?}\n  {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
