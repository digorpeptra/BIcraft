//! The first cells of a grouping by several columns, found while the groups are told apart, are those the general
//! evaluator orders: numbers of every kind, blanks among the groups and the values, ties, filters, several values.

use bicraft_env::seams::{Draw, with};
use serde_json::json;
use std::cell::RefCell;
use std::sync::Arc;

use super::super::super::super::same_tests::{EXACT, apart, reference};
use super::super::super::super::storage::cells::percell::fold::AS_MET;
use super::super::super::super::storage_fuzz::Rng;
use super::super::super::seams_tests::fewest;
use super::super::super::tests::{as_the_reference, by_blocks};
use super::{KEPT, MADE};
use crate::Session;

fn var(name: &str, or: u64) -> u64 {
    let said = std::env::var(name).ok();
    said.and_then(|v| v.parse().ok()).unwrap_or(or)
}

/// A table of facts and one it leads to.
fn drawn(r: &mut Rng) -> Session {
    let n = 40 + r.below(500);
    let blank = 2 + r.below(30);
    let or = |r: &mut Rng, v: String| {
        if r.below(blank) == 0 {
            "null".to_string()
        } else {
            v
        }
    };
    let (ids, days) = (1 + r.below(200), 1 + r.below(60));
    let rows: Vec<String> = (0..n)
        .map(|_| {
            let id = r.below(ids) * 7919;
            let name = or(r, format!("\"n{}\"", id % 41));
            let day = format!("#date(2024, {}, {})", 1 + r.below(12), 1 + r.below(days) % 28);
            let day = or(r, day);
            let qty = format!("{}", r.below(50) as i64 - 20);
            let qty = or(r, qty);
            let price = format!("{}.{:02}", r.below(90), r.below(100));
            let price = or(r, price);
            let x = format!("{} / 7", r.below(9000) as i64 - 4000);
            let x = or(r, x);
            format!("{{{id}, {name}, {day}, {qty}, {price}, {x}, {}}}", r.below(9))
        })
        .collect();
    let f = format!(
        "#table(type table [Id = Int64.Type, Name = text, Day = date, Qty = Int64.Type, Price = Currency.Type, X = number, \
         K = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    let d = "#table(type table [K = Int64.Type, Town = text], {{0, \"a\"}, {1, \"b\"}, {2, null}, {3, \"a\"}, {4, \"c\"}})";
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "M", "culture": "en-US"})),
        ("table.import", json!({"name": "F", "m": f})),
        ("table.import", json!({"name": "D", "m": d})),
        ("relationship.add", json!({"from": "F[K]", "to": "D[K]"})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
}

/// Questions that need every group, by columns of the facts and of the table they lead to, some of whose keys are missing there.
fn of_every_group(r: &mut Rng) -> String {
    let mut by = vec!["F[Id]", "F[Name]", "F[Day]", "F[Qty]", "F[K]", "D[Town]", "D[K]"];
    while by.len() > 2 + r.below(2) as usize {
        let i = r.below(by.len() as u64) as usize;
        by.remove(i);
    }
    let by = by.join(", ");
    let value = |r: &mut Rng| {
        *r.pick::<&str>(&[
            "COUNTROWS(F)",
            "COUNT(F[X])",
            "SUM(F[Qty])",
            "SUM(F[Price])",
            "SUM(F[X])",
            "AVERAGE(F[Qty])",
            "AVERAGE(F[Price])",
            "AVERAGE(F[X])",
            "MIN(F[Qty])",
            "MAX(F[Price])",
            "MIN(F[X])",
            "MAX(F[X])",
        ])
    };
    let filter = *r.pick::<&str>(&[
        "",
        "",
        "",
        ", FILTER(ALL(F[Qty]), F[Qty] < 3)",
        ", FILTER(ALL(F[Name]), F[Name] <> \"n3\")",
        ", TREATAS({\"a\"}, D[Town])",
        ", FILTER(ALL(F[Id]), F[Id] < 0)",
    ]);
    let (a, b, c) = (value(r), value(r), value(r));
    let fold = *r.pick::<&str>(&["MAXX", "MINX", "SUMX", "AVERAGEX", "COUNTX"]);
    let than = r.below(40) as i64 - 10;
    let cells = format!("SUMMARIZECOLUMNS({by}{filter}, \"a\", {a}, \"b\", {b})");
    let one = format!("SUMMARIZECOLUMNS({by}{filter}, \"a\", {a})");
    match r.below(13) {
        11 => format!("EVALUATE ROW(\"n\", COUNTROWS(SUMMARIZE(F, {by})))"),
        0 => format!("EVALUATE {cells}"),
        1 => format!("EVALUATE SUMMARIZECOLUMNS({by}{filter}, \"a\", DIVIDE({a}, {b}), \"b\", {c})"),
        2 => format!(
            "EVALUATE SUMMARIZECOLUMNS({by}{filter}, \"a\", IF({a} > {than}, {b}), \"b\", IGNORE({c}))"
        ),
        3 => format!("EVALUATE ROW(\"n\", {fold}({one}, [a]))"),
        4 => format!("EVALUATE ROW(\"n\", {fold}({cells}, [a] - [b]))"),
        5 => format!("EVALUATE ROW(\"n\", COUNTROWS(FILTER({one}, [a] > {than})))"),
        6 => format!("EVALUATE ROW(\"n\", COUNTROWS({cells}))"),
        7 => format!("EVALUATE FILTER({cells}, [a] > {than} && [b] < 30)"),
        8 => format!("EVALUATE ROW(\"n\", {fold}(SUMMARIZE(F, {by}), CALCULATE({a})))"),
        9 => {
            format!("EVALUATE ROW(\"n\", {fold}(SUMMARIZE(F, {by}), DIVIDE(CALCULATE({a}), CALCULATE({b}))))")
        }
        10 => format!("EVALUATE ADDCOLUMNS(SUMMARIZE(F, {by}), \"a\", CALCULATE({a}))"),
        _ => {
            // (by any number made of the values, from the largest or from the least)
            let made = match r.below(4) {
                0 => format!("DIVIDE({a}, {b})"),
                1 => format!("IF({a} > {than}, {a}, {b}) - {than}"),
                _ => a.to_string(),
            };
            format!(
                "EVALUATE TOPN({}, SUMMARIZECOLUMNS({by}{filter}, \"a\", {made}, \"b\", {b}), [a], {}, {})",
                1 + r.below(30),
                r.pick::<&str>(&["ASC", "DESC"]),
                by.replace(", ", ", ASC, ") + ", ASC"
            )
        }
    }
}

#[test]
fn every_group_is_what_the_general_evaluator_adds_up() {
    MADE.with(|p| p.set(0));
    AS_MET.with(|p| p.set(0));
    let (mut wrong, mut asked) = (Vec::new(), 0usize);
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x1072_0001));
    for _ in 0..var("BICRAFT_FUZZ_CASES", 400).div_ceil(40) {
        let mut s = drawn(&mut r);
        for _ in 0..40 {
            let q = of_every_group(&mut r);
            s.execute("dax.clear_cache", &json!({})).unwrap();
            // (one of two with every cut of the loops drawn, but those that choose this way)
            let mut cuts = Draw::of(r.below(u64::MAX));
            for own in ["LEAST", "PLACES", "ROWS_PER_GROUP"] {
                cuts.fixed.insert(
                    format!("batch::firsts::{own}"),
                    if own == "ROWS_PER_GROUP" { 1 << 20 } else { 1 },
                );
            }
            // (the texts were imported with this one, which no program changes afterwards)
            cuts.real.insert("vertipaq::textpool::STEP".into());
            let cuts = r.chance(50).then(|| Arc::new(cuts));
            let (got, why) = with(cuts.clone(), || by_blocks(&mut s, &q));
            let want = reference(&mut s, &q);
            asked += 1;
            if why.is_some() || !as_the_reference(&want, &got, false) {
                let s = RefCell::new(&mut s);
                let of = cuts.map(|cuts| {
                    fewest(&cuts, |c| {
                        let mut s = s.borrow_mut();
                        s.execute("dax.clear_cache", &json!({})).unwrap();
                        let (got, _) = with(Some(Arc::clone(c)), || by_blocks(&mut s, &q));
                        !as_the_reference(&want, &got, false)
                    })
                });
                wrong.push(format!(
                    "{q}\n  {why:?}, cuts {of:?} {:?}",
                    apart(&want, &got, EXACT)
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong of {asked}:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(5)].join("\n\n")
    );
    let (made, met) = (MADE.with(std::cell::Cell::get), AS_MET.with(std::cell::Cell::get));
    println!("made at once: {made}, folded as met: {met}, of {asked}");
    assert!(
        made * 4 > asked && met * 40 > asked,
        "{made} and {met} of {asked}"
    );
}

/// The rows shown of a long answer, chosen before the others are written out, are the first ones of the whole answer.
#[test]
fn the_rows_shown_are_the_first_ones_of_the_whole_answer() {
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x1072_0002));
    for _ in 0..var("BICRAFT_FUZZ_CASES", 120).div_ceil(20) {
        let mut s = drawn(&mut r);
        for _ in 0..20 {
            let way = |r: &mut Rng| *r.pick::<&str>(&["ASC", "DESC"]);
            let mut keys: Vec<String> = ["F[Id]", "F[Name]", "F[Day]", "[a]", "[b]"]
                .iter()
                .map(|k| format!("{k} {}", way(&mut r)))
                .collect();
            while keys.len() as u64 > 1 + r.below(4) {
                let i = r.below(keys.len() as u64) as usize;
                keys.remove(i);
            }
            let value = *r.pick::<&str>(&["SUM(F[Price])", "SUM(F[X])", "SUM(F[Qty])", "MAX(F[Name])"]);
            let mut q = format!(
                "EVALUATE SUMMARIZECOLUMNS(F[Id], F[Name], F[Day], \"a\", {value}, \"b\", COUNTROWS(F))"
            );
            if r.chance(80) {
                q = format!("{q} ORDER BY {}", keys.join(", "));
            }
            let shown = 1 + r.below(40);
            let mut ask = |rows: u64| {
                let told = s.execute("dax.evaluate", &json!({"query": q, "max_rows": rows}));
                told.unwrap()["results"][0].clone()
            };
            let (all, few) = (ask(100_000), ask(shown));
            let rows = all["rows"].as_array().unwrap();
            let first: Vec<_> = rows.iter().take(shown as usize).cloned().collect();
            assert_eq!(few["rows"].as_array().unwrap(), &first, "{q}, {shown} rows");
            assert_eq!(
                (&few["row_count"], &few["columns"]),
                (&all["row_count"], &all["columns"]),
                "{q}"
            );
            assert_eq!(few["truncated"], json!(rows.len() as u64 > shown), "{q}");
        }
    }
}

#[test]
fn the_first_groups_are_those_the_general_evaluator_orders() {
    MADE.with(|p| p.set(0));
    let (mut wrong, mut asked) = (Vec::new(), 0usize);
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x0980_0001));
    for _ in 0..var("BICRAFT_FUZZ_CASES", 240).div_ceil(20) {
        let mut s = drawn(&mut r);
        for _ in 0..20 {
            let mut by = vec!["F[Id]", "F[Name]", "F[Day]", "F[Qty]", "F[K]"];
            while by.len() > 2 + r.below(2) as usize {
                let i = r.below(by.len() as u64) as usize;
                by.remove(i);
            }
            let value = |r: &mut Rng| {
                *r.pick(&[
                    "COUNTROWS(F)",
                    "COUNT(F[X])",
                    "SUM(F[Qty])",
                    "SUM(F[Price])",
                    "SUM(F[X])",
                    "AVERAGE(F[Qty])",
                    "AVERAGE(F[Price])",
                    "AVERAGE(F[X])",
                ])
            };
            let filter = *r.pick(&[
                "",
                "",
                ", FILTER(ALL(F[Qty]), F[Qty] < 3)",
                ", FILTER(ALL(F[K]), F[K] = 2)",
                ", TREATAS({\"a\"}, D[Town])",
                ", FILTER(ALL(F[Id]), F[Id] < 0)",
            ]);
            let (a, b) = (value(&mut r), value(&mut r));
            let more = if r.chance(40) {
                format!(", \"b\", {b}")
            } else {
                String::new()
            };
            let way = *r.pick(&["DESC", "DESC", "ASC"]);
            let take = 1 + r.below(30);
            // (ties by the value are settled by the columns, or not at all)
            let settled = if r.chance(70) {
                by.iter().map(|c| format!(", {c}, ASC")).collect::<String>()
            } else {
                String::new()
            };
            let q = format!(
                "EVALUATE TOPN({take}, SUMMARIZECOLUMNS({}{filter}, \"a\", {a}{more}), [a], {way}{settled})",
                by.join(", ")
            );
            // (or how many groups there are, or the largest of their values)
            let q = match r.below(6) {
                0 => format!("EVALUATE ROW(\"n\", COUNTROWS(SUMMARIZE(F, {})))", by.join(", ")),
                1 => format!(
                    "EVALUATE ROW(\"n\", CALCULATE(COUNTROWS(SUMMARIZE(F, {})), F[Qty] < 3, D[Town] = \"a\"))",
                    by.join(", ")
                ),
                2 => format!(
                    "EVALUATE ROW(\"n\", MAXX(SUMMARIZECOLUMNS({}, \"a\", {a}), [a]))",
                    by.join(", ")
                ),
                _ => q,
            };
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let (got, why) = by_blocks(&mut s, &q);
            let want = reference(&mut s, &q);
            asked += 1;
            if why.is_some() || !as_the_reference(&want, &got, false) {
                wrong.push(format!("{q}\n  {why:?} {:?}", apart(&want, &got, EXACT)));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(3)].join("\n\n")
    );
    let made = MADE.with(std::cell::Cell::get);
    println!("found at once: {made} of {asked}");
    assert!(made * 2 > asked, "{made} of {asked}");
}

/// Rows of [`many_orders`].
const ROWS: u64 = 20_000;

/// Orders of two rows, of customers and products drawn.
fn many_orders() -> Session {
    let mut r = Rng(0x1072_0003);
    let mut s = Session::new();
    let facts: Vec<String> = (0..ROWS)
        .map(|i| {
            format!(
                "{{{}, {}, {}, {}}}",
                i / 2,
                r.below(900),
                r.below(400),
                r.below(5000)
            )
        })
        .collect();
    let towns: Vec<String> = (0..900).map(|k| format!("{{{k}, \"t{}\"}}", k % 300)).collect();
    let f = format!(
        "#table(type table [Ord = Int64.Type, K = Int64.Type, Prod = Int64.Type, Qty = Int64.Type], {{{}}})",
        facts.join(", ")
    );
    let d = format!(
        "#table(type table [K = Int64.Type, Town = text], {{{}}})",
        towns.join(", ")
    );
    for (id, p) in [
        ("model.new", json!({"name": "M", "culture": "en-US"})),
        ("table.import", json!({"name": "F", "m": f})),
        ("table.import", json!({"name": "D", "m": d})),
        ("relationship.add", json!({"from": "F[K]", "to": "D[K]"})),
    ] {
        s.execute(id, &p).unwrap();
    }
    s
}

/// The best groups by a value, a dimension's column among those that tell them apart, are found in one reading of the facts: no bound
/// of what each member may hold is read before, for the groups alone or for those that a condition on their values keeps.
#[test]
fn the_best_groups_by_a_value_read_the_facts_once() {
    let mut s = many_orders();
    let of = |filter: &str| format!("SUMMARIZECOLUMNS(D[Town], F[Ord]{filter}, \"a\", SUM(F[Qty]))");
    let few = of(", FILTER(ALL(F[Prod]), F[Prod] = 7)");
    let top = |of: &str| format!("EVALUATE TOPN(10, {of}, [a], DESC, D[Town], ASC, F[Ord], ASC)");
    for q in [
        top(&few),
        top(&of("")),
        top(&format!("FILTER({}, [a] > 3000)", of(""))),
    ] {
        // (the groups listed first, then added up: more than the general evaluator has the time for)
        let listed = Draw::one("batch::firsts::LEAST", usize::MAX);
        let (want, _) = with(Some(Arc::new(listed)), || by_blocks(&mut s, &q));
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let told = s
            .execute("dax.evaluate", &json!({"query": q, "detail": true}))
            .unwrap();
        let requests = told["detail"]["requests"].as_array().unwrap();
        let read: u64 = requests.iter().filter_map(|r| r["rows_scanned"].as_u64()).sum();
        assert!(read <= ROWS, "{read} rows read of {ROWS}: {q}\n{requests:#?}");
        let (got, why) = by_blocks(&mut s, &q);
        let alike = want.is_ok() && as_the_reference(&want, &got, false);
        assert!(
            why.is_none() && alike,
            "{q}\n{why:?} {:?}",
            apart(&want, &got, EXACT)
        );
    }
}

/// The first groups by the least or the greatest of their rows, or by a number made of several of their values, are cut as they are
/// met: the others are never written.
#[test]
fn the_first_groups_by_any_number_leave_the_others_out() {
    let mut s = many_orders();
    for value in [
        "MAX(F[Qty])",
        "MIN(F[Qty])",
        "DIVIDE(SUM(F[Qty]), COUNTROWS(F))",
        "SUM(F[Qty]) - MIN(F[Prod])",
    ] {
        for way in ["ASC", "DESC"] {
            let q = format!(
                "EVALUATE TOPN(10, SUMMARIZECOLUMNS(F[Ord], F[K], \"a\", {value}), [a], {way}, F[Ord], ASC, F[K], ASC)"
            );
            s.execute("dax.clear_cache", &json!({})).unwrap();
            KEPT.with(|k| k.set((0, 0)));
            // (not from the rows of the first numbers)
            let unread = Draw::one("leading::near::LARGE", usize::MAX);
            let (got, why) = with(Some(Arc::new(unread)), || by_blocks(&mut s, &q));
            let (met, kept) = KEPT.with(std::cell::Cell::get);
            assert!(met > 15_000 && kept * 2 < met, "{kept} kept of {met}: {q}");
            let listed = Draw::one("batch::firsts::LEAST", usize::MAX);
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let (want, _) = with(Some(Arc::new(listed)), || by_blocks(&mut s, &q));
            let alike = want.is_ok() && as_the_reference(&want, &got, false);
            assert!(
                why.is_none() && alike,
                "{q}\n{why:?} {:?}",
                apart(&want, &got, EXACT)
            );
        }
    }
}
