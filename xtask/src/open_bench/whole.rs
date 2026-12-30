//! `cargo xtask open-bench set`: one set of data, whole, everything counted: a drawn seed (its seventeen
//! models) or a real set, on one machine, for every engine (oracles/open-bench/METHOD.md, "Everything
//! counted"). [`super::grand`] joins the sets.
//!
//! For each model, from Parquet files made once and kept:
//!
//! 1. **alone**: one engine at a time loads the columns the questions read and tries every text of every
//!    question; its memory is looked at while it loads and during each question;
//! 2. **the rounds**: every engine holds the data in a new process and they take turns, or go one after
//!    the other when the machine has not the memory for all ([`fits`]);
//! 3. **on the disk**: each engine's own file is made, then opened again cold and warm ([`cold`]).
//!
//! An engine is loaded twice by that, and a third time when the two differ: loading is measured without
//! a run of its own. Where the time goes is kept beside the results (`spent_s`).
//!
//! Role: measure model query (cli)

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use serde_json::{Value, json};

use super::added::{self, Asked};
use super::cold;
use super::unseen::{self, Form, Plan, Question, System, Tried, Verdict};
use super::{BICRAFT, SPREAD, json_of, large, mb, spread, warm};
use crate::engine_bench::{Mcp, median, peak_rss, read_json, str_of, write};
use crate::engine_unseen::sql::{self, Dialect};
use crate::engine_unseen::{ground, models};

/// The real sets of `real.py`.
pub const REAL: [&str; 3] = ["weather", "scenes", "flights"];

/// Times an engine's fastest first run within which another of its texts runs again.
const AGAIN: f64 = 2.0;

/// The share of the machine's memory the engines may fill together.
const SHARE: f64 = 0.8;

/// How many times a wide measure is taken in all.
const TIMES: usize = 3;

/// The rounds of every question, and the most of one that they do not settle.
pub const ROUNDS: (usize, usize) = (2, 5);

/// The rounds of an engine that goes alone: nobody is there to be settled with.
const ROUNDS_ALONE: usize = 3;

/// The set to measure.
#[derive(Clone)]
pub enum Of {
    Seed(u64),
    Real(&'static str),
}

impl Of {
    pub fn parse(name: &str) -> Result<Of, String> {
        if let Some(real) = REAL.iter().find(|r| **r == name) {
            return Ok(Of::Real(real));
        }
        let seed = name.parse().map_err(|_| {
            format!(
                "--set {name}: a seed, or one of the real sets {}",
                REAL.join(", ")
            )
        })?;
        Ok(Of::Seed(seed))
    }
}

/// What to measure.
pub struct Whole {
    pub plan: Plan,
    pub of: Of,
    /// Rows of the largest table of a drawn model.
    pub rows: u64,
    /// Which questions of a drawn model.
    pub asked: Asked,
    /// What the questions composed over a real set are drawn from; a drawn set has its own seed for it.
    pub compose_seed: u64,
    /// One row of the facts of a real set in so many.
    pub sample: u64,
    /// Every text runs twice, however slow its first run was (what [`AGAIN`] leaves out is checked so).
    pub every_text_twice: bool,
    pub drop_data: bool,
    /// The files of each model are made, with what loads them and its questions, and nothing is measured.
    pub files_only: bool,
    /// The files are made by pieces, as a large set's always are.
    pub pieces: bool,
    /// What the results of two machines must share to be joined.
    pub about: Value,
}

/// One model of the set, its files made.
pub(super) struct Piece {
    pub kind: String,
    pub traits: String,
    pub dir: PathBuf,
    pub asked: Vec<Question>,
    /// The three its file is first asked ([`cold`]).
    openings: Vec<Question>,
    /// What makes the model from the files, but for its saving: the columns the questions need, as
    /// everybody loads, and every column, as a file has them.
    pub load: Vec<Value>,
    every: Vec<Value>,
}

/// Seconds spent, by what they were spent on.
#[derive(Default)]
pub(super) struct Spent(BTreeMap<&'static str, f64>);

impl Spent {
    fn on<T>(&mut self, what: &'static str, work: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let done = work();
        *self.0.entry(what).or_default() += start.elapsed().as_secs_f64();
        done
    }
}

/// An engine's loads: seconds to the data in memory, then to the first question's answer.
#[derive(Default)]
struct Loads {
    runs: Vec<(f64, f64)>,
    /// Seconds of processor it went on with by itself after the first answer, of each load measured alone.
    rests: Vec<f64>,
    peak_mb: f64,
    error: Option<String>,
}

impl Loads {
    fn said(&self) -> Value {
        if let Some(e) = &self.error {
            return json!({"error": e});
        }
        let of = |f: &dyn Fn(&(f64, f64)) -> f64| self.runs.iter().map(f).collect::<Vec<f64>>();
        let whole = of(&|(l, a)| l + a);
        json!({"runs_s": whole, "median_s": median(&whole), "load_s": of(&|r| r.0), "first_answer_s": of(&|r| r.1),
            "went_on_cpu_s": self.rests, "peak_mb": self.peak_mb})
    }

    fn wide(&self) -> bool {
        self.error.is_none() && spread(&self.said()).is_none_or(|s| s > SPREAD)
    }
}

/// What the alone part knows of an engine.
pub(super) struct Alone {
    pub name: &'static str,
    pub of: Option<Dialect>,
    /// The texts tried, for each question.
    pub tried: Vec<Vec<Tried>>,
    paths: Vec<Option<Value>>,
    loads: Loads,
    took: Value,
    /// Megabytes it held once loaded.
    held_mb: f64,
}

fn start(plan: &Plan, dir: &Path, of: Option<Dialect>, form: Form) -> Result<System, String> {
    match of {
        None => System::own(plan, dir, BICRAFT, form),
        Some(d) => System::rival(plan, dir, d, form),
    }
}

/// The peak of a process is counted from now on.
pub(super) fn forget_peak(pid: u32) -> Result<(), String> {
    let path = format!("/proc/{pid}/clear_refs");
    std::fs::write(&path, "5").map_err(|e| format!("{path}: {e}"))
}

fn peak_mb(s: &System) -> f64 {
    peak_rss(s.pid()).map_or(0.0, mb)
}

fn free_disk(dir: &Path) -> Option<u64> {
    let out = Command::new("df")
        .args(["--output=avail", "-B1"])
        .arg(dir)
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .nth(1)?
        .trim()
        .parse()
        .ok()
}

/// Whether the engines fit in the machine together: what each holds once loaded, and what the
/// question that needs the most adds.
fn fits(engines: &[(f64, f64)], memory_mb: f64) -> bool {
    let held: f64 = engines.iter().map(|(held, _)| held).sum();
    let more = engines
        .iter()
        .map(|(held, peak)| (peak - held).max(0.0))
        .fold(0.0, f64::max);
    held + more <= SHARE * memory_mb
}

/// The texts worth a second run: those whose first one took at most [`AGAIN`] times the fastest's.
fn again(firsts: &[Option<f64>], all: bool) -> Vec<bool> {
    let least = firsts.iter().flatten().copied().fold(f64::INFINITY, f64::min);
    let near = |s: &Option<f64>| s.is_some_and(|s| all || s <= AGAIN * least);
    firsts.iter().map(near).collect()
}

/// A measure taken twice, and once more when the two differ by more than [`SPREAD`].
pub(super) fn settled(mut run: impl FnMut() -> Result<Value, String>) -> Value {
    let (mut times, mut peak) = (Vec::new(), 0.0f64);
    for turn in 1..=TIMES {
        match run() {
            Ok(v) => {
                times.extend(v["s"].as_f64());
                peak = peak.max(v["peak_mb"].as_f64().unwrap_or(0.0));
            }
            Err(e) => return json!({"error": e}),
        }
        let said = json!({"runs_s": times, "median_s": median(&times), "peak_mb": peak});
        if turn > 1 && (turn == TIMES || spread(&said).is_some_and(|s| s <= SPREAD)) {
            return said;
        }
    }
    json!({"error": "not run"})
}

impl Whole {
    pub(super) fn name(&self) -> String {
        match &self.of {
            Of::Seed(s) if self.asked != Asked::All => {
                format!("{s}-{}-{}", self.rows, self.asked.name())
            }
            Of::Seed(s) => format!("{s}-{}", self.rows),
            Of::Real(r) if self.asked == Asked::Composed => format!("{r}-composed-{}", self.compose_seed),
            Of::Real(r) if self.sample > 1 => format!("{r}-one-in-{}", self.sample),
            Of::Real(r) => (*r).to_string(),
        }
    }

    pub(super) fn kinds(&self) -> Vec<&'static str> {
        let all = match &self.of {
            Of::Seed(_) => self.asked.kinds().to_vec(),
            Of::Real(r) => vec![*r],
        };
        let wanted = |k: &&str| self.plan.only.is_empty() || self.plan.only.iter().any(|o| o == k);
        all.into_iter().filter(wanted).collect()
    }

    pub fn run(&self) -> Result<PathBuf, String> {
        let out = self.plan.work.join("sets").join(self.name());
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        let kinds = self.kinds();
        let file = |kind: &str| out.join(format!("{kind}.json"));
        let left: Vec<&str> = kinds.iter().copied().filter(|k| !file(k).is_file()).collect();
        let begun = Instant::now();
        self.make(&left)?;
        // the files of all the models, in the time of the first one measured
        let mut making = begun.elapsed().as_secs_f64();
        if self.files_only {
            for kind in left {
                let p = self.piece(kind)?;
                let asked: Vec<&str> = p.asked.iter().map(|q| q.dax.as_str()).collect();
                write(
                    &p.dir.join("load.json"),
                    &Value::Array(p.load.clone()).to_string(),
                )?;
                write(
                    &p.dir.join("every.json"),
                    &Value::Array(p.every.clone()).to_string(),
                )?;
                write(&p.dir.join("ask.json"), &json!(asked).to_string())?;
                // (what `loading_turns.py --ask` has the other engines answer)
                let texts: Vec<Value> = p
                    .asked
                    .iter()
                    .map(|q| {
                        let of = q
                            .sql
                            .iter()
                            .filter_map(|(d, texts)| Some((d.name(), &texts.as_ref().ok()?.all)));
                        json!({"id": q.id, "sql": of.collect::<BTreeMap<_, _>>()})
                    })
                    .collect();
                write(&p.dir.join("texts.json"), &json!(texts).to_string())?;
                eprintln!("{}", p.dir.display());
            }
            return Ok(out);
        }
        for (i, kind) in kinds.iter().enumerate() {
            let file = file(kind);
            if file.is_file() {
                continue;
            }
            let begun = Instant::now();
            let mut spent = Spent(BTreeMap::from([("data", std::mem::take(&mut making))]));
            let piece = self.piece(kind)?;
            let mut said = self.measure(&piece, i, &mut spent)?;
            said["about"] = self.about.clone();
            said["about"]["set"] = json!(self.name());
            said["about"]["models"] = json!(match self.of {
                // (a large set is of the models that were named: no machine holds them all; composed questions
                // are asked of some of them again over more rows)
                Of::Seed(_) if large::is(self.rows) || self.asked == Asked::Composed => kinds.len(),
                Of::Seed(_) => self.asked.kinds().len(),
                Of::Real(_) => 1,
            });
            let all = begun.elapsed().as_secs_f64() + spent.0.get("data").copied().unwrap_or(0.0);
            said["spent_s"] = json!(spent.0);
            said["spent_s"]["all"] = json!(all);
            let text = serde_json::to_string_pretty(&said).map_err(|e| e.to_string())?;
            write(&file, &text)?;
            for f in std::fs::read_dir(&piece.dir)
                .map_err(|e| e.to_string())?
                .flatten()
            {
                let own = |e: &std::ffi::OsStr| e == "pbix" || e == "duckdb";
                if f.path().extension().is_some_and(own) {
                    std::fs::remove_file(f.path()).map_err(|e| e.to_string())?;
                }
            }
            // what DuckDB wrote there for want of memory
            let spilled = piece.dir.join(".tmp");
            if spilled.is_dir() {
                std::fs::remove_dir_all(&spilled).map_err(|e| format!("{}: {e}", spilled.display()))?;
            }
            if self.drop_data {
                std::fs::remove_dir_all(&piece.dir).map_err(|e| format!("{}: {e}", piece.dir.display()))?;
            }
            let parts: Vec<String> = spent.0.iter().map(|(k, s)| format!("{k} {s:.0}")).collect();
            eprintln!("{} {kind}: {all:.0} s ({})", self.name(), parts.join(", "));
        }
        Ok(out)
    }

    /// The files opened cold alone: for each model the engines' own files, made once and kept, then the three first
    /// questions of each. Their table.
    pub fn run_cold(&self) -> Result<String, String> {
        let out = self.plan.work.join("cold").join(self.name());
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        let kinds = self.kinds();
        self.make(&kinds)?;
        let mut models = Vec::new();
        for (i, kind) in kinds.iter().enumerate() {
            let piece = self.piece(kind)?;
            let kept = ["bench.pbix", "bench.duckdb"].map(|f| piece.dir.join(f));
            let made = if kept.iter().all(|f| f.is_file()) {
                Value::Null
            } else {
                // (DuckDB adds to a file that is there)
                for f in kept.iter().filter(|f| f.is_file()) {
                    std::fs::remove_file(f).map_err(|e| format!("{}: {e}", f.display()))?;
                }
                self.own_files(&piece)
            };
            let sound = |line: &str| made[line]["made"].get("error").is_none();
            let opened = cold::measure(&self.plan, &piece.dir, &piece.openings, i, sound)?;
            let said = json!({"kind": kind, "own_files": made, "cold": {"queries": opened["queries"]}, "about": self.about});
            let text = serde_json::to_string_pretty(&said).map_err(|e| e.to_string())?;
            write(&out.join(format!("{kind}.json")), &text)?;
            eprintln!("{} {kind}: opened cold", self.name());
            models.push(said);
        }
        let name = self.name();
        let mut md = String::new();
        let sets = std::iter::once((name.as_str(), models.as_slice()));
        cold::table(
            &mut md,
            sets,
            &self.about["disk"],
            self.plan.timeout.as_secs_f64(),
        );
        Ok(md)
    }

    // --- the data ----------------------------------------------------------------------------------

    /// The folder of a model's files.
    fn folder(&self, kind: &str) -> PathBuf {
        let data = self.plan.work.join("data");
        match &self.of {
            Of::Seed(seed) => data.join(format!("{kind}-{seed}-{}", self.rows)),
            Of::Real(name) if self.sample > 1 => data.join(name).join(format!("one-in-{}", self.sample)),
            Of::Real(name) => data.join(name).join("whole"),
        }
    }

    /// The files of the models: made once, and again only when what makes them has changed. Several are made
    /// at once: most of the work on one is that of a single thread.
    pub(super) fn make(&self, kinds: &[&str]) -> Result<(), String> {
        let made = str_of(&self.about, "data");
        let current =
            |k: &&&str| std::fs::read_to_string(self.folder(k).join("made")).is_ok_and(|m| m == made);
        let left: Vec<&str> = kinds.iter().filter(|k| !current(k)).copied().collect();
        // (the one of 201 columns first: it takes the longest)
        let (first, rest): (Vec<&str>, Vec<&str>) = left.iter().partition(|k| **k == "wide");
        let left = [first, rest].concat();
        let next = AtomicUsize::new(0);
        let work = || -> Result<(), String> {
            while let Some(kind) = left.get(next.fetch_add(1, Ordering::Relaxed)) {
                let begun = Instant::now();
                self.files(kind)?;
                write(&self.folder(kind).join("made"), made)?;
                eprintln!(
                    "{} {kind}: files made in {:.0} s",
                    self.name(),
                    begun.elapsed().as_secs_f64()
                );
            }
            Ok(())
        };
        std::thread::scope(|s| {
            let all: Vec<_> = (0..super::threads().max(1)).map(|_| s.spawn(work)).collect();
            all.into_iter().try_for_each(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("a thread making the files stopped".into()))
            })
        })
    }

    fn files(&self, kind: &str) -> Result<(), String> {
        let dir = self.folder(kind);
        match &self.of {
            Of::Seed(seed) => {
                if free_disk(&self.plan.work).is_some_and(|b| b < 6 << 30) {
                    return Err(
                        "less than 6 GB of disk are free: delete the data folder of the work folder".into(),
                    );
                }
                let m = models::model(kind, *seed, self.rows).ok_or("unknown kind of model")?;
                std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                if self.pieces || large::is(self.rows) {
                    return large::files(&self.plan, &m, &dir);
                }
                models::write_csv(&m, &dir, 2)?;
                write(&dir.join("tables.json"), &sql::tables(&m).to_string())?;
                self.script("unseen.py", &["prepare", &dir.display().to_string(), "named"])?;
                crate::engine_unseen::drop_csv(&dir)
            }
            Of::Real(name) => ["fetch", "prepare"]
                .into_iter()
                .try_for_each(|step| self.real(step, name)),
        }
    }

    /// A step of `real.py`.
    fn real(&self, step: &str, name: &str) -> Result<(), String> {
        let folder = self.plan.work.join("data").display().to_string();
        let sample = self.sample.to_string();
        self.script("real.py", &[step, &folder, name, "--sample", &sample])
    }

    /// A model whose files are made.
    pub(super) fn piece(&self, kind: &str) -> Result<Piece, String> {
        let dir = self.folder(kind);
        match &self.of {
            Of::Seed(seed) => {
                let m = models::model(kind, *seed, self.rows).ok_or("unknown kind of model")?;
                let asked = added::questions(&m, *seed, self.asked);
                let texts: Vec<&str> = asked.iter().map(|q| q.dax.as_str()).collect();
                let needed = models::needed(&m, &texts).into_iter().map(sql::name).collect();
                let read = unseen::columns_read(&dir, &asked, &needed)?;
                let places = m.tables.iter().enumerate();
                let places = places.flat_map(|(t, table)| (0..table.columns.len()).map(move |c| (t, c)));
                let read = places.filter(|at| read.contains(&sql::name(*at))).collect();
                Ok(Piece {
                    kind: kind.into(),
                    traits: m.traits.clone(),
                    asked,
                    openings: added::openings(&m, *seed),
                    load: models::load_commands(&m, &dir, Some(&read)),
                    every: models::load_commands(&m, &dir, None),
                    dir,
                })
            }
            Of::Real(name) => {
                if self.asked == Asked::Composed {
                    return self.composed_piece(name, dir);
                }
                self.real("plan", name)?;
                let commands = |file: &str| -> Result<Vec<Value>, String> {
                    let all = read_json(&dir.join(file))?;
                    Ok(all.as_array().cloned().unwrap_or_default())
                };
                let asked = read_json(&dir.join("asked.json"))?;
                let first = |q: &Question| opens(name, &q.id);
                Ok(Piece {
                    kind: kind.into(),
                    traits: "real data (REAL.md)".into(),
                    openings: asked_of(&asked).into_iter().filter(first).collect(),
                    asked: asked_of(&asked),
                    load: commands("load.json")?,
                    every: commands("every.json")?,
                    dir,
                })
            }
        }
    }

    /// A real set asked the questions composed over it, for the seed of the composer.
    fn composed_piece(&self, name: &str, dir: PathBuf) -> Result<Piece, String> {
        self.real("ground", name)?;
        let g = ground::read(&read_json(&dir.join("ground.json"))?)?;
        let asked = added::composed(name, &g, self.compose_seed);
        // the columns the questions read in SQL, and those they name in DAX
        let mut names = unseen::columns_read(&dir, &asked, &BTreeSet::new())?;
        for c in &g.columns {
            if asked.iter().any(|q| q.dax.contains(&c.dax)) && !names.contains(&c.sql) {
                names.push(c.sql.clone());
            }
        }
        let file = dir.join("names.json");
        write(&file, &json!(names).to_string())?;
        let folder = self.plan.work.join("data").display().to_string();
        let (sample, file) = (self.sample.to_string(), file.display().to_string());
        let args = ["plan", &folder, name, "--sample", &sample, "--names", &file];
        self.script("real.py", &args)?;
        let load = read_json(&dir.join("load.json"))?;
        Ok(Piece {
            kind: name.into(),
            traits: "real data (REAL.md)".into(),
            dir,
            asked,
            openings: Vec::new(),
            load: load.as_array().cloned().unwrap_or_default(),
            every: Vec::new(),
        })
    }

    fn script(&self, script: &str, args: &[&str]) -> Result<(), String> {
        let mut c = Command::new(&self.plan.python);
        c.arg(self.plan.scripts.join(script)).args(args);
        let out = c.output().map_err(|e| format!("{script}: {e}"))?;
        // (what a source changed since it was measured is said there)
        eprint!("{}", String::from_utf8_lossy(&out.stderr));
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("{script} {}: {}", args.join(" "), out.status))
        }
    }

    // --- the measures ------------------------------------------------------------------------------

    fn measure(&self, p: &Piece, turn: usize, spent: &mut Spent) -> Result<Value, String> {
        let (plan, dir) = (&self.plan, p.dir.as_path());
        write(&dir.join("load.json"), &Value::Array(p.load.clone()).to_string())?;
        let mut outs: Vec<Value> = p.asked.iter().map(|_| json!({})).collect();
        for t in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
            if t.path().extension().is_some_and(|e| e == "parquet") {
                warm(&t.path())?;
            }
        }

        // DuckDB last: it settles the answers cut at other rows
        let mut order: Vec<Option<Dialect>> = vec![None];
        order.extend(
            plan.rivals
                .iter()
                .filter(|d| **d != Dialect::DuckDb)
                .copied()
                .map(Some),
        );
        order.push(Some(Dialect::DuckDb));
        let mut engines: Vec<Alone> = Vec::new();
        let mut duck = None;
        for of in order {
            let (alone, process) = self.alone(p, of, spent);
            engines.push(alone);
            if of == Some(Dialect::DuckDb) {
                duck = process;
            } else if let Some(s) = process {
                s.close();
            }
        }
        spent.on("answers compared", || {
            self.compare(p, &mut engines, duck.as_mut())
        })?;
        if let Some(s) = duck {
            s.close();
        }

        // the texts to time, for each engine and question
        let mut chosen: Vec<Vec<Vec<usize>>> = Vec::new();
        let (own, _) = engines.split_first().ok_or("no engine")?;
        let answers: Vec<Option<Value>> = own.tried.iter().map(|t| answer(t)).collect();
        for e in &mut engines {
            let mut forms = Vec::new();
            for (i, q) in p.asked.iter().enumerate() {
                let (Some(tried), Some(out)) = (e.tried.get_mut(i), outs.get_mut(i)) else {
                    continue;
                };
                let own = answers.get(i).and_then(Option::as_ref);
                forms.push(unseen::best_forms(
                    q,
                    e.name,
                    tried.iter_mut().collect(),
                    own,
                    out,
                )?);
            }
            chosen.push(forms);
        }
        // the first question that everybody answers alike is the one a load ends with
        let alike = |i: &usize| {
            engines
                .iter()
                .all(|e| e.tried.get(*i).is_some_and(|t| t.iter().any(Tried::right)))
        };
        let first = (0..p.asked.len()).find(alike).unwrap_or(0);
        for (e, forms) in engines.iter_mut().zip(&chosen) {
            let form = forms.get(first).and_then(|f| f.first()).copied().unwrap_or(0);
            let tried = e.tried.first().and_then(|t| t.iter().find(|t| t.form == form));
            match tried.and_then(|t| t.first["s"].as_f64()) {
                Some(s) if first == 0 => {
                    if let Some(run) = e.loads.runs.last_mut() {
                        run.1 = s;
                    }
                }
                // it was another question's answer: this load is not one that counts
                _ => e.loads.runs.clear(),
            }
        }

        // the rounds
        let peaks: Vec<(f64, f64)> = engines
            .iter()
            .zip(&chosen)
            .map(|(e, forms)| {
                let of = |(tried, forms): (&Vec<Tried>, &Vec<usize>)| {
                    let kept = tried.iter().filter(|t| forms.contains(&t.form));
                    kept.filter_map(|t| t.peak_mb).fold(0.0, f64::max)
                };
                let most = e.tried.iter().zip(forms).map(of).fold(0.0, f64::max);
                (e.held_mb, most)
            })
            .collect();
        let together = fits(&peaks, memory_mb());
        let places: Vec<usize> = (0..engines.len()).collect();
        let groups: Vec<Vec<usize>> = if together {
            vec![places]
        } else {
            places.into_iter().map(|i| vec![i]).collect()
        };
        for group in groups {
            self.rounds(p, turn, &group, first, &chosen, &mut engines, &mut outs, spent)?;
        }

        // a third load of those whose two differ
        for (e, forms) in engines.iter_mut().zip(&chosen) {
            let form = forms.get(first).and_then(|f| f.first()).copied().unwrap_or(0);
            while e.loads.wide() && e.loads.runs.len() < TIMES {
                let begun = spent.on("loading", || self.loaded(p, e, first, form));
                if let Some(s) = begun {
                    s.close();
                }
            }
        }
        // (three first questions belong to the level Whole; one says what an own file is worth, as before them)
        // (composed questions say nothing of a file: none is made for them)
        let three = if self.asked == Asked::Composed {
            0
        } else if self.asked == Asked::Older {
            1
        } else {
            p.openings.len()
        };
        let openings = p.openings.get(..three).unwrap_or(&p.openings);
        let (mut disk, mut opened) = (json!({}), json!({}));
        if three > 0 {
            disk = spent.on("own files", || self.own_files(p));
            let made = |line: &str| disk[line]["made"].get("error").is_none();
            opened = spent.on("opened cold", || cold::measure(plan, dir, openings, turn, made))?;
        }
        for e in engines.iter().filter(|_| three > 0) {
            // (the first of its three questions says there what the file is worth, cold and warm)
            let one = &opened["queries"][0]["systems"][e.name];
            disk[e.name]["cold"] = match one.get("error").or(one.get("over_s")) {
                Some(why) => json!({"error": why.to_string()}),
                None => one["first"].clone(),
            };
            disk[e.name]["warm"] = opened["warm"][e.name].clone();
        }

        // the peak of each question is the one of the text that counted
        let mut answering: BTreeMap<&str, f64> = BTreeMap::new();
        for (e, forms) in engines.iter().zip(&chosen) {
            let most = answering.entry(e.name).or_default();
            for (i, out) in outs.iter_mut().enumerate() {
                let fastest = forms.get(i).and_then(|f| f.first()).copied();
                let form = out[e.name]["form"]
                    .as_u64()
                    .and_then(|f| usize::try_from(f).ok())
                    .or(fastest);
                let tried = e
                    .tried
                    .get(i)
                    .and_then(|t| t.iter().find(|t| Some(t.form) == form));
                if let Some(peak) = tried.and_then(|t| t.peak_mb) {
                    out[e.name]["peak_mb"] = json!(peak);
                    *most = most.max(peak);
                }
                self.joined_first(p, i, e, out);
            }
        }
        let queries: Vec<Value> = p
            .asked
            .iter()
            .zip(outs)
            .enumerate()
            .map(|(i, (q, systems))| {
                let path = engines
                    .first()
                    .and_then(|e| e.paths.get(i).cloned().flatten())
                    .unwrap_or_default();
                json!({"id": q.id, "kind": q.kind, "dax": q.dax, "rows_read": q.rows_read, "systems": systems,
                    "path": path, "list": is_list(q),
                    // (the rows of its answer: one that has none says little)
                    "answered": answers.get(i).and_then(Option::as_ref).and_then(Value::as_array).map(Vec::len)})
            })
            .collect();
        let loads: BTreeMap<&str, Value> = engines.iter().map(|e| (e.name, e.loads.said())).collect();
        let took: BTreeMap<&str, &Value> = engines.iter().map(|e| (e.name, &e.took)).collect();
        Ok(json!({
            "kind": p.kind, "traits": p.traits, "queries": queries, "loading": loads, "answering_peak_mb": answering,
            "own_files": disk, "cold": {"queries": opened["queries"]}, "took": took, "together": together,
            "first_question": p.asked.get(first).map(|q| q.id.clone()), "parquet_bytes": parquet_bytes(dir),
        }))
    }

    /// The fastest text that joins before it groups, from its trial: what grouping first changed (it has no
    /// rounds of its own here, METHOD.md).
    fn joined_first(&self, p: &Piece, i: usize, e: &Alone, out: &mut Value) {
        let texts = e.of.and_then(|d| p.asked.get(i)?.sql.get(&d)?.as_ref().ok());
        let (Some(texts), Some(tried)) = (texts, e.tried.get(i)) else {
            return;
        };
        if out[e.name]["joined"].is_null() {
            let before = tried.iter().filter(|t| t.form < texts.joined && t.right());
            let least = before.map(|t| t.seconds).min_by(f64::total_cmp);
            out[e.name]["joined"] = json!(least);
        }
    }

    /// One engine alone on the machine: loaded, then every text of every question tried.
    pub(super) fn alone(&self, p: &Piece, of: Option<Dialect>, spent: &mut Spent) -> (Alone, Option<System>) {
        let plan = &self.plan;
        let mut e = Alone {
            name: of.map_or(BICRAFT, Dialect::name),
            of,
            tried: Vec::new(),
            paths: Vec::new(),
            loads: Loads::default(),
            took: Value::Null,
            held_mb: 0.0,
        };
        let begun = spent.on("loading", || start(plan, &p.dir, of, Form::Memory));
        let mut s = match begun {
            Ok(s) => s,
            Err(why) => {
                eprintln!("  {}: {}: not loaded: {why}", p.kind, e.name);
                // every question is lost to it
                let lost = |form| Tried {
                    form,
                    seconds: f64::INFINITY,
                    first: json!({"error": format!("the data were not loaded: {why}")}),
                    peak_mb: None,
                    verdict: None,
                };
                e.tried = p.asked.iter().map(|_| vec![lost(0)]).collect();
                e.loads.error = Some(why);
                return (e, None);
            }
        };
        e.loads.runs.push((s.load_s().unwrap_or(0.0), 0.0));
        e.held_mb = s.holds().map_or(0.0, mb);
        spent.on("texts tried", || {
            for (i, q) in p.asked.iter().enumerate() {
                let mut tried = Vec::new();
                for form in 0..q.forms(&s) {
                    if i > 0 || form > 0 {
                        // (the first answer ends the load: its peak is the load's)
                        let _ = forget_peak(s.pid());
                    }
                    let first = s.ask(plan, q, form, true).unwrap_or_else(|e| json!({"error": e}));
                    let peak = peak_mb(&s);
                    if i == 0 && form == 0 {
                        e.loads.peak_mb = peak;
                    }
                    tried.push(Tried {
                        form,
                        seconds: first["s"].as_f64().unwrap_or(f64::INFINITY),
                        first,
                        peak_mb: Some(peak),
                        verdict: None,
                    });
                }
                let firsts: Vec<Option<f64>> = tried.iter().map(|t| t.first["s"].as_f64()).collect();
                let worth = again(&firsts, self.every_text_twice);
                let mut path = None;
                if let System::Own { mcp, .. } = &mut s {
                    // its one text's second run says how it was answered; the rounds time it
                    if firsts.iter().any(Option::is_some) {
                        path = unseen::trace(mcp, q, plan.timeout).unwrap_or_default();
                    }
                } else {
                    for (t, _) in tried.iter_mut().zip(worth).filter(|(_, w)| *w) {
                        let second = s.ask(plan, q, t.form, false).unwrap_or_default();
                        t.seconds = second["s"].as_f64().unwrap_or(f64::INFINITY);
                        if second["s"].is_null() {
                            // (a text that fails now failed: the rounds would meet it again)
                            t.first = second;
                        }
                    }
                }
                e.paths.push(path);
                e.tried.push(tried);
            }
        });
        e.took = s.took();
        (e, Some(s))
    }

    /// Every answer beside BIcraft's.
    pub(super) fn compare(
        &self,
        p: &Piece,
        engines: &mut [Alone],
        mut duck: Option<&mut System>,
    ) -> Result<(), String> {
        let Some((own, rivals)) = engines.split_first_mut() else {
            return Ok(());
        };
        for (i, q) in p.asked.iter().enumerate() {
            let Some(own) = own.tried.get(i).and_then(|t| answer(t)) else {
                continue;
            };
            for t in rivals.iter_mut().filter_map(|r| r.tried.get_mut(i)).flatten() {
                if let Some(rows) = t.first.get("rows") {
                    t.verdict = Some(self.plan.verdict(q, &own, rows, duck.as_deref_mut())?);
                }
            }
        }
        Ok(())
    }

    /// A new process of an engine, its data loaded and the first question answered: one more load.
    fn loaded(&self, p: &Piece, e: &mut Alone, first: usize, form: usize) -> Option<System> {
        let q = p.asked.get(first)?;
        let run = || -> Result<(System, f64), String> {
            let mut s = start(&self.plan, &p.dir, e.of, Form::Memory)?;
            let said = s.ask(&self.plan, q, form, false)?;
            let answered = said["s"].as_f64().unwrap_or(self.plan.timeout.as_secs_f64());
            Ok((s, answered))
        };
        match run() {
            Ok((s, answered)) => {
                e.loads.runs.push((s.load_s().unwrap_or(0.0), answered));
                e.loads.peak_mb = e.loads.peak_mb.max(peak_mb(&s));
                e.loads.rests.push(s.rested());
                Some(s)
            }
            Err(why) => {
                eprintln!("  {}: {}: not loaded again: {why}", p.kind, e.name);
                e.loads.error = Some(why);
                None
            }
        }
    }

    /// The runs that count, of the engines of `group` together.
    #[expect(
        clippy::too_many_arguments,
        reason = "one call, every part of a model's state"
    )]
    fn rounds(
        &self,
        p: &Piece,
        turn: usize,
        group: &[usize],
        first: usize,
        chosen: &[Vec<Vec<usize>>],
        engines: &mut [Alone],
        outs: &mut [Value],
        spent: &mut Spent,
    ) -> Result<(), String> {
        let plan = &self.plan;
        let mut systems = Vec::new();
        let mut texts: Vec<&Vec<Vec<usize>>> = Vec::new();
        for i in group {
            let (Some(e), Some(forms)) = (engines.get_mut(*i), chosen.get(*i)) else {
                continue;
            };
            if e.loads.error.is_some() {
                continue;
            }
            let form = forms.get(first).and_then(|f| f.first()).copied().unwrap_or(0);
            match spent.on("loading", || self.loaded(p, e, first, form)) {
                Some(s) => {
                    systems.push(s);
                    texts.push(forms);
                }
                None => {
                    for out in outs.iter_mut() {
                        out[e.name]["error"] = json!("the data were not loaded a second time");
                    }
                }
            }
        }
        let near: Vec<bool> = (0..p.asked.len()).map(|i| near_first(engines, i)).collect();
        let held: Vec<u64> = systems.iter().map(|s| s.holds().unwrap_or(0)).collect();
        for (i, (q, out)) in p.asked.iter().zip(outs.iter_mut()).enumerate() {
            spent.on("restarts", || self.relieve(&mut systems, &held, &p.dir))?;
            let forms: Vec<Vec<usize>> = texts
                .iter()
                .map(|t| t.get(i).cloned().unwrap_or_default())
                .collect();
            spent.on("rounds", || -> Result<(), String> {
                // a process that never saw the question runs it once first, everybody's does
                for (s, forms) in systems.iter_mut().zip(&forms) {
                    let failed = out[s.name()]
                        .get("error")
                        .or(out[s.name()].get("over_s"))
                        .is_some();
                    for (k, form) in forms.iter().filter(|_| !failed).enumerate() {
                        let said = s.ask(plan, q, *form, false)?;
                        // (what the engine makes when a question first needs it falls there)
                        if k == 0 {
                            out[s.name()]["once_s"] = said["s"].clone();
                        }
                    }
                }
                let rounds = if group.len() > 1 {
                    ROUNDS
                } else {
                    // (the same for each engine: what the trials said of the question)
                    let (few, many) = if large::is(self.rows) {
                        large::ROUNDS
                    } else {
                        (ROUNDS_ALONE, ROUNDS.1)
                    };
                    let most = if near.get(i) == Some(&true) { many } else { few };
                    (most, most)
                };
                plan.rounds(q, turn.saturating_add(i), &mut systems, &forms, out, rounds)
            })?;
        }
        systems.into_iter().for_each(System::close);
        Ok(())
    }

    /// When the machine is short of memory, the process that grew the most since it was loaded starts
    /// again. One that holds its data and little else would hold as much again: it is left alone.
    fn relieve(&self, systems: &mut [System], held: &[u64], dir: &Path) -> Result<(), String> {
        // (what a container may not use is not there for the engines)
        let kept = memory_of("MemTotal:").unwrap_or(0.0) - memory_mb();
        let short =
            memory_of("MemAvailable:").is_some_and(|mb| mb - kept < (1.0 - SHARE) / 2.0 * memory_mb());
        if !short {
            return Ok(());
        }
        let grown = |s: &System, held: &u64| s.holds().unwrap_or(0).saturating_sub(*held);
        let most = systems
            .iter_mut()
            .zip(held)
            .max_by_key(|(s, held)| grown(s, held));
        match most {
            Some((s, held)) if grown(s, held) > self.plan.memory => s.restart(&self.plan, dir),
            _ => Ok(()),
        }
    }

    // --- on the disk -------------------------------------------------------------------------------

    /// Each engine's own file, made from the Parquet files in a process of its own.
    fn own_files(&self, p: &Piece) -> Value {
        let mut out = json!({});
        out[BICRAFT]["made"] = self.pbix(p).unwrap_or_else(|e| json!({"error": e}));
        let mut c = Command::new(&self.plan.python);
        c.arg(self.plan.scripts.join("unseen.py")).arg("file").arg(&p.dir);
        c.env("BENCH_THREADS", self.plan.threads.to_string());
        out["duckdb"]["made"] = json_of(c, "unseen.py file").unwrap_or_else(|e| json!({"error": e}));
        out
    }

    /// The `.pbix` with every column of every table.
    fn pbix(&self, p: &Piece) -> Result<Value, String> {
        let path = p.dir.join("bench.pbix");
        let env = [("BICRAFT_SCAN_THREADS", self.plan.threads.to_string())];
        let mut m = Mcp::start_with(&self.plan.bin, false, &env)?;
        let t = Instant::now();
        unseen::run_commands(&mut m, &p.every)?;
        let imported = t.elapsed().as_secs_f64();
        unseen::run_commands(&mut m, &models::save_commands(&p.dir, &path))?;
        let seconds = t.elapsed().as_secs_f64();
        let peak = peak_rss(m.pid()).map(mb);
        m.close();
        let size = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(json!({"s": seconds, "saving_s": seconds - imported, "bytes": size.len(), "peak_mb": peak}))
    }
}

/// Whether the trials of a question put its two fastest engines near one another.
fn near_first(engines: &[Alone], i: usize) -> bool {
    let best = |e: &Alone| {
        let right = e.tried.get(i)?.iter().filter(|t| t.right());
        right.map(|t| t.seconds).min_by(f64::total_cmp)
    };
    let mut all: Vec<f64> = engines.iter().filter_map(best).collect();
    all.sort_by(f64::total_cmp);
    matches!(all.as_slice(), [first, second, ..] if *second < unseen::NEAR_FIRST * first)
}

/// The first answer of a system's right text.
pub(super) fn answer(tried: &[Tried]) -> Option<Value> {
    let right = tried
        .iter()
        .filter(|t| t.verdict.is_none_or(|v| v != Verdict::Different));
    right.filter_map(|t| t.first.get("rows")).next().cloned()
}

/// Whether it lists rows of the facts themselves: a kind of drawn question, or a real one that selects
/// columns and groups nothing.
fn is_list(q: &Question) -> bool {
    unseen::LISTS.contains(&q.kind.as_str())
        || added::lists(&q.kind)
        || (q.dax.contains("SELECTCOLUMNS(") && !q.dax.contains("SUMMARIZE") && !q.dax.contains("DEFINE"))
}

/// Whether a question of a real set is one of the three its file is first asked: a card, a chart under slicers
/// (by month where the set has one), a list of rows.
fn opens(set: &str, id: &str) -> bool {
    let three = match set {
        "scenes" => ["01", "05", "16"],
        "weather" => ["01", "05", "20"],
        _ => ["01", "05", "09"],
    };
    id.rsplit(' ').next().is_some_and(|n| three.contains(&n))
}

/// The questions `real.py plan` writes.
fn asked_of(v: &Value) -> Vec<Question> {
    let of = |q: &Value| {
        let texts = |d: Dialect| {
            let all = q["sql"][d.name()].as_array().into_iter().flatten();
            let all: Vec<String> = all.filter_map(|t| t.as_str().map(str::to_string)).collect();
            let joined = all.len();
            (d, Ok(sql::Forms { all, joined }))
        };
        Question {
            id: str_of(q, "id").into(),
            kind: str_of(q, "kind").into(),
            dax: str_of(q, "dax").into(),
            sql: Dialect::ALL.into_iter().map(texts).collect(),
            rows_read: q["rows_read"].as_u64().unwrap_or(0),
        }
    };
    v.as_array().into_iter().flatten().map(of).collect()
}

pub(super) fn parquet_files(dir: &Path) -> Vec<PathBuf> {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    all.map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|e| e == "parquet"))
        .collect()
}

fn parquet_bytes(dir: &Path) -> u64 {
    let size = |f: &PathBuf| std::fs::metadata(f).map_or(0, |m| m.len());
    parquet_files(dir).iter().map(size).sum()
}

/// A line of `/proc/meminfo`, in megabytes.
fn memory_of(key: &str) -> Option<f64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix(key))?;
    let kb: f64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kb / 1024.0)
}

/// The memory the engines may fill together: the machine's, or less where a container limits it.
pub fn memory_mb() -> f64 {
    let groups = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    // (no limit is `max`, or a number past any machine)
    let limits = limit_files(&groups).into_iter().filter_map(|f| {
        let bytes: f64 = std::fs::read_to_string(f).ok()?.trim().parse().ok()?;
        Some(bytes / f64::from(1u32 << 20))
    });
    limits.fold(memory_of("MemTotal:").unwrap_or(0.0), f64::min)
}

/// The files that may hold a limit of memory of this process, from what `/proc/self/cgroup` says: its
/// group's and those of the groups around it, for the two versions of Linux's control groups.
fn limit_files(groups: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for line in groups.lines() {
        let mut parts = line.splitn(3, ':').skip(1);
        let (Some(of), Some(path)) = (parts.next(), parts.next()) else {
            continue;
        };
        let (root, file) = match of {
            "" => ("/sys/fs/cgroup", "memory.max"),
            _ if of.split(',').any(|c| c == "memory") => ("/sys/fs/cgroup/memory", "memory.limit_in_bytes"),
            _ => continue,
        };
        let own = Path::new(path.trim_start_matches('/'));
        files.extend(
            own.ancestors()
                .map(|group| Path::new(root).join(group).join(file)),
        );
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_far_behind_the_fastest_runs_once() {
        let firsts = [Some(0.5), Some(0.3), Some(0.7), None];
        assert_eq!(again(&firsts, false), [true, true, false, false]);
        assert_eq!(again(&firsts, true), [true, true, true, false]);
        // the only one of an engine is always run again
        assert_eq!(again(&[Some(9.0)], false), [true]);
    }

    #[test]
    fn engines_that_do_not_fit_together_go_one_after_the_other() {
        // each alone would fit, and so would their data; not with what one question adds
        let engines = [(4_000.0, 4_500.0), (3_000.0, 9_000.0), (1_000.0, 1_200.0)];
        assert!(fits(&engines, 20_000.0));
        assert!(!fits(&engines, 16_000.0));
        assert!(!fits(&engines[..1], 5_000.0));
    }

    /// Four engines were run together on the machine's memory where a container gave them less, and the system ended one.
    #[test]
    fn the_limit_of_a_container_is_looked_for_in_every_group_around() {
        let old = limit_files("9:name=systemd:/\n4:cpu,memory:/a/b\n3:cpuset:/c\n");
        let of = |g: &str| PathBuf::from(format!("/sys/fs/cgroup/memory/{g}memory.limit_in_bytes"));
        assert_eq!(old, [of("a/b/"), of("a/"), of("")]);
        let new = limit_files("0::/a\n");
        assert_eq!(
            new,
            [
                PathBuf::from("/sys/fs/cgroup/a/memory.max"),
                PathBuf::from("/sys/fs/cgroup/memory.max")
            ]
        );
    }

    #[test]
    fn a_measure_that_varies_is_taken_a_third_time() {
        let of = |times: &[f64]| {
            let mut left = times.iter();
            settled(|| {
                left.next()
                    .map(|t| json!({"s": t, "peak_mb": t}))
                    .ok_or("none".into())
            })
        };
        assert_eq!(of(&[1.0, 1.05, 9.0])["runs_s"], json!([1.0, 1.05]));
        assert_eq!(of(&[1.0, 2.0, 1.2])["median_s"], json!(1.2));
        assert_eq!(of(&[1.0, 2.0, 1.2])["peak_mb"], json!(2.0));
        assert!(of(&[1.0])["error"].is_string());
    }

    #[test]
    fn the_questions_that_list_rows_are_told_from_the_others() {
        let q = |kind: &str, dax: &str| Question {
            id: String::new(),
            kind: kind.into(),
            dax: dax.into(),
            sql: BTreeMap::new(),
            rows_read: 0,
        };
        assert!(is_list(&q("largest rows", "")));
        assert!(is_list(&q(
            "The heaviest 100 scenes",
            "EVALUATE TOPN(100, SELECTCOLUMNS(Scenes, \"s\", Scenes[s]), [s], DESC)"
        )));
        let grouped = "EVALUATE SUMMARIZECOLUMNS(Craft[c], \"n\", COUNTROWS(Scenes))";
        assert!(!is_list(&q("scenes by satellite", grouped)));
    }

    /// A model loaded without a column that its measures, relationships or questions name would refuse them,
    /// and one loaded with the others would make BIcraft load more than everybody.
    #[test]
    fn a_model_is_loaded_with_the_columns_asked_for_and_no_other() {
        let m = models::model("wide", 5, 10_000).unwrap();
        let asked = unseen::questions(&m, 5, false);
        let texts: Vec<&str> = asked.iter().map(|q| q.dax.as_str()).collect();
        let needed = models::needed(&m, &texts);
        let columns: usize = m.tables.iter().map(|t| t.columns.len()).sum();
        assert!(needed.len() * 2 < columns, "{} of {columns}", needed.len());
        let all = |only| Value::Array(models::load_commands(&m, Path::new("d"), only)).to_string();
        let (some, every) = (all(Some(&needed)), all(None));
        assert!(some.contains("Table.SelectColumns") && !every.contains("Table.SelectColumns"));
        for (t, c) in m.links.iter().flat_map(|l| [l.from, l.to]).chain(needed) {
            assert!(
                some.contains(&m.tables[t].columns[c].name),
                "table {t}, column {c}"
            );
        }
        for (_, name, dax) in &m.measures {
            let table = m
                .tables
                .iter()
                .flat_map(|t| t.columns.iter().map(move |c| (t, c)));
            for (_, c) in table.filter(|(t, c)| dax.contains(&t.field_name(c))) {
                assert!(some.contains(&c.name), "{name}: {}", c.name);
            }
        }
    }
}
