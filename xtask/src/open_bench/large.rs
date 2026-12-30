//! `cargo xtask open-bench set --rows 100000000`: what a set of a hundred million rows needs that a smaller one does
//! not (oracles/open-bench/METHOD.md, "100 million rows"): its files are written by pieces, and an engine
//! that asks for more memory than there is ends alone. `open-bench grown` says how much longer everything takes
//! than at a smaller size.
//!
//! Role: measure model memory (cli)

use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

use super::grand::{self, ENGINES, time_of};
use super::unseen::{LEVEL, Plan, time_text};
use super::{label, threads};
use crate::engine_bench::{str_of, write};
use crate::engine_unseen::{drop_csv, models, sql};

/// The rows from which a set is a large one.
const ROWS: u64 = 40_000_000;

/// The rounds of an engine that goes alone on a large set, and those where the trials put two engines near.
pub const ROUNDS: (usize, usize) = (2, 3);

pub fn is(rows: u64) -> bool {
    rows >= ROWS
}

/// The processes started from now on are the first ones the system ends when its memory is over: an
/// engine that asks for too much ends alone, and its question counts as one it did not answer.
pub fn end_alone() -> Result<(), String> {
    let path = "/proc/self/oom_score_adj";
    std::fs::write(path, "700").map_err(|e| format!("{path}: {e}"))
}

/// The Parquet files of a model, a few parts of a table as CSV on the disk at a time.
pub fn files(plan: &Plan, m: &models::Model, dir: &Path) -> Result<(), String> {
    write(&dir.join("tables.json"), &sql::tables(m).to_string())?;
    // (what a run that was stopped left)
    drop_csv(dir)?;
    let jobs = m.tables.iter().enumerate();
    let jobs: Vec<_> = jobs
        .flat_map(|(i, t)| (0..t.parts()).map(move |p| (t, p, models::part_file(dir, i, p))))
        .collect();
    let mut c = Command::new(&plan.python);
    c.arg(plan.scripts.join("large.py")).arg("prepare").arg(dir);
    let c = c.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut reader = c.spawn().map_err(|e| format!("large.py: {e}"))?;
    let mut tell = reader.stdin.take().ok_or("large.py: no input")?;
    let mut said = BufReader::new(reader.stdout.take().ok_or("large.py: no output")?).lines();
    let some = threads().max(1);
    let written = |jobs: &[(&models::Table, u64, std::path::PathBuf)]| -> Result<(), String> {
        std::thread::scope(|s| {
            let one = |(t, part, path): &(&models::Table, u64, std::path::PathBuf)| {
                models::write_part(t, *part, path).map_err(|e| format!("{}: {e}", path.display()))
            };
            let all: Vec<_> = jobs.iter().map(|j| s.spawn(move || one(j))).collect();
            all.into_iter().try_for_each(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("a thread writing the data stopped".into()))
            })
        })
    };
    let mut read = |jobs: &[(&models::Table, u64, std::path::PathBuf)]| -> Result<(), String> {
        for (_, _, path) in jobs {
            writeln!(tell, "written")
                .and_then(|()| tell.flush())
                .map_err(|e| format!("large.py: {e}"))?;
            let line = said.next().ok_or("large.py ended")?.map_err(|e| e.to_string())?;
            if line != "read" {
                return Err(format!("large.py: {line}"));
            }
            std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    };
    // some parts are written while the ones before them are read
    let chunks: Vec<_> = jobs.chunks(some).collect();
    let made = (|| {
        written(chunks.first().ok_or("a model without a table")?)?;
        for (i, chunk) in chunks.iter().enumerate() {
            let next = chunks.get(i + 1).copied().unwrap_or(&[]);
            std::thread::scope(|s| {
                let writer = s.spawn(|| written(next));
                let read = read(chunk);
                let written = writer
                    .join()
                    .unwrap_or_else(|_| Err("a thread writing the data stopped".into()));
                read.and(written)
            })?;
        }
        Ok(())
    })();
    drop(tell);
    let ended = reader.wait().map_err(|e| format!("large.py: {e}"))?;
    drop_csv(dir)?;
    made.and(if ended.success() {
        Ok(())
    } else {
        Err(format!("large.py: {ended}"))
    })
}

// ---------------------------------------------------------------------------------------------
// growth
// ---------------------------------------------------------------------------------------------

/// What an engine took for a model at two sizes, the questions it answered at both.
#[derive(Debug, Default, PartialEq)]
struct Grown {
    seconds: (f64, f64),
    asked: usize,
    /// Those whose time grew more than the rows, past what is called level.
    faster: usize,
    /// Those it answers at the smaller size and not at the larger one.
    lost: usize,
}

fn grown(small: &Value, large: &Value, engine: &str, rows: f64) -> Grown {
    let mut g = Grown::default();
    let queries = |m: &Value| m["queries"].as_array().cloned().unwrap_or_default();
    // (the two sizes draw the same questions of the same model, their constants apart)
    for (a, b) in queries(small).iter().zip(&queries(large)) {
        if str_of(a, "id") != str_of(b, "id") || str_of(a, "kind") != str_of(b, "kind") {
            continue;
        }
        let Ok(Some(before)) = time_of(&a["systems"], engine) else {
            continue;
        };
        match time_of(&b["systems"], engine) {
            Ok(Some(after)) => {
                g.asked += 1;
                g.seconds.0 += before;
                g.seconds.1 += after;
                g.faster += usize::from(after > before * rows * LEVEL);
            }
            Ok(None) => g.lost += 1,
            Err(_) => {}
        }
    }
    g
}

/// The seed and the rows in the name of a drawn set. The older questions are the first of a set that has them
/// all: the two compare. The added ones alone are another set.
fn size_of(name: &str) -> Result<(String, f64), String> {
    let (bare, new) = match name.strip_suffix("-new") {
        Some(bare) => (bare, " (the added questions)"),
        None => (name.strip_suffix("-older").unwrap_or(name), ""),
    };
    let (seed, rows) = bare
        .rsplit_once('-')
        .ok_or_else(|| format!("{name}: not a drawn set"))?;
    let rows = rows.parse().map_err(|e| format!("{name}: {e}"))?;
    Ok((format!("{seed}{new}"), rows))
}

/// The table of two sizes of one seed, from their folders of results.
pub fn report(small: &str, large: &str) -> Result<String, String> {
    let read = |dir: &str| grand::read_set(Path::new(dir), true);
    let (a, b) = (read(small)?, read(large)?);
    let ((seed, from), (other, to)) = (size_of(&a.name)?, size_of(&b.name)?);
    if seed != other || from >= to {
        return Err(format!(
            "{} and {}: one seed, the smaller size first",
            a.name, b.name
        ));
    }
    let rows = to / from;
    let mut md = format!(
        "Seed {seed}, from {:.0} M to {:.0} M rows (×{rows:.0}); questions answered at both sizes.\n\n\
         | Model | Engine | Loading | grew | Questions | seconds | grew | past ×{:.0} | lost | Peak loading | Peak answering |\n|---|---|{}\n",
        from / 1e6,
        to / 1e6,
        rows * LEVEL,
        "---:|".repeat(9)
    );
    for m in &b.models {
        let kind = str_of(m, "kind");
        let Some(before) = a.models.iter().find(|x| str_of(x, "kind") == kind) else {
            continue;
        };
        if let Some(why) = grand::unlike(&before["about"], &m["about"]) {
            return Err(format!("{kind}: the two sizes do not compare: {why}"));
        }
        for n in ENGINES {
            let g = grown(before, m, n, rows);
            let load = |m: &Value| m["loading"][n]["median_s"].as_f64();
            let times = |a: Option<f64>, b: Option<f64>| match (a, b) {
                (Some(a), Some(b)) => (
                    format!("{} → {}", time_text(a), time_text(b)),
                    format!("×{:.1}", b / a),
                ),
                (Some(a), None) => (format!("{} → not loaded", time_text(a)), "–".into()),
                _ => ("–".into(), "–".into()),
            };
            let (loading, loads) = times(load(before), load(m));
            let some = g.asked > 0;
            let (asked, asks) = times(some.then_some(g.seconds.0), some.then_some(g.seconds.1));
            let peak = |of: &dyn Fn(&Value) -> Option<f64>| {
                let gb = |m| of(m).map_or("–".into(), |p| format!("{:.2}", p / 1024.0));
                format!("{} → {} GB", gb(before), gb(m))
            };
            let _ = writeln!(
                md,
                "| {kind} | {} | {loading} | {loads} | {} | {asked} | {asks} | {} | {} | {} | {} |",
                label(n),
                g.asked,
                g.faster,
                g.lost,
                peak(&|m| m["loading"][n]["peak_mb"].as_f64()),
                peak(&|m| m["answering_peak_mb"][n].as_f64()),
            );
        }
    }
    Ok(md)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Ten times the rows: a question that takes eight times longer did not grow faster than they did, one that
    /// takes twenty times did, and one no longer answered is in no sum.
    #[test]
    fn a_time_is_said_to_grow_past_the_rows_only_when_it_does() {
        let model = |times: [Value; 4]| {
            let all = times.into_iter().enumerate();
            let queries =
                all.map(|(i, t)| json!({"id": i.to_string(), "kind": "k", "systems": {"duckdb": t}}));
            json!({"queries": queries.collect::<Vec<Value>>()})
        };
        let s = |t: f64| json!({"median_s": t});
        let small = model([s(1.0), s(1.0), s(1.0), json!({"error": "refused"})]);
        let large = model([s(8.0), s(20.0), json!({"error": "ended"}), s(1.0)]);
        let g = grown(&small, &large, "duckdb", 10.0);
        let wanted = Grown {
            seconds: (2.0, 28.0),
            asked: 2,
            faster: 1,
            lost: 1,
        };
        assert_eq!(g, wanted);
    }

    /// A set of the older questions is one of its seed at its size, as one of all of them is.
    #[test]
    fn the_name_of_a_set_says_its_seed_and_size_whichever_questions_it_has() {
        assert_eq!(size_of("7-100").unwrap(), size_of("7-100-older").unwrap());
        assert_ne!(size_of("7-100").unwrap().0, size_of("7-100-new").unwrap().0);
        assert!(size_of("weather").is_err());
    }
}
