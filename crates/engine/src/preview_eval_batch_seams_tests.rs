//! The seams between the parts of a computation (G919, G285): where a loop is cut into tasks, blocks, segments and
//! groups, and which way is taken by size, by threads or by processor. A fault there gives a wrong figure on large data
//! alone. Here the cuts themselves are drawn at random (`bicraft_env::seams`), so that a few rows cross them.
//!
//! Each question of the other random comparisons is answered the plainest way (one thread, the narrowest vectors,
//! the sizes of the program, which nothing here reaches), then with every cut drawn, on 1, 2, 3 and 7 threads, by a session of its
//! own: the answers are one, to the bit. The rows are 0, 1, and one below, at and one above the cuts. A failure names the few
//! cuts that make it, with their sizes.
//!
//! `BICRAFT_FUZZ_CUTS=2` asks the questions of any comparison of the plan so (`compared` in `preview_eval_batch_tests.rs`).
//! `BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED` and `BICRAFT_FUZZ_FAILURES` as elsewhere; `BICRAFT_FUZZ_SHOWN=1` lists the cuts read:
//! name, size in the program, size in the tests of the engine, threads that read it under a draw, those that had another size.
//! `BICRAFT_FUZZ_REAL` names some to leave as they are. `BICRAFT_FUZZ_ROWS=140000`: tables of so many rows, which cross the
//! program's own sizes; no cut is drawn, and a question that takes over ten seconds is left out. `BICRAFT_FUZZ_MODEL=9` begins at
//! that model of the seed (the last three digits that a failure says).

use std::collections::BTreeSet;
use std::sync::Arc;

use bicraft_env::seams::{self, Draw as Cuts};
use bicraft_vertipaq::CellValue;

use super::super::same_tests::{
    Answer, Data, Draw, EXACT, Few, apart, inject_waiting, query, run, session, shown, steps, var,
    view_as_reader, whole_of_them, wider_of_rows,
};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::super::{TIME_CAP, stop_after};
use super::STOP_AT;
use super::conditions_tests::conditions;
use super::functions_tests::{defined, placed};
use super::joined_tests::together;
use super::loose_tests::LOOSE;
use super::members_tests::members_of_periods;
use super::refused_tests::REFUSED;
use super::standing_tests::{pages, place, ranked};
use super::tests::{EVERY, Family, by_blocks};
use crate::preview::store::{Codes, ColData};

/// Questions of a model.
const PER_MODEL: u64 = 8;
const THREADS: [usize; 4] = [1, 2, 3, 7];

/// An answer in one form: its rows in one order where the question gives none.
fn plainly(a: &Answer, q: &str) -> Result<(String, Vec<String>), String> {
    let v = a.as_ref().map_err(Clone::clone)?;
    let of = &v["results"][0];
    let mut rows: Vec<String> = of["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(ToString::to_string)
        .collect();
    if !q.contains("ORDER BY") {
        rows.sort_unstable();
    }
    Ok((of["columns"].to_string(), rows))
}

/// The answer under the cuts of `cuts` on `threads` threads, of a session made under them.
/// `waiting`: its columns are as an import leaves them, their rows numbered by whoever asks first.
fn answered(d: &Data, q: &str, cuts: &Arc<Cuts>, threads: usize, waiting: bool) -> Answer {
    struct Real;
    impl Drop for Real {
        fn drop(&mut self) {
            bicraft_scan::set_threads(None);
        }
    }
    let _real = Real;
    bicraft_scan::set_threads(Some(threads));
    seams::with(Some(Arc::clone(cuts)), || {
        let mut s = session(d);
        view_as_reader(&mut s, d);
        if waiting {
            inject_waiting(&s, d, &mut Rng(q.len() as u64), 1);
        }
        match var("BICRAFT_FUZZ_ROWS", 0) > 0 {
            true => within_seconds(&mut s, q),
            false => by_blocks(&mut s, q).0,
        }
    })
}

/// The plan's answer, or that ten seconds were not enough: a question of large tables may join each of its cells with every row.
fn within_seconds(s: &mut crate::Session, q: &str) -> Answer {
    let p = serde_json::json!({"query": q, "max_rows": 1_000_000, "timeout_ms": 10_000});
    s.execute("dax.evaluate", &p)
}

/// The cuts that make the answers differ: every other one real, they still do.
pub(super) fn fewest(cuts: &Cuts, differs: impl Fn(&Arc<Cuts>) -> bool) -> Vec<(String, usize)> {
    let mut left = cuts.clone();
    let names: Vec<&str> = seams::met().into_keys().collect();
    let mut size = names.len().div_ceil(2);
    let mut of: BTreeSet<&str> = names.into_iter().collect();
    // (half of them made real at once, then a quarter, down to one)
    while size > 0 {
        for part in of.iter().copied().collect::<Vec<_>>().chunks(size) {
            let mut less = left.clone();
            less.real.extend(part.iter().map(|n| (*n).to_string()));
            let less = Arc::new(less);
            if differs(&less) {
                left = Arc::unwrap_or_clone(less);
                part.iter().for_each(|n| {
                    of.remove(n);
                });
            }
        }
        size = if size == 1 { 0 } else { size.div_ceil(2) };
    }
    let sizes = seams::with(Some(Arc::new(left)), seams::sizes);
    sizes
        .into_iter()
        .filter(|(n, _)| of.contains(n.as_str()))
        .collect()
}

/// The cuts of `seed`, but those that `BICRAFT_FUZZ_REAL` names.
fn drawn(seed: u64) -> Cuts {
    let mut cuts = Cuts::of(seed);
    // (one of two shares every loop, however short, in the least parts: five cuts would have to be so together)
    if seed.is_multiple_of(2) {
        cuts.fixed.insert("scan::PARALLEL_MIN_ROWS".into(), 2);
        cuts.fixed.insert("scan::ROWS_PER_THREAD".into(), 1);
        cuts.fixed.insert("scan::MORSEL".into(), 2_048);
        for own in ["scan::SINK_BUDGET", "scan::SINK_BYTES_PER_ROW"] {
            cuts.real.insert(own.into());
        }
    }
    // (and one of three cuts the joins down to a row alone, which few sizes do beside the others)
    if seed.is_multiple_of(3) {
        cuts.fixed
            .insert("batch::run::MOST_AT_ONCE".into(), 1 + (seed / 3 % 40) as usize);
    }
    let real = std::env::var("BICRAFT_FUZZ_REAL").unwrap_or_default();
    cuts.real.extend(real.split(',').map(ToString::to_string));
    cuts
}

/// How many rows the sales have: the edges of the small cuts, and a few models longer than a block of the store.
fn rows(r: &mut Rng) -> u64 {
    match r.below(12) {
        0 => r.below(2),
        1 => *r.pick(&[2_047, 2_048, 2_049, 4_097]),
        2..=3 => 2_050 + r.below(5_000),
        _ => {
            (*r.pick(&[2u64, 8, 16, 32, 64, 100, 128, 256]) * (1 + r.below(3)) + r.below(3)).saturating_sub(1)
        }
    }
}

/// `draws` draws of the cuts for each question of `cases`.
fn compared(
    (cases, draws): (u64, u64),
    model: impl Fn(&mut Rng) -> Data,
    draw: impl Fn(&mut Draw, u64) -> String,
) {
    let cases = var("BICRAFT_FUZZ_CASES", cases);
    let start = var("BICRAFT_FUZZ_SEED", 0x0919_0001);
    let most = var("BICRAFT_FUZZ_FAILURES", 3) as usize;
    let mut whole = Cuts::whole();
    whole.fixed.insert("scan::wide::BITS".into(), 128);
    let whole = Arc::new(whole);
    let mut wrong: Vec<String> = Vec::new();
    let mut asked = 0usize;
    let large = var("BICRAFT_FUZZ_ROWS", 0) > 0;
    let first = var("BICRAFT_FUZZ_MODEL", 0);
    'models: for m in first..first.saturating_add(cases.div_ceil(PER_MODEL)) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let d = model(&mut r);
        let rows = d.sales();
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let q = draw(&mut r, m * PER_MODEL + i);
            let plain = answered(&d, &q, &whole, 1, false);
            let want = plainly(&plain, &q);
            for k in 0..draws {
                let mut cuts = drawn(seed.wrapping_mul(31).wrapping_add(i * 7 + k));
                let mut threads = THREADS[((m + i + k) % 4) as usize];
                if large {
                    // (tables that cross the program's own sizes: these, on several threads and the widest vectors)
                    (cuts, threads) = (Cuts::whole(), THREADS[1 + ((m + i + k) % 3) as usize]);
                }
                let cuts = Arc::new(cuts);
                let waiting = k % 2 == 1;
                let got = answered(&d, &q, &cuts, threads, waiting);
                let over = |a: &Answer| matches!(a, Err(e) if e.contains(OVER));
                if large && (over(&plain) || over(&got)) {
                    continue;
                }
                asked += 1;
                if plainly(&got, &q) == want {
                    continue;
                }
                let of = fewest(&cuts, |c| {
                    plainly(&answered(&d, &q, c, threads, waiting), &q) != want
                });
                let (a, b) = apart(&plain, &got, EXACT);
                wrong.push(format!(
                    "seed {seed} query {i}, {rows} rows, {threads} threads, waiting {waiting}, cuts {of:?}\n  {q}\n  plain {a}\n  got   {b}"
                ));
                println!("{}", wrong.last().unwrap());
                if wrong.len() >= most {
                    break 'models;
                }
            }
        }
    }
    println!("{asked} answers under drawn cuts");
    if var("BICRAFT_FUZZ_SHOWN", 0) == 1 {
        let met = seams::met();
        for (name, real, tests) in seams::known() {
            let (all, other) = met.get(name).copied().unwrap_or_default();
            println!("cut {name} {real} {tests} {all} {other}");
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
}

/// A model whose rows are at the edges of the cuts.
fn at_the_edges(r: &mut Rng) -> Data {
    let rows = match var("BICRAFT_FUZZ_ROWS", 0) {
        0 => rows(r),
        n => n + r.below(3),
    };
    wider_of_rows(r, rows)
}

/// The families that are drawn where their own comparisons are.
pub(super) const OTHERS: &[Family] = &[
    ("place", place),
    ("pages", pages),
    ("ranked", ranked),
    ("members of periods", members_of_periods),
    ("conditions", conditions),
    ("placed", placed),
    ("defined", defined),
    ("together", together),
];

/// Every family of questions of the plan's comparisons.
#[test]
fn the_plan_answers_the_same_wherever_its_loops_are_cut() {
    let all: Vec<&Family> = [EVERY, OTHERS, LOOSE, REFUSED].into_iter().flatten().collect();
    compared((240, 2), at_the_edges, |r, i| all[i as usize % all.len()].1(r));
}

/// Values under relationships turned on, off or both ways, by a measure or on the spot, in cells and rows whose filters are rows
/// of tables: what each part of a frame has to keep when a join is cut (G1082).
fn turned(r: &mut Draw) -> String {
    let base = [
        "[Units]",
        "[Lines]",
        "SUM(Sales[Qty])",
        "COUNTROWS(Sales)",
        "COUNTROWS(VALUES(Cal[Year]))",
    ];
    let way = [
        "USERELATIONSHIP(Sales[Ship], Cal[Date])",
        "CROSSFILTER(Sales[Date], Cal[Date], NONE)",
        "CROSSFILTER(Sales[Prod], Prod[Id], NONE)",
        "CROSSFILTER(Sales[Prod], Prod[Id], BOTH)",
        "CROSSFILTER(Info[Id], Prod[Id], NONE)",
    ];
    let mut x = match r.chance(30) {
        true => "[Shipped]".to_string(),
        false => format!("CALCULATE({}, {})", r.pick::<&str>(&base), r.pick::<&str>(&way)),
    };
    if r.chance(35) {
        let more = [
            "ALL(Prod)",
            "ALL(Cal)",
            "Sales[Paid]",
            "Info",
            "FILTER(Sales, Sales[Qty] > 1)",
            "VALUES(Cal[Year])",
            "CROSSFILTER(Sales[Date], Cal[Date], NONE)",
            "Calc[Name] = \"To date\"",
        ];
        x = format!("CALCULATE({x}, {})", r.pick::<&str>(&more));
    }
    let rows = r.pick::<&str>(&[
        "Sales",
        "FILTER(Sales, Sales[Qty] > 0)",
        "FILTER(Sales, Sales[Paid])",
        "ADDCOLUMNS(FILTER(Sales, Sales[Qty] > 0), \"x\", RELATED(Prod[Price]))",
    ]);
    let by = r.pick::<&str>(&[
        "Sales[Paid]",
        "Cal[Year], Sales[Paid]",
        "Prod[Name], Sales[Tag]",
        "ROLLUP(Cal[Year], Sales[Paid])",
        "Cal[Month]",
    ]);
    match r.below(6) {
        0..=2 => format!("EVALUATE SUMMARIZE({rows}, {by}, \"v\", {x}, \"w\", [Units])"),
        3 => format!(
            "EVALUATE ADDCOLUMNS(VALUES(Prod[Name]), \"v\", SUMX(SUMMARIZE(Sales, Cal[Year], Sales[Paid]), {x}))"
        ),
        4 => format!(
            "EVALUATE SUMMARIZECOLUMNS(Cal[Year], Prod[Cat], \"v\", CALCULATE({x}, FILTER(Sales, Sales[Qty] > 0)))"
        ),
        _ => format!("EVALUATE ADDCOLUMNS(VALUES(Cal[Month]), \"v\", SUMX(TOPN(3, Sales, Sales[Qty]), {x}))"),
    }
}

/// A part of the rows, and a row alone, answer under the relationships, the roles and the calculation items of the whole.
#[test]
fn a_relationship_turned_on_is_kept_wherever_a_join_is_cut() {
    for model in [at_the_edges as fn(&mut Rng) -> Data, whole_of_them] {
        compared((160, 3), model, |r, _| turned(r));
    }
}

/// The families of one of those comparisons, over its own models (`BICRAFT_FUZZ_CUTS`).
pub(super) fn the_same_under_cuts(model: fn(&mut Rng) -> Data, families: &[Family], draws: u64) {
    compared((240, draws), model, |r, i| {
        families[i as usize % families.len()].1(r)
    });
}

/// The questions of every other comparison.
#[test]
fn any_question_is_answered_the_same_wherever_the_loops_are_cut() {
    compared((240, 2), at_the_edges, |r, _| query(r).text());
}

/// The questions `asked` of `d` saved as a file and opened, whole or by ranges, `draws` draws of the cuts for it: what differs from the
/// plainest way is added to `wrong`.
fn opened_compared(d: &Data, asked: &[String], (seed, draws): (u64, u64), wrong: &mut Vec<String>) {
    let dir = crate::tempdir::TempDir::new("seams-opened");
    let path = dir.join("asked.pbix");
    let mut whole = Cuts::whole();
    whole.fixed.insert("scan::wide::BITS".into(), 128);
    let whole = Arc::new(whole);
    let mut written = crate::Session::new();
    for (id, p) in steps(d, true) {
        run(&mut written, id, p);
    }
    run(&mut written, "file.save_as", serde_json::json!({"path": path}));
    drop(written);
    // (`first`: the question that finds no column read)
    let answers = |cuts: &Arc<Cuts>, threads: usize, by_ranges: bool, first: usize| -> Vec<Answer> {
        bicraft_scan::set_threads(Some(threads));
        let all = seams::with(Some(Arc::clone(cuts)), || {
            if by_ranges {
                crate::preview::set_ranged_min(0);
            }
            let mut s = crate::Session::new();
            run(&mut s, "file.open", serde_json::json!({"path": path}));
            crate::preview::set_ranged_min(crate::preview::RANGED_FROM);
            view_as_reader(&mut s, d);
            let order = (0..asked.len()).map(|i| (first + i) % asked.len());
            let mut all: Vec<Answer> = order.map(|i| by_blocks(&mut s, &asked[i]).0).collect();
            all.rotate_right(first);
            all
        });
        bicraft_scan::set_threads(None);
        all
    };
    let plain = answers(&whole, 1, false, 0);
    for k in 0..draws {
        let cuts = Arc::new(drawn(seed.wrapping_mul(31).wrapping_add(k)));
        let threads = THREADS[1 + ((seed + k) % 3) as usize];
        let got = answers(&cuts, threads, k % 2 == 1, (k * 3) as usize % asked.len());
        for ((q, want), got) in asked.iter().zip(&plain).zip(&got) {
            if plainly(want, q) != plainly(got, q) {
                let (a, b) = apart(want, got, EXACT);
                wrong.push(format!(
                    "seed {seed} draw {k}, {threads} threads: {q}\n  plain {a}\n  got   {b}"
                ));
            }
        }
    }
}

/// A file just opened, whole or by ranges: its columns are read from it, several at once, by threads that have the sizes drawn for the
/// question, and the answers are those of the plainest way.
#[test]
fn a_file_just_opened_answers_the_same_wherever_its_loops_are_cut() {
    use crate::preview::general::readied::READ_DRAWN;
    use std::sync::atomic::Ordering;
    let cases = var("BICRAFT_FUZZ_CASES", 96);
    let start = var("BICRAFT_FUZZ_SEED", 0x0919_3001);
    let read = READ_DRAWN.load(Ordering::Relaxed);
    let mut wrong: Vec<String> = Vec::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let d = at_the_edges(&mut r);
        let mut r = Draw::of(r, &d);
        let asked: Vec<String> = (0..PER_MODEL)
            .map(|i| match i % 2 {
                0 => EVERY[r.below(EVERY.len() as u64) as usize].1(&mut r),
                _ => query(&mut r).text(),
            })
            .collect();
        opened_compared(&d, &asked, (seed, 4), &mut wrong);
        if wrong.len() > 4 {
            break;
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    let read = READ_DRAWN.load(Ordering::Relaxed) - read;
    assert!(
        read as u64 > cases / 8,
        "{read} threads read columns under the sizes drawn"
    );
}

/// Cuts of ways that only columns of thousands of values take: questions written for them, which drawn ones do not meet.
#[test]
fn the_cuts_of_columns_of_many_values_change_no_answer() {
    const ASKED: &[&str] = &[
        "ROW(\"m\", MEDIANX(Sales, Sales[Weight]), \"p\", PERCENTILEX.INC(Sales, Sales[Weight], 0.9))",
        "ADDCOLUMNS(VALUES(Sales[Prod]), \"m\", CALCULATE(MEDIAN(Sales[Weight])), \"p\", CALCULATE(PERCENTILE.EXC(Sales[Weight], 0.3)))",
        "ROW(\"n\", COUNTROWS(FILTER(Sales, LEFT(Sales[Tag], 9) = \"article 1\")), \"s\", SUMX(Sales, LEN(MID(Sales[Tag], 9, 2)) + VALUE(RIGHT(Sales[Tag], 1))))",
        "ROW(\"n\", COUNTROWS(FILTER(Sales, LEFT(Sales[Tag], 9) = \"article 1\" && RIGHT(Sales[Tag], 1) > \"4\")), \"o\", CALCULATE([Lines], LEFT(Sales[Tag], 9) = \"article 2\" || RIGHT(Sales[Tag], 2) = \"07\"))",
        "ROW(\"n\", CALCULATE([Lines], CONTAINSSTRING(Sales[Tag], \"cle 12\")), \"s\", CALCULATE([Lines], SEARCH(\"99\", Sales[Tag], 1, 0) > 0))",
        "GROUPBY(Sales, Sales[Tag], \"s\", SUMX(CURRENTGROUP(), Sales[Weight]))",
        "SUMMARIZECOLUMNS(Sales[Tag], \"s\", SUM(Sales[Weight]), \"n\", DISTINCTCOUNT(Sales[Weight]))",
        "SUMMARIZECOLUMNS(Sales[Tag], Sales[Prod], \"s\", SUM(Sales[Weight]), \"n\", [Lines])",
        "SUMMARIZECOLUMNS(Sales[Prod], \"n\", COUNTROWS(SUMMARIZE(Sales, Sales[Tag], Sales[Weight])), \"t\", DISTINCTCOUNT(Sales[Tag]))",
        "SUMMARIZECOLUMNS(Prod[Cat], \"n\", COUNTROWS(FILTER(VALUES(Sales[Tag]), [Units] > 60)), \"v\", AVERAGEX(VALUES(Sales[Tag]), [Units]))",
        "SUMMARIZECOLUMNS(Prod[Cat], \"n\", SUMX(VALUES(Sales[Prod]), VAR w = CALCULATE(AVERAGE(Sales[Weight])) RETURN CALCULATE(SUM(Sales[Weight]), KEEPFILTERS(Sales[Weight] > w))))",
        "SUMMARIZECOLUMNS(Prod[Cat], TREATAS({\"article 1207\", \"article 0033\"}, Sales[Tag]), \"n\", [Lines], \"d\", DISTINCTCOUNT(Sales[Weight]), \"m\", MAX(Sales[Tag]))",
        "TOPN(7, SUMMARIZECOLUMNS(Sales[Tag], \"n\", [Units]), [n], DESC, Sales[Tag], ASC)",
        "TOPN(9, VALUES(Sales[Tag]), Sales[Tag], DESC)",
        "SUMMARIZECOLUMNS(Cal[Year], \"new\", COUNTROWS(EXCEPT(VALUES(Sales[Tag]), CALCULATETABLE(VALUES(Sales[Tag]), FILTER(ALL(Cal), Cal[Date] < MIN(Cal[Date]))))))",
        "SUMMARIZECOLUMNS(Cal[Date], \"y\", CALCULATE(DISTINCTCOUNT(Sales[Tag]), DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -5, DAY)))",
        "ADDCOLUMNS(VALUES(Sales[Prod]), \"r\", RANKX(ALL(Sales[Prod]), [Units]), \"q\", CALCULATE(DISTINCTCOUNT(Sales[Tag]), Sales[Qty] > 30))",
        "ROW(\"m\", MEDIANX(Sales, Sales[Weight] * 2 + Sales[Qty]), \"p\", PERCENTILEX.INC(Sales, Sales[Weight] * Sales[Qty], 0.3))",
        "TOPNSKIP(5, 1100, Sales, Sales[Weight] * 2, ASC)",
        "GROUPBY(ADDCOLUMNS(Sales, \"g\", LEFT(Sales[Tag], 9)), [g], \"n\", COUNTX(CURRENTGROUP(), 1), \"s\", SUMX(CURRENTGROUP(), Sales[Weight]))",
        "SUMMARIZECOLUMNS(Sales[Prod], \"n\", COUNTROWS(SUMMARIZE(Sales, Sales[Date], Sales[Qty])), \"t\", COUNTROWS(SUMMARIZE(Sales, Sales[Tag], Sales[Qty])))",
        "SUMMARIZECOLUMNS(Sales[Prod], \"v\", VAR w = CALCULATE(AVERAGE(Sales[Weight])) RETURN CALCULATE(SUM(Sales[Weight]), KEEPFILTERS(Sales[Weight] > w)))",
        "ROW(\"n\", COUNTROWS(FILTER(Sales, CALCULATE([Units], ALLEXCEPT(Sales, Sales[Prod])) > 2500)), \"t\", COUNTROWS(FILTER(Sales, CALCULATE([Units], ALLEXCEPT(Sales, Sales[Tag], Sales[Prod])) > 30)))",
        "SUMMARIZECOLUMNS(Cal[Date], \"new\", COUNTROWS(FILTER(VALUES(Sales[Tag]), CALCULATE(MIN(Sales[Date]), ALL(Cal)) >= MIN(Cal[Date]))))",
        "TOPN(7, SUMMARIZECOLUMNS(Sales[Tag], Prod[Cat], \"n\", [Units], \"w\", SUM(Sales[Weight])), Sales[Tag], ASC, Prod[Cat], ASC)",
        "TOPN(30, SUMMARIZECOLUMNS(Sales[Tag], \"n\", [Units]), Sales[Tag], ASC)",
    ];
    let model = |r: &mut Rng| {
        let mut d = Few::new();
        let rows = 2_500 + r.below(1_500);
        for k in 0..40i64 {
            let cells = [
                ("Id", CellValue::Int(k)),
                ("Cat", CellValue::Text(format!("K{}", k % 3))),
            ];
            d.row("Prod", &cells);
        }
        let day = |k: u64| CellValue::DateTime(44_500.0 + k as f64);
        for k in 0..60 {
            d.row(
                "Cal",
                &[("Date", day(k)), ("Year", CellValue::Int(2021 + k as i64 / 40))],
            );
        }
        for k in 0..rows {
            let cells = [
                (
                    "Tag",
                    CellValue::Text(format!("article {:04}", r.below(rows / 2))),
                ),
                ("Weight", CellValue::Real(r.below(1 << 30) as f64 / 7.0)),
                ("Prod", CellValue::Int(r.below(40) as i64)),
                ("Qty", CellValue::Int(r.below(70) as i64)),
                ("Date", day(k * 60 / rows)),
            ];
            d.row("Sales", &cells);
        }
        d.0
    };
    let asked: Vec<String> = ASKED.iter().map(|q| format!("EVALUATE {q}")).collect();
    let mut wrong = Vec::new();
    opened_compared(
        &model(&mut Rng(0x0919_4001)),
        &asked,
        (0x0919_4001, 6),
        &mut wrong,
    );
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    compared((ASKED.len() as u64 * 2, 3), model, |_, i| {
        format!("EVALUATE {}", ASKED[i as usize % ASKED.len()])
    });
}

/// The limits past which the plan refuses a question, each made small: a question gives the answer it has without, or the words of
/// that limit, never another answer nor another error; nothing stays held, and the same session answers it once the limit is as it was.
#[test]
fn a_question_past_a_limit_says_which_and_gives_no_other_answer() {
    const LIMITS: [(&str, &[usize], &str); 3] = [
        (
            "batch::run::MAX_PAIRS",
            &[1, 2, 5, 12, 40, 150, 600],
            "rows made by the query itself",
        ),
        (
            "batch::plan::MOST_READ",
            &[1, 2, 5, 12, 40, 150, 600],
            "an expression too long with the measures it reads",
        ),
        // (few measures are referred to rather than written out)
        (
            "batch::refer::REFERRED",
            &[0, 1, 2],
            "measures under too many calculation items",
        ),
    ];
    let cases = var("BICRAFT_FUZZ_CASES", 160);
    let start = var("BICRAFT_FUZZ_SEED", 0x0919_4001);
    let (mut refused, mut right) = ([0usize; 3], 0usize);
    let mut wrong: Vec<String> = Vec::new();
    'models: for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        // (a measure is referred to where items of calculation groups read it)
        let d = match m % 2 {
            0 => at_the_edges(&mut r),
            _ => whole_of_them(&mut r),
        };
        let mut s = session(&d);
        let held = pool();
        s.preview.lock().memory.pool = Some(held);
        view_as_reader(&mut s, &d);
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let q = match i % 2 {
                0 => EVERY[r.below(EVERY.len() as u64) as usize].1(&mut r),
                _ => query(&mut r).text(),
            };
            let mut ask = |cuts: Cuts| {
                s.execute("dax.clear_cache", &serde_json::json!({})).unwrap();
                seams::with(Some(Arc::new(cuts)), || by_blocks(&mut s, &q).0)
            };
            let whole = ask(Cuts::whole());
            let want = plainly(&whole, &q);
            for (kind, (name, sizes, words)) in LIMITS.into_iter().enumerate() {
                let size = *r.pick(sizes);
                let mut cuts = Cuts::whole();
                cuts.fixed.insert(name.into(), size);
                let got = ask(cuts);
                if got.as_ref().is_err_and(|e| e.contains(words)) {
                    refused[kind] += 1;
                } else if plainly(&got, &q) == want {
                    right += 1;
                } else {
                    let (a, b) = apart(&whole, &got, EXACT);
                    wrong.push(format!(
                        "seed {seed} query {i}, {name} = {size}: {q}\n  without {a}\n  under   {b}"
                    ));
                }
                let left = held.stats().class(bicraft_mem::Class::Query);
                if left > 0 {
                    wrong.push(format!("seed {seed} query {i}, {name}: {left} bytes held\n  {q}"));
                }
            }
            let again = ask(Cuts::whole());
            if plainly(&again, &q) != want {
                wrong.push(format!(
                    "seed {seed} query {i}: another answer after the limits\n  {q}"
                ));
            }
            if wrong.len() > 4 {
                break 'models;
            }
        }
    }
    println!("refused {refused:?}, {right} right");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(
        refused.iter().all(|n| *n > 3) && right > 50,
        "{refused:?}, {right}"
    );
}

/// The smallest questions that a cut once answered otherwise: the seed of their model, the cut.
#[test]
fn the_cuts_that_answered_otherwise_answer_as_the_general_evaluator() {
    // (the error of a column is that of its table, whether or not a row reads it)
    let columns = [
        ("VALUE(Sales[Tag])", "IFERROR([g], -1)"),
        ("VALUE(Sales[Tag])", "IF(ISERROR([g]), 1, 2)"),
        ("VALUE(Sales[Tag])", "IF(Sales[Tag] = \"zzz\", [g], 1)"),
        ("VALUE(Sales[Tag])", "COALESCE(LEN(Sales[Tag]), [g])"),
        ("VALUE(Sales[Tag])", "IF(Sales[Tag] = \"zzz\" && [g] > 1, 1, 2)"),
        ("LEN(Sales[Tag])", "IF(Sales[Tag] = \"zzz\", [g], 1)"),
    ];
    let read = columns.map(|(made, read)| {
        let q = format!("EVALUATE ROW(\"a\", SUMX(ADDCOLUMNS(Sales, \"g\", {made}), {read}))");
        (502_041, ("batch::onepass::LEAST", 7), q)
    });
    // (a row alone cannot be asked in smaller parts)
    let filter = "ISONORAFTER(Prod[Name], \"strasse\", DESC, Prod[Price], CURRENCY(1.5), ASC)";
    let alone = ["[Units]", "COUNTROWS(VALUES(Sales[Tag]))"].map(|m| {
        let q = format!("EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES(Team[Squad]), \"v\", {m}), {filter})");
        (501_062, ("batch::run::MOST_AT_ONCE", 2), q)
    });
    // (the days that the rows of a group lead to stay a filter where another relationship leads the rows to the days, G1077)
    let shipped = ["COUNTROWS(Sales)", "SUM(Sales[Qty])"].map(|m| {
        let m = format!("CALCULATE({m}, USERELATIONSHIP(Sales[Ship], Cal[Date]))");
        let q = format!("EVALUATE SUMMARIZE(Sales, Cal[Month], Sales[Prod], \"v\", {m})");
        (91_520_249_021, ("batch::run::MOST_AT_ONCE", 7), q)
    });
    // (a row alone keeps the days its rows lead to, under a relationship that a measure turned on: G1082)
    let turned = [
        "SUMMARIZE(FILTER(Sales, Sales[Qty] > 0), Sales[Paid], \"v\", [Shipped])",
        "SUMMARIZE(FILTER(Sales, Sales[Qty] > 0), ROLLUP(Cal[Year], Sales[Paid]), \"v\", [Shipped])",
        "SUMMARIZE(Sales, Prod[Name], Sales[Tag], \"v\", [Shipped])",
    ]
    .map(|t| {
        (
            1_082_002,
            ("batch::run::MOST_AT_ONCE", 2),
            format!("EVALUATE {t}"),
        )
    });
    let mut wrong = Vec::new();
    for (seed, (name, size), q) in read.into_iter().chain(alone).chain(shipped).chain(turned) {
        let mut r = Rng(seed);
        let rows = rows(&mut r);
        let d = wider_of_rows(&mut r, rows);
        let want = evaluate(&mut session(&d), &q, false);
        let got = answered(&d, &q, &Arc::new(Cuts::one(name, size)), 1, false);
        if plainly(&got, &q) != plainly(&want, &q) {
            wrong.push(format!("{q}\n  want {}\n  got  {}", shown(&want), shown(&got)));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
}

/// The words of a question whose time is over.
const OVER: &str = "the query needs more than its budget";

/// What a question is stopped with, and the words it then has.
const STOPS: [(&str, &str); 4] = [
    (TIME_CAP, OVER),
    (crate::CANCELLED, crate::CANCELLED),
    ("", "needs more memory than its cap"),
    // (inside a loop, by what it looks at as it goes: `pool::Stop`)
    ("", OVER),
];

/// A pool of memory of its own, so that what a question leaves in it is seen.
fn pool() -> &'static bicraft_mem::Pool {
    Box::leak(Box::new(bicraft_mem::Pool::new()))
}

/// A question stopped in the middle of whatever way it is on, by its time, by its caller or by the memory it may take: it says so in
/// the words of that stop, holds nothing afterwards, and the session answers it as if it had never been stopped (G879).
#[test]
fn a_question_stopped_anywhere_says_so_and_leaves_nothing_behind() {
    let cases = var("BICRAFT_FUZZ_CASES", 96);
    let start = var("BICRAFT_FUZZ_SEED", 0x0879_0001);
    let mut stopped = [0usize; 4];
    let mut wrong: Vec<String> = Vec::new();
    let drawn_here = (0..cases.div_ceil(PER_MODEL)).map(|m| start.wrapping_mul(1_000).wrapping_add(m));
    // (two where what was refused was missed by an operator, which said so instead: G1369)
    for seed in drawn_here.chain([142_147_585_081, 142_147_585_167]) {
        let mut r = Rng(seed);
        let rows = rows(&mut r);
        let d = wider_of_rows(&mut r, rows);
        let held = pool();
        let threads = THREADS[(seed % 4) as usize];
        bicraft_scan::set_threads(Some(threads));
        let mut r = Draw::of(r, &d);
        seams::with(Some(Arc::new(drawn(seed))), || {
            let mut s = session(&d);
            s.preview.lock().memory.pool = Some(held);
            view_as_reader(&mut s, &d);
            for i in 0..PER_MODEL {
                let q = match i % 2 {
                    0 => EVERY[r.below(EVERY.len() as u64) as usize].1(&mut r),
                    _ => query(&mut r).text(),
                };
                let ask = |s: &mut crate::Session| {
                    s.execute("dax.clear_cache", &serde_json::json!({})).unwrap();
                    by_blocks(s, &q).0
                };
                // how many times it looks at the clock
                stop_after(Some((u64::MAX, "never")));
                let whole = ask(&mut s);
                let looks = u64::MAX - stop_after(None).unwrap_or(u64::MAX);
                let want = plainly(&whole, &q);
                for (kind, (stop, words)) in STOPS.into_iter().enumerate() {
                    let got = if kind < 2 {
                        stop_after(Some((1 + r.below(looks.max(1)), stop)));
                        let got = ask(&mut s);
                        let met = stop_after(None) == Some(0);
                        if !met {
                            continue;
                        }
                        got
                    } else if kind == 3 {
                        STOP_AT.with(|s| s.set(Some(r.below(200))));
                        let got = ask(&mut s);
                        STOP_AT.with(|s| s.set(None));
                        if plainly(&got, &q) == want {
                            continue;
                        }
                        got
                    } else {
                        let cap = |s: &mut crate::Session, n: u64| {
                            s.execute("dax.memory", &serde_json::json!({"query_budget": n}))
                                .unwrap();
                        };
                        cap(&mut s, 1 << (6 + r.below(12)));
                        let got = ask(&mut s);
                        cap(&mut s, 0);
                        if plainly(&got, &q) == want {
                            continue;
                        }
                        got
                    };
                    stopped[kind] += 1;
                    if !got.as_ref().is_err_and(|e| e.contains(words)) {
                        wrong.push(format!(
                            "seed {seed} query {i}, {threads} threads: stopped by {words:?}\n  {q}\n  got {}",
                            shown(&got)
                        ));
                    }
                    let left = held.stats().class(bicraft_mem::Class::Query);
                    if left > 0 {
                        wrong.push(format!(
                            "seed {seed} query {i}: {left} bytes held after {words:?}\n  {q}"
                        ));
                    }
                    let again = by_blocks(&mut s, &q).0;
                    if plainly(&again, &q) != want {
                        let (a, b) = apart(&whole, &again, EXACT);
                        wrong.push(format!(
                            "seed {seed} query {i}: after {words:?}\n  {q}\n  before {a}\n  after  {b}"
                        ));
                    }
                }
            }
        });
        bicraft_scan::set_threads(None);
        if wrong.len() > 4 {
            break;
        }
    }
    println!("stopped by time, by the caller, by memory, in a loop: {stopped:?}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(stopped.iter().all(|n| *n > 5), "{stopped:?}");
}

/// One question of the model of a seed under cuts given by name, for whoever looks for a fault: `BICRAFT_FUZZ_SEED` is the number a
/// failure writes, `BICRAFT_MICRO_QUERY` the questions, one a line, `BICRAFT_MICRO_CUTS` the cuts (`name=size,…`; none: those of the
/// program), `BICRAFT_MICRO_THREADS` the threads, `BICRAFT_MICRO_WAITING=1` columns that wait.
#[test]
#[ignore = "a tool: asks what its variables say"]
fn asked_under_cuts() {
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0));
    let rows = rows(&mut r);
    let d = wider_of_rows(&mut r, rows);
    let mut cuts = Cuts::whole();
    let given = std::env::var("BICRAFT_MICRO_CUTS").unwrap_or_default();
    for (name, size) in given.split(',').filter_map(|c| c.split_once('=')) {
        cuts.fixed
            .insert(name.trim().into(), size.trim().parse().unwrap());
    }
    let (plain, cuts) = (Arc::new(Cuts::whole()), Arc::new(cuts));
    let threads = var("BICRAFT_MICRO_THREADS", 1) as usize;
    let waiting = var("BICRAFT_MICRO_WAITING", 0) == 1;
    for q in std::env::var("BICRAFT_MICRO_QUERY").unwrap_or_default().lines() {
        println!("{rows} rows: {q}");
        println!("  reference {}", shown(&evaluate(&mut session(&d), q, false)));
        println!("  plain  {}", shown(&answered(&d, q, &plain, 1, false)));
        println!("  cut    {}", shown(&answered(&d, q, &cuts, threads, waiting)));
    }
}

/// The questions `BICRAFT_MICRO_QUERY` of the model of `BICRAFT_FUZZ_SEED`, whose sales are said again until there are
/// `BICRAFT_MICRO_ROWS` of them, under the cuts of the program: 16,777,216 rows cross that of a join. `BICRAFT_FUZZ_CAP`: the most
/// bytes a question may hold.
#[test]
#[ignore = "a tool: asks what its variables say"]
fn asked_over_many_rows() {
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 1_082_002));
    let few = rows(&mut r);
    let d = wider_of_rows(&mut r, few);
    let times = (var("BICRAFT_MICRO_ROWS", 40_000_000) as usize).div_ceil(d.sales().max(1));
    let mut s = session(&d);
    let names: Vec<String> = (s.model.as_ref().unwrap().tables.iter())
        .filter(|t| t.name == "Sales")
        .flat_map(|t| t.columns.iter().map(|c| c.name.to_string()))
        .collect();
    let again = |name: String| {
        let few = crate::preview::loaded_column(&s, "sales", &name.to_lowercase())?;
        let once: Vec<u32> = (0..few.codes.len()).filter_map(|i| few.codes.get(i)).collect();
        let mut all = ColData::clone(&few);
        all.codes = Codes::Plain(once.repeat(times));
        Some((name, all))
    };
    let columns: Vec<_> = names.into_iter().filter_map(again).collect();
    crate::preview::inject_table(&s, "Sales", d.sales() * times, columns);
    if let cap @ 1.. = var("BICRAFT_FUZZ_CAP", 0) {
        s.execute("dax.memory", &serde_json::json!({"query_budget": cap}))
            .unwrap();
    }
    let whole = Arc::new(Cuts::whole());
    for q in std::env::var("BICRAFT_MICRO_QUERY").unwrap_or_default().lines() {
        println!("{} rows: {q}", d.sales() * times);
        let asked = std::time::Instant::now();
        let a = seams::with(Some(Arc::clone(&whole)), || evaluate(&mut s, q, true));
        println!("  {:?}: {}", asked.elapsed(), shown(&a));
    }
}

/// The sum of a column of doubles, by month, is that of its rows added here one by one: of a table longer than the program's own
/// sizes, as an import leaves it or with its codes, on one thread and on several (G1363).
#[test]
fn a_sum_of_a_large_table_is_that_of_its_rows() {
    use bicraft_vertipaq::CellValue as Cell;
    let mut r = Rng(152_633_345_009);
    let rows = 140_000 + r.below(3);
    let d = wider_of_rows(&mut r, rows);
    let months: std::collections::HashMap<u64, i64> = (d.values("Cal", "Date").iter())
        .zip(d.values("Cal", "Month"))
        .filter_map(|(day, month)| match (day, month) {
            (Cell::DateTime(day), Cell::Int(month)) => Some((day.to_bits(), *month)),
            _ => None,
        })
        .collect();
    let mut want: std::collections::BTreeMap<i64, (f64, u64)> = Default::default();
    for (day, weight) in d.values("Sales", "Date").iter().zip(d.values("Sales", "Weight")) {
        let Cell::DateTime(day) = day else { continue };
        let Some(month) = months.get(&day.to_bits()) else {
            continue;
        };
        let sum = want.entry(*month).or_default();
        sum.1 += 1;
        if let Cell::Real(x) = weight {
            sum.0 += x;
        }
    }
    assert!(want.len() > 1, "{want:?}");
    let q = "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", SUM(Sales[Weight]), \"n\", COUNTROWS(Sales))";
    let whole = Arc::new(Cuts::whole());
    for (threads, waiting) in THREADS.into_iter().flat_map(|n| [(n, false), (n, true)]) {
        let answer = answered(&d, q, &whole, threads, waiting).unwrap();
        let got = answer["results"][0]["rows"].as_array().unwrap();
        let same = |(month, (sum, rows)): (&i64, &(f64, u64))| {
            got.iter().any(|row| {
                row["Cal[Month]"].as_i64() == Some(*month)
                    && row["[n]"].as_u64() == Some(*rows)
                    && row["[v]"]
                        .as_f64()
                        .is_some_and(|v| (v - sum).abs() <= sum.abs() * 1e-9)
            })
        };
        let told = format!("{threads} threads, waiting {waiting}: {got:?} for {want:?}");
        assert!(got.len() == want.len() && want.iter().all(same), "{told}");
    }
}
