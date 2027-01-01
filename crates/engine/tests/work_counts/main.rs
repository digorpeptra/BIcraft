//! What a question costs the DAX evaluator, counted and compared with a reviewed file
//! (`docs/dev/checks.md`, "The engine's work, counted"): a change that makes the engine slower is seen
//! before it is merged, on machines too busy to time anything.
//!
//! `counts.txt` holds some sixty questions, over the sales star of the engine bench and three models drawn from a seed (`xtask/src/engine_unseen/models.rs`), with the scans, passes over a column, blocks
//! and values read, rows scanned, steps of the evaluator, rows it took one by one and bytes allocated of
//! each. More than a tenth over one of them fails; `cargo xtask work-counts --accept` writes the new counts, for a
//! reviewer to read.
//!
//! Each question is asked twice with the caches emptied before: the first answer reads what is kept with
//! a column whatever the caches, and tells the requests made to the column store; the second one is
//! counted. The scans run on the thread that asks: the counts are those of a machine of any number of
//! processors. Each is then asked by several threads, which read no more values than one does: what two of
//! them read twice is seen. What the files cost, loaded, saved, opened and refreshed, is counted by `files.rs`.
//!
//! A binary of its own: `allocation-counter` puts its allocator in place of the system's.

/// The file of the counts.
fn counts() -> String {
    format!(
        "{}/../engine/tests/work_counts/counts.txt",
        env!("CARGO_MANIFEST_DIR")
    )
}

#[path = "../../../../xtask/src/engine_unseen/asks.rs"]
#[allow(dead_code)]
mod asks;
mod files;
mod held;
#[path = "../../../../xtask/src/engine_unseen/models.rs"]
#[allow(dead_code)]
mod models;
mod report_steps;
mod star;
#[path = "../../../../testsupport/tempdir.rs"]
mod tempdir;

use std::fmt::Write as _;

use bicraft_engine::Session;
use serde_json::{Value, json};

use tempdir::TempDir;

/// Rows the general evaluator may take one by one, the groups of a small answer, before a question is no
/// longer one a fast path answers.
const ONE_BY_ONE: u64 = 512;

/// What is counted, and how much over it is no matter: a tenth of a few blocks says nothing.
const COUNTED: [(&str, u64); 8] = [
    ("scans", 0),
    ("passes", 1),
    ("blocks", 4),
    ("values", 4_096),
    ("rows", 4_096),
    ("steps", 4_096),
    ("one_by_one", ONE_BY_ONE),
    ("bytes", 32_768),
];

type Counts = [u64; COUNTED.len()];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cost {
    /// What answers: `fast`, or `general`, the evaluator row by row ([`ONE_BY_ONE`]).
    path: String,
    counts: Counts,
}

#[derive(Debug, Clone)]
struct Question {
    name: String,
    dax: String,
    /// `None`: written in the file and never counted.
    cost: Option<Cost>,
}

#[derive(Debug, Clone)]
struct Model {
    /// `star`, or a kind of the drawn models and its seed.
    kind: String,
    seed: u64,
    rows: u64,
    questions: Vec<Question>,
}

impl Model {
    fn title(&self) -> String {
        format!("== {} seed {} rows {}", self.kind, self.seed, self.rows)
    }
}

impl std::fmt::Display for Cost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.path)?;
        for ((what, _), n) in COUNTED.iter().zip(self.counts) {
            write!(f, " {what} {n}")?;
        }
        Ok(())
    }
}

/// The models and questions of the file: `== kind seed N rows N`, then for each question a line
/// `name: path scans N …` and its DAX below, indented. The lines before the first model are for the
/// reader.
fn parsed(text: &str) -> (String, Vec<Model>) {
    let at = text.find("\n== ").map_or(0, |i| i + 1);
    let mut models: Vec<Model> = Vec::new();
    for line in text[at..].lines().filter(|l| !l.trim().is_empty()) {
        let bad = || panic!("counts.txt: {line}");
        if let Some(title) = line.strip_prefix("== ") {
            let [kind, "seed", seed, "rows", rows] = title.split(' ').collect::<Vec<_>>()[..] else {
                bad()
            };
            models.push(Model {
                kind: kind.into(),
                seed: seed.parse().unwrap_or_else(|_| bad()),
                rows: rows.parse().unwrap_or_else(|_| bad()),
                questions: Vec::new(),
            });
            continue;
        }
        let questions = &mut models.last_mut().unwrap_or_else(|| bad()).questions;
        if let Some(dax) = line.strip_prefix("    ") {
            questions.last_mut().unwrap_or_else(|| bad()).dax = dax.into();
            continue;
        }
        let (name, cost) = line.split_once(':').unwrap_or_else(|| bad());
        let words: Vec<&str> = cost.split_whitespace().collect();
        let cost = words.split_first().map(|(path, counts)| Cost {
            path: (*path).into(),
            counts: std::array::from_fn(|i| {
                let [what, n] = counts.chunks(2).nth(i).unwrap_or_default() else {
                    bad()
                };
                assert_eq!(*what, COUNTED[i].0, "counts.txt: {line}");
                n.parse().unwrap_or_else(|_| bad())
            }),
        });
        questions.push(Question {
            name: name.into(),
            dax: String::new(),
            cost,
        });
    }
    (text[..at].into(), models)
}

fn written(head: &str, models: &[Model]) -> String {
    let mut out = head.trim_end().to_string() + "\n";
    for m in models {
        writeln!(out, "\n{}\n", m.title()).unwrap();
        for q in &m.questions {
            match &q.cost {
                Some(cost) => writeln!(out, "{}: {cost}", q.name),
                None => writeln!(out, "{}:", q.name),
            }
            .unwrap();
            writeln!(out, "    {}", q.dax).unwrap();
        }
    }
    out
}

/// The model written as CSV files, loaded, saved and opened again, as a report is.
fn opened(m: &Model) -> (Session, TempDir) {
    let dir = TempDir::new("work-counts");
    let pbix = dir.join("model.pbix");
    let commands = if m.kind == "star" {
        star::build(m.rows, &dir, &pbix)
    } else {
        let drawn = models::model(&m.kind, m.seed, m.rows).unwrap_or_else(|| panic!("{}", m.title()));
        models::write_csv(&drawn, &dir, 1).unwrap();
        models::build_commands(&drawn, &dir, &pbix)
    };
    let run = |s: &mut Session, id: &str, p: &Value| {
        s.execute(id, p)
            .unwrap_or_else(|e| panic!("{}: {id} {p}: {e}", m.title()))
    };
    let mut s = Session::new();
    for c in commands {
        run(&mut s, c["command"].as_str().unwrap(), &c["params"]);
    }
    let mut s = Session::new();
    run(&mut s, "file.open", &json!({"path": pbix.display().to_string()}));
    (s, dir)
}

fn asked(dax: &str, detail: bool) -> Value {
    json!({"query": dax, "detail": detail, "timeout_ms": 600_000, "as_of": "2025-06-30T12:00:00",
        "utc_offset_minutes": 0})
}

/// The question answered from cold caches, what `cargo xtask work-counts --instructions` counts: it finds
/// this function by its name.
#[inline(never)]
fn answered_and_counted(s: &mut Session, p: &Value) -> Result<Value, String> {
    s.execute("dax.evaluate", p).map_err(|e| e.to_string())
}

fn cost_of(s: &mut Session, q: &Question) -> Cost {
    let clear = |s: &mut Session| {
        s.execute("dax.clear_cache", &json!({})).unwrap();
    };
    clear(s);
    let first = s
        .execute("dax.evaluate", &asked(&q.dax, true))
        .unwrap_or_else(|e| panic!("{}: {e}\n{}", q.name, q.dax));
    let p = asked(&q.dax, false);
    clear(s);
    bicraft_scan::count::take();
    let mut answer = Err(String::new());
    let bytes = allocation_counter::measure(|| answer = answered_and_counted(s, &p)).bytes_total;
    let read = bicraft_scan::count::take();
    let answer = answer.unwrap_or_else(|e| panic!("{}: {e}\n{}", q.name, q.dax));
    assert_eq!(answer["results"], first["results"], "{}", q.name);
    let detail = &first["detail"];
    let number = |k: &str| detail[k].as_u64().unwrap_or_else(|| panic!("{k}: {detail}"));
    let one_by_one = number("rows_one_by_one");
    let fast = one_by_one <= ONE_BY_ONE;
    Cost {
        path: if fast { "fast" } else { "general" }.into(),
        counts: [
            read.scans,
            read.passes,
            read.blocks,
            read.values,
            number("rows_scanned"),
            number("work_units"),
            one_by_one,
            bytes,
        ],
    }
}

/// Every question of `m` with what it costs now, and its session.
fn counted(m: &Model) -> (Vec<Cost>, Session, TempDir) {
    let (mut s, dir) = opened(m);
    bicraft_scan::set_threads(Some(1));
    let all = m.questions.iter().map(|q| cost_of(&mut s, q)).collect();
    (all, s, dir)
}

/// Threads that share the work of a question, whatever the machine has.
const SEVERAL: usize = 4;

/// The questions that read over a tenth more values when several threads share them than `alone`, in words.
fn read_twice(m: &Model, alone: &[Cost], s: &mut Session) -> Vec<String> {
    let mut all = Vec::new();
    let (at, slack) = COUNTED
        .iter()
        .enumerate()
        .find(|(_, c)| c.0 == "values")
        .map(|(i, c)| (i, c.1))
        .unwrap();
    for (q, alone) in m.questions.iter().zip(alone) {
        let values = |s: &mut Session| {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            bicraft_scan::count::take();
            s.execute("dax.evaluate", &asked(&q.dax, false))
                .unwrap_or_else(|e| panic!("{}: {e}\n{}", q.name, q.dax));
            bicraft_scan::count::take().values
        };
        let now = values(s);
        if over(alone.counts[at], now, slack) {
            let (alone, name) = (alone.counts[at], &q.name);
            all.push(format!(
                "{}, {name}: {alone} values read by one thread, {now} by {SEVERAL}",
                m.title()
            ));
        }
    }
    all
}

/// More than a tenth over `was`, and more than `slack`.
fn over(was: u64, now: u64, slack: u64) -> bool {
    now > was.saturating_add((was / 10).max(slack))
}

/// What of `now` costs more than `was`, in words.
fn costs_more(was: &Cost, now: &Cost) -> Vec<String> {
    let mut all = Vec::new();
    if was.path == "fast" && now.path != "fast" {
        all.push("answered by the general evaluator, by a fast path before".into());
    }
    for (((what, slack), was), now) in COUNTED.iter().zip(was.counts).zip(now.counts) {
        if over(was, now, *slack) {
            let times = now as f64 / was.max(1) as f64;
            all.push(format!("{what}: {was} before, {now} after ({times:.1} times)"));
        }
    }
    all
}

#[test]
fn no_question_costs_a_tenth_more_than_the_reviewed_counts() {
    let text = std::fs::read_to_string(counts()).unwrap();
    let (head, mut models) = parsed(&text);
    let mode = std::env::var("BICRAFT_WORK_COUNTS").unwrap_or_default();
    if mode == "instructions" {
        // One question after the other, counted from outside (`cargo xtask work-counts`), on a stack the
        // engine need not leave for a larger one: callgrind takes that for the function's end.
        std::thread::scope(|s| {
            let all = || models.iter().for_each(|m| drop(counted(m)));
            let t = std::thread::Builder::new().stack_size(64 << 20);
            t.spawn_scoped(s, all).unwrap().join().unwrap();
        });
        return;
    }
    let mut now: Vec<(Vec<Cost>, Session, TempDir)> = std::thread::scope(|s| {
        let all: Vec<_> = models.iter().map(|m| s.spawn(|| counted(m))).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    bicraft_scan::set_threads(Some(SEVERAL));
    let twice = models.iter().zip(&mut now);
    let twice: Vec<String> = twice
        .flat_map(|(m, (alone, s, _))| read_twice(m, alone, s))
        .collect();
    bicraft_scan::set_threads(Some(1));
    assert!(
        twice.is_empty(),
        "several threads do work twice:\n{}",
        twice.join("\n")
    );
    let now = now.into_iter().map(|(costs, ..)| costs);
    let (mut red, mut less) = (Vec::new(), 0usize);
    for (m, now) in models.iter_mut().zip(now) {
        let title = m.title();
        for (q, now) in m.questions.iter_mut().zip(now) {
            let more = match &q.cost {
                Some(was) => {
                    less += usize::from(!costs_more(&now, was).is_empty());
                    costs_more(was, &now)
                }
                None => vec!["never counted".into()],
            };
            if !more.is_empty() {
                red.push(format!(
                    "{title}, {}\n    {}\n    {}",
                    q.name,
                    q.dax,
                    more.join("\n    ")
                ));
            }
            q.cost = Some(now);
        }
    }
    if mode == "accept" {
        std::fs::write(counts(), written(&head, &models)).unwrap();
        return;
    }
    if less > 0 {
        println!("{less} questions cost less than the file says: cargo xtask work-counts --accept");
    }
    assert!(
        red.is_empty(),
        "{} questions cost the engine over a tenth more than {} \
         says:\n\n{}\n\nIf the change is worth it, `cargo xtask work-counts --accept` writes the new counts; \
         say why in the commit.",
        red.len(),
        counts(),
        red.join("\n\n")
    );
}
