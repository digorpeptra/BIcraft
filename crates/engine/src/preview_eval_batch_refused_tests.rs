//! What the plan by blocks used to refuse, drawn at random against the general evaluator (`docs/dev/batch-evaluation.md`, "What
//! stays with the evaluator"): windows as tables and as filters, `SUMMARIZE` of any rows, filters that lose one of their columns,
//! groupings inside cells and rows, rows as filters under another relationship, questions about a type. None of them may be left.

use super::super::same_tests::{Draw, EXACT, agree, plain, reference, session, several, wider};
use super::super::storage_fuzz::Rng;
use super::coverage_tests::model as coverage;
use super::run::{in_cells, single_hits};
use super::tests::{Family, by_blocks, compared};

/// A measure, or an aggregation, whatever is around it.
fn value(r: &mut Rng) -> &'static str {
    r.pick::<&str>(&[
        "[Units]",
        "[Amt]",
        "[Lines]",
        "[Mean]",
        "[Net]",
        "[Shipped]",
        "[Before]",
        "[Held]",
        "[YTD]",
        "SUM(Sales[Qty])",
        "COUNTROWS(Sales)",
        "MAX(Sales[Weight])",
        "DISTINCTCOUNT(Sales[Tag])",
        "COUNTROWS(VALUES(Prod[Cat]))",
        "CALCULATE(COUNTROWS(Sales))",
        "SUM(Stock[Level])",
        "MIN(Prod[Price])",
        "COUNTROWS(Info)",
    ])
}

/// A table with the columns it may be ordered by, those of the model among them.
struct Of {
    table: String,
    cols: Vec<&'static str>,
}

fn relation(r: &mut Rng) -> Of {
    let all: &[(&str, &[&'static str])] = &[
        ("ALL(Prod[Cat], Prod[Name])", &["Prod[Cat]", "Prod[Name]"]),
        ("ALLSELECTED(Cal[Month])", &["Cal[Month]"]),
        ("ALLSELECTED(Cal[Year], Cal[Month])", &["Cal[Year]", "Cal[Month]"]),
        ("ALLSELECTED(Prod[Cat])", &["Prod[Cat]"]),
        ("ALLSELECTED(Prod[Cat], Prod[Id])", &["Prod[Cat]", "Prod[Id]"]),
        ("VALUES(Sales[Tag])", &["Sales[Tag]"]),
        ("VALUES(Prod)", &["Prod[Cat]", "Prod[Id]", "Prod[Price]"]),
        ("ALL(Sales[Tag], Sales[Paid])", &["Sales[Tag]", "Sales[Paid]"]),
        (
            "SUMMARIZE(Sales, Prod[Cat], Cal[Month])",
            &["Prod[Cat]", "Cal[Month]"],
        ),
        (
            "ADDCOLUMNS(ALL(Prod[Cat]), \"@v\", [Units])",
            &["Prod[Cat]", "[@v]"],
        ),
        (
            "ADDCOLUMNS(ALLSELECTED(Cal[Month]), \"@v\", [Lines])",
            &["Cal[Month]", "[@v]"],
        ),
        (
            "CROSSJOIN(VALUES(Cat[Key]), ALL(Sales[Paid]))",
            &["Cat[Key]", "Sales[Paid]"],
        ),
    ];
    let (table, cols) = r.pick(all);
    Of {
        table: (*table).to_string(),
        cols: cols.to_vec(),
    }
}

fn clauses(r: &mut Rng, of: &Of, rank: bool) -> String {
    let mut out = String::new();
    if r.chance(85) {
        out += &format!(", {}", of.table);
    } else if of.cols.iter().any(|c| c.starts_with('['))
        || of.table.contains("SUMMARIZE(")
        || of.table.contains("CROSS")
    {
        // (without a relation the columns are of one table)
        out += &format!(", {}", of.table);
    }
    let named = out.is_empty();
    if named || rank || r.chance(85) {
        let mut keys = Vec::new();
        for _ in 0..1 + r.below(2) {
            let mut k = (*r.pick(&of.cols)).to_string();
            if !named && r.chance(12) {
                k = value(r).to_string();
            }
            k += r.pick::<&str>(&["", "", ", ASC", ", DESC", ", DESC"]);
            if k.contains("SC") && r.chance(25) {
                k += r.pick::<&str>(&[", FIRST", ", LAST", ", DEFAULT"]);
            }
            keys.push(k);
        }
        out += &format!(", ORDERBY({})", keys.join(", "));
    }
    if r.chance(15) {
        out += r.pick::<&str>(&[", KEEP", ", FIRST", ", LAST"]);
    }
    if r.chance(35) {
        out += &format!(", PARTITIONBY({})", r.pick(&of.cols));
    }
    if !named && r.chance(8) {
        out += &format!(", MATCHBY({})", r.pick(&of.cols));
    }
    out
}

/// A window as a table.
pub(super) fn window(r: &mut Rng) -> String {
    let of = relation(r);
    let place = |r: &mut Rng| {
        (*r.pick(&[
            "-1",
            "-1",
            "1",
            "2",
            "0",
            "-2",
            "3",
            "BLANK()",
            "[Lines] - 2",
            "MAX(Cal[Month]) - 3",
        ]))
        .to_string()
    };
    match r.below(3) {
        0 => {
            let k = place(r);
            format!("OFFSET({k}{})", clauses(r, &of, false))
        }
        1 => {
            let k = place(r);
            format!("INDEX({k}{})", clauses(r, &of, false))
        }
        _ => {
            let kind = |r: &mut Rng| *r.pick(&["", ", REL", ", ABS", ", ABS"]);
            let (a, b) = (place(r) + kind(r), place(r) + kind(r));
            // (a bound whose kind is not said is followed by its place)
            let empty = |s: String| {
                if s.contains("REL") || s.contains("ABS") {
                    s
                } else {
                    s + ", REL"
                }
            };
            format!("WINDOW({}, {}{})", empty(a), empty(b), clauses(r, &of, false))
        }
    }
}

fn around(r: &mut Rng, items: &str) -> String {
    let by = *r.pick(&[
        "Cal[Month]",
        "Prod[Cat]",
        "Cal[Year], Cal[Month]",
        "Prod[Cat], Prod[Name]",
        "Sales[Tag]",
        "Prod[Id]",
        "Cat[Key], Sales[Paid]",
    ]);
    match r.below(5) {
        0 => format!("EVALUATE ROW({items})"),
        1 => {
            let first = by.split(", ").next().unwrap_or(by);
            format!("EVALUATE ADDCOLUMNS(VALUES({first}), {items})")
        }
        2 => format!(
            "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({}, \"sub\"), {items})",
            by.split(", ").next().unwrap_or(by)
        ),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, {items})"),
    }
}

fn windows(r: &mut Draw) -> String {
    let w = window(r);
    let v = value(r);
    let x = match r.below(7) {
        0 | 1 => format!("CALCULATE({v}, {w})"),
        2 => format!("SUMX({w}, {v})"),
        3 => format!("COUNTROWS({w})"),
        4 => format!("CALCULATE({v}, KEEPFILTERS({w}))"),
        5 => {
            let of = relation(r);
            let f = *r.pick(&["ROWNUMBER(", "RANK(DENSE", "RANK(SKIP", "RANK("]);
            let c = clauses(r, &of, true);
            let c = if f.ends_with('(') {
                c.trim_start_matches(", ").to_string()
            } else {
                c
            };
            format!("{f}{c})")
        }
        _ => format!("VAR w = {w} RETURN COUNTROWS(w) + CALCULATE({v}, w)"),
    };
    around(r, &format!("\"v\", {x}"))
}

fn table_of_sales(r: &mut Rng) -> &'static str {
    r.pick::<&str>(&[
        "Sales",
        "FILTER(Sales, Sales[Qty] > 0)",
        "ADDCOLUMNS(Sales, \"x\", Sales[Qty] * 2)",
        "ADDCOLUMNS(FILTER(Sales, Sales[Paid]), \"x\", RELATED(Prod[Price]))",
        "TOPN(9, Sales, Sales[Qty], DESC, Sales[Weight], ASC)",
        "CALCULATETABLE(Sales, Prod[Price] > 0)",
        "Stock",
    ])
}

fn grouped(r: &mut Draw) -> String {
    let t = table_of_sales(r);
    let mut by = vec![*r.pick(&["Prod[Cat]", "Cat[Name]", "Cal[Month]", "Prod[Name]", "Cal[Year]"])];
    if r.chance(40) {
        by.push(if t == "Stock" {
            "Stock[Prod]"
        } else {
            r.pick::<&str>(&["Sales[Tag]", "Sales[Paid]", "Sales[Prod]"])
        });
    }
    let own = if t.contains("\"x\"") { "[x]" } else { "1" };
    let mut items = String::new();
    for i in 0..1 + r.below(2) {
        let v = value(r);
        let x = match r.below(5) {
            0 => format!("CALCULATE({v}, ALL(Prod))"),
            1 => format!(
                "{v} + {}",
                if t == "Stock" {
                    "SUM(Stock[Level])"
                } else {
                    "SUM(Sales[Qty])"
                }
            ),
            2 => format!("CALCULATE({v}, REMOVEFILTERS(Sales[Tag]))"),
            _ => v.to_string(),
        };
        items += &format!(", \"v{i}\", {x}");
    }
    let by = by.join(", ");
    match r.below(6) {
        0 => format!("EVALUATE SUMMARIZE({t}, ROLLUP({by}){items})"),
        1 => format!(
            "EVALUATE SUMMARIZE({t}, {by}, \"n\", COUNTROWS({}))",
            if t == "Stock" { "Stock" } else { "Sales" }
        ),
        2 => format!(
            "EVALUATE ADDCOLUMNS(VALUES(Prod[Cat]), \"s\", SUMX(SUMMARIZE(CALCULATETABLE({t}), {by}{items}), [v0]))"
        ),
        3 if own == "[x]" => format!("EVALUATE GROUPBY({t}, {by}, \"g\", SUMX(CURRENTGROUP(), {own}))"),
        3 => format!("EVALUATE GROUPBY({t}, {by}, \"g\", COUNTX(CURRENTGROUP(), 1))"),
        _ => format!("EVALUATE SUMMARIZE({t}, {by}{items})"),
    }
}

/// Filters on several columns, or rows, some of whose columns another argument, further in, takes away.
fn lessened(r: &mut Draw) -> String {
    let of = *r.pick(&[
        "FILTER(ALL(Prod[Cat], Prod[Name]), Prod[Name] <> \"x\" || Prod[Cat] = \"K0\")",
        "TREATAS({(\"K0\", \"ab\"), (\"k1\", \"x\"), (\"K2 B\", \"é\")}, Prod[Cat], Prod[Name])",
        "TOPN(3, SUMMARIZE(Sales, Prod[Cat], Prod[Name]), [Units])",
        "FILTER(Prod, Prod[Price] > 0)",
        "TOPN(4, Prod, [Lines], DESC, Prod[Id])",
        "FILTER(VALUES(Prod), [Units] > 1)",
        "FILTER(Sales, Sales[Qty] >= AVERAGE(Sales[Qty]))",
        "TOPN(5, Sales, Sales[Weight], DESC, Sales[Qty], DESC, Sales[Amount])",
        "SUMMARIZE(Sales, Prod[Cat], Cal[Month])",
        "FILTER(CROSSJOIN(VALUES(Prod[Cat]), VALUES(Cal[Month])), [Lines] > 1)",
        "TREATAS({(\"K0\", 1), (\"é\", 2), (\"k1\", 3)}, Prod[Cat], Cal[Month])",
        "FILTER(Cat, [Lines] > 2)",
    ]);
    let free = *r.pick(&[
        "ALL(Prod[Name])",
        "ALL(Prod[Cat])",
        "REMOVEFILTERS(Prod[Id])",
        "ALLEXCEPT(Prod, Prod[Name])",
        "ALLEXCEPT(Prod, Prod[Cat])",
        "ALL(Sales[Tag])",
        "ALL(Cal[Month])",
        "ALL(Cat)",
        "ALLSELECTED(Prod[Cat])",
        "ALLSELECTED(Prod)",
        "ALLSELECTED()",
        "Prod[Name] = \"ab\"",
        "KEEPFILTERS(Prod[Cat] = \"K0\")",
        "USERELATIONSHIP(Sales[Ship], Cal[Date])",
        "CROSSFILTER(Sales[Prod], Prod[Id], NONE)",
        "REMOVEFILTERS(Sales[Qty])",
    ]);
    let v = value(r);
    let inner = format!("CALCULATE({v}, {free})");
    let x = match r.below(5) {
        0 | 1 => format!("CALCULATE({inner}, {of})"),
        2 => format!("SUMX({of}, {inner})"),
        3 => format!("CALCULATE({inner}, {of}, KEEPFILTERS(Prod[Name] <> \"x\"))"),
        _ => format!("MAXX({of}, CALCULATE({v}, {free}, {of}))"),
    };
    around(r, &format!("\"v\", {x}"))
}

/// Groupings, lists and sets inside cells and rows, and values asked about.
fn nested(r: &mut Draw) -> String {
    let v = value(r);
    let by = *r.pick(&["Prod[Cat]", "Cal[Month]", "Sales[Tag]", "Prod[Cat], Cal[Year]"]);
    let one = *r.pick(&["Sales[Tag]", "Prod[Cat]", "Cal[Month]"]);
    let x = match r.below(17) {
        0 => format!("SUMX(SUMMARIZECOLUMNS({by}, \"@x\", {v}), [@x])"),
        1 => format!("COUNTROWS(FILTER(SUMMARIZECOLUMNS({by}, FILTER(VALUES(Prod[Cat]), Prod[Cat] <> \"K0\"), \"@x\", {v}), [@x] > 1))"),
        2 => format!("VAR t = VALUES({one}) RETURN SUMX(SUMMARIZECOLUMNS({one}, t, \"@x\", {v}), [@x])"),
        3 => "COUNTROWS(FILTER(Sales, (Sales[Tag], Sales[Paid]) IN {(\"ab\", TRUE()), (\"x\", FALSE())}))".to_string(),
        4 => "COUNTROWS(FILTER(Prod, (Prod[Cat], Prod[Id]) IN SUMMARIZE(Sales, Prod[Cat], Prod[Id])))".to_string(),
        5 => format!("SUMX(VALUES(Sales[Qty]), IF(Sales[Qty] IN {{[Lines], {v}, 1}}, 1))"),
        6 => format!("MAXX({{{v}, [Units], 3}}, [Value])"),
        7 => format!("COUNTROWS(UNION(VALUES(Sales[Tag]), VALUES({})))", r.pick(&["Prod[Name]", "Cat[Name]", "Sales[Tag]"])),
        8 => "CONCATENATEX(INTERSECT(SELECTCOLUMNS(Sales, \"a\", Sales[Tag] & \"\"), VALUES(Prod[Name])), [a], \",\", [a])".to_string(),
        9 => format!("CALCULATE({v}, DATEADD(Cal[Date], [Lines] - 3, {}))", r.pick(&["DAY", "MONTH"])),
        10 => format!(
            "SUMX(SELECTCOLUMNS(Prod, \"a\", Prod[Cat], \"b\", Prod[Cat], \"c\", Prod[Id]), {v})"
        ),
        11 => format!(
            "SUMX(CROSSJOIN(SELECTCOLUMNS(VALUES({one}), \"a\", {one}), SELECTCOLUMNS(ALL({one}), \"b\", {one})), {v})"
        ),
        12 => format!("SUMX(VALUES({one}), COUNTROWS(ALLSELECTED(Prod[Cat], Prod[Name])))"),
        13 => format!(
            "COUNTROWS(FILTER(Sales, {}({}))) + 0 * {v}",
            r.pick(&["ISINT64", "ISDOUBLE", "ISCURRENCY", "ISINTEGER", "ISNUMERIC", "ISDECIMAL"]),
            r.pick(&["Sales[Qty]", "Sales[Weight]", "Sales[Amount]", "Sales[Tag]", "Sales[Qty] * 1.5", "Sales[Date]"]),
        ),
        14 | 15 => {
            // (its reader sees of a subtotal the columns it reads)
            let t = *r.pick(&[
                "SUMMARIZE(Sales, ROLLUP(Prod[Cat], Sales[Tag]))",
                "SUMMARIZE(Sales, ROLLUP(Prod[Cat], Sales[Tag]), \"n\", ISSUBTOTAL(Prod[Cat]))",
                "SUMMARIZE(Sales, Sales[Paid], ROLLUP(Prod[Cat]), \"n\", SUM(Sales[Qty]))",
                "FILTER(SUMMARIZE(Sales, ROLLUP(Prod[Cat], Sales[Tag])), Prod[Cat] <> \"K0\")",
                "ADDCOLUMNS(SUMMARIZE(Sales, ROLLUP(Prod[Cat], Sales[Tag])), \"m\", Prod[Cat] & \"!\")",
                "TOPN(4, SUMMARIZE(Sales, ROLLUP(Prod[Cat], Sales[Tag])), Prod[Cat])",
            ]);
            let read = *r.pick(&["COUNTROWS(t)", "SUMX(t, 1)", "COUNTROWS(DISTINCT(t))",
                "CONCATENATEX(t, Prod[Cat], \"-\", Prod[Cat])", "CONCATENATEX(t, Prod[Cat], \"-\")", "COUNTROWS(FILTER(t, Prod[Cat] > \"K\"))",
                "COUNTROWS(SELECTCOLUMNS(t, \"a\", Prod[Cat]))"]);
            match r.chance(50) {
                true => format!("VAR t = {t} RETURN {read}"),
                false => read.replace("(t", &format!("({t}")),
            }
        }
        _ => format!("CONCATENATEX(DISTINCT(Sales), {}, \"-\")", r.pick(&["Sales[Tag]", "Sales[Qty]"])),
    };
    around(r, &format!("\"v\", {x}"))
}

pub(super) const REFUSED: &[Family] = &[
    ("windows", windows),
    ("grouped", grouped),
    ("lessened", lessened),
    ("nested", nested),
];

#[test]
fn what_was_refused_answers_as_the_general_evaluator() {
    compared(wider, REFUSED);
}

#[test]
fn what_was_refused_with_several_members_answers_as_the_general_evaluator() {
    compared(|r| several(r, false), REFUSED);
}

#[test]
fn what_was_refused_held_to_roles_answers_as_the_general_evaluator() {
    compared(|r| several(r, true), REFUSED);
}

#[test]
fn what_was_refused_under_calculation_items_answers_as_the_general_evaluator() {
    compared(coverage, REFUSED);
}

#[test]
fn what_was_refused_of_plain_models_answers_as_the_general_evaluator() {
    compared(plain, REFUSED);
}

/// What reports ask most of these is asked for all the cells at once; the rest is asked cell by cell, which is right and slow.
#[test]
fn what_reports_ask_is_not_asked_row_by_row() {
    let mut s = session(&plain(&mut Rng(12_050)));
    let cells = "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", ";
    let before = in_cells();
    for (x, together) in [
        // windows, as filters and as tables
        (
            "CALCULATE([Units], OFFSET(-1, ALLSELECTED(Cal[Month]), ORDERBY(Cal[Month])))",
            true,
        ),
        (
            "CALCULATE([Units], WINDOW(1, ABS, 0, REL, ALLSELECTED(Cal[Month]), ORDERBY(Cal[Month])))",
            true,
        ),
        // a filter that loses one of its columns, and rows under another relationship
        (
            "CALCULATE(CALCULATE([Units], ALL(Prod[Name])), TREATAS({(\"K0\", \"ab\")}, Prod[Cat], Prod[Name]))",
            true,
        ),
        (
            "CALCULATE(CALCULATE([Units], USERELATIONSHIP(Sales[Ship], Cal[Date])), FILTER(Sales, Sales[Qty] > 0))",
            true,
        ),
        // the rows of each group
        ("SUMX(SUMMARIZE(Sales, Prod[Cat], \"@x\", [Units]), [@x])", true),
        // a grouping in each cell
        ("SUMX(SUMMARIZECOLUMNS(Prod[Cat], \"@x\", [Units]), [@x])", true),
        (
            "MAXX(SUMMARIZECOLUMNS(Prod[Cat], Sales[Tag], \"@x\", [Units]), [@x])",
            true,
        ),
        // with a filter or subtotals of its own, or by the column of the cells
        (
            "SUMX(SUMMARIZECOLUMNS(Prod[Cat], TREATAS({\"ab\", \"K0\"}, Sales[Tag]), \"@x\", [Units]), [@x])",
            true,
        ),
        (
            "SUMX(SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Prod[Cat], \"all\"), \"@x\", [Units]), [@x])",
            true,
        ),
        (
            "SUMX(SUMMARIZECOLUMNS(Cal[Month], Prod[Cat], \"@x\", [Units]), [@x])",
            true,
        ),
        // the best pairs of columns of two tables in each cell, as a filter
        (
            "CALCULATE(COUNTROWS(Sales), TOPN(3, SUMMARIZE(Sales, Prod[Cat], Prod[Name], Sales[Tag]), [Units]))",
            true,
        ),
        (
            "CALCULATE(MAX(Sales[Qty]), TOPN(3, SUMMARIZE(Sales, Prod[Cat], Sales[Tag]), [Units]))",
            true,
        ),
    ] {
        let q = format!("{cells}{x})");
        single_hits();
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        let alone = single_hits();
        assert_eq!(alone.is_empty(), together, "{q}: {alone:?}");
        assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}");
    }
    assert!(in_cells() >= before + 5);
}

/// Rows of a table without a key as a filter, in cells that several of its rows lead to, are asked for all the cells at once.
#[test]
fn rows_without_a_key_that_filter_another_table_are_not_asked_row_by_row() {
    let mut alone = std::collections::BTreeMap::new();
    for seed in 0..12u64 {
        let d = several(&mut Rng(923_000 + seed), false);
        let mut s = session(&d);
        for table in ["Sales", "Stock", "Plans"] {
            for g in ["Prod[Name]", "Cal[Year]", "Team[Squad]"] {
                for t in [
                    format!("FILTER({table}, [Units] > 0)"),
                    format!("TOPN(2, {table}, [Units])"),
                ] {
                    let q = format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"v\", CALCULATE([Units], {t}))");
                    single_hits();
                    by_blocks(&mut s, &q).0.ok();
                    for (why, n) in single_hits() {
                        *alone.entry(why).or_insert(0) += n;
                    }
                }
            }
        }
    }
    for why in [
        "a column that rows do not lead to one value of",
        "rows of a table without a key that filter another",
    ] {
        assert_eq!(alone.get(why), None, "{alone:?}");
    }
}
