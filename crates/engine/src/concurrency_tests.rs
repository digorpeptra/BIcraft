//! Read-only commands on a shared session (`Session::execute_shared`, `shared.rs`) and the
//! preview forks behind concurrent evaluations (`preview_fork.rs`): runs overlap, answers are
//! the answers of serialized runs, merge-backs never bring a stale entry, budgets and cancel
//! flags stay per query.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use bicraft_env::seams::{Draw, with};
use serde_json::{Value, json};

use super::memory_budget_tests::{AMOUNTS, QUERIES, answers, build, memory, run};
use super::test_gate::{Gate, remove};
use crate::Session;
use crate::tempdir::TempDir;

fn open(dir: &TempDir) -> Session {
    let path = dir.join("c.pbix");
    if !path.exists() {
        build(&path);
    }
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

fn shared(s: &Session, q: &str) -> Result<Value, String> {
    s.execute_shared("dax.evaluate", &json!({ "query": q }), None)
        .map(|v| v["results"].clone())
}

#[test]
fn a_session_can_be_shared_between_threads() {
    fn sync_send<T: Sync + Send>() {}
    sync_send::<Session>();
}

/// Two queries stand at one gate at the same time: the second ran on a fork while the first
/// held the main state; both answer what serialized runs answer.
#[test]
fn reads_overlap_and_answer_as_serialized() {
    let dir = TempDir::new("conc-overlap");
    let mut s = open(&dir);
    let reference = answers(&mut s);
    let gate = Gate::new("overlap", 2);
    let (q0, q1) = (QUERIES[1], QUERIES[5]);
    let (a, b) = std::thread::scope(|sc| {
        let a = sc.spawn(|| shared(&s, &format!("{q0} // gate:overlap")));
        let b = sc.spawn(|| shared(&s, &format!("{q1} // gate:overlap")));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert!(!gate.timed_out(), "the two queries did not run at the same time");
    assert_eq!(gate.arrived(), 2);
    remove(&gate);
    assert_eq!(a.unwrap(), reference[1]);
    assert_eq!(b.unwrap(), reference[5]);
    assert!(s.preview.fork_counters().0 >= 1, "one ran on a fork");
    // every query, many at once, many times: the same answers
    for round in 0..3 {
        let got: Vec<Value> = std::thread::scope(|sc| {
            let hs: Vec<_> = QUERIES
                .iter()
                .map(|q| {
                    let s = &s;
                    sc.spawn(move || shared(s, q).unwrap())
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(got, reference, "round {round}");
    }
}

/// Cold: nothing is open in the main state yet; a concurrent query waits for it instead of
/// opening the backup a second time, and the answers are the same.
#[test]
fn cold_parallel_reads_answer_as_serialized() {
    let dir = TempDir::new("conc-cold");
    let mut reference_session = open(&dir);
    let reference = answers(&mut reference_session);
    let s = open(&dir);
    let got: Vec<Value> = std::thread::scope(|sc| {
        let hs: Vec<_> = QUERIES
            .iter()
            .map(|q| {
                let s = &s;
                sc.spawn(move || shared(s, q).unwrap())
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(got, reference);
}

/// A fork's merge-back is applied for its own revision only: one waiting while the session
/// changes is dropped, and the next query answers from the new state.
#[test]
fn a_merge_back_across_a_change_is_dropped() {
    let dir = TempDir::new("conc-stale");
    let mut s = open(&dir);
    // the main state has the store open, not the columns of the query below
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "M", "expression": "SUM(Sales[Qty])"}),
    );
    let hold = Gate::new("hold", usize::MAX);
    let before = std::thread::scope(|sc| {
        // the main state is held by a query standing at the gate
        let holder = sc.spawn(|| shared(&s, &format!("{} // gate:hold", QUERIES[0])));
        while hold.arrived() == 0 {
            std::thread::yield_now();
        }
        // a fork reads Sales[Qty] and Sales[Color]; the main state is busy: its merge-back waits
        let r = shared(
            &s,
            "EVALUATE SUMMARIZECOLUMNS(Sales[Color], \"m\", [M]) ORDER BY Sales[Color]",
        );
        hold.open();
        holder.join().unwrap().unwrap();
        r.unwrap()
    });
    remove(&hold);
    let (forks, merged, stale) = s.preview.fork_counters();
    assert_eq!((forks, merged, stale), (1, 0, 0), "the merge-back waits");
    // the session changes before any evaluation takes the main state
    run(
        &mut s,
        "measure.set",
        json!({"name": "M", "expression": "SUM(Sales[Amount])"}),
    );
    let after = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE SUMMARIZECOLUMNS(Sales[Color], \"m\", [M]) ORDER BY Sales[Color]"}),
    )["results"]
        .clone();
    let (_, merged, stale) = s.preview.fork_counters();
    assert_eq!((merged, stale), (0, 1), "the waiting merge-back was dropped");
    assert_ne!(after, before["results"], "the new measure answers");
    let expected = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE SUMMARIZECOLUMNS(Sales[Color], \"m\", SUM(Sales[Amount])) ORDER BY Sales[Color]"}),
    )["results"]
        .clone();
    assert_eq!(after, expected);
}

/// A merge-back for the same revision is applied: the main state then has the fork's columns.
#[test]
fn a_merge_back_fills_the_main_state() {
    let dir = TempDir::new("conc-merge");
    let mut s = open(&dir);
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    let hold = Gate::new("hold2", usize::MAX);
    let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Color], \"q\", SUM(Sales[Qty])) ORDER BY Sales[Color]";
    std::thread::scope(|sc| {
        let holder = sc.spawn(|| shared(&s, &format!("{} // gate:hold2", QUERIES[0])));
        while hold.arrived() == 0 {
            std::thread::yield_now();
        }
        shared(&s, q).unwrap();
        hold.open();
        holder.join().unwrap().unwrap();
    });
    remove(&hold);
    let before = s.preview.lock().columns.len();
    // the next evaluation applies it
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    let (_, merged, stale) = s.preview.fork_counters();
    assert_eq!((merged, stale), (1, 0));
    let after = s.preview.lock().columns.len();
    assert!(after > before, "the fork's columns are kept: {before} -> {after}");
}

/// Runs `beside` while a query that reads nothing new holds the main state: what `beside` asks runs on forks.
fn beside_the_main_state<T>(s: &Session, gate: &'static str, beside: impl FnOnce() -> T) -> T {
    let hold = Gate::new(gate, usize::MAX);
    let got = std::thread::scope(|sc| {
        let holder = sc.spawn(|| shared(s, &format!("EVALUATE ROW(\"x\", 1) // gate:{gate}")));
        while hold.arrived() == 0 {
            std::thread::yield_now();
        }
        let got = beside();
        hold.open();
        holder.join().unwrap().unwrap();
        got
    });
    remove(&hold);
    got
}

/// A relationship's code map, which reads every key of a dimension, is made once for everybody: neither
/// those who ask beside the main state nor it make again the one that another has made.
#[test]
fn a_relationships_codes_are_made_once_for_all() {
    let dir = TempDir::new("conc-rels");
    // a table of the query's own: nothing kept answers, as `dax.clear_cache` before each would
    let q = format!("DEFINE TABLE T = ROW(\"x\", 1) {}", QUERIES[1]);
    let builds = |s: &Session| s.preview.lock().rel_indexes.builds;

    // made by the main state, read by the forks
    let mut s = open(&dir);
    let right = run(&mut s, "dax.evaluate", json!({ "query": q }))["results"].clone();
    let made = builds(&s);
    assert!(made > 0, "the query follows a relationship");
    beside_the_main_state(&s, "rels-a", || {
        for _ in 0..3 {
            assert_eq!(shared(&s, &q).unwrap(), right);
        }
    });
    assert!(s.preview.fork_counters().0 >= 3);
    shared(&s, QUERIES[0]).unwrap();
    assert_eq!(builds(&s), made, "a fork made them again");

    // made by a fork, read by the main state
    let mut s = open(&dir);
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    assert_eq!(builds(&s), 0);
    beside_the_main_state(&s, "rels-b", || assert_eq!(shared(&s, &q).unwrap(), right));
    // (a question that follows no relationship brings back what the fork made)
    shared(&s, QUERIES[0]).unwrap();
    assert_eq!(builds(&s), made, "what the fork made did not come back");
    assert_eq!(shared(&s, &q).unwrap(), right);
    assert_eq!(builds(&s), made, "the main state made again what a fork had made");

    // needed by four at once, which nobody made: not by each for itself (G1154)
    let mut s = open(&dir);
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    let gate = Gate::new("rels-c", 4);
    std::thread::scope(|sc| {
        for _ in 0..4 {
            sc.spawn(|| assert_eq!(shared(&s, &format!("{q} // gate:rels-c")).unwrap(), right));
        }
    });
    assert!(!gate.timed_out());
    remove(&gate);
    shared(&s, QUERIES[0]).unwrap();
    assert!(
        (made..4 * made).contains(&builds(&s)),
        "{} made for four",
        builds(&s)
    );
}

/// The same between tables loaded in the session, those of a model that no save has written: what a fork makes of their
/// relationship comes back (G836).
#[test]
fn a_relationship_of_loaded_tables_is_read_once_for_all() {
    let mut s = Session::new();
    let rows = |n: u64, of: &dyn Fn(u64) -> String| (0..n).map(of).collect::<Vec<_>>().join(", ");
    let sales = rows(300, &|i| format!("{{{}, {i}}}", i % 7));
    let kinds = rows(6, &|k| format!("{{{k}, \"K{}\"}}", k % 2));
    let m = |columns: &str, rows: &str| format!("#table(type table [{columns}], {{{rows}}})");
    let sales = m("Kind = Int64.Type, Qty = Int64.Type", &sales);
    let kinds = m("Kind = Int64.Type, Name = text", &kinds);
    run(&mut s, "model.new", json!({"name": "M"}));
    run(&mut s, "table.import", json!({"name": "Sales", "m": sales}));
    run(&mut s, "table.import", json!({"name": "Kinds", "m": kinds}));
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Kind]", "to": "Kinds[Kind]"}),
    );
    let builds = |s: &Session| s.preview.lock().rel_indexes.builds;
    shared(
        &s,
        "EVALUATE ROW(\"n\", SUM(Sales[Qty]), \"k\", COUNTROWS(Kinds))",
    )
    .unwrap();
    assert_eq!(builds(&s), 0);
    // (a table of the query's own: nothing kept answers)
    let q = "DEFINE TABLE T = ROW(\"x\", 1) EVALUATE SUMMARIZECOLUMNS(Kinds[Name], \"q\", SUM(Sales[Qty]))";
    let right = beside_the_main_state(&s, "loaded", || shared(&s, q).unwrap());
    shared(&s, "EVALUATE ROW(\"x\", 1)").unwrap();
    let made = builds(&s);
    assert!(made > 0, "the query follows a relationship");
    assert_eq!(shared(&s, q).unwrap(), right);
    assert_eq!(builds(&s), made, "the main state made again what a fork had made");
}

/// What the storage engine keeps serves whoever asks: a question the main state answered reads no row on a
/// fork, and one a fork answered reads none on the main state.
#[test]
fn kept_scans_answer_beside_the_main_state_and_come_back_to_it() {
    // (groups added up as they are told apart are kept by nobody: these are few in a program, and scans of them are kept)
    let scans = Draw::one("batch::firsts::LEAST", usize::MAX);
    with(Some(Arc::new(scans)), kept_scans_answer);
}

fn kept_scans_answer() {
    let dir = TempDir::new("conc-kept");
    let scanned = |s: &Session, q: &str| {
        let v = s
            .execute_shared("dax.evaluate", &json!({"query": q, "detail": true}), None)
            .unwrap();
        let read = v["detail"]["requests"].as_array().unwrap().iter();
        let rows: u64 = read.map(|r| r["rows_scanned"].as_u64().unwrap_or(0)).sum();
        (v["results"].clone(), rows)
    };
    let mut s = open(&dir);
    let warm = QUERIES[2];
    let right = run(&mut s, "dax.evaluate", json!({ "query": warm }))["results"].clone();
    // (the first evaluation beside another one is when a session starts lending)
    beside_the_main_state(&s, "kept-a", || shared(&s, "EVALUATE ROW(\"x\", 1)").unwrap());
    let other = QUERIES[7];
    let (kept, new) = beside_the_main_state(&s, "kept-b", || (scanned(&s, warm), scanned(&s, other)));
    assert_eq!(kept, (right.clone(), 0), "the main state had answered it");
    assert!(new.1 > 0, "nobody had asked it");
    let again = scanned(&s, other);
    assert_eq!(again, (new.0, 0), "a fork had answered it");
    // what `dax.clear_cache` drops is lent to nobody
    run(&mut s, "dax.clear_cache", json!({}));
    let cleared = beside_the_main_state(&s, "kept-c", || scanned(&s, warm));
    assert_eq!(cleared.0, right);
    assert!(cleared.1 > 0, "it was dropped");
}

/// The rows that the filters of a page keep, found by an evaluation beside the main state, are lent to the next ones
/// (G730, G836). The list of columns that forks start from is not written again after an edit that leaves them (G784).
#[test]
fn the_rows_known_and_the_columns_read_serve_the_next_ones() {
    let _evaluator = crate::preview::by_evaluator();
    let dir = TempDir::new("conc-rows");
    let mut s = open(&dir);
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    beside_the_main_state(&s, "rows-a", || shared(&s, "EVALUATE ROW(\"x\", 1)").unwrap());
    let known = |s: &Session| {
        let lent = s.preview.lent.borrow(bicraft_mem::Reservation::default());
        lent.map_or(0, |l| l.rows_known())
    };
    assert_eq!(known(&s), 0);
    let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Store], FILTER(ALL(Sales[Qty]), Sales[Qty] > 2), \"q\", SUM(Sales[Amount]))";
    let right = beside_the_main_state(&s, "rows-b", || shared(&s, q).unwrap());
    assert_eq!(
        shared(&s, "EVALUATE ROW(\"x\", 2)").unwrap()[0]["rows"],
        json!([{"[x]": 2}])
    );
    assert!(known(&s) > 0, "the rows that the filter keeps are not lent");
    assert_eq!(
        beside_the_main_state(&s, "rows-c", || shared(&s, q).unwrap()),
        right
    );

    let listed = |s: &Session| s.preview.beside.listed.load(std::sync::atomic::Ordering::Relaxed);
    shared(&s, QUERIES[0]).unwrap();
    let before = listed(&s);
    let measure = json!({"table": "Sales", "name": "Other", "expression": "1"});
    run(&mut s, "measure.add", measure);
    let beside = beside_the_main_state(&s, "rows-d", || shared(&s, q).unwrap());
    assert_eq!(beside, right);
    assert_eq!(
        listed(&s),
        before,
        "written again though the columns are the same"
    );
}

/// The caches are emptied while others ask (G836), those of roles too (G285): nobody is waited for, the one who holds a
/// state ends with its answer, and whoever asks next, beside it or after it, reads the rows again.
#[test]
fn the_caches_are_emptied_while_others_ask() {
    use crate::call_scope::{ServedRoles, served_roles};
    let scans = Draw::one("batch::firsts::LEAST", usize::MAX);
    with(Some(Arc::new(scans)), || {
        let dir = TempDir::new("conc-clear");
        let mut s = open(&dir);
        run(&mut s, "role.add", json!({"name": "Red"}));
        let red = json!({"role": "Red", "table": "Sales", "filter_expression": "Sales[Color] = \"red\""});
        run(&mut s, "role.set_filter", red);
        let ask = |role: bool, q: &str| {
            let of = ServedRoles {
                roles: vec!["Red".into()],
                user: "ana@test".into(),
                custom_data: None,
            };
            let _roles = role.then(|| served_roles(Some(of)));
            read_by(&s, q, None).unwrap()
        };
        let clear = || {
            s.execute_shared("dax.clear_cache", &json!({}), None).unwrap();
        };
        let q = QUERIES[2];
        for role in [false, true] {
            let (right, _) = ask(role, q);
            assert_eq!(ask(role, q), (right.clone(), 0), "kept");
            clear();
            let (again, read) = ask(role, q);
            assert_eq!(again, right);
            assert!(read > 0, "not emptied (a role: {role})");
            let gate: &'static str = if role { "clear-role" } else { "clear" };
            let hold = Gate::new(gate, usize::MAX);
            std::thread::scope(|sc| {
                let holder = sc.spawn(|| ask(role, &format!("{q} // gate:{gate}")));
                while hold.arrived() == 0 {
                    std::thread::yield_now();
                }
                assert_eq!(
                    ask(role, q),
                    (right.clone(), 0),
                    "kept beside the one who holds it"
                );
                clear();
                let (beside, read) = ask(role, q);
                assert_eq!(beside, right);
                assert!(read > 0, "lent after it was emptied (a role: {role})");
                assert!(!hold.timed_out(), "it waited for the question going on");
                // (what is read from now on is kept)
                clear();
                hold.open();
                assert_eq!(holder.join().unwrap().0, right);
            });
            remove(&hold);
            let (after, read) = ask(role, q);
            assert_eq!(after, right);
            assert!(read > 0, "kept by the one who held it (a role: {role})");
        }
    });
}

/// After a panic the state numbers its data from zero again: what was lent under the old numbers, which the
/// new ones may repeat, is lent no more.
#[test]
fn nothing_is_lent_from_a_state_that_panicked() {
    let dir = TempDir::new("conc-panic");
    let s = open(&dir);
    let right = shared(&s, QUERIES[2]).unwrap();
    beside_the_main_state(&s, "panic-a", || shared(&s, "EVALUATE ROW(\"x\", 1)").unwrap());
    let lends = || {
        s.preview
            .lent
            .borrow(bicraft_mem::Reservation::default())
            .is_some()
    };
    assert!(lends());
    let held = std::thread::scope(|sc| {
        sc.spawn(|| {
            let _held = s.preview.lock();
            panic!("a test's panic");
        })
        .join()
    });
    held.unwrap_err();
    drop(s.preview.lock());
    assert!(!lends());
    assert_eq!(shared(&s, QUERIES[2]).unwrap(), right);
}

/// A short query that finds a long one running starts beside it at once: it does not first wait
/// the time an evaluation waits for one that has just begun.
#[test]
fn a_short_read_does_not_wait_for_a_long_one() {
    let dir = TempDir::new("conc-short");
    let mut s = open(&dir);
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    let hold = Gate::new("hold-long", usize::MAX);
    let waits: Vec<_> = std::thread::scope(|sc| {
        let holder = sc.spawn(|| shared(&s, &format!("{} // gate:hold-long", QUERIES[0])));
        while hold.arrived() == 0 {
            std::thread::yield_now();
        }
        // the holder has run for a long time once the first of these has waited for it
        let waits = (0..8)
            .map(|_| {
                let asked = std::time::Instant::now();
                shared(&s, "EVALUATE ROW(\"x\", 1)").unwrap();
                asked.elapsed()
            })
            .collect();
        hold.open();
        holder.join().unwrap().unwrap();
        waits
    });
    remove(&hold);
    assert!(s.preview.fork_counters().0 >= 8, "each ran on a fork");
    // the quickest of them: a busy machine may delay some
    let quickest = waits.iter().min().unwrap();
    assert!(*quickest < crate::preview::FORK_AFTER, "{waits:?}");
}

/// Readers who open the same page at once: each visual is evaluated once, and each reader gets what one
/// alone gets. The page known, it is given while a long query holds the evaluation state.
#[test]
fn a_page_is_evaluated_once_for_the_readers_who_open_it() {
    let dir = TempDir::new("conc-page");
    let page = |s: &mut Session| {
        // long enough for the readers to ask while it is computed
        let slow = "SUMX(GENERATESERIES(1, 40), VAR x = [Value] RETURN \
                    SUMX(Sales, MOD(Sales[Amount] * x, 7) * LEN(Sales[Store])))";
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": "Slow", "expression": slow}),
        );
        run(s, "page.add", json!({"display_name": "P"}));
        for (i, value) in ["Sales[Slow]", "Sum(Sales[Qty])", "Max(Sales[Qty])"]
            .iter()
            .enumerate()
        {
            run(
                s,
                "visual.add",
                json!({"page": "P", "visual_type": "tableEx", "x": 0, "y": 100 * i, "width": 200, "height": 90,
                       "force": true, "fields": [{"role": "Values", "field": "Sales[Color]"},
                                  {"role": "Values", "field": value}]}),
            );
        }
    };
    // (all of its data in one snapshot, however slow the machine)
    let whole = crate::SnapshotLimits {
        data_budget_ms: 600_000,
        ..crate::SnapshotLimits::default()
    };
    let data = |s: &Session| {
        let snap = s.snapshot_view_with(&crate::Interactions::default(), &whole);
        let pages = snap.pointer("/report/pages").and_then(Value::as_array).unwrap();
        let page = pages.iter().find(|p| p["display_name"] == "P").unwrap();
        let visuals = page["visuals"].as_array().unwrap().iter();
        visuals.map(|v| v["data"].clone()).collect::<Vec<_>>()
    };
    let mut alone = open(&dir);
    page(&mut alone);
    let expected = data(&alone);
    assert_eq!(expected.len(), 3);
    assert!(expected.iter().all(|d| d["status"] == "ok"), "{expected:?}");
    let questions = alone.preview.turns();

    let mut s = open(&dir);
    page(&mut s);
    // the model open already: they ask at the same time instead of waiting for its opening
    shared(&s, QUERIES[0]).unwrap();
    let together = std::sync::Barrier::new(8);
    let read = || {
        together.wait();
        data(&s)
    };
    std::thread::scope(|sc| {
        let readers: Vec<_> = (0..8).map(|_| sc.spawn(read)).collect();
        for r in readers {
            assert_eq!(r.join().unwrap(), expected);
        }
    });
    assert_eq!(s.preview.turns(), questions, "each visual once for eight readers");

    let hold = Gate::new("hold3", usize::MAX);
    std::thread::scope(|sc| {
        let holder = sc.spawn(|| shared(&s, &format!("{} // gate:hold3", QUERIES[0])));
        while hold.arrived() == 0 {
            std::thread::yield_now();
        }
        let forks = s.preview.fork_counters().0;
        assert_eq!(data(&s), expected);
        assert_eq!(
            s.preview.fork_counters().0,
            forks,
            "no evaluation state was needed"
        );
        hold.open();
        holder.join().unwrap().unwrap();
    });
    remove(&hold);
}

/// The cancel flag of one shared run stops that run only.
#[test]
fn cancelling_one_read_leaves_the_others() {
    let dir = TempDir::new("conc-cancel");
    let mut s = open(&dir);
    let reference = answers(&mut s);
    let gate = Gate::new("cancel", 2);
    let raised = Arc::new(AtomicBool::new(true));
    let (a, b) = std::thread::scope(|sc| {
        let a = sc.spawn(|| {
            s.execute_shared(
                "dax.evaluate",
                &json!({"query": format!("{} // gate:cancel", QUERIES[5])}),
                Some(Arc::clone(&raised)),
            )
        });
        let b = sc.spawn(|| shared(&s, &format!("{} // gate:cancel", QUERIES[5])));
        (a.join().unwrap(), b.join().unwrap())
    });
    remove(&gate);
    assert!(a.unwrap_err().contains(crate::CANCELLED));
    assert_eq!(b.unwrap(), reference[5]);
    assert!(!s.is_cancelled(), "the session's own flag is untouched");
}

/// Under a memory budget, parallel queries answer as without one, and what the session keeps
/// afterwards is within the budget; a query budget refuses each query on its own.
#[test]
fn budgets_hold_under_parallel_queries() {
    let dir = TempDir::new("conc-budget");
    let mut free = open(&dir);
    let reference = answers(&mut free);
    let largest = memory(&mut free, json!({}))["largest_column_bytes"]
        .as_u64()
        .unwrap()
        + AMOUNTS;
    let mut s = open(&dir);
    let budget = largest + largest / 4;
    memory(&mut s, json!({"budget": budget}));
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    for _ in 0..2 {
        let got: Vec<Value> = std::thread::scope(|sc| {
            let hs: Vec<_> = QUERIES
                .iter()
                .map(|q| {
                    let s = &s;
                    sc.spawn(move || shared(s, q).unwrap())
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(got, reference);
        // the next evaluation applies the merge-backs, then holds the budget
        run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
        let m = memory(&mut s, json!({}));
        assert!(m["column_bytes"].as_u64().unwrap() <= budget, "{m}");
    }
    // a query budget of one byte: every query is refused, each by its own accounting
    memory(&mut s, json!({"query_budget": 1}));
    let gate = Gate::new("qbudget", 2);
    let (a, b) = std::thread::scope(|sc| {
        let a = sc.spawn(|| shared(&s, &format!("{} // gate:qbudget", QUERIES[2])));
        let b = sc.spawn(|| shared(&s, &format!("{} // gate:qbudget", QUERIES[7])));
        (a.join().unwrap(), b.join().unwrap())
    });
    remove(&gate);
    assert!(a.is_err() && b.is_err(), "{a:?} {b:?}");
    assert!(
        !gate.timed_out(),
        "arrived {} forks {:?}",
        gate.arrived(),
        s.preview.fork_counters()
    );
}

/// Commands a shared session refuses run nowhere; the others answer as `execute` does.
#[test]
fn shared_runs_match_execute() {
    let dir = TempDir::new("conc-match");
    let mut s = open(&dir);
    for id in [
        "model.summary",
        "file.inspect",
        "report.summary",
        "model.validate",
    ] {
        let a = s.execute_shared(id, &json!({}), None);
        let b = s.execute(id, &json!({}));
        assert_eq!(a.is_ok(), b.is_ok(), "{id}");
        if id != "file.inspect" {
            assert_eq!(a.ok(), b.ok(), "{id}");
        }
    }
    let r = s.execute_shared(
        "measure.add",
        &json!({"table": "Sales", "name": "X", "expression": "1"}),
        None,
    );
    assert!(r.is_err());
    assert!(
        s.model
            .as_ref()
            .unwrap()
            .tables
            .iter()
            .all(|t| t.measures.iter().all(|m| m.name != "X"))
    );
    let revision = s.revision;
    s.execute_shared("dax.evaluate", &json!({"query": QUERIES[0]}), None)
        .unwrap();
    assert_eq!(s.revision, revision, "a shared run never bumps the revision");
    assert_eq!(s.last_command_now().unwrap().id, "dax.evaluate");
    s.execute("model.summary", &json!({})).unwrap();
    assert_eq!(s.last_command_now().unwrap().id, "model.summary");
}

/// Concurrent evaluations missing the same stored column read it once: the others take it.
#[test]
fn a_column_missed_at_once_is_read_once() {
    let dir = TempDir::new("conc-dedup");
    let mut s = open(&dir);
    // the backup open, the fact's columns not read yet
    run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(VALUES(Product[Category])))"}),
    );
    let reference = {
        let mut r = open(&dir);
        run(&mut r, "dax.evaluate", json!({"query": QUERIES[0]}))["results"].clone()
    };
    let gate = Gate::new("dedup", 3);
    let got: Vec<Value> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..3)
            .map(|_| {
                let s = &s;
                sc.spawn(move || shared(s, &format!("{} // gate:dedup", QUERIES[0])).unwrap())
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(!gate.timed_out());
    remove(&gate);
    for g in &got {
        assert_eq!(g, &reference);
    }
    // three columns (Amount, Store, and the rows), each read once: two takes per column at least
    assert!(s.preview.dedup_count() >= 2, "{}", s.preview.dedup_count());
}

/// `f` with the groups that a scan has a place for being as many as in a program: few groups are read from scans that are
/// shared and kept, where more are added up as they are told apart by whoever asks.
fn few_groups<R>(f: impl FnOnce() -> R) -> R {
    with(Some(Arc::new(Draw::one("batch::firsts::PLACES", 1 << 19))), f)
}

/// Rows read by the scans of `q`, and its answer.
fn read_by(s: &Session, q: &str, stop: Option<Arc<AtomicBool>>) -> Result<(Value, u64), String> {
    let asked = json!({"query": q, "detail": true});
    let v = few_groups(|| s.execute_shared("dax.evaluate", &asked, stop))?;
    let read = v["detail"]["requests"].as_array().unwrap().iter();
    let rows = read.map(|r| r["rows_scanned"].as_u64().unwrap_or(0)).sum();
    Ok((v["results"].clone(), rows))
}

/// Several who ask the same new question at the same moment read the rows once together, and what one of them has
/// made serves the others before it has come back to the main state.
#[test]
fn a_scan_needed_at_once_is_made_once() {
    let dir = TempDir::new("conc-scan");
    let q = QUERIES[2];
    let mut one = open(&dir);
    run(&mut one, "dax.evaluate", json!({"query": QUERIES[0]}));
    let (right, alone) = read_by(&one, q, None).unwrap();
    assert!(alone > 0);

    let mut s = open(&dir);
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    let gate = Gate::new("scan", 4);
    let got: Vec<_> = std::thread::scope(|sc| {
        let ask = || read_by(&s, &format!("{q} // gate:scan"), None).unwrap();
        let hs: Vec<_> = (0..4).map(|_| sc.spawn(ask)).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(!gate.timed_out());
    remove(&gate);
    assert!(got.iter().all(|(v, _)| *v == right));
    let read: u64 = got.iter().map(|(_, n)| n).sum();
    assert!(read < 2 * alone, "{read} rows for four, {alone} for one");
}

/// Two readers of one role: the second answers beside the first, from the role's rows, and what it read comes back.
/// One who reads their own name there gives nothing of it to the others.
#[test]
fn readers_of_one_role_run_beside_one_another() {
    use crate::call_scope::{ServedRoles, served_roles};
    let dir = TempDir::new("conc-role");
    let mut s = open(&dir);
    run(&mut s, "role.add", json!({"name": "Red"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Red", "table": "Sales", "filter_expression": "Sales[Color] = \"red\""}),
    );
    let ask = |user: &str, q: &str, stop: Option<Arc<AtomicBool>>| {
        let _roles = served_roles(Some(ServedRoles {
            roles: vec!["Red".into()],
            user: user.into(),
            custom_data: None,
        }));
        read_by(&s, q, stop)
    };
    let every = shared(&s, QUERIES[2]).unwrap();
    // one who leaves while the role's rows are found is told that, and leaves the others nothing of it
    let left = ask("eve@test", QUERIES[0], Some(Arc::new(AtomicBool::new(true))));
    assert!(left.unwrap_err().contains(crate::CANCELLED));
    let right = ask("ana@test", QUERIES[0], None).unwrap().0;
    let hold = Gate::new("role", usize::MAX);
    let me = "EVALUATE ROW(\"me\", USERPRINCIPALNAME())";
    let own = |user: &str| json!([{"[me]": user}]);
    std::thread::scope(|sc| {
        let holder = sc.spawn(|| ask("ana@test", &format!("{} // gate:role", QUERIES[0]), None));
        while hold.arrived() == 0 {
            std::thread::yield_now();
        }
        let beside = ask("bob@test", QUERIES[2], None).unwrap().0;
        assert_ne!(beside, every, "the role's rows alone");
        for user in ["bob@test", "cy@test"] {
            assert_eq!(ask(user, me, None).unwrap().0[0]["rows"], own(user));
        }
        // (told apart since: a state of their own)
        let built = s.preview.secured_stats().2;
        assert_eq!(ask("bob@test", me, None).unwrap().0[0]["rows"], own("bob@test"));
        assert!(
            s.preview.secured_stats().2 > built,
            "still on the state of the others"
        );
        assert!(!hold.timed_out(), "they waited for the first");
        hold.open();
        assert_eq!(holder.join().unwrap().unwrap().0, right);
        assert_eq!(
            ask("dan@test", QUERIES[2], None).unwrap(),
            (beside, 0),
            "read again"
        );
    });
    remove(&hold);
    // four at once need the same columns, which nobody has read under the role
    let gate = Gate::new("columns", 4);
    let q = format!("{} // gate:columns", QUERIES[7]);
    let taken = s.preview.secured.columns_taken();
    std::thread::scope(|sc| {
        let hs: Vec<_> = (0..4)
            .map(|_| sc.spawn(|| ask("dan@test", &q, None).unwrap().0))
            .collect();
        let got: Vec<Value> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(got.iter().all(|v| *v == got[0]));
    });
    assert!(!gate.timed_out());
    remove(&gate);
    assert!(s.preview.secured.columns_taken() > taken, "each made its own");
    assert_eq!(ask("ana@test", me, None).unwrap().0[0]["rows"], own("ana@test"));
    assert_eq!(shared(&s, QUERIES[2]).unwrap(), every);
}

/// Two who name different days, beside one another, each read what is computed in the session at their own day. Under a
/// role both read it at the session's, which its rows go by.
#[test]
fn what_is_computed_at_one_day_is_not_lent_to_another() {
    use crate::call_scope::{ServedRoles, served_roles};
    let dir = TempDir::new("conc-days");
    let mut s = open(&dir);
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Asked", "data_type": "int64",
               "expression": "INT(TODAY()) + 0 * Sales[Qty]"}),
    );
    run(&mut s, "role.add", json!({"name": "Red"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Red", "table": "Sales", "filter_expression": "Sales[Color] = \"red\""}),
    );
    let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Color], \"day\", MAX(Sales[Asked])) ORDER BY Sales[Color]";
    for role in [false, true] {
        let ask = |day: &str, q: &str| {
            let _roles = role.then(|| {
                served_roles(Some(ServedRoles {
                    roles: vec!["Red".into()],
                    user: "ana@test".into(),
                    custom_data: None,
                }))
            });
            let asked = json!({"query": q, "as_of": day});
            s.execute_shared("dax.evaluate", &asked, None).unwrap()["results"][0]["rows"].clone()
        };
        let days = ["2025-03-01", "2026-07-09"];
        // (the state open, nothing of the day read)
        ask(days[0], "EVALUATE ROW(\"n\", COUNTROWS(Sales))");
        let hold = Gate::new("days", usize::MAX);
        let (first, second) = std::thread::scope(|sc| {
            let holder = sc.spawn(|| ask(days[0], &format!("{q} // gate:days")));
            while hold.arrived() == 0 {
                std::thread::yield_now();
            }
            // what it made waits for the state to be free, held there
            let second = ask(days[1], q);
            hold.open();
            (holder.join().unwrap(), second)
        });
        assert!(!hold.timed_out(), "role {role}: the second waited for the first");
        remove(&hold);
        let day = |rows: &Value| {
            let all: Vec<_> = rows
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["[day]"].clone())
                .collect();
            assert!(!all.is_empty() && all.iter().all(|d| *d == all[0]), "{rows}");
            all[0].as_f64().unwrap()
        };
        let apart = day(&second) - day(&first);
        let right = if role { 0.0 } else { 495.0 };
        assert_eq!(apart, right, "role {role}: days from the first to the second");
    }
}

/// An evaluation that starts beside another at another minute shares nothing that is made meanwhile: a column that
/// reads the clock would be of the other's.
#[test]
fn what_is_made_together_is_of_one_minute() {
    use super::fork::Entered;
    use super::moment::At;
    let dir = TempDir::new("conc-minutes");
    let s = open(&dir);
    shared(&s, QUERIES[0]).unwrap();
    let asked = At::of(&s);
    let held = s.preview.acquire_raw_at(&s, asked);
    let beside = |at: At| match s.preview.beside.enter(&s.preview.state.0, &s, at, |_| true) {
        Entered::Fork(st) => Arc::ptr_eq(&st.together, &held.together),
        _ => panic!("no evaluation beside the one that holds the state"),
    };
    assert!(beside(asked));
    let later = At {
        now: asked.now + 2.0 / 1440.0,
        ..asked
    };
    assert!(!beside(later));
}

/// Whoever leaves while waiting for another evaluation stops waiting: for the main state when nothing can start beside
/// it, and for a column another one reads.
#[test]
fn a_wait_ends_when_its_reader_leaves() {
    let dir = TempDir::new("conc-left");
    let s = open(&dir);
    let left = || Some(Arc::new(AtomicBool::new(true)));
    std::thread::scope(|sc| {
        // (nothing was evaluated yet: no evaluation can start beside the one that opens the file)
        let held = s.preview.lock();
        let waits = sc.spawn(|| read_by(&s, QUERIES[0], left()));
        let start = std::time::Instant::now();
        while !waits.is_finished() && start.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::yield_now();
        }
        let ended = waits.is_finished();
        drop(held);
        assert!(waits.join().unwrap().unwrap_err().contains(crate::CANCELLED));
        assert!(ended, "it waited for the state");
    });
    shared(&s, "EVALUATE ROW(\"n\", COUNTROWS(VALUES(Product[Category])))").unwrap();
    let generation = s.preview.lock().generation;
    let mine = |c: &str| s.preview.loading.unmade(&(generation, "sales".into(), c.into()));
    std::thread::scope(|sc| {
        let reading = [mine("amount").unwrap(), mine("store").unwrap()];
        let waits = sc.spawn(|| read_by(&s, QUERIES[0], left()));
        let start = std::time::Instant::now();
        while !waits.is_finished() && start.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::yield_now();
        }
        let ended = waits.is_finished();
        drop(reading);
        assert!(waits.join().unwrap().unwrap_err().contains(crate::CANCELLED));
        assert!(ended, "it waited for the column");
    });
    shared(&s, QUERIES[0]).unwrap();
}

/// A pool of its own with `limit`.
fn pool(limit: usize) -> &'static bicraft_mem::Pool {
    let p: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    p.set_limit(Some(limit));
    p
}

/// Whether `f` holds within some seconds.
fn soon(mut f: impl FnMut() -> bool) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_secs(20) {
        if f() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

/// Whoever waits for a scan that the question served first makes, while that one waits for the room the others hold, waits no
/// longer: each held what the other needed until the time of one of them was over (G1154).
#[test]
fn nobody_waits_for_a_scan_of_the_one_who_waits_for_their_room() {
    let dir = TempDir::new("conc-room");
    let q = QUERIES[2];
    let mut s = open(&dir);
    let p = pool(1 << 30);
    s.preview.lock().memory.pool = Some(p);
    run(&mut s, "dax.evaluate", json!({"query": QUERIES[0]}));
    let right = shared(&s, q).unwrap();
    s.preview.lock().storage = None;
    let scans = Arc::clone(&s.preview.together);
    let gate = Gate::new("room", usize::MAX);
    let (first, took, beside, stuck) = std::thread::scope(|sc| {
        let first = sc.spawn(|| {
            let _turn = p.first(&mut || false).unwrap();
            let asked = json!({"query": format!("{q} // scans:room"), "timeout_ms": 8_000});
            let start = std::time::Instant::now();
            let got = few_groups(|| s.execute_shared("dax.evaluate", &asked, None));
            (got.map(|v| v["results"].clone()), start.elapsed())
        });
        assert!(soon(|| gate.arrived() > 0));
        let alone = p.stats().class(bicraft_mem::Class::Query);
        // (it holds the rows of a table while it asks for the same scan)
        let held = "DEFINE VAR t = SELECTCOLUMNS(Sales, \"x\", Sales[Amount] * 1.5 + Sales[Qty])";
        let held = format!(
            "{held} EVALUATE ROW(\"n\", COUNTROWS(FILTER(t, [x] > 9))) {q} EVALUATE TOPN(1, t, [x], ASC)"
        );
        let shop = &s;
        let beside = sc.spawn(move || few_groups(|| shared(shop, &held)));
        let waits = soon(|| beside.is_finished() || scans.scans.waiting_and_taken().0 > 0);
        assert!(waits && !beside.is_finished(), "nobody waits for the scan");
        let both = p.stats().class(bicraft_mem::Class::Query);
        assert!(both > alone, "{both} bytes held by the two, {alone} by the first");
        p.set_limit(Some(both));
        gate.open();
        let (got, took) = first.join().unwrap();
        p.set_limit(Some(1 << 30));
        let stuck = !soon(|| beside.is_finished());
        (got, took, beside.join().unwrap(), stuck)
    });
    remove(&gate);
    assert!(!gate.timed_out() && !stuck);
    assert_eq!(first.unwrap(), right, "after {took:?}");
    assert!(took < std::time::Duration::from_secs(7), "{took:?}");
    // (it may ask again while the limit is still what the two held)
    match beside {
        Ok(beside) => assert_eq!(beside[1], right[0]),
        Err(e) => assert!(e.contains("memory"), "{e}"),
    }
}

/// The same of a column that the question served first reads.
#[test]
fn nobody_waits_for_a_column_of_the_one_who_waits_for_their_room() {
    let dir = TempDir::new("conc-column-room");
    let s = open(&dir);
    let p = pool(1 << 30);
    s.preview.lock().memory.pool = Some(p);
    shared(&s, "EVALUATE ROW(\"n\", COUNTROWS(VALUES(Product[Category])))").unwrap();
    let generation = s.preview.lock().generation;
    std::thread::scope(|sc| {
        let turn = p.first(&mut || false).unwrap();
        let mine = |c: &str| s.preview.loading.unmade(&(generation, "sales".into(), c.into()));
        let reading = [mine("amount").unwrap(), mine("store").unwrap()];
        let waits = sc.spawn(|| shared(&s, QUERIES[0]));
        assert!(soon(|| s.preview.loading.waiting() > 0));
        let mut room = p.empty(bicraft_mem::Class::Query);
        assert!(room.grow(2 << 30, None, &mut |_| 0).is_err());
        let ended = soon(|| waits.is_finished());
        drop((reading, turn));
        waits.join().unwrap().unwrap();
        assert!(ended, "it waited for the column");
    });
}

/// Whoever leaves while the columns of their role are being read is told that they left, not that the columns cannot be read under
/// their role; and what could not be read whole is given to nobody (G1154).
#[test]
fn who_leaves_a_role_is_told_so_and_what_was_not_read_whole_is_not_shared() {
    use crate::call_scope::{ServedRoles, served_roles};
    let dir = TempDir::new("conc-role-left");
    let mut s = open(&dir);
    run(&mut s, "role.add", json!({"name": "Red"}));
    let p = json!({"role": "Red", "table": "Sales", "filter_expression": "Sales[Color] = \"red\""});
    run(&mut s, "role.set_filter", p);
    let ask = |q: &str, stop: Option<Arc<AtomicBool>>| {
        let _roles = served_roles(Some(ServedRoles {
            roles: vec!["Red".into()],
            user: "ana@test".into(),
            custom_data: None,
        }));
        read_by(&s, q, stop)
    };
    // (the rows of the role are known, no other column is)
    ask("EVALUATE ROW(\"n\", COUNTROWS(Sales))", None).unwrap();
    let generation = s.preview.lock().generation;
    let left = Arc::new(AtomicBool::new(false));
    std::thread::scope(|sc| {
        let mine = |c: &str| s.preview.loading.unmade(&(generation, "sales".into(), c.into()));
        let reading = [mine("amount").unwrap(), mine("store").unwrap()];
        let stop = Arc::clone(&left);
        let ask = &ask;
        let waits = sc.spawn(move || ask(QUERIES[0], Some(stop)));
        assert!(soon(|| s.preview.loading.waiting() > 0));
        left.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(soon(|| waits.is_finished()));
        drop(reading);
        assert_eq!(waits.join().unwrap().unwrap_err(), crate::CANCELLED);
    });
    ask(QUERIES[0], None).unwrap();

    // scans of a question that met a part it could not hold
    let q = super::Query {
        filters: &[],
        extra: &[],
        conditions: false,
    };
    let together = Arc::clone(&s.preview.together);
    let limits = super::rls::unlimited(&s);
    let mut made = Vec::new();
    add_table(&mut s);
    let v = s.report.as_ref().unwrap().pages[0]
        .visuals
        .last()
        .unwrap()
        .clone();
    for spoiled in [true, false] {
        together.clear();
        together.scans.hold();
        let mut st = s.preview.acquire(&s);
        st.storage = None;
        st.settle_later();
        if spoiled {
            // (a part of a column failed to be read since the evaluation began)
            st.unread_before.0 = st.unread_before.0.wrapping_add(1);
        }
        let mut ctx = super::Ctx {
            s: &s,
            st: &mut st,
            model: s.model.as_ref().unwrap(),
            limits: &limits,
        };
        let (got, _) = super::general::batch::by_plan(|| super::general::evaluate(&mut ctx, &v, &q, true));
        assert!(got.is_ok());
        st.settled().unwrap();
        made.push(together.scans.held());
    }
    assert!(made[0] == 0 && made[1] > 0, "{made:?} scans given to the others");
}

/// A table of the sales by colour, on the first page.
fn add_table(s: &mut Session) {
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let fields = json!([{"role": "Values", "field": "Sales[Color]"}, {"role": "Values", "field": "Sum(Sales[Amount])"}]);
    let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
    run(s, "visual.add", p);
}
