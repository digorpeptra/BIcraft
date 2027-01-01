//! Columns of a table just imported: a question has the same answer to the bit while their rows wait to be numbered, while
//! somebody numbers them, and once they are ready, asked by one or by several at once. `BICRAFT_FUZZ_CASES` and
//! `BICRAFT_FUZZ_SEED` run more or others.

use std::sync::Arc;

use bicraft_vertipaq::CellValue;

use super::super::super::store::{ALWAYS_BY_ROW, WaitingColumn};
use super::super::ranks::ENDS_MET;
use super::super::same_tests::{
    Answer, Draw, EXACT, TEXTS_AS_ROWS, agree, apart, filled, inject, inject_waiting, of_rows, reference,
    session, several, unanswered, var, wider,
};
use super::super::storage::blocks::AS_READ;
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::run::asread::{BY_CODE, PRODUCTS, READ, SHARED};
use super::tests::{as_the_reference, by_blocks, by_blocks_shared, two_groups, value};

/// Languages that tell texts apart by rules of their own, and letters their rules are about.
const LANGUAGES: [(&str, &[&str]); 7] = [
    ("fr-FR", &["é", "É", "è", "œ", "Œ", "ç", "à", "-", "x"]),
    ("de-DE", &["ß", "ü", "Ü", "ä", "a", "ö", "S", "'"]),
    ("cs-CZ", &["ë", "ė", "ch", "C", "h", "č", "Č", "d"]),
    ("tr-TR", &["i", "I", "ı", "İ", "ş", "Ş", "ğ", "k"]),
    ("ru-RU", &["ж", "Ж", "ё", "е", "й", "Щ", "-", "x"]),
    ("ja-JP", &["ア", "ｱ", "あ", "カ", "漢", "字", "Ａ", "a"]),
    ("el-GR", &["σ", "Σ", "ς", "ά", "α", "Ω", "ω", "x"]),
];

/// Queries of a model.
const PER_MODEL: u64 = 12;

/// Whether the tests ask for tables written and read back (`docs/dev/checks.md`): no column of theirs waits as it was read, so that
/// the answers are compared and not which columns were read so.
fn read_back() -> bool {
    bicraft_env::var("BICRAFT_TABLE_READ_BACK").is_ok_and(|v| v.trim() == "1")
}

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
    assert!(read_back() || by_row as u64 > cases / 20, "{by_row}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(read_back() || read as u64 > cases / 2, "{read}");
}

/// The first questions wait for no code of what they add up, and those that come back to it have the codes.
#[test]
fn what_is_added_up_is_not_numbered_first() {
    if read_back() {
        return;
    }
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

/// A column added up for members that a row leads to several of (a tag of several squads, a month on several plans) is read as the
/// import kept it, and each member has what its rows add up to, by one such column, two, and others beside them.
#[test]
fn what_members_share_is_added_up_as_it_was_read() {
    let mut each = [0; 5];
    for seed in 0..24 {
        let mut r = Rng(10_480_000 + seed);
        let d = several(&mut r, false);
        let mut s = session(&d);
        for by in [
            "Team[Squad]",
            "Team[Squad], Prod[Name]",
            "Team[Squad], Team[Size]",
            "Plans[Month], Team[Squad]",
        ] {
            let c = *r.pick::<&str>(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]);
            for (agg, met) in ["SUM", "AVERAGE", "MIN", "MAX", "COUNT"]
                .into_iter()
                .zip(&mut each)
            {
                let before = SHARED.with(std::cell::Cell::get);
                let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"a\", {agg}({c}))");
                inject(&s, &d);
                let (ready, _) = by_blocks(&mut s, &q);
                inject_waiting(&s, &d, &mut r, 1);
                let (got, _) = by_blocks(&mut s, &q);
                assert!(
                    agree(&ready, &got, false, EXACT),
                    "seed {seed} {q}: {:?}",
                    apart(&ready, &got, EXACT)
                );
                *met += SHARED.with(std::cell::Cell::get) - before;
            }
        }
    }
    assert!(read_back() || each.iter().all(|shared| *shared > 10), "{each:?}");
}

/// What a `FILTER` over all the values of a column compares waits for no code, nor does a key of a table that the question does not
/// name; that key has its codes once a question goes to that table.
#[test]
fn what_is_compared_among_all_values_waits_for_no_code() {
    let mut r = Rng(10_480_100);
    let d = wider(&mut r);
    let mut s = session(&d);
    let ready =
        |s: &crate::Session, c: &str| crate::preview::ready_columns(s, "sales").contains(&c.to_string());
    for all in ["ALL", "DISTINCT", "VALUES"] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], FILTER({all}(Sales[Weight]), Sales[Weight] > 3), \"a\", SUM(Sales[Qty]))"
        );
        inject(&s, &d);
        let (want, _) = by_blocks(&mut s, &q);
        inject_waiting(&s, &d, &mut r, 1);
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None);
        assert!(
            agree(&want, &got, false, EXACT),
            "{q}: {:?}",
            apart(&want, &got, EXACT)
        );
        assert!(!ready(&s, "weight"), "{all}");
    }
    let key = "FILTER(VALUES(Sales[Date]), Sales[Date] > 0), \"a\", SUM(Sales[Qty])";
    for (by, made) in [("Prod[Name]", false), ("Cal[Month]", true)] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, {key})");
        inject(&s, &d);
        let (want, _) = by_blocks(&mut s, &q);
        inject_waiting(&s, &d, &mut r, 1);
        let (got, _) = by_blocks(&mut s, &q);
        assert!(
            agree(&want, &got, false, EXACT),
            "{q}: {:?}",
            apart(&want, &got, EXACT)
        );
        assert!(read_back() || !made || ready(&s, "date"), "{q}");
    }
}

/// The least and the greatest number of each cell are the same whether they are looked for among the rows' numbers or in the order of
/// the column's, which nobody makes for them when nearly each row has its own.
#[test]
fn the_ends_of_many_numbers_are_found_by_row() {
    let mut r = Rng(10_480_200);
    let number = |i: usize| match i % 11 {
        0 => None,
        k => Some((i * 7_919 % 100_003) as i64 * if k % 2 == 0 { -1 } else { 1 }),
    };
    let cells: [(&str, &dyn Fn(i64) -> CellValue); 3] = [
        ("Qty", &CellValue::Int),
        ("Amount", &CellValue::Decimal),
        ("Weight", &|n| CellValue::Real(n as f64 / 7.0)),
    ];
    for (column, of) in cells {
        let cell = |i: usize| number(i).map_or(CellValue::Null, of);
        let d = filled(of_rows(&mut r, 3_000), column, cell);
        let mut s = session(&d);
        // (as an import leaves its columns, once they are ready)
        some_ready(&inject_waiting(&s, &d, &mut r, 1), &mut r, 100);
        let c = format!("Sales[{column}]");
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", MIN({c}), \"b\", MAX({c}), \"c\", SUM({c}))"
        );
        let before = BY_CODE.with(std::cell::Cell::get);
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None);
        assert_eq!(BY_CODE.with(std::cell::Cell::get) - before, 2, "{c}");
        // (the question after it has their order made, with the same answer)
        let next = q.replace("\"c\"", "\"d\"");
        let (again, _) = by_blocks(&mut s, &next);
        assert_eq!(BY_CODE.with(std::cell::Cell::get) - before, 2, "{c}");
        for (q, got) in [(&q, &got), (&next, &again)] {
            let want = reference(&mut s, q);
            let why = apart(&want, got, EXACT);
            assert!(as_the_reference(&want, got, false), "{q}: {why:?}");
        }
    }
    // Numbers that rise are in order as they are.
    let d = filled(of_rows(&mut r, 3_000), "Qty", |i| CellValue::Int(i as i64));
    let mut s = session(&d);
    some_ready(&inject_waiting(&s, &d, &mut r, 1), &mut r, 100);
    let before = BY_CODE.with(std::cell::Cell::get);
    let q = "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", MIN(Sales[Qty]))";
    let (got, _) = by_blocks(&mut s, q);
    assert_eq!(BY_CODE.with(std::cell::Cell::get), before);
    assert_eq!(
        got.unwrap().to_string(),
        reference(&mut s, q).unwrap().to_string()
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
        assert!(read_back() || !crate::preview::ready_columns(&s, "sales").is_empty());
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
    if !read_back() {
        assert_eq!(read, [(3, false), (3, false), (3, false), (3, false), (2, true)]);
    }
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

/// Texts and pieces of texts are looked for so whatever the language of the model is, its letters written in their two cases and with
/// their accents: the rows are those of the ready column, whose codes nobody makes.
#[test]
fn texts_of_a_language_are_looked_for_among_the_rows() {
    let mut kept = std::collections::BTreeMap::new();
    let mut found = 0;
    for (n, (culture, letters)) in LANGUAGES.into_iter().enumerate() {
        let mut r = Rng(13_950_000 + n as u64);
        let word = |r: &mut Rng, most: u64| -> String {
            (0..=r.below(most)).map(|_| *r.pick::<&str>(letters)).collect()
        };
        let mut texts: Vec<String> = Vec::new();
        for i in 0..40_000usize {
            let text = match i % 40 {
                // (one of those before, in the other case)
                3 => texts[i / 2].to_uppercase(),
                4 => texts[i / 2].to_lowercase(),
                _ => format!("{}{}", word(&mut r, 5), i / 3),
            };
            texts.push(text);
        }
        let tag = |i: usize| match i % 97 {
            4 => CellValue::Null,
            _ => CellValue::Text(texts[i].clone()),
        };
        let d = filled(of_rows(&mut r, texts.len() as u64), "Tag", tag);
        let mut s = session(&d);
        s.model.as_mut().unwrap().culture = Some(culture.into());
        let mut filters = Vec::new();
        for _ in 0..4 {
            let (a, b) = (r.pick(&texts).clone(), r.pick(&texts).to_uppercase());
            filters.push(format!("TREATAS({{\"{a}\", \"{b}\"}}, Sales[Tag])"));
            filters.push(format!("FILTER(ALL(Sales[Tag]), Sales[Tag] = \"{b}\")"));
            filters.push(format!(
                "FILTER(KEEPFILTERS(VALUES(Sales[Tag])), Sales[Tag] IN {{\"{a}\", \"{b}\"}})"
            ));
        }
        let looked_for = filters.len();
        for _ in 0..6 {
            let piece = word(&mut r, 2);
            filters.push(format!(
                "FILTER(KEEPFILTERS(VALUES(Sales[Tag])), CONTAINSSTRING(Sales[Tag], \"{piece}\"))"
            ));
        }
        for (k, filter) in filters.iter().enumerate() {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Prod[Name], {filter}, \"a\", SUM(Sales[Qty]), \"b\", COUNTROWS(Sales))"
            );
            inject(&s, &d);
            let (ready, _) = by_blocks(&mut s, &q);
            let want = reference(&mut s, &q);
            assert!(
                as_the_reference(&want, &ready, false),
                "{culture}: {q}: {:?}",
                apart(&want, &ready, EXACT)
            );
            found += usize::from(ready.as_ref().is_ok_and(|v| v.to_string().len() > 2));
            inject_waiting(&s, &d, &mut r, 17_000);
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None);
            assert!(
                agree(&ready, &got, false, EXACT),
                "{culture}: {q}: {:?}",
                apart(&ready, &got, EXACT)
            );
            let made = crate::preview::ready_columns(&s, "sales");
            let as_it_was = !made.iter().any(|c| c == "tag");
            assert!(as_it_was || k >= looked_for, "{culture}: {q}");
            *kept.entry(culture).or_insert(0) += usize::from(as_it_was && k >= looked_for);
        }
    }
    assert!(found > 100, "{found} found something");
    if read_back() {
        return;
    }
    // (where two letters that are one are found as two, the spelling its column keeps tells)
    for culture in ["fr-FR", "de-DE", "ru-RU", "ja-JP"] {
        assert_eq!(kept.get(culture), Some(&6), "{culture}: {kept:?}");
    }
    assert!(kept.values().sum::<usize>() < 6 * kept.len(), "{kept:?}");
}

/// A piece of text is looked for among the texts that the chunks of a column have, where they are few: once for each of a chunk's, and
/// no code of the column is made.
#[test]
fn a_piece_is_looked_for_in_the_few_texts_of_each_chunk() {
    TEXTS_AS_ROWS.with(|t| t.set(true));
    for (n, culture) in ["en-US", "fr-FR"].into_iter().enumerate() {
        let mut r = Rng(13_970_000 + n as u64);
        let tag = |i: usize| match i % 101 {
            7 => CellValue::Null,
            _ => CellValue::Text(format!("{} n° {}", ["Été", "ÉTÉ", "Hiver"][i % 3], i * 7 % 130)),
        };
        let d = filled(of_rows(&mut r, 90_000), "Tag", tag);
        let mut s = session(&d);
        s.model.as_mut().unwrap().culture = Some(culture.into());
        for piece in ["n° 12", "été", "HIVER N", "9", "nowhere"] {
            for test in [
                format!("CONTAINSSTRING(Sales[Tag], \"{piece}\")"),
                format!("SEARCH(\"{piece}\", Sales[Tag], 1, 0) >= 1"),
            ] {
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS(Prod[Name], FILTER(KEEPFILTERS(VALUES(Sales[Tag])), {test}), \"a\", SUM(Sales[Qty]), \"b\", COUNTROWS(Sales))"
                );
                inject(&s, &d);
                let (ready, _) = by_blocks(&mut s, &q);
                // (a first chunk long enough not to be numbered as it comes)
                inject_waiting(&s, &d, &mut r, 140_000);
                let (got, why) = by_blocks(&mut s, &q);
                assert_eq!(why, None);
                assert!(
                    agree(&ready, &got, false, EXACT),
                    "{culture}: {q}: {:?}",
                    apart(&ready, &got, EXACT)
                );
                let made = crate::preview::ready_columns(&s, "sales");
                assert!(!made.iter().any(|c| c == "tag"), "{culture}: {q}");
            }
        }
    }
    TEXTS_AS_ROWS.with(|t| t.set(false));
}

/// The first and the last text of each group are found by comparing the texts of its rows, in the order of the language, a blank and a
/// group without a text among them; a column asked often is put in order once.
#[test]
fn the_ends_of_groups_are_those_of_the_order() {
    TEXTS_AS_ROWS.with(|t| t.set(true));
    let before = ENDS_MET.with(std::cell::Cell::get);
    for (n, (culture, letters)) in LANGUAGES
        .into_iter()
        .chain([("en-US", &["a", "B", "é", "-", "Z"][..])])
        .enumerate()
    {
        let mut r = Rng(13_960_000 + n as u64);
        let texts: Vec<CellValue> = (0..20_000)
            .map(|i| match i % 11 {
                0 => CellValue::Null,
                _ => {
                    let word: String = (0..=r.below(4)).map(|_| *r.pick::<&str>(letters)).collect();
                    CellValue::Text(format!("{word}{}", i % 7_000))
                }
            })
            .collect();
        let d = filled(of_rows(&mut r, texts.len() as u64), "Tag", |i| texts[i].clone());
        let mut s = session(&d);
        s.model.as_mut().unwrap().culture = Some(culture.into());
        for by in ["Prod[Name]", "Sales[Qty]", "Cal[Month], Prod[Name]"] {
            for under in ["", "FILTER(ALL(Prod[Name]), Prod[Name] <> \"p1\"), "] {
                // (in memory as an import has them)
                inject_waiting(&s, &d, &mut r, 17_000);
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS({by}, {under}\"a\", MIN(Sales[Tag]), \"b\", MAX(Sales[Tag]))"
                );
                for again in 0..4 {
                    let q = q.replace("\"a\"", &format!("\"a{again}\""));
                    let (got, _) = by_blocks(&mut s, &q);
                    let want = reference(&mut s, &q);
                    assert!(
                        as_the_reference(&want, &got, false),
                        "{culture}: {q}: {:?}",
                        apart(&want, &got, EXACT)
                    );
                }
            }
        }
    }
    TEXTS_AS_ROWS.with(|t| t.set(false));
    let met = ENDS_MET.with(std::cell::Cell::get) - before;
    assert!(met > 20, "{met}");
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

/// The few rows a list shows are read as they were imported, a text in the spelling that comes first in the column, by whatever
/// row it is there: in a part of the column before, in the same one, or in none of its rows though the part holds it.
#[test]
fn the_rows_of_a_list_are_shown_without_the_codes_of_their_columns() {
    let mut r = Rng(11_440_000);
    let mut read = 0;
    for case in 0..4u64 {
        let several = 40 + 9_000 * case as usize;
        // (nearly each row has a text of its own, some of which come again in another case)
        let text = |i: usize| match (i % 13, i % 10) {
            (4, _) => CellValue::Null,
            (_, 0) => CellValue::Text(format!("ROW-Number-{:05}", i * 7 % several)),
            (_, 1) => CellValue::Text(format!("row-number-{:05}", i * 7 % several)),
            (7, _) if case == 3 => CellValue::Text(format!("Ligne \u{e9}tendue {i}")),
            _ => CellValue::Text(format!("Row-number-{i:05}")),
        };
        let real = |i: usize| match i % 9 {
            0 => CellValue::Null,
            k => CellValue::Real((i + 1) as f64 / 7.1 + k as f64),
        };
        let d = filled(of_rows(&mut r, 90_000), "Tag", text);
        let d = filled(d, "Weight", real);
        let d = filled(d, "Amount", |i| CellValue::Decimal(i as i64 * 7_919 % 30_011));
        let mut s = session(&d);
        for (take, order) in [(1, "DESC"), (40, "ASC"), (400, "DESC")] {
            let q = format!(
                "EVALUATE TOPN({take}, SELECTCOLUMNS(Sales, \"k\", Sales[Amount], \"t\", Sales[Tag], \"w\", Sales[Weight], \
                 \"q\", Sales[Qty]), [k], {order}, [t], ASC) ORDER BY [k] {order}, [t] ASC"
            );
            inject(&s, &d);
            let (want, _) = by_blocks(&mut s, &q);
            // (long enough for their rows not to be numbered as they come)
            for chunk in [140_000, 400_000] {
                let all = inject_waiting(&s, &d, &mut r, chunk);
                let before = READ.with(std::cell::Cell::get);
                let (got, why) = by_blocks(&mut s, &q);
                assert_eq!(why, None);
                assert!(
                    agree(&want, &got, false, EXACT),
                    "case {case}, {chunk} rows at a time, {q}: {:?}",
                    apart(&want, &got, EXACT)
                );
                let ready = crate::preview::ready_columns(&s, "sales");
                if read_back() {
                    continue;
                }
                assert_eq!(ready.contains(&"tag".into()), case == 3, "case {case}: {ready:?}");
                for other in ["weight", "amount"] {
                    assert!(!ready.contains(&other.into()), "case {case}: {ready:?}");
                }
                read += READ.with(std::cell::Cell::get) - before;
                drop(all);
            }
        }
    }
    assert!(read_back() || read > 60, "{read}");
}

/// Two columns multiplied for each row are added up as they were imported, whatever they are of and whoever sees the rows, and the
/// product has the type that theirs make: an amount times a number is rounded as an amount, two amounts make a decimal number.
#[test]
fn two_columns_are_multiplied_as_they_were_read() {
    let before = PRODUCTS.with(std::cell::Cell::get);
    let mut asked = 0;
    for seed in 0..16u64 {
        let mut r = Rng(11_440_500 + seed);
        let d = if seed % 2 == 0 {
            several(&mut r, false)
        } else {
            wider(&mut r)
        };
        let mut s = session(&d);
        for f in ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"] {
            let columns = ["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"];
            let (a, b) = (*r.pick::<&str>(&columns), *r.pick::<&str>(&columns));
            let by = *r.pick::<&str>(&["", "Prod[Name], ", "Cal[Month], ", "Sales[Tag], "]);
            let by = if seed % 2 == 0 && r.chance(60) {
                "Team[Squad], "
            } else {
                by
            };
            let q = format!("EVALUATE SUMMARIZECOLUMNS({by}\"a\", {f}(Sales, {a} * {b}))");
            inject(&s, &d);
            let want = reference(&mut s, &q);
            for ready in [0, 40] {
                let all = inject_waiting(&s, &d, &mut r, 1);
                some_ready(&all, &mut r, ready);
                let (got, why) = by_blocks(&mut s, &q);
                assert_eq!(why, None, "{q}");
                assert!(
                    as_the_reference(&want, &got, false),
                    "seed {seed} {q}: {:?}",
                    apart(&want, &got, EXACT)
                );
                asked += 1;
            }
        }
    }
    let made = PRODUCTS.with(std::cell::Cell::get) - before;
    assert!(read_back() || made * 2 > asked, "{made} of {asked}");
}

/// The products of two columns that wait to be numbered are kept for the next question that asks for them in the same cells: its rows
/// are not multiplied again.
#[test]
fn products_of_columns_as_they_were_read_are_kept() {
    let mut r = Rng(12_000_100);
    let d = of_rows(&mut r, 3_000);
    let mut s = session(&d);
    let x = "SUMX(Sales, Sales[Qty] * Sales[Amount])";
    let asked = [
        format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", {x})"),
        format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"b\", {x} + 1)"),
    ];
    inject(&s, &d);
    // (the reference empties what is kept)
    let answers: Vec<_> = asked.iter().map(|q| reference(&mut s, q)).collect();
    inject_waiting(&s, &d, &mut r, 1);
    let mut made = Vec::new();
    for (q, want) in asked.iter().zip(&answers) {
        let before = PRODUCTS.with(std::cell::Cell::get);
        let (got, why) = super::by_plan(|| evaluate(&mut s, q, true));
        assert_eq!(why, None, "{q}");
        assert!(
            as_the_reference(want, &got, false),
            "{q}: {:?}",
            apart(want, &got, EXACT)
        );
        made.push(PRODUCTS.with(std::cell::Cell::get) - before);
    }
    assert!(read_back() || made == [1, 0], "{made:?}");
}

/// The rows that a filter leaves in each cell are counted without a code of any column but those of the cells.
#[test]
fn rows_are_counted_without_the_codes_of_a_column() {
    let mut r = Rng(11_440_900);
    let mut ready = Vec::new();
    for _ in 0..6 {
        let d = of_rows(&mut r, 3_000);
        let mut s = session(&d);
        let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], FILTER(KEEPFILTERS(VALUES(Sales[Weight])), Sales[Weight] > 3), \
                 \"a\", COUNTROWS(Sales))";
        inject(&s, &d);
        let want = reference(&mut s, q);
        inject_waiting(&s, &d, &mut r, 1);
        let (got, why) = by_blocks(&mut s, q);
        assert_eq!(why, None);
        assert!(
            as_the_reference(&want, &got, false),
            "{:?}",
            apart(&want, &got, EXACT)
        );
        ready.push(crate::preview::ready_columns(&s, "sales"));
    }
    // (a filter that reaches the sales through their products reads the key it goes by)
    let but_keys = |of: &Vec<String>| of.iter().all(|c| c == "tag" || c == "prod");
    let alone = ready.iter().filter(|of| *of == &["tag"]).count();
    assert!(
        read_back() || ready.iter().all(but_keys) && alone > 3,
        "{ready:?}"
    );
}
