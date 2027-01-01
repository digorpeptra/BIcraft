//! Questions of place in the plan by blocks (`docs/dev/engine.md`, "One order for every question of place"), against
//! the general evaluator: the place of
//! a value, the value at a place, the first rows and those between two places, drawn together with ties, blanks, filters and
//! places that are computed.

use serde_json::json;

use super::super::same_tests::{Draw, EXACT, apart, plain, reference, wider};
use super::run::standing::{BY_CODES, FEW_ASKED};
use super::tests::{as_the_reference, by_blocks, compared};
use crate::Session;
use crate::tempdir::TempDir;

/// How many rows, or where: written, of the cell, or none.
fn some(r: &mut Draw) -> String {
    match r.below(8) {
        0..3 => (1 + r.below(4)).to_string(),
        3 => "1 + MOD(COUNTROWS(Sales), 3)".into(),
        4 => "[Units]".into(),
        5 => (*r.pick(&["0", "BLANK()", "-1", "2.7"])).into(),
        6 => "MAX(Sales[Qty])".into(),
        _ => "COUNTROWS(VALUES(Sales[Tag]))".into(),
    }
}

/// Rows, and what they may be ordered by.
fn rows(r: &mut Draw) -> (&'static str, &'static [&'static str]) {
    const SALES: &[&str] = &[
        "Sales[Qty]",
        "Sales[Tag]",
        "Sales[Weight]",
        "Sales[Paid]",
        "Sales[Amount]",
        "Sales[Date]",
        "Sales[Qty] * -1",
        "RELATED(Prod[Name])",
    ];
    const PAIRS: &[&str] = &["Sales[Tag]", "Sales[Qty]", "[u]", "[u] / 2"];
    const MEMBERS: &[&str] = &[
        "Prod[Id]",
        "Prod[Name]",
        "Prod[Price]",
        "[Units]",
        "Prod[Price] + 1",
    ];
    *r.pick(&[
        ("Sales", SALES),
        ("FILTER(Sales, Sales[Qty] > 1)", SALES),
        ("CALCULATETABLE(Sales, ALL(Prod))", SALES),
        (
            "SELECTCOLUMNS(Sales, Sales[Tag], Sales[Qty], \"u\", Sales[Weight])",
            PAIRS,
        ),
        (
            "ADDCOLUMNS(SUMMARIZE(Sales, Sales[Tag], Sales[Qty]), \"u\", CALCULATE(SUM(Sales[Weight])))",
            PAIRS,
        ),
        ("Prod", MEMBERS),
        ("ALL(Prod)", MEMBERS),
    ])
}

fn ordered(r: &mut Draw, keys: &[&str]) -> String {
    let mut out = String::new();
    for _ in 0..1 + r.below(3) {
        let by = *r.pick(&["", ", ASC", ", DESC", ", DESC"]);
        out.push_str(&format!(", {}{by}", r.pick(keys)));
    }
    out
}

/// The first rows, or those between two places, read so that their order does not matter.
fn between(r: &mut Draw) -> String {
    let (t, keys) = rows(r);
    let n = some(r);
    let t = match r.below(4) {
        0 => {
            let by = ordered(r, keys);
            format!("TOPN({n}, {t}{by})")
        }
        // (without a computed key: such ones keep their ties, and none can be skipped)
        k => {
            let plain: Vec<&str> = keys
                .iter()
                .copied()
                .filter(|k| k.ends_with(']') && *k != "[Units]" || r.chance(3))
                .collect();
            let by = if k == 3 && r.chance(20) {
                String::new()
            } else {
                ordered(r, &plain)
            };
            let ties = *r.pick(&["", "", "", ", SKIP", ", DENSE"]);
            let ties = if by.is_empty() { "" } else { ties };
            format!("TOPNSKIP({n}, {}, {t}{by}{ties})", some(r))
        }
    };
    let own = if t.contains("Prod)") || t.contains("Prod,") {
        "Prod[Id]"
    } else {
        "Sales[Qty]"
    };
    match r.below(3) {
        0 => format!("COUNTROWS({t})"),
        _ => format!("SUMX({t}, {own})"),
    }
}

/// The place of a value: of a column, of the rows of a table, counted by hand.
fn stands(r: &mut Draw, row: bool) -> String {
    let c = *r.pick(&["Sales[Qty]", "Sales[Weight]", "Sales[Paid]", "Sales[Amount]"]);
    let v = match r.below(if row { 6 } else { 5 }) {
        0 => format!("MAX({c})"),
        1 => format!("MIN({c})"),
        2 => (*r.pick(&["0", "1", "2", "BLANK()", "2.5"])).into(),
        3 => "[Units]".into(),
        4 => format!("CALCULATE(MIN({c}), ALL(Sales))"),
        _ => "Prod[Id]".into(),
    };
    let asc = *r.pick(&["", ", ASC", ", DESC", ", 1", ", [Units] - 1"]);
    let by = *r.pick(&["", ", ASC", ", DESC"]);
    let ties = *r.pick(&["", ", DENSE", ", SKIP"]);
    let ties = if by.is_empty() { "" } else { ties };
    match r.below(5) {
        0 | 1 => format!("RANK.EQ({v}, {c}{asc})"),
        2 => format!("RANKX(Sales, {c}, {v}{by}{ties})"),
        3 => format!(
            "RANKX({}, [Units], {v}{by}{ties})",
            r.pick(&["ALL(Prod)", "VALUES(Prod[Name])"])
        ),
        _ => format!("COUNTROWS(FILTER(Sales, {c} > {v})) + 1"),
    }
}

/// The value at a place: written, computed, another in each cell.
fn at(r: &mut Draw) -> String {
    let c = *r.pick(&["Sales[Qty]", "Sales[Weight]", "Sales[Paid]", "Sales[Amount]"]);
    let k = match r.below(6) {
        0 => "0.25".into(),
        1 => "DIVIDE(1, 3)".into(),
        2 => "DIVIDE(1, 1 + COUNTROWS(Sales))".into(),
        3 => "DIVIDE([Units], 7)".into(),
        4 => (*r.pick(&["0", "1", "BLANK()", "1.5", "0 / 0"])).into(),
        _ => format!("{} / 5", some(r)),
    };
    let how = *r.pick(&["INC", "EXC"]);
    match r.below(8) {
        0..3 => format!("PERCENTILE.{how}({c}, {k})"),
        3 => format!("PERCENTILEX.{how}(Sales, {c}, {k})"),
        4 => format!("PERCENTILEX.{how}(VALUES(Prod[Id]), [Units], {k})"),
        5 => {
            let t = *r.pick(&[
                "Sales",
                "Sales",
                "FILTER(Sales, Sales[Qty] > 1)",
                "FILTER(Sales, Sales[Tag] <> \"a\")",
            ]);
            let more = *r.pick(&[
                "",
                " * 2",
                " + Sales[Qty]",
                " * Sales[Weight]",
                " * RELATED(Prod[Price])",
            ]);
            match r.below(3) {
                0 => format!(
                    "PERCENTILEX.{how}({t}, {c}{more}, {})",
                    r.pick(&["0.1", "0.5", "0.9"])
                ),
                _ => format!("MEDIANX({t}, {c}{more})"),
            }
        }
        6 => format!("MEDIANX(VALUES(Prod[Name]), CALCULATE(MAX({c})))"),
        _ => format!(
            "{}({})",
            r.pick(&["AVERAGEA", "MINA", "MAXA", "MEDIAN"]),
            r.pick(&["Sales[Qty]", "Sales[Weight]", "Sales[Amount]"])
        ),
    }
}

/// One of them, in the rows of a table, in cells, or under a filter that differs by cell.
pub(super) fn place(r: &mut Draw) -> String {
    let row = r.chance(35);
    let x = match r.below(3) {
        0 => between(r),
        1 => stands(r, row),
        _ => at(r),
    };
    // (what an error would hide is seen in the other cells)
    let x = if r.chance(70) {
        format!("IFERROR({x}, -7)")
    } else {
        x
    };
    if row {
        return match r.below(3) {
            0 => format!("EVALUATE ADDCOLUMNS(Prod, \"a\", {x})"),
            _ => format!("EVALUATE ADDCOLUMNS(Prod, \"a\", CALCULATE({x}))"),
        };
    }
    let g = *r.pick(&["Prod[Name]", "Cal[Year]", "Sales[Tag]", "Cat[Name]", "Sales[Qty]"]);
    match r.below(6) {
        0 => format!("EVALUATE ROW(\"a\", {x})"),
        1 => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"u\", [Lines], \"a\", CALCULATE({x}, Prod[Id] > 1))"),
        2 => format!(
            "EVALUATE SUMMARIZECOLUMNS({g}, \"u\", [Lines], \"a\", VAR w = AVERAGE(Sales[Qty]) RETURN CALCULATE({x}, KEEPFILTERS(Sales[Qty] >= w)))"
        ),
        3 => format!(
            "EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x}, FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Sales[Date]))))"
        ),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"u\", [Lines], \"a\", {x})"),
    }
}

/// The rank of each of the rows of a table among them, or of those that have its value of another column.
pub(super) fn ranked(r: &mut Draw) -> String {
    let columns = ["Sales[Qty]", "Sales[Weight]", "Sales[Paid]", "Sales[Amount]"];
    let (x, y) = (*r.pick(&columns), *r.pick(&columns));
    let g = *r.pick(&["Sales[Tag]", "Sales[Qty]", "RELATED(Prod[Name])", "Sales[Date]"]);
    let t = *r.pick(&["Sales", "Sales", "FILTER(Sales, Sales[Qty] > 1)"]);
    let (by, ties) = (*r.pick(&["ASC", "DESC"]), *r.pick(&["DENSE", "SKIP"]));
    let k = match r.below(6) {
        0 => format!("RANKX(p, [x], , {by}, {ties})"),
        1 => format!("RANKX(p, [x], [y], {by}, {ties})"),
        2 => format!("RANKX(p, [x] * 2, , {by}, {ties})"),
        3 => format!("RANK({ties}, p, ORDERBY([x], {by}))"),
        4 => format!("RANK({ties}, p, ORDERBY([y], {by}), PARTITIONBY([g], [x]))"),
        _ => format!("RANK({ties}, p, ORDERBY([x], {by}), PARTITIONBY([g]))"),
    };
    format!(
        "DEFINE VAR p = SELECTCOLUMNS({t}, \"g\", {g}, \"x\", {x}, \"y\", {y}) EVALUATE ADDCOLUMNS(p, \"k\", {k})"
    )
}

/// Pages as the answer: their rows, not what is added up of them.
pub(super) fn pages(r: &mut Draw) -> String {
    let (n, skip) = (1 + r.below(5), r.below(6));
    let by = *r.pick(&["ASC", "DESC"]);
    let (t, keys): (&str, &[&str]) = *r.pick::<(&str, &[&str])>(&[
        ("Prod", &["Prod[Name]", "Prod[Price]", "Prod[Id]"]),
        (
            "SELECTCOLUMNS(Sales, Sales[Tag], Sales[Qty])",
            &["Sales[Tag]", "Sales[Qty]"],
        ),
        (
            "SUMMARIZECOLUMNS(Prod[Name], Sales[Tag], \"u\", [Units])",
            &["Prod[Name]", "Sales[Tag]", "[u]"],
        ),
        (
            "SELECTCOLUMNS(Sales, \"q\", Sales[Qty] * 2, \"t\", Sales[Tag])",
            &["[q]", "[t]"],
        ),
    ]);
    let (a, b) = (*r.pick(keys), *r.pick(keys));
    let t = match r.below(3) {
        0 => format!("CALCULATETABLE({t}, Prod[Id] > 1)"),
        _ => t.to_string(),
    };
    match r.below(3) {
        0 => format!("EVALUATE TOPNSKIP({n}, {skip}, {t}, {a}, {by})"),
        1 => format!("EVALUATE TOPNSKIP({n}, {skip}, {t}, {a}, {by}, {b}, ASC)"),
        _ => format!("DEFINE VAR p = {t} EVALUATE TOPNSKIP({n}, {skip}, p, {a}, {by}, {b}, DESC)"),
    }
}

#[test]
fn every_question_of_place_is_answered_as_the_general_evaluator_does() {
    compared(wider, &[("place", place), ("pages", pages), ("ranked", ranked)]);
}

/// The same over models whose rows lead to one member each, where more of them are drawn.
#[test]
fn questions_of_place_over_plain_models_are_answered_as_the_general_evaluator_does() {
    compared(plain, &[("place", place)]);
}

/// A table of `rows` rows as it is loaded, or saved and opened again: numbers that rise from a row to the next, some that do not, some with a
/// blank among them and some no double holds.
fn table(rows: i64, opened: Option<&TempDir>) -> Session {
    let rows: Vec<String> = (0..rows)
        .map(|i| {
            let blank = if i == 4 {
                "null".into()
            } else {
                (i / 3).to_string()
            };
            let far = 9_007_199_254_740_990i64.saturating_add(i);
            let large = if i + 1 == rows { 900_000_000_000_000 } else { i };
            let (id, up, any, part) = (i * 3 - 90, i / 4, i * 37 % 50, i % 7);
            format!("{{{id}, {up}.5, {any}, {blank}, {far}, {part}, {large}}}")
        })
        .collect();
    let m = format!(
        "#table(type table [Id = Int64.Type, Up = number, Any = Int64.Type, Gap = Int64.Type, Far = Int64.Type, Part = Int64.Type, Large = Currency.Type], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    let mut run = |id: &str, p| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "M", "culture": "en-US"}));
    run("table.import", json!({"name": "T", "m": m}));
    run("report.new", json!({}));
    if let Some(folder) = opened {
        let path = folder.join("standing.pbix").display().to_string();
        run("file.save_as", json!({"path": path}));
        run("file.open", json!({"path": path}));
    }
    s
}

/// (The plan answers them all first: the other evaluator leaves columns unpacked, which are then read in another way.)
fn same_as_the_reference(s: &mut Session, all: &[String]) {
    let made: Vec<_> = all.iter().map(|q| by_blocks(s, q)).collect();
    for (q, (got, why)) in all.iter().zip(made) {
        let want = reference(s, q);
        assert!(why.is_none(), "{q}: {why:?}");
        assert!(
            as_the_reference(&want, &got, false),
            "{q}\n{:?}",
            apart(&want, &got, EXACT)
        );
    }
}

const COLUMNS: [&str; 5] = ["T[Id]", "T[Up]", "T[Any]", "T[Gap]", "T[Far]"];

#[test]
fn rows_of_a_loaded_table_are_ranked_by_the_codes_that_rise_with_its_values() {
    let mut s = table(300, None);
    BY_CODES.with(|k| k.set(0));
    let mut all = Vec::new();
    for x in COLUMNS {
        for t in ["T", "FILTER(T, T[Any] > 20)"] {
            for by in ["ASC, SKIP", "DESC, SKIP", "ASC, DENSE", "DESC, DENSE"] {
                all.push(format!(
                    "DEFINE VAR p = SELECTCOLUMNS({t}, \"x\", {x}, \"y\", T[Any]) EVALUATE ADDCOLUMNS(p, \"k\", RANKX(p, [x], , {by}))"
                ));
            }
        }
    }
    same_as_the_reference(&mut s, &all);
    // (of all the rows and of some, by two columns, in each direction, either way of counting)
    assert_eq!(BY_CODES.with(std::cell::Cell::get), 16);
}

/// The few values that the cells ask the rank of are put in order, and not the rows they are ranked among.
#[test]
fn few_ranks_among_many_rows_leave_these_as_they_are() {
    let mut s = table(300, None);
    for x in COLUMNS {
        for by in ["ASC", "DESC"] {
            for q in [
                format!("EVALUATE SUMMARIZECOLUMNS(T[Part], \"a\", RANKX(T, {x} * 2, MAX({x}), {by}))"),
                format!(
                    "EVALUATE ROW(\"a\", RANKX(T, {x} * 2, 40, {by}), \"b\", RANKX(T, {x}, BLANK(), {by}))"
                ),
                format!("EVALUATE SUMMARIZECOLUMNS(T[Part], \"a\", RANK.EQ(MIN({x}), {x}, {by}))"),
            ] {
                FEW_ASKED.with(|k| k.set(0));
                same_as_the_reference(&mut s, std::slice::from_ref(&q));
                // (the store tells the values of each cell for `RANK.EQ` here)
                assert!(
                    FEW_ASKED.with(std::cell::Cell::get) > 0 || q.contains("RANK.EQ"),
                    "{q}"
                );
            }
        }
    }
}

/// What stands at a place in the same table: the least and the greatest of each cell, medians, pages near the first rows and deep.
#[test]
fn places_in_a_loaded_or_opened_table_are_those_of_the_general_evaluator() {
    let folder = TempDir::new("places");
    // (few enough rows for their codes to stay as they are, and enough for stretches of them to be passed over)
    for (rows, opened) in [(60, None), (5_000, None), (300, Some(&folder))] {
        let mut all = Vec::new();
        for x in COLUMNS {
            for (n, skip) in [(5, rows / 2), (6, rows - 8), (4, 7), (3, 0)] {
                all.extend(["ASC", "DESC"].map(|by| format!("EVALUATE TOPNSKIP({n}, {skip}, T, {x}, {by})")));
            }
        }
        for x in COLUMNS {
            all.push(format!(
                "EVALUATE SUMMARIZECOLUMNS(T[Part], \"a\", MIN({x}), \"b\", MAX({x}), \"c\", MEDIANX(T, {x}), \"d\", PERCENTILEX.INC(T, {x} * 2, 0.3))"
            ));
        }
        same_as_the_reference(&mut table(rows, opened), &all);
    }
}

/// Rows that ask for a place among none have the first one, however many they are.
#[test]
fn a_rank_among_no_row_is_the_first() {
    let mut s = table(300, None);
    let all = ["ASC", "DESC"].map(|by| {
        format!("EVALUATE ADDCOLUMNS(VALUES(T[Id]), \"k\", RANKX(FILTER(ALL(T), T[Id] > 100000), T[Up], T[Id], {by}))")
    });
    same_as_the_reference(&mut s, &all);
}

/// A row that is not of the page, and whose value is an error, makes the list one.
#[test]
fn a_page_of_made_rows_hides_no_error_of_the_others() {
    let mut s = table(300, None);
    for (x, fails) in [
        ("IF(T[Id] = 207, VALUE(\"no\"), T[Id])", true),
        ("T[Id] * IF(T[Id] = 207, VALUE(\"no\"), 2)", true),
        // (past the largest Currency an amount is told as it is, G820)
        ("T[Large] * 1000", false),
        ("T[Large] * 1000 * 0.0001", false),
        ("VALUE(IF(T[Id] = 210, \"x\", \"1\"))", true),
        // (past 128 bits it is an error)
        ("T[Large] * 1000000000000000000 * 1000", true),
        ("T[Large] * 1000000000000000000 * 1000 * 0.0001", true),
        ("SQRT(800 - T[Id])", true),
        ("SQRT(800 - T[Id]) * T[Up]", true),
        ("T[Id] * T[Up]", false),
        ("T[Far] * T[Up]", false),
    ] {
        let q = format!("EVALUATE TOPNSKIP(3, 5, SELECTCOLUMNS(T, \"a\", {x}, \"y\", T[Id]), [y], ASC)");
        same_as_the_reference(&mut s, std::slice::from_ref(&q));
        assert_eq!(reference(&mut s, &q).is_err(), fails, "{q}");
    }
}
