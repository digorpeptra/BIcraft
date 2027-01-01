//! A file somebody opens the next morning (oracles/open-bench/METHOD.md, "Opened cold"): a new process, the
//! engine's own file out of the page cache, from the opening to the first answer; then the same question
//! again, and the first question that reads other columns. Three first questions for each model, for no one
//! kind favours everybody: a card, a chart by month under a slicer, a list of rows.
//!
//! Each engine has the file its users keep: BIcraft the `.pbix`, DuckDB its database, Polars and DataFusion the
//! Parquet files; DuckDB is asked over the Parquet files too, on a line of its own. The texts are tried on the
//! warm file first and their answers compared; those about as fast as the fastest are asked cold.
//!
//! Role: measure model query (cli)

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use super::unseen::{self, Form, Plan, Question, System, Tried, time_text};
use super::{BICRAFT, SPREAD, evict, json_of, label, mb, spread, warm};
use crate::engine_bench::{median, peak_rss, str_of};
use crate::engine_unseen::sql::Dialect;

/// DuckDB over the Parquet files.
pub const ON_PARQUET: &str = "duckdb-parquet";

/// The lines: a name, whose engine, and what it opens.
const LINES: [(&str, Option<Dialect>, Form); 5] = [
    (BICRAFT, None, Form::File),
    ("duckdb", Some(Dialect::DuckDb), Form::File),
    ("polars", Some(Dialect::Polars), Form::File),
    ("datafusion", Some(Dialect::DataFusion), Form::File),
    (ON_PARQUET, Some(Dialect::DuckDb), Form::Parquet),
];

/// How many times a file is opened for each first question, and the most when the times differ.
const TIMES: (usize, usize) = (2, 3);

/// What is timed after the opening.
const PARTS: [&str; 3] = ["first", "again", "other"];

/// The question asked after question `i` of `n`, which reads other columns: the next one, or the one before the
/// last (a list of rows may show every column of a card).
pub fn after(i: usize, n: usize) -> usize {
    if i + 1 < n { i + 1 } else { n.saturating_sub(2) }
}

/// The files a line opens.
fn files(dir: &Path, of: Option<Dialect>, form: Form) -> Vec<PathBuf> {
    match (of, form) {
        (None, _) => vec![dir.join("bench.pbix")],
        (Some(Dialect::DuckDb), Form::File) => vec![dir.join("bench.duckdb")],
        _ => super::whole::parquet_files(dir),
    }
}

fn start(plan: &Plan, dir: &Path, of: Option<Dialect>, form: Form) -> Result<System, String> {
    match of {
        None => System::own(plan, dir, BICRAFT, form),
        Some(d) => System::rival(plan, dir, d, form),
    }
}

/// Bytes a process read from a disk, not from the page cache.
fn read_bytes(pid: u32) -> Option<f64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/io")).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("read_bytes:"))?;
    line.trim().parse().ok()
}

/// What the disk gives once the page cache is emptied, and what the cache does (`pagecache.py`).
pub fn probe(plan: &Plan) -> Result<Value, String> {
    let mut c = Command::new(&plan.python);
    c.arg(plan.scripts.join("pagecache.py"))
        .arg("probe")
        .arg(&plan.work);
    json_of(c, "pagecache.py probe")
}

/// Takes the files out of the page cache; the bytes of them still in it.
fn emptied(plan: &Plan, files: &[PathBuf]) -> Result<f64, String> {
    files.iter().try_for_each(|f| evict(f))?;
    let mut c = Command::new(&plan.python);
    c.arg(plan.scripts.join("pagecache.py"))
        .arg("resident")
        .args(files);
    Ok(json_of(c, "pagecache.py resident")?["resident"]
        .as_f64()
        .unwrap_or(f64::NAN))
}

/// One opening: the file, question `i`, the same again, then the next one, each with its text.
struct Opening<'a> {
    asked: &'a [Question],
    i: usize,
    text: usize,
    /// The text of the question asked last.
    then: usize,
    cold: bool,
}

impl Opening<'_> {
    fn run(&self, plan: &Plan, dir: &Path, of: Option<Dialect>, form: Form) -> Result<Value, String> {
        let files = files(dir, of, form);
        let left = if self.cold {
            emptied(plan, &files)?
        } else {
            files.iter().try_for_each(|f| warm(f))?;
            0.0
        };
        let (Some(q), Some(other)) = (
            self.asked.get(self.i),
            self.asked.get(after(self.i, self.asked.len())),
        ) else {
            return Err("no such question".into());
        };
        let mut s = start(plan, dir, of, form)?;
        let before = read_bytes(s.pid());
        let opened = match &s {
            System::Own { load_s, .. } => Some(*load_s),
            System::Rival { .. } => s.load_s(),
        };
        let mut said = json!({"opened_s": opened, "left_in_cache": left, "text": self.text});
        for (part, q, text) in [
            ("first", q, self.text),
            ("again", q, self.text),
            ("other", other, self.then),
        ] {
            let one = s.ask(plan, q, text, false)?;
            match one["s"].as_f64() {
                Some(t) => {
                    let opening = if part == "first" {
                        opened.unwrap_or(0.0)
                    } else {
                        0.0
                    };
                    said[part] = json!(opening + t);
                }
                None => {
                    said["failed"][part] = one;
                    if part == "first" {
                        break;
                    }
                }
            }
            if part == "first" {
                // (what the start of the process read is not the file's; the opening is counted)
                said["read_mb"] = json!(read_bytes(s.pid()).map(|b| b / f64::from(1u32 << 20)));
                said["read_before_mb"] = json!(before.map(|b| b / f64::from(1u32 << 20)));
            }
        }
        said["peak_mb"] = json!(peak_rss(s.pid()).map(mb));
        s.close();
        Ok(said)
    }
}

/// The runs of one line and one question: for each part the runs of the text with the least median first
/// answer.
fn summed(runs: &[Value]) -> Value {
    let mut texts: Vec<u64> = runs.iter().filter_map(|r| r["text"].as_u64()).collect();
    texts.sort_unstable();
    texts.dedup();
    let of = |text: u64, part: &str| -> Vec<f64> {
        let some = runs.iter().filter(|r| r["text"].as_u64() == Some(text));
        some.filter_map(|r| r[part].as_f64()).collect()
    };
    let failed = |text: &u64| {
        let some = runs.iter().filter(|r| r["text"].as_u64() == Some(*text));
        some.map(|r| &r["failed"]["first"])
            .find(|f| !f.is_null())
            .cloned()
    };
    let right = texts.iter().filter(|t| failed(t).is_none());
    let best = right
        .filter_map(|t| Some((*t, median(&of(*t, "first"))?)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((text, _)) = best else {
        return texts
            .first()
            .and_then(failed)
            .unwrap_or_else(|| json!({"error": "not run"}));
    };
    let mut said = json!({"text": text});
    for part in PARTS {
        let runs = of(text, part);
        said[part] = json!({"runs_s": runs, "median_s": median(&runs)});
    }
    let own = || runs.iter().filter(|r| r["text"].as_u64() == Some(text));
    let most = |k: &str| own().filter_map(|r| r[k].as_f64()).fold(0.0, f64::max);
    let least = |k: &str| own().filter_map(|r| r[k].as_f64()).fold(f64::INFINITY, f64::min);
    said["peak_mb"] = json!(most("peak_mb"));
    said["read_mb"] = json!(least("read_mb"));
    said["left_in_cache"] = json!(most("left_in_cache"));
    said["opened_s"] = json!(median(
        &own().filter_map(|r| r["opened_s"].as_f64()).collect::<Vec<f64>>()
    ));
    for part in ["again", "other"] {
        if let Some(f) = own().map(|r| &r["failed"][part]).find(|f| !f.is_null()) {
            said[part] = f.clone();
        }
    }
    said
}

/// Whether the first answers of a line are settled: every text's runs are alike.
fn settled(runs: &[Value]) -> bool {
    let first = &summed(runs)["first"];
    spread(first).is_none_or(|s| s <= SPREAD)
}

/// The three first questions of a model, of every line whose file is there, cold; and the first of them on
/// the warm file, for the line of [`super::whole`] that says what an own file is worth.
pub fn measure(
    plan: &Plan,
    dir: &Path,
    asked: &[Question],
    turn: usize,
    made: impl Fn(&str) -> bool,
) -> Result<Value, String> {
    let wanted = |(_, of, _): &&(&str, Option<Dialect>, Form)| of.is_none_or(|d| plan.rivals.contains(&d));
    let lines: Vec<(&str, Option<Dialect>, Form)> = LINES
        .iter()
        .filter(wanted)
        .filter(|(n, ..)| made(n))
        .copied()
        .collect();
    let mut out: Vec<Value> = asked.iter().map(|_| json!({})).collect();

    // the texts, on the warm files; DuckDB's process settles the answers cut at other rows
    let mut chosen: Vec<Vec<Vec<usize>>> = Vec::new();
    let mut own: Vec<Option<Value>> = asked.iter().map(|_| None).collect();
    let mut duck: Option<System> = None;
    for (name, of, form) in &lines {
        let mut s = match start(plan, dir, *of, *form) {
            Ok(s) => s,
            Err(e) => {
                for o in &mut out {
                    o[*name]["error"] = json!(e);
                }
                chosen.push(asked.iter().map(|_| Vec::new()).collect());
                continue;
            }
        };
        let mut texts = Vec::new();
        for ((q, o), own) in asked.iter().zip(&mut out).zip(&mut own) {
            let mut tried = Vec::new();
            for form in 0..q.forms(&s) {
                let first = s.ask(plan, q, form, true)?;
                let second = if first["s"].is_null() {
                    first.clone()
                } else {
                    s.ask(plan, q, form, false)?
                };
                let verdict = match (own.as_ref(), first.get("rows"), of) {
                    (Some(own), Some(rows), Some(d)) => {
                        // (its own process can settle its own answer)
                        let by = if *d == Dialect::DuckDb {
                            Some(&mut s)
                        } else {
                            duck.as_mut()
                        };
                        Some(plan.verdict(q, own, rows, by)?)
                    }
                    _ => None,
                };
                tried.push(Tried {
                    form,
                    seconds: second["s"].as_f64().unwrap_or(f64::INFINITY),
                    first,
                    peak_mb: None,
                    verdict,
                });
            }
            if of.is_none() {
                *own = tried.first().and_then(|t| t.first.get("rows").cloned());
            }
            texts.push(unseen::best_forms(
                q,
                name,
                tried.iter_mut().collect(),
                own.as_ref(),
                o,
            )?);
        }
        chosen.push(texts);
        if *name == "duckdb" {
            duck = Some(s);
        } else {
            s.close();
        }
    }
    // (a process that maps its file keeps it in the page cache)
    duck.into_iter().for_each(System::close);

    let mut warmed = json!({});
    for (i, o) in out.iter_mut().enumerate() {
        let mut runs: Vec<Vec<Value>> = lines.iter().map(|_| Vec::new()).collect();
        for round in 0..TIMES.1 {
            if round >= TIMES.0 && runs.iter().all(|r| settled(r)) {
                break;
            }
            for step in 0..lines.len() {
                let at = (turn + i + round + step) % lines.len();
                let (Some((_, of, form)), Some(texts), Some(runs)) =
                    (lines.get(at), chosen.get(at), runs.get_mut(at))
                else {
                    continue;
                };
                let of_question = |i: usize| texts.get(i).cloned().unwrap_or_default();
                let then = of_question(after(i, asked.len())).first().copied().unwrap_or(0);
                for text in of_question(i) {
                    let opening = Opening {
                        asked,
                        i,
                        text,
                        then,
                        cold: true,
                    };
                    runs.push(
                        opening
                            .run(plan, dir, *of, *form)
                            .unwrap_or_else(|e| json!({"text": text, "failed": {"first": {"error": e}}})),
                    );
                }
            }
        }
        for ((name, of, form), runs) in lines.iter().zip(&runs) {
            if runs.is_empty() {
                continue;
            }
            let said = summed(runs);
            if i == 0 && *name != ON_PARQUET {
                let text = said["text"].as_u64().and_then(|t| usize::try_from(t).ok());
                warmed[*name] = super::whole::settled(|| {
                    let opening = Opening {
                        asked,
                        i,
                        text: text.unwrap_or(0),
                        then: 0,
                        cold: false,
                    };
                    let one = opening.run(plan, dir, *of, *form)?;
                    let s = one["first"].as_f64().ok_or_else(|| one.to_string())?;
                    Ok(json!({"s": s, "peak_mb": one["peak_mb"]}))
                });
            }
            for (k, v) in said.as_object().into_iter().flatten() {
                o[*name][k] = v.clone();
            }
        }
    }
    let queries: Vec<Value> = asked
        .iter()
        .zip(&out)
        .enumerate()
        .map(|(i, (q, systems))| {
            let then = asked.get(after(i, asked.len())).map(|q| &q.id);
            json!({"id": q.id, "kind": q.kind, "dax": q.dax, "then": then, "systems": systems})
        })
        .collect();
    Ok(json!({"queries": queries, "warm": warmed}))
}

/// The time of a line in one part of a cold question; none when it failed there, `Err` when its answer is another
/// one or it was not asked.
pub fn time_of(systems: &Value, name: &str, part: &str) -> Result<Option<f64>, String> {
    let v = &systems[name];
    if v.is_null() {
        return Err("not asked".into());
    }
    if v["answer"].as_str() == Some("different") {
        return Err("another answer".into());
    }
    let failed = |v: &Value| v.get("error").is_some() || v.get("over_s").is_some();
    if failed(v) || failed(&v[part]) {
        return Ok(None);
    }
    v[part]["median_s"].as_f64().map(Some).ok_or("no time".into())
}

/// The cold questions of the sets, by what they ask: the first answer, the same again, the first of other
/// columns; then what was read from the disk, and what the page cache still held.
pub fn table<'a>(
    md: &mut String,
    sets: impl Iterator<Item = (&'a str, &'a [Value])>,
    probe: &Value,
    limit: f64,
) {
    let names: Vec<&str> = LINES.iter().map(|l| l.0).collect();
    let titles: Vec<String> = names
        .iter()
        .map(|n| match *n {
            ON_PARQUET => "DuckDB on Parquet".into(),
            n => label(n).to_string(),
        })
        .collect();
    let _ = writeln!(
        md,
        "Opened cold: a new process, its file out of the page cache. Sums over the models, in no total.\n\n\
         | Set | First asked | Time of | {} |\n|---|---|---|{}",
        titles.join(" | "),
        "---:|".repeat(names.len())
    );
    let mut notes = String::new();
    for (set, models) in sets {
        let asked = |i: usize| models.iter().filter_map(move |m| m["cold"]["queries"].get(i));
        for (i, what) in ["a card", "a chart under a slicer", "a list of rows"]
            .into_iter()
            .enumerate()
        {
            if asked(i).next().is_none() {
                continue;
            }
            for (part, title) in PARTS.into_iter().zip([
                "opening and first answer",
                "the same again",
                "the first of other columns",
            ]) {
                // (a file opened for one question alone is asked no other)
                if part == "other" && asked(1).next().is_none() {
                    continue;
                }
                let mut sums = vec![(0.0, 0usize); names.len()];
                for q in asked(i) {
                    let times: Result<Vec<Option<f64>>, String> =
                        names.iter().map(|n| time_of(&q["systems"], n, part)).collect();
                    match times {
                        Ok(times) => {
                            for ((s, lost), t) in sums.iter_mut().zip(times) {
                                *s += t.unwrap_or(limit);
                                *lost += usize::from(t.is_none());
                            }
                        }
                        Err(e) if part == "first" => {
                            let _ =
                                writeln!(notes, "- {set} {}: in no line, for nobody: {e}.", str_of(q, "id"));
                        }
                        Err(_) => {}
                    }
                }
                let cells = sums.iter().map(|(s, lost)| match lost {
                    0 => time_text(*s),
                    _ => format!("{} ({lost} at {limit:.0} s)", time_text(*s)),
                });
                let _ = writeln!(
                    md,
                    "| {set} | {what} | {title} | {} |",
                    cells.collect::<Vec<_>>().join(" | ")
                );
            }
        }
        let every = || (0..3).flat_map(asked);
        let sum = |n: &str| -> f64 {
            let all = every().filter_map(|q| q["systems"][n]["read_mb"].as_f64());
            all.sum()
        };
        let read: Vec<String> = names.iter().map(|n| format!("{:.0} MB", sum(n))).collect();
        let _ = writeln!(
            md,
            "| {set} | all three | read from the disk to the first answer | {} |",
            read.join(" | ")
        );
        let left = every().flat_map(|q| {
            let of = |n: &&str| q["systems"][*n]["left_in_cache"].as_f64();
            names.iter().filter_map(of).collect::<Vec<f64>>()
        });
        let _ = writeln!(
            notes,
            "- {set}: bytes of a file still in the page cache after it was emptied, at most: {:.0}.",
            left.fold(0.0, f64::max)
        );
    }
    let _ = writeln!(
        md,
        "\nThe disk of this machine: {} MB/s out of the page cache, {} MB/s from it. The host of a virtual machine may keep the file \
         in its own memory, which nothing here empties: the first figure is what a user of this machine has, not what a bare disk gives.\n\n{notes}",
        probe["emptied_mb_s"], probe["cached_mb_s"]
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: u64, first: f64) -> Value {
        json!({"text": text, "opened_s": 0.1, "first": first, "again": first * 2.0, "other": first / 2.0,
            "peak_mb": 100.0, "read_mb": 5.0, "left_in_cache": 0.0})
    }

    /// The text with the least median first answer counts, with its own second time; two runs that differ are
    /// not settled.
    #[test]
    fn the_text_with_the_least_first_answer_counts() {
        let runs = [run(0, 2.0), run(1, 1.0), run(0, 0.9), run(1, 1.05)];
        let said = summed(&runs);
        assert_eq!(said["text"], 1);
        assert_eq!(said["first"]["runs_s"], json!([1.0, 1.05]));
        assert_eq!(said["again"]["runs_s"], json!([2.0, 2.1]));
        assert!(settled(&runs));
        assert!(!settled(&[run(0, 1.0), run(0, 2.0)]));
    }

    /// A first question refused is the limit for that line, whatever its other text did; an answer that differs
    /// is nobody's time.
    #[test]
    fn a_first_question_refused_counts_the_limit() {
        let failed = json!({"text": 0, "failed": {"first": {"over_s": 30.0}}});
        let systems = json!({"bicraft": summed(&[failed.clone(), failed.clone()]), "duckdb": summed(&[failed, run(1, 1.0)])});
        assert_eq!(time_of(&systems, "bicraft", "first"), Ok(None));
        assert_eq!(time_of(&systems, "duckdb", "first"), Ok(Some(1.0)));
        let mut other = systems.clone();
        other["duckdb"]["answer"] = json!("different");
        assert!(time_of(&other, "duckdb", "first").is_err());
        assert!(time_of(&systems, "polars", "first").is_err());
    }

    /// With one question for each file, no line says a time of other columns: there is none.
    #[test]
    fn a_file_opened_for_one_question_has_no_time_of_other_columns() {
        let said = summed(&[run(0, 1.0)]);
        let names = LINES.map(|l| (l.0.to_string(), said.clone()));
        let q = json!({"id": "k O1", "systems": Value::Object(names.into_iter().collect())});
        let written = |questions: Value| {
            let models = [json!({"cold": {"queries": questions}})];
            let mut md = String::new();
            table(
                &mut md,
                std::iter::once(("s", models.as_slice())),
                &json!({}),
                30.0,
            );
            md
        };
        let (one, three) = (written(json!([q])), written(json!([q, q, q])));
        assert!(
            one.contains("the same again") && !one.contains("the first of other columns"),
            "{one}"
        );
        assert!(three.contains("the first of other columns"), "{three}");
    }
}
