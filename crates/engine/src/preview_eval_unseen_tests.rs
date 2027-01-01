//! The queries of the unseen-data bench against the general evaluator (docs/history/benchmarks-log.md, "Data
//! nobody tuned for"): seventeen kinds of models drawn from a seed, written as CSV files, loaded,
//! saved and opened again as a report is, and what its visuals ask. The bench times the same
//! models and queries (`xtask/src/engine_unseen.rs`); only a test reaches the evaluator without
//! the storage engine, so the answers are checked here.
//!
//! The gate runs two small models; `BICRAFT_UNSEEN_MODELS`, `BICRAFT_UNSEEN_ROWS` and
//! `BICRAFT_UNSEEN_SEED` run more, larger or others (`cargo xtask engine-bench unseen answers`), and
//! `BICRAFT_UNSEEN_SECONDS` bounds each answer of the general evaluator, which visits every row for
//! every cell: a query it gives up on is counted, not compared. `BICRAFT_UNSEEN_COMPOSED=1` asks the questions
//! composed at random (`xtask/src/engine_unseen/compose.rs`) in the place of the drawn forms.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::json;

use super::same_tests::{Answer, EXACT, agree, apart};
use super::set_storage_engine;
use crate::Session;
use crate::tempdir::TempDir;

#[path = "../../../xtask/src/engine_unseen/asks.rs"]
#[allow(dead_code)]
mod asks;
#[path = "../../../xtask/src/engine_unseen/compose.rs"]
#[allow(dead_code)]
mod compose;
#[path = "../../../xtask/src/engine_unseen/forms.rs"]
#[allow(dead_code)]
mod forms;
#[path = "../../../xtask/src/engine_unseen/ground.rs"]
#[allow(dead_code)]
mod ground;
#[path = "../../../xtask/src/engine_unseen/mixed.rs"]
#[allow(dead_code)]
mod mixed;
#[path = "../../../xtask/src/engine_unseen/models.rs"]
#[allow(dead_code)]
mod models;

/// A number from the environment, `default` without it.
fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

fn ask(s: &mut Session, q: &str, storage: bool, seconds: u64) -> Answer {
    set_storage_engine(storage);
    let r = s.execute(
        "dax.evaluate",
        &json!({"query": q, "max_rows": 1_000_000, "timeout_ms": seconds.clamp(1, 600) * 1000}),
    );
    set_storage_engine(true);
    r
}

/// The model of `m`, loaded from its files, saved and opened again.
fn opened(m: &models::Model, dir: &TempDir) -> Session {
    models::write_csv(m, dir, 4).unwrap();
    let pbix = dir.join("unseen.pbix");
    let mut s = Session::new();
    for c in models::build_commands(m, dir, &pbix) {
        let id = c["command"].as_str().unwrap();
        s.execute(id, &c["params"])
            .unwrap_or_else(|e| panic!("{} {id} {}: {e}", m.kind, c["params"]));
    }
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": pbix.display().to_string()}))
        .unwrap();
    s
}

/// What comparing the queries of one model gave.
#[derive(Default)]
struct Compared {
    same: usize,
    /// Queries the general evaluator did not answer.
    left: Vec<String>,
    wrong: Vec<String>,
}

/// The questions composed over a model: what each is made of, and its DAX.
fn composed(m: &models::Model, seed: u64) -> Vec<(String, String)> {
    let g = ground::ground(m).unwrap_or_else(|e| panic!("{}: {e}", m.kind));
    let drawn = compose::draw(m.kind, &g, seed, compose::QUESTIONS);
    let written = drawn.iter().map(|q| {
        let dax = compose::text(q, &g).unwrap_or_else(|e| panic!("{} {q:?}: {e}", m.kind));
        (compose::pieces(q, &g).join("; "), dax)
    });
    let mut all: Vec<(String, String)> = written.collect();
    // what the composer leaves out: medians, several facts, subtotals, lists
    let more = mixed::draw(m.kind, &m.views, seed);
    all.extend(
        more.iter()
            .map(|q| (mixed::pieces(q).join("; "), mixed::text(q, &m.views[0]))),
    );
    all
}

/// Every query of the model of `kind`: the general evaluator's answer, then the storage engine's from
/// cold, from warm and on one thread.
fn compare(kind: &str, seed: u64, rows: u64, seconds: u64) -> Compared {
    let m = models::with_weeks(models::model(kind, seed, rows).unwrap());
    let dir = TempDir::new("unseen");
    let mut s = opened(&m, &dir);
    let mut all = Compared::default();
    let mut asked = asks::queries(m.kind, &m.views, seed);
    // (some of them where the gate runs, all in a run asked for)
    let dated = asks::dated(m.kind, &m.views, seed).into_iter();
    asked.extend(dated.step_by(if rows > 1_000 { 1 } else { 3 }));
    let asked = asked
        .iter()
        .map(|(view, a)| (a.kind.title(), asks::text(a, &m.views[*view])));
    let mut asked: Vec<(&str, String)> = asked.collect();
    // the forms added since, and the first questions of a file
    let added = forms::queries(m.kind, &m.views, seed);
    asked.extend(
        added
            .iter()
            .map(|(view, a)| (a.form.title(), forms::text(a, &m.views[*view]))),
    );
    let openings = forms::openings(m.kind, &m.views, seed);
    asked.extend(
        openings
            .iter()
            .map(|(view, a)| (a.kind.title(), asks::text(a, &m.views[*view]))),
    );
    let mut asked: Vec<(String, String)> = asked.into_iter().map(|(w, q)| (w.to_string(), q)).collect();
    if setting("BICRAFT_UNSEEN_COMPOSED", 0) == 1 {
        asked = composed(&m, seed);
    }
    for (what, q) in asked {
        let title = format!("seed {seed}, {rows} rows, {kind}, {what}");
        let reference = ask(&mut s, &q, false, seconds);
        if let Err(e) = &reference {
            all.left.push(format!("{title}: {e}\n    {q}"));
            continue;
        }
        for way in ["cold", "warm", "one thread"] {
            if way != "warm" {
                s.execute("dax.clear_cache", &json!({})).unwrap();
            }
            bicraft_scan::set_threads((way == "one thread").then_some(1));
            let got = ask(&mut s, &q, true, 600);
            bicraft_scan::set_threads(None);
            if agree(&reference, &got, q.contains("ORDER BY"), EXACT) {
                all.same += 1;
            } else {
                let (want, got) = apart(&reference, &got, EXACT);
                all.wrong.push(format!(
                    "{title}, {way}\n    {q}\n    reference {want}\n    got       {got}"
                ));
            }
        }
    }
    all
}

#[test]
fn unseen_answers_match_the_general_evaluator() {
    let seed = setting("BICRAFT_UNSEEN_SEED", 1);
    let rows = setting("BICRAFT_UNSEEN_ROWS", 300);
    let seconds = setting("BICRAFT_UNSEEN_SECONDS", 600);
    let wanted = usize::try_from(setting("BICRAFT_UNSEEN_MODELS", 2)).unwrap();
    // others for each seed when only some run
    let mut kinds = models::KINDS;
    models::Rng::of(seed, "kinds").shuffle(&mut kinds);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut all = Vec::new();
        while let Some(kind) = kinds
            .get(..wanted)
            .unwrap_or(&kinds)
            .get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        {
            let one = compare(kind, seed, rows, seconds);
            eprintln!("{kind}: {} the same, {} wrong", one.same, one.wrong.len());
            all.push(one);
        }
        all
    };
    let all: Vec<Compared> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..4).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    let same: usize = all.iter().map(|c| c.same).sum();
    let left: Vec<&str> = all.iter().flat_map(|c| &c.left).map(String::as_str).collect();
    let wrong: Vec<&str> = all.iter().flat_map(|c| &c.wrong).map(String::as_str).collect();
    println!(
        "seed {seed}, {rows} rows: {same} answers the same, {} without a reference answer\n  {}",
        left.len(),
        left.join("\n  ")
    );
    assert!(
        wrong.is_empty(),
        "{} wrong answers:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    // the general evaluator answers everything on small data
    assert!(same > 0 && (rows > 1_000 || left.is_empty()), "{left:?}");
}

/// Whatever is composed is a query the engine takes: names, types and contexts, on every kind of model.
#[test]
fn unseen_composed_questions_bind() {
    let seed = setting("BICRAFT_UNSEEN_SEED", 1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut wrong = Vec::new();
        while let Some(kind) = models::KINDS.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let m = models::model(kind, seed, 60).unwrap();
            let dir = TempDir::new("unseen");
            let mut s = opened(&m, &dir);
            for seed in [seed, seed + 1, seed + 2] {
                let asked = composed(&m, seed);
                let more = mixed::draw(m.kind, &m.views, seed).len();
                assert!(more > 0, "{kind}, seed {seed}");
                assert_eq!(asked.len(), compose::QUESTIONS + more, "{kind}, seed {seed}");
                for (what, q) in asked {
                    if let Err(e) = ask(&mut s, &q, true, 60) {
                        wrong.push(format!("{kind}, {what}: {e}\n    {q}"));
                    }
                }
            }
        }
        wrong
    };
    let wrong: Vec<String> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..4).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    assert!(wrong.is_empty(), "{} refused:\n{}", wrong.len(), wrong.join("\n"));
}

/// The rows of a table as its file holds them: texts, an empty one a blank. Two texts equal but for
/// the case of their ASCII letters are one value, as in the model (`TextStorage`): `Thème` and `THÈME` are two.
fn cells(t: &models::Table) -> Vec<Vec<String>> {
    (0..t.rows)
        .map(|k| {
            let mut line = String::new();
            t.write_row(k, &mut line);
            line.to_ascii_lowercase().split(',').map(str::to_string).collect()
        })
        .collect()
}

/// Whether table `t` has the blank member: some row related to it, by a relationship active or not, has a
/// key it does not hold, or is itself under the blank member of its own table.
fn blank_member(m: &models::Model, data: &[Vec<Vec<String>>], t: usize, depth: usize) -> bool {
    m.links.iter().filter(|l| l.to.0 == t && !l.many).any(|l| {
        let keys: HashSet<&str> = data[t].iter().map(|r| r[l.to.1].as_str()).collect();
        let lost = |r: &Vec<String>| r[l.from.1].is_empty() || !keys.contains(r[l.from.1].as_str());
        data[l.from.0].iter().any(lost) || depth < 8 && blank_member(m, data, l.from.0, depth + 1)
    })
}

/// The blank members of every table some other is related to, and the sums by month through each inactive
/// relationship, against the rows of the files: the general evaluator, which the other comparisons
/// trust, cannot be wrong with the storage engine here (G687).
#[test]
fn unseen_blank_members_match_the_rows() {
    let seed = setting("BICRAFT_UNSEEN_SEED", 1);
    let rows = setting("BICRAFT_UNSEEN_ROWS", 300);
    let wanted = usize::try_from(setting("BICRAFT_UNSEEN_MODELS", 2)).unwrap();
    let mut drawn: Vec<models::Model> = models::KINDS
        .iter()
        .map(|k| models::model(k, seed, rows).unwrap())
        .filter(|m| !m.links.is_empty())
        .collect();
    models::Rng::of(seed, "blank members").shuffle(&mut drawn);
    // (those with inactive relationships first)
    drawn.sort_by_key(|m| m.links.iter().all(|l| l.active));
    let mut by_inactive = 0;
    let mut wrong = Vec::new();
    for m in drawn.iter().take(wanted.max(1)) {
        let data: Vec<Vec<Vec<String>>> = m.tables.iter().map(cells).collect();
        let dir = TempDir::new("unseen");
        let mut s = opened(m, &dir);
        let mut check = |q: &str, want: Vec<(String, Vec<Option<f64>>)>| {
            for storage in [false, true] {
                let v = ask(&mut s, q, storage, 600).unwrap_or_else(|e| panic!("{}: {q}: {e}", m.kind));
                let columns = v["results"][0]["columns"].as_array().unwrap();
                let names: Vec<&str> = columns.iter().map(|c| c["name"].as_str().unwrap()).collect();
                let (keys, values): (Vec<&str>, Vec<&str>) = names.iter().partition(|n| !n.starts_with('['));
                let mut got: Vec<(String, Vec<Option<f64>>)> = v["results"][0]["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| {
                        let key = keys.first().map(|k| r[*k].to_string().replace("null", ""));
                        let values = values.iter().map(|n| r[*n].as_f64());
                        (key.unwrap_or_default(), values.collect())
                    })
                    .collect();
                got.sort_by(|a, b| a.0.cmp(&b.0));
                let near = |a: &Option<f64>, b: &Option<f64>| match (a, b) {
                    (Some(a), Some(b)) => (a - b).abs() <= 1e-9 * (1.0 + a.abs()) * rows as f64,
                    _ => a == b,
                };
                let same = got.len() == want.len()
                    && got.iter().zip(&want).all(|(a, b)| {
                        a.0 == b.0 && a.1.len() == b.1.len() && a.1.iter().zip(&b.1).all(|(a, b)| near(a, b))
                    });
                if !same {
                    wrong.push(format!(
                        "seed {seed}, {}, storage {storage}: {q}\n  rows   {want:?}\n  engine {got:?}",
                        m.kind
                    ));
                }
            }
        };
        for (t, table) in m.tables.iter().enumerate() {
            if !m.links.iter().any(|l| l.to.0 == t) {
                continue;
            }
            let blank = blank_member(m, &data, t, 0);
            let name = format!("'{}'", table.name.replace('\'', "''"));
            let more = |n: usize, one: bool| Some((n + usize::from(one)) as f64);
            check(
                &format!(
                    "EVALUATE ROW(\"rows\", COUNTROWS({name}), \"values\", COUNTROWS(VALUES({name})), \
                     \"all\", COUNTROWS(ALL({name})), \"none\", COUNTROWS(ALLNOBLANKROW({name})))"
                ),
                vec![(
                    String::new(),
                    vec![
                        more(data[t].len(), false),
                        more(data[t].len(), blank),
                        more(data[t].len(), blank),
                        more(data[t].len(), false),
                    ],
                )],
            );
            for (i, c) in table.columns.iter().enumerate().take(4) {
                let own: HashSet<&str> = data[t].iter().map(|r| r[i].as_str()).collect();
                let extra = blank && !own.contains("");
                let c = table.field_name(c);
                check(
                    &format!(
                        "EVALUATE ROW(\"values\", COUNTROWS(VALUES({c})), \"all\", COUNTROWS(ALL({c})), \
                         \"distinct\", COUNTROWS(DISTINCT({c})), \"none\", COUNTROWS(ALLNOBLANKROW({c})))"
                    ),
                    vec![(
                        String::new(),
                        vec![
                            more(own.len(), extra),
                            more(own.len(), extra),
                            more(own.len(), false),
                            more(own.len(), false),
                        ],
                    )],
                );
            }
        }
        let column = |(t, c): (usize, usize)| m.tables[t].field_name(&m.tables[t].columns[c]);
        for l in m.links.iter().filter(|l| !l.active) {
            by_inactive += 1;
            let active = m
                .links
                .iter()
                .find(|x| x.active && (x.from.0, x.to) == (l.from.0, l.to));
            let (Some(active), Some(month), Some(x)) = (
                active,
                m.tables[l.to.0]
                    .columns
                    .iter()
                    .position(|c| matches!(c.words, models::Words::YearMonth(_))),
                m.tables[l.from.0]
                    .columns
                    .iter()
                    .position(|c| c.usage == models::Use::Number),
            ) else {
                continue;
            };
            let month_of: HashMap<&str, &str> = data[l.to.0]
                .iter()
                .map(|r| (r[l.to.1].as_str(), r[month].as_str()))
                .collect();
            let mut sums: BTreeMap<String, Vec<Option<f64>>> = BTreeMap::new();
            for r in &data[l.from.0] {
                let Ok(value) = r[x].parse::<f64>() else {
                    continue;
                };
                for (at, key) in [active.from.1, l.from.1].into_iter().enumerate() {
                    let month = month_of.get(r[key].as_str()).copied().unwrap_or("");
                    let cell = &mut sums.entry(month.to_string()).or_insert_with(|| vec![None; 2])[at];
                    *cell = Some(cell.unwrap_or(0.0) + value);
                }
            }
            let sum = format!("SUM({})", column((l.from.0, x)));
            check(
                &format!(
                    "EVALUATE SUMMARIZECOLUMNS({}, \"one\", {sum}, \"other\", CALCULATE({sum}, \
                     USERELATIONSHIP({}, {})))",
                    column((l.to.0, month)),
                    column(l.from),
                    column(l.to)
                ),
                sums.into_iter().collect(),
            );
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(by_inactive > 0, "no inactive relationship drawn");
}
