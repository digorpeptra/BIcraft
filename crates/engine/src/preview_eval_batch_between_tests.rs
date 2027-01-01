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
    match r.below(12) {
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
                "[Mean]"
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
    match r.below(6) {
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
    use super::super::storage::batch_lists::TREES;
    let trees = TREES.with(std::cell::Cell::get);
    let before = super::run::between_hits();
    compared(wider, &[("members", members)]);
    let after = super::run::between_hits();
    let ways: Vec<usize> = after.iter().zip(before).map(|(a, b)| a - b).collect();
    // (as filters, folded, and written out, whatever the seed)
    let trees = TREES.with(std::cell::Cell::get) - trees;
    assert!(
        ways.iter().all(|n| *n > 3) && trees > 0 || !ways_are_counted(),
        "{ways:?}, {trees} from a tree"
    );
}

#[test]
fn members_among_the_others_answer_under_calculation_groups_and_roles() {
    compared(whole_of_them, &[("members", members)]);
}

/// A table of the members `0..m`, each with one of `values` numbers.
fn members_of(m: usize, values: usize) -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..m)
        .map(|k| format!("{{{k}, {}}}", (k * 7919) % values))
        .collect();
    let rows = format!(
        "#table(type table [k = Int64.Type, q = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Members"}));
    let from = json!({"source_type": "m", "expression": rows});
    run("table.add", json!({"name": "T", "partition": from}));
    for c in ["k", "q"] {
        run(
            "column.add",
            json!({"table": "T", "name": c, "data_type": "int64"}),
        );
    }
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
