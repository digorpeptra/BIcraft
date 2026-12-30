//! Window functions over a relation sorted once (`preview_eval_arranged.rs`) against the general
//! evaluator, which sorts it for each row: ranks, neighbours and first rows within groups, written
//! the ways a report's author writes them, over drawn rows with ties, blanks and negative numbers. Rows
//! beside a value of their group (`preview_eval_within.rs`) and members without a row
//! (`preview_eval_absent.rs`) are compared over the same model.

use serde_json::{Value, json};

use super::same_tests::{EXACT, agree, apart};
use super::storage::cells::absent::absent_hits;
use super::storage::cells::within::beside_hits;
use super::storage_tests::evaluate;
use super::window::among::among_hits;
use super::window::arranged::{arranged_so_far, rows_ranked};
use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
}

/// Numbers drawn from a seed (SplitMix64).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((x ^ (x >> 31)) % n as u64) as usize
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

/// Sales `F` of the products `P`, some of no product, with a measure that is blank, negative or tied
/// for some.
fn model(r: &mut Rng) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Ranks within groups"}));
    let names = [
        "ant",
        "Bee",
        "cat",
        "\u{e9}lan",
        "elan",
        "fox",
        "Gnu",
        "hen",
        "ibis",
        "jay",
        "kid",
        "lynx",
    ];
    let cats = ["Red", "Blue", "Green"];
    let products: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| match r.below(9) {
            0 => json!([i, n, null]),
            _ => json!([i, n, r.one(&cats)]),
        })
        .collect();
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "P", "columns": [{"name": "Id", "type": "int64"}, {"name": "Name", "type": "string"},
            {"name": "Cat", "type": "string"}], "rows": products}),
    );
    let sales: Vec<Value> = (0..40)
        .map(|k| {
            let x = match r.below(6) {
                0 => Value::Null,
                1 => json!(-(r.below(3) as i64)),
                _ => json!(r.below(5)),
            };
            json!([k, r.below(names.len() + 1), 2020 + r.below(3), x])
        })
        .collect();
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "F", "columns": [{"name": "K", "type": "int64"}, {"name": "P", "type": "int64"},
            {"name": "Y", "type": "int64"}, {"name": "X", "type": "double"}], "rows": sales}),
    );
    run(&mut s, "relationship.add", json!({"from": "F[P]", "to": "P[Id]"}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "F", "name": "m", "expression": "SUM(F[X])"}),
    );
    s
}

/// The clauses after a window function's first arguments, over the relation `rel` whose value is `by`.
fn clauses(r: &mut Rng, rel: &str, by: &str) -> String {
    let dir = r.one(&[
        "DESC",
        "ASC",
        "DESC, LAST",
        "ASC, FIRST",
        "DESC, FIRST",
        "ASC, LAST",
    ]);
    let order = match r.below(6) {
        0 => format!("ORDERBY({by}, {dir}, P[Name], ASC)"),
        1 => format!("ORDERBY({by} + 1, {dir})"),
        2 => "ORDERBY(P[Name], DESC)".to_string(),
        _ => format!("ORDERBY({by}, {dir})"),
    };
    let part = r.one(&["", ", PARTITIONBY(P[Cat])", ", PARTITIONBY(P[Cat])"]);
    let rel = match rel {
        "" => String::new(),
        rel => format!("{rel}, "),
    };
    format!("{rel}{order}{part}")
}

/// A query that ranks or picks rows within groups.
fn query(r: &mut Rng) -> String {
    let ties = r.one(&["", "SKIP, ", "DENSE, "]);
    let pairs = r.one(&[
        "SUMMARIZECOLUMNS(P[Cat], P[Name], \"v\", [m])",
        "ADDCOLUMNS(ALL(P[Cat], P[Name]), \"v\", [m])",
        "ADDCOLUMNS(SUMMARIZE(F, P[Cat], P[Name], F[Y]), \"v\", [m])",
        "ADDCOLUMNS(CROSSJOIN(VALUES(P[Cat]), VALUES(P[Name])), \"v\", [m])",
        // (rows that no column of the model tells apart)
        "GENERATE(SUMMARIZE(P, P[Cat], P[Name]), SELECTCOLUMNS({1, 2}, \"v\", [Value]))",
    ]);
    let free = r.one(&[
        "ALLSELECTED(P[Cat], P[Name])",
        "ALL(P[Cat], P[Name])",
        "SUMMARIZE(ALLSELECTED(P), P[Cat], P[Name])",
        "ADDCOLUMNS(ALL(P[Cat], P[Name]), \"w\", [m])",
        "FILTER(ALL(P[Cat], P[Name]), [m] > 0)",
        "SUMMARIZE(F, P[Cat], P[Name])",
        "CALCULATETABLE(VALUES(P[Name]), ALLEXCEPT(P, P[Cat]))",
    ]);
    let year = r.one(&[
        "",
        "TREATAS({2020, 2021}, F[Y]), ",
        "TREATAS({\"Red\", \"Blue\"}, P[Cat]), ",
    ]);
    match r.below(8) {
        // a column of ranks over a variable, read whole
        0 | 1 => {
            let c = clauses(r, "t", "[v]");
            let rank = match r.below(3) {
                0 => format!("ROWNUMBER({c})"),
                _ => format!("RANK({ties}{c})"),
            };
            format!("DEFINE VAR t = {pairs} EVALUATE ADDCOLUMNS(t, \"r\", {rank})")
        }
        // the same inside an expression, or over other rows
        2 => {
            let c = clauses(r, "t", "[v]");
            format!("DEFINE VAR t = {pairs} EVALUATE FILTER(t, RANK({ties}{c}) <= 2)")
        }
        3 => {
            let c = clauses(r, "t", "[v]");
            format!(
                "DEFINE VAR t = {pairs} EVALUATE ADDCOLUMNS(ALL(P[Cat], P[Name]), \"r\", RANK({ties}{c}), \
                 \"n\", ROWNUMBER({c}))"
            )
        }
        // the first rows of each group
        4 => {
            let c = clauses(r, "t", "[v]");
            let pick = match r.below(2) {
                0 => format!("INDEX({}, {c})", r.one(&["1", "2", "-1", "0"])),
                _ => format!("WINDOW(1, ABS, {}, ABS, {c})", r.one(&["2", "3", "-1"])),
            };
            format!(
                "DEFINE VAR t = {pairs} EVALUATE ADDCOLUMNS(VALUES(P[Cat]), \"s\", SUMX({pick}, [v]), \
                 \"n\", COUNTROWS({pick}))"
            )
        }
        // a measure of a visual, over a relation written in it
        5 | 6 => {
            let (rel, by) = match r.below(4) {
                0 => ("", "P[Name]"),
                _ => (free, "[m]"),
            };
            let c = match rel {
                "" => "ORDERBY(P[Name], ASC), PARTITIONBY(P[Cat])".to_string(),
                rel => clauses(r, rel, by),
            };
            let e = match r.below(4) {
                0 => format!("RANK({ties}{c})"),
                1 => format!("ROWNUMBER({c})"),
                2 => format!("CALCULATE([m], OFFSET({}, {c}))", r.one(&["-1", "1"])),
                _ => format!("CALCULATE([m], WINDOW(-1, REL, 0, REL, {c}))"),
            };
            // (a filter beside the cell's may leave it no row)
            let e = match r.below(4) {
                0 => format!("CALCULATE({e}, KEEPFILTERS(P[Cat] = \"Red\"))"),
                _ => e,
            };
            let axes = r.one(&["P[Cat], P[Name]", "P[Name]", "P[Cat], P[Name], F[Y]", "P[Cat]"]);
            let shown = format!("SUMMARIZECOLUMNS({axes}, {year}\"m\", [m], \"z\", [z])");
            match r.below(4) {
                // (one measure under two sets of outer filters)
                0 => format!(
                    "DEFINE MEASURE F[z] = {e} EVALUATE ROW(\"a\", SUMX({shown}, [z]), \"b\", \
                     SUMX(SUMMARIZECOLUMNS({axes}, \"z\", [z]), [z]))"
                ),
                _ => format!("DEFINE MEASURE F[z] = {e} EVALUATE {shown}"),
            }
        }
        // rows around the call that say more than the relation
        _ => {
            let c = clauses(r, free, "[m]");
            format!(
                "EVALUATE ADDCOLUMNS(CROSSJOIN(VALUES(F[Y]), ALL(P[Cat], P[Name])), \"r\", RANK({ties}{c}))"
            )
        }
    }
}

/// Queries of `query`, `cases` of them, by the general evaluator then the storage engine: how many had an
/// answer.
fn compare(query: fn(&mut Rng) -> String, cases: u64) -> usize {
    let setting = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let models = setting("BICRAFT_FUZZ_CASES", cases).div_ceil(30);
    let start = setting("BICRAFT_FUZZ_SEED", 846);
    let (mut answered, mut wrong) = (0, Vec::new());
    for m in 0..models {
        let mut r = Rng(start.wrapping_add(m));
        let mut s = model(&mut r);
        for _ in 0..30 {
            let q = query(&mut r);
            let want = evaluate(&mut s, &q, false);
            wrong.extend(super::batch::plan_differs(&s, &q, &want, EXACT));
            run(&mut s, "dax.clear_cache", json!({}));
            let got = evaluate(&mut s, &q, true);
            answered += usize::from(want.is_ok());
            if !agree(&want, &got, false, EXACT) {
                let (want, got) = apart(&want, &got, EXACT);
                wrong.push(format!(
                    "model {}: {q}\n  reference {want}\n  got       {got}",
                    start + m
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(answered * 10 > models as usize * 30 * 7, "{answered} answered");
    answered
}

#[test]
fn ranks_within_groups_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    let before = arranged_so_far();
    let answered = compare(query, 300);
    let after = arranged_so_far();
    let (made, read, at_once) = (after.0 - before.0, after.1 - before.1, after.2 - before.2);
    println!(
        "{answered} answered; {made} relations sorted, {read} read again, {at_once} for all rows at once"
    );
    assert!(
        read > made && at_once > 0,
        "{made} sorted, {read} read again, {at_once} at once"
    );
}

/// A query over the rows beside a value of their own group: above its average, up to its least, between.
fn beside(r: &mut Rng) -> String {
    let of = r.one(&[
        "AVERAGE(F[X])",
        "MIN(F[X])",
        "MAX(F[X])",
        "MEDIAN(F[X])",
        "AVERAGE(F[Y])",
    ]);
    let given = match r.below(3) {
        0 => format!("CALCULATE({of}) + 1"),
        _ => format!("CALCULATE({of})"),
    };
    let op = r.one(&[">", ">", ">=", "<", "<=", "="]);
    let on = if of.contains("[Y]") { "F[Y]" } else { "F[X]" };
    let test = match r.below(5) {
        0 => format!("{on} {op} v && {on} < v + 2"),
        1 => format!("v {op} {on}"),
        _ => format!("{on} {op} v"),
    };
    let filter = match r.below(5) {
        0 => test,
        1 => format!("FILTER(F, {test})"),
        2 => format!("FILTER(VALUES({on}), {test})"),
        _ => format!("KEEPFILTERS({test})"),
    };
    let what = r.one(&[
        "SUM(F[X])",
        "SUM(F[X])",
        "COUNTROWS(F)",
        "AVERAGE(F[X])",
        "MAX(F[K])",
        "MIN(F[X])",
        "DISTINCTCOUNT(F[P])",
        "SUM(F[K])",
    ]);
    let body = format!("VAR v = {given} RETURN CALCULATE({what}, {filter})");
    let over = r.one(&[
        "VALUES(F[P])",
        "VALUES(P[Name])",
        "VALUES(P[Cat])",
        "SUMMARIZE(F, F[P], F[Y])",
    ]);
    let each = r.one(&["SUMX", "AVERAGEX", "MAXX"]);
    let year = r.one(&[
        "",
        "TREATAS({2020, 2021}, F[Y]), ",
        "TREATAS({\"Red\", \"Blue\"}, P[Cat]), ",
    ]);
    match r.below(7) {
        // (a value of the cell around the members)
        6 => format!(
            "DEFINE MEASURE F[z] = VAR v = {of} RETURN {each}({over}, CALCULATE({what}, {filter})) \
             EVALUATE SUMMARIZECOLUMNS(P[Cat], F[Y], {year}\"m\", [m], \"z\", [z])"
        ),
        0 | 1 => format!("EVALUATE ROW(\"a\", {each}({over}, {body}))"),
        2 => format!("EVALUATE ADDCOLUMNS({over}, \"a\", {body})"),
        3 => format!(
            "DEFINE MEASURE F[z] = VAR v = {of} RETURN CALCULATE({what}, {filter}) \
             EVALUATE SUMMARIZECOLUMNS(P[Name], {year}\"m\", [m], \"z\", [z])"
        ),
        4 => format!("EVALUATE SUMMARIZECOLUMNS(F[Y], {year}\"m\", [m], \"z\", {each}({over}, {body}))"),
        _ => format!(
            "EVALUATE ROW(\"a\", {each}(FILTER(F, F[X] {op} CALCULATE({of}, ALLEXCEPT(F, F[P]))), F[X]))"
        ),
    }
}

#[test]
fn rows_beside_a_value_of_their_group_answer_as_the_general_evaluator() {
    let before = beside_hits();
    let answered = compare(beside, 300);
    let hits = beside_hits() - before;
    println!("{answered} answered, {hits} by the limits of each group");
    assert!(hits * 20 > answered, "{hits} of {answered}");
}

/// A query over the members with, or without, a row of the fact.
fn absent(r: &mut Rng) -> String {
    let year = r.one(&[
        "",
        ", F[Y] == 2021",
        ", F[Y] IN {2020, 2022}",
        ", F[X] > 2",
        ", ALL(F[Y])",
    ]);
    let what = r.one(&[
        "COUNTROWS(F)",
        "SUM(F[X])",
        "MAX(F[Y])",
        "[m]",
        "DISTINCTCOUNT(F[Y])",
    ]);
    let x = match r.below(6) {
        0 => "[m]".to_string(),
        1 => "COUNTROWS(RELATEDTABLE(F))".to_string(),
        _ => format!("CALCULATE({what}{year})"),
    };
    let op = r.one(&[
        "= 0",
        "> 0",
        "< 1",
        ">= 1",
        "<> 0",
        "== 0",
        "= BLANK()",
        "== BLANK()",
        "> 2",
    ]);
    let test = match r.below(8) {
        0 | 1 => format!("ISBLANK({x})"),
        2 => format!("NOT(ISBLANK({x}))"),
        3 => format!("ISEMPTY(CALCULATETABLE(F{year}))"),
        4 => "NOT ISEMPTY(RELATEDTABLE(F))".to_string(),
        5 => format!("CALCULATE(ISEMPTY(F){year})"),
        _ => format!("{x} {op}"),
    };
    let of = r.one(&[
        "P",
        "P",
        "VALUES(P[Id])",
        "DISTINCT(P[Id])",
        "ALL(P)",
        "VALUES(P[Name])",
    ]);
    let kept = format!("FILTER({of}, {test})");
    let filter = r.one(&[
        "",
        "TREATAS({\"Red\", \"Blue\"}, P[Cat]), ",
        "TREATAS({2020}, F[Y]), ",
    ]);
    let by = r.one(&["P[Cat]", "P[Cat]", "P[Name]", "F[Y]"]);
    match r.below(5) {
        0 => format!("EVALUATE ROW(\"n\", COUNTROWS({kept}))"),
        1 => format!("EVALUATE {kept}"),
        2 => format!("EVALUATE SUMMARIZECOLUMNS({by}, {filter}\"m\", CALCULATE([m], {kept}))"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, {filter}\"n\", COUNTROWS({kept}), \"m\", [m])"),
    }
}

#[test]
fn members_without_a_row_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    let before = absent_hits();
    let answered = compare(absent, 300);
    let hits = absent_hits() - before;
    println!("{answered} answered, {hits} conditions read from the rows of the fact");
    assert!(hits * 10 > answered, "{hits} of {answered}");
}

/// A query that ranks the rows of a table without a window function, or with one inside an expression.
fn among(r: &mut Rng) -> String {
    let t = r.one(&[
        "SUMMARIZECOLUMNS(P[Cat], P[Name], \"v\", [m])",
        "ADDCOLUMNS(ALL(P[Cat], P[Name]), \"v\", [m])",
        "SELECTCOLUMNS(F, \"k\", F[K], P[Cat], \"v\", F[X])",
        "ADDCOLUMNS(SUMMARIZE(F, P[Cat], F[Y]), \"v\", CALCULATE(COUNTROWS(F)))",
    ]);
    let t = t.replace("F[K], P[Cat]", "F[K], \"c\", RELATED(P[Cat])");
    let g = if t.starts_with("SELECT") { "[c]" } else { "P[Cat]" };
    let op = r.one(&[">", ">", ">=", "<", "<="]);
    let ties = r.one(&["", ", , DESC, DENSE", ", , ASC", ", , ASC, DENSE", ", , DESC"]);
    let e = match r.below(9) {
        0 => format!("RANKX(FILTER(t, {g} = EARLIER({g})), [v]{ties})"),
        1 => format!("RANKX(t, [v]{ties})"),
        2 => format!("COUNTROWS(FILTER(t, {g} = EARLIER({g}) && [v] {op} EARLIER([v]))) + 1"),
        3 => format!("COUNTROWS(FILTER(t, EARLIER([v]) {op} [v] && EARLIER({g}) = {g}))"),
        4 => format!("VAR c = [v] VAR k = {g} RETURN COUNTROWS(FILTER(t, {g} = k && [v] {op} c)) + 1"),
        5 => format!(
            "VAR c = [v] VAR k = {g} VAR n = COUNTROWS(FILTER(t, AND([v] {op} c, {g} = k))) RETURN IF(n < 3, n, -1)"
        ),
        6 => format!("IF(RANKX(FILTER(t, {g} = EARLIER({g})), [v]{ties}) <= 2, [v], BLANK())"),
        7 => format!("IF(RANK(t, ORDERBY([v], DESC), PARTITIONBY({g})) <= 2, \"best\", \"\")"),
        _ => format!("COUNTROWS(FILTER(t, [v] {op} EARLIER([v])))"),
    };
    match r.below(3) {
        0 => format!("DEFINE VAR t = {t} EVALUATE FILTER(t, {e} <> 2)").replace("\"best\", \"\"", "1, 2"),
        1 => format!("DEFINE VAR t = {t} EVALUATE ADDCOLUMNS(FILTER(t, [v] <> 1), \"r\", {e})"),
        _ => format!("DEFINE VAR t = {t} EVALUATE ADDCOLUMNS(t, \"r\", {e}, \"w\", [v] + 1)"),
    }
}

#[test]
fn ranks_among_the_rows_of_a_variable_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    let before = among_hits();
    let answered = compare(among, 300);
    let hits = among_hits() - before;
    println!("{answered} answered, {hits} calls found among the rows of a group");
    assert!(hits * 3 > answered, "{hits} of {answered}");
}

/// Rows of a table in two groups and of three values: most of them equal to a thousand others.
fn repeated(rows: usize) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Rows that repeat"}));
    let all: Vec<Value> = (0..rows).map(|i| json!([i, i % 2, i % 3])).collect();
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "T", "columns": [{"name": "Id", "type": "int64"}, {"name": "G", "type": "int64"},
            {"name": "X", "type": "int64"}], "rows": all}),
    );
    s
}

const REPEATED: &str = "DEFINE VAR p = SELECTCOLUMNS(T, \"g\", T[G], \"x\", T[X], \"y\", T[Id])";

/// G930: the rank of each of many equal rows read all of them.
#[test]
fn rows_equal_to_one_another_are_read_once_for_the_rank_of_all() {
    let _evaluator = crate::preview::by_evaluator();
    let n = 6_000;
    let mut s = repeated(n);
    let q = format!(
        "{REPEATED} VAR r = ADDCOLUMNS(p, \"k\", RANK(SKIP, p, ORDERBY([x], DESC), PARTITIONBY([g]))) \
         EVALUATE ROW(\"first\", COUNTROWS(FILTER(r, [k] = 1)), \"sum\", SUMX(r, [k]))"
    );
    rows_ranked();
    let got = evaluate(&mut s, &q, true).expect("an answer");
    let read = rows_ranked();
    // (of a group of 3,000, the ranks are 1, 1,001 and 2,001, each for 1,000 rows)
    let row = &got["results"][0]["rows"][0];
    let of = |i: usize| match row {
        Value::Array(v) => v[i].as_f64(),
        v => v
            .as_object()
            .and_then(|o| o.values().nth(i))
            .and_then(Value::as_f64),
    };
    assert_eq!(
        (of(0), of(1)),
        (Some(2_000.0), Some(2.0 * 1_000.0 * 3_003.0)),
        "{got}"
    );
    assert!(read > 0 && read <= n, "{read} rows read for the ranks of {n}");
}

/// G930: where each row that asks sees rows of several values, none can be told from another's; the limit of the question stops it.
#[test]
fn the_ranks_of_many_rows_stop_at_the_limit() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = repeated(4_000);
    let q = format!(
        "{REPEATED} VAR some = SELECTCOLUMNS(T, \"g\", T[G]) \
         VAR r = ADDCOLUMNS(some, \"k\", RANK(SKIP, p, ORDERBY([x], DESC), PARTITIONBY([g]))) \
         EVALUATE ROW(\"n\", COUNTROWS(FILTER(r, [k] <= 3)))"
    );
    let told = super::query::with_work_budget(2_000_000, || evaluate(&mut s, &q, true));
    let why = told.expect_err("a rank that reads 8 million rows is stopped");
    assert!(why.contains("needs more than its budget"), "{why}");
}
