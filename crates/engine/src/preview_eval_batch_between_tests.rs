//! What each member asks of the others in the plan by blocks, against the general evaluator: ranks among all of them, and
//! aggregations of those between two limits, under every wording there is (a variable, `EARLIER`, an aggregation, `TOPN`, `WINDOW`,
//! `KEEPFILTERS`), over keys that are whole numbers, amounts, decimal numbers, dates and texts, with blanks, ties, negative zeros
//! and members without a row.
//!
//! `BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED`, `BICRAFT_FUZZ_FAILURES` and `BICRAFT_FUZZ_LEFT` as for
//! `preview_eval_batch_tests.rs`.

use serde_json::json;

use super::super::query::with_work_budget;
use super::super::same_tests::{Draw, reference, whole_of_them, wider};
use super::tests::{as_the_reference, by_blocks, compared, ways_are_counted};
use crate::Session;

/// The keys of members, with the table each is of, and another column of it.
const KEYS: &[(&str, &str, &str)] = &[
    ("Sales[Qty]", "Sales", "Sales[Tag]"),
    ("Sales[Qty]", "Sales", "Sales[Paid]"),
    ("Sales[Amount]", "Sales", "Sales[Tag]"),
    ("Sales[Weight]", "Sales", "Sales[Paid]"),
    ("Sales[Date]", "Sales", "Sales[Tag]"),
    ("Cal[Date]", "Cal", "Cal[Year]"),
    ("Cal[Month]", "Cal", "Cal[Year]"),
    ("Prod[Id]", "Prod", "Prod[Name]"),
    ("Prod[Id]", "Prod", "Prod[Cat]"),
    ("Prod[Price]", "Prod", "Prod[Cat]"),
    ("Cat[Key]", "Cat", "Cat[Rank]"),
    ("Sales[Tag]", "Sales", "Sales[Paid]"),
];

const VALUES: &[&str] = &[
    "[Units]",
    "[Amt]",
    "[Mass]",
    "[Lines]",
    "[Mean]",
    "[Held]",
    "MAX(Sales[Qty])",
    "MIN(Sales[Amount])",
    "MAX(Sales[Date])",
    "MIN(Sales[Weight])",
    "AVERAGE(Sales[Weight])",
    "DISTINCTCOUNT(Sales[Tag])",
    "CALCULATE([Units])",
    // (what goes back to the filters around the rows, whose own a filter may have replaced)
    "CALCULATE([Units], ALLSELECTED())",
    "CALCULATE([Amt], ALLSELECTED(Prod))",
    "CALCULATE([Units], ALLSELECTED(Sales[Qty]))",
    "COUNTROWS(ALLSELECTED(Prod[Id]))",
];

/// The rows of a table of the members of `k` that the row around, of `k` too, keeps by limits.
fn kept(r: &mut Draw, (k, home, beside): (&str, &str, &str)) -> String {
    let of = match r.below(12) {
        0 => format!("VALUES({k})"),
        1 => format!("ALLSELECTED({k})"),
        2 => format!("ALL({home})"),
        3 => home.to_string(),
        4 => format!("ALL({k}, {beside})"),
        5 => format!("FILTER(ALL({k}), [Units] > {})", r.below(4)),
        6 => format!("ALLNOBLANKROW({k})"),
        _ => format!("ALL({k})"),
    };
    let row = match r.below(6) {
        0 => "[Units]".to_string(),
        1 => "[Amt]".to_string(),
        2 if !k.contains("Tag") => format!("{k} * 2"),
        _ => k.to_string(),
    };
    // (what the row around says: its own value, a number near it, an aggregation)
    let near = |r: &mut Draw, by: u64| match (row.as_str(), k.contains("Tag")) {
        ("[Units]" | "[Amt]", _) => format!("m{}", r.pick::<&str>(&["", " - 3", " + 1"])),
        (_, true) => "c".to_string(),
        (x, _) if x != k => format!("c * 2 - {by}"),
        _ => match r.below(4) {
            0 => "c".to_string(),
            1 => format!("c + {by}"),
            _ => format!("c - {by}"),
        },
    };
    let mut tests = Vec::new();
    let (low, high) = (r.below(6), r.below(3));
    match r.below(6) {
        0 => tests.push(format!(
            "{row} {} {}",
            r.pick::<&str>(&["<", "<=", ">", ">="]),
            near(r, low)
        )),
        1 => {
            let far = near(r, low);
            tests.push(format!("{far} {} {row}", r.pick::<&str>(&["<", "<=", ">", ">="])));
            tests.push(format!("{row} <= {}", near(r, high)));
        }
        _ => {
            tests.push(format!("{row} {} {}", r.pick::<&str>(&[">", ">="]), near(r, low)));
            tests.push(format!(
                "{row} {} {}",
                r.pick::<&str>(&["<", "<="]),
                near(r, high)
            ));
        }
    }
    if r.chance(15) {
        tests.push(format!("[Lines] >= {}", r.below(3)));
    }
    if r.chance(10) {
        tests.push(format!("{k} <> c"));
    }
    // (a limit on another number)
    if r.chance(12) && row != "[Units]" {
        tests.push(format!("[Units] {} m", r.pick::<&str>(&[">", ">=", "<", "<="])));
    }
    if r.chance(10) && !k.contains("Tag") {
        let at = r.below(1 + tests.len() as u64) as usize;
        tests.insert(at, format!("MOD(INT({k}) + INT(c), 2) = 0"));
    }
    if (of.contains(beside) || of.contains(&format!("ALL({home})")) || of == home) && r.chance(40) {
        tests.insert(0, format!("{beside} = b"));
    }
    match r.below(6) {
        0 if tests.len() > 1 => {
            let last = tests.pop().unwrap();
            format!("FILTER(FILTER({of}, {}), {last})", tests.join(" && "))
        }
        _ => format!("FILTER({of}, {})", tests.join(" && ")),
    }
}

/// Members of `k` that the row around keeps, by limits or by places.
fn some(r: &mut Draw, key: (&str, &str, &str)) -> String {
    let k = key.0;
    match r.below(10) {
        0 | 1 => format!(
            "TOPN({}, {}, {}, {})",
            r.pick::<&str>(&["1", "2", "5", "0", "BLANK()", "[Lines]"]),
            kept(r, key),
            r.pick::<&str>(&[k, k, "[Units]"]),
            r.pick::<&str>(&["ASC", "DESC"])
        ),
        2 => format!(
            "WINDOW({}, {}, {}, {}, ALL({k}), ORDERBY({k}, {}))",
            r.pick::<&str>(&["-5", "-1", "1", "0", "-2"]),
            r.pick::<&str>(&["REL", "ABS"]),
            r.pick::<&str>(&["-1", "0", "2", "1"]),
            r.pick::<&str>(&["REL", "ABS", "REL"]),
            r.pick::<&str>(&["ASC", "DESC"])
        ),
        _ => kept(r, key),
    }
}

fn asked(r: &mut Draw, key: (&str, &str, &str)) -> String {
    let (k, home, _) = key;
    let v = *r.pick(VALUES);
    if r.chance(20) {
        let of = match r.below(6) {
            0 => format!("VALUES({k})"),
            1 => format!("ALL({home})"),
            2 => format!("FILTER(ALL({k}), [Units] > {})", r.below(5)),
            3 => format!("ALLSELECTED({k})"),
            _ => format!("ALL({k})"),
        };
        let value = r.pick::<&str>(&["", "", "[Units] * 2", "[Units]", "3"]);
        let order = r.pick::<&str>(&["", ", ASC", ", DESC, DENSE", ", ASC, DENSE"]);
        return format!("RANKX({of}, {v}, {value}{order})");
    }
    let t = some(r, key);
    match r.below(14) {
        12 | 13 => format!(
            "SUMX({}, {})",
            if r.chance(25) { format!("ALL({k})") } else { t },
            r.pick::<&str>(&[
                "[Units] - m",
                "m - [Lines]",
                "[Units] + m",
                "[Amt] - CONVERT(m, CURRENCY)"
            ])
        ),
        0 => format!("COUNTROWS({t})"),
        1 => format!("CONCATENATEX({t}, [Units], \"|\")"),
        2 => format!("CALCULATE({v}, KEEPFILTERS({t}))"),
        3 => format!("CALCULATE({v}, {t}, Prod[Id] > {})", r.below(4)),
        4 => format!(
            "VAR t = {t} RETURN {}",
            r.pick::<&str>(&["SUMX(t, [Units])", "CALCULATE([Amt], t)"])
        ),
        5 => format!("CALCULATE(CALCULATE({v}, {t}), Sales[Qty] > 1)"),
        6..=8 => format!(
            "{}({t}, {})",
            r.pick::<&str>(&["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]),
            r.pick::<&str>(&[
                "[Units]",
                "[Amt]",
                "[Mass]",
                "[Lines] + 1",
                "IF([Units] > 2, [Amt])",
                "[Mean]",
                "[Units] - m",
                "m + [Lines]",
                "[Amt] - CONVERT(m, CURRENCY)"
            ])
        ),
        _ => format!("CALCULATE({v}, {t})"),
    }
}

/// Members, and what each asks of the others.
pub(in super::super) fn members(r: &mut Draw) -> String {
    let key = *r.pick(KEYS);
    let (k, home, beside) = key;
    let x = asked(r, key);
    let around = match r.below(8) {
        0 => format!("ALL({k}, {beside})"),
        1 => home.to_string(),
        2 => format!("ALL({home})"),
        3 => format!("VALUES({k})"),
        _ => format!("ALL({k})"),
    };
    let b = match around.contains(beside) || around.contains(home) && !around.contains('[') {
        true => beside.to_string(),
        false => format!("CALCULATE(MAX({beside}))"),
    };
    let cell = format!("VAR c = {k} VAR b = {b} VAR m = [Units] RETURN {x}");
    match r.below(8) {
        // (kinds of cells: what the members are compared by depends on a column of three numbers)
        6 | 7 => format!(
            "EVALUATE ADDCOLUMNS(CROSSJOIN({around}, SELECTCOLUMNS({{0, 1, 2}}, \"g\", [Value])), \"a\", {})",
            cell.replace(", [Units] <", ", [Units] + [g] <")
                .replace(", [Units] >", ", [Units] * [g] >")
        ),
        0 => format!(
            "EVALUATE SUMMARIZECOLUMNS({k}, \"u\", [Lines], \"a\", VAR c = MAX({k}) VAR b = MAX({beside}) VAR m = [Units] RETURN {x})"
        ),
        1 => format!("EVALUATE ROW(\"a\", SUMX({around}, IFERROR(VALUE({cell}), 0)))"),
        2 => format!("EVALUATE CALCULATETABLE(ADDCOLUMNS({around}, \"a\", {cell}), Prod[Id] > 1)"),
        3 => format!("EVALUATE ADDCOLUMNS(CROSSJOIN({around}, VALUES(Prod[Cat])), \"a\", {cell})")
            .replace("CROSSJOIN(Prod, VALUES(Prod[Cat]))", "Prod")
            .replace("CROSSJOIN(ALL(Prod), VALUES(Prod[Cat]))", "ALL(Prod)")
            .replace(
                "CROSSJOIN(ALL(Prod[Id], Prod[Cat]), VALUES(Prod[Cat]))",
                "ALL(Prod[Id], Prod[Cat])",
            )
            .replace(
                "CROSSJOIN(ALL(Prod[Price], Prod[Cat]), VALUES(Prod[Cat]))",
                "ALL(Prod[Price], Prod[Cat])",
            ),
        _ => format!("EVALUATE ADDCOLUMNS({around}, \"a\", {cell})"),
    }
}

/// Values under a filter on columns of several tables, or on the rows of one kept by a measure: in rows that it replaces, in cells
/// whose tables differ, and alone.
pub(in super::super) fn pairs(r: &mut Draw) -> String {
    let t = r.pick::<&str>(&[
        "NATURALINNERJOIN(Sales, Prod)",
        "FILTER(NATURALINNERJOIN(Sales, Prod), Sales[Qty] > 1)",
        "NATURALLEFTOUTERJOIN(Sales, Prod)",
        "CROSSJOIN(VALUES(Prod[Id]), VALUES(Sales[Qty]))",
        "FILTER(CROSSJOIN(VALUES(Prod[Id]), VALUES(Sales[Qty])), MOD(Prod[Id] + Sales[Qty], 2) = 0)",
        "FILTER(CROSSJOIN(ALL(Prod[Name]), ALL(Cal[Date])), [Units] > 1)",
        "TOPN(3, SUMMARIZE(Sales, Prod[Cat], Cal[Month]), [Units])",
        "TOPN(4, SUMMARIZE(Sales, Prod[Name], Sales[Tag], Cal[Year]), [Amt], ASC)",
        "FILTER(CROSSJOIN(VALUES(Prod[Cat]), VALUES(Cal[Year])), [Units] > 2)",
        "SUMMARIZE(Sales, Prod[Id], Cal[Date])",
        "FILTER(SUMMARIZE(Sales, Prod[Id], Sales[Tag]), [Units] > 2)",
        "FILTER(Sales, [Units] > 1)",
        "FILTER(ALL(Sales), [Units] > 1)",
        "FILTER(Prod, [Units] > 1)",
        "FILTER(ALL(Prod[Id], Prod[Name]), [Units] > 1)",
        "ALLSELECTED(Prod)",
        "FILTER(ALLSELECTED(Prod[Id], Prod[Name]), [Units] > 1)",
        "FILTER(ALLSELECTED(Sales), [Units] > 1)",
    ]);
    let v = *r.pick::<&str>(VALUES);
    let t = match r.below(5) {
        0 => format!("KEEPFILTERS({t})"),
        _ => t.to_string(),
    };
    let x = match r.below(5) {
        0 => format!("CALCULATE({v}, {t}, Sales[Qty] > 0)"),
        1 => format!("CALCULATE({v}, {t}) - [Units]"),
        2 => format!("CALCULATE(DIVIDE([Amt], [Units]) + MEDIAN(Sales[Qty]), {t})"),
        _ => format!("CALCULATE({v}, {t})"),
    };
    let g = r.pick::<&str>(&[
        "Prod[Id]",
        "Prod[Name]",
        "Sales[Tag]",
        "Sales[Qty]",
        "Cal[Year]",
        "Prod[Cat]",
    ]);
    match r.below(6) {
        0 => format!("EVALUATE ROW(\"a\", {x})"),
        1 => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"a\", {x})"),
        2 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x}))"),
        3 => format!("EVALUATE ADDCOLUMNS(Prod, \"a\", {x})"),
        4 => format!("EVALUATE ADDCOLUMNS(SUMMARIZE(Sales, Prod[Id], Sales[Qty]), \"a\", {x})"),
        _ => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", {x})"),
    }
}

#[test]
fn filters_on_pairs_answer_as_the_general_evaluator() {
    compared(wider, &[("pairs", pairs)]);
    compared(whole_of_them, &[("pairs", pairs)]);
}

#[test]
fn members_among_the_others_answer_as_the_general_evaluator() {
    let before = super::run::between_hits();
    compared(wider, &[("members", members)]);
    // (the least and the greatest of stretches that overlap, whatever the seed drew)
    let mut s = members_of(600, 600);
    for of in ["MIN", "MAX"] {
        let q = format!(
            "EVALUATE ADDCOLUMNS(VALUES(T[q]), \"a\", VAR c = T[q] RETURN \
             CALCULATE({of}(T[p]), FILTER(ALL(T[q]), T[q] > c - 150 && T[q] <= c)))"
        );
        let want = reference(&mut s, &q);
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(as_the_reference(&want, &got, false), "{q}\n  {want:?}\n  {got:?}");
    }
    let after = super::run::between_hits();
    let ways: Vec<usize> = after.iter().zip(before).map(|(a, b)| a - b).collect();
    // (as filters, folded, written out, by kinds of cells, and beside a number of the cell, whatever the seed)
    assert!(
        ways.iter().take(3).all(|n| *n > 3) && ways.iter().all(|n| *n > 0) || !ways_are_counted(),
        "{ways:?}"
    );
}

/// The greatest and the least of stretches that slide over the members come from a tree, not from every member of each stretch.
#[test]
fn the_ends_of_sliding_stretches_come_from_a_tree() {
    use super::super::storage::batch_lists::TREES;
    let of = |k: i64| k * 37 % 101;
    let rows: Vec<String> = (0..400).map(|k| format!("{{{k}, {}}}", of(k))).collect();
    let source = format!(
        "#table(type table [k = Int64.Type, n = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Slides"}));
    run(
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": source}}),
    );
    for c in ["k", "n"] {
        run(
            "column.add",
            json!({"table": "T", "name": c, "data_type": "int64"}),
        );
    }
    for (f, least) in [("MAX", false), ("MIN", true)] {
        let q = format!(
            "EVALUATE ADDCOLUMNS(ALL(T[k]), \"a\", VAR c = T[k] RETURN CALCULATE({f}(T[n]), \
             FILTER(ALL(T[k]), T[k] > c - 40 && T[k] <= c)))"
        );
        let before = TREES.with(std::cell::Cell::get);
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(TREES.with(std::cell::Cell::get) > before, "{q}");
        let got = got.unwrap();
        let told = got["results"][0]["rows"].as_array().unwrap();
        assert_eq!(told.len(), 400, "{q}");
        for r in told {
            let k = r["T[k]"].as_i64().unwrap();
            let all = (k - 39).max(0)..=k;
            let want = if least {
                all.map(of).min()
            } else {
                all.map(of).max()
            };
            assert_eq!(r["[a]"].as_i64(), want, "{k} of {q}");
        }
    }
}

#[test]
fn members_among_the_others_answer_under_calculation_groups_and_roles() {
    compared(whole_of_them, &[("members", members)]);
}

/// A table of the members `0..m`, each with one of `values` numbers, `q`, which is an amount in `p`.
fn members_of(m: usize, values: usize) -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..m)
        .map(|k| format!("{{{k}, {0}, {0}}}", (k * 7919) % values))
        .collect();
    let rows = format!(
        "#table(type table [k = Int64.Type, q = Int64.Type, p = Currency.Type], {{{}}})",
        rows.join(", ")
    );
    let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Members"}));
    let from = json!({"source_type": "m", "expression": rows});
    run("table.add", json!({"name": "T", "partition": from}));
    for (c, of) in [("k", "int64"), ("q", "int64"), ("p", "decimal")] {
        run("column.add", json!({"table": "T", "name": c, "data_type": of}));
    }
    run(
        "measure.add",
        json!({"table": "T", "name": "A", "expression": "SUM(T[p])"}),
    );
    run(
        "measure.add",
        json!({"table": "T", "name": "M", "expression": "SUM(T[q])"}),
    );
    s
}

/// The rows that tie with the last of the first ones come along, from either end of a stretch
/// (<https://learn.microsoft.com/dax/topn-function-dax>).
#[test]
fn members_that_tie_with_the_last_come_along() {
    let mut s = members_of(300, 40);
    for x in [
        "SUMX(TOPN(3, FILTER(ALL(T), T[q] < c), T[q], DESC), T[k])",
        "SUMX(TOPN(3, FILTER(ALL(T), T[q] > c && T[q] <= c + 9), T[q], ASC), T[k])",
        "COUNTROWS(TOPN(9, FILTER(ALL(T), T[q] >= c - 1), T[q], ASC))",
        "CALCULATE(COUNTROWS(T), TOPN(9, FILTER(ALL(T), T[q] < c), T[q], DESC))",
        "CONCATENATEX(TOPN(8, FILTER(ALL(T), T[q] < c), T[q], DESC), T[k], \"|\", T[k])",
    ] {
        let q = format!("EVALUATE ADDCOLUMNS(VALUES(T[q]), \"a\", VAR c = T[q] RETURN {x})");
        let before: usize = super::run::between_hits().iter().sum();
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(
            super::run::between_hits().iter().sum::<usize>() > before || !ways_are_counted(),
            "{q}: not by runs"
        );
        let want = reference(&mut s, &q);
        assert!(as_the_reference(&want, &got, false), "{q}\n  {want:?}\n  {got:?}");
    }
}

/// Rows between limits chosen under filters of `CALCULATETABLE` are iterated under the filters around it: a measure of theirs is
/// that of the product shown, not of the one the rows were chosen under, whatever there are of rows and cells.
#[test]
fn a_measure_of_rows_between_limits_is_under_the_filters_around() {
    let mut s = members_of(300, 40);
    let limits = "FILTER(ALL(T[k]), T[k] <= c)";
    for x in [
        format!("SUMX(CALCULATETABLE({limits}, ALL(T[q])), [M])"),
        format!("SUMX(CALCULATETABLE({limits}, T[q] = 9), [M])"),
        format!("SUMX(CALCULATETABLE({limits}, ALL(T[q])), [M] - m)"),
        format!("SUMX(CALCULATETABLE({limits}, ALL(T[q])), COUNTROWS(VALUES(T[q])))"),
        format!("MAXX(CALCULATETABLE(TOPN(3, {limits}, T[k], DESC), ALL(T[q])), [M])"),
        format!("SUMX(TOPN(3, CALCULATETABLE({limits}, ALL(T[q])), T[k], DESC), [M])"),
        "SUMX(CALCULATETABLE(WINDOW(-9, REL, 0, REL, ALL(T[k]), ORDERBY(T[k])), ALL(T[q])), [M])".to_string(),
        format!("VAR rows = CALCULATETABLE({limits}, ALL(T[q])) RETURN SUMX(rows, [M])"),
    ] {
        let q = format!(
            "EVALUATE CALCULATETABLE(ADDCOLUMNS(ALL(T[k]), \"a\", VAR c = T[k] VAR m = [M] RETURN {x}), T[q] < 20)"
        );
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        let want = reference(&mut s, &q);
        assert!(as_the_reference(&want, &got, false), "{q}\n  {want:?}\n  {got:?}");
    }
}

/// The work of a rank among all the members, and of a sum of those between two limits, grows as the members and not as their pairs:
/// the rows a question visits tell, whatever the machine.
#[test]
fn members_among_the_others_are_not_paired() {
    let mut s = members_of(4_000, 1_009);
    let limits = "FILTER(ALL(T[k]), T[k] >= c - 900 && T[k] < c)";
    for x in [
        "RANKX(ALL(T[k]), [M])".to_string(),
        "RANKX(ALL(T), [M])".to_string(),
        format!("CALCULATE([M], {limits})"),
        format!("CALCULATE(MAX(T[q]), {limits})"),
        format!("SUMX({limits}, [M])"),
        format!("MAXX({limits}, [M])"),
        format!("COUNTROWS({limits})"),
        "CALCULATE([M], TOPN(900, FILTER(ALL(T[k]), T[k] < c), T[k], DESC))".to_string(),
        "SUMX(WINDOW(-900, REL, -1, REL, ALL(T[k]), ORDERBY(T[k])), [M])".to_string(),
        "SUMX(FILTER(ALL(T[k]), [M] >= m && [M] < m + 300), [M])".to_string(),
        "CALCULATE([M], FILTER(ALL(T[k]), [M] >= m))".to_string(),
        "CALCULATE([M], FILTER(ALL(T), T[k] >= c - 900 && T[k] < c))".to_string(),
        // (a number of the cell beside that of each member)
        "SUMX(FILTER(ALL(T[k]), [M] >= m), [M] - m)".to_string(),
        "SUMX(FILTER(ALL(T[k]), [M] >= m), m - [M])".to_string(),
        "VAR a = [A] RETURN SUMX(FILTER(ALL(T[k]), [A] >= a), [A] - a)".to_string(),
        "SUMX(ALL(T[k]), [M] - m)".to_string(),
    ] {
        let around = if x.contains("ALL(T), [M]") {
            "ALL(T)"
        } else {
            "VALUES(T[k])"
        };
        let q = format!("EVALUATE ROW(\"a\", SUMX({around}, VAR c = T[k] VAR m = [M] RETURN {x}))");
        // (four thousand members, each beside nine hundred others: 3.6 million pairs at least, read once or more; eight rows read by
        // blocks are one visited)
        let (got, why) = with_work_budget(100_000, || by_blocks(&mut s, &q));
        assert_eq!(why, None, "{q}");
        assert!(got.is_ok(), "{q}: {got:?}");
    }
}

/// Members compared by what a few kinds of cells share are put in order once for each kind, and not for each cell.
/// (Few members: the tests cut what goes past 2,048 rows.)
#[test]
fn members_ahead_in_a_few_kinds_of_cells_are_not_paired() {
    let mut by_row = members_of(160, 61);
    // (four numbers, and so four kinds of cells in a visual by member and number)
    let mut by_cell = members_of(160, 4);
    let iterated = [
        "COUNTROWS(FILTER(ALL(T[k]), [M] + [g] > m))",
        "SUMX(FILTER(ALL(T[k]), [M] + [g] > m), [M])",
        "AVERAGEX(FILTER(ALL(T[k]), [M] > m), [M] * [g])",
        "SUMX(FILTER(ALL(T[k]), [M] * [g] >= m), [M] - m)",
        "MAXX(FILTER(ALL(T[k]), [M] - [g] < m), [M])",
    ]
    .map(|x| {
        format!(
            "EVALUATE ROW(\"a\", SUMX(ADDCOLUMNS(VALUES(T[k]), \"g\", MOD(T[k], 4)), VAR m = [M] RETURN {x}))"
        )
    });
    // (in the cells of a visual by a member and what it is of, where the list goes back to what the visual shows)
    let shown = ["ALLSELECTED()", "ALLSELECTED(T[k])"].map(|all| {
        format!(
            "EVALUATE SUMMARIZECOLUMNS(T[k], T[q], \"a\", VAR m = [M] + 0 RETURN \
             COUNTROWS(FILTER(CALCULATETABLE(VALUES(T[k]), {all}), [M] + 1 > m)))"
        )
    });
    for (i, q) in iterated.into_iter().chain(shown).enumerate() {
        let s = if i < 5 { &mut by_row } else { &mut by_cell };
        let before = super::run::between_hits();
        let (got, why) = by_blocks(s, &q);
        assert_eq!(why, None, "{q}");
        assert!(
            super::run::between_hits()[3] > before[3] || !ways_are_counted(),
            "{q}: not by kinds of cells"
        );
        let want = reference(s, &q);
        assert!(as_the_reference(&want, &got, false), "{q}\n  {want:?}\n  {got:?}");
    }
}

/// Values of a dimension that the rows of a table lead to, counted in cells of any column and under any filter.
fn met(r: &mut Draw) -> String {
    let c = *r.pick::<&str>(&[
        "Prod[Name]",
        "Prod[Cat]",
        "Prod[Id]",
        "Cat[Rank]",
        "Cal[Year]",
        "Cal[Month]",
        "Sales[Tag]",
    ]);
    let x = match r.below(4) {
        0 => format!("COUNTROWS(VALUES({c}))"),
        1 => format!("COUNTROWS(DISTINCT({c}))"),
        _ => format!("DISTINCTCOUNT({c})"),
    };
    let t = *r.pick::<&str>(&[
        "Sales",
        "Sales",
        "Sales",
        "Sales",
        "Prod",
        "Cal",
        "ALL(Sales)",
        "KEEPFILTERS(Sales)",
    ]);
    let x = match r.below(6) {
        0 => format!("CALCULATE({x}, {t}, Sales[Qty] > 1)"),
        1 => format!("CALCULATE(CALCULATE({x}, {t}), Prod[Id] > 1)"),
        2 => format!("CALCULATE(CALCULATE({x}, {t}), USERELATIONSHIP(Sales[Ship], Cal[Date]))"),
        _ => format!("CALCULATE({x}, {t})"),
    };
    let g = r.pick::<&str>(&[
        "Prod[Id]",
        "Prod[Cat]",
        "Prod[Name]",
        "Sales[Tag]",
        "Sales[Qty]",
        "Cal[Year]",
        "Cal[Month]",
    ]);
    match r.below(5) {
        0 => format!("EVALUATE ROW(\"a\", {x})"),
        1 => format!(
            "EVALUATE SUMMARIZECOLUMNS({g}, TREATAS({{1, 2, 3}}, Prod[Id]), \"a\", {x}, \"u\", [Units])"
        ),
        2 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x}))"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"a\", {x}, \"u\", [Units])"),
    }
}

#[test]
fn values_that_rows_lead_to_are_counted_as_the_general_evaluator_does() {
    let before = super::run::met_hits();
    compared(wider, &[("met", met)]);
    compared(whole_of_them, &[("met", met)]);
    assert!(
        super::run::met_hits() > before + 3 || !ways_are_counted(),
        "{} among the rows",
        super::run::met_hits() - before
    );
}

/// A period is a stretch of the calendar, whatever its days: three thousand days with the year of each until it, half a million
/// days if each was written, are as many stretches.
#[test]
fn a_period_of_each_day_is_not_written_day_by_day() {
    let mut s = Session::new();
    let days: Vec<String> = (0..3_000)
        .map(|k| format!("{{Date.AddDays(#date(2015, 1, 1), {k})}}"))
        .collect();
    let rows = format!("#table(type table [d = date], {{{}}})", days.join(", "));
    let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Days"}));
    run(
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": rows}}),
    );
    run(
        "column.add",
        json!({"table": "T", "name": "d", "data_type": "dateTime"}),
    );
    for period in [
        "DATESYTD(T[d])",
        "DATESINPERIOD(T[d], MAX(T[d]), -200, DAY)",
        "PREVIOUSYEAR(T[d])",
        "DATESBETWEEN(T[d], BLANK(), MAX(T[d]))",
    ] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(T[d], \"a\", CALCULATE(COUNTROWS(T), {period}))");
        let (got, why) = with_work_budget(100_000, || by_blocks(&mut s, &q));
        assert_eq!(why, None, "{q}");
        let want = reference(&mut s, &q);
        assert!(as_the_reference(&want, &got, false), "{q}\n  {want:?}\n  {got:?}");
    }
}
