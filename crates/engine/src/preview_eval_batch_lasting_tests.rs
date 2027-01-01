//! What the plan by blocks leaves behind it, question after question (docs/dev/checks.md, "Hostile questions"): the
//! memory and
//! the turns it was lent after each error, no old figure once a model is edited, no lock nor turn kept by a question left.
//!
//! `BICRAFT_HOSTILE_CASES` and `BICRAFT_HOSTILE_SEED` ask more or others.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use bicraft_mem::{Class, Pool};
use serde_json::{Value, json};

use super::super::same_tests::{Answer, Draw, query, run, session, tagged, var, wider_of_rows};
use super::super::storage_fuzz::Rng;
use super::hostile_tests::{Asked, met, spliced, watch};
use super::tests::{EVERY, by_blocks_shared};
use super::{ON, STOP_AT};
use crate::Session;

fn pool(limit: usize) -> &'static Pool {
    let p: &'static Pool = Box::leak(Box::new(Pool::new()));
    p.set_limit(Some(limit));
    p
}

/// Questions of every family, some of their pieces changed.
fn questions(seed: u64, d: &super::super::same_tests::Data, n: usize) -> Vec<String> {
    let mut draw = Draw::of(Rng(seed), d);
    let of = |q: String| match q.starts_with("EVALUATE") || q.starts_with("DEFINE") {
        true => q,
        false => format!("EVALUATE {q}"),
    };
    let drawn: Vec<String> = (0..n)
        .map(|i| match EVERY.get(i % (EVERY.len() + 3)) {
            Some((_, f)) => of(f(&mut draw)),
            None => query(&mut draw).text(),
        })
        .collect();
    let mut r = Rng(seed ^ 0x51DE);
    let some = |(i, q): (usize, &String)| {
        if i % 3 == 0 {
            spliced(&mut r, q, &drawn)
        } else {
            q.clone()
        }
    };
    drawn.iter().enumerate().map(some).collect()
}

/// The same questions asked again and again, answered, refused or stopped, under limits that some do not fit in: nothing
/// stays reserved for a question, and what the session keeps does not grow with them.
#[test]
fn the_last_question_finds_the_memory_of_the_first_ones() {
    let rounds = var("BICRAFT_HOSTILE_CASES", 12) as usize;
    let seed = var("BICRAFT_HOSTILE_SEED", 0x1089_0001);
    let mut unfit = 0;
    for (k, limit) in [256 << 10, 1 << 20, 4 << 20, 64 << 20].into_iter().enumerate() {
        let d = wider_of_rows(&mut Rng(seed + k as u64), 3_000);
        let mut s = session(&d);
        let p = pool(limit);
        s.preview.lock().memory.pool = Some(p);
        let all = questions(seed + k as u64, &d, 26);
        let mut asked = Asked::new();
        let mut kept = Vec::new();
        let mut looks = Rng(seed);
        for round in 0..rounds {
            for (i, q) in all.iter().enumerate() {
                let stop = (round + i) % 4 == 3;
                STOP_AT.with(|a| a.set(stop.then(|| looks.below(300))));
                asked.ask(&mut s, "again", &format!("limit {limit}, round {round}, {i}"), q);
                STOP_AT.with(|a| a.set(None));
                let st = p.stats();
                let left = (st.class(Class::Query), st.active_queries);
                assert_eq!(left, (0, 0), "limit {limit}, round {round}: {q}");
                assert!(st.peak <= limit, "{} past {limit}: {q}", st.peak);
            }
            kept.push(p.stats().used);
        }
        unfit += asked.unfit();
        asked.told();
        println!("limit {limit}: kept {kept:?}");
        assert!(asked.faults.is_empty(), "{}", asked.faults.join("\n"));
        // (what a question adds is kept once, whatever was refused since)
        let third = kept.get(rounds / 3).copied().unwrap_or(0);
        let last = kept.last().copied().unwrap_or(0);
        assert!(last <= third + third / 4 + (64 << 10), "limit {limit}: {kept:?}");
        drop(s);
        assert_eq!(p.stats().used, 0, "limit {limit}: given back with the session");
    }
    assert!(unfit > 0, "some of them do not fit");
}

/// Several people ask one session, some leave at any moment, others edit the model between questions: each answer is that
/// of the model as it was then, and who comes after finds everything free.
#[test]
fn no_old_figure_is_shown_as_new_whoever_leaves_or_edits() {
    watch();
    met();
    let rounds = var("BICRAFT_HOSTILE_CASES", 60) as usize;
    let seed = var("BICRAFT_HOSTILE_SEED", 0x1089_0002);
    // (a table whose rows are written in the model, so that an edit changes the data too)
    let rows = |k: usize| {
        let all: Vec<String> = (0..400)
            .map(|i| format!("{{{}, {}}}", i % 7, i % 11 + k * 1_000))
            .collect();
        format!(
            "#table(type table [G = Int64.Type, X = Int64.Type], {{{}}})",
            all.join(", ")
        )
    };
    // what version `k` answers: data of `k / 2`, a measure of `k`
    let measure = |k: usize| format!("SUM(T[X]) + {k} * COUNTROWS(T)");
    let mut s = Session::new();
    let steps = [
        ("model.new", json!({"name": "Edited", "culture": "en-US"})),
        (
            "table.add",
            json!({"name": "T", "partition": {"source_type": "m", "expression": rows(0)}}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "G", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "X", "data_type": "int64"}),
        ),
        (
            "measure.add",
            json!({"table": "T", "name": "M", "expression": measure(0)}),
        ),
        (
            "measure.add",
            json!({"table": "T", "name": "Over", "expression": "SUMX(VALUES(T[G]), [M] * 2)"}),
        ),
    ];
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    const ASKED: &[&str] = &[
        "EVALUATE SUMMARIZECOLUMNS(T[G], \"m\", [M], \"o\", [Over]) ORDER BY T[G]",
        "EVALUATE ROW(\"m\", [M], \"o\", [Over])",
        "EVALUATE TOPN(3, T, T[X], DESC, T[G], ASC) ORDER BY T[X], T[G]",
        "EVALUATE ADDCOLUMNS(VALUES(T[G]), \"r\", RANKX(ALL(T[G]), [M])) ORDER BY T[G]",
        "EVALUATE ROW(\"d\", DISTINCTCOUNT(T[X]), \"p\", MEDIAN(T[X]))",
        "EVALUATE SUMMARIZECOLUMNS(T[G], \"c\", CALCULATE([M], FILTER(ALL(T[G]), T[G] <= MAX(T[G])))) ORDER BY T[G]",
    ];
    let step = |s: &mut Session, k: usize| {
        if k % 2 == 1 {
            run(s, "measure.set", json!({"name": "M", "expression": measure(k)}));
        } else {
            let of = json!({"table": "T", "expression": rows(k / 2)});
            run(s, "partition.set", of);
            run(s, "measure.set", json!({"name": "M", "expression": measure(k)}));
        }
    };
    let right = |s: &Session, q: &str| by_blocks_shared(s, q).map(|v| v["results"].clone());
    let shared = RwLock::new((s, 0usize));
    let done = AtomicBool::new(false);
    let (asked, left) = (AtomicUsize::new(0), AtomicUsize::new(0));
    // each answer with the version it was given for, checked once all is quiet
    let told: Vec<(usize, usize, Value)> = std::thread::scope(|sc| {
        let hands: Vec<_> = (0..4u64)
            .map(|who| {
                let (shared, done, asked, left) = (&shared, &done, &asked, &left);
                sc.spawn(move || {
                    let mut r = Rng(seed ^ (who << 32));
                    let mut told = Vec::new();
                    while !done.load(Ordering::Relaxed) {
                        let i = r.below(ASKED.len() as u64) as usize;
                        let flag = Arc::new(AtomicBool::new(false));
                        let g = shared.read().unwrap_or_else(PoisonError::into_inner);
                        let answer = std::thread::scope(|leaving| {
                            if r.chance(40) {
                                let (flag, wait) = (Arc::clone(&flag), r.below(4_000));
                                leaving.spawn(move || {
                                    std::thread::sleep(Duration::from_micros(wait));
                                    flag.store(true, Ordering::Relaxed);
                                });
                            }
                            ON.with(|o| o.set(true));
                            let p = json!({"query": ASKED[i], "max_rows": 1_000});
                            let a = g.0.execute_shared("dax.evaluate", &p, Some(flag));
                            ON.with(|o| o.set(false));
                            a
                        });
                        asked.fetch_add(1, Ordering::Relaxed);
                        match answer {
                            Ok(v) => told.push((g.1, i, v["results"].clone())),
                            Err(e) => {
                                assert!(e.contains(crate::CANCELLED), "{e}");
                                left.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        drop(g);
                        std::thread::sleep(Duration::from_micros(r.below(300)));
                    }
                    told
                })
            })
            .collect();
        let mut r = Rng(seed);
        for _ in 0..rounds {
            std::thread::sleep(Duration::from_millis(r.below(12)));
            let mut g = shared.write().unwrap_or_else(PoisonError::into_inner);
            // one time of four the last edit is undone, and done again
            if g.1 > 0 && r.chance(25) {
                run(&mut g.0, "edit.undo", json!({}));
                let _ = right(&g.0, ASKED[0]);
                run(&mut g.0, "edit.redo", json!({}));
            } else {
                g.1 += 1;
                let k = g.1;
                step(&mut g.0, k);
            }
        }
        done.store(true, Ordering::Relaxed);
        hands.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let last = shared.into_inner().unwrap_or_else(PoisonError::into_inner);
    let mut alone = last.0;
    println!(
        "{} asked, {} left, {} answered over {} versions",
        asked.load(Ordering::Relaxed),
        left.load(Ordering::Relaxed),
        told.len(),
        last.1
    );
    let mut wrong = Vec::new();
    let mut by_version: std::collections::BTreeMap<(usize, usize), Vec<Value>> =
        std::collections::BTreeMap::new();
    for (k, i, v) in told {
        by_version.entry((k, i)).or_default().push(v);
    }
    let mut at = usize::MAX;
    for ((k, i), all) in by_version {
        if at != k {
            // (the data of an odd version are those of the one before it)
            run(
                &mut alone,
                "partition.set",
                json!({"table": "T", "expression": rows(k / 2)}),
            );
            run(
                &mut alone,
                "measure.set",
                json!({"name": "M", "expression": measure(k)}),
            );
            run(&mut alone, "dax.clear_cache", json!({}));
            at = k;
        }
        let want = right(&alone, ASKED[i]).unwrap();
        wrong.extend(
            all.iter()
                .filter(|v| **v != want)
                .map(|v| format!("version {k}, {}: {v}\n  not {want}", ASKED[i])),
        );
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(3)].join("\n")
    );
    let faults = met();
    assert!(faults.is_empty(), "{faults:#?}");
}

/// A file whose rows are read when a question needs them is replaced, or cut, by another program while questions run: an answer
/// is that of the file that was opened, or an error in words.
#[test]
fn a_file_replaced_while_questions_run_gives_none_of_its_new_figures() {
    use crate::tempdir::TempDir;
    watch();
    met();
    let dir = TempDir::new("batch-replaced");
    let made = |name: &str, by: i64| {
        let path = dir.join(name);
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        let rows: Vec<String> = (0..3_000)
            .map(|i| format!("P{},{},{}", i % 40, i * by, (i * 7 + by) % 501))
            .collect();
        let csv = format!("Product,Amount,Size\n{}\n", rows.join("\n"));
        run(&mut s, "table.import", json!({"name": "Sales", "csv": csv}));
        run(&mut s, "report.new", json!({}));
        run(&mut s, "file.save_as", json!({"path": path}));
        path
    };
    let (path, other) = (made("shop.pbix", 1), made("other.pbix", 3));
    let (first, second) = (std::fs::read(&path).unwrap(), std::fs::read(&other).unwrap());
    const ASKED: &[&str] = &[
        "EVALUATE ROW(\"n\", SUM(Sales[Amount]))",
        "EVALUATE SUMMARIZECOLUMNS(Sales[Product], \"n\", SUM(Sales[Size])) ORDER BY Sales[Product]",
        "EVALUATE TOPN(5, Sales, Sales[Amount], DESC, Sales[Size], ASC) ORDER BY Sales[Amount]",
        "EVALUATE ROW(\"d\", DISTINCTCOUNT(Sales[Size]), \"m\", MEDIAN(Sales[Amount]))",
    ];
    super::super::super::set_ranged_min(0);
    let open = || {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        s
    };
    let want: Vec<Value> = {
        let s = open();
        ASKED
            .iter()
            .map(|q| by_blocks_shared(&s, q).unwrap()["results"].clone())
            .collect()
    };
    let (mut right, mut told) = (0, 0);
    for round in 0..12u64 {
        std::fs::write(&path, &first).unwrap();
        let s = open();
        let answers: Vec<(usize, Answer)> = std::thread::scope(|sc| {
            let hands: Vec<_> = (0..3)
                .map(|who| {
                    let s = &s;
                    sc.spawn(move || {
                        let of = |i: usize| (i, by_blocks_shared(s, ASKED[i]));
                        (0..ASKED.len())
                            .map(|i| of((i + who) % ASKED.len()))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            std::thread::sleep(Duration::from_micros(round * 150));
            match round % 3 {
                0 => std::fs::write(&path, &second).unwrap(),
                1 => std::fs::write(&path, &first[..first.len() / 3]).unwrap(),
                _ => {
                    let beside = dir.join("beside.pbix");
                    std::fs::write(&beside, &second).unwrap();
                    std::fs::rename(&beside, &path).unwrap();
                }
            }
            hands.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        for (i, a) in answers {
            match a {
                Ok(v) => {
                    assert_eq!(v["results"], want[i], "round {round}: {}", ASKED[i]);
                    right += 1;
                }
                Err(e) => {
                    assert!(!e.contains("internal"), "{e}");
                    told += 1;
                }
            }
        }
    }
    super::super::super::set_ranged_min(super::super::super::RANGED_FROM);
    println!("{right} answers of the file opened, {told} errors");
    assert!(right > 0);
    let faults = met();
    assert!(faults.is_empty(), "{faults:#?}");
}

/// A tool: what the process takes for each question over large tables beside what the question reserved, under a limit and on
/// several threads. `BICRAFT_HOSTILE_ROWS`, `BICRAFT_HOSTILE_LIMIT` (bytes), `BICRAFT_HOSTILE_THREADS`, `BICRAFT_HOSTILE_AT_ONCE`,
/// `BICRAFT_HOSTILE_WATCHED=1`: with the watch a server has on what its process holds.
#[test]
#[ignore = "a tool: measures the whole process, alone (docs/dev/checks.md, Hostile questions)"]
fn what_a_question_takes_is_what_it_reserved() {
    let rows = var("BICRAFT_HOSTILE_ROWS", 400_000);
    let limit = usize::try_from(var("BICRAFT_HOSTILE_LIMIT", 64 << 20)).unwrap();
    let threads = var("BICRAFT_HOSTILE_THREADS", 2) as usize;
    let at_once = var("BICRAFT_HOSTILE_AT_ONCE", 1) as usize;
    let seed = var("BICRAFT_HOSTILE_SEED", 1);
    let cases = var("BICRAFT_HOSTILE_CASES", 60) as usize;
    watch();
    met();
    let mut d = wider_of_rows(&mut Rng(seed), rows);
    if seed.is_multiple_of(2) {
        d = tagged(d, |i| format!("m{i}"));
    }
    let s = session(&d);
    // (what the process holds is watched for the process' own limit alone, as a server's is)
    let p = match var("BICRAFT_HOSTILE_WATCHED", 0) {
        0 => pool(limit),
        _ => {
            bicraft_mem::set_limit(Some(limit));
            bicraft_mem::watch_evaluations();
            bicraft_mem::global()
        }
    };
    s.preview.lock().memory.pool = Some(p);
    let mib = |b: u64| b >> 20;
    let mut worst: Vec<(u64, String)> = Vec::new();
    let (mut answered, mut unfit, mut others, mut slowest) = (0, 0, 0, Duration::ZERO);
    let all = questions(seed, &d, cases);
    for some in all.chunks(at_once) {
        bicraft_mem::give_back();
        let before = bicraft_mem::process_resident_bytes().unwrap_or(0);
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        p.reset_peak();
        let start = std::time::Instant::now();
        let got: Vec<Answer> = std::thread::scope(|sc| {
            let hands: Vec<_> = some
                .iter()
                .map(|q| {
                    let s = &s;
                    sc.spawn(move || {
                        bicraft_scan::set_threads(Some(threads));
                        ON.with(|o| o.set(true));
                        let p = json!({"query": q, "max_rows": 1_000, "timeout_ms": 10_000});
                        let a = s.execute_shared("dax.evaluate", &p, None);
                        ON.with(|o| o.set(false));
                        a
                    })
                })
                .collect();
            hands.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let took = start.elapsed();
        slowest = slowest.max(took);
        let after = bicraft_mem::process_peak_bytes().unwrap_or(0);
        let took_in = after.saturating_sub(before);
        for a in &got {
            match a {
                Ok(_) => answered += 1,
                Err(e) if e.contains("memory") => unfit += 1,
                Err(_) => others += 1,
            }
        }
        let st = p.stats();
        assert_eq!((st.class(Class::Query), st.active_queries), (0, 0));
        let said = st.peak as u64;
        let first: String = some.join(" ||| ").chars().take(600).collect();
        let ends = got.iter().map(|a| {
            a.as_ref()
                .map_or_else(|e| e.chars().take(90).collect(), |_| "answered".to_string())
        });
        let ends: Vec<String> = ends.collect();
        worst.push((
            took_in.saturating_sub(said),
            format!(
                "took {} MiB, said {} MiB, {took:?}, {ends:?}\n    {first}",
                mib(took_in),
                mib(said)
            ),
        ));
    }
    worst.sort_by_key(|w| std::cmp::Reverse(w.0));
    println!(
        "{rows} rows, limit {} MiB, {threads} threads, {at_once} at once: {answered} answered, {unfit} did not fit, {others} other errors, slowest {slowest:?}",
        limit >> 20
    );
    for (_, w) in worst.iter().take(6) {
        println!("  {w}");
    }
    let faults = met();
    assert!(faults.is_empty(), "{faults:#?}");
}
