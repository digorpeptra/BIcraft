//! `cargo xtask open-bench join`: the sets measured by [`super::whole`], on one machine or several alike,
//! as one table that counts everything: loading, questions, lists of rows and their total, with the memory
//! of each engine (oracles/open-bench/METHOD.md, "Everything counted").
//!
//! It refuses sets that do not compare: another processor, number of threads or amount of memory, another
//! BIcraft, engine, harness or setting, and a set measured in part.
//!
//! Role: write table measure (cli)

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::unseen::{LEVEL, report_of, time_text};
use super::{BICRAFT, added, cold, composed, database, label};
use crate::engine_bench::{read_json, str_of};
use crate::engine_unseen::asks;

pub(super) const ENGINES: [&str; 4] = [BICRAFT, "duckdb", "polars", "datafusion"];

/// What a question or a load stopped, refused or ended counts, in seconds.
pub(super) const LIMIT: f64 = 30.0;

/// The questions an import can prepare: their mark in the table (METHOD.md, rule 3).
const PREPARED: [&str; 2] = [asks::Kind::Card.title(), asks::Kind::Distinct.title()];

/// The results of one set.
pub(super) struct Set {
    pub name: String,
    pub models: Vec<Value>,
    /// The loads from a database ([`database`]), of the models that have them.
    pub database: Vec<Value>,
}

/// Seconds of each engine, and how many of them are the limit.
#[derive(Default, Clone)]
struct Line {
    counted: usize,
    seconds: [f64; 4],
    limits: [usize; 4],
    peak_mb: [f64; 4],
}

impl Line {
    fn add(&mut self, times: [Option<f64>; 4], peaks: [f64; 4]) {
        self.counted += 1;
        let cells = self.seconds.iter_mut().zip(&mut self.limits).zip(times);
        for ((s, n), t) in cells {
            *s += t.unwrap_or(LIMIT);
            *n += usize::from(t.is_none());
        }
        self.reach(peaks);
    }

    fn reach(&mut self, peaks: [f64; 4]) {
        for (p, new) in self.peak_mb.iter_mut().zip(peaks) {
            *p = p.max(new);
        }
    }

    fn with(mut self, other: &Line) -> Line {
        self.counted += other.counted;
        for (s, o) in self.seconds.iter_mut().zip(other.seconds) {
            *s += o;
        }
        for (n, o) in self.limits.iter_mut().zip(other.limits) {
            *n += o;
        }
        self.reach(other.peak_mb);
        self
    }

    /// The rival with the least time, and that time over BIcraft's: under one, BIcraft is not first.
    fn beside(&self) -> Option<(&'static str, f64)> {
        let [own, ..] = self.seconds;
        let rivals = ENGINES.iter().zip(self.seconds).skip(1);
        let (name, t) = rivals.min_by(|a, b| a.1.total_cmp(&b.1))?;
        (self.counted > 0 && own > 0.0).then_some((*name, t / own))
    }

    fn write(&self, md: &mut String, set: &str, what: &str) {
        let cell = |(s, n): (f64, usize)| match n {
            0 => time_text(s),
            _ => format!("{} ({n} at {LIMIT:.0} s)", time_text(s)),
        };
        let times: Vec<String> = self.seconds.into_iter().zip(self.limits).map(cell).collect();
        let peaks: Vec<String> = self.peak_mb.iter().map(|p| gigabytes(*p)).collect();
        let beside = match self.beside() {
            Some((name, f)) if (1.0 / LEVEL..=LEVEL).contains(&f) => {
                format!("level, ×{f:.2}, {}", label(name))
            }
            Some((name, f)) if f > LEVEL => format!("**first**, ×{f:.2} before {}", label(name)),
            Some((name, f)) => format!("×{:.2} behind {}", 1.0 / f, label(name)),
            None => "–".into(),
        };
        let [own, ..] = self.peak_mb;
        let others = ENGINES.iter().zip(self.peak_mb).skip(1).filter(|(_, p)| *p > 0.0);
        let least = match others.min_by(|a, b| a.1.total_cmp(&b.1)) {
            // (its peak is the one of what it held: the rest of the line was refused)
            Some(_) if self.limits[0] > 0 => "not compared: it refused some".into(),
            Some((n, p)) if own > 0.0 && p / own > LEVEL => {
                format!("**least**, ×{:.2} under {}", p / own, label(n))
            }
            Some((n, p)) if own > 0.0 && own / p > LEVEL => format!("×{:.2} over {}", own / p, label(n)),
            Some((n, _)) if own > 0.0 => format!("level with {}", label(n)),
            _ => "–".into(),
        };
        let _ = writeln!(
            md,
            "| {set} | {what} | {} | {} | {beside} | {} | {least} |",
            self.counted,
            times.join(" | "),
            peaks.join(" | ")
        );
    }
}

fn gigabytes(mb: f64) -> String {
    if mb <= 0.0 {
        "–".into()
    } else {
        format!("{:.2} GB", mb / 1024.0)
    }
}

/// The time of an engine: none when it was stopped, refused the question or ended; `Err` when its answer
/// is another one or the bench has no text for it, so that no time is its own.
pub(super) fn time_of(systems: &Value, name: &str) -> Result<Option<f64>, String> {
    let v = &systems[name];
    let error = v["error"].as_str().unwrap_or("");
    if v["answer"].as_str() == Some("different") {
        return Err("another answer".into());
    }
    if error.starts_with("no text") {
        return Err(error.chars().take(120).collect());
    }
    if !error.is_empty() || v.get("over_s").is_some() {
        return Ok(None);
    }
    match v["median_s"].as_f64() {
        Some(s) => Ok(Some(s)),
        None => Err("no time".into()),
    }
}

fn each<T>(of: impl Fn(&'static str) -> T) -> [T; 4] {
    ENGINES.map(of)
}

/// The lines of a set: loading, the questions, the lists of rows.
struct Lines {
    loading: Line,
    questions: Line,
    lists: Line,
    /// Answered by BIcraft from what the import prepared.
    prepared: Line,
    left_out: Vec<String>,
}

fn lines_of(set: &Set) -> Lines {
    let mut l = Lines {
        loading: Line::default(),
        questions: Line::default(),
        lists: Line::default(),
        prepared: Line::default(),
        left_out: Vec::new(),
    };
    for m in &set.models {
        let loading = &m["loading"];
        let peak = |n: &str| loading[n]["peak_mb"].as_f64().unwrap_or(0.0);
        l.loading
            .add(each(|n| loading[n]["median_s"].as_f64()), each(peak));
        for q in m["queries"].as_array().into_iter().flatten() {
            let systems = &q["systems"];
            let times = each(|n| time_of(systems, n));
            let whys = ENGINES.iter().zip(&times);
            let whys = whys.filter_map(|(n, t)| Some(format!("{}: {}", label(n), t.as_ref().err()?)));
            let whys: Vec<String> = whys.collect();
            if !whys.is_empty() {
                let (id, kind) = (str_of(q, "id"), str_of(q, "kind"));
                l.left_out.push(format!("{id} ({kind}): {}", whys.join("; ")));
                continue;
            }
            let times = times.map(Result::unwrap_or_default);
            let peaks = each(|n| systems[n]["peak_mb"].as_f64().unwrap_or(0.0));
            let of = if q["list"] == true {
                &mut l.lists
            } else {
                &mut l.questions
            };
            of.add(times, peaks);
            // (a real set's question has a title of its own: no row read says it)
            let kind = str_of(q, "kind");
            let may = PREPARED.contains(&kind) || str_of(m, "traits").starts_with("real");
            if may && q["path"]["rows_scanned"].as_f64() == Some(0.0) {
                l.prepared.add(times, peaks);
            }
        }
    }
    l
}

/// The lines of the files opened cold, in no total: DuckDB with its own file, then with the Parquet files.
const COLD: [&str; 2] = ["opened cold, first answers", "opened cold, DuckDB on Parquet"];

fn cold_lines(set: &Set) -> [Line; 2] {
    let mut lines = <[Line; 2]>::default();
    let asked = set
        .models
        .iter()
        .flat_map(|m| m["cold"]["queries"].as_array().into_iter().flatten());
    for q in asked {
        for (line, duck) in lines.iter_mut().zip(["duckdb", cold::ON_PARQUET]) {
            let of = |n: &'static str| if n == "duckdb" { duck } else { n };
            let times = each(|n| cold::time_of(&q["systems"], of(n), "first"));
            // (an answer that differs is nobody's time: the table of the cold files names it)
            if times.iter().all(Result::is_ok) {
                let peaks = each(|n| q["systems"][of(n)]["peak_mb"].as_f64().unwrap_or(0.0));
                line.add(times.map(Result::unwrap_or_default), peaks);
            }
        }
    }
    lines
}

/// The line of the loads from a database, with a total of its own (METHOD.md, rule 54).
fn database_line(set: &Set) -> Line {
    let mut line = Line::default();
    for m in &set.database {
        let loading = &m["loading"];
        let peak = |n: &str| loading[n]["peak_mb"].as_f64().unwrap_or(0.0);
        let time = |n: &str| loading[n]["median_s"].as_f64().unwrap_or(database::LIMIT);
        line.add(each(|n| Some(time(n))), each(peak));
    }
    line
}

/// What the line of [`database_line`] is called.
const FROM_DATABASE: &str = "loading from PostgreSQL, DuckDB without its extension";

/// What two sets must share to stand in one table.
const ALIKE: [&str; 6] = ["cpu", "threads", "memory_gb", "versions", "settings", "harness"];

pub(super) fn read_set(dir: &Path, partial: bool) -> Result<Set, String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut files: Vec<PathBuf> = read.flatten().map(|f| f.path()).collect();
    files.retain(|f| f.extension().is_some_and(|e| e == "json"));
    files.sort();
    let models: Vec<Value> = files.iter().map(|f| read_json(f)).collect::<Result<_, _>>()?;
    let about = models
        .first()
        .map(|m| &m["about"])
        .ok_or_else(|| format!("{}: no result", dir.display()))?;
    let name = str_of(about, "set").to_string();
    let wanted = about["models"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(usize::MAX);
    if let Some(m) = models.iter().find(|m| str_of(&m["about"], "set") != name) {
        return Err(format!(
            "{}: `{}` is of the set {}, not {name}",
            dir.display(),
            str_of(m, "kind"),
            str_of(&m["about"], "set")
        ));
    }
    // a set is measured whole on one machine
    let machine = |m: &Value| m["about"]["machine_id"].clone();
    if models.iter().any(|m| machine(m) != about["machine_id"]) {
        return Err(format!("{name}: its models were not measured on one machine"));
    }
    if models.len() != wanted && !partial {
        return Err(format!(
            "{name}: {} models of {wanted}: run the set to its end, or join with --partial",
            models.len()
        ));
    }
    let database = database::read(&dir.join(database::FOLDER))?;
    Ok(Set {
        name,
        models,
        database,
    })
}

/// Why two results do not compare, if they do not.
pub(super) fn unlike(a: &Value, b: &Value) -> Option<String> {
    let differs = ALIKE.iter().find(|k| a[**k] != b[**k])?;
    Some(format!("{differs}: {} is not {}", a[*differs], b[*differs]))
}

/// The table of the sets in `dirs`, then the losses of each.
pub fn join(dirs: &[&str], partial: bool) -> Result<String, String> {
    let sets: Vec<Set> = dirs
        .iter()
        .map(|d| read_set(Path::new(d), partial))
        .collect::<Result<_, _>>()?;
    written(&sets, partial)
}

fn written(sets: &[Set], partial: bool) -> Result<String, String> {
    let all = || sets.iter().flat_map(|s| s.models.iter().map(move |m| (s, m)));
    let (_, first) = all().next().ok_or("no set to join")?;
    for (s, m) in all() {
        if let Some(why) = unlike(&first["about"], &m["about"]) {
            return Err(format!("{} does not compare: {why}", s.name));
        }
    }
    for (i, s) in sets.iter().enumerate() {
        if sets.iter().skip(i + 1).any(|t| t.name == s.name) {
            return Err(format!("the set {} is given twice", s.name));
        }
    }
    let mut md = String::new();
    if partial {
        md.push_str("**Partial: some models of a set may be missing. Not a result.**\n\n");
    }
    let names = |after: &str| ENGINES.map(|n| label(n).to_string() + after).join(" | ");
    let _ = writeln!(
        md,
        "| Set | What | Counted | {} | BIcraft beside the fastest other | {} | BIcraft's memory |\n|---|---|{}---|{}---|",
        names(""),
        names(", peak"),
        "---:|".repeat(5),
        "---:|".repeat(4)
    );
    let (mut notes, mut whole) = (String::new(), <[Line; 4]>::default());
    let mut opened = <[Line; 2]>::default();
    let mut loaded = Line::default();
    for s in sets {
        let l = lines_of(s);
        let total = l.loading.clone().with(&l.questions).with(&l.lists);
        l.loading.write(&mut md, &s.name, "loading");
        l.questions.write(&mut md, &s.name, "questions");
        l.lists.write(&mut md, &s.name, "lists of rows");
        total.write(&mut md, &s.name, "**total**");
        for (line, (sum, what)) in cold_lines(s).iter().zip(opened.iter_mut().zip(COLD)) {
            line.write(&mut md, &s.name, what);
            *sum = sum.clone().with(line);
        }
        if !s.database.is_empty() {
            let line = database_line(s);
            line.write(&mut md, &s.name, FROM_DATABASE);
            loaded = loaded.with(&line);
        }
        for (sum, line) in whole.iter_mut().zip([&l.loading, &l.questions, &l.lists, &total]) {
            *sum = sum.clone().with(line);
        }
        if l.prepared.counted > 0 {
            let times: Vec<String> = ENGINES
                .iter()
                .zip(l.prepared.seconds)
                .map(|(n, t)| format!("{} {}", label(n), time_text(t)))
                .collect();
            let _ = writeln!(
                notes,
                "- {}: questions counted above that BIcraft answered from what its import prepared, no row read: {}, {}.",
                s.name,
                l.prepared.counted,
                times.join(", ")
            );
        }
        let put_off: Vec<String> = ENGINES
            .iter()
            .map(|n| {
                let queries = s.models.iter().filter_map(|m| m["queries"].as_array()).flatten();
                format!(
                    "{} {}",
                    label(n),
                    time_text(queries.map(|q| put_off(&q["systems"][*n])).sum())
                )
            })
            .collect();
        let _ = writeln!(
            notes,
            "- {}: what the first run of each question took over its median, added up, in no line above: {}.",
            s.name,
            put_off.join(", ")
        );
        let saving = |m: &Value| m["own_files"][BICRAFT]["made"]["saving_s"].as_f64();
        if let Some(sum) = s.models.iter().map(saving).sum::<Option<f64>>() {
            let _ = writeln!(
                notes,
                "- {}: every engine was asked of the data it loaded, held in memory and in no file. To save them as `.pbix` files, every \
                 column of every table, takes BIcraft {} more, in no line above.",
                s.name,
                time_text(sum)
            );
        }
        for q in &l.left_out {
            let _ = writeln!(notes, "- {}: in no line above, for nobody: {q}.", s.name);
        }
        let apart = s.models.iter().filter(|m| m["together"] == false);
        let apart: Vec<&str> = apart.map(|m| str_of(m, "kind")).collect();
        if !apart.is_empty() {
            let _ = writeln!(
                notes,
                "- {}: the machine has not the memory for all the engines at once on {}: there they went one after the other.",
                s.name,
                apart.join(", ")
            );
        }
    }
    let what = ["loading", "questions", "lists of rows", "**total**"];
    for (line, what) in whole.iter().zip(what) {
        line.write(&mut md, "**Everything**", what);
    }
    for (line, what) in opened.iter().zip(COLD) {
        line.write(&mut md, "**Everything**", what);
    }
    if loaded.counted > 0 {
        loaded.write(&mut md, "**Everything**", FROM_DATABASE);
    }
    let _ = writeln!(
        md,
        "\nLoading: from the same Parquet files to the first question answered, the data in memory. A question or a load stopped, \
         refused or ended counts {LIMIT:.0} s. Peaks: the most memory a process held, alone, on the model that needs the most. A file opened cold is in no total: \
         who opens a file has not loaded it, and its three questions are among those counted.\n\n{notes}"
    );
    let named = sets.iter().map(|s| (s.name.as_str(), s.models.as_slice()));
    if opened.iter().any(|l| l.counted > 0) {
        cold::table(&mut md, named, &first["about"]["disk"], LIMIT);
    }
    if loaded.counted > 0 {
        let named: Vec<(&str, &[Value])> = sets
            .iter()
            .map(|s| (s.name.as_str(), s.database.as_slice()))
            .collect();
        database::table(&mut md, &named);
    }
    added::by_kind(&mut md, &ENGINES, all().map(|(_, m)| m), time_of, LIMIT);
    composed::tables(&mut md, &ENGINES, all().map(|(_, m)| m), time_of, LIMIT);
    if all().any(|(_, m)| m["own_files"].as_object().is_some_and(|f| !f.is_empty())) {
        own_files(&mut md, sets);
    }
    by_model(&mut md, sets);
    machine(&mut md, &first["about"]);
    for s in sets {
        md.push_str(&report_of(&s.name, &s.models));
    }
    Ok(md)
}

/// Seconds the first run of a question in a process took over the median of those that count: what an engine makes
/// when it is first needed.
fn put_off(v: &Value) -> f64 {
    let (Some(once), Some(median)) = (v["once_s"].as_f64(), v["median_s"].as_f64()) else {
        return 0.0;
    };
    (once - median).max(0.0)
}

/// What each engine keeps on the disk, and what it takes to answer from it again.
fn own_files(md: &mut String, sets: &[Set]) {
    let _ = writeln!(
        md,
        "Each engine's own file, sums over the models (in no line above: who opens a file again does not load it). Polars and DataFusion \
         have none: they read the Parquet files again.\n\n\
         | Set | Engine | Made in | Peak | On the disk | Opened to the first answer, cold | warm |\n|---|---|{}",
        "---:|".repeat(5)
    );
    for s in sets {
        for n in ENGINES {
            // (a failure in one model would make a sum that looks good)
            let sum = |of: &dyn Fn(&Value) -> Option<f64>| -> Option<f64> { s.models.iter().map(of).sum() };
            let file = |m: &Value| m["own_files"][n].clone();
            let made = sum(&|m| file(m)["made"]["s"].as_f64());
            let peak = s
                .models
                .iter()
                .filter_map(|m| file(m)["made"]["peak_mb"].as_f64());
            let peak = peak.fold(0.0, f64::max);
            let bytes = sum(&|m| {
                file(m)["made"]["bytes"].as_f64().or_else(|| {
                    (made.is_none() && n != BICRAFT && n != "duckdb").then(|| m["parquet_bytes"].as_f64())?
                })
            });
            let time = |t: Option<f64>| t.map_or("–".into(), time_text);
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} | {} | {} | {} |",
                s.name,
                label(n),
                time(made),
                gigabytes(peak),
                bytes.map_or("–".into(), |b| gigabytes(b / f64::from(1u32 << 20))),
                time(sum(&|m| file(m)["cold"]["median_s"].as_f64())),
                time(sum(&|m| file(m)["warm"]["median_s"].as_f64())),
            );
        }
    }
    md.push('\n');
    for s in sets {
        for m in &s.models {
            for n in ENGINES {
                for part in ["made", "cold", "warm"] {
                    if let Some(e) = m["own_files"][n][part]["error"].as_str() {
                        let e: String = e.chars().take(300).collect();
                        let _ = writeln!(
                            md,
                            "- {} {}: {}, {part}: {e}",
                            s.name,
                            str_of(m, "kind"),
                            label(n)
                        );
                    }
                }
            }
        }
    }
}

/// Loading and memory of each model, and where the bench's own time went.
fn by_model(md: &mut String, sets: &[Set]) {
    let names = |after: &str| ENGINES.map(|n| label(n).to_string() + after).join(" | ");
    let _ = writeln!(
        md,
        "\nEach model: loading to the first answer, and the peak of the process while loading, then while answering.\n\n\
         | Model | {} | {} | The bench took |\n|---|{}",
        names(", loading"),
        names(", peaks"),
        "---:|".repeat(9)
    );
    let mut spent: BTreeMap<String, f64> = BTreeMap::new();
    for s in sets {
        for m in &s.models {
            let load = each(|n| match m["loading"][n]["median_s"].as_f64() {
                Some(t) => time_text(t),
                None => "not loaded".into(),
            });
            let peaks = each(|n| {
                let load = m["loading"][n]["peak_mb"].as_f64().unwrap_or(0.0);
                let ask = m["answering_peak_mb"][n].as_f64().unwrap_or(0.0);
                format!("{}, {}", gigabytes(load), gigabytes(ask))
            });
            for (k, v) in m["spent_s"].as_object().into_iter().flatten() {
                *spent.entry(k.clone()).or_default() += v.as_f64().unwrap_or(0.0);
            }
            let _ = writeln!(
                md,
                "| {} {} | {} | {} | {:.0} s |",
                s.name,
                str_of(m, "kind"),
                load.join(" | "),
                peaks.join(" | "),
                m["spent_s"]["all"].as_f64().unwrap_or(0.0)
            );
        }
    }
    let all = spent.remove("all").unwrap_or(0.0);
    let parts: Vec<String> = spent
        .iter()
        .map(|(k, s)| format!("{k} {:.0} %", 100.0 * s / all.max(1.0)))
        .collect();
    let _ = writeln!(
        md,
        "\nThe bench itself took {:.0} minutes: {}.\n",
        all / 60.0,
        parts.join(", ")
    );
}

fn machine(md: &mut String, about: &Value) {
    let versions = about["versions"].as_object().into_iter().flatten();
    let versions: Vec<String> = versions
        .map(|(k, v)| format!("{k} {}", v.as_str().unwrap_or("?")))
        .collect();
    let _ = writeln!(
        md,
        "Machine: {}, {} threads, {} GB. Versions: {}. Settings: {}. Harness: {}.\n",
        str_of(about, "cpu"),
        about["threads"],
        about["memory_gb"],
        versions.join(", "),
        about["settings"],
        str_of(about, "harness")
    );
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn about(set: &str, models: usize) -> Value {
        json!({"set": set, "models": models, "machine_id": "a", "cpu": "one", "threads": 4, "memory_gb": 16,
            "versions": {"bicraft": "0 (abc)", "duckdb": "2"}, "settings": {"runs": 3}, "harness": "h"})
    }

    fn times(own: Value, others: f64) -> Value {
        let same = |t: f64| json!({"median_s": t, "answer": "same", "runs_s": [t], "peak_mb": 100.0});
        json!({"bicraft": own, "duckdb": same(others), "polars": same(others + 1.0), "datafusion": same(others + 2.0)})
    }

    fn set(name: &str, queries: Value) -> Set {
        let load = |t: f64, p: f64| json!({"median_s": t, "peak_mb": p});
        Set {
            name: name.into(),
            models: vec![
                json!({"kind": "k", "about": about(name, 1), "queries": queries, "together": true,
                "loading": {"bicraft": load(4.0, 2048.0), "duckdb": load(2.0, 1024.0), "polars": load(3.0, 0.0),
                    "datafusion": {"error": "ended"}}, "spent_s": {"all": 60.0}}),
            ],
            database: Vec::new(),
        }
    }

    fn fast(t: f64) -> Value {
        json!({"median_s": t, "runs_s": [t], "peak_mb": 50.0})
    }

    /// What is loaded from a database has its line, and changes no total.
    #[test]
    fn loads_from_a_database_are_in_no_total() {
        let queries = json!([{"id": "q", "kind": "k", "systems": {"bicraft": fast(1.0), "duckdb": fast(2.0), "polars": fast(3.0),
            "datafusion": fast(4.0)}}]);
        let plain = set("s", queries);
        let mut with = set("s", plain.models[0]["queries"].clone());
        with.database = vec![
            json!({"kind": "k", "loading": {"bicraft": fast(7.0), "duckdb": fast(9.0), "polars": fast(8.0)}}),
        ];
        let line = database_line(&with);
        assert_eq!(line.seconds, [7.0, 9.0, 8.0, database::LIMIT]);
        let total = |md: &str| -> Vec<String> {
            md.lines()
                .filter(|l| l.contains("**total**"))
                .map(str::to_string)
                .collect()
        };
        let (a, b) = (
            written(&[plain], false).unwrap(),
            written(&[with], false).unwrap(),
        );
        assert!(!total(&a).is_empty() && total(&a) == total(&b));
        assert!(b.contains(FROM_DATABASE) && !a.contains(FROM_DATABASE));
    }

    /// Loading, a refusal and an answer from the import all count; the total says who is first by them.
    #[test]
    fn everything_is_in_the_total() {
        let queries = json!([
            {"id": "k 01", "kind": "rank", "list": false, "systems": times(fast(1.0), 5.0), "path": {"rows_scanned": 9}},
            {"id": "k 02", "kind": "distinct count", "list": false, "systems": times(fast(0.5), 2.0), "path": {"rows_scanned": 0}},
            {"id": "k 03", "kind": "largest rows", "list": true, "systems": times(json!({"error": "refused"}), 1.0), "path": {}},
        ]);
        let s = set("7-100", queries);
        let l = lines_of(&s);
        assert_eq!(
            (l.questions.counted, l.lists.counted, l.prepared.counted),
            (2, 1, 1)
        );
        let total = l.loading.clone().with(&l.questions).with(&l.lists);
        // BIcraft: 4 + 1.5 + the limit; DuckDB: 2 + 7 + 1; DataFusion's load is the limit
        assert_eq!(total.seconds[0], 5.5 + LIMIT);
        assert_eq!(total.seconds[1], 10.0);
        assert_eq!(total.limits, [1, 0, 0, 1]);
        assert_eq!(total.peak_mb[0], 2048.0);
        assert!(total.beside().is_some_and(|(n, f)| n == "duckdb" && f < 1.0));
        assert!(l.questions.beside().is_some_and(|(_, f)| f > 1.0));
        let md = written(&[s], false).unwrap();
        assert!(md.contains("no row read") && md.contains("(1 at 30 s)"), "{md}");
        // the memory of an engine that refused a part of the line is not said to be the least
        let lists = md.lines().find(|l| l.contains("| lists of rows |")).unwrap();
        assert!(
            lists.contains("not compared") && !lists.contains("least"),
            "{lists}"
        );
    }

    /// Who is right is not settled by the bench: the question is in nobody's time, and it is named.
    #[test]
    fn a_question_with_another_answer_is_named_and_in_no_line() {
        let mut systems = times(fast(1.0), 5.0);
        systems["polars"]["answer"] = json!("different");
        let q = json!([{"id": "k 09", "kind": "rank", "list": false, "systems": systems, "path": {}}]);
        let s = set("7-100", q);
        assert_eq!(lines_of(&s).questions.counted, 0);
        assert!(
            written(&[s], false)
                .unwrap()
                .contains("k 09 (rank): Polars: another answer")
        );
    }

    #[test]
    fn a_file_opened_cold_has_its_lines_and_is_in_no_total() {
        let mut s = set("7-100", json!([]));
        let total = |s: &Set| {
            let l = lines_of(s);
            l.loading.clone().with(&l.questions).with(&l.lists).seconds
        };
        let before = total(&s);
        let first = |t: f64| json!({"first": {"median_s": t}, "again": {"median_s": t}, "other": {"median_s": t}, "peak_mb": 9.0});
        let systems = json!({"bicraft": first(1.0), "duckdb": first(2.0), "polars": {"error": "ended"}, "datafusion": first(4.0),
            "duckdb-parquet": first(0.5)});
        s.models[0]["cold"] = json!({"queries": [{"id": "k O1", "systems": systems}]});
        let [own_file, parquet] = cold_lines(&s);
        assert_eq!(own_file.seconds, [1.0, 2.0, LIMIT, 4.0]);
        assert_eq!(parquet.seconds[1], 0.5);
        assert_eq!(total(&s), before);
        let md = written(&[s], false).unwrap();
        assert!(COLD.iter().all(|c| md.contains(c)), "{md}");
    }

    #[test]
    fn sets_that_do_not_compare_are_refused() {
        let queries = || json!([]);
        let with = |key: &str, value: Value| {
            let mut other = set("flights", queries());
            other.models[0]["about"][key] = value;
            written(&[set("7-100", queries()), other], false)
        };
        assert!(with("harness", json!("h")).is_ok());
        for (key, value) in [
            ("cpu", json!("another")),
            ("memory_gb", json!(32)),
            ("versions", json!({"bicraft": "0 (def)", "duckdb": "2"})),
            ("settings", json!({"runs": 5})),
            ("harness", json!("i")),
        ] {
            assert!(with(key, value).is_err_and(|e| e.contains(key)), "{key}");
        }
        let twice = written(&[set("7-100", queries()), set("7-100", queries())], false);
        assert!(twice.is_err_and(|e| e.contains("twice")));
    }
}
