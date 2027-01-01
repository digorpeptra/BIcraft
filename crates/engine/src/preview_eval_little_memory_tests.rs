//! Questions asked with little memory (G1040): random models under limits of several times what a session holds down to
//! half of it, one, two and four readers at once, give the answers of a session without a limit, in the same order, and
//! never reserve more than the limit (but for what is counted once a question ends, with several readers); a small want
//! lets go of what it takes, not of every result; deep measures cost by their number, not by its square.

use serde_json::{Value, json};

use super::mem::refusing;
use super::same_tests::{Answer, Draw, agree, apart, plain, query, run, size, steps, var};
use super::storage_fuzz::Rng;
use crate::Session;
use crate::tempdir::TempDir;

/// A limit that nothing here meets: 1 TiB, and 1 GiB where a size has 32 bits.
const WIDE: usize = if usize::BITS > 32 {
    1 << (usize::BITS * 5 / 8)
} else {
    1 << 30
};

fn pool(limit: Option<usize>) -> &'static bicraft_mem::Pool {
    let p: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    p.set_limit(limit);
    p
}

fn open_in(path: &std::path::Path, p: &'static bicraft_mem::Pool) -> Session {
    let mut s = Session::new();
    s.preview.lock().memory.pool = Some(p);
    run(&mut s, "file.open", json!({ "path": path }));
    s
}

fn ask(s: &Session, q: &str) -> Answer {
    s.execute_shared("dax.evaluate", &json!({"query": q, "max_rows": 100_000}), None)
}

/// Answers to `queries` by `readers` at once, each from another place on, in the order of the queries.
fn asked(s: &Session, queries: &[String], readers: usize) -> Vec<Vec<Answer>> {
    std::thread::scope(|sc| {
        let one = |k: usize| {
            move || {
                let from = k * queries.len() / readers;
                let mut out: Vec<Answer> = (0..queries.len())
                    .map(|i| ask(s, &queries[(from + i) % queries.len()]))
                    .collect();
                out.rotate_right(from);
                out
            }
        };
        let all: Vec<_> = (0..readers).map(|k| sc.spawn(one(k))).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    })
}

fn of_memory(a: &Answer) -> bool {
    matches!(a, Err(e) if e.contains("memory"))
}

#[test]
fn random_models_answer_alike_at_every_limit() {
    let cases = var("BICRAFT_FUZZ_CASES", 4);
    let start = var("BICRAFT_FUZZ_SEED", 0x4C17_7E00);
    let dir = TempDir::new("little-memory");
    let mut failures: Vec<String> = Vec::new();
    let (mut answered, mut refused) = (0usize, 0usize);
    for seed in (0..cases).map(|m| start.wrapping_add(m)) {
        let mut r = Rng(seed);
        let d = plain(&mut r);
        let path = dir.join(format!("{seed}.pbix"));
        let mut written = Session::new();
        for (id, p) in steps(&d, true) {
            run(&mut written, id, p);
        }
        run(&mut written, "file.save_as", json!({"path": path}));
        drop(written);
        let mut r = Draw::of(r, &d);
        let queries: Vec<String> = (0..24).map(|_| query(&mut r).text()).collect();
        let free = open_in(&path, pool(None));
        let alone = asked(&free, &queries, 1).remove(0);
        // (what it holds at its most, where nothing is refused nor let go of)
        let wide = pool(Some(WIDE));
        asked(&open_in(&path, wide), &queries, 1);
        let holds = wide.stats().peak;
        for (times, readers) in [(8, 1), (4, 1), (2, 1), (1, 1), (4, 2), (4, 4), (1, 2), (1, 4)] {
            // (in halves of what it holds)
            let limit = holds * times / 2;
            let p = pool(Some(limit));
            let s = open_in(&path, p);
            for (k, got) in asked(&s, &queries, readers).into_iter().enumerate() {
                for ((q, want), got) in queries.iter().zip(&alone).zip(&got) {
                    let at = format!("seed {seed}, {times}/2 of {holds} bytes, reader {k} of {readers}");
                    if of_memory(got) && !of_memory(want) {
                        refused += 1;
                        // (one reader is refused nothing by a limit whose half, what a question may take, holds all it takes)
                        if times >= 4 && readers == 1 {
                            failures.push(format!("{at}: {q}\n  {got:?}"));
                        }
                    } else {
                        answered += 1;
                        if !agree(want, got, true, size(&d)) {
                            let (want, got) = apart(want, got, size(&d));
                            failures.push(format!("{at}: {q}\n  {want}\n  {got}"));
                        }
                    }
                }
            }
            let st = p.stats();
            // (what several readers at once made of the columns they share is counted once each has ended: a quarter more, as
            // a server tolerates (G1098))
            let most = if readers == 1 { limit } else { limit + limit / 4 };
            if st.peak > most {
                failures.push(format!("seed {seed}: {} reserved of {limit}", st.peak));
            }
            assert_eq!(st.class(bicraft_mem::Class::Query), 0, "seed {seed}");
            assert_eq!(st.active_queries, 0, "seed {seed}");
        }
    }
    println!("{answered} answered, {refused} refused");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
    );
    assert!(answered > refused * 8, "{answered} answered, {refused} refused");
}

/// Whichever step of a question finds no room for a moment, as beside other readers, a short answer has its rows in one order (found by
/// seed 1276608001 with four readers, whose `Cat[Rank]` came with its blank first).
#[test]
fn a_short_answer_has_one_order_whichever_step_has_no_room() {
    let start = var("BICRAFT_FUZZ_SEED", 1_276_608_001);
    let dir = TempDir::new("one-order");
    let (mut failures, mut refused, mut answered): (Vec<String>, usize, usize) = (Vec::new(), 0, 0);
    for seed in (0..var("BICRAFT_FUZZ_CASES", 2)).map(|m| start.wrapping_add(m)) {
        let mut r = Rng(seed);
        let d = plain(&mut r);
        let path = dir.join(format!("{seed}.pbix"));
        let mut written = Session::new();
        for (id, p) in steps(&d, true) {
            run(&mut written, id, p);
        }
        run(&mut written, "file.save_as", json!({"path": path}));
        let mut r = Draw::of(r, &d);
        let mut queries: Vec<String> = (0..24).map(|_| query(&mut r).text()).collect();
        if seed == 1_276_608_001 {
            queries.push(
                "EVALUATE SUMMARIZECOLUMNS(Cat[Rank], TREATAS({\"Zz\", \"ab\"}, Prod[Name]), \"v0\", [Aims])"
                    .into(),
            );
        }
        let alone = asked(&open_in(&path, pool(None)), &queries, 1).remove(0);
        let mut s = open_in(&path, pool(Some(WIDE)));
        for (q, want) in queries.iter().zip(&alone) {
            for count in [1, 2, 4] {
                let (mut from, mut steps) = (0, 1);
                while from < steps.min(300) {
                    run(&mut s, "dax.clear_cache", json!({}));
                    let (got, all) = refusing((from, count), || ask(&s, q));
                    steps = steps.max(all);
                    if of_memory(&got) {
                        refused += 1;
                    } else {
                        answered += 1;
                        if !agree(want, &got, true, size(&d)) {
                            let (want, got) = apart(want, &got, size(&d));
                            let at = format!("seed {seed}, {count} from step {from} of {steps}");
                            failures.push(format!("{at}: {q}\n  {want}\n  {got}"));
                        }
                    }
                    from += 1;
                }
            }
        }
    }
    println!("{answered} answered, {refused} refused");
    assert!(answered > 0, "{answered} answered, {refused} refused");
    let some = failures.iter().take(6).cloned().collect::<Vec<_>>().join("\n");
    assert!(failures.is_empty(), "{} differ:\n{some}", failures.len());
}

/// `levels` measures that each read the two before it, through variables.
fn chain(levels: usize) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Chain"}));
    let m = "#table(type table [k = Int64.Type], {{1}, {2}, {3}})";
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    let of = |i: usize| match i {
        0 => "SUM(T[k])".to_string(),
        _ => format!(
            "VAR a = [M{}] VAR b = [M{}] RETURN a - b + {i}",
            i - 1,
            i.saturating_sub(2)
        ),
    };
    let steps: Vec<(String, Value)> = (0..=levels)
        .map(|i| {
            (
                "measure.add".into(),
                json!({"table": "T", "name": format!("M{i}"), "expression": of(i)}),
            )
        })
        .collect();
    s.batch_atomic(&steps).unwrap();
    run(&mut s, "dax.memory", json!({"budget": "64M"}));
    s
}

/// Before each expression that may be asked again in parts, what is held is noted: by a moment, not one by one, which took
/// the square of how deep measures are nested.
#[test]
fn deep_measures_under_a_budget_note_what_is_held_in_proportion() {
    let noted = |levels: usize| {
        let mut s = chain(levels);
        let before = super::batch::noted();
        let q = json!({"query": format!("EVALUATE ROW(\"x\", [M{levels}])")});
        run(&mut s, "dax.evaluate", q);
        super::batch::noted() - before
    };
    const LEVELS: usize = 300;
    let (few, many) = (noted(LEVELS), noted(4 * LEVELS));
    assert!(
        many <= few.max(LEVELS) * 6,
        "{few} things noted, then {many} for four times the measures"
    );
}

/// Measures nested so deep that they need more stack than an evaluation starts with take it in smaller parts under a small
/// limit; where even these do not fit they are refused, without asking the levels under each level again.
#[test]
fn deep_measures_take_the_stack_there_is_room_for() {
    // (a level takes half as much where an address has 32 bits)
    const LEVELS: usize = if cfg!(target_pointer_width = "32") {
        4000
    } else {
        2000
    };
    let deep = |budget: &str| {
        let mut s = chain(LEVELS);
        run(&mut s, "dax.memory", json!({"budget": budget}));
        let q = json!({"query": format!("EVALUATE ROW(\"x\", [M{LEVELS}])"), "timeout_ms": 120_000});
        let before = super::batch::read_again();
        let got = s.execute("dax.evaluate", &q).map(|v| v["results"].clone());
        let took = run(&mut s, "dax.memory", json!({}))["query"]["last_peak_bytes"].clone();
        (got, took.as_u64().unwrap(), super::batch::read_again() - before)
    };
    let (whole, took, _) = deep("1G");
    assert!(whole.is_ok() && took >= 16 << 20, "{took} bytes: {whole:?}");
    // under what the whole took: how much stack a level takes depends on the compiler and the system
    let limit = (took >> 20) - 1;
    let (less, took, _) = deep(&format!("{limit}M"));
    assert_eq!(less, whole);
    assert!(took <= limit << 20, "{took} bytes");
    let (none, _, again) = deep("64K");
    let why = none.unwrap_err();
    assert!(why.contains("the stack of measures nested deep"), "{why}");
    assert_eq!(again, 0, "rows read again for the stack");
}

/// Room for little is made by the largest results: the small ones, which answer again without a scan, stay. All go where
/// all is asked for.
#[test]
fn a_small_want_leaves_the_small_results_kept() {
    let mut s = Session::new();
    s.preview.lock().memory.pool = Some(pool(Some(1 << 30)));
    run(&mut s, "model.new", json!({"name": "Kept"}));
    let rows: Vec<String> = (0..4000)
        .map(|i| format!("{{{i}, {}, {}}}", i % 7, i % 300))
        .collect();
    let m = format!(
        "#table(type table [k = Int64.Type, few = Int64.Type, more = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    for by in ["few", "more", "k"] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(T[{by}], \"x\", SUM(T[k]))");
        ask(&s, &q).unwrap();
    }
    let held = |s: &Session| {
        let st = s.preview.lock();
        st.storage.as_ref().map_or(0, |s| s.res.bytes())
    };
    let before = held(&s);
    let freed = s.preview.lock().evict_kept(100);
    let after = held(&s);
    assert!(
        freed >= 100 && after <= before - 100,
        "{freed} freed: {before} bytes, then {after}"
    );
    assert!(after > 0, "every result went, of {before} bytes, for 100");
    s.preview.lock().evict_kept(usize::MAX);
    assert_eq!(held(&s), 0);
}

/// A calculated column or table refused for want of memory is computed once there is some again, with no edit between
/// (G1445).
#[test]
fn what_was_refused_for_want_of_memory_is_computed_when_there_is_some() {
    for (what, question) in [
        (
            (
                "column.add",
                json!({"table": "T", "name": "Calc", "data_type": "string", "expression": "T[K] & \"-\" & T[V] * 3"}),
            ),
            "EVALUATE ROW(\"n\", DISTINCTCOUNT(T[Calc]))",
        ),
        (
            (
                "table.import",
                json!({"name": "Made", "dax": "SELECTCOLUMNS(T, \"Calc\", T[K] & \"-\" & T[V] * 3)"}),
            ),
            "EVALUATE ROW(\"n\", DISTINCTCOUNT(Made[Calc]))",
        ),
    ] {
        let p = pool(None);
        let mut s = Session::new();
        s.preview.lock().memory.pool = Some(p);
        run(&mut s, "model.new", json!({"name": "M"}));
        let rows: String = (0..20_000).map(|i| format!("k{i},{}\n", i % 977)).collect();
        run(
            &mut s,
            "table.import",
            json!({"name": "T", "csv": format!("K,V\n{rows}")}),
        );
        run(&mut s, what.0, what.1);
        // (what the question reads is there: the memory is wanted for what is computed)
        ask(&s, "EVALUATE ROW(\"k\", DISTINCTCOUNT(T[K]), \"v\", SUM(T[V]))").unwrap();
        p.set_limit(Some(p.stats().used + (300 << 10)));
        let refused = ask(&s, question);
        assert!(of_memory(&refused), "{} {refused:?}", what.0);
        p.set_limit(None);
        let got = ask(&s, question).unwrap_or_else(|e| panic!("{}: {e}", what.0));
        assert!(got.to_string().contains("20000"), "{}: {got}", what.0);
    }
}
