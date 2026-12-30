//! Members folded by cell ([`super::storage::cells::percell`]) against the general evaluator: the
//! shapes it takes and those beside them, on small random models. `BICRAFT_FUZZ_CASES` and
//! `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_vertipaq::CellValue;

use super::same_tests::{
    Draw, Few, agree, all_answers, apart, folded_members, gave_up, most_answers, random, session, size, text,
    var, view,
};
use super::storage::cells::members::members_hits;
use super::storage::cells::over::over_hits;
use super::storage::cells::percell::{alone_hits, per_cell_hits};
use super::storage_fuzz::Rng;

/// Sales of 40 products under 6 categories over 90 days, some without a product or a quantity.
fn shop() -> Few {
    let day = |k: i64| CellValue::DateTime(44_200.0 + k as f64);
    let mut d = Few::new();
    for c in 0..6i64 {
        let cells = [("Key", CellValue::Int(c)), ("Name", text(format!("C{c}")))];
        d.row("Cat", &cells);
    }
    for k in 0..90 {
        let cells = [
            ("Date", day(k)),
            ("Month", CellValue::Int(1 + k / 30)),
            ("Year", CellValue::Int(2021)),
        ];
        d.row("Cal", &cells);
    }
    for p in 0..40i64 {
        let cells = [
            ("Id", CellValue::Int(p)),
            ("Name", text(format!("P{}", p / 2))),
            ("Cat", CellValue::Int(p % 6)),
        ];
        d.row("Prod", &cells);
    }
    for i in 0..600i64 {
        let mut cells = vec![
            ("Date", day(i * 7 % 90)),
            ("Ship", day(i * 11 % 85)),
            ("Prod", CellValue::Int(i * i % 43)),
            ("Tag", text(format!("T{}", i * 13 % 101))),
            ("Amount", CellValue::Decimal(10_000 * (i % 37) - 90_000)),
            ("Weight", CellValue::Real((i % 11) as f64 * 0.1)),
        ];
        if i % 5 != 0 {
            cells.push(("Qty", CellValue::Int(i % 40 - 3)));
        }
        d.row("Sales", &cells);
    }
    d
}

/// Each shape by few and by many cells, with a total, and alone: the members are never listed.
#[test]
fn the_members_of_each_cell_are_folded_from_one_scan() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = session(&shop().0);
    let before = per_cell_hits();
    for m in [
        "AVERAGEX(VALUES(Sales[Tag]), [Amt])",
        "SUMX(VALUES(Sales[Tag]), CALCULATE(AVERAGE(Sales[Amount])))",
        "AVERAGEX(VALUES(Sales[Prod]), [Mass])",
        "MAXX(VALUES(Prod[Id]), [Units])",
        "MINX(DISTINCT(Sales[Tag]), [Units])",
        "AVERAGEX(VALUES(Sales[Prod]), [Buyers])",
        "MAXX(VALUES(Sales[Tag]), CALCULATE(MIN(Sales[Qty])))",
        "COUNTX(VALUES(Prod[Name]), [Lines])",
        "COUNTROWS(FILTER(VALUES(Sales[Tag]), [Units] > 20))",
        "SUMX(FILTER(VALUES(Sales[Tag]), 5 < [Amt] && [Amt] <= 60), [Amt])",
        "AVERAGEX(SUMMARIZE(Sales, Sales[Tag], Prod[Name]), [Units])",
        "MAXX(CROSSJOIN(VALUES(Prod[Name]), VALUES(Sales[Tag])), [Amt])",
        "MAXX(VALUES(Prod[Name]), AVERAGEX(VALUES(Sales[Tag]), [Amt]))",
        "SUMX(VALUES(Prod[Name]), CALCULATE(COUNTROWS(FILTER(VALUES(Sales[Tag]), [Units] > 3))))",
        // (for each row of a table, one that leads to another)
        "SUMX(Prod, CALCULATE(MAXX(VALUES(Sales[Tag]), [Amt])))",
        "SUMX(Prod, CALCULATE(MAXX(VALUES(Prod[Name]), [Units])))",
    ] {
        for by in [
            "SUMMARIZECOLUMNS(Cal[Month], \"v\", #)",
            "SUMMARIZECOLUMNS(Cal[Date], Cat[Name], \"v\", #)",
            "SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Cal[Month], \"t\", Cat[Name], \"u\"), \"v\", #)",
            "SUMMARIZECOLUMNS(Cal[Month], TREATAS({\"C1\", \"C2\"}, Cat[Name]), \"v\", #)",
            "ROW(\"v\", #)",
        ] {
            let q = format!("EVALUATE {}", by.replace('#', m));
            let hits = (per_cell_hits().0, members_hits());
            let all = all_answers(&mut s, &q);
            let (_, want) = &all[0];
            assert!(want.is_ok(), "{q}: {want:?}");
            for (way, got) in &all {
                assert!(
                    agree(want, got, false, 1e3),
                    "{way} {q}\n{:?}",
                    apart(want, got, 1e3)
                );
            }
            // (an average of a sum may be told from two totals of the cell: [`super::storage::cells::members`])
            assert!(per_cell_hits().0 > hits.0 || members_hits() > hits.1, "{q}");
        }
    }
    // both from groups held and without holding them
    let after = per_cell_hits();
    assert!(after.1 > before.1 && after.0 - before.0 > after.1 - before.1);
}

/// Members with a row each are the rows, whatever the iterator asks of them, under a filter or not; a
/// value that comes back, or a row without one, makes them members again.
#[test]
fn members_with_a_row_each_are_read_as_rows() {
    let _evaluator = crate::preview::by_evaluator();
    let mut rows = 0;
    for (each, twice) in [
        (true, None),
        (false, Some(text("t0"))),
        (false, Some(CellValue::Null)),
    ] {
        let mut shop = shop();
        let tags = shop.cells("Sales", "Tag");
        for (i, v) in tags.iter_mut().enumerate() {
            *v = text(format!("t{i}"));
        }
        if let (Some(v), Some(last)) = (twice, tags.last_mut()) {
            *last = v;
        }
        let mut s = session(&shop.0);
        for m in [
            "AVERAGEX(VALUES(Sales[Tag]), [Amt])",
            "AVERAGEX(VALUES(Sales[Tag]), [Units])",
            "AVERAGEX(VALUES(Sales[Tag]), [Mass])",
            "MINX(DISTINCT(Sales[Tag]), [Units])",
            "SUMX(VALUES(Sales[Tag]), CALCULATE(AVERAGE(Sales[Qty])))",
            "COUNTX(VALUES(Sales[Tag]), [Lines])",
            "COUNTROWS(FILTER(VALUES(Sales[Tag]), [Units] > 20))",
            "SUMX(FILTER(VALUES(Sales[Tag]), 5 < [Amt] && [Amt] <= 60), [Amt])",
            "MAXX(CROSSJOIN(VALUES(Prod[Name]), VALUES(Sales[Tag])), [Amt])",
            "MAXX(VALUES(Prod[Name]), AVERAGEX(VALUES(Sales[Tag]), [Amt]))",
        ] {
            for by in [
                "SUMMARIZECOLUMNS(Cal[Month], \"v\", #)",
                "SUMMARIZECOLUMNS(Cal[Month], TREATAS({\"C1\", \"C2\"}, Cat[Name]), \"v\", #)",
                "ROW(\"v\", #)",
            ] {
                let q = format!("EVALUATE {}", by.replace('#', m));
                let before = (alone_hits(), members_hits());
                let all = all_answers(&mut s, &q);
                let (_, want) = &all[0];
                assert!(want.is_ok(), "{q}: {want:?}");
                for (way, got) in &all {
                    assert!(
                        agree(want, got, false, 1e3),
                        "{way} {q}\n{:?}",
                        apart(want, got, 1e3)
                    );
                }
                // (an average of a sum may be told from two totals of the cell instead)
                let (alone, told) = (alone_hits() > before.0, members_hits() > before.1);
                assert!(if each { alone || told } else { !alone }, "{q}");
                rows += usize::from(alone);
            }
        }
    }
    assert!(rows >= 20, "{rows}");
}

/// Decimal values that add up past the whole numbers a double holds are added in the folds all the same, whether
/// a member has a row or several; whole numbers as large are left to the evaluator, which adds them as such.
#[test]
fn large_decimal_values_of_members_are_folded() {
    let _evaluator = crate::preview::by_evaluator();
    for own in [true, false] {
        let mut shop = shop();
        for (i, v) in shop.cells("Sales", "Weight").iter_mut().enumerate() {
            *v = CellValue::Real((i % 11) as f64 * 1.1e15 + 0.5);
        }
        if own {
            for (i, v) in shop.cells("Sales", "Tag").iter_mut().enumerate() {
                *v = text(format!("t{i}"));
            }
        }
        let mut s = session(&shop.0);
        for f in ["AVERAGEX", "SUMX"] {
            for by in [
                "SUMMARIZECOLUMNS(Cal[Month], \"v\", #)",
                "SUMMARIZECOLUMNS(Cat[Name], \"v\", #)",
            ] {
                let q = format!(
                    "EVALUATE {}",
                    by.replace('#', &format!("{f}(VALUES(Sales[Tag]), [Mass])"))
                );
                let before = per_cell_hits().0;
                let all = all_answers(&mut s, &q);
                assert!(all[0].1.is_ok(), "{q}: {:?}", all[0].1);
                for (way, got) in &all {
                    assert!(agree(&all[0].1, got, false, 1e18), "{way} {q}");
                }
                assert!(per_cell_hits().0 > before, "{q}");
            }
        }
    }
}

/// What a member without a value, or one the row's own filter reaches, would add.
#[test]
fn members_that_only_their_list_tells_are_left_to_it() {
    let mut s = session(&shop().0);
    for m in [
        "COUNTROWS(FILTER(VALUES(Prod[Id]), [Units] < 5))",
        "COUNTROWS(FILTER(VALUES(Prod[Name]), [Units] = 0))",
        "SUMX(VALUES(Sales[Tag]), SUM(Sales[Qty]))",
        "AVERAGEX(VALUES(Cal[Month]), [Units])",
        "AVERAGEX(VALUES(Prod[Name]), AVERAGEX(VALUES(Prod[Name]), [Units]))",
        "SUMX(DISTINCT(Prod[Id]), [Units])",
        "SUMX(SUMMARIZE(Stock, Prod[Id]), [Units])",
        "SUMX(Prod, CALCULATE(COUNTROWS(FILTER(VALUES(Prod[Id]), [Units] > 5))))",
    ] {
        for by in ["Cal[Month]", "Prod[Cat]", "Cal[Month], Prod[Name]"] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"n\", [Lines], \"v\", {m})");
            let all = all_answers(&mut s, &q);
            for (way, got) in &all {
                assert!(
                    agree(&all[0].1, got, false, 1e3),
                    "{way} {q}\n{:?}",
                    apart(&all[0].1, got, 1e3)
                );
            }
        }
    }
}

/// The members' names beside their values, in their order and in that of a measure.
#[test]
fn the_members_of_each_cell_are_joined_at_once() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = session(&shop().0);
    for m in [
        "CONCATENATEX(VALUES(Prod[Name]), Prod[Name] & \": \" & [Units], \", \", [Units], DESC, Prod[Name], ASC)",
        "CONCATENATEX(VALUES(Prod[Name]), FORMAT([Amt], \"0.00\"), \" \")",
        "CONCATENATEX(FILTER(VALUES(Prod[Name]), [Units] > 9), Prod[Name], \"|\")",
        "CONCATENATEX(FILTER(VALUES(Prod[Name]), [Units] > 9 && Prod[Name] > \"P3\"), Prod[Name], \"|\")",
        "CONCATENATEX(FILTER(VALUES(Prod[Id]), [Units] > 9), Prod[Id] * 2, \"|\", Prod[Id], DESC)",
        "CONCATENATEX(FILTER(ADDCOLUMNS(VALUES(Prod[Name]), \"@u\", [Units]), [@u] > 9), Prod[Name] & \" \" & [@u], \"|\", [@u], DESC, Prod[Name], ASC)",
        "CONCATENATEX(ADDCOLUMNS(VALUES(Prod[Name]), \"@u\", [Units], \"@a\", [Amt]), [@u] & \"/\" & [@a], \"|\", Prod[Name], ASC)",
    ] {
        for by in ["Cal[Month]", "Prod[Cat], Cal[Month]", "Cal[Date]"] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"n\", [Lines], \"v\", {m})");
            let joined = over_hits()[1];
            let all = all_answers(&mut s, &q);
            for (way, got) in &all {
                assert!(
                    agree(&all[0].1, got, false, 1e3),
                    "{way} {q}\n{:?}",
                    apart(&all[0].1, got, 1e3)
                );
            }
            assert!(over_hits()[1] > joined, "{q}");
        }
    }
}

/// Several roles may hide a table's blank row while the facts without a match stay: their member is in the
/// groups of the scan, never among those the cell lists.
#[test]
fn a_member_the_roles_hide_counts_for_nothing() {
    let mut d = shop();
    d.secure(&["Sales[Qty] > 5", "Sales[Qty] > 9"]);
    let mut s = session(&d.0);
    view(&mut s, &d.0, true);
    for m in [
        "MINX(VALUES(Cat[Name]), [Lines])",
        "SUMX(VALUES(Prod[Name]), [Units])",
        "COUNTROWS(FILTER(CROSSJOIN(VALUES(Cat[Name]), VALUES(Sales[Tag])), [Lines] > 0))",
    ] {
        for by in ["Prod[Price]", "Cal[Month]", "Prod[Cat]"] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"v\", {m}, \"n\", [Lines])");
            let all = all_answers(&mut s, &q);
            for (way, got) in &all {
                assert!(
                    agree(&all[0].1, got, false, 1e3),
                    "{way} {q}\n{:?}",
                    apart(&all[0].1, got, 1e3)
                );
            }
        }
    }
}

/// Whether an iterator is in another.
fn nested(e: &str) -> bool {
    let of = [
        "SUMX(",
        "AVERAGEX(",
        "MINX(",
        "MAXX(",
        "COUNTX(",
        "COUNTAX(",
        "COUNTROWS(",
    ];
    of.iter().map(|f| e.matches(f).count()).sum::<usize>() > 1
}

#[test]
fn folded_members_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x7E11_0001);
    let before = per_cell_hits();
    let (mut asked, mut refused, mut failures) = (0, 0, Vec::new());
    for m in 0..cases.div_ceil(12) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = random(&mut r);
        let (size, mut s) = (size(&d), session(&d));
        let mut r = Draw::of(r, &d);
        for k in 0..12 {
            let (g, h) = (r.group(), r.group());
            let (a, b) = (folded_members(&mut r), folded_members(&mut r));
            let filter = *r.pick(&[
                "",
                "",
                "TREATAS({2021, 2022}, Cal[Year]), ",
                "FILTER(ALL(Sales[Tag]), Sales[Tag] > \"b\"), ",
                "FILTER(ALL(Prod[Id]), Prod[Id] <> 2), ",
                "FILTER(ALL(Prod[Name], Prod[Cat]), Prod[Cat] <> 1), ",
                "FILTER(Prod, Prod[Price] > 1), ",
            ]);
            let q = match r.below(5) {
                0 if g != h => format!("SUMMARIZECOLUMNS({g}, {h}, {filter}\"a\", {a}, \"b\", {b})"),
                1 if g != h => format!(
                    "SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({g}, \"t\", {h}, \"u\"), {filter}\"a\", {a}, \"b\", {b})"
                ),
                2 => format!("ADDCOLUMNS(VALUES({g}), \"a\", {a}, \"b\", {b})"),
                3 => format!("CALCULATETABLE(ROW(\"a\", {a}, \"b\", {b}), {filter}Cal[Month] > 2)"),
                _ => format!("SUMMARIZECOLUMNS({g}, {filter}\"a\", {a}, \"b\", {b})"),
            };
            let q = format!("EVALUATE {q}");
            view(&mut s, &d, k % 3 != 0);
            let all = match nested(&a) || nested(&b) {
                true => most_answers(&mut s, &q),
                false => all_answers(&mut s, &q),
            };
            let want = &all[0].1;
            asked += 1;
            refused += usize::from(want.is_err());
            for (way, got) in all.iter().skip(1) {
                if !(gave_up(want) && got.is_ok()) && !agree(want, got, false, size) {
                    failures.push(format!(
                        "seed {seed} query {k} {way}: {q}\n{:?}",
                        apart(want, got, size)
                    ));
                    break;
                }
            }
        }
    }
    let after = per_cell_hits();
    println!(
        "{asked} asked, {refused} refused, {} folded, {} of them without their groups",
        after.0 - before.0,
        after.1 - before.1
    );
    let few = failures.iter().take(4).cloned().collect::<Vec<_>>().join("\n\n");
    assert!(failures.is_empty(), "{} differ:\n{few}", failures.len());
    assert!(refused * 3 < asked && after.0 - before.0 > asked / 2);
}
