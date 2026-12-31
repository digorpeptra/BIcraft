//! Many readers of one report at once (`docs/server/web-deployment.md`, "Concurrency on one workspace"): whatever runs beside
//! it, a question has the answer it has asked alone, of one state of the data and of its reader's rows.
//!
//! `BICRAFT_READERS_SECONDS=3600 cargo test -p bicraft-engine --lib many_readers -- --nocapture` goes on for an hour,
//! `BICRAFT_READERS_SEED` draws others.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::general::batch::by_plan;
use super::memory_budget_tests::run;
use crate::call_scope::{ServedRoles, served_roles};
use crate::tempdir::TempDir;
use crate::{Interactions, Session, SnapshotLimits};

/// A drawn number under `n`, the next of `seed`.
fn draw(seed: &mut u64, n: usize) -> usize {
    *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) % n as u64) as usize
}

/// The rows of the shop's files, of which there are two versions.
fn files(dir: &Path, version: usize) {
    let mut sales = String::from("Day,Product,Region,Owner,Qty,Amount\n");
    for i in 0..6000 + 500 * version {
        let region = ["East", "West", "North"][(i * 7 + i / 11) % 3];
        let owner = ["ana@test", "bob@test", "cy@test"][(i / 5) % 3];
        let (day, product) = (i % 700, (i * 31) % 330);
        let (qty, amount) = (i % 9 + 1, (i * 13 + version * 5) % 997);
        sales.push_str(&format!("{day},{product},{region},{owner},{qty},{amount}\n"));
    }
    std::fs::write(dir.join("sales.csv"), sales).unwrap();
    let mut products = String::from("Product,Category,Price\n");
    for k in 0..300 {
        products.push_str(&format!("{k},C{},{}\n", k % 7, 3 + k % 40));
    }
    std::fs::write(dir.join("products.csv"), products).unwrap();
}

/// The shop open in a session: a project over its files, or a PBIX that holds their rows.
fn shop(dir: &TempDir, pbix: bool) -> Session {
    files(dir.path(), 0);
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let table = |s: &mut Session, name: &str, file: &str, columns: &[(&str, &str, &str)]| {
        let types: Vec<String> = columns
            .iter()
            .map(|(c, m, _)| format!("{{\"{c}\", {m}}}"))
            .collect();
        let m = format!(
            "let S = Csv.Document(File.Contents(\"{}\")), H = Table.PromoteHeaders(S), \
             T = Table.TransformColumnTypes(H, {{{}}}) in T",
            dir.join(file).display(),
            types.join(", ")
        );
        run(
            s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        );
        for (c, _, t) in columns {
            run(
                s,
                "column.add",
                json!({"table": name, "name": c, "data_type": t, "source_column": c}),
            );
        }
    };
    let (int, text) = (("Int64.Type", "int64"), ("type text", "string"));
    let of = |name, (m, t)| (name, m, t);
    let sales = [
        of("Day", int),
        of("Product", int),
        of("Region", text),
        of("Owner", text),
        of("Qty", int),
        of("Amount", int),
    ];
    table(&mut s, "Sales", "sales.csv", &sales);
    let products = [of("Product", int), of("Category", text), of("Price", int)];
    table(&mut s, "Products", "products.csv", &products);
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Product]", "to": "Products[Product]"}),
    );
    for (name, e) in [
        ("Total", "SUM(Sales[Amount])"),
        ("Worth", "SUMX(Sales, Sales[Qty] * RELATED(Products[Price]))"),
        ("Share", "DIVIDE([Total], CALCULATE([Total], ALL(Products)))"),
        ("Reader", "USERPRINCIPALNAME() & \"|\" & CUSTOMDATA()"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    for (role, filter) in [
        ("East", "Sales[Region] = \"East\""),
        ("West", "Sales[Region] = \"West\""),
        ("Own", "Sales[Owner] = USERPRINCIPALNAME()"),
    ] {
        run(&mut s, "role.add", json!({"name": role}));
        run(
            &mut s,
            "role.set_filter",
            json!({"role": role, "table": "Sales", "filter_expression": filter}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "P"}));
    for (i, value) in ["Sales[Total]", "Sales[Worth]", "Sales[Share]"]
        .iter()
        .enumerate()
    {
        run(
            &mut s,
            "visual.add",
            json!({"page": "P", "visual_type": "tableEx", "x": 0, "y": 100 * i, "width": 200, "height": 90, "force": true,
                   "fields": [{"role": "Values", "field": "Products[Category]"}, {"role": "Values", "field": value}]}),
        );
    }
    let to = dir.join(if pbix { "Shop.pbix" } else { "p/Shop.pbip" });
    run(
        &mut s,
        "file.save_as",
        json!({"path": to, "data_root": dir.path()}),
    );
    if !pbix {
        run(&mut s, "model.refresh", json!({"data_root": dir.path()}));
    }
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": to}));
    s
}

/// What an editor does to the shop, one after the other: each makes another state of it.
fn edit(s: &mut Session, dir: &TempDir, pbix: bool, step: usize) {
    match step {
        0 => run(
            s,
            "measure.set",
            json!({"name": "Total", "expression": "SUM(Sales[Amount]) * 2"}),
        ),
        1 | 4 => run(s, "edit.undo", json!({})),
        2 if !pbix => {
            files(dir.path(), 1);
            run(s, "model.refresh", json!({"data_root": dir.path()}))
        }
        2 => run(
            s,
            "measure.set",
            json!({"name": "Worth", "expression": "SUMX(Sales, Sales[Qty] + 1)"}),
        ),
        3 => run(
            s,
            "role.set_filter",
            json!({"role": "West", "table": "Sales", "filter_expression": "Sales[Region] <> \"East\""}),
        ),
        _ => run(s, "dax.clear_cache", json!({})),
    };
}
const EDITS: usize = 6;

const QUESTIONS: &[&str] = &[
    "EVALUATE ROW(\"t\", [Total], \"n\", COUNTROWS(Sales), \"w\", [Worth])",
    "EVALUATE SUMMARIZECOLUMNS(Products[Category], \"t\", [Total], \"s\", [Share]) ORDER BY Products[Category]",
    "EVALUATE SUMMARIZECOLUMNS(Sales[Region], Products[Category], \"w\", [Worth]) ORDER BY Sales[Region], Products[Category]",
    "EVALUATE SUMMARIZECOLUMNS(Sales[Owner], \"d\", DISTINCTCOUNT(Sales[Product]), \"m\", MEDIAN(Sales[Amount])) ORDER BY Sales[Owner]",
    "EVALUATE TOPN(7, SUMMARIZECOLUMNS(Sales[Product], \"t\", [Total]), [t], DESC, Sales[Product]) ORDER BY [t] DESC, Sales[Product]",
    "EVALUATE ROW(\"r\", CALCULATE([Total], Products[Category] = \"C1\", Sales[Qty] > 4), \"e\", CALCULATE([Total], ALL(Sales)))",
    "EVALUATE ADDCOLUMNS(VALUES(Products[Category]), \"k\", RANKX(ALL(Products[Category]), [Total])) ORDER BY Products[Category]",
    "EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"who\", [Reader], \"t\", [Total]) ORDER BY Sales[Region]",
    "EVALUATE ROW(\"who\", USERPRINCIPALNAME(), \"c\", CUSTOMDATA(), \"n\", COUNTROWS(VALUES(Sales[Owner])))",
    "EVALUATE SUMMARIZECOLUMNS(Sales[Day], TREATAS({\"C2\", \"C5\"}, Products[Category]), \"a\", AVERAGE(Sales[Amount])) ORDER BY Sales[Day]",
    "DEFINE VAR big = FILTER(VALUES(Sales[Product]), [Total] > 3000) EVALUATE ROW(\"n\", COUNTROWS(big), \"t\", CALCULATE([Total], big))",
    "EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"x\", SUMX(VALUES(Sales[Day]), VAR t = [Total] RETURN IF(t > 500, t))) ORDER BY Sales[Region]",
    "DEFINE COLUMN Sales[Band] = IF(Sales[Amount] > 500, \"high\", \"low\") EVALUATE SUMMARIZECOLUMNS(Sales[Band], \"q\", SUM(Sales[Qty])) ORDER BY Sales[Band]",
    "EVALUATE ROW(\"bad\", ERROR(\"told\"))",
];

/// A reader: a role with a name and a text of theirs (`None`: every row), and the language they read in.
type Reader = (Option<(&'static str, &'static str, &'static str)>, &'static str);
const READERS: &[Reader] = &[
    (None, "en-US"),
    (None, "fr-FR"),
    (Some(("East", "ana@test", "a")), "en-US"),
    (Some(("East", "ana@test", "z")), "fr-FR"),
    (Some(("East", "bob@test", "b")), "de-DE"),
    (Some(("West", "bob@test", "b")), "en-US"),
    (Some(("West", "cy@test", "c")), "ar-SA"),
    (Some(("Own", "ana@test", "a")), "fr-FR"),
    (Some(("Own", "bob@test", "b")), "en-US"),
    (Some(("Own", "nobody@test", "")), "ja-JP"),
];

/// The answer of question `q` to `reader`; past the questions, their page.
fn ask(
    s: &Session,
    reader: usize,
    q: usize,
    stop: Option<Arc<AtomicBool>>,
    note: &str,
) -> Result<Value, String> {
    let (role, culture) = READERS[reader];
    let _roles = role.map(|(role, user, text)| {
        served_roles(Some(ServedRoles {
            roles: vec![role.into()],
            user: user.into(),
            custom_data: Some(text.into()),
        }))
    });
    let _language = crate::call_scope::view(None, Some(Some(culture.into())), None);
    let Some(text) = QUESTIONS.get(q) else {
        let _left = stop.map(crate::call_scope::cancel_with);
        // (a page has no panic of its own)
        super::test_gate::pass("");
        let whole = SnapshotLimits {
            data_budget_ms: 600_000,
            ..SnapshotLimits::default()
        };
        let snap = by_plan(|| s.snapshot_view_with(&Interactions::default(), &whole)).0;
        if crate::call_scope::cancelled() {
            return Err(crate::CANCELLED.into());
        }
        let pages = snap.pointer("/report/pages").and_then(Value::as_array).unwrap();
        let page = pages.iter().find(|p| p["display_name"] == "P").unwrap();
        let visuals = page["visuals"].as_array().unwrap().iter();
        // (their names, by which they come, are drawn when they are made)
        let mut data: Vec<Value> = visuals.map(|v| v["data"].clone()).collect();
        data.sort_by_cached_key(|d| d["columns"].to_string());
        return Ok(Value::Array(data));
    };
    let p = json!({"query": format!("{text} // {note}"), "timeout_ms": 600_000});
    by_plan(|| s.execute_shared("dax.evaluate", &p, stop))
        .0
        .map(|v| v["results"].clone())
}

/// What each reader is answered to each question.
type Answers = BTreeMap<(usize, usize), Result<Value, String>>;

const ASKED: usize = QUESTIONS.len() + 1;

/// What each question answers each reader in each state of the shop, asked alone.
fn alone(pbix: bool) -> Vec<Answers> {
    let dir = TempDir::new("readers-alone");
    let mut s = shop(&dir, pbix);
    (0..=EDITS)
        .map(|state| {
            if let Some(step) = state.checked_sub(1) {
                edit(&mut s, &dir, pbix, step);
            }
            let each = (0..READERS.len()).flat_map(|r| (0..ASKED).map(move |q| (r, q)));
            each.map(|(r, q)| ((r, q), ask(&s, r, q, None, ""))).collect()
        })
        .collect()
}

/// What a run met: answers compared, those of callers who left, panics, and what differed.
#[derive(Default)]
struct Met {
    right: AtomicU64,
    left: AtomicU64,
    panics: AtomicU64,
    wrong: Mutex<Vec<String>>,
}

/// Twelve readers ask in orders of their own while the shop is edited, for `rounds` of the edits: some leave in the
/// middle of a question, some questions panic.
fn together(pbix: bool, right: &[Answers], seed: u64, met: &Met) {
    const ASKERS: usize = 12;
    let dir = TempDir::new("readers-together");
    let s = shop(&dir, pbix);
    s.preview.never_wait();
    let shared = RwLock::new((0usize, s));
    let (over, asked) = (AtomicBool::new(false), AtomicUsize::new(0));
    std::thread::scope(|sc| {
        for a in 0..ASKERS {
            let (shared, over, asked) = (&shared, &over, &asked);
            sc.spawn(move || {
                let mut seed = seed.wrapping_mul(1009).wrapping_add(a as u64);
                while !over.load(Ordering::Relaxed) {
                    let (r, q) = (draw(&mut seed, READERS.len()), draw(&mut seed, ASKED));
                    let (leaves, panics) = (draw(&mut seed, 8) == 0, draw(&mut seed, 25) == 0);
                    let stop = Arc::new(AtomicBool::new(false));
                    let g = shared.read().unwrap();
                    let answer = std::thread::scope(|sc| {
                        if leaves {
                            let (stop, after) = (Arc::clone(&stop), draw(&mut seed, 4000) as u64);
                            sc.spawn(move || {
                                std::thread::sleep(Duration::from_micros(after));
                                stop.store(true, Ordering::Relaxed);
                            });
                        }
                        let note = if panics { "panic:scan" } else { "" };
                        ask(&g.1, r, q, Some(Arc::clone(&stop)), note)
                    });
                    asked.fetch_add(1, Ordering::Relaxed);
                    let count = match &answer {
                        Err(e) if leaves && e.contains(crate::CANCELLED) => &met.left,
                        Err(e) if panics && e.contains("internal") => &met.panics,
                        a if *a == right[g.0][&(r, q)] => &met.right,
                        a => {
                            met.wrong.lock().unwrap().push(format!(
                                "pbix {pbix}, state {}, reader {r}, question {q}: leaves {leaves}, panics {panics}, {a:?}, alone {:?}",
                                g.0,
                                right[g.0][&(r, q)]
                            ));
                            &met.right
                        }
                    };
                    count.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        for step in 0..EDITS {
            let from = asked.load(Ordering::Relaxed);
            while asked.load(Ordering::Relaxed) < from + 150 {
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut g = shared.write().unwrap();
            edit(&mut g.1, &dir, pbix, step);
            g.0 += 1;
        }
        let from = asked.load(Ordering::Relaxed);
        while asked.load(Ordering::Relaxed) < from + 150 {
            std::thread::sleep(Duration::from_millis(1));
        }
        over.store(true, Ordering::Relaxed);
    });
    let s = shared.into_inner().unwrap().1;
    assert!(s.preview.fork_counters().0 > 0, "nobody ran beside another");
}

#[test]
fn whatever_runs_beside_it_a_question_has_the_answer_it_has_alone() {
    let set = |name: &str| {
        bicraft_env::var(name)
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    let (mut seed, seconds) = (
        set("BICRAFT_READERS_SEED").unwrap_or(1),
        set("BICRAFT_READERS_SECONDS"),
    );
    let right = [alone(false), alone(true)];
    // (the roles, the edits and who asks are told apart by what they answer, or nothing would be seen)
    for r in &right {
        assert_ne!(r[0][&(2, 0)], r[0][&(5, 0)]);
        assert_ne!(r[0][&(2, 8)], r[0][&(3, 8)]);
        assert_ne!(r[0][&(0, 0)], r[1][&(0, 0)]);
        assert_ne!(r[2][&(0, 0)], r[3][&(0, 0)]);
        // (a reader without a role has no name to tell)
        let fails = |(r, q): &(usize, usize)| {
            *q == QUESTIONS.len() - 1 || READERS[*r].0.is_none() && [7, 8].contains(q)
        };
        for (at, a) in r.iter().flatten() {
            assert_eq!(a.is_err(), fails(at), "{at:?}: {a:?}");
        }
    }
    let (met, start) = (Met::default(), Instant::now());
    loop {
        for (pbix, right) in [false, true].into_iter().zip(&right) {
            together(pbix, right, seed, &met);
        }
        seed = seed.wrapping_add(1);
        let wrong = met.wrong.lock().unwrap();
        let mut kinds: Vec<&str> = wrong.iter().filter_map(|w| w.split(": ").next()).collect();
        kinds.sort_unstable();
        kinds.dedup();
        let first = wrong.first();
        assert!(
            wrong.is_empty(),
            "{} of them: {kinds:?}, the first: {first:?}",
            wrong.len()
        );
        if start.elapsed() >= Duration::from_secs(seconds.unwrap_or(0)) {
            break;
        }
    }
    let of = |n: &AtomicU64| n.load(Ordering::Relaxed);
    println!(
        "{} answers as alone, {} left, {} panicked, none wrong, {:?}, seeds to {seed}",
        of(&met.right),
        of(&met.left),
        of(&met.panics),
        start.elapsed()
    );
    assert!(of(&met.left) > 0 && of(&met.panics) > 0);
}
