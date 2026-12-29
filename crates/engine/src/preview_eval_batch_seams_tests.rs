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
//! program's own sizes; no cut is drawn, and a question that takes over ten seconds is left out.

use std::collections::BTreeSet;
use std::sync::Arc;

use bicraft_env::seams::{self, Draw as Cuts};

use super::super::same_tests::{
    Answer, Data, Draw, EXACT, apart, inject_waiting, query, session, shown, var, view_as_reader,
    wider_of_rows,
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

/// Who answers.
#[derive(Debug, Clone, Copy, PartialEq)]
enum By {
    /// The plan by blocks.
    Blocks,
    /// The engine as it is.
    Present,
}

/// The answer under the cuts of `cuts` on `threads` threads, of a session made under them.
/// `waiting`: its columns are as an import leaves them, their rows numbered by whoever asks first.
fn answered(d: &Data, q: &str, by: By, cuts: &Arc<Cuts>, threads: usize, waiting: bool) -> Answer {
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
        match by {
            By::Blocks if var("BICRAFT_FUZZ_ROWS", 0) > 0 => within_seconds(&mut s, q),
            By::Blocks => by_blocks(&mut s, q).0,
            By::Present => evaluate(&mut s, q, true),
        }
    })
}

/// The plan's answer, or that ten seconds were not enough: a question of large tables may join each of its cells with every row.
fn within_seconds(s: &mut crate::Session, q: &str) -> Answer {
    let p = serde_json::json!({"query": q, "max_rows": 1_000_000, "timeout_ms": 10_000});
    super::set_by_blocks(true);
    let a = s.execute("dax.evaluate", &p);
    super::set_by_blocks(false);
    a
}

/// The cuts that make the answers differ: every other one real, they still do.
fn fewest(cuts: &Cuts, differs: impl Fn(&Arc<Cuts>) -> bool) -> Vec<(String, usize)> {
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
    // (one of two shares every loop, however short: three cuts would have to be small together)
    if seed.is_multiple_of(2) {
        cuts.fixed.insert("scan::PARALLEL_MIN_ROWS".into(), 2);
        cuts.fixed.insert("scan::ROWS_PER_THREAD".into(), 1);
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
    by: By,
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
    'models: for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let d = model(&mut r);
        let rows = d.sales();
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let q = draw(&mut r, m * PER_MODEL + i);
            let plain = answered(&d, &q, by, &whole, 1, false);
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
                let got = answered(&d, &q, by, &cuts, threads, waiting);
                let over = |a: &Answer| matches!(a, Err(e) if e.contains(OVER));
                if large && (over(&plain) || over(&got)) {
                    continue;
                }
                asked += 1;
                if plainly(&got, &q) == want {
                    continue;
                }
                let of = fewest(&cuts, |c| {
                    plainly(&answered(&d, &q, by, c, threads, waiting), &q) != want
                });
                let (a, b) = apart(&plain, &got, EXACT);
                wrong.push(format!(
                    "seed {seed} query {i}, {rows} rows, {threads} threads, {by:?}, waiting {waiting}, cuts {of:?}\n  {q}\n  plain {a}\n  got   {b}"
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
    compared(By::Blocks, (240, 2), at_the_edges, |r, i| {
        all[i as usize % all.len()].1(r)
    });
}

/// The families of one of those comparisons, over its own models (`BICRAFT_FUZZ_CUTS`).
pub(super) fn the_same_under_cuts(model: fn(&mut Rng) -> Data, families: &[Family], draws: u64) {
    compared(By::Blocks, (240, draws), model, |r, i| {
        families[i as usize % families.len()].1(r)
    });
}

/// The questions of every other comparison.
#[test]
fn any_question_is_answered_the_same_wherever_the_loops_are_cut() {
    compared(By::Blocks, (240, 2), at_the_edges, |r, _| query(r).text());
}

/// The engine as it is, whose store the plan shares. (It asks a row at a time what no form of its own takes.)
#[test]
fn the_engine_answers_the_same_wherever_its_loops_are_cut() {
    let short = |r: &mut Rng| {
        let rows = rows(r).min(400);
        wider_of_rows(r, rows)
    };
    compared(By::Present, (120, 2), short, |r, _| query(r).text());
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
    let mut wrong = Vec::new();
    for (seed, (name, size), q) in read.into_iter().chain(alone).chain(shipped) {
        let mut r = Rng(seed);
        let rows = rows(&mut r);
        let d = wider_of_rows(&mut r, rows);
        let want = evaluate(&mut session(&d), &q, false);
        let got = answered(&d, &q, By::Blocks, &Arc::new(Cuts::one(name, size)), 1, false);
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
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let rows = rows(&mut r);
        let d = wider_of_rows(&mut r, rows);
        let held = pool();
        let threads = THREADS[(m % 4) as usize];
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
        for by in [By::Blocks, By::Present] {
            println!(
                "  {by:?}, plain  {}",
                shown(&answered(&d, q, by, &plain, 1, false))
            );
            println!(
                "  {by:?}, cut    {}",
                shown(&answered(&d, q, by, &cuts, threads, waiting))
            );
        }
    }
}
