//! Filters that differ by cell, against the general evaluator: rows of a table kept by conditions and given to `CALCULATE`, columns
//! compared with a value of each cell or member, on any table and by columns that rows lead to several members of. `BICRAFT_FUZZ_CASES` and
//! `BICRAFT_FUZZ_SEED` run more or others.

use super::super::same_tests::{Draw, plain, reference, session, several, wider};
use super::super::storage_fuzz::Rng;
use super::run::expressions::expression_hits;
use super::run::way_hits;
use super::tests::{Seen, as_the_reference, by_blocks, compared, test, two_groups, value};

/// What is filtered where a condition is judged: the same for each row, and not for each cell.
const FILTERED: &[&str] = &[
    "ISFILTERED(Prod[Cat])",
    "NOT ISFILTERED(Prod)",
    "ISCROSSFILTERED(Sales[Prod])",
    "ISFILTERED(Sales[Tag])",
    "NOT ISCROSSFILTERED(Cal[Date])",
];

/// A condition on the rows of the sales, some of them with the value `m` of what is around.
fn condition(r: &mut Draw) -> String {
    let c = Seen::sales();
    let x = *r.pick(&[
        "Sales[Qty]",
        "Sales[Amount]",
        "Sales[Weight]",
        "Sales[Date]",
        "Sales[Tag]",
    ]);
    let op = *r.pick(&["<", ">", ">=", "<=", "=", "==", "<>"]);
    let beside = match x {
        "Sales[Date]" => "d",
        "Sales[Tag]" => "t",
        _ => "m",
    };
    match r.below(9) {
        0 => test(r, &c, 1),
        1 => format!("Sales[Qty] > {}", r.below(4)),
        2 => format!("Sales[Qty] * Sales[Weight] > {}", r.below(6)),
        3 => format!("Sales[Qty] > {} && {x} {op} {beside}", r.below(3)),
        4 => format!("{beside} {op} {x} && Sales[Amount] > m"),
        5 => format!("RELATED(Cat[Rank]) > {} && {x} {op} {beside}", r.below(4)),
        6 => format!("Sales[Qty] * 2 {op} m"),
        7 => format!("{x} {op} {beside} && {}", r.pick(FILTERED)),
        _ => format!("{x} {op} {beside}"),
    }
}

/// A measure of a cell under one of these filters.
fn under(r: &mut Draw) -> String {
    let v = value(r);
    let rows = condition(r);
    let (keep, end) = *r.pick(&[("KEEPFILTERS(", ")"), ("", "")]);
    let x = *r.pick(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]);
    let agg = *r.pick(&[
        "SUM",
        "AVERAGE",
        "MIN",
        "MAX",
        "COUNT",
        "DISTINCTCOUNT",
        "COUNTBLANK",
    ]);
    let of = match r.chance(50) {
        true => v,
        false => format!("{agg}({x})"),
    };
    let op = *r.pick(&["<", ">", ">=", "<=", "=", "=="]);
    let team = r.has_many() && r.chance(30);
    let number = match team {
        true => "Team[Size]",
        false => *r.pick(&[
            "Prod[Price]",
            "Cat[Rank]",
            "Cal[Month]",
            "Sales[Qty]",
            "Sales[Amount]",
            "Sales[Weight]",
        ]),
    };
    let measure = match r.below(12) {
        10 => format!("CALCULATE({of}, FILTER(FILTER(Sales, {rows}), Sales[Qty] {op} AVERAGE(Sales[Qty])))"),
        11 => format!("COUNTROWS(FILTER(FILTER(Sales, Sales[Qty] > AVERAGE(Sales[Qty])), {rows}))"),
        9 => format!(
            "CALCULATE({of}, FILTER(Sales, {rows}), FILTER(Sales, {}))",
            condition(r)
        ),
        0 | 1 => format!("CALCULATE({of}, {keep}FILTER(Sales, {rows}){end})"),
        2 => format!("VAR k = FILTER(Sales, {rows}) RETURN CALCULATE({of}, k)"),
        3 => format!("COUNTROWS(FILTER(Sales, {rows}))"),
        4 => format!(
            "{}(FILTER(Sales, {rows}), {x})",
            r.pick(&["SUMX", "AVERAGEX", "MINX", "MAXX"])
        ),
        5 => format!("CALCULATE({of}, {keep}Cal[Date] {op} d{end})"),
        6 => {
            let all = *r.pick(&["ALL", "ALLSELECTED", "ALLSELECTED"]);
            let (c, of_c) = *r.pick(&[("Cal[Date]", "d"), ("Cal[Date]", "MAX(Cal[Date])"), (number, "m")]);
            format!("CALCULATE({of}, {keep}FILTER({all}({c}), {c} {op} {of_c}){end})")
        }
        _ => format!("CALCULATE({of}, {keep}{number} {op} m{end})"),
    };
    let of_m = match r.below(4) {
        0 => format!("CALCULATE(AVERAGE({x}))"),
        1 => format!("CALCULATE(MAX({number}))"),
        2 => format!("CALCULATE(AVERAGE({number}))"),
        _ => format!("CALCULATE(MIN({number})) + {}", r.below(3)),
    };
    format!(
        "VAR m = {of_m} VAR d = CALCULATE(MAX(Sales[Date])) VAR t = CALCULATE(MAX(Sales[Tag])) RETURN {measure}"
    )
}

/// Such a measure in the cells of a visual, or added up over members in them.
pub(super) fn conditions(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let g = match r.has_many() && r.chance(25) {
        true => *r.pick(&["Team[Tag]", "Team[Squad]", "Team[Size]"]),
        false => g,
    };
    let of = under(r);
    let of = match r.below(3) {
        0 => format!(
            "{}(VALUES({k}), {of})",
            r.pick(&["SUMX", "AVERAGEX", "MAXX", "COUNTX"])
        ),
        _ => of,
    };
    match r.below(8) {
        6 => format!(
            "EVALUATE SUMMARIZECOLUMNS({g}, FILTER(ALL(Cal[Month]), Cal[Month] > {}), \"a\", {of})",
            r.below(9)
        ),
        7 => format!(
            "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS({g}, \"a\", {of}), Cal[Month] > {}, Sales[Qty] > 1)",
            r.below(9)
        ),
        0 => format!("EVALUATE ROW(\"a\", {of})"),
        1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({of}))"),
        2 => format!("EVALUATE SUMMARIZECOLUMNS({g}, {k}, \"a\", {of})"),
        3 => format!(
            "EVALUATE SUMMARIZECOLUMNS({g}, TREATAS({{\"ab\", \"x\", BLANK()}}, Sales[Tag]), \"a\", {of})"
        ),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"a\", {of})"),
    }
}

/// Two filters made of rows of one table are still rows where they meet: another relationship does not lead them elsewhere.
#[test]
fn rows_that_meet_as_filters_stay_rows() {
    let mut s = session(&wider(&mut Rng(141_033_473_001)));
    let q = "EVALUATE ROW(\"a\", CALCULATE([Shipped], FILTER(Sales, Sales[Qty] > 0), FILTER(Sales, Sales[Qty] > 1)))";
    let (got, _) = by_blocks(&mut s, q);
    assert!(as_the_reference(&reference(&mut s, q), &got, false), "{got:?}");
}

#[test]
fn filters_that_differ_by_cell_answer_as_the_general_evaluator() {
    compared(wider, &[("conditions", conditions)]);
}

#[test]
fn filters_that_differ_by_cell_and_reach_several_members_answer_as_the_general_evaluator() {
    compared(|r| several(r, false), &[("conditions", conditions)]);
}

#[test]
fn filters_that_differ_by_cell_held_to_roles_answer_as_the_general_evaluator() {
    compared(|r| several(r, true), &[("conditions", conditions)]);
}

/// Days that the periods of no cell tell apart are one group of the scan, and the answers are those of the days.
#[test]
fn days_that_no_period_tells_apart_are_read_together() {
    use super::super::storage::batch_lists::STRETCHED;
    let before = STRETCHED.with(std::cell::Cell::get);
    for seed in [12_053, 12_054, 12_055] {
        let mut s = session(&plain(&mut Rng(seed)));
        for by in ["Prod[Name], Cal[Month]", "Cal[Month], Sales[Tag]"] {
            for of in [
                "SUM(Sales[Qty])",
                "MAX(Sales[Amount])",
                "DISTINCTCOUNT(Sales[Prod])",
                "AVERAGE(Sales[Weight])",
            ] {
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS({by}, \"a\", CALCULATE({of}, FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date]) && \
                     Cal[Date] > MAX(Cal[Date]) - 40)))"
                );
                let (got, why) = by_blocks(&mut s, &q);
                assert_eq!(why, None, "{q}");
                assert!(
                    as_the_reference(&reference(&mut s, &q), &got, false),
                    "{seed} {q}"
                );
            }
        }
    }
    assert!(STRETCHED.with(std::cell::Cell::get) > before);
}

/// Each way of keeping a condition is taken for what it is made for: no pair of a row and a cell is made.
#[test]
fn conditions_of_cells_make_no_pairs() {
    let d = plain(&mut Rng(12_053));
    let mut s = session(&d);
    let cells = |x: &str| format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", {x})");
    let asked = [
        (
            0,
            cells("CALCULATE(SUM(Sales[Qty]), FILTER(Sales, Sales[Qty] > 1))"),
        ),
        (
            0,
            cells("CALCULATE(SUM(Sales[Qty]), FILTER(Sales, Sales[Qty] * Sales[Weight] > 2))"),
        ),
        (
            1,
            cells("CALCULATE(SUM(Sales[Qty]), FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Sales[Date])))"),
        ),
        (
            2,
            cells(
                "VAR m = MIN(Sales[Qty]) RETURN CALCULATE(SUM(Sales[Qty]), Sales[Qty] > m, Sales[Weight] > m)",
            ),
        ),
    ];
    for (way, q) in asked {
        let before = way_hits();
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(way_hits()[way] > before[way], "{q}: {:?}", way_hits());
        assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
    }
}

/// A running total over the days shown is one scan by day, as one over all days is: no day is compared with each of the others.
#[test]
fn running_totals_over_what_is_shown_compare_no_two_days() {
    let mut s = session(&plain(&mut Rng(12_053)));
    for (shown, all) in [
        ("", "ALL"),
        ("", "ALLSELECTED"),
        ("FILTER(ALL(Cal[Month]), Cal[Month] > 2), ", "ALLSELECTED"),
    ] {
        for condition in ["Cal[Date] <= MAX(Cal[Date])", "MIN(Cal[Date]) < Cal[Date]"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Cal[Date], {shown}\"a\", CALCULATE(SUM(Sales[Qty]), FILTER({all}(Cal[Date]), {condition})))"
            );
            let before = way_hits()[1];
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None, "{q}");
            assert!(way_hits()[1] > before, "{q}: {:?}", way_hits());
            assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
        }
    }
}

/// A running total of amounts is made as the rows are gone through once, like one of numbers.
#[test]
fn running_totals_of_amounts_go_through_the_rows_once() {
    let d = plain(&mut Rng(12_053));
    let mut s = session(&d);
    for f in ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"] {
        let q = format!(
            "DEFINE VAR p = SUMMARIZECOLUMNS(Prod[Name], Prod[Cat], \"v\", SUM(Sales[Amount])) EVALUATE ADDCOLUMNS(p, \"a\", \
             VAR c = Prod[Cat] VAR v = [v] RETURN {f}(FILTER(p, Prod[Cat] = c && [v] >= v), [v]))"
        );
        let before = way_hits()[3];
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(way_hits()[3] > before, "{q}: {:?}", way_hits());
        assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
    }
}

/// An expression of one column of rows that lead to several members is computed once a value, and its rows are read once.
#[test]
fn expressions_of_rows_with_several_members_make_no_pairs() {
    let mut s = session(&several(&mut Rng(302_164), false));
    for f in ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"] {
        for x in [
            "IFERROR(VALUE(RIGHT(Sales[Tag], 1)), 0)",
            "IF(Sales[Qty] > 1, Sales[Qty] * 2)",
        ] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS(Team[Squad], \"a\", {f}(Sales, {x}))");
            // (the store takes some of them whole: it is asked first)
            let hits = || way_hits()[2] + expression_hits();
            let before = hits();
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None, "{q}");
            assert!(hits() > before, "{q}: {:?}", way_hits());
            assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
        }
    }
}

/// Values that come together in many rows are counted first, and each combination is given to its cells once: the sums are those of
/// the rows, decimal numbers and blanks included.
#[test]
fn combinations_of_values_are_counted_before_the_cells() {
    let mut s = crate::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "M"})).unwrap();
    let m = "Table.FromColumns({List.Transform({1..70000}, each if Number.Mod(_, 53) = 0 then null else Number.Mod(_ * 7, 53) * 0.1 - 2), \
             List.Transform({1..70000}, each Number.Mod(_, 5)), List.Transform({1..70000}, each Number.Mod(_ * 11, 17))}, \
             type table [x = number, g = Int64.Type, y = Int64.Type])";
    s.execute("table.import", &serde_json::json!({"name": "T", "m": m}))
        .unwrap();
    for of in [
        "SUM(T[x])",
        "AVERAGE(T[x])",
        "MIN(T[x])",
        "COUNTROWS(T)",
        "SUM(T[y])",
    ] {
        for kept in ["T[x] > w", "T[x] > w, T[y] > w"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(T[g], \"a\", VAR w = AVERAGE(T[x]) RETURN CALCULATE({of}, {}))",
                kept.split(", ")
                    .map(|k| format!("KEEPFILTERS({k})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let before = way_hits()[4];
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None, "{q}");
            assert!(kept.len() < 10 || way_hits()[4] > before, "{q}: {:?}", way_hits());
            assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
        }
    }
}

/// Decimal numbers nearly all different are compared with the limits of a cell where the rows are: a blank as zero, where the
/// condition keeps it.
#[test]
fn numbers_one_a_row_are_compared_with_the_limits_of_their_cell() {
    let mut s = crate::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "M"})).unwrap();
    let m = "Table.FromColumns({List.Transform({1..70000}, each if Number.Mod(_, 97) = 0 then null else _ * 0.37 - 9000), \
             List.Transform({1..70000}, each Number.Mod(_, 5))}, type table [x = number, g = Int64.Type])";
    s.execute("table.import", &serde_json::json!({"name": "T", "m": m}))
        .unwrap();
    for op in [">", "<", "<="] {
        for w in ["AVERAGE(T[x])", "MIN(T[x]) + T0", "0"] {
            let w = w.replace("T0", "8000");
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(T[g], \"a\", VAR w = {w} RETURN CALCULATE(COUNTROWS(T), KEEPFILTERS(T[x] {op} w)), \
                 \"b\", VAR w = {w} RETURN CALCULATE(SUM(T[x]), KEEPFILTERS(T[x] {op} w)))"
            );
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None, "{q}");
            assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
        }
    }
}

/// Whole numbers and amounts nearly all different, some of them blank, by a member of a few rows and a group.
fn many_numbers() -> crate::Session {
    let mut s = crate::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "M"})).unwrap();
    let m = "Table.FromColumns({List.Transform({1..1500}, each if Number.Mod(_, 97) = 0 then null else Number.Mod(_ * 7919, 100003) - 40000), \
             List.Transform({1..1500}, each if Number.Mod(_, 89) = 0 then null else (Number.Mod(_ * 104729, 1000003) - 300000) / 100), \
             List.Transform({1..1500}, each Number.Mod(_ * 31, 100)), List.Transform({1..1500}, each Number.IntegerDivide(Number.Mod(_ * 31, 100), 25)), \
             List.Transform({1..1500}, each Number.Mod(_, 7))}, \
             type table [n = Int64.Type, c = Currency.Type, k = Int64.Type, g = Int64.Type, few = Int64.Type])";
    s.execute("table.import", &serde_json::json!({"name": "T", "m": m}))
        .unwrap();
    s
}

/// A limit on a column of many numbers is told by its ends, wherever it is written, and keeps the rows that asking each value does:
/// limits past the numbers, between two of them and on one, blanks as zero, two limits together.
#[test]
fn limits_on_many_numbers_are_told_by_their_ends() {
    let mut s = many_numbers();
    let mut asked = Vec::new();
    for c in ["T[n]", "T[c]"] {
        for op in ["<", "<=", ">", ">="] {
            for k in ["0", "-39999.5", "12.34", "900000", "-900000", "7919 - 40000"] {
                asked.push(format!("{c} {op} {k}"));
            }
        }
        asked.push(format!("250 >= {c}"));
        asked.push(format!("{c} > -500 && {c} <= 2500.5"));
        asked.push(format!("{c} > 2500 && {c} < -500"));
    }
    for (i, kept) in asked.iter().enumerate() {
        let of = [
            "SUM(T[n])",
            "SUM(T[c])",
            "COUNTROWS(T)",
            "DISTINCTCOUNT(T[k])",
            "MAX(T[c])",
        ][i % 5];
        for q in [
            format!("EVALUATE ROW(\"a\", CALCULATE({of}, {kept}))"),
            format!("EVALUATE SUMMARIZECOLUMNS(T[g], \"a\", CALCULATE({of}, FILTER(T, {kept})))"),
            format!(
                "DEFINE MEASURE T[s] = {of} EVALUATE SUMMARIZE(FILTER(T, {kept}), T[g], T[few], \"a\", [s])"
            ),
        ] {
            let told = || super::super::limits::TOLD.with(std::cell::Cell::get);
            let before = told();
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None, "{q}");
            assert!(told() > before, "{q}");
            assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
        }
    }
}

/// Dates and decimal numbers nearly all different are compared where they are stored, wherever the condition is written, and keep the rows
/// that asking each value does: blanks as zero, a column on either side, two limits together, one value of the question.
#[test]
fn dates_and_decimal_numbers_are_compared_where_they_are_stored() {
    let mut s = crate::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "M"})).unwrap();
    let m = "Table.FromColumns({List.Transform({1..1500}, each if Number.Mod(_, 97) = 0 then null else #datetime(2019, 1, 1, 0, 0, 0) + #duration(0, 0, Number.Mod(_ * 7919, 100003), 0)), \
             List.Transform({1..1500}, each if Number.Mod(_, 89) = 0 then null else (Number.Mod(_ * 104729, 1000003) - 300000) / 7), \
             List.Transform({1..1500}, each Number.IntegerDivide(Number.Mod(_ * 31, 100), 25)), List.Transform({1..1500}, each Number.Mod(_, 7))}, \
             type table [d = datetime, x = number, g = Int64.Type, few = Int64.Type])";
    s.execute("table.import", &serde_json::json!({"name": "T", "m": m}))
        .unwrap();
    let mut asked = Vec::new();
    for op in ["<", "<=", ">", ">="] {
        for k in ["DATE(2019, 2, 3)", "DATE(2030, 1, 1)", "43500", "0", "MIN(T[d])"] {
            asked.push(format!("T[d] {op} {k}"));
        }
        for k in ["0", "-1000.5", "1234.56", "1000000", "AVERAGE(T[x])"] {
            asked.push(format!("T[x] {op} {k}"));
        }
    }
    asked.push("DATE(2019, 2, 3) >= T[d]".into());
    asked.push("T[d] >= DATE(2019, 1, 20) && T[d] < DATE(2019, 2, 20)".into());
    asked.push("T[x] > -500 && T[x] <= 2500.5".into());
    let compared = || super::run::kept::COMPARED.with(std::cell::Cell::get);
    for (i, kept) in asked.iter().enumerate() {
        let of = ["SUM(T[x])", "COUNTROWS(T)", "MAX(T[d])"][i % 3];
        for q in [
            format!("EVALUATE SUMMARIZECOLUMNS(T[g], \"a\", CALCULATE({of}, FILTER(T, {kept})))"),
            format!(
                "DEFINE MEASURE T[s] = {of} EVALUATE SUMMARIZE(FILTER(T, {kept}), T[g], T[few], \"a\", [s])"
            ),
            format!(
                "EVALUATE GROUPBY(SELECTCOLUMNS(FILTER(T, {kept}), \"g\", T[g], \"x\", T[x]), [g], \"a\", SUMX(CURRENTGROUP(), [x]))"
            ),
        ] {
            let before = compared();
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None, "{q}");
            // (what only filters a sum may be told before)
            assert!(
                compared() > before || !q.contains("GROUPBY") || kept.contains("(T["),
                "{q}"
            );
            assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
        }
    }
}

/// The rows beside a number of their member are judged and added in one reading, whatever is added, by cell or in all.
#[test]
fn rows_beside_a_number_of_their_member_are_added_as_they_are_judged() {
    let mut s = many_numbers();
    for on in ["T[n]", "T[c]", "T[few]"] {
        for of in ["T[n]", "T[c]", "T[few]"] {
            // (each limit beside each column, one way round)
            for op in if on == of { [">", "<="] } else { [">=", "<"] } {
                let sum = format!(
                    "SUMX(VALUES(T[k]), VAR w = CALCULATE(AVERAGE({on})) RETURN CALCULATE(SUM({of}), KEEPFILTERS({on} {op} w)))"
                );
                for q in [
                    format!("EVALUATE ROW(\"a\", {sum})"),
                    format!("EVALUATE SUMMARIZECOLUMNS(T[g], \"a\", {sum})"),
                    format!("EVALUATE ROW(\"a\", CALCULATE({sum}, T[few] > 2))"),
                ] {
                    let added = || super::super::limits::ADDED.with(std::cell::Cell::get);
                    let before = added();
                    let (got, why) = by_blocks(&mut s, &q);
                    assert_eq!(why, None, "{q}");
                    assert!(added() > before, "{q}");
                    assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
                }
            }
        }
    }
}

/// A condition computed from one column of many numbers is judged where its rows are, and one on a column of few numbers by its values.
#[test]
fn many_numbers_are_judged_where_the_rows_are() {
    let mut s = many_numbers();
    let mut asked = |kept: &str| {
        let judged = || super::super::factrows::IN_ROWS.with(std::cell::Cell::get);
        let before = judged();
        for of in ["SUM(T[n])", "COUNTROWS(T)", "AVERAGE(T[c])"] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS(T[g], \"a\", CALCULATE({of}, FILTER(T, {kept})))");
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None, "{q}");
            assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
        }
        judged() > before
    };
    for kept in [
        "T[n] * 2 + T[n] > 100",
        "T[c] + T[c] <= 1500.5",
        "T[n] * T[n] < 1000000",
        "T[c] * 1.5 > 100 && T[c] < 900",
    ] {
        assert!(asked(kept), "{kept}");
    }
    assert!(!asked("T[few] * 2 > 5"));
}

/// A condition that asks what is filtered sees the filters of the cell, which its rows do not tell, in whatever reads the rows it
/// keeps.
#[test]
fn a_condition_that_asks_what_is_filtered_sees_the_filters_of_the_cell() {
    let mut s = session(&plain(&mut Rng(7)));
    let asks = [
        "Sales[Qty] > 0 && ISFILTERED(Prod[Cat])",
        "IF(ISFILTERED(Prod[Cat]), 1, 3) = 1",
    ];
    for kept in FILTERED.iter().chain(&asks) {
        for x in [
            format!("COUNTROWS(FILTER(Sales, {kept}))"),
            format!("SUMX(FILTER(Sales, {kept}), Sales[Qty])"),
            format!("CALCULATE(SUM(Sales[Qty]), FILTER(Sales, {kept}))"),
            format!("CALCULATE(COUNTROWS(Sales), KEEPFILTERS(FILTER(Sales, {kept})))"),
            format!("VAR rows = FILTER(Sales, {kept}) RETURN COUNTROWS(rows)"),
            format!(
                "SUMX(VALUES(Prod[Id]), IF({}, CALCULATE(SUM(Sales[Qty])), 100))",
                kept.replace("Sales[Qty] > 0 && ", "")
            ),
        ] {
            for by in [
                "Prod[Cat]",
                "Sales[Tag]",
                "ROLLUPADDISSUBTOTAL(Prod[Cat], \"all\")",
            ] {
                let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"a\", {x}, \"rows\", COUNTROWS(Sales))");
                let (got, why) = by_blocks(&mut s, &q);
                assert_eq!(why, None, "{q}");
                let want = reference(&mut s, &q);
                assert!(as_the_reference(&want, &got, false), "{q}\n  {want:?}\n  {got:?}");
            }
        }
    }
    // (told apart: the cells of a category have their rows, the total none)
    let q = "EVALUATE ROW(\"cells\", SUMX(VALUES(Prod[Cat]), CALCULATE(COUNTROWS(FILTER(Sales, ISFILTERED(Prod[Cat]))))), \
             \"total\", COUNTROWS(FILTER(Sales, ISFILTERED(Prod[Cat]))))";
    let rows = format!("{:?}", by_blocks(&mut s, q).0);
    assert!(rows.contains("Null") && rows.contains("Number"), "{rows}");
}
