//! The first rows of a grouping by blocks (`preview_eval_batch_leading.rs`), made from the first values of its columns, against
//! the whole grouping made by the general evaluator, on random models. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or
//! others.

use bicraft_vertipaq::CellValue;

use super::super::same_tests::{
    Draw, Few, apart, first_rows_query, reference, session, several, text, text_literal, wider,
};
use super::run::leading::leading_hits;
use super::tests::{as_the_reference, by_blocks, compared};

/// A value of a group: what reads other rows than its own among them, and what is an error in some group only.
fn value(r: &mut Draw) -> String {
    let own = *r.pick(&[
        "[Units]", "[Amt]", "[Mass]", "[Lines]", "[Net]", "[Mean]", "[Buyers]",
    ]);
    match r.below(17) {
        0 => format!("CALCULATE({own}, Sales[Tag] = {})", text_literal(r)),
        1 => format!("CALCULATE({own}, KEEPFILTERS(Sales[Qty] > {}))", r.below(5)),
        2 => format!("CALCULATE({own}, KEEPFILTERS(Prod[Name] <> {}))", text_literal(r)),
        3 => format!("DIVIDE({own}, CALCULATE({own}, ALL(Prod[Name])))"),
        4 => format!("{own} - CALCULATE({own}, REMOVEFILTERS(Sales))"),
        5 => format!("DIVIDE({own}, CALCULATE({own}, ALLSELECTED(Prod[Cat])))"),
        6 => "SUMX(Sales, Sales[Qty] * 2 + 1)".into(),
        7 => "SUMX(Sales, Sales[Qty] * Sales[Qty])".into(),
        8 => format!("IF({own} > {}, {own})", r.below(9)),
        9 => format!("IF(NOT ISBLANK({own}) && [Lines] < 4, [Lines], {own})"),
        10 => format!(
            "VAR x = {own} RETURN x + CALCULATE({own}, Sales[Qty] = {})",
            r.below(5)
        ),
        11 => format!("RANKX(ALL(Prod[Name]), {own})"),
        12 => format!("CALCULATE({own}, SAMEPERIODLASTYEAR(Cal[Date]))"),
        13 => format!("IF({own} > {}, \"high\", IF({own} < 1, \"low\"))", r.below(9)),
        14 => format!("SWITCH(TRUE(), {own} > 6, \"high\", {own} > 2, 2)"),
        15 => format!("ROUND(DIVIDE({own}, 3), {})", r.below(3)),
        _ => own.to_string(),
    }
}

/// The first rows of a grouping by some of its columns, then by a value or by nothing: rows tie, and all of them are kept.
/// Subtotals, slicers and the pages after the first.
fn firsts(r: &mut Draw) -> String {
    let mut groups: Vec<&'static str> = Vec::new();
    for _ in 0..1 + r.below(4) {
        let g = r.group();
        if !groups.contains(&g) {
            groups.push(g);
        }
    }
    let way = |r: &mut Draw| *r.pick::<&str>(&["ASC", "ASC", "DESC"]);
    let mut items = format!("\"v0\", {}", value(r));
    if r.chance(40) {
        items += &format!(", \"v1\", {}", value(r));
    }
    if r.chance(10) {
        items += &format!(", \"v2\", IGNORE({})", value(r));
    }
    let (mut marks, columns) = (Vec::new(), groups.join(", "));
    let by = match r.below(6) {
        0 => {
            marks.push("[s0]");
            format!("ROLLUPADDISSUBTOTAL(ROLLUPGROUP({columns}), \"s0\")")
        }
        1 if groups.len() > 1 => {
            marks.extend(["[s0]", "[s1]"]);
            let rest = groups[1..].join(", ");
            format!(
                "ROLLUPADDISSUBTOTAL({}, \"s0\", ROLLUPGROUP({rest}), \"s1\")",
                groups[0]
            )
        }
        _ => columns,
    };
    let slicer = match r.below(6) {
        0 => format!(
            "TREATAS({{{}, {}}}, Sales[Tag]), ",
            text_literal(r),
            text_literal(r)
        ),
        1 => "FILTER(KEEPFILTERS(VALUES(Sales[Qty])), Sales[Qty] > 0), ".into(),
        2 => format!(
            "FILTER(KEEPFILTERS(VALUES(Prod[Name])), Prod[Name] <> {}), ",
            text_literal(r)
        ),
        _ => String::new(),
    };
    let from = format!("SUMMARIZECOLUMNS({by}, {slicer}{items})");
    let mut keys: Vec<(&str, &str)> = Vec::new();
    if !marks.is_empty() && r.chance(80) {
        keys.push((marks[0], way(r)));
    }
    let some = 1 + r.below(groups.len() as u64) as usize;
    keys.extend(groups.iter().take(some).map(|g| (*g, way(r))));
    if r.chance(30) {
        keys.push(("[v0]", way(r)));
    }
    let written = |between: &str, turned: bool| {
        let one = keys.iter().map(|(k, w)| {
            let w = if turned == (*w == "ASC") { "DESC" } else { "ASC" };
            format!("{k}{between}{w}")
        });
        one.collect::<Vec<_>>().join(", ")
    };
    let n = *r.pick(&[1u64, 1, 2, 3, 5, 9]);
    match r.below(5) {
        // (the page after the first: the last rows of more of the first ones)
        0 => format!(
            "EVALUATE TOPN({n}, TOPN({}, {from}, {}), {})",
            n * 2,
            written(", ", false),
            written(", ", true)
        ),
        1 => format!(
            "DEFINE VAR c = {from} EVALUATE TOPN({n}, c, {})",
            written(", ", false)
        ),
        _ => format!("EVALUATE TOPN({n}, {from}, {})", written(", ", false)),
    }
}

/// The first rows by a value, from the largest most of the time.
fn largest(r: &mut Draw) -> String {
    let groups = [
        "Sales[Qty]",
        "Sales[Tag]",
        "Prod[Name]",
        "Prod[Id]",
        "Cal[Date]",
        "Prod[Cat]",
        "Cal[Month]",
    ];
    let mut by: Vec<&str> = Vec::new();
    for _ in 0..2 + r.below(2) {
        let g = *r.pick::<&str>(&groups);
        if !by.contains(&g) {
            by.push(g);
        }
    }
    let first = *r.pick::<&str>(&[
        "[Lines]",
        "[Lines]",
        "[Units]",
        "[Amt]",
        "[Mass]",
        "COUNT(Sales[Qty])",
        "[Mean]",
        "[Buyers]",
        "MIN(Sales[Qty])",
        "MAX(Sales[Weight])",
        "SUMX(Sales, Sales[Qty] * 2)",
        "AVERAGEX(Sales, Sales[Qty] * Sales[Qty] - 3)",
        "DIVIDE(SUM(Sales[Weight]), [Lines])",
    ]);
    let more = if r.chance(50) {
        format!(", \"v1\", {}", value(r))
    } else {
        String::new()
    };
    let slicer = if r.chance(25) {
        "FILTER(KEEPFILTERS(VALUES(Sales[Qty])), Sales[Qty] > 0), "
    } else {
        ""
    };
    let from = format!(
        "SUMMARIZECOLUMNS({}, {slicer}\"v0\", {first}{more})",
        by.join(", ")
    );
    let from = match r.below(5) {
        0 => format!("FILTER({from}, [v0] > {})", r.below(4)),
        _ => from,
    };
    let way = *r.pick::<&str>(&["DESC", "DESC", "ASC"]);
    let ties = if r.chance(50) {
        format!(", {} ASC", by[0]).replace(" ASC", ", ASC")
    } else {
        String::new()
    };
    format!(
        "EVALUATE TOPN({}, {from}, [v0], {way}{ties})",
        r.pick(&[1u64, 2, 3, 5])
    )
}

/// `f` where no groups are added up as they are told apart (`preview_eval_batch_firsts.rs`): of those in the order of a value, none
/// would be made by its first values.
fn by_first_values<R>(f: impl FnOnce() -> R) -> R {
    use bicraft_env::seams::{Draw, with};
    let never = Draw::one("batch::firsts::LEAST", usize::MAX);
    with(Some(std::sync::Arc::new(never)), f)
}

#[test]
fn the_first_groups_are_those_of_the_whole_grouping() {
    let near = || super::super::leading::near::NEAR.with(std::cell::Cell::get);
    let (before, rows) = (leading_hits(), near());
    by_first_values(|| {
        compared(
            wider,
            &[
                ("as a table asks", first_rows_query),
                ("others", firsts),
                ("largest", largest),
            ],
        );
    });
    // (where the rows of the first numbers tell nothing, the values of a column bound them)
    let mut unread = bicraft_env::seams::Draw::one("batch::firsts::LEAST", usize::MAX);
    unread.fixed.insert("leading::near::LARGE".into(), usize::MAX);
    bicraft_env::seams::with(Some(std::sync::Arc::new(unread)), || {
        compared(wider, &[("largest, by a column", largest)]);
    });
    let now = leading_hits();
    let [made, parts, by_value, crossed] = std::array::from_fn(|i| now[i] - before[i]);
    println!(
        "{made} by their first values, in {parts} parts, {crossed} crossed; {by_value} in the order of a value"
    );
    println!("{} times from the rows of the first numbers", near() - rows);
    assert!(near() > rows, "no group told by its rows");
    assert!(
        made > 10 && parts > crossed && crossed > 0 && by_value > 0,
        "{made} in {parts} parts, {crossed} crossed, {by_value} by value"
    );
}

/// Under roles, and by columns that rows lead to several values of.
#[test]
fn the_first_groups_over_a_bridge_are_those_of_the_whole_grouping() {
    compared(|r| several(r, false), &[("others", firsts)]);
    compared(|r| several(r, true), &[("others", firsts)]);
}

/// Some 400 sales of 60 products, of three tags and quantities from -1 to 12.
fn sales() -> Few {
    let mut few = Few::new();
    for p in 0..60 {
        let name = text(format!("p{:02}", (p * 7) % 60));
        few.row("Prod", &[("Id", CellValue::Int(p + 1)), ("Name", name)]);
    }
    for n in 0..400 {
        let tag = text(["a", "b", "c"][n as usize % 3]);
        let row = [
            ("Prod", CellValue::Int(1 + (n * 11) % 60)),
            ("Tag", tag),
            ("Qty", CellValue::Int((n * n) % 14 - 1)),
            // (as large as the sizes a register of satellites holds: an amount holds no sum of them)
            ("Weight", CellValue::Real(2.5e15 + (n % 9) as f64)),
        ];
        few.row("Sales", &row);
    }
    few
}

/// The cells of the first values are made alone, and each value is that of the whole grouping: one that takes away the
/// column the cells are chosen by, one that adds up that very column, one of another subtotal, a page after the first.
#[test]
fn values_that_read_other_rows_are_those_of_the_whole_grouping() {
    let mut s = session(&sales().0);
    let all = "CALCULATE(SUM(Sales[Qty]), REMOVEFILTERS(Sales))";
    for (cells, keys) in [
        (
            format!("Sales[Qty], Prod[Name], \"a\", SUM(Sales[Qty]) - {all}"),
            "Sales[Qty], DESC",
        ),
        (
            "Prod[Name], Sales[Tag], \"a\", DIVIDE([Lines], CALCULATE([Lines], ALL(Prod[Name])))".into(),
            "Prod[Name], ASC, Sales[Tag], ASC",
        ),
        (
            "ROLLUPADDISSUBTOTAL(Prod[Name], \"s\", Sales[Qty], \"t\"), \"a\", [Lines]".into(),
            "[s], DESC, Prod[Name], ASC, [t], DESC, Sales[Qty], ASC",
        ),
        ("Prod[Name], Sales[Qty], \"a\", [Lines]".into(), "[a], DESC"),
        // (bounded by the greatest value of a product's sales, and by how many it has)
        (
            "Prod[Name], Sales[Tag], \"a\", AVERAGE(Sales[Qty])".into(),
            "[a], DESC",
        ),
        (
            "Prod[Name], Sales[Tag], \"a\", DISTINCTCOUNT(Sales[Qty])".into(),
            "[a], DESC",
        ),
        (
            "Prod[Name], Sales[Qty], \"a\", SUM(Sales[Weight])".into(),
            "Prod[Name], ASC",
        ),
    ] {
        let from = format!("SUMMARIZECOLUMNS({cells})");
        for q in [
            format!("EVALUATE TOPN(4, {from}, {keys})"),
            format!("DEFINE VAR c = FILTER({from}, [a] <> 0) EVALUATE TOPN(3, c, {keys})"),
        ] {
            // (a condition on the rows of several levels is judged on all of them)
            let whole = q.contains("ROLLUP") && q.contains("FILTER");
            let before = leading_hits()[0];
            let got = by_first_values(|| by_blocks(&mut s, &q).0);
            assert!(whole || leading_hits()[0] > before, "made whole: {q}");
            let want = reference(&mut s, &q);
            assert!(
                as_the_reference(&want, &got, false),
                "{q}\n{:?}",
                apart(&want, &got, 1.0)
            );
        }
    }
}

/// The first rows of a matrix whose levels have filters of their own, or under `NONVISUAL`, are made alone as those of any other
/// (G686).
#[test]
fn levels_with_filters_of_their_own_are_made_for_the_first_groups_alone() {
    let mut s = session(&sales().0);
    let some = "FILTER(VALUES(Sales[Tag]), Sales[Tag] <> \"b\")";
    let all = "CALCULATE([Lines], ALLSELECTED(Sales[Tag]))";
    for cells in [
        format!("ROLLUPADDISSUBTOTAL(Prod[Name], \"s\", {some}, Sales[Qty], \"t\"), \"a\", [Lines]"),
        format!(
            "ROLLUPADDISSUBTOTAL({some}, Prod[Name], \"s\", Sales[Qty], \"t\"), \"a\", [Lines], \"b\", {all}"
        ),
        format!(
            "Sales[Tag], ROLLUPADDISSUBTOTAL(Prod[Name], \"s\", Sales[Qty], \"t\"), NONVISUAL({some}), \"a\", [Lines], \"b\", {all}"
        ),
    ] {
        let q = format!(
            "EVALUATE TOPN(4, SUMMARIZECOLUMNS({cells}), [s], DESC, Prod[Name], ASC, [t], DESC, Sales[Qty], ASC)"
        );
        let before = leading_hits()[0];
        let got = by_first_values(|| by_blocks(&mut s, &q).0);
        assert!(leading_hits()[0] > before, "made whole: {q}");
        let want = reference(&mut s, &q);
        assert!(got.is_ok(), "{q}: {got:?}");
        assert!(
            as_the_reference(&want, &got, false),
            "{q}\n{:?}",
            apart(&want, &got, 1.0)
        );
    }
}

/// A word told by a condition, one of several values, or a number rounded, is an error in no group: its first groups are made alone.
/// Every group was made (G992).
#[test]
fn words_told_by_conditions_are_made_for_the_first_groups_alone() {
    let mut s = session(&sales().0);
    for value in [
        "IF([Lines] > 1, \"many\", BLANK())",
        "SWITCH(TRUE(), [Lines] > 2, \"many\", [Lines] > 1, \"some\")",
        "SWITCH([Lines], 1, 10, 2, 20)",
        "ROUND(DIVIDE([Lines], 3), 1)",
    ] {
        let q = format!(
            "EVALUATE TOPN(4, SUMMARIZECOLUMNS(Prod[Name], Sales[Tag], \"a\", {value}), Prod[Name], ASC, Sales[Tag], ASC)"
        );
        let before = leading_hits()[0];
        let got = by_first_values(|| by_blocks(&mut s, &q).0);
        assert!(leading_hits()[0] > before, "made whole: {q}");
        assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
    }
}

/// The groups without a value of the first column come once, though the first ones are found in several parts.
#[test]
fn the_groups_of_a_blank_are_made_by_one_part() {
    // (the blank has one group of many rows, "a" has none, each other text has three)
    let mut few = Few::new();
    for n in 0..500 {
        let (tag, heavy) = [
            (None, 1),
            (Some("a"), 0),
            (Some("b"), 3),
            (Some("c"), 3),
            (Some("d"), 3),
        ][n as usize % 5];
        let (k, tag) = (n / 5, tag.map_or(CellValue::Null, text));
        let qty = if k < 13 || heavy == 0 { k % 13 } else { k % heavy };
        few.row("Sales", &[("Tag", tag), ("Qty", CellValue::Int(qty))]);
    }
    let mut s = session(&few.0);
    let before = leading_hits();
    for way in ["ASC", "DESC"] {
        for n in 1..7 {
            let q = format!(
                "EVALUATE TOPN({n}, FILTER(SUMMARIZECOLUMNS(Sales[Tag], Sales[Qty], \"a\", [Lines]), [a] > 20), \
                 Sales[Tag], {way}, Sales[Qty], ASC)"
            );
            let got = by_blocks(&mut s, &q).0;
            let want = reference(&mut s, &q);
            assert!(
                as_the_reference(&want, &got, false),
                "{q}\n{:?}",
                apart(&want, &got, 1.0)
            );
        }
    }
    let now = leading_hits();
    let [made, parts, _, crossed] = std::array::from_fn(|i| now[i] - before[i]);
    assert!(
        parts > made && crossed > 0,
        "{made} in {parts} parts, {crossed} crossed"
    );
}

/// A first value of many rows is not read alone where one scan makes the few groups there are; one of as many as the others is.
#[test]
fn a_first_value_of_many_rows_leaves_the_groups_to_one_scan() {
    let q = "EVALUATE TOPN(1, SUMMARIZECOLUMNS(Sales[Tag], Sales[Qty], \"a\", [Lines]), Sales[Tag], ASC, Sales[Qty], ASC)";
    for (share, alone) in [(2, false), (400, true)] {
        let mut few = Few::new();
        for n in 0..400 {
            let tag = if n % share == 0 { 0 } else { n % 8 };
            let row = [
                ("Tag", text(format!("t{tag}"))),
                ("Qty", CellValue::Int(n * n % 13)),
            ];
            few.row("Sales", &row);
        }
        let mut s = session(&few.0);
        let before = leading_hits()[0];
        let got = by_blocks(&mut s, q).0;
        assert_eq!(leading_hits()[0] > before, alone, "1 row in {share}");
        assert!(as_the_reference(&reference(&mut s, q), &got, false));
    }
}

/// The error of a cell that is not among the first is told: where a value may be one, every cell is made.
#[test]
fn an_error_past_the_first_groups_is_told() {
    let mut s = session(&sales().0);
    let q = "EVALUATE TOPN(2, SUMMARIZECOLUMNS(Prod[Name], Sales[Tag], \"a\", \
             IF(MAX(Prod[Name]) = \"p59\", ERROR(\"last\"), 1)), Prod[Name], ASC)";
    let told = by_blocks(&mut s, q).0.unwrap_err();
    assert!(told.contains("last"), "{told}");
}

/// Sums by one column of the rows' own table, and groups that a filter on several of their columns together lists, are made whole: the
/// first ones are not looked for. By two columns, or without that filter, they are.
#[test]
fn groups_made_whole_as_soon_as_their_first_ones_are_not_looked_for() {
    let mut s = session(&sales().0);
    let pairs = "FILTER(KEEPFILTERS(SUMMARIZECOLUMNS(Prod[Name], Sales[Tag], \"n\", [Lines])), [n] > 1), ";
    for (by, filter, keys, looked) in [
        ("Sales[Prod]", "", "Sales[Prod], ASC", false),
        // (its values are of another table than the rows)
        ("Prod[Name]", "", "Prod[Name], ASC", true),
        (
            "Prod[Name], Sales[Tag]",
            "",
            "Prod[Name], ASC, Sales[Tag], ASC",
            true,
        ),
        (
            "Prod[Name], Sales[Tag]",
            pairs,
            "Prod[Name], ASC, Sales[Tag], ASC",
            false,
        ),
    ] {
        let q = format!("EVALUATE TOPN(2, SUMMARIZECOLUMNS({by}, {filter}\"a\", SUM(Sales[Qty])), {keys})");
        let before = leading_hits()[0];
        let got = by_blocks(&mut s, &q).0;
        assert_eq!(leading_hits()[0] > before, looked, "{q}");
        assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
    }
}
