//! Questions stopped at any moment of the plan by blocks (`docs/dev/batch-evaluation.md`, "Memory, cancellation, roles, caches"):
//! what a stopped one leaves to the session changes no later answer.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use bicraft_vertipaq::CellValue;

use super::super::same_tests::{Draw, Few, query, session, var, wider, wider_of_rows};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::seams_tests::OTHERS;
use super::tests::{EVERY, Family, by_blocks, lists, members, pieces, ranks, within_the_plan};
use super::{STOP_AT, STOP_ON};
use crate::Session;

/// The words of a question whose time is over.
const STOPPED: &str = "the query needs more than its budget";

#[test]
fn a_question_stopped_anywhere_changes_no_later_answer() {
    const DRAWN: &[Family] = &[
        ("pieces", pieces),
        ("ranks", ranks),
        ("members", members),
        ("lists", lists),
    ];
    let (mut stopped, mut ended) = (0, 0);
    for seed in 0..6 {
        let d = wider(&mut Rng(9_610_000 + seed));
        let mut r = Draw::of(Rng(9_620_000 + seed), &d);
        let (mut s, mut alone) = (session(&d), session(&d));
        for i in 0..24usize {
            let (_, draw) = DRAWN[i % DRAWN.len()];
            let q = draw(&mut r);
            let (right, _) = by_blocks(&mut alone, &q);
            // (the first looks are where the columns are read, the later ones where what others wait for is made)
            for at in [0, 1 + r.below(4), 5 + r.below(40), 50 + r.below(400)] {
                STOP_AT.with(|s| s.set(Some(at)));
                let (got, _) = by_blocks(&mut s, &q);
                STOP_AT.with(|s| s.set(None));
                match got {
                    Err(e) if e.contains(STOPPED) => stopped += 1,
                    got => {
                        ended += 1;
                        assert_eq!(got, right, "not stopped after {at} looks: {q}");
                    }
                }
            }
            assert_eq!(by_blocks(&mut s, &q).0, right, "asked again: {q}");
        }
    }
    assert!(stopped > 100 && ended > 20, "{stopped} stopped, {ended} not");
}

/// A question whose time runs out says in which of the measures it asks for, not in one that this one reads.
#[test]
fn a_question_stopped_in_a_measure_names_it() {
    let mut s = session(&wider(&mut Rng(9_630_000)));
    let q =
        "DEFINE MEASURE Sales[Outer] = SUMX(VALUES(Sales[Tag]), [Units] * 2) EVALUATE ROW(\"a\", [Outer])";
    let told: Vec<String> = (0..60)
        .filter_map(|at| {
            STOP_AT.with(|s| s.set(Some(at)));
            let (got, _) = by_blocks(&mut s, q);
            STOP_AT.with(|s| s.set(None));
            got.err()
        })
        .collect();
    assert!(
        told.iter().any(|e| e.ends_with("it ran out in measure [Outer]")),
        "{told:?}"
    );
    assert!(told.iter().all(|e| !e.contains("[Units]")), "{told:?}");
}

/// The least number of looks after which `q` is not stopped.
fn looks_of(s: &mut Session, q: &str) -> u64 {
    let (mut stopped, mut ended) = (0u64, 1u64 << 20);
    while ended - stopped > 1 {
        let at = stopped.midpoint(ended);
        STOP_AT.with(|s| s.set(Some(at)));
        let (got, _) = by_blocks(s, q);
        STOP_AT.with(|s| s.set(None));
        match got {
            Err(e) if e.contains(STOPPED) => stopped = at,
            got => {
                assert!(got.is_ok(), "{got:?}");
                ended = at;
            }
        }
    }
    ended
}

/// G1011: numbering the different values of tens of millions of rows that a query makes went on to its end, whatever the time. What is
/// between two looks is counted, not timed: one at the least for each few rows of the small tasks of the tests.
#[test]
fn values_made_by_the_query_are_numbered_with_looks_between() {
    let mut s = session(&wider(&mut Rng(9_640_000)));
    // (SIN is asked once for each different product, which are numbered first; the same sum without it numbers nothing)
    let mut looks = |side: u32, x: &str| {
        let q = format!(
            "EVALUATE ROW(\"x\", SUMX(CROSSJOIN(SELECTCOLUMNS(GENERATESERIES(1, {side}), \"a\", [Value]), \
             GENERATESERIES(1, {side})), {x}))"
        );
        looks_of(&mut s, &q)
    };
    let rows = 300u64 * 300;
    let more = looks(300, "SIN([a] * [Value])").saturating_sub(looks(300, "[a] * [Value]"));
    assert!(
        more > rows / 64,
        "{more} looks while the values of {rows} rows are numbered"
    );
}

/// What each of many members reads of those before it went on for seconds past its time over millions of them (G1094): the lists of
/// values of the cells were put in order and added up without a look.
#[test]
fn lists_of_many_cells_are_read_with_looks_between() {
    let of = |rows: i64| {
        let mut few = Few::new();
        for k in 0..rows {
            few.row(
                "Sales",
                &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(k % 7))],
            );
        }
        let q = "EVALUATE ROW(\"x\", SUMX(ADDCOLUMNS(VALUES(Sales[Prod]), \"v\", VAR c = Sales[Prod] RETURN \
                 CALCULATE(SUM(Sales[Qty]), FILTER(ALL(Sales[Prod]), Sales[Prod] >= c - 5 && Sales[Prod] < c))), [v]))";
        // (with the sizes of a program, for those of the tests look at each member elsewhere, and on one thread, for each looks)
        let whole = std::sync::Arc::new(bicraft_env::seams::Draw::whole());
        let mut s = session(&few.0);
        bicraft_env::seams::with(Some(whole), || bicraft_scan::pool::alone(|| looks_of(&mut s, q)))
    };
    let rows = 100_000u64;
    let more = of(rows as i64).saturating_sub(of(1_000));
    // (a look for some 8,000 steps of a loop: 35 loops over the members look, 27 where those of the lists do not)
    println!("{more} looks for {rows} members");
    assert!(more * 8_192 > 31 * rows, "{more} looks for {rows} members");
}

/// The look that found a question over: how long after, and where, when that is long.
static FOUND: Mutex<Option<(Duration, String)>> = Mutex::new(None);

/// Whether the question to stop at `at` is over.
pub(super) fn over(at: Instant) -> bool {
    let late = Instant::now().checked_duration_since(at);
    if let Some(late) = late {
        let mut found = FOUND.lock().unwrap();
        if found.is_none() {
            let shown = late > Duration::from_millis(var("BICRAFT_LATE_SHOWN", 60_000));
            let of = |_| std::backtrace::Backtrace::force_capture().to_string();
            *found = Some((late, shown.then_some(()).map(of).unwrap_or_default()));
        }
    }
    late.is_some()
}

/// How long `q` goes on once it is told to stop, told `parts` times at even moments of the time it takes: the longest, and
/// that time.
fn late(s: &mut Session, q: &str, parts: u32) -> (Duration, Duration) {
    within_the_plan(|| {
        // (asked twice: what the session keeps is there for each of the others)
        let _ = evaluate(s, q, true);
        let from = Instant::now();
        let _ = evaluate(s, q, true);
        let whole = from.elapsed();
        let mut most = Duration::ZERO;
        for part in 0..parts {
            *FOUND.lock().unwrap() = None;
            let at = Instant::now() + whole * (2 * part + 1) / (2 * parts);
            STOP_ON.with(|s| s.set(Some(at)));
            let got = evaluate(s, q, true);
            STOP_ON.with(|s| s.set(None));
            let took = at.elapsed();
            if got.is_err_and(|e| e.contains(STOPPED)) {
                most = most.max(took);
                if let Some((found, trace)) = &*FOUND.lock().unwrap()
                    && took > Duration::from_millis(var("BICRAFT_LATE_SHOWN", 60_000))
                {
                    let ours = trace
                        .lines()
                        .filter(|l| l.contains("bicraft") && !l.contains("stopped_tests"));
                    let ours: Vec<&str> = ours.take(14).map(str::trim).collect();
                    println!(
                        "  {took:?}, found after {found:?} in\n    {}",
                        ours.join("\n    ")
                    );
                }
            }
        }
        (most, whole)
    })
}

/// Questions over rows they make, by the million: one for each kind of operator that goes over them.
fn over_made_rows(n: u64) -> Vec<String> {
    let made =
        format!("CROSSJOIN(SELECTCOLUMNS(GENERATESERIES(1, {n}), \"a\", [Value]), GENERATESERIES(1, {n}))");
    let texts = format!("SELECTCOLUMNS({made}, \"k\", [a] * 7919 + [Value], \"t\", \"x\" & [a] * [Value])");
    let two = format!("SELECTCOLUMNS({made}, \"k\", MOD([a] * 7919 + [Value], {n}), \"v\", [a] / [Value])");
    [
        format!("SUMX({made}, SIN([a] * [Value]))"),
        format!("SUMX({made}, IF([a] > [Value], SQRT([a]), LN([Value])))"),
        format!("COUNTROWS(DISTINCT(SELECTCOLUMNS({made}, \"k\", [a] * [Value])))"),
        format!("COUNTROWS(DISTINCT({texts}))"),
        format!("MAXX({texts}, LEN([t]))"),
        format!("MAXX({texts}, [t])"),
        format!("SUMX(TOPN(1000, {two}, [v], DESC, [k], ASC), [v])"),
        format!("SUMX(GROUPBY({two}, [k], \"s\", SUMX(CURRENTGROUP(), [v])), [s])"),
        format!("SUMX(GROUPBY({made}, [a], \"s\", MAXX(CURRENTGROUP(), SIN([Value]))), [s])"),
        format!("COUNTROWS(FILTER({made}, MOD([a] * [Value], 7) = 3))"),
        format!("MEDIANX({made}, SIN([a]) * [Value])"),
        format!("PERCENTILEX.INC({two}, [v], 0.9)"),
        format!("COUNTROWS(EXCEPT({made}, SELECTCOLUMNS({made}, \"a\", [Value], \"b\", [a] + 1)))"),
        format!("COUNTROWS(INTERSECT({made}, SELECTCOLUMNS({made}, \"a\", [Value], \"b\", [a] + 1)))"),
        format!("COUNTROWS(UNION({made}, {made}))"),
        format!("COUNTROWS(NATURALINNERJOIN({two}, SELECTCOLUMNS(GENERATESERIES(1, {n}), \"k\", [Value] + 0)))"),
        format!("COUNTROWS(GENERATE({two}, ROW(\"r\", [k] + 1)))"),
        format!("LEN(CONCATENATEX({two}, [k], \",\"))"),
        format!("SUMX(ADDCOLUMNS({two}, \"o\", RANK(DENSE, {two}, ORDERBY([v]))), [o])"),
        format!("SUMX({two}, RANKX({two}, [v]))"),
        format!("STDEVX.P({two}, [v])"),
        format!("SUMX({two}, VAR x = [k] RETURN IF([v] IN {{1, 2, 3}}, x, ROUND([v], 2)))"),
        format!("SUMX(SUBSTITUTEWITHINDEX({two}, \"i\", SELECTCOLUMNS(GENERATESERIES(1, {n}), \"k\", [Value] + 0), [k], ASC), [i])"),
        format!("SUMX({made}, DIVIDE(DATE(2020, 1, [a]) - DATE(2020, 1, [Value]), 2))"),
    ]
    .iter()
    .map(|e| format!("EVALUATE ROW(\"x\", {e})"))
    .collect()
}

/// How late a question told to stop ends, over drawn questions and over rows made by the million. A figure to read, not a
/// limit: `BICRAFT_FUZZ_ROWS`, `_CASES`, `_SEED`, `BICRAFT_FUZZ_MADE` (rows of each side; 0: none of those).
#[test]
#[ignore = "measures"]
fn how_late_a_question_stops() {
    let seed = var("BICRAFT_FUZZ_SEED", 9_640_000);
    let mut seen: Vec<(Duration, Duration, String)> = Vec::new();
    let n = var("BICRAFT_FUZZ_MADE", 2_000);
    if n > 0 {
        let mut s = session(&wider(&mut Rng(seed)));
        for q in over_made_rows(n) {
            let (late, whole) = late(&mut s, &q, 8);
            println!("{late:?} of {whole:?}: {q}");
            seen.push((late, whole, q));
        }
    }
    let rows = var("BICRAFT_FUZZ_ROWS", 1_000_000);
    // (every family of the comparisons, and the questions of the older ones)
    let families: Vec<&Family> = EVERY.iter().chain(OTHERS).collect();
    for case in 0..var("BICRAFT_FUZZ_CASES", 2) {
        let d = wider_of_rows(&mut Rng(seed + case), rows);
        let mut r = Draw::of(Rng(seed + 1_000 + case), &d);
        let mut s = session(&d);
        for i in 0..40usize {
            let q = match i % 4 {
                3 => query(&mut r).text(),
                _ => families[i % families.len()].1(&mut r),
            };
            let (late, whole) = late(&mut s, &q, 4);
            seen.push((late, whole, q));
        }
    }
    seen.sort_by_key(|x| std::cmp::Reverse(x.0));
    println!("{} questions, the latest:", seen.len());
    for (late, whole, q) in seen.iter().take(25) {
        println!("{late:?} of {whole:?}: {q}");
    }
}
