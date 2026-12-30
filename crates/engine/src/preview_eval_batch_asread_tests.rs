//! Columns of a table just imported: a question has the same answer to the bit while their rows wait to be numbered, while
//! somebody numbers them, and once they are ready, asked by one or by several at once. `BICRAFT_FUZZ_CASES` and
//! `BICRAFT_FUZZ_SEED` run more or others.

use std::sync::Arc;

use bicraft_vertipaq::CellValue;

use super::super::super::store::{ALWAYS_BY_ROW, WaitingColumn};
use super::super::same_tests::{
    Answer, Draw, EXACT, agree, apart, filled, inject, inject_waiting, of_rows, reference, session,
    unanswered, var, wider,
};
use super::super::storage::blocks::AS_READ;
use super::super::storage_fuzz::Rng;
use super::run::asread::READ;
use super::tests::{as_the_reference, by_blocks, by_blocks_shared, two_groups, value};

/// Queries of a model.
const PER_MODEL: u64 = 12;

/// A column of numbers of the sales added up alone.
fn added(r: &mut Draw) -> String {
    let agg = *r.pick::<&str>(&["SUM", "SUM", "AVERAGE", "MIN", "MAX", "COUNT"]);
    let c = *r.pick::<&str>(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]", "Sales[Date]"]);
    match (agg, c) {
        ("SUM" | "AVERAGE", "Sales[Date]") => format!("MAX({c})"),
        _ => format!("{agg}({c})"),
    }
}

/// A range of the values of a column, as a slicer writes it.
fn range(r: &mut Draw) -> String {
    if r.chance(20) {
        let c = *r.pick::<&str>(&["Sales[Tag]", "Sales[Tag]", "Prod[Name]"]);
        let mut t = || *r.pick::<&str>(&["a", "B", "x", "1", "t1", "T2", "ß", "é", "p3", "P1", ""]);
        let (t, u) = (t(), t());
        return match r.below(6) {
            0 => format!("TREATAS({{\"{t}\"}}, {c})"),
            1 => format!("TREATAS({{\"{t}\", \"{u}\"}}, {c})"),
            2 => format!("FILTER(ALL({c}), {c} = \"{t}\")"),
            3 => format!("FILTER(KEEPFILTERS(VALUES({c})), {c} IN {{\"{t}\", \"{u}\"}})"),
            4 => format!("FILTER(KEEPFILTERS(VALUES({c})), NOT(ISBLANK({c})))"),
            _ => format!("FILTER(VALUES({c}), ISBLANK({c}))"),
        };
    }
    if r.chance(10) {
        let c = *r.pick::<&str>(&["Sales[Qty]", "Sales[Weight]", "Sales[Amount]", "Prod[Price]"]);
        let n = r.below(9) as i64 - 2;
        return match r.below(3) {
            0 => format!("TREATAS({{{n}}}, {c})"),
            1 => format!("TREATAS({{{n}, {}}}, {c})", n + 1),
            _ => format!("TREATAS({{{n}, BLANK()}}, {c})"),
        };
    }
    if r.chance(25) {
        let c = *r.pick::<&str>(&["Sales[Tag]", "Prod[Name]"]);
        let t = *r.pick::<&str>(&["a", "B", "x", "1", "0", "2", "4", "ss", ""]);
        return match r.below(3) {
            0 => format!("FILTER(KEEPFILTERS(VALUES({c})), SEARCH(\"{t}\", {c}, 1, 0) >= 1)"),
            1 => format!("FILTER(VALUES({c}), CONTAINSSTRING({c}, \"{t}\"))"),
            _ => format!("FILTER(ALL({c}), CONTAINSSTRINGEXACT({c}, \"{t}\"))"),
        };
    }
    let c = *r.pick::<&str>(&[
        "Sales[Qty]",
        "Sales[Weight]",
        "Sales[Amount]",
        "Prod[Price]",
        "Info[Grade]",
        "Sales[Date]",
    ]);
    let least = r.below(9) as i64 - 4;
    let most = least + r.below(30) as i64;
    let (from, to) = (*r.pick::<&str>(&[">=", ">"]), *r.pick::<&str>(&["<=", "<"]));
    let of = *r.pick::<&str>(&[
        "KEEPFILTERS(VALUES",
        "KEEPFILTERS(VALUES",
        "(VALUES",
        "(ALL",
        "(DISTINCT",
    ]);
    match r.below(6) {
        0 => format!("FILTER({of}({c})), {c} {from} {least})"),
        2 => format!("FILTER({of}({c})), ISBLANK({c}))"),
        3 => format!("FILTER({of}({c})), NOT(ISBLANK({c})))"),
        1 => format!("FILTER({of}({c})), {c} = {least})"),
        _ => format!("FILTER({of}({c})), AND({c} {from} {least}, {c} {to} {most}))"),
    }
}

/// An expression over the rows of the sales.
fn computed(r: &mut Draw) -> String {
    let c = |r: &mut Draw| *r.pick::<&str>(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]);
    let (a, b, n) = (c(r), c(r), r.below(9) as i64 - 3);
    let f = *r.pick::<&str>(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
    let body = match r.below(6) {
        0 => format!("{a} * {b}"),
        1 => format!("{a} - {b}"),
        2 => format!("IF({a} > {n}, {b}, 0)"),
        3 => format!("IF({a} <= {n}, {b})"),
        4 => format!("{a} * (1 + {b})"),
        _ => a.to_string(),
    };
    match r.below(3) {
        0 => format!("{f}(FILTER(Sales, {b} >= {n}), {body})"),
        _ => format!("{f}(Sales, {body})"),
    }
}

/// What a report asks first: sums by some columns, under ranges.
fn first(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let of = |r: &mut Draw| match r.below(6) {
        0 => value(r),
        5 => computed(r),
        1 => format!("CALCULATE({}, {})", added(r), range(r)),
        _ => added(r),
    };
    let (a, b) = (of(r), of(r));
    let by = match r.below(3) {
        0 => String::new(),
        1 => format!("{g}, "),
        _ => format!("{g}, {k}, "),
    };
    match r.below(3) {
        0 => format!("EVALUATE SUMMARIZECOLUMNS({by}\"a\", {a}, \"b\", {b})"),
        1 => format!(
            "DEFINE VAR __F0 = {} EVALUATE SUMMARIZECOLUMNS({by}__F0, \"a\", {a}, \"b\", {b})",
            range(r)
        ),
        _ => format!(
            "DEFINE VAR __F0 = {} VAR __F1 = {} EVALUATE SUMMARIZECOLUMNS({by}__F0, __F1, \"a\", {a}, \"b\", COUNTROWS(Sales))",
            range(r),
            range(r)
        ),
    }
}

/// Some of `all` made ready.
fn some_ready(all: &[Arc<WaitingColumn>], r: &mut Rng, percent: u64) {
    for c in all {
        if r.chance(percent) {
            c.data().unwrap();
        }
    }
}

/// The answers of `q` asked by three at once, on one session, while the columns of `all` are made ready.
fn asked_by_several(s: &crate::Session, q: &str, all: &[Arc<WaitingColumn>]) -> Vec<Answer> {
    std::thread::scope(|scope| {
        let asked: Vec<_> = (0..3).map(|_| scope.spawn(|| by_blocks_shared(s, q))).collect();
        all.iter().rev().for_each(|c| drop(c.data()));
        asked.into_iter().map(|a| a.join().unwrap()).collect()
    })
}

#[test]
fn a_question_has_one_answer_before_and_after_the_codes() {
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0938_0001);
    let mut wrong: Vec<String> = Vec::new();
    let before = READ.with(std::cell::Cell::get);
    let mut unsure = 0;
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let d = wider(&mut r);
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let q = first(&mut r);
            inject(&s, &d);
            let reference = reference(&mut s, &q);
            if unanswered(&reference) {
                unsure += 1;
                continue;
            }
            // (every column waits, or some are ready, or one after the other becomes so while the question is asked, by one or
            // by several)
            for way in ["waiting", "by row", "some ready", "being made", "several"] {
                let all = inject_waiting(&s, &d, &mut r.r, 1);
                ALWAYS_BY_ROW.with(|a| a.set(way == "by row"));
                if way == "some ready" {
                    some_ready(&all, &mut r.r, 50);
                }
                if way == "several" {
                    for got in asked_by_several(&s, &q, &all) {
                        if !as_the_reference(&reference, &got, false) {
                            let (want, got) = apart(&reference, &got, EXACT);
                            wrong.push(format!(
                                "seed {seed} query {i}, {way}\n  {q}\n  reference {want}\n  got       {got}"
                            ));
                        }
                    }
                    continue;
                }
                let (got, why) = std::thread::scope(|scope| {
                    if way == "being made" {
                        scope.spawn(|| all.iter().for_each(|c| drop(c.data())));
                    }
                    by_blocks(&mut s, &q)
                });
                if why.is_some() || !as_the_reference(&reference, &got, false) {
                    let (want, got) = apart(&reference, &got, EXACT);
                    wrong.push(format!(
                        "seed {seed} query {i}, {way} ({why:?})\n  {q}\n  reference {want}\n  got       {got}"
                    ));
                }
            }
        }
        if wrong.len() >= 3 {
            break;
        }
    }
    let read = READ.with(std::cell::Cell::get) - before;
    let by_row = AS_READ.with(std::cell::Cell::get);
    println!(
        "columns read as the import kept them: {read}, by expressions: {by_row}; without a reference: {unsure}"
    );
    assert!(by_row as u64 > cases / 20, "{by_row}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(read as u64 > cases / 2, "{read}");
}

/// The first questions wait for no code of what they add up, and those that come back to it have the codes.
#[test]
fn what_is_added_up_is_not_numbered_first() {
    let mut r = Rng(9_380_001);
    let d = wider(&mut r);
    let mut s = session(&d);
    let all = inject_waiting(&s, &d, &mut r, 1);
    let q = |n: usize| {
        format!(
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], FILTER(VALUES(Sales[Weight]), Sales[Weight] < 1000000000{n}), \"a\", SUM(Sales[Qty]), \
             \"b\", CALCULATE(SUM(Sales[Qty]), ALL(Prod)), \"c\", MAX(Sales[Qty]))"
        )
    };
    let ready = |s: &crate::Session| {
        let ready = crate::preview::ready_columns(s, "sales");
        ["qty", "weight"].map(|c| ready.iter().any(|r| r == c))
    };
    // (rows are counted without a column, whatever the tables are related by)
    let counted = "EVALUATE ROW(\"a\", COUNTROWS(Sales), \"b\", COUNTROWS(Prod))";
    assert_eq!(by_blocks(&mut s, counted).1, None);
    assert!(all.iter().all(|c| c.ready().is_none()));
    let (mut answers, mut made) = (Vec::new(), Vec::new());
    for n in 0..8 {
        let (got, why) = by_blocks(&mut s, &q(n));
        assert_eq!(why, None);
        answers.push(got);
        made.push(ready(&s));
        // (nor is the key of a table that nothing filters)
        assert!(!crate::preview::ready_columns(&s, "sales").contains(&"date".into()));
    }
    assert_eq!((made[0], made[7]), ([false; 2], [true; 2]), "{made:?}");
    assert!(answers.iter().all(|a| agree(&answers[0], a, false, EXACT)));
    assert!(
        all.iter().any(|c| c.ready().is_none()),
        "nobody asked for the others"
    );
}

/// The least and the greatest of zeros of both signs are the zero that the column keeps, that of its first row.
#[test]
fn a_zero_has_the_sign_of_the_first_one() {
    for first in [0.0, -0.0] {
        let mut r = Rng(9_380_003);
        let zero = |i: usize| CellValue::Real(if i == 0 { first } else { [0.0, -0.0][i % 2] });
        let d = filled(of_rows(&mut r, 300), "Weight", zero);
        let mut s = session(&d);
        let q = "EVALUATE ROW(\"a\", MIN(Sales[Weight]), \"b\", MAX(Sales[Weight]))";
        let (ready, _) = by_blocks(&mut s, q);
        inject_waiting(&s, &d, &mut r, 1);
        let (got, why) = by_blocks(&mut s, q);
        assert_eq!(why, None);
        // (compared as they are written, not as numbers, of which the two are equal)
        assert_eq!(got.unwrap().to_string(), ready.unwrap().to_string());
        assert!(!crate::preview::ready_columns(&s, "sales").is_empty());
        // (which tells nothing of what is no zero)
        let d = filled(d, "Weight", |i| {
            if i % 7 == 3 { CellValue::Real(2.5) } else { zero(i) }
        });
        inject_waiting(&s, &d, &mut r, 1);
        let q =
            "EVALUATE ROW(\"a\", SUM(Sales[Weight]), \"b\", MAX(Sales[Weight]), \"c\", COUNT(Sales[Weight]))";
        assert_eq!(by_blocks(&mut s, q).1, None);
        assert_eq!(crate::preview::ready_columns(&s, "sales"), Vec::<String>::new());
    }
}

/// What is no number, and the infinities, are values: neither blanks nor out of what they are compared with.
#[test]
fn what_is_no_number_is_no_blank() {
    let mut r = Rng(9_380_004);
    let weight = |i: usize| match i % 50 {
        0 => CellValue::Null,
        1 => CellValue::Real(f64::NAN),
        2 => CellValue::Real(f64::INFINITY),
        3 => CellValue::Real(f64::NEG_INFINITY),
        n => CellValue::Real(n as f64 / 7.0),
    };
    let d = filled(of_rows(&mut r, 3_000), "Weight", weight);
    let mut s = session(&d);
    let tests = [
        "Sales[Weight] >= 3",
        "Sales[Weight] < 3",
        "Sales[Weight] = 0",
        "ISBLANK(Sales[Weight])",
        "NOT(ISBLANK(Sales[Weight]))",
        "TRUE()",
    ];
    for test in tests {
        for added in [
            "COUNT(Sales[Weight])",
            "SUM(Sales[Weight])",
            "MIN(Sales[Weight])",
            "MAX(Sales[Weight])",
        ] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Prod[Name], FILTER(VALUES(Sales[Weight]), {test}), \"a\", {added}, \"b\", COUNTROWS(Sales))"
            );
            inject(&s, &d);
            let (ready, _) = by_blocks(&mut s, &q);
            inject_waiting(&s, &d, &mut r, 1);
            let (got, _) = by_blocks(&mut s, &q);
            assert_eq!(ready.map(|v| v.to_string()), got.map(|v| v.to_string()), "{q}");
        }
    }
}

/// Texts with one for each row are searched where the file's pages left them, whatever stands between two of them, and numbers of
/// more than one chunk are compared and added up.
#[test]
fn texts_of_a_row_each_are_searched_as_they_were_read() {
    let mut r = Rng(9_380_002);
    let rows = 40_000usize;
    // (of every length, so that a length is now and then the digit looked for)
    let tag = |i: usize| match i % 97 {
        4 => CellValue::Null,
        5 => CellValue::Text(format!("Ab{i}")),
        6 => CellValue::Text(format!("aB{}", i - 1)),
        n => CellValue::Text(format!("{}-{i}", "tag".repeat(n % 7))),
    };
    let d = filled(of_rows(&mut r, rows as u64), "Tag", tag);
    let mut s = session(&d);
    let tests = [
        "SEARCH(\"4\", Sales[Tag], 1, 0) >= 1",
        "SEARCH(\"ab5\", Sales[Tag], 1, 0) >= 1",
        "CONTAINSSTRING(Sales[Tag], \"=\")",
        "CONTAINSSTRING(Sales[Tag], \"tAg-39\")",
        "CONTAINSSTRINGEXACT(Sales[Tag], \"Ab1\")",
    ];
    let mut read = Vec::new();
    for test in tests {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], FILTER(KEEPFILTERS(VALUES(Sales[Tag])), {test}), \"a\", SUM(Sales[Qty]), \"b\", \
             SUM(Sales[Weight]), \"c\", COUNTROWS(Sales))"
        );
        inject(&s, &d);
        let (ready, _) = by_blocks(&mut s, &q);
        inject_waiting(&s, &d, &mut r, 17_000);
        let before = READ.with(std::cell::Cell::get);
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None);
        assert!(
            agree(&ready, &got, false, EXACT),
            "{test}: {:?}",
            apart(&ready, &got, EXACT)
        );
        let made = crate::preview::ready_columns(&s, "sales");
        read.push((
            READ.with(std::cell::Cell::get) - before,
            made.iter().any(|c| c == "tag"),
        ));
    }
    // (that which tells a small letter from a capital depends on the spelling its column keeps)
    assert_eq!(read, [(3, false), (3, false), (3, false), (3, false), (2, true)]);
}

/// Rows that have one of a few ids, and those that have none, are looked for where the file's pages left them: nobody tells ten
/// million ids apart for one of them, however many questions ask for another.
#[test]
fn an_id_and_a_blank_are_looked_for_among_the_rows() {
    let mut r = Rng(11_280_001);
    let rows = 40_000usize;
    // (some spelled twice, of letters in ASCII and not, longer and shorter than eight bytes)
    let tag = |i: usize| match i % 97 {
        4 => CellValue::Null,
        5 => CellValue::Text(format!("Order-Ab{i}")),
        6 => CellValue::Text(format!("ORDER-aB{}", i - 1)),
        7 => CellValue::Text(format!("é{i}")),
        8 => CellValue::Text(format!("É{}", i - 1)),
        n if n % 2 == 0 => CellValue::Text(format!("{i}")),
        _ => CellValue::Text(format!("order-{i}")),
    };
    let d = filled(of_rows(&mut r, rows as u64), "Tag", tag);
    let mut s = session(&d);
    let filters = [
        "TREATAS({\"order-ab102\", \"order-ab102\"}, Sales[Tag])",
        "TREATAS({\"10\", \"É7\", \"none of them\"}, Sales[Tag])",
        "TREATAS({\"none of them\"}, Sales[Tag])",
        "FILTER(ALL(Sales[Tag]), Sales[Tag] = \"Order-11\")",
        "FILTER(KEEPFILTERS(VALUES(Sales[Tag])), Sales[Tag] IN {\"12\", \"order-13\"})",
        "FILTER(KEEPFILTERS(VALUES(Sales[Tag])), ISBLANK(Sales[Tag]))",
        "FILTER(ALL(Sales[Tag]), NOT(ISBLANK(Sales[Tag])))",
        "TREATAS({\"order-15\"}, Sales[Tag])",
    ];
    let asked = filters.map(|f| {
        format!(
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], {f}, \"a\", SUM(Sales[Qty]), \"b\", COUNTROWS(Sales), \"c\", \
             CALCULATE(COUNTROWS(Sales), ISBLANK(Sales[Tag])))"
        )
    });
    inject(&s, &d);
    let ready = asked.each_ref().map(|q| by_blocks(&mut s, q).0);
    // (one of them, the filter that finds nothing, leaves no row to show)
    let shown = |a: &Answer| a.as_ref().is_ok_and(|v| v.to_string().len() > 2);
    assert!(ready.iter().filter(|a| shown(a)).count() >= filters.len() - 1);
    inject_waiting(&s, &d, &mut r, 17_000);
    for (q, ready) in asked.iter().zip(&ready) {
        let (got, why) = by_blocks(&mut s, q);
        assert_eq!(why, None);
        assert!(
            agree(ready, &got, false, EXACT),
            "{q}: {:?}",
            apart(ready, &got, EXACT)
        );
        let made = crate::preview::ready_columns(&s, "sales");
        assert!(!made.iter().any(|c| c == "tag"), "{q}");
    }
}

/// An expression over the rows asks for no code of the numbers it reads, whether it is a product, a branch or under a condition,
/// and gives the answer of the ready columns, the first time and the next ones.
#[test]
fn an_expression_reads_the_number_of_each_row() {
    let mut r = Rng(11_280_002);
    let rows = 40_000usize;
    let qty = |i: usize| match i % 41 {
        3 => CellValue::Null,
        _ => CellValue::Int((i * 7_919 % 30_011) as i64 - 9_000),
    };
    let weight = |i: usize| match i % 37 {
        5 => CellValue::Null,
        _ => CellValue::Real((i * 104_729 % 39_983) as f64 / 7.0),
    };
    let d = filled(filled(of_rows(&mut r, rows as u64), "Qty", qty), "Weight", weight);
    let mut s = session(&d);
    let bodies = [
        "SUMX(Sales, Sales[Qty] * Sales[Weight])",
        "SUMX(Sales, Sales[Weight] * Sales[Weight])",
        "AVERAGEX(Sales, Sales[Weight] - Sales[Qty])",
        "SUMX(Sales, IF(Sales[Weight] > 1000, Sales[Qty], 0))",
    ];
    let asked = bodies.map(|b| format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", {b})"));
    inject(&s, &d);
    let ready = asked.each_ref().map(|q| by_blocks(&mut s, q).0);
    inject_waiting(&s, &d, &mut r, 17_000);
    ALWAYS_BY_ROW.with(|a| a.set(true));
    for _ in 0..2 {
        for (q, ready) in asked.iter().zip(&ready) {
            let (got, why) = by_blocks(&mut s, q);
            assert_eq!(why, None);
            assert!(
                agree(ready, &got, false, EXACT),
                "{q}: {:?}",
                apart(ready, &got, EXACT)
            );
            let made = crate::preview::ready_columns(&s, "sales");
            assert!(!made.iter().any(|c| c == "qty" || c == "weight"), "{q}: {made:?}");
        }
    }
    ALWAYS_BY_ROW.with(|a| a.set(false));
}
